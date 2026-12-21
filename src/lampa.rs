//! "Continue watching in Lampa": bookmarks, watch history and library shelves from a CUB account
//! (`cub.best` / `cub.black` / `cubnotrip.top`).
//!
//! Sign-in uses Lampa's device-code flow (`POST /api/device/code` and `POST /api/device/token`).
//! Opening a card launches `lampa.tv` with `{"lampaCard": { ... }}`, handled by `tvlauncher-bridge.js`.
//! All HTTPS goes through the TV's `curl` (`crate::net::curl`), keeping TLS out of this binary.
use crate::data::{write_private, Item, Kind, DIR};
use crate::jellyfin::Qc;
use crate::library::{self, Got, Title, View, LAMPA};
use crate::net;
use crate::sdl::{Color, Event};
use crate::youtube::{now, sleep_unless};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

pub const DEFAULT_APP: &str = "lampa.tv";
pub const VIEW_ID: &str = "lampa";
pub const VIEW_NAME: &str = "Избранное";
/// Lampa favorites categories shown as shelves on the Favorites tab (watch history is excluded).
pub const FAVORITE_CATEGORIES: [(&str, &str); 8] = [
    ("book", "Закладки"),
    ("like", "Понравилось"),
    ("wath", "Позже"),
    ("look", "Смотрю"),
    ("scheduled", "Запланировано"),
    ("continued", "Ожидает"),
    ("viewed", "Просмотрено"),
    ("thrown", "Брошено"),
];
const MIRRORS: [&str; 3] = ["cub.best", "cub.black", "cubnotrip.top"];
const IMG_MIRRORS: [&str; 3] = [
    "https://imagetmdb.com/t/p/",
    "https://image.tmdb.org/t/p/",
    "https://imagetmdb.cub.red/t/p/",
];
const UA: &str = "Mozilla/5.0 (SmartTV; webOS) tvlauncher";
const MAX_ITEMS: usize = 20;
const MIN_AGE: u64 = 10 * 60;
const CACHE_VERSION: u64 = 2;

/// `<DIR>/lampa.json` (mode 600): CUB domain, auth token and profile id.
#[derive(Clone, Default, Debug)]
pub struct Config {
    pub domain: String,
    pub token: String,
    pub email: String,
    pub profile_id: u64,
    pub profile_name: String,
}

