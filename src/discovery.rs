use crate::{data::DIR, net};
use minreq::Method::{Get, Post, Put};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub const TAB: &str = "discover";
pub const CONFIG: &str = "discovery.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key(pub bool, pub u64);

impl Key {
    pub fn library(key: &str) -> Option<Self> {
        let (tv, id) = key
            .strip_prefix("tmdbtv")
            .map_or_else(|| Some((false, key.strip_prefix("tmdbm")?)), |s| Some((true, s)))?;
        Some(Self(tv, positive(id.parse().ok()?)?))
    }

    pub fn library_key(self) -> String {
        format!("tmdb{}{}", if self.0 { "tv" } else { "m" }, self.1)
    }

    fn kind(self) -> &'static str {
        if self.0 {
            "tv"
        } else {
            "movie"
        }
    }
}

fn positive(n: u64) -> Option<u64> {
    (n > 0).then_some(n)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Missing,
    Pending,
    Processing,
    Partial,
    Available,
}

impl Status {
    fn read(v: &Value) -> Self {
        match v.as_u64() {
            Some(2) => Self::Pending,
            Some(3) => Self::Processing,
            Some(4) => Self::Partial,
            Some(5) => Self::Available,
            _ => Self::Missing,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Missing => "Нет в библиотеке",
            Self::Pending => "Запрошено · ожидание",
            Self::Processing => "Обрабатывается",
            Self::Partial => "Доступны не все сезоны",
            Self::Available => "Доступно",
        }
    }

    pub fn requestable(self) -> bool {
        matches!(self, Self::Missing | Self::Partial)
    }
}

#[derive(Clone)]
pub struct Title {
    pub key: Key,
    pub name: String,
    pub year: String,
    pub overview: String,
    poster: String,
    pub status: Status,
}

impl Title {
    fn read(v: &Value, tv: Option<bool>) -> Option<Self> {
        let tv = match v["mediaType"].as_str() {
            Some("tv") => true,
            Some("movie") => false,
            None => tv?,
            _ => return None,
        };
        if v["adult"] == true {
            return None;
        }
        let name = v[if tv { "name" } else { "title" }].as_str()?.trim();
        if name.is_empty() {
            return None;
        }
        Some(Self {
            key: Key(tv, positive(v["id"].as_u64()?)?),
            name: name.into(),
            year: v[if tv { "firstAirDate" } else { "releaseDate" }]
                .as_str()
                .and_then(|s| s.get(..4))
                .unwrap_or_default()
                .into(),
            overview: v["overview"].as_str().unwrap_or_default().into(),
            poster: v["posterPath"].as_str().unwrap_or_default().into(),
            status: Status::read(&v["mediaInfo"]["status"]),
        })
    }

    pub fn can_request(&self) -> bool {
        self.status.requestable() || (self.key.0 && self.status != Status::Available)
    }

    pub fn picture(&self) -> Option<String> {
        let p = self.poster.strip_prefix('/')?;
        let stem = p.strip_suffix(".jpg")?;
        if stem.is_empty()
            || stem.len() > 80
            || !stem
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            return None;
        }
        Some(format!("https://image.tmdb.org/t/p/w342/{p}"))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Translation {
    pub name: Option<String>,
    pub overview: Option<String>,
}

pub struct Details {
    pub overview: String,
    pub facts: String,
    pub cast: String,
    pub status: Option<Status>,
}

#[derive(Clone)]
pub struct Row(pub String, pub Vec<Title>);

pub fn clear_legacy_cache(root: &str) {
    let dir = format!("{root}{DIR}/cache");
    for name in ["discovery.json", "discovery.json.tmp"] {
        let _ = std::fs::remove_file(format!("{dir}/{name}"));
    }
    let _ = std::fs::remove_dir_all(format!("{dir}/discover"));
}

#[derive(Clone)]
pub struct Watched {
    id: u64,
    pub key: Key,
    name: String,
    updated: String,
    pub seen: bool,
    pub rating: f64,
}

impl Watched {
    fn read(v: &Value) -> Option<Self> {
        let tv = match v["type"].as_str()? {
            "tmdb_movie" => false,
            "tmdb_tv" => true,
            _ => return None,
        };
        Self::entry(
            Key(tv, positive(v["ids"]["tmdb"].as_u64()?)?),
            v["name"].as_str()?.into(),
            &v["watched"],
        )
    }

