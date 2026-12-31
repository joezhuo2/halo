use crate::command::Command;
use crate::ui;
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

const EVENTS: &str = "/__halo_live";
const SCRIPT: &str = "<script>(()=>{const s=new EventSource('/__halo_live');s.onmessage=e=>{if(e.data!=='css')return location.reload();for(const l of document.querySelectorAll('link[rel=\"stylesheet\"]')){const u=new URL(l.href);u.searchParams.set('_halo',Date.now());l.href=u.href}}})();</script>";
const MAX_FILES: usize = 20_000;

type Clients = Arc<Mutex<Vec<TcpStream>>>;
type Stamps = HashMap<PathBuf, (SystemTime, u64)>;

pub struct Server {
    pub port: u16,
    pub root: PathBuf,
    host: String,
    shared: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    poke: Arc<AtomicBool>,
    clients: Clients,
    threads: Vec<JoinHandle<()>>,
}

impl Server {
    pub fn start(root: &Path, host: &str, port: u16, ignore: Vec<String>, full_reload: bool) -> io::Result<Self> {
        let canonical = root.canonicalize()?;
        let host = if host.trim().is_empty() { "127.0.0.1" } else { host.trim() };
        let mut last = None;
        let listener = (0..=20).filter_map(|i| port.checked_add(i)).find_map(|p| TcpListener::bind((host, p)).map_err(|e| last = Some(e)).ok());
        let listener = listener.ok_or_else(|| last.unwrap_or_else(|| io::Error::other("no free port")))?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let (stop, poke, clients) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)), Clients::default());
        let shared = Arc::new(Mutex::new(vec![]));
        let accept = {
            let (root, stop, clients, names) = (canonical.clone(), stop.clone(), clients.clone(), (host.to_owned(), shared.clone()));
            std::thread::spawn(move || accept_loop(listener, root, names, stop, clients))
        };
        {
            let (stop, poke, clients) = (stop.clone(), poke.clone(), clients.clone());
            std::thread::spawn(move || watch_loop(canonical, ignore, full_reload, stop, poke, clients));
        }
        Ok(Self { port, root: root.to_path_buf(), host: host.to_owned(), shared, stop, poke, clients, threads: vec![accept] })
    }

    pub fn poke(&self) {
        self.poke.store(true, Relaxed);
    }

    pub fn share<'a>(&self, urls: impl Iterator<Item = &'a str>) {
        *self.shared.lock().unwrap() = urls.filter_map(|u| Some(host_name(u.split("://").nth(1)?.split('/').next()?).to_owned())).collect();
    }

    pub fn url(&self, path: &Path) -> String {
        let host = if self.host == "0.0.0.0" { "127.0.0.1" } else { &self.host };
        let rel = path.strip_prefix(&self.root).map(|r| r.components().map(|c| encode(&c.as_os_str().to_string_lossy())).collect::<Vec<_>>().join("/")).unwrap_or_default();
        let slash = if !rel.is_empty() && path.is_dir() { "/" } else { "" };
        format!("http://{host}:{}/{rel}{slash}", self.port)
    }

    pub fn lan_url(&self) -> Option<String> {
        if self.host != "0.0.0.0" {
            return None;
        }
        let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect("8.8.8.8:80").ok()?;
        let ip = socket.local_addr().ok()?.ip();
        (!ip.is_unspecified()).then(|| format!("http://{ip}:{}/", self.port))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        for client in self.clients.lock().unwrap().drain(..) {
            let _ = client.shutdown(Shutdown::Both);
        }
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

type Names = (String, Arc<Mutex<Vec<String>>>);

fn host_name(host: &str) -> &str {
    match host.trim().strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => host.trim().split(':').next().unwrap_or_default(),
    }
}

fn allowed(header: &str, names: &Names, listening: Option<IpAddr>) -> bool {
    let name = host_name(header);
    let known = |other: &str| name.eq_ignore_ascii_case(other);
    match name.parse::<IpAddr>() {
        Ok(ip) => ip == Ipv4Addr::LOCALHOST || ip == Ipv6Addr::LOCALHOST || Some(ip) == listening,
        Err(_) => known("localhost") || known(&names.0) || names.1.lock().unwrap().iter().any(|n| known(n)),
    }
}

