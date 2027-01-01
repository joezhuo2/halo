use crate::util::{hex, unhex};
use super::ot::Op;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

pub const GUEST_CAP: usize = 8 << 20;
pub const HOST_CAP: usize = 64 << 20;
pub const DOC_CAP: usize = 32 << 20;
pub const VERSION: u32 = 1;
pub const PING: &[u8] = b"\"Ping\"";
pub const PREFIX: &str = "halo-share:";
const LISTING: usize = 5000;

pub type Sels = Vec<(usize, usize)>;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Look {
    pub crlf: bool,
    pub encoding: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum ToHost {
    Hello {
        secret: String,
        name: String,
        #[serde(default)]
        version: u32,
    },
    List { dir: String },
    Open { path: String },
    Edit { doc: u64, rev: u64, op: Op },
    Cursor { doc: u64, sels: Sels },
    Save { doc: u64 },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum ToGuest {
    Welcome {
        id: u32,
        read_only: bool,
        root: String,
        #[serde(default)]
        version: u32,
    },
    Denied { reason: String },
    Peers { list: Vec<(u32, String)> },
    Listing { dir: String, entries: Vec<(String, bool)> },
    Opened {
        doc: u64,
        path: String,
        rev: u64,
        text: String,
        #[serde(default)]
        look: Option<Look>,
    },
    Failed { message: String },
    Ack { doc: u64 },
    Edit { doc: u64, op: Op, by: u32 },
    Cursor { doc: u64, path: String, by: u32, sels: Sels },
    Closed { doc: u64 },
    Bye { reason: String },
}

pub fn frame(msg: &impl Serialize, cap: usize) -> Option<Vec<u8>> {
    let body = serde_json::to_vec(msg).ok()?;
    if body.len() > cap {
        return None;
    }
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    out.extend(body);
    Some(out)
}

#[derive(Default)]
pub struct Frames {
    buf: Vec<u8>,
}

impl Frames {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn next(&mut self, cap: usize) -> Result<Option<Vec<u8>>, String> {
        let Some(head) = self.buf.first_chunk::<4>() else { return Ok(None) };
        let len = u32::from_be_bytes(*head) as usize;
        if len > cap {
            return Err(format!("a message of {len} bytes is over the {cap} byte limit"));
        }
        if self.buf.len() < 4 + len {
            return Ok(None);
        }
        let body = self.buf[4..4 + len].to_vec();
        self.buf.drain(..4 + len);
        Ok(Some(body))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Code {
    pub host: String,
    pub port: u16,
    pub fingerprint: [u8; 32],
    pub secret: [u8; 16],
}

impl Code {
    pub fn encode(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        format!("{PREFIX}{host}:{}/{}/{}", self.port, hex(&self.fingerprint), hex(&self.secret))
    }

    pub fn decode(text: &str) -> Result<Code, String> {
        let bad = || "That is not a Live Share join code. It starts with halo-share: and has the address, port, fingerprint and secret.".to_owned();
        let text = text.trim();
        let body = text.strip_prefix(PREFIX).filter(|_| text.len() <= 300).ok_or_else(bad)?;
        let [addr, fingerprint, secret] = body.split('/').collect::<Vec<_>>()[..] else { return Err(bad()) };
        let (host, port) = addr.rsplit_once(':').ok_or_else(bad)?;
        let port: u16 = port.parse().ok().filter(|p| *p != 0).ok_or_else(bad)?;
        let host = match host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
            Some(v6) => v6.parse::<std::net::Ipv6Addr>().map_err(|_| bad())?.to_string(),
            None if !host.is_empty() && host.len() <= 253 && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') => host.to_owned(),
            None => return Err(bad()),
        };
        Ok(Code { host, port, fingerprint: unhex(fingerprint).ok_or_else(bad)?, secret: unhex(secret).ok_or_else(bad)? })
    }
}

pub fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).take(40).collect();
    match name.trim() {
        "" => "Guest".to_owned(),
        name => name.to_owned(),
    }
}

fn reserved(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    cfg!(windows) && (matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit()))
}

pub fn hidden(exclude: &[String], path: &Path, rel: &str) -> bool {
    let mut prefixes = rel.match_indices('/').map(|(i, _)| &rel[..i]).chain([rel]);
    rel.split('/').any(|part| part.eq_ignore_ascii_case(".git")) || prefixes.any(|p| crate::glob::excluded(exclude, p)) || crate::secrets::kind(path).is_some()
}