impl Config {
    pub fn load(root: &str) -> Option<Config> {
        let v: Value = serde_json::from_slice(&std::fs::read(format!("{root}{DIR}/lampa.json")).ok()?).ok()?;
        let token = v["token"].as_str()?.to_string();
        if token.is_empty() {
            return None;
        }
        let domain = v["domain"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(MIRRORS[0])
            .to_string();
        Some(Config {
            domain,
            token,
            email: v["email"].as_str().unwrap_or_default().into(),
            profile_id: v["profileId"].as_u64().unwrap_or(0),
            profile_name: v["profileName"].as_str().unwrap_or_default().into(),
        })
    }

    fn save(&self, root: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(format!("{root}{DIR}"))?;
        let body = json!({
            "domain": self.domain,
            "token": self.token,
            "email": self.email,
            "profileId": self.profile_id,
            "profileName": self.profile_name,
        });
        write_private(&format!("{root}{DIR}/lampa.json"), body.to_string().as_bytes())
    }

    pub fn display_name(&self) -> String {
        if !self.profile_name.is_empty() {
            self.profile_name.clone()
        } else if !self.email.is_empty() {
            self.email.clone()
        } else {
            "CUB".into()
        }
    }

    fn headers(&self) -> Vec<(&'static str, String)> {
        let mut h = vec![("token", self.token.clone())];
        if self.profile_id > 0 {
            h.push(("profile", self.profile_id.to_string()));
        }
        h
    }

    fn get(&self, path: &str) -> Result<Value, String> {
        let mut last = String::new();
        let mut domains = vec![self.domain.as_str()];
        for m in MIRRORS {
            if !domains.contains(&m) {
                domains.push(m);
            }
        }
        let h = self.headers();
        for d in domains {
            let url = format!("https://{d}/api/{path}");
            match net::curl(&url, UA, &h, None, 15) {
                Ok(r) if r.status < 400 => {
                    return serde_json::from_slice(&r.body).map_err(|e| format!("not JSON: {e}"));
                }
                Ok(r) if r.status == 401 || r.status == 403 => {
                    return Err(format!("CUB HTTP {} (войдите заново)", r.status));
                }
                Ok(r) => last = format!("{d}: HTTP {}", r.status),
                Err(e) => last = format!("{d}: {e}"),
            }
        }
        Err(last)
    }
}

pub fn img_url(path: &str, backdrop: bool) -> String {
    let size = if backdrop { "w1280" } else { "w300" };
    let clean = path.trim_start_matches('/');
    format!("{}{size}/{clean}", IMG_MIRRORS[0])
}

fn post_json(domain: &str, path: &str, body: &Value) -> Result<(u16, Value), String> {
    let url = format!("https://{domain}/api/{path}");
    let h = [("Content-Type", "application/json".to_string())];
    let r = net::curl(&url, UA, &h, Some(&body.to_string()), 15)?;
    let v = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
    Ok((r.status, v))
}

pub fn sign_out(root: &str) {
    let _ = std::fs::remove_file(format!("{root}{DIR}/lampa.json"));
    let _ = std::fs::remove_file(cache_file(root));
    for e in std::fs::read_dir(format!("{root}{DIR}/cache"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("lampa-") || name.starts_with("lmp-") {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn request_code() -> Result<(String, Value), String> {
    let mut last = String::new();
    for d in MIRRORS {
        match post_json(d, "device/code", &json!({ "client": "lampa" })) {
            Ok((status, v)) if status < 400 && v["device_code"].is_string() && v["user_code"].is_string() => {
                return Ok((d.to_string(), v));
            }
            Ok((status, _)) => last = format!("{d}: HTTP {status}"),
            Err(e) => last = format!("{d}: {e}"),
        }
    }
    Err(if last.is_empty() {
        "CUB не ответил".into()
    } else {
        last
    })
}

fn build_config(domain: String, v: &Value) -> Option<Config> {
    let token = v["token"].as_str()?.to_string();
    if token.is_empty() {
        return None;
    }
    let email = v["email"].as_str().unwrap_or_default().to_string();
    let profile_id = v["profile"]["id"]
        .as_u64()
        .or_else(|| v["profile"]["id"].as_str().and_then(|s| s.parse().ok()))
        .unwrap_or(0);
    let profile_name = v["profile"]["name"].as_str().unwrap_or_default().to_string();
    let mut cfg = Config {
        domain,
        token,
        email,
        profile_id,
        profile_name,
    };
    if cfg.profile_id == 0 {
        if let Ok(user) = cfg.get("users/get") {
            cfg.profile_id = user["profile"]["id"]
                .as_u64()
                .or_else(|| user["profiles"][0]["id"].as_u64())
                .unwrap_or(0);
            if cfg.profile_name.is_empty() {
                cfg.profile_name = user["profile"]["name"]
                    .as_str()
                    .or_else(|| user["profiles"][0]["name"].as_str())
                    .unwrap_or_default()
                    .to_string();
            }
        }
    }
    Some(cfg)
}

/// CUB device-code login flow. Stops when `cancel` is set, saves `lampa.json`, and sends `Qc::Linked`.
pub fn device_login(root: String, wake: u32, cancel: Arc<AtomicBool>) -> Receiver<Qc> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let say = |q| {
            let _ = tx.send(q);
            unsafe { crate::sdl::SDL_PushEvent(&mut Event::new(wake)) };
        };
        let run = || -> Result<Option<Config>, String> {
            let (mut domain, mut code_res) = request_code()?;
            loop {
                let Some(device_code) = code_res["device_code"].as_str().map(String::from) else {
                    return Err("CUB не выдал device_code".into());
                };
                let Some(user_code) = code_res["user_code"].as_str().map(String::from) else {
                    return Err("CUB не выдал user_code".into());
                };
                let verify = code_res["verification_uri"]
                    .as_str()
                    .unwrap_or("https://cub.best/activate");
                say(Qc::Code {
                    code: user_code,
                    server: verify
                        .trim_start_matches("https://")
                        .trim_start_matches("http://")
                        .to_string(),
                });
                let mut interval = code_res["interval"].as_u64().filter(|i| *i > 0).unwrap_or(5);
                let deadline = now() + code_res["expires_in"].as_u64().unwrap_or(600);
                let mut renew = false;
                while now() < deadline {
                    if !sleep_unless(&cancel, interval) {
                        return Ok(None);
                    }
                    let Ok((status, v)) = post_json(&domain, "device/token", &json!({ "device_code": device_code }))
                    else {
                        continue;
                    };
                    if status < 400 && v["status"] == "approved" {
                        if let Some(cfg) = build_config(domain, &v) {
                            return Ok(Some(cfg));
                        }
                        return Err("CUB вернул пустой токен".into());
                    }
                    let err_code = v["decode_code"].as_u64().or_else(|| v["error"].as_u64()).unwrap_or(0);
                    if err_code == 803 || err_code == 804 {
                        let (d2, c2) = request_code()?;
                        domain = d2;
                        code_res = c2;
                        renew = true;
                        break;
                    }
                    if let Some(next_i) = v["interval"].as_u64().filter(|i| *i > 0) {
                        interval = next_i;
                    }
                }
                if !renew {
                    return Err("Срок действия кода истёк.".into());
                }
            }
        };
        match run() {
            Ok(Some(cfg)) => match cfg.save(&root) {
                Ok(()) => say(Qc::Linked),
                Err(e) => say(Qc::Failed(format!("Не удалось сохранить вход: {e}"))),
            },
            Ok(None) => {}
            Err(e) => {
                crate::sdl::log(&format!("lampa sign-in: {e}"));
                say(Qc::Failed(e));
            }
        }
    });
    rx
}

// ---- bookmarks, history & Home row -------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub id: String,
    pub method: String,
    pub title: String,
    pub sub: String,
    pub progress: f32,
    pub card_data: Value,
    pub card: Option<String>,
    pub bg: Option<String>,
    card_raw: Option<String>,
    bg_raw: Option<String>,
}

impl Tile {
    pub fn item(&self, app: &str) -> Item {
        let mut it = Item::new(
            format!("lampa:{}:{}", self.method, self.id),
            app.into(),
            Kind::Watch,
            Some(self.title.clone()),
        );
        it.sub = Some(self.sub.clone()).filter(|s| !s.is_empty());
        it.bg = self.bg.clone();
        if let Some(p) = self.card.as_ref().or(self.bg.as_ref()) {
            it.icons.push(p.clone());
        }
        it.progress = self.progress;
        it.cover = true;
        it.color = Color {
            r: 36,
            g: 42,
            b: 54,
            a: 255,
        };
        it.params = Some(json!({ "lampaCard": self.card_data }));
        it
    }
}

pub fn card_item(app: &str, card: &Value, fallback_id: &str, fallback_title: &str) -> Item {
    let method = card_method(card);
    let id = card_id(card).unwrap_or_else(|| fallback_id.to_string());
    let mut it = Item::new(
        format!("lampa:{method}:{id}"),
        app.into(),
        Kind::Watch,
        Some(fallback_title.to_string()),
    );
    it.params = Some(json!({ "lampaCard": card }));
    it
}

fn cache_file(root: &str) -> String {
    format!("{root}{DIR}/cache/lampa.json")
}

pub fn cached(root: &str) -> Vec<Tile> {
    let v: Value = std::fs::read(cache_file(root))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let is_v2 = v["v"].as_u64() == Some(CACHE_VERSION);
    v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|o| {
            let bg = if is_v2 {
                o["bg"].as_str().map(String::from)
            } else {
                None
            };
            let card = o["card"].as_str().map(String::from).or_else(|| bg.clone());
            Some(Tile {
                id: o["id"].as_str()?.into(),
                method: o["method"].as_str().unwrap_or("movie").into(),
                title: o["title"].as_str()?.into(),
                sub: o["sub"].as_str().unwrap_or_default().into(),
                progress: o["progress"].as_f64().unwrap_or(0.0) as f32,
                card_data: o["cardData"].clone(),
                card,
                bg,
                card_raw: None,
                bg_raw: None,
            })
        })
        .collect()
}