fn accept_loop(listener: TcpListener, root: PathBuf, names: Names, stop: Arc<AtomicBool>, clients: Clients) {
    while !stop.load(Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let (root, names, stop, clients) = (root.clone(), names.clone(), stop.clone(), clients.clone());
                std::thread::spawn(move || {
                    let peer = stream.try_clone();
                    let kept = handle(stream, &root, &names, &stop, &clients).unwrap_or(false);
                    if let (false, Ok(mut peer)) = (kept, peer) {
                        // closing with unread input resets the connection before the client has read the reply
                        let _ = peer.shutdown(Shutdown::Write);
                        let _ = peer.set_read_timeout(Some(Duration::from_millis(200)));
                        while matches!(peer.read(&mut [0; 512]), Ok(n) if n > 0) {}
                    }
                });
            }
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn handle(mut stream: TcpStream, root: &Path, names: &Names, stop: &AtomicBool, clients: &Mutex<Vec<TcpStream>>) -> io::Result<bool> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?.take(16 * 1024));
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or_default(), parts.next().unwrap_or("/"));
    let (mut range, mut known) = (None, true);
    let listening = stream.local_addr().ok().map(|a| a.ip().to_canonical());
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') && name.trim().eq_ignore_ascii_case("range") {
            range = Some(value.trim().to_owned());
        }
        if let Some((name, value)) = header.split_once(':') && name.trim().eq_ignore_ascii_case("host") {
            known &= allowed(value, names, listening);
        }
    }
    let head = method == "HEAD";
    if !known {
        return respond(&mut stream, "403 Forbidden", "text/plain; charset=utf-8", b"Halo's Live Server answers only to localhost and to the address it listens on.", head, "").map(|_| false);
    }
    if method != "GET" && !head {
        return respond(&mut stream, "405 Method Not Allowed", "text/plain; charset=utf-8", b"Method Not Allowed", head, "").map(|_| false);
    }
    let path = target.split(['?', '#']).next().unwrap_or("/");
    if path == EVENTS {
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nConnection: keep-alive\r\n\r\n: connected\n\n")?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        if !stop.load(Relaxed) {
            clients.lock().unwrap().push(stream);
        }
        return Ok(true);
    }
    let sent = match route(root, path) {
        Reply::NotFound => respond(&mut stream, "404 Not Found", "text/html; charset=utf-8", b"<!doctype html><title>404 Not Found</title><h1>404 Not Found</h1>", head, ""),
        Reply::Redirect(to) => respond(&mut stream, "301 Moved Permanently", "text/plain; charset=utf-8", b"", head, &format!("Location: {to}\r\n")),
        Reply::Html(body) => respond(&mut stream, "200 OK", "text/html; charset=utf-8", &inject(body.as_bytes()), head, ""),
        Reply::File(file) if is_html(&file) => respond(&mut stream, "200 OK", content_type(&file), &inject(&std::fs::read(&file)?), head, ""),
        Reply::File(file) => {
            let mut handle = std::fs::File::open(&file)?;
            let len = handle.metadata()?.len();
            let kind = content_type(&file);
            let (status, start, end) = match range.and_then(|r| byte_range(&r, len)) {
                Some((start, end)) => ("206 Partial Content", start, end + 1),
                None => ("200 OK", 0, len),
            };
            let extra = if start > 0 || end < len { format!("Content-Range: bytes {start}-{}/{len}\r\n", end - 1) } else { String::new() };
            write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n", end - start)?;
            if !head {
                handle.seek(SeekFrom::Start(start))?;
                io::copy(&mut handle.take(end - start), &mut stream)?;
            }
            stream.flush()
        }
    };
    sent.map(|_| false)
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, body: &[u8], head: bool, extra: &str) -> io::Result<()> {
    write!(stream, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n", body.len())?;
    if !head {
        stream.write_all(body)?;
    }
    stream.flush()
}

#[derive(Debug, PartialEq)]
enum Reply {
    File(PathBuf),
    Html(String),
    Redirect(String),
    NotFound,
}

fn route(root: &Path, path: &str) -> Reply {
    let Some(found) = resolve(root, path) else { return Reply::NotFound };
    if !found.is_dir() {
        return Reply::File(found);
    }
    if !path.ends_with('/') {
        return Reply::Redirect(format!("/{}/", path.trim_start_matches(['/', '\\'])));
    }
    match found.join("index.html") {
        index if index.is_file() => Reply::File(index),
        _ => Reply::Html(listing(&found, path)),
    }
}

fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    let decoded = decode(path)?;
    let mut out = root.to_path_buf();
    for part in decoded.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            p if p.contains([':', '\0']) => return None,
            p => out.push(p),
        }
    }
    let real = out.canonicalize().ok()?;
    let inside = real.strip_prefix(root).ok()?;
    (!inside.components().any(|c| hidden(&c.as_os_str().to_string_lossy()))).then_some(real)
}

fn hidden(name: &str) -> bool {
    name.starts_with('.') && name != ".well-known"
}