const RUNS: [&str; 8] = [".vscode", ".devcontainer", ".devcontainer.json", ".mcp.json", ".claude", ".codex", ".gemini", ".cargo"];

pub fn runs_commands(root: &Path, asked: &str, path: &Path) -> bool {
    let real = relative(root, path).unwrap_or_default();
    let named = |rel: &str| rel.split('/').any(|part| RUNS.iter().any(|name| part.eq_ignore_ascii_case(name)));
    let workspace = |path: &Path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("code-workspace"));
    let linked = || RUNS.iter().filter_map(|name| root.join(name).canonicalize().ok()).any(|target| path.starts_with(target));
    named(asked) || named(&real) || workspace(path) || workspace(Path::new(asked)) || linked()
}

pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let rest = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rest.components().map(|c| match c {
        Component::Normal(part) => part.to_str(),
        _ => None,
    }).collect();
    Some(parts?.join("/"))
}

pub fn confine(root: &Path, exclude: &[String], rel: &str) -> Result<(PathBuf, String), String> {
    let refuse = || Err(format!("The path \"{}\" is not in the shared folder.", clean_name(rel)));
    if rel.len() > 4096 || rel.starts_with('/') || rel.contains(['\\', ':', '\0']) {
        return refuse();
    }
    let mut joined = root.to_path_buf();
    for part in rel.split('/').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." || reserved(part) {
            return refuse();
        }
        joined.push(part);
    }
    let Ok(real) = joined.canonicalize() else { return refuse() };
    let Some(real_rel) = relative(root, &real) else { return refuse() };
    let asked = rel.split('/').filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/");
    if hidden(exclude, &real, &real_rel) || hidden(exclude, &joined, &asked) {
        return refuse();
    }
    Ok((real, real_rel))
}