/// Real 16:9 Lampa backdrops usable as rotating Home background fallback when Jellyfin has none.
pub fn backdrops(root: &str) -> Vec<crate::jellyfin::Backdrop> {
    cached(root)
        .into_iter()
        .filter_map(|t| {
            let path = t.bg?;
            if !std::path::Path::new(&format!("{root}{path}")).exists() {
                return None;
            }
            Some(crate::jellyfin::Backdrop {
                path,
                title: t.title,
                sub: t.sub,
            })
        })
        .collect()
}

fn card_id(card: &Value) -> Option<String> {
    if let Some(n) = card["id"].as_i64() {
        (n > 0).then(|| n.to_string())
    } else if let Some(n) = card["id"].as_u64() {
        (n > 0).then(|| n.to_string())
    } else {
        card["id"].as_str().filter(|s| !s.is_empty()).map(String::from)
    }
}

fn card_method(card: &Value) -> &'static str {
    if let Some(m) = card["method"].as_str() {
        if m == "tv" {
            return "tv";
        }
        if m == "movie" {
            return "movie";
        }
    }
    if card["name"].as_str().is_some_and(|s| !s.is_empty())
        || card["first_air_date"].as_str().is_some_and(|s| !s.is_empty())
        || card["number_of_seasons"].as_u64().unwrap_or(0) > 0
    {
        "tv"
    } else {
        "movie"
    }
}

