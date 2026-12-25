//! HTTP and HTTPS requests. Plain HTTP goes through minreq, which has no TLS: this binary carries no TLS
//! library, so HTTPS goes through the TV's own `curl` (with the certificate store of the TV).
use crate::data::DIR;
use crate::sdl::Event;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::SystemTime;

const TMDB_PRIMARY: &str = "https://imagetmdb.com/t/p/";
const TMDB_MIRRORS: [&str; 3] = [
    TMDB_PRIMARY,
    "https://image.tmdb.org/t/p/",
    "https://imagetmdb.cub.red/t/p/",
];
const MAX_SHARED_POSTERS: usize = 120;
const MAX_SHARED_BACKDROPS: usize = 24;
const BATCH_MAX: usize = 4;

fn is_image_cache_file(name: &str) -> bool {
    name.ends_with(".img") || name.ends_with(".img.tmp")
}

/// Total size in bytes of cached images (`.img` and `.img.tmp`) on disk.
pub fn cache_size_bytes(root: &str) -> u64 {
    std::fs::read_dir(format!("{root}{DIR}/cache"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| is_image_cache_file(&e.file_name().to_string_lossy()))
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} Б")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} КБ", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} МБ", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Removes all cached images (`.img` and `.img.tmp`) while keeping JSON lists and auth files intact.
pub fn clear_image_cache(root: &str) -> u64 {
    let mut freed = 0u64;
    for e in std::fs::read_dir(format!("{root}{DIR}/cache"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if !is_image_cache_file(&e.file_name().to_string_lossy()) {
            continue;
        }
        let len = e.metadata().ok().filter(|m| m.is_file()).map_or(0, |m| m.len());
        if std::fs::remove_file(e.path()).is_ok() {
            freed += len;
        }
    }
    freed
}

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Bounds shared TMDB/Lampa poster and backdrop disk caches by modification time (newest kept).
pub fn prune_shared_cache(root: &str) {
    let dir = format!("{root}{DIR}/cache");
    let mut posters: Vec<(SystemTime, std::path::PathBuf)> = vec![];
    let mut backdrops: Vec<(SystemTime, std::path::PathBuf)> = vec![];
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".img") {
            continue;
        }
        let mtime = e
            .metadata()
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::UNIX_EPOCH);
        if name.starts_with("t-p-") || name.starts_with("lmp-p-") {
            posters.push((mtime, e.path()));
        } else if name.starts_with("t-b-") || name.starts_with("lmp-b-") {
            backdrops.push((mtime, e.path()));
        }
    }
    for (mut list, cap) in [(posters, MAX_SHARED_POSTERS), (backdrops, MAX_SHARED_BACKDROPS)] {
        if list.len() > cap {
            list.sort_by_key(|a| std::cmp::Reverse(a.0));
            for (_, path) in list.into_iter().skip(cap) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn url_host(url: &str) -> &str {
    url.split('/').nth(2).unwrap_or_default()
}

fn fetch_picture(url: &str, dead: &mut Vec<String>) -> Option<Vec<u8>> {
    let candidates: Vec<String> = match url.strip_prefix(TMDB_PRIMARY) {
        Some(rest) => TMDB_MIRRORS.iter().map(|m| format!("{m}{rest}")).collect(),
        None => vec![url.to_string()],
    };
    let mut any_http_reply = false;
    for cand in candidates {
        let host = url_host(&cand).to_string();
        if dead.contains(&host) {
            continue;
        }
        match send(&cand, None, &[], 10) {
            Ok(r) if r.status < 400 && !r.body.is_empty() => return Some(r.body),
            Ok(_) => any_http_reply = true,
            Err(_) => dead.push(host),
        }
    }
    if any_http_reply {
        Some(Vec::new())
    } else {
        None
    }
}

fn save_and_notify(root: &str, path: String, res_tx: &Sender<String>, wake: u32, saved_count: &mut usize) -> bool {
    *saved_count += 1;
    if saved_count.is_multiple_of(16) {
        prune_shared_cache(root);
    }
    if res_tx.send(path).is_err() {
        return false;
    }
    unsafe { crate::sdl::SDL_PushEvent(&mut Event::new(wake)) };
    true
}

/// Starts a picture thread: send it the pictures a page shows, as (address, path under `root`) pairs; only the
/// latest list is worked on. Each picture saved comes back as its path, followed by `wake`. A picture the server
/// refuses is saved empty so it is not asked for again; a server that does not answer is skipped until the
/// next list. Same-host HTTPS requests are batched (up to 4) through a single `curl -K -` keep-alive invocation.
pub fn pictures(root: String, wake: u32) -> (Sender<Vec<(String, String)>>, Receiver<String>) {
    let (req_tx, req_rx) = channel::<Vec<(String, String)>>();
    let (res_tx, res_rx) = channel();
    std::thread::spawn(move || {
        prune_shared_cache(&root);
        let (mut todo, mut dead, mut saved_count) = (Vec::<(String, String)>::new(), Vec::<String>::new(), 0usize);
        loop {
            let next = if todo.is_empty() {
                match req_rx.recv() {
                    Ok(l) => Some(l),
                    Err(_) => return,
                }
            } else {
                req_rx.try_recv().ok()
            };
            if let Some(list) = next {
                todo = list;
                todo.reverse();
                dead.clear();
                continue;
            }
            let Some((url, path)) = todo.pop() else { continue };
            let full = format!("{root}{path}");
            if std::path::Path::new(&full).exists() {
                continue;
            }
            let host = url_host(&url).to_string();
            let mut batch = vec![(url, path)];
            if batch[0].0.starts_with("https://") && !dead.contains(&host) {
                let mut rest = Vec::new();
                while batch.len() < BATCH_MAX {
                    let Some((u, p)) = todo.pop() else { break };
                    let p_full = format!("{root}{p}");
                    if std::path::Path::new(&p_full).exists() {
                        continue;
                    }
                    if u.starts_with("https://") && url_host(&u) == host && !batch.iter().any(|(_, bp)| bp == &p) {
                        batch.push((u, p));
                    } else {
                        rest.push((u, p));
                    }
                }
                for item in rest.into_iter().rev() {
                    todo.push(item);
                }
            }
            if batch.len() >= 2 {
                let tmps: Vec<(String, String)> = batch
                    .iter()
                    .map(|(_, p)| {
                        let full = format!("{root}{p}");
                        if let Some(dir) = std::path::Path::new(&full).parent() {
                            let _ = std::fs::create_dir_all(dir);
                        }
                        let tmp = format!("{full}.tmp");
                        (full, tmp)
                    })
                    .collect();
                let specs: Vec<(&str, &str)> = batch
                    .iter()
                    .zip(&tmps)
                    .map(|((u, _), (_, tmp))| (u.as_str(), tmp.as_str()))
                    .collect();
                let statuses = curl_batch(&specs, 10);
                for (((u, p), (full, tmp)), status) in batch.into_iter().zip(tmps).zip(statuses) {
                    let non_empty = std::fs::metadata(&tmp).ok().is_some_and(|m| m.len() > 0);
                    if matches!(status, Some(200..=399)) && non_empty {
                        if std::fs::rename(&tmp, &full).is_ok()
                            && !save_and_notify(&root, p, &res_tx, wake, &mut saved_count)
                        {
                            return;
                        }
                        continue;
                    }
                    let _ = std::fs::remove_file(&tmp);
                    if matches!(status, Some(400..=599)) && !u.starts_with(TMDB_PRIMARY) {
                        let _ = std::fs::write(&full, b"");
                        continue;
                    }
                    if let Some(bytes) = fetch_picture(&u, &mut dead) {
                        if bytes.is_empty() {
                            let _ = std::fs::write(&full, b"");
                        } else if std::fs::write(&full, &bytes).is_ok()
                            && !save_and_notify(&root, p, &res_tx, wake, &mut saved_count)
                        {
                            return;
                        }
                    }
                }
                continue;
            }
            let (url, path) = batch.pop().unwrap();
            let full = format!("{root}{path}");
            let Some(bytes) = fetch_picture(&url, &mut dead) else {
                continue;
            };
            if bytes.is_empty() {
                let _ = std::fs::write(&full, b"");
                continue;
            }
            if let Some(dir) = std::path::Path::new(&full).parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if std::fs::write(&full, &bytes).is_ok() && !save_and_notify(&root, path, &res_tx, wake, &mut saved_count) {
                return;
            }
        }
    });
    (req_tx, res_rx)
}

/// A curl config value: quoted, with the escapes curl reads.
fn quote(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
    )
}

/// The config curl reads from stdin, so tokens never show in the process list. The status code is written
/// after the body, on a line of its own.
fn curl_config(url: &str, ua: &str, headers: &[(&str, String)], body: Option<&str>, timeout: u64) -> String {
    let mut c = format!(
        "url = {}\nsilent\nshow-error\nlocation\nconnect-timeout = {}\nmax-time = {timeout}\nuser-agent = {}\nwrite-out = \"\\n%{{http_code}}\"\n",
        quote(url),
        timeout.min(10),
        quote(ua)
    );
    for (k, v) in headers {
        c.push_str(&format!("header = {}\n", quote(&format!("{k}: {v}"))));
    }
    if let Some(b) = body {
        c.push_str(&format!("data-binary = {}\n", quote(b)));
    }
    c
}

fn batch_config(items: &[(&str, &str)], timeout: u64) -> String {
    let mut c = String::new();
    let connect = timeout.min(10);
    for (i, (url, out_path)) in items.iter().enumerate() {
        if i > 0 {
            c.push_str("next\n");
        }
        c.push_str(&format!(
            "url = {}\noutput = {}\nsilent\nshow-error\nlocation\nconnect-timeout = {connect}\nmax-time = {timeout}\nuser-agent = \"tvlauncher\"\nwrite-out = \"%{{http_code}}\\n\"\n",
            quote(url),
            quote(out_path)
        ));
    }
    c
}

/// Fetches multiple URLs in one `curl -K -` invocation (`next` + `output`), compatible with curl 7.61.0
/// keep-alive / HTTP/2 without requiring `--parallel`.
fn curl_batch(items: &[(&str, &str)], timeout: u64) -> Vec<Option<u16>> {
    let config = batch_config(items, timeout);
    let mut child = match Command::new(curl_bin())
        .args(["-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return vec![None; items.len()],
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(config.as_bytes());
    }
    let out = match child.wait_with_output() {
        Ok(o) => o,
        Err(_) => return vec![None; items.len()],
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut codes: Vec<Option<u16>> = text
        .lines()
        .map(|l| l.trim().parse::<u16>().ok().filter(|&c| c > 0))
        .collect();
    codes.resize(items.len(), None);
    codes
}

fn curl_bin() -> &'static str {
    ["/usr/bin/curl", "/bin/curl", "/usr/local/bin/curl"]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
        .unwrap_or("curl")
}

/// The answer whatever its status (the OAuth endpoints answer 4xx with a JSON reason), or what curl said
/// when there was no answer at all.
pub fn curl(
    url: &str,
    ua: &str,
    headers: &[(&str, String)],
    body: Option<&str>,
    timeout: u64,
) -> Result<Reply, String> {
    curl_with(&curl_config(url, ua, headers, body, timeout))
}

fn curl_with(config: &str) -> Result<Reply, String> {
    let mut child = Command::new(curl_bin())
        .args(["-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(config.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(why.lines().next().unwrap_or("curl failed").to_string());
    }
    let n = out.stdout.len();
    let status = n
        .checked_sub(3)
        .and_then(|i| std::str::from_utf8(&out.stdout[i..]).ok())
        .and_then(|s| s.parse().ok())
        .ok_or("curl gave no status")?;
    Ok(Reply {
        status,
        body: out.stdout[..n - 4].to_vec(),
    })
}

/// A GET, or a POST of a JSON body, with `headers`, that gives up after `timeout` seconds.
pub fn send(url: &str, post: Option<&str>, headers: &[(&str, String)], timeout: u64) -> Result<Reply, String> {
    if url.starts_with("https://") {
        let mut h = headers.to_vec();
        if post.is_some() {
            h.push(("Content-Type", "application/json".into()));
        }
        return curl(url, "tvlauncher", &h, post, timeout);
    }
    let req = match post {
        Some(b) => minreq::post(url)
            .with_header("Content-Type", "application/json")
            .with_body(b),
        None => minreq::get(url),
    };
    let r = headers
        .iter()
        .fold(req, |r, (k, v)| r.with_header(*k, v.clone()))
        .with_timeout(timeout)
        .send()
        .map_err(|e| e.to_string())?;
    Ok(Reply {
        status: r.status_code as u16,
        body: r.into_bytes(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn config_quotes_what_it_must() {
        let c = curl_config("https://x/y", "ua", &[("A", "b\"c".into())], Some("{\"k\":\"v\"}"), 7);
        assert!(c.contains("header = \"A: b\\\"c\"\n"));
        assert!(c.contains("data-binary = \"{\\\"k\\\":\\\"v\\\"}\"\n"));
        assert!(c.contains("max-time = 7\n"));
    }

    #[test]
    fn curl_gives_status_and_body_and_posts() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            s.write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 9\r\nConnection: close\r\n\r\nhi\nthere\n")
                .unwrap();
            req
        });
        let r = curl(
            &format!("http://127.0.0.1:{port}/p"),
            "ua",
            &[("X-T", "1".into())],
            Some("{}"),
            5,
        )
        .unwrap();
        assert_eq!((r.status, r.body.as_slice()), (201, &b"hi\nthere\n"[..]));
        let req = t.join().unwrap();
        assert!(req.starts_with("POST /p "), "{req}");
        assert!(req.contains("X-T: 1"));
    }

    #[test]
    fn prune_shared_cache_evicts_oldest_beyond_caps() {
        let dir = std::env::temp_dir().join(format!("tvl-cache-{}", std::process::id()));
        let root = dir.to_str().unwrap();
        let cache = format!("{root}{DIR}/cache");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&cache).unwrap();
        for i in 0..125 {
            let p = format!("{cache}/t-p-{i}.img");
            std::fs::write(&p, b"x").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        for i in 0..27 {
            let p = format!("{cache}/t-b-{i}.img");
            std::fs::write(&p, b"x").unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        std::fs::write(format!("{cache}/lampa-b-1.img"), b"keep").unwrap();
        std::fs::write(format!("{cache}/lmp-lampa.json"), b"[]").unwrap();
        prune_shared_cache(root);
        let names: Vec<String> = std::fs::read_dir(&cache)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        let posters = names.iter().filter(|n| n.starts_with("t-p-")).count();
        let bgs = names.iter().filter(|n| n.starts_with("t-b-")).count();
        assert_eq!(posters, 120);
        assert_eq!(bgs, 24);
        assert!(names.contains(&"t-p-124.img".into()));
        assert!(!names.contains(&"t-p-0.img".into()));
        assert!(names.contains(&"lampa-b-1.img".into()));
        assert!(names.contains(&"lmp-lampa.json".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_size_format_and_clear_keeps_json() {
        let dir = std::env::temp_dir().join(format!("tvl-clear-{}", std::process::id()));
        let root = dir.to_str().unwrap();
        let cache = format!("{root}{DIR}/cache");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(format!("{cache}/a.img"), vec![1u8; 512]).unwrap();
        std::fs::write(format!("{cache}/b.img.tmp"), vec![2u8; 512]).unwrap();
        std::fs::write(format!("{cache}/apps.json"), b"[]").unwrap();
        assert_eq!(cache_size_bytes(root), 1024);
        assert_eq!(format_bytes(512), "512 Б");
        assert_eq!(format_bytes(2048), "2.0 КБ");
        assert_eq!(format_bytes(2 * 1024 * 1024), "2.0 МБ");
        let freed = clear_image_cache(root);
        assert_eq!(freed, 1024);
        assert_eq!(cache_size_bytes(root), 0);
        assert!(std::path::Path::new(&format!("{cache}/apps.json")).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn curl_batch_fetches_multiple_urls_and_reports_statuses() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            for _ in 0..3 {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap();
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.starts_with("GET /ok1 ") {
                    "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\none"
                } else if req.starts_with("GET /miss ") {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\ntwo"
                };
                s.write_all(resp.as_bytes()).unwrap();
            }
        });
        let dir = std::env::temp_dir().join(format!("tvl-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let f1 = dir.join("1.img").to_string_lossy().into_owned();
        let f2 = dir.join("2.img").to_string_lossy().into_owned();
        let f3 = dir.join("3.img").to_string_lossy().into_owned();
        let u1 = format!("http://127.0.0.1:{port}/ok1");
        let u2 = format!("http://127.0.0.1:{port}/miss");
        let u3 = format!("http://127.0.0.1:{port}/ok2");
        let statuses = curl_batch(&[(&u1, &f1), (&u2, &f2), (&u3, &f3)], 5);
        t.join().unwrap();
        assert_eq!(statuses, [Some(200), Some(404), Some(200)]);
        assert_eq!(std::fs::read(&f1).unwrap(), b"one");
        assert_eq!(std::fs::read(&f3).unwrap(), b"two");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