pub fn listing(root: &Path, exclude: &[String], dir: &Path) -> Vec<(String, bool)> {
    let Ok(reader) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<(String, bool)> = reader
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = e.file_name().to_str()?.to_owned();
            let rel = relative(root, &path)?;
            (!hidden(exclude, &path, &rel)).then(|| (name, path.is_dir()))
        })
        .take(LISTING)
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-share-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn join_codes_round_trip_and_reject_junk() {
        let code = Code { host: "127.0.0.1".into(), port: 40123, fingerprint: [7; 32], secret: [0xab; 16] };
        let text = code.encode();
        assert!(text.starts_with("halo-share:127.0.0.1:40123/0707"));
        assert_eq!(Code::decode(&format!("  {text}\n")).unwrap(), code);
        let v6 = Code { host: "::1".into(), ..code.clone() };
        assert_eq!(Code::decode(&v6.encode()).unwrap(), v6);
        let named = Code { host: "share.example-host.net".into(), ..code.clone() };
        assert_eq!(Code::decode(&named.encode()).unwrap(), named);
        let fp = hex(&[7; 32]);
        let secret = hex(&[0xab; 16]);
        for bad in [
            String::new(),
            "halo-share:".into(),
            text.replace("halo-share:", "http://"),
            format!("halo-share:127.0.0.1/{fp}/{secret}"),
            format!("halo-share:127.0.0.1:0/{fp}/{secret}"),
            format!("halo-share:127.0.0.1:99999/{fp}/{secret}"),
            format!("halo-share:127.0.0.1:5/{}/{secret}", &fp[2..]),
            format!("halo-share:127.0.0.1:5/{fp}/{}zz", &secret[2..]),
            format!("halo-share:127.0.0.1:5/{fp}/{secret}/extra"),
            format!("halo-share:bad host:5/{fp}/{secret}"),
            format!("halo-share:[nope]:5/{fp}/{secret}"),
            format!("halo-share:{}:5/{fp}/{secret}", "a".repeat(400)),
        ] {
            assert!(Code::decode(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn frames_split_join_and_enforce_the_cap() {
        let msg = ToHost::Open { path: "src/main.rs".into() };
        let bytes = frame(&msg, GUEST_CAP).unwrap();
        let mut frames = Frames::default();
        frames.push(&bytes[..3]);
        assert_eq!(frames.next(GUEST_CAP), Ok(None));
        frames.push(&bytes[3..]);
        frames.push(&bytes);
        for _ in 0..2 {
            let body = frames.next(GUEST_CAP).unwrap().unwrap();
            assert_eq!(serde_json::from_slice::<ToHost>(&body).unwrap(), msg);
        }
        assert_eq!(frames.next(GUEST_CAP), Ok(None));
        frames.push(&(GUEST_CAP as u32 + 1).to_be_bytes());
        assert!(frames.next(GUEST_CAP).is_err());
        assert!(frame(&ToGuest::Failed { message: "x".repeat(100) }, 50).is_none());
        let old = serde_json::from_slice::<ToHost>(br#"{"Hello":{"secret":"ab","name":"Ann"}}"#).unwrap();
        assert_eq!(old, ToHost::Hello { secret: "ab".into(), name: "Ann".into(), version: 0 });
        let old = serde_json::from_slice::<ToGuest>(br#"{"Opened":{"doc":1,"path":"a","rev":0,"text":"x"}}"#).unwrap();
        assert_eq!(old, ToGuest::Opened { doc: 1, path: "a".into(), rev: 0, text: "x".into(), look: None });
        assert!(serde_json::from_slice::<ToHost>(b"{\"Run\":{\"command\":\"rm\"}}").is_err());
    }

    #[test]
    fn names_are_cleaned_and_secrets_compared_whole() {
        assert_eq!(clean_name("  Ann\u{1b}[31m\u{202e}\n "), "Ann[31m");
        assert_eq!(clean_name("\u{7}\t"), "Guest");
        assert_eq!(clean_name(&"x".repeat(100)).len(), 40);
        assert!(crate::util::same_secret(&[1u8; 16], &[1u8; 16]) && !crate::util::same_secret(&[1u8; 16], &[[1u8; 15].as_slice(), &[2]].concat().try_into().unwrap()));
        assert_eq!(unhex::<2>("0aFf"), Some([10, 255]));
        assert_eq!(unhex::<2>("0aF"), None);
    }

    #[test]
    fn paths_stay_inside_the_shared_folder() {
        let root = temp("confine");
        let outside = temp("outside");
        std::fs::write(root.join("src/main.rs"), "fn main() {}").unwrap();
        std::fs::write(root.join(".env"), "KEY=1").unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/config"), "x").unwrap();
        std::fs::create_dir_all(root.join("out")).unwrap();
        std::fs::write(root.join("out/build.txt"), "x").unwrap();
        std::fs::write(outside.join("secret.txt"), "x").unwrap();
        let exclude = vec!["**/.git".to_owned(), "out".to_owned()];
        let (path, rel) = confine(&root, &exclude, "src/main.rs").unwrap();
        assert_eq!((path, rel.as_str()), (root.join("src").join("main.rs"), "src/main.rs"));
        assert_eq!(confine(&root, &exclude, "./src//main.rs").unwrap().1, "src/main.rs");
        assert_eq!(confine(&root, &exclude, "").unwrap().1, "");
        let escape = format!("../{}/secret.txt", outside.file_name().unwrap().to_string_lossy());
        let absolute = outside.join("secret.txt").to_string_lossy().replace('\\', "/");
        for bad in [
            escape.as_str(), "src/../../x", "/etc/passwd", absolute.as_str(), "C:/Windows/win.ini", "C:\\Windows\\win.ini", "c:secret.txt",
            "\\\\server\\share\\x", "//server/share/x", "src\\..\\..\\x", "src/main.rs:stream", ".env", ".git/config", ".GIT/config",
            "out/build.txt", "missing.rs", "src/\0", "NUL",
        ] {
            assert!(confine(&root, &exclude, bad).is_err(), "{bad}");
        }
        let names: Vec<String> = listing(&root, &exclude, &root).into_iter().map(|e| e.0).collect();
        assert_eq!(names, ["src"]);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
            std::os::unix::fs::symlink(root.join(".git"), root.join("g")).unwrap();
            assert!(confine(&root, &exclude, "link/secret.txt").is_err());
            assert!(confine(&root, &exclude, "g/config").is_err());
        }
        #[cfg(windows)]
        {
            if std::os::windows::fs::symlink_dir(&outside, root.join("link")).is_ok() {
                assert!(confine(&root, &exclude, "link/secret.txt").is_err());
            }
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }
}