fn card_title(card: &Value, method: &str) -> String {
    let keys = if method == "tv" {
        ["name", "original_name", "title", "original_title"]
    } else {
        ["title", "original_title", "name", "original_name"]
    };
    for k in keys {
        if let Some(s) = card[k].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            return s.to_string();
        }
    }
    String::new()
}

fn favorite_label(kind: &str) -> Option<&'static str> {
    FAVORITE_CATEGORIES.iter().find(|(k, _)| *k == kind).map(|(_, v)| *v)
}

fn bookmark_genre(kind: &str) -> Option<&'static str> {
    match kind {
        "history" => Some("История"),
        _ => favorite_label(kind),
    }
}

fn parse_bookmark_card(elem: &Value) -> Option<Value> {
    let raw = match &elem["data"] {
        Value::Object(_) => Some(elem["data"].clone()),
        Value::String(s) => serde_json::from_str::<Value>(s).ok(),
        _ => None,
    };
    let mut card = raw.filter(|v| v.is_object() && card_id(v).is_some());
    if card.is_none() {
        let id = elem["card_id"]
            .as_i64()
            .map(|n| json!(n))
            .or_else(|| elem["card_id"].as_str().map(|s| json!(s)))?;
        let mut obj = json!({
            "id": id,
            "source": "tmdb",
            "poster_path": elem["card_poster"].as_str().unwrap_or_default(),
        });
        let title = elem["card_title"].as_str().unwrap_or_default();
        if elem["card_type"] == "tv" {
            obj["name"] = json!(title);
            obj["original_name"] = json!(title);
        } else {
            obj["title"] = json!(title);
            obj["original_title"] = json!(title);
        }
        card = Some(obj);
    }
    let mut c = card?;
    let method = card_method(&c);
    let title = card_title(&c, method);
    if title.is_empty() {
        return None;
    }
    // Keep only compact fields needed by Lampa's Activity.push(full) card view.
    let mut clean = json!({
        "id": c["id"].take(),
        "method": method,
        "source": c["source"].as_str().filter(|s| !s.is_empty()).unwrap_or("tmdb"),
    });
    for k in [
        "title",
        "name",
        "original_title",
        "original_name",
        "poster_path",
        "backdrop_path",
        "release_date",
        "first_air_date",
        "overview",
    ] {
        if let Some(s) = c[k].as_str().filter(|s| !s.is_empty()) {
            clean[k] = json!(s);
        }
    }
    if let Some(v) = c["vote_average"].as_f64() {
        clean["vote_average"] = json!(v);
    }
    Some(clean)
}