pub(crate) fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn encode(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn listing(dir: &Path, path: &str) -> String {
    let mut entries: Vec<(String, bool)> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().is_dir())).collect();
    entries.retain(|(name, _)| !hidden(name));
    entries.sort_by_key(|(name, is_dir)| (!is_dir, name.to_lowercase()));
    let title = escape(&decode(path).unwrap_or_default());
    let mut body = format!("<!doctype html><meta charset=\"utf-8\"><title>Index of {title}</title><h1>Index of {title}</h1><ul>");
    if path != "/" {
        body.push_str("<li><a href=\"../\">../</a></li>");
    }
    for (name, is_dir) in entries {
        let slash = if is_dir { "/" } else { "" };
        body.push_str(&format!("<li><a href=\"{}{slash}\">{}{slash}</a></li>", encode(&name), escape(&name)));
    }
    body + "</ul>"
}

fn inject(html: &[u8]) -> Vec<u8> {
    let at = html.windows(7).rposition(|w| w.eq_ignore_ascii_case(b"</body>")).unwrap_or(html.len());
    [&html[..at], SCRIPT.as_bytes(), &html[at..]].concat()
}

fn byte_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let (from, to) = header.strip_prefix("bytes=").filter(|s| !s.contains(','))?.split_once('-')?;
    let last = len.checked_sub(1)?;
    let (start, end) = match (from.trim(), to.trim()) {
        ("", n) => (len.saturating_sub(n.parse().ok()?), last),
        (s, "") => (s.parse().ok()?, last),
        (s, e) => (s.parse().ok()?, e.parse::<u64>().ok()?.min(last)),
    };
    (start <= end).then_some((start, end))
}

pub fn is_html(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref().unwrap_or_default() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn scan(root: &Path, ignore: &[String]) -> Stamps {
    let mut out = Stamps::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if out.len() >= MAX_FILES {
                return out;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            if ignore.iter().any(|p| *p == name || crate::glob::glob_match(p, &rel)) {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => stack.push(path),
                Ok(_) => {
                    if let Ok(meta) = entry.metadata() {
                        out.insert(path, (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len()));
                    }
                }
                Err(_) => {}
            }
        }
    }
    out
}

fn changes(old: &Stamps, new: &Stamps) -> Vec<PathBuf> {
    let changed = new.iter().filter(|(p, s)| old.get(*p) != Some(s)).map(|(p, _)| p.clone());
    changed.chain(old.keys().filter(|p| !new.contains_key(*p)).cloned()).collect()
}

fn event(changed: &[PathBuf], full_reload: bool) -> &'static str {
    let css = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("css"));
    if !full_reload && changed.iter().all(css) { "css" } else { "reload" }
}

fn broadcast(clients: &Mutex<Vec<TcpStream>>, message: &str) {
    clients.lock().unwrap().retain_mut(|c| c.write_all(message.as_bytes()).and_then(|_| c.flush()).is_ok());
}

fn watch_loop(root: PathBuf, ignore: Vec<String>, full_reload: bool, stop: Arc<AtomicBool>, poke: Arc<AtomicBool>, clients: Clients) {
    let mut known = scan(&root, &ignore);
    let (mut scanned, mut pinged, mut gap) = (Instant::now(), Instant::now(), Duration::from_millis(400));
    while !stop.load(Relaxed) {
        std::thread::sleep(Duration::from_millis(100));
        if pinged.elapsed() >= Duration::from_secs(15) {
            pinged = Instant::now();
            broadcast(&clients, ": ping\n\n");
        }
        if !poke.swap(false, Relaxed) && (scanned.elapsed() < gap || clients.lock().unwrap().is_empty()) {
            continue;
        }
        let began = Instant::now();
        let now = scan(&root, &ignore);
        scanned = Instant::now();
        gap = (began.elapsed() * 10).max(Duration::from_millis(400));
        let mut changed = changes(&known, &now);
        if changed.is_empty() {
            continue;
        }
        std::thread::sleep(Duration::from_millis(100));
        let later = scan(&root, &ignore);
        changed.extend(changes(&now, &later));
        known = later;
        if !stop.load(Relaxed) {
            broadcast(&clients, &format!("data: {}\n\n", event(&changed, full_reload)));
        }
    }
}

