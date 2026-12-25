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
pub const TRENDS_VIEW_ID: &str = "lampa-trends";
pub const TRENDS_VIEW_NAME: &str = "Тренды / Новинки";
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
/// Keyless CUB catalog shelves for the Trends / New Releases tab.
pub const TREND_CATEGORIES: [(&str, &str); 5] = [
    ("?cat=movie&sort=now_playing&language=ru&page=1", "Фильмы в тренде"),
    ("?cat=tv&sort=now_playing&language=ru&page=1", "Сериалы в тренде"),
    ("?cat=movie&sort=now&language=ru&page=1", "Новинки кино"),
    ("?cat=tv&sort=now&language=ru&page=1", "Новые сериалы"),
    ("top/fire/movie?language=ru&page=1", "Популярное"),
];
const MIRRORS: [&str; 3] = ["cub.best", "cub.black", "cubnotrip.top"];
const TMDB_CATALOG_MIRRORS: [&str; 4] = ["cub.best", "cub.black", "cubnotrip.top", "cub.red"];
const IMG_MIRRORS: [&str; 3] = [
    "https://imagetmdb.com/t/p/",
    "https://image.tmdb.org/t/p/",
    "https://imagetmdb.cub.red/t/p/",
];
const UA: &str = "Mozilla/5.0 (SmartTV; webOS) tvlauncher";
const MAX_ITEMS: usize = 15;
const MIN_AGE: u64 = 30;
const CACHE_VERSION: u64 = 4;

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

    /// Keyless CUB catalog fetch (`https://tmdb.<domain>/...`) for Trends / New Releases.
    fn get_catalog(&self, path: &str) -> Result<Value, String> {
        let mut last = String::new();
        let mut domains = vec![self.domain.as_str()];
        for m in TMDB_CATALOG_MIRRORS {
            if !domains.contains(&m) {
                domains.push(m);
            }
        }
        for d in domains {
            let url = format!("https://tmdb.{d}/{path}");
            match net::curl(&url, UA, &[], None, 12) {
                Ok(r) if r.status < 400 => {
                    return serde_json::from_slice(&r.body).map_err(|e| format!("not JSON: {e}"));
                }
                Ok(r) => last = format!("tmdb.{d}: HTTP {}", r.status),
                Err(e) => last = format!("tmdb.{d}: {e}"),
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

fn favorite_shelf_label(kind: &str) -> Option<String> {
    let trimmed = kind.trim();
    if trimmed.is_empty() || trimmed == "history" {
        return None;
    }
    if let Some((_, label)) = FAVORITE_CATEGORIES.iter().find(|(k, _)| *k == trimmed) {
        return Some((*label).to_string());
    }
    Some(trimmed.to_string())
}

fn bookmark_genre(kind: &str) -> Option<&'static str> {
    match kind {
        "history" => Some("История"),
        _ => FAVORITE_CATEGORIES.iter().find(|(k, _)| *k == kind).map(|(_, v)| *v),
    }
}

fn strip_card_id_prefix(raw: &str) -> (Option<&'static str>, &str) {
    if let Some(rest) = raw.strip_prefix("tv_") {
        (Some("tv"), rest)
    } else if let Some(rest) = raw.strip_prefix("movie_") {
        (Some("movie"), rest)
    } else {
        (None, raw)
    }
}

fn clean_card_value(
    card: &Value,
    fallback_method: Option<&str>,
    fallback_id: Option<Value>,
    fallback_title: Option<&str>,
    fallback_poster: Option<&str>,
) -> Option<Value> {
    let mut obj = if card.is_object() { card.clone() } else { json!({}) };
    if card_id(&obj).is_none() {
        obj["id"] = fallback_id?;
    }
    card_id(&obj)?;
    if obj["method"].as_str().is_none_or(|m| m != "tv" && m != "movie") {
        if let Some(m) = fallback_method.filter(|&m| m == "tv" || m == "movie") {
            obj["method"] = json!(m);
        }
    }
    let method = card_method(&obj);
    let mut title = card_title(&obj, method);
    if title.is_empty() {
        if let Some(t) = fallback_title.map(str::trim).filter(|t| !t.is_empty()) {
            if method == "tv" {
                obj["name"] = json!(t);
                obj["original_name"] = json!(t);
            } else {
                obj["title"] = json!(t);
                obj["original_title"] = json!(t);
            }
            title = t.to_string();
        }
    }
    if title.is_empty() {
        return None;
    }
    if obj["poster_path"].as_str().is_none_or(str::is_empty) {
        if let Some(p) = fallback_poster.filter(|p| !p.is_empty()) {
            obj["poster_path"] = json!(p);
        }
    }
    // Keep only compact fields needed by Lampa's Activity.push(full) card view.
    let mut clean = json!({
        "id": obj["id"].take(),
        "method": method,
        "source": obj["source"].as_str().filter(|s| !s.is_empty()).unwrap_or("tmdb"),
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
        if let Some(s) = obj[k].as_str().filter(|s| !s.is_empty()) {
            clean[k] = json!(s);
        }
    }
    if let Some(v) = obj["vote_average"].as_f64() {
        clean["vote_average"] = json!(v);
    }
    Some(clean)
}

fn parse_bookmark_card(elem: &Value) -> Option<Value> {
    let raw = match &elem["data"] {
        Value::Object(_) => elem["data"].clone(),
        Value::String(s) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
        _ => Value::Null,
    };
    let fallback_id = elem["card_id"]
        .as_i64()
        .map(|n| json!(n))
        .or_else(|| elem["card_id"].as_str().filter(|s| !s.is_empty()).map(|s| json!(s)));
    clean_card_value(
        &raw,
        elem["card_type"].as_str(),
        fallback_id,
        elem["card_title"].as_str(),
        elem["card_poster"].as_str(),
    )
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

fn make_tile(id: String, method: String, title: String, label: &str, card: Value) -> Tile {
    let year = card["release_date"]
        .as_str()
        .or_else(|| card["first_air_date"].as_str())
        .and_then(|d| d.get(..4))
        .unwrap_or_default();
    let meta = [label, year]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let overview = card["overview"].as_str().unwrap_or_default();
    let sub = if overview.is_empty() {
        meta
    } else {
        format!("{meta}\n{}", crate::jellyfin::clip(overview, 220))
    };
    let bg_raw = card["backdrop_path"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from);
    let card_raw = bg_raw
        .clone()
        .or_else(|| card["poster_path"].as_str().filter(|s| !s.is_empty()).map(String::from));
    Tile {
        id,
        method,
        title,
        sub,
        progress: 0.0,
        card_data: card,
        card: None,
        bg: None,
        card_raw,
        bg_raw,
    }
}

fn format_watch_date(ms: u64) -> Option<String> {
    if ms == 0 {
        return None;
    }
    const MONTHS: [&str; 12] = [
        "янв.", "фев.", "мар.", "апр.", "мая", "июн.", "июл.", "авг.", "сен.", "окт.", "ноя.", "дек.",
    ];
    let secs = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return None;
    }
    let month = MONTHS.get(tm.tm_mon as usize)?;
    Some(format!("{} {month}", tm.tm_mday))
}

fn history_episode_note(item: &Value) -> Option<String> {
    let pair = |obj: &Value| match (obj["season"].as_u64(), obj["episode"].as_u64()) {
        (Some(s), Some(e)) if s > 0 && e > 0 => Some(format!("С{s} · Э{e}")),
        _ => None,
    };
    pair(&item["last"]).or_else(|| pair(item))
}

/// Primary Home history parser from CUB `/api/history/list?page=1&group=card`.
fn parse_watch_history(v: &Value) -> Vec<Tile> {
    let mut rows: Vec<(u64, usize, String, String, String, String, Value)> = v["history"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(pos, item)| {
            let watched_at = item["watched_at"]
                .as_u64()
                .or_else(|| item["first_at"].as_u64())
                .unwrap_or(0);
            let raw_id = item["card_id"].as_str().unwrap_or_default();
            let (prefix_method, stripped) = strip_card_id_prefix(raw_id);
            let fallback_method = item["card_type"].as_str().or(prefix_method);
            let fallback_id = (!stripped.is_empty())
                .then(|| json!(stripped))
                .or_else(|| item["card_id"].as_i64().map(|n| json!(n)));
            let card = clean_card_value(
                &item["card"],
                fallback_method,
                fallback_id,
                item["card_title"].as_str(),
                item["card_poster"].as_str(),
            )?;
            let method = card_method(&card).to_string();
            let id = card_id(&card)?;
            let title = card_title(&card, &method);
            let note = [history_episode_note(item), format_watch_date(watched_at)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
            let note = if note.is_empty() { "История".into() } else { note };
            Some((watched_at, pos, id, method, title, note, card))
        })
        .collect();
    // Sort strictly newest watched_at first; keep server order on ties.
    rows.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut seen = HashSet::new();
    let mut out = vec![];
    for (_, _, id, method, title, note, card) in rows {
        if !seen.insert(format!("{method}:{id}")) {
            continue;
        }
        out.push(make_tile(id, method, title, &note, card));
        if out.len() >= MAX_ITEMS {
            break;
        }
    }
    out
}

/// Fallback Home history builder from `bookmarks/dump` using only `type == "history"`.
fn build_tiles_from_history(bookmarks: &[ParsedBookmark]) -> Vec<Tile> {
    let mut ranked: Vec<(usize, &ParsedBookmark)> = bookmarks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind == "history")
        .collect();
    // Sort strictly by timestamp desc; break ties (e.g. time == 0) in reverse dump order like Lampa.
    ranked.sort_by(|a, b| b.1.time.cmp(&a.1.time).then(b.0.cmp(&a.0)));
    let mut seen = HashSet::new();
    let mut out = vec![];
    for (_, b) in ranked {
        let key = format!("{}:{}", b.method, b.id);
        if !seen.insert(key) {
            continue;
        }
        let label = bookmark_genre(&b.kind).unwrap_or("История");
        out.push(make_tile(
            b.id.clone(),
            b.method.clone(),
            b.title.clone(),
            label,
            b.card.clone(),
        ));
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
        let Some(label) = favorite_shelf_label(&b.kind) else {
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
        if !entry.1.iter().any(|x| x == &label) {
            entry.1.push(label);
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
            genres.sort_by(|a, b| {
                let pos = |g: &str| {
                    FAVORITE_CATEGORIES
                        .iter()
                        .position(|(_, label)| *label == g)
                        .unwrap_or(usize::MAX)
                };
                pos(a).cmp(&pos(b)).then_with(|| a.cmp(b))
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
                format!("{:015}", b.time),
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
    let mut tiles = match cfg.get("history/list?page=1&group=card") {
        Ok(v) => parse_watch_history(&v),
        Err(e) => {
            crate::sdl::log(&format!("lampa history/list: {e}"));
            vec![]
        }
    };
    if tiles.is_empty() {
        let dump = cfg.get("bookmarks/dump")?;
        let bookmarks = parse_bookmarks(&dump);
        tiles = build_tiles_from_history(&bookmarks);
    }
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
            } else if let Some(bytes) = download_img(raw_card, &["w342", "w300"]) {
                if std::fs::write(&full, bytes).is_ok() {
                    t.card = Some(path);
                }
            }
        }
    }
    save_tiles(root, &tiles);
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

struct TrendEntry {
    score: usize,
    id: String,
    method: String,
    title: String,
    card: Value,
    genres: Vec<String>,
}

fn parse_trend_results(shelves: &[(&str, Value)]) -> Vec<Title> {
    let mut order: Vec<String> = vec![];
    let mut by_key: HashMap<String, TrendEntry> = HashMap::new();
    for (label, json) in shelves {
        let is_tv_shelf = label.to_lowercase().contains("сериал");
        for (rank, raw_card) in json["results"].as_array().into_iter().flatten().enumerate() {
            let fallback_method = Some(if is_tv_shelf { "tv" } else { "movie" });
            let Some(card) = clean_card_value(raw_card, fallback_method, None, None, None) else {
                continue;
            };
            let method = card_method(&card).to_string();
            let Some(id) = card_id(&card) else { continue };
            let title = card_title(&card, &method);
            let key = format!("{method}:{id}");
            let score = 999_999usize.saturating_sub(rank);
            let entry = by_key.entry(key.clone()).or_insert_with(|| {
                order.push(key);
                TrendEntry {
                    score,
                    id,
                    method,
                    title,
                    card,
                    genres: vec![],
                }
            });
            if score > entry.score {
                entry.score = score;
            }
            if !entry.genres.iter().any(|g| g == label) {
                entry.genres.push((*label).to_string());
            }
        }
    }
    order
        .into_iter()
        .filter_map(|k| by_key.remove(&k))
        .map(|entry| {
            let TrendEntry {
                score,
                id,
                method,
                title,
                card,
                mut genres,
            } = entry;
            genres.sort_by_key(|g| {
                TREND_CATEGORIES
                    .iter()
                    .position(|(_, label)| label == g)
                    .unwrap_or(usize::MAX)
            });
            let year = card["release_date"]
                .as_str()
                .or_else(|| card["first_air_date"].as_str())
                .and_then(|d| d.get(..4))
                .unwrap_or_default()
                .to_string();
            let rating = card["vote_average"].as_f64().unwrap_or(0.0);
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
            let poster = card["poster_path"].as_str().filter(|s| !s.is_empty()).map(String::from);
            let backdrop = card["backdrop_path"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from);
            let tmdb_key = id
                .bytes()
                .all(|x| x.is_ascii_digit())
                .then(|| format!("tmdb{}{}", if method == "tv" { "tv" } else { "m" }, id));
            Title::from_lampa(
                format!("{method}:{id}"),
                title,
                format!("{score:06}"),
                parts.join("   ·   "),
                card["overview"].as_str().unwrap_or_default().to_string(),
                0.0,
                false,
                rating as f32,
                genres,
                poster,
                backdrop,
                tmdb_key,
                card,
            )
        })
        .collect()
}

fn fetch_trends(cfg: &Config) -> Vec<Title> {
    let mut shelves = vec![];
    for (path, label) in TREND_CATEGORIES {
        match cfg.get_catalog(path) {
            Ok(v) => shelves.push((label, v)),
            Err(e) => crate::sdl::log(&format!("lampa trends ({label}): {e}")),
        }
    }
    parse_trend_results(&shelves)
}

/// Library tab loader matching `library::spawn`.
pub fn libraries(root: &str, cfg: &Config, force: bool, send: &dyn Fn(Got) -> bool) -> Result<(), String> {
    let has_trends = library::cached_views(root, LAMPA)
        .iter()
        .any(|v| v.id == TRENDS_VIEW_ID)
        && !library::cached_titles(root, LAMPA, TRENDS_VIEW_ID).is_empty();
    if !force && library::fresh(root, LAMPA) && has_trends {
        return Ok(());
    }
    let views = vec![
        View {
            id: VIEW_ID.into(),
            name: VIEW_NAME.into(),
            server: String::new(),
        },
        View {
            id: TRENDS_VIEW_ID.into(),
            name: TRENDS_VIEW_NAME.into(),
            server: String::new(),
        },
    ];
    let fav_res = cfg
        .get("bookmarks/dump")
        .map(|dump| build_library(&parse_bookmarks(&dump)));
    let mut trend_titles = fetch_trends(cfg);
    if trend_titles.is_empty() {
        trend_titles = library::cached_titles(root, LAMPA, TRENDS_VIEW_ID);
    }
    let fav_titles = match fav_res {
        Ok(list) => list,
        Err(e) => {
            if trend_titles.is_empty() {
                return Err(e);
            }
            crate::sdl::log(&format!("lampa favorites: {e}"));
            library::cached_titles(root, LAMPA, VIEW_ID)
        }
    };
    library::save_views(root, LAMPA, &views)?;
    library::save_titles(root, LAMPA, VIEW_ID, &fav_titles)?;
    library::save_titles(root, LAMPA, TRENDS_VIEW_ID, &trend_titles)?;
    library::mark_refreshed(root, LAMPA)?;
    let _ = send(Got::Views(views));
    let _ = send(Got::Titles(VIEW_ID.into(), fav_titles, library::Source::Lampa));
    let _ = send(Got::Titles(TRENDS_VIEW_ID.into(), trend_titles, library::Source::Lampa));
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
        let tiles = build_tiles_from_history(&parsed);
        assert_eq!(tiles.len(), 1);
        assert_eq!(tiles[0].id, "1");
        assert!(tiles[0].bg_raw.is_none());
        assert_eq!(tiles[0].card_raw.as_deref(), Some("/p1.jpg"));
    }

    #[test]
    fn watch_history_strips_prefix_sorts_dedups_and_caps_at_15() {
        let mut history = vec![
            json!({
                "card_id": "movie_1403676",
                "card_type": "movie",
                "watched_at": 1000,
                "card": { "id": 1403676, "title": "Код сна", "poster_path": "/p1.jpg" }
            }),
            json!({
                "card_id": "tv_275593",
                "card_type": "tv",
                "watched_at": 5000,
                "last": { "season": 1, "episode": 4 },
                "season": 1,
                "episode": 2,
                "card": { "id": 275593, "name": "Мисс Инкогнито", "backdrop_path": "/b2.jpg", "poster_path": "/p2.jpg" }
            }),
            json!({
                "card_id": "tv_275593",
                "card_type": "tv",
                "watched_at": 2000,
                "card": { "id": 275593, "name": "Мисс Инкогнито" }
            }),
            json!({
                "card_id": "tv_95396",
                "card_type": "tv",
                "watched_at": 3000,
                "season": 2,
                "episode": 3,
                "card": { "id": 95396, "name": "Разделение" }
            }),
        ];
        for i in 0..20 {
            history.push(json!({
                "card_id": format!("movie_{}", 9000 + i),
                "card_type": "movie",
                "watched_at": 100 + i,
                "card": { "title": format!("Фильм {i}") }
            }));
        }
        let tiles = parse_watch_history(&json!({ "history": history }));
        assert_eq!(tiles.len(), MAX_ITEMS);
        assert_eq!(tiles.len(), 15);
        assert_eq!(tiles[0].id, "275593");
        assert_eq!(tiles[0].method, "tv");
        assert_eq!(tiles[0].bg_raw.as_deref(), Some("/b2.jpg"));
        assert!(tiles[0].sub.contains("С1 · Э4"));
        assert_eq!(tiles[1].id, "95396");
        assert!(tiles[1].sub.contains("С2 · Э3"));
        assert_eq!(tiles[2].id, "1403676");
        assert!(tiles[2].bg_raw.is_none());
        assert_eq!(tiles[2].card_raw.as_deref(), Some("/p1.jpg"));
        let item = tiles[2].item(DEFAULT_APP);
        assert_eq!(item.id, "lampa.tv");
        assert_eq!(item.key, "lampa:movie:1403676");
        assert_eq!(item.params.unwrap()["lampaCard"]["method"], "movie");
    }

    #[test]
    fn fallback_history_ignores_favorites_and_caps_at_15() {
        let mut bookmarks = vec![
            json!({ "id": 10, "type": "book", "time": 9999, "data": { "id": 1, "title": "Закладка" } }),
            json!({ "id": 11, "type": "wath", "time": 9998, "data": { "id": 2, "title": "Позже" } }),
            json!({ "id": 12, "type": "look", "time": 9997, "data": { "id": 3, "title": "Смотрю" } }),
            json!({ "id": 13, "type": "history", "time": 0, "card_id": 50, "card_type": "movie", "card_title": "Старый" }),
            json!({ "id": 14, "type": "history", "time": 0, "card_id": 51, "card_type": "movie", "card_title": "Позже в дампе" }),
        ];
        for i in 0..20 {
            bookmarks.push(json!({
                "id": 100 + i,
                "type": "history",
                "time": 1000 + i,
                "card_id": 600 + i,
                "card_type": "movie",
                "card_title": format!("История {i}")
            }));
        }
        let tiles = build_tiles_from_history(&parse_bookmarks(&json!({ "bookmarks": bookmarks })));
        assert_eq!(tiles.len(), 15);
        assert_eq!(tiles[0].id, "619");
        assert!(tiles.iter().all(|t| !["1", "2", "3"].contains(&t.id.as_str())));
    }

    #[test]
    fn watch_date_and_trends_parsing() {
        let date = format_watch_date(1_797_599_208_377).unwrap();
        assert!(date.contains("дек."), "unexpected date: {date}");
        let hist = parse_watch_history(&json!({
            "history": [{
                "card_id": "tv_275593",
                "card_type": "tv",
                "watched_at": 1_797_599_208_377u64,
                "card": { "id": 275593, "name": "Мисс Инкогнито", "first_air_date": "2025-09-01" }
            }]
        }));
        assert!(hist[0].sub.contains("дек."));
        assert!(hist[0].sub.contains("2025"));

        let shelves = vec![
            (
                "Фильмы в тренде",
                json!({
                    "results": [
                        { "id": 100, "title": "Первый", "release_date": "2026-12-01", "vote_average": 7.5, "poster_path": "/p1.jpg", "backdrop_path": "/b1.jpg" },
                        { "id": 101, "title": "Второй", "release_date": "2026-11-01", "vote_average": 8.0 }
                    ]
                }),
            ),
            (
                "Сериалы в тренде",
                json!({
                    "results": [
                        { "id": 200, "name": "Сериал", "first_air_date": "2026-10-01" }
                    ]
                }),
            ),
            (
                "Популярное",
                json!({
                    "results": [
                        { "id": 101, "title": "Второй", "release_date": "2026-11-01" }
                    ]
                }),
            ),
        ];
        let titles = parse_trend_results(&shelves);
        assert_eq!(titles.len(), 3);
        let first = titles.iter().find(|t| t.id == "movie:100").unwrap();
        assert_eq!(first.key.as_deref(), Some("tmdbm100"));
        assert_eq!(first.genres(), &["Фильмы в тренде".to_string()]);
        let dup = titles.iter().find(|t| t.id == "movie:101").unwrap();
        assert_eq!(dup.genres(), &["Фильмы в тренде".to_string(), "Популярное".to_string()]);
        let tv = titles.iter().find(|t| t.id == "tv:200").unwrap();
        assert_eq!(tv.key.as_deref(), Some("tmdbtv200"));
        assert_eq!(tv.lampa_card.as_ref().unwrap()["method"], "tv");
    }

    #[test]
    fn library_includes_custom_cub_folders_and_excludes_history() {
        let dump = json!({
            "bookmarks": [
                { "type": "history", "time": 300, "data": { "id": 1, "title": "Только история" } },
                { "type": "Сериалы", "time": 250, "data": { "id": 2, "name": "Тестовый сериал" } },
                { "type": "Фильмы", "time": 200, "data": { "id": 3, "title": "Тестовый фильм" } },
                { "type": "book", "time": 260, "data": { "id": 2, "name": "Тестовый сериал" } },
                { "type": " ", "time": 100, "data": { "id": 4, "title": "Пустая папка" } }
            ]
        });
        let lib = build_library(&parse_bookmarks(&dump));
        assert_eq!(lib.len(), 2);
        let series = lib.iter().find(|t| t.id == "tv:2").unwrap();
        assert_eq!(series.genres(), &["Закладки".to_string(), "Сериалы".to_string()]);
        let movie = lib.iter().find(|t| t.id == "movie:3").unwrap();
        assert_eq!(movie.genres(), &["Фильмы".to_string()]);
    }

    #[test]
    fn img_url_uses_expected_tmdb_sizes() {
        assert_eq!(img_url("/abc.jpg", false), "https://imagetmdb.com/t/p/w300/abc.jpg");
        assert_eq!(img_url("abc.jpg", true), "https://imagetmdb.com/t/p/w1280/abc.jpg");
    }
}