#[derive(Clone, Debug)]
struct ParsedBookmark {
    kind: String,
    time: u64,
    id: String,
    method: String,
    title: String,
    card: Value,
}

fn parse_bookmarks(dump: &Value) -> Vec<ParsedBookmark> {
    dump["bookmarks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|elem| {
            let kind = elem["type"].as_str().unwrap_or_default().to_string();
            let card = parse_bookmark_card(elem)?;
            let method = card_method(&card).to_string();
            let id = card_id(&card)?;
            let title = card_title(&card, &method);
            let time = elem["time"].as_u64().or_else(|| elem["id"].as_u64()).unwrap_or(0);
            Some(ParsedBookmark {
                kind,
                time,
                id,
                method,
                title,
                card,
            })
        })
        .collect()
}

fn parse_history_notes(v: &Value) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for item in v["history"].as_array().into_iter().flatten() {
        let id = item["card_id"]
            .as_i64()
            .map(|n| n.to_string())
            .or_else(|| item["card_id"].as_str().map(String::from));
        let Some(id) = id else { continue };
        let method = if item["card"]["name"].is_string() || item["card"]["first_air_date"].is_string() {
            "tv"
        } else {
            "movie"
        };
        if let (Some(s), Some(e)) = (item["season"].as_u64(), item["episode"].as_u64()) {
            if s > 0 && e > 0 {
                map.entry(format!("{method}:{id}"))
                    .or_insert_with(|| format!("С{s} · Э{e}"));
            }
        }
    }
    map
}