    fn entry(key: Key, name: String, v: &Value) -> Option<Self> {
        Some(Self {
            id: positive(v["id"].as_u64()?)?,
            key,
            name,
            updated: v["updatedAt"].as_str().unwrap_or_default().into(),
            seen: v["status"] == "FINISHED",
            rating: v["rating"].as_f64().unwrap_or_default(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Service {
    Seerr,
    Watcharr,
}

impl Service {
    pub const ALL: [Self; 2] = [Self::Seerr, Self::Watcharr];

    pub fn name(self) -> &'static str {
        match self {
            Self::Seerr => "Seerr",
            Self::Watcharr => "Watcharr",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Seerr => "seerr",
            Self::Watcharr => "watcharr",
        }
    }

    pub fn sign_in(self, base: &str, jellyfin: bool, user: &str, password: &str) -> Result<Value, String> {
        match self {
            Self::Seerr => {
                let mut cookies = HashMap::new();
                let mut send = |path: &str, body: Option<&Value>| {
                    let mut headers = Vec::new();
                    let cookie = seerr_cookie(&cookies);
                    if !cookie.is_empty() {
                        headers.push(("Cookie", cookie));
                    }
                    if body.is_some() {
                        headers.push(("Content-Type", "application/json".into()));
                        if let Some(csrf) = cookies.get("XSRF-TOKEN") {
                            headers.push(("X-XSRF-TOKEN", csrf.clone()));
                        }
                    }
                    let (v, added) = net::session_json(&format!("{base}/api/v1{path}"), &headers, body)?;
                    cookies.extend(added);
                    Ok::<_, String>(v)
                };
                send("/status?checkUpdateAvailable=false", None)?;
                let (path, name) = if jellyfin {
                    ("/auth/jellyfin", "username")
                } else {
                    ("/auth/local", "email")
                };
                send(path, Some(&json!({name: user, "password":password})))?;
                let user = send("/auth/me", None)?;
                if user["id"].as_u64().is_none() || cookies.get("connect.sid").is_none_or(String::is_empty) {
                    return Err("No active session returned".into());
                }
                Ok(json!({"url":base,"cookie":seerr_cookie(&cookies),"csrf":cookies.get("XSRF-TOKEN")}))
            }
            Self::Watcharr => {
                let path = if jellyfin { "/api/auth/jellyfin" } else { "/api/auth/" };
                let v = net::authenticated_json(
                    Post,
                    &format!("{base}{path}"),
                    vec![],
                    Some(&json!({"username":user,"password":password})),
                )?;
                let token = v["token"]
                    .as_str()
                    .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
                    .ok_or("No active session returned")?;
                Ok(json!({"url":base,"token":token}))
            }
        }
    }

    pub fn save(self, root: &str, session: Option<Value>) -> Result<(), String> {
        let path = format!("{root}{DIR}/{CONFIG}");
        let failure = "Could not save the profile’s account settings";
        let mut config = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| failure)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(_) => return Err(failure.into()),
        };
        let entries = config.as_object_mut().ok_or(failure)?;
        if let Some(session) = session {
            entries.insert(self.key().into(), session);
        } else {
            entries.remove(self.key());
        }
        std::fs::create_dir_all(format!("{root}{DIR}")).map_err(|_| failure)?;
        crate::data::write_private(&path, config.to_string().as_bytes()).map_err(|_| failure.to_string())
    }
}

fn seerr_cookie(cookies: &HashMap<String, String>) -> String {
    ["connect.sid", "_csrf"]
        .iter()
        .filter_map(|&key| Some(format!("{key}={}", cookies.get(key)?)))
        .collect::<Vec<_>>()
        .join("; ")
}

pub fn server_url(url: &str) -> Option<&str> {
    let base = url.trim().trim_end_matches('/');
    let rest = base.strip_prefix("https://").or_else(|| base.strip_prefix("http://"))?;
    (!rest.starts_with('/')
        && !rest.is_empty()
        && !base.contains(['@', '?', '#', '\\'])
        && !base.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then_some(base)
}

pub struct Server {
    pub base: String,
    header: &'static str,
    token: String,
    csrf: Option<String>,
}

pub struct Config {
    pub seerr: Option<Server>,
    pub watcharr: Option<Server>,
}

impl Config {
    pub fn load(root: &str) -> Option<Self> {
        let v: Value = serde_json::from_slice(&std::fs::read(format!("{root}{DIR}/{CONFIG}")).ok()?).ok()?;
        let server = |key: &str, field: &str, header| {
            let base = server_url(v[key]["url"].as_str()?)?;
            let token = v[key][field].as_str()?;
            (!token.is_empty() && !token.chars().any(char::is_control)).then(|| Server {
                base: base.into(),
                header,
                token: token.into(),
                csrf: v[key]["csrf"]
                    .as_str()
                    .filter(|s| !s.chars().any(char::is_control))
                    .map(str::to_owned),
            })
        };
        let seerr = server("seerr", "cookie", "Cookie");
        let watcharr = server("watcharr", "token", "Authorization");
        (seerr.is_some() || watcharr.is_some()).then_some(Self { seerr, watcharr })
    }

    pub fn server(&self, service: Service) -> Option<&Server> {
        match service {
            Service::Seerr => self.seerr.as_ref(),
            Service::Watcharr => self.watcharr.as_ref(),
        }
    }
}

impl Server {
    fn api(&self, method: minreq::Method, path: &str, body: Option<Value>) -> Result<Value, String> {
        let mut headers = vec![(self.header, self.token.clone())];
        if let Some(csrf) = self.csrf.as_ref().filter(|_| body.is_some()) {
            headers.push(("X-XSRF-TOKEN", csrf.clone()));
        }
        net::authenticated_json(method, &format!("{}{path}", self.base), headers, body.as_ref())
    }

    fn titles(&self, path: &str, kind: Option<bool>) -> Result<Vec<Title>, String> {
        Ok(self.api(Get, path, None)?["results"]
            .as_array()
            .ok_or("Invalid catalog response")?
            .iter()
            .filter_map(|v| Title::read(v, kind))
            .collect())
    }

    pub fn related(&self, key: Key) -> Result<Vec<Title>, String> {
        let path = format!("/api/v1/{}/{}", key.kind(), key.1);
        let mut titles = self.titles(&format!("{path}/recommendations"), Some(key.0))?;
        if titles.len() < 8 {
            titles.extend(self.titles(&format!("{path}/similar"), Some(key.0)).unwrap_or_default());
        }
        titles.retain(|t| t.key != key);
        Ok(titles)
    }

    pub fn discover(&self, seeds: &[(Key, String)], history: &[Watched]) -> Result<Vec<Row>, String> {
        let trending = self.titles("/api/v1/discover/trending?timeWindow=week", None)?;
        let mut rows = vec![];
        let mut watched: Vec<_> = history
            .iter()
            .filter(|w| w.seen && !(0.0 < w.rating && w.rating < 5.0))
            .collect();
        watched.sort_unstable_by(|a, b| (b.rating >= 8.0, &b.updated).cmp(&(a.rating >= 8.0, &a.updated)));
        let rated_low = |key| history.iter().any(|w| w.key == key && 0.0 < w.rating && w.rating < 5.0);
        let mut used = HashSet::new();
        for (key, name) in watched
            .iter()
            .map(|w| (w.key, w.name.as_str()))
            .chain(seeds.iter().map(|(k, n)| (*k, n.as_str())))
            .filter(|(key, name)| !name.is_empty() && !rated_low(*key) && used.insert(*key))
            .take(2)
        {
            if let Ok(titles) = self.related(key) {
                rows.push(Row(format!("Потому что вы смотрели {name}"), titles));
            }
        }
        rows.push(Row("В тренде".into(), trending));
        Ok(rows)
    }

    fn title_details(&self, key: Key, query: &str) -> Result<Value, String> {
        let v = self.api(Get, &format!("/api/v1/{}/{}{query}", key.kind(), key.1), None)?;
        if v["id"].as_u64() != Some(key.1) {
            return Err("Invalid title details".into());
        }
        Ok(v)
    }

    pub fn translation(&self, key: Key, lang: &str) -> Result<Translation, String> {
        let l = crate::lang::LANGS
            .iter()
            .find(|l| l.1 == lang)
            .ok_or("Unknown library language")?;
        let v = self.title_details(key, &format!("?language={}", l.3))?;
        let text = |field: &str, max| {
            let s = v[field].as_str()?.trim();
            (!s.is_empty()).then(|| s.chars().take(max).collect())
        };
        Ok(Translation {
            name: text(if key.0 { "name" } else { "title" }, 180),
            overview: text("overview", 3000),
        })
    }

    pub fn details(&self, key: Key) -> Result<Details, String> {
        let v = self.title_details(key, "")?;
        let names = |field: &Value, limit| {
            field
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| n["name"].as_str().filter(|s| !s.is_empty()))
                .take(limit)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut facts = Vec::new();
        if key.0 {
            if let Some(n) = v["numberOfSeasons"].as_u64().and_then(positive) {
                facts.push(if n == 1 {
                    "1 season".into()
                } else {
                    format!("{n} seasons")
                });
            }
        } else if let Some(n) = v["runtime"].as_u64().and_then(positive) {
            facts.push(format!("{n} min"));
        }
        let genres = names(&v["genres"], 3);
        if !genres.is_empty() {
            facts.push(genres);
        }
        if let Some(score) = v["voteAverage"].as_f64().filter(|&n| n > 0.0 && n <= 10.0) {
            facts.push(format!("TMDB {score:.1}/10"));
        }
        Ok(Details {
            overview: v["overview"].as_str().unwrap_or_default().into(),
            facts: facts.join(" · "),
            cast: names(&v["credits"]["cast"], 4),
            status: v["mediaInfo"]["status"]
                .as_u64()
                .map(|_| Status::read(&v["mediaInfo"]["status"])),
        })
    }

    pub fn seasons(&self, key: Key) -> Result<Vec<(u64, String)>, String> {
        let v = self.api(Get, &format!("/api/v1/tv/{}", key.1), None)?;
        let states = v["mediaInfo"]["seasons"].as_array();
        Ok(v["seasons"]
            .as_array()
            .ok_or("Invalid season list")?
            .iter()
            .filter_map(|s| {
                let number = positive(s["seasonNumber"].as_u64()?)?;
                let available = states
                    .into_iter()
                    .flatten()
                    .any(|v| v["seasonNumber"].as_u64() == Some(number) && !Status::read(&v["status"]).requestable());
                (!available).then(|| {
                    (
                        number,
                        s["name"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map_or_else(|| format!("Season {number}"), str::to_owned),
                    )
                })
            })
            .collect())
    }

    pub fn request(&self, key: Key, season: Option<u64>) -> Result<Status, String> {
        let mut body = json!({"mediaId": key.1, "mediaType": key.kind()});
        if key.0 {
            body["seasons"] = json!([season.ok_or("Select a season first")?]);
        }
        let v = self.api(Post, "/api/v1/request", Some(body))?;
        if v["id"].as_u64().is_none() {
            return Err("Could not confirm request".into());
        }
        Ok(if v["status"] == 2 {
            Status::Processing
        } else {
            Status::Pending
        })
    }

    pub fn history(&self) -> Result<Vec<Watched>, String> {
        let mut history = Vec::new();
        // ponytail: cap the synchronous read per refresh to 2,000 entries; add incremental history for larger accounts.
        for page in 1..=20 {
            let v = self.api(
                Get,
                &format!("/api/watched?page={page}&limit=100&sort=LASTCHANGED&sortDir=desc"),
                None,
            )?;
            history.extend(
                v["results"]
                    .as_array()
                    .ok_or("Invalid Watcharr history")?
                    .iter()
                    .filter_map(Watched::read),
            );
            if v["totalPages"].as_u64().ok_or("Invalid Watcharr pagination")? <= page {
                break;
            }
        }
        Ok(history)
    }

    pub fn record(&self, key: Key, name: String, old: Option<&Watched>, rating: Option<u8>) -> Result<Watched, String> {
        let mut fields = if rating.is_none() || old.is_none() {
            json!({"status":"FINISHED"})
        } else {
            json!({})
        };
        if let Some(rating) = rating {
            fields["rating"] = json!(rating);
        }
        if let Some(old) = old {
            self.api(Put, &format!("/api/watched/{}", old.id), Some(fields))?;
            let mut new = old.clone();
            new.seen |= rating.is_none();
            new.rating = rating.map_or(new.rating, f64::from);
            return Ok(new);
        }
        fields["tmdbId"] = json!(key.1);
        fields["contentType"] = json!(key.kind());
        let v = self.api(Post, "/api/watched", Some(fields))?;
        Watched::entry(key, name, &v).ok_or_else(|| "Could not confirm watched entry".into())
    }
}

pub fn filter(rows: &mut Vec<Row>, owned: &HashMap<Key, bool>, history: &[Watched], hidden: &HashSet<Key>) {
    let watched: HashSet<_> = history.iter().filter(|w| w.seen).map(|w| w.key).collect();
    let mut shown = HashSet::new();
    for row in rows.iter_mut() {
        row.1.retain(|t| {
            t.status != Status::Available
                && !owned.contains_key(&t.key)
                && !watched.contains(&t.key)
                && !hidden.contains(&t.key)
                && shown.insert(t.key)
        });
    }
    rows.retain(|row| !row.1.is_empty());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_excludes_owned_seen_hidden_and_duplicates() {
        let movie = |id| Title::read(&json!({"id":id,"title":"Film","mediaType":"movie"}), None).unwrap();
        let show = Title::read(&json!({"id":1,"name":"Show","mediaType":"tv"}), None).unwrap();
        let seen = Watched::read(
            &json!({"type":"tmdb_movie","ids":{"tmdb":2},"name":"Seen","watched":{"id":45,"status":"FINISHED"}}),
        )
        .unwrap();
        let mut rows = vec![
            Row("First".into(), vec![movie(1), movie(2), movie(3), show.clone()]),
            Row("Second".into(), vec![show, movie(4)]),
        ];
        filter(
            &mut rows,
            &HashMap::from([(Key(false, 1), false)]),
            &[seen],
            &HashSet::from([Key(false, 3)]),
        );
        assert_eq!(
            rows.iter().flat_map(|r| &r.1).map(|t| t.key).collect::<Vec<_>>(),
            [Key(true, 1), Key(false, 4)]
        );
        assert_eq!(Key::library("tmdbtv1"), Some(Key(true, 1)));
        assert_eq!(Key::library("tmdbm0"), None);
        assert!(!Status::read(&json!(3)).requestable());
    }
}