impl crate::app::Halo {
    pub(crate) fn live_command(&mut self, cmd: Command) {
        let target = match cmd {
            Command::StopLiveServer => {
                ui::notify_info(if self.live.take().is_some() { "Live Server stopped." } else { "Live Server is not running." });
                return;
            }
            Command::OpenWithLiveServerAt(path) => Some(path),
            _ => self.editors.active_path().filter(|p| is_html(p)),
        };
        let folder = target.as_deref().map(|t| if t.is_dir() { t.to_path_buf() } else { t.parent().map(Path::to_path_buf).unwrap_or_default() });
        let Some(root) = self.session.workspace.first().or(folder) else {
            ui::notify_info("Open a folder or an HTML file to start Live Server.");
            return;
        };
        if let Some(target) = target.as_deref().filter(|t| !t.starts_with(&root)) {
            ui::notify_warning(format!("{} is not inside {}, the folder Live Server serves.", target.display(), root.display()));
            return;
        }
        if self.live.as_ref().is_some_and(|l| l.root != root) {
            self.live = None;
        }
        if self.live.is_none() {
            let s = &self.settings;
            match Server::start(&root, &s.live_host, s.live_port, s.live_ignore_files.clone(), s.live_full_reload) {
                Ok(server) => {
                    let lan = server.lan_url().map(|url| format!(" Other devices on the network can open {url}")).unwrap_or_default();
                    ui::notify_info(format!("Live Server is running at {} (port {}).{lan}", server.url(&root), server.port));
                    self.live = Some(server);
                }
                Err(error) => return ui::notify_error(format!("Live Server could not start: {error}")),
            }
        }
        if let Some(server) = self.live.as_ref().filter(|_| !self.settings.live_no_browser) {
            ui::open_url(&server.url(target.as_deref().unwrap_or(&root)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-live-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn content_types() {
        for (file, kind) in [("a.HTML", "text/html; charset=utf-8"), ("a.mjs", "text/javascript; charset=utf-8"), ("a.css", "text/css; charset=utf-8"), ("a.woff2", "font/woff2"), ("a.wasm", "application/wasm"), ("a.svg", "image/svg+xml"), ("a.map", "application/json; charset=utf-8"), ("a.mp4", "video/mp4"), ("a.bin", "application/octet-stream")] {
            assert_eq!(content_type(Path::new(file)), kind, "{file}");
        }
    }

    #[test]
    fn traversal_is_refused() {
        let base = temp("traversal");
        let root = base.join("site");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(base.join("secret.txt"), "x").unwrap();
        std::fs::write(root.join("sub").join("ok.txt"), "x").unwrap();
        assert_eq!(resolve(&root, "/sub/ok.txt"), Some(root.join("sub").join("ok.txt")));
        assert_eq!(resolve(&root, "/sub/%6Fk.txt"), Some(root.join("sub").join("ok.txt")));
        let secret = base.join("secret.txt").to_string_lossy().replace('\\', "/");
        for attack in ["/../secret.txt", "/sub/../../secret.txt", "/%2e%2e/secret.txt", "/%2E%2E%2fsecret.txt", "/..\\secret.txt", "/sub\\..\\..\\secret.txt", "/%5c..%5csecret.txt", format!("/{secret}").as_str(), format!("//{secret}").as_str(), "/C:/Windows/win.ini", "/C:%5CWindows%5Cwin.ini", "/etc/passwd", "/%00", "/%zz"] {
            assert_eq!(resolve(&root, attack), None, "{attack}");
            assert_eq!(route(&root, attack), Reply::NotFound, "{attack}");
        }
        assert_eq!(route(&root, "//evil.example"), Reply::NotFound);
        assert_eq!(route(&root, "/\\sub"), Reply::Redirect("/sub/".into()));
        for dir in [".git", ".well-known"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("config"), "x").unwrap();
        }
        std::fs::write(root.join(".env"), "x").unwrap();
        for hidden in ["/.env", "/%2Eenv", "/.git/config", "/.git/", "/.git"] {
            assert_eq!(route(&root, hidden), Reply::NotFound, "{hidden}");
        }
        assert!(matches!(route(&root, "/.well-known/config"), Reply::File(_)));
        let Reply::Html(list) = route(&root, "/") else { panic!() };
        assert!(!list.contains(".git") && !list.contains(".env") && list.contains(".well-known"), "{list}");
    }

    #[test]
    fn index_and_listing() {
        let root = temp("index");
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join("app").join("index.html"), "<p>hi</p>").unwrap();
        std::fs::write(root.join("docs").join("a b.txt"), "x").unwrap();
        assert_eq!(route(&root, "/app/"), Reply::File(root.join("app").join("index.html")));
        assert_eq!(route(&root, "/app"), Reply::Redirect("/app/".into()));
        let Reply::Html(list) = route(&root, "/docs/") else { panic!() };
        assert!(list.contains("<a href=\"a%20b.txt\">a b.txt</a>") && list.contains("href=\"../\""), "{list}");
        let Reply::Html(top) = route(&root, "/") else { panic!() };
        assert!(top.find("app/").unwrap() < top.find("docs/").unwrap() && !top.contains("../"), "{top}");
    }

    #[test]
    fn script_injection_and_ranges() {
        let with = inject(b"<html><BODY>x</Body></html>");
        assert!(String::from_utf8(with).unwrap().ends_with(&format!("x{SCRIPT}</Body></html>")));
        assert_eq!(inject(b"<p>x</p>"), format!("<p>x</p>{SCRIPT}").into_bytes());
        assert_eq!(byte_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(byte_range("bytes=90-", 100), Some((90, 99)));
        assert_eq!(byte_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(byte_range("bytes=50-500", 100), Some((50, 99)));
        assert_eq!(byte_range("bytes=200-", 100), None);
        assert_eq!(byte_range("bytes=0-1,4-5", 100), None);
        assert_eq!(event(&[PathBuf::from("a.css"), PathBuf::from("b.CSS")], false), "css");
        assert_eq!(event(&[PathBuf::from("a.css")], true), "reload");
        assert_eq!(event(&[PathBuf::from("a.css"), PathBuf::from("a.html")], false), "reload");
    }

    fn get(port: u16, request: &str) -> TcpStream {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        stream
    }

    #[test]
    fn serves_files_and_reloads_on_change() {
        let root = temp("e2e");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join("index.html"), "<body>hello</body>").unwrap();
        std::fs::write(root.join("style.css"), "p{}").unwrap();
        let server = Server::start(&root, "127.0.0.1", 0, vec![".git".into()], false).unwrap();
        let port = server.port;
        assert_eq!(server.url(&root.join("index.html")), format!("http://127.0.0.1:{port}/index.html"));

        let mut page = String::new();
        get(port, "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").read_to_string(&mut page).unwrap();
        assert!(page.starts_with("HTTP/1.1 200 OK") && page.contains("Cache-Control: no-store") && page.contains(&format!("hello{SCRIPT}</body>")), "{page}");
        let mut part = String::new();
        get(port, "GET /style.css HTTP/1.1\r\nRange: bytes=1-\r\n\r\n").read_to_string(&mut part).unwrap();
        assert!(part.starts_with("HTTP/1.1 206") && part.contains("Content-Range: bytes 1-2/3") && part.ends_with("\r\n\r\n{}"), "{part}");
        let status = |host: &str| {
            let mut reply = String::new();
            get(port, &format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n")).read_to_string(&mut reply).unwrap();
            reply[9..12].to_owned()
        };
        for host in [format!("127.0.0.1:{port}"), format!("LOCALHOST:{port}"), format!("[::1]:{port}")] {
            assert_eq!(status(&host), "200", "{host}");
        }
        for host in ["evil.example", "192.168.1.9", "localhost.evil.example", "", "mine.trycloudflare.com"] {
            assert_eq!(status(host), "403", "{host}");
        }
        server.share(["https://mine.trycloudflare.com/"].into_iter());
        assert_eq!(status("mine.trycloudflare.com"), "200");

        let mut missing = String::new();
        get(port, "GET /../secret HTTP/1.1\r\n\r\n").read_to_string(&mut missing).unwrap();
        assert!(missing.starts_with("HTTP/1.1 404"), "{missing}");

        let events = get(port, &format!("GET {EVENTS} HTTP/1.1\r\n\r\n"));
        let mut reader = BufReader::new(events);
        let mut line = String::new();
        while !line.starts_with(": connected") {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
        std::thread::sleep(Duration::from_millis(200));
        std::fs::write(root.join(".git").join("HEAD"), "ignored").unwrap();
        std::fs::write(root.join("style.css"), "p{color:red}").unwrap();
        server.poke();
        while !line.starts_with("data:") {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
        assert_eq!(line.trim(), "data: css");
        std::fs::write(root.join("index.html"), "<body>changed</body>").unwrap();
        line.clear();
        while !line.starts_with("data:") {
            line.clear();
            reader.read_line(&mut line).unwrap();
        }
        assert_eq!(line.trim(), "data: reload");

        drop(server);
        let mut rest = String::new();
        let _ = reader.read_to_string(&mut rest);
        assert!(rest.trim().is_empty(), "{rest}");
        TcpListener::bind(("127.0.0.1", port)).expect("the port is free again");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn busy_port_moves_to_the_next() {
        let root = temp("busy");
        let first = Server::start(&root, "127.0.0.1", 0, vec![], false).unwrap();
        let second = Server::start(&root, "127.0.0.1", first.port, vec![], false).unwrap();
        assert!(second.port > first.port && second.port <= first.port + 20);
    }
}