fn build_tiles(bookmarks: &[ParsedBookmark], notes: &HashMap<String, String>) -> Vec<Tile> {
    let priority = |k: &str| match k {
        "look" => 0u8,
        "history" => 1,
        "continued" => 2,
        "wath" => 3,
        "book" => 4,
        _ => 9,
    };
    let mut ranked: Vec<&ParsedBookmark> = bookmarks.iter().filter(|b| priority(&b.kind) <= 4).collect();
    ranked.sort_by(|a, b| priority(&a.kind).cmp(&priority(&b.kind)).then(b.time.cmp(&a.time)));
    let mut seen = HashSet::new();
    let mut out = vec![];
    for b in ranked {
        let key = format!("{}:{}", b.method, b.id);
        if !seen.insert(key.clone()) {
            continue;
        }
        let year = b.card["release_date"]
            .as_str()
            .or_else(|| b.card["first_air_date"].as_str())
            .and_then(|d| d.get(..4))
            .unwrap_or_default();
        let label = notes
            .get(&key)
            .cloned()
            .or_else(|| bookmark_genre(&b.kind).map(String::from))
            .unwrap_or_default();
        let meta = [label.as_str(), year]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let overview = b.card["overview"].as_str().unwrap_or_default();
        let sub = if overview.is_empty() {
            meta
        } else {
            format!("{meta}\n{}", crate::jellyfin::clip(overview, 220))
        };
        let bg_raw = b.card["backdrop_path"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);
        let card_raw = bg_raw.clone().or_else(|| {
            b.card["poster_path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from)
        });
        out.push(Tile {
            id: b.id.clone(),
            method: b.method.clone(),
            title: b.title.clone(),
            sub,
            progress: 0.0,
            card_data: b.card.clone(),
            card: None,
            bg: None,
            card_raw,
            bg_raw,
        });
        if out.len() >= MAX_ITEMS {
            break;
        }
    }
    out
}

fn build_library(bookmarks: &[ParsedBookmark]) -> Vec<Title> {
    let mut order: Vec<String> = vec![];
    let mut by_key: HashMap<String, (ParsedBookmark, Vec<String>, bool, bool)> = HashMap::new();
    for b in bookmarks {
        let Some(label) = favorite_label(&b.kind) else {
            continue;
        };
        let key = format!("{}:{}", b.method, b.id);
        let entry = by_key.entry(key.clone()).or_insert_with(|| {
            order.push(key);
            (b.clone(), vec![], false, false)
        });
        if b.time > entry.0.time {
            entry.0.time = b.time;
        }
        if !entry.1.iter().any(|x| x == label) {
            entry.1.push(label.into());
        }
        if b.kind == "viewed" {
            entry.2 = true;
        }
        if b.kind == "look" || b.kind == "continued" {
            entry.3 = true;
        }
    }
    order
        .into_iter()
        .filter_map(|k| by_key.remove(&k))
        .map(|(b, mut genres, played, watching)| {
            genres.sort_by_key(|g| {
                FAVORITE_CATEGORIES
                    .iter()
                    .position(|(_, label)| label == g)
                    .unwrap_or(usize::MAX)
            });
            let year = b.card["release_date"]
                .as_str()
                .or_else(|| b.card["first_air_date"].as_str())
                .and_then(|d| d.get(..4))
                .unwrap_or_default()
                .to_string();
            let rating = b.card["vote_average"].as_f64().unwrap_or(0.0);
            let mut parts = vec![];
            if !year.is_empty() {
                parts.push(year);
            }
            if rating > 0.0 {
                parts.push(format!("{rating:.1}/10"));
            }
            if !genres.is_empty() {
                parts.push(genres.iter().take(2).cloned().collect::<Vec<_>>().join(", "));
            }
            let poster = b.card["poster_path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from);
            let backdrop = b.card["backdrop_path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from);
            let tmdb_key =
                b.id.bytes()
                    .all(|x| x.is_ascii_digit())
                    .then(|| format!("tmdb{}{}", if b.method == "tv" { "tv" } else { "m" }, b.id));
            Title::from_lampa(
                format!("{}:{}", b.method, b.id),
                b.title.clone(),
                format!("{:012}", b.time),
                parts.join("   ·   "),
                b.card["overview"].as_str().unwrap_or_default().to_string(),
                if watching { 0.05 } else { 0.0 },
                played,
                rating as f32,
                genres,
                poster,
                backdrop,
                tmdb_key,
                b.card,
            )
        })
        .collect()
}

fn download_img(path: &str, sizes: &[&str]) -> Option<Vec<u8>> {
    let clean = path.trim_start_matches('/');
    for size in sizes {
        for base in IMG_MIRRORS {
            let url = format!("{base}{size}/{clean}");
            if let Ok(r) = net::curl(&url, UA, &[], None, 10) {
                if r.status < 400 && !r.body.is_empty() {
                    return Some(r.body);
                }
            }
        }
    }
    None
}

fn save_tiles(root: &str, list: &[Tile]) {
    let items: Vec<Value> = list
        .iter()
        .map(|t| {
            json!({
                "id": t.id,
                "method": t.method,
                "title": t.title,
                "sub": t.sub,
                "progress": t.progress,
                "cardData": t.card_data,
                "card": t.card,
                "bg": t.bg,
            })
        })
        .collect();
    let _ = std::fs::write(
        cache_file(root),
        json!({ "v": CACHE_VERSION, "items": items }).to_string(),
    );
    let keep: HashSet<String> = list
        .iter()
        .flat_map(|t| [t.card.as_deref(), t.bg.as_deref()])
        .flatten()
        .filter_map(|p| p.rsplit('/').next().map(String::from))
        .collect();
    for e in std::fs::read_dir(format!("{root}{DIR}/cache"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("lampa-") && !keep.contains(&name) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn age(path: &str) -> Option<u64> {
    let m = std::fs::metadata(path).ok()?.modified().ok()?;
    std::time::SystemTime::now().duration_since(m).ok().map(|d| d.as_secs())
}

fn cache_has_v2(root: &str) -> bool {
    std::fs::read(cache_file(root))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .is_some_and(|v| v["v"].as_u64() == Some(CACHE_VERSION))
}

fn refresh(root: &str, cfg: &Config, force: bool) -> Result<Option<Vec<Tile>>, String> {
    if !force && cache_has_v2(root) && age(&cache_file(root)).is_some_and(|a| a < MIN_AGE) {
        return Ok(None);
    }
    std::fs::create_dir_all(format!("{root}{DIR}/cache")).map_err(|e| e.to_string())?;
    let dump = cfg.get("bookmarks/dump")?;
    let bookmarks = parse_bookmarks(&dump);
    let notes = cfg
        .get("history/list?page=1&group=card")
        .map(|v| parse_history_notes(&v))
        .unwrap_or_default();
    let mut tiles = build_tiles(&bookmarks, &notes);
    for t in &mut tiles {
        if let Some(raw_bg) = &t.bg_raw {
            let path = format!("{DIR}/cache/lampa-b-{}-{}.img", t.method, t.id);
            let full = format!("{root}{path}");
            if std::path::Path::new(&full).exists() {
                t.bg = Some(path.clone());
                t.card = Some(path);
            } else if let Some(bytes) = download_img(raw_bg, &["w1280", "w780"]) {
                if std::fs::write(&full, bytes).is_ok() {
                    t.bg = Some(path.clone());
                    t.card = Some(path);
                }
            }
        } else if let Some(raw_card) = &t.card_raw {
            let path = format!("{DIR}/cache/lampa-p-{}-{}.img", t.method, t.id);
            let full = format!("{root}{path}");
            if std::path::Path::new(&full).exists() {
                t.card = Some(path);
            } else if let Some(bytes) = download_img(raw_card, &["w500", "w342"]) {
                if std::fs::write(&full, bytes).is_ok() {
                    t.card = Some(path);
                }
            }
        }
    }
    save_tiles(root, &tiles);
    let lib_titles = build_library(&bookmarks);
    let view = View {
        id: VIEW_ID.into(),
        name: VIEW_NAME.into(),
        server: String::new(),
        server_name: "CUB".into(),
        src: library::Source::Lampa,
    };
    let _ = library::save_views(root, LAMPA, &[view]);
    let _ = library::save_titles(root, LAMPA, VIEW_ID, &lib_titles);
    let _ = library::mark_refreshed(root, LAMPA);
    Ok(Some(tiles))
}

/// Background worker for Home row `LAMPA`.
pub fn spawn(root: String, cfg: Config, wake: u32) -> (Sender<bool>, Receiver<Option<Vec<Tile>>>) {
    let (req_tx, req_rx) = channel::<bool>();
    let (res_tx, res_rx) = channel();
    std::thread::spawn(move || {
        while let Ok(mut force) = req_rx.recv() {
            while let Ok(f) = req_rx.try_recv() {
                force |= f;
            }
            let list = refresh(&root, &cfg, force)
                .map_err(|e| crate::sdl::log(&format!("lampa: {e}")))
                .ok()
                .flatten();
            if res_tx.send(list).is_err() {
                break;
            }
            unsafe { crate::sdl::SDL_PushEvent(&mut Event::new(wake)) };
        }
    });
    (req_tx, res_rx)
}

/// Library tab loader matching `library::spawn`.
pub fn libraries(root: &str, cfg: &Config, force: bool, send: &dyn Fn(Got) -> bool) -> Result<(), String> {
    if !force && library::fresh(root, LAMPA) {
        return Ok(());
    }
    let dump = cfg.get("bookmarks/dump")?;
    let bookmarks = parse_bookmarks(&dump);
    let lib_titles = build_library(&bookmarks);
    let view = View {
        id: VIEW_ID.into(),
        name: VIEW_NAME.into(),
        server: String::new(),
        server_name: "CUB".into(),
        src: library::Source::Lampa,
    };
    library::save_views(root, LAMPA, std::slice::from_ref(&view))?;
    library::save_titles(root, LAMPA, VIEW_ID, &lib_titles)?;
    library::mark_refreshed(root, LAMPA)?;
    let _ = send(Got::Views(vec![view]));
    let _ = send(Got::Titles(VIEW_ID.into(), lib_titles, library::Source::Lampa));
    let _ = send(Got::Refreshed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_excludes_history_and_tiles_skip_portrait_backdrop() {
        let dump = json!({
            "bookmarks": [
                { "type": "history", "time": 300, "data": { "id": 1, "title": "Только история", "poster_path": "/p1.jpg" } },
                { "type": "book", "time": 200, "data": { "id": 2, "title": "В закладках", "poster_path": "/p2.jpg" } },
                { "type": "like", "time": 250, "data": { "id": 2, "title": "В закладках", "poster_path": "/p2.jpg" } },
                { "type": "look", "time": 100, "data": { "id": 3, "name": "Сериал", "backdrop_path": "/b3.jpg", "poster_path": "/p3.jpg" } }
            ]
        });
        let parsed = parse_bookmarks(&dump);
        let lib = build_library(&parsed);
        assert_eq!(lib.len(), 2);
        assert!(lib.iter().all(|t| t.id != "movie:1"));
        let book = lib.iter().find(|t| t.id == "movie:2").unwrap();
        assert_eq!(book.genres(), &["Закладки".to_string(), "Понравилось".to_string()]);
        let tiles = build_tiles(&parsed, &HashMap::new());
        let no_bg = tiles.iter().find(|t| t.id == "2").unwrap();
        assert!(no_bg.bg_raw.is_none());
        assert_eq!(no_bg.card_raw.as_deref(), Some("/p2.jpg"));
        let with_bg = tiles.iter().find(|t| t.id == "3").unwrap();
        assert_eq!(with_bg.bg_raw.as_deref(), Some("/b3.jpg"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bookmark_dump_and_builds_lampa_card_params() {
        let dump = json!({
            "version": 12,
            "bookmarks": [
                {
                    "id": 1,
                    "type": "wath",
                    "time": 100,
                    "data": "{\"id\":603,\"title\":\"Матрица\",\"original_title\":\"The Matrix\",\"release_date\":\"1999-03-31\",\"vote_average\":8.7,\"poster_path\":\"/p.jpg\",\"backdrop_path\":\"/b.jpg\",\"overview\":\"Классика\",\"source\":\"tmdb\"}"
                },
                {
                    "id": 2,
                    "type": "look",
                    "time": 200,
                    "data": "{\"id\":1399,\"name\":\"Игра престолов\",\"first_air_date\":\"2011-04-17\",\"vote_average\":8.4,\"poster_path\":\"/tv.jpg\"}"
                },
                {
                    "id": 3,
                    "type": "history",
                    "time": 150,
                    "card_id": 603,
                    "card_type": "movie",
                    "card_title": "Матрица",
                    "card_poster": "/p.jpg"
                }
            ]
        });
        let parsed = parse_bookmarks(&dump);
        assert_eq!(parsed.len(), 3);
        let mut notes = HashMap::new();
        notes.insert("tv:1399".into(), "С2 · Э5".into());
        let tiles = build_tiles(&parsed, &notes);
        assert_eq!(tiles.len(), 2);
        assert_eq!(tiles[0].id, "1399");
        assert_eq!(tiles[0].method, "tv");
        assert!(tiles[0].sub.contains("С2 · Э5"));
        let item = tiles[1].item(DEFAULT_APP);
        assert_eq!(item.id, "lampa.tv");
        assert_eq!(item.key, "lampa:movie:603");
        let card = &item.params.unwrap()["lampaCard"];
        assert_eq!(card["method"], "movie");
        assert_eq!(card["source"], "tmdb");
        assert_eq!(card["title"], "Матрица");
    }

    #[test]
    fn img_url_uses_expected_tmdb_sizes() {
        assert_eq!(img_url("/abc.jpg", false), "https://imagetmdb.com/t/p/w300/abc.jpg");
        assert_eq!(img_url("abc.jpg", true), "https://imagetmdb.com/t/p/w1280/abc.jpg");
    }
}
