use crate::util::shell_quote;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};

pub const LIMIT: u64 = 256 << 20;
pub const HITS: usize = 2000;
pub const ENTRIES: usize = 10_000;
pub const SEARCHED: &str = "searched";
const CHUNK: usize = 16 << 10;
const REQUIRED: [&str; 9] = ["cat", "cp", "mv", "rm", "mkdir", "rmdir", "ls", "head", "stat"];

const PRELUDE: &str = r#"export LC_ALL=C
unalias -a 2>/dev/null
_t() { printf '\n%s\n' "$1"; }
_r() { printf '%s %s %s\n' "$1" "$2" "${#3}"; printf '%s' "$3"; _t "$1"; }
_c() { _i=$1; shift; _e=$("$@" 2>&1); _r "$_i" $? "$_e"; }
if stat -L -c '%s %Y %i' / >/dev/null 2>&1; then _s() { stat -L -c '%s %Y %i' -- "$1"; }
elif stat -L -f '%z %m %i' / >/dev/null 2>&1; then _s() { stat -L -f '%z %m %i' -- "$1"; }
else _s() { ( set -f; set -- $(ls -lnLdi -- "$1") && echo "$6 $1 $7 $8 $9" ); }
fi
_a() { ( set -f; set -- $(ls -lnd -- "$1" 2>/dev/null) && echo "$1 $2 $4 $3" ); }
_j=
_q() { [ -z "$_j" ] || { rm -f -- "$_h"; cd /; rmdir -- "$_j"; _j=; } 2>/dev/null; }
trap _q EXIT
trap 'exit 1' HUP TERM PIPE
"#;

pub trait Transport: Send + Sync {
    fn command(&self) -> Command;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

fn word_ok(text: &str, extra: &str) -> bool {
    !text.is_empty() && !text.starts_with('-') && text.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

pub fn parse_target(text: &str) -> Result<Target, String> {
    let text = text.trim();
    let text = text.strip_prefix("ssh://").unwrap_or(text);
    let (user, rest) = match text.rsplit_once('@') {
        Some((user, rest)) => (Some(user), rest),
        None => (None, text),
    };
    let (host, port) = match rest.strip_prefix('[') {
        Some(inner) => {
            let (host, tail) = inner.split_once(']').ok_or("A [ in the host has no matching ].")?;
            (host, if tail.is_empty() { None } else { Some(tail.strip_prefix(':').ok_or("Put the port after ]:, as in [::1]:22.")?) })
        }
        None => match rest.split_once(':') {
            Some((host, port)) if !port.contains(':') => (host, Some(port)),
            _ => (rest, None),
        },
    };
    if user.is_some_and(|u| !word_ok(u, "._-")) {
        return Err(format!("{} is not a valid user name.", user.unwrap_or_default()));
    }
    if !word_ok(host, ".-_:%") {
        return Err(format!("{host} is not a valid host name. Type user@host or user@host:port."));
    }
    let port = match port {
        Some(p) => Some(p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| format!("{p} is not a valid port."))?),
        None => None,
    };
    Ok(Target { user: user.map(str::to_owned), host: host.to_owned(), port })
}

impl Target {
    pub fn key(&self) -> String {
        let host = if self.host.contains(':') && self.port.is_some() { format!("[{}]", self.host) } else { self.host.clone() };
        let user = self.user.as_ref().map(|u| format!("{u}@")).unwrap_or_default();
        format!("{user}{host}{}", self.port.map(|p| format!(":{p}")).unwrap_or_default())
    }

    pub fn args(&self) -> Vec<String> {
        let mut out = vec![];
        if let Some(port) = self.port {
            out.extend(["-p".to_owned(), port.to_string()]);
        }
        if let Some(user) = &self.user {
            out.extend(["-l".to_owned(), user.clone()]);
        }
        out.extend(["--".to_owned(), self.host.clone()]);
        out
    }
}

pub struct Ssh(pub Target);

impl Transport for Ssh {
    fn command(&self) -> Command {
        let mut command = crate::terminal::hidden_command("ssh");
        command.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"]);
        command.args(self.0.args()).arg("sh");
        command
    }
}

pub const CONTAINER: &str = "docker://";

pub fn is_container(host: &str) -> bool {
    host.starts_with(CONTAINER)
}

pub fn container_name(text: &str) -> Result<&str, String> {
    let text = text.trim();
    let first = text.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
    match first && text.len() <= 128 && text.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c)) {
        true => Ok(text),
        false => Err(format!("{text:?} is not a usable container name: use letters, digits, _, . and -, starting with a letter or digit.")),
    }
}

pub fn container_of(host: &str) -> Result<&str, String> {
    container_name(host.strip_prefix(CONTAINER).ok_or_else(|| format!("{host} is not a container."))?)
}

pub struct Exec(pub String, pub Vec<String>);

impl Transport for Exec {
    fn command(&self) -> Command {
        let mut command = crate::terminal::hidden_command(&self.0);
        command.args(&self.1);
        command
    }
}

fn words(text: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted) = (vec![], String::new(), false);
    for c in text.chars().chain([' ']) {
        match c {
            '"' => quoted ^= true,
            c if c.is_whitespace() && !quoted => out.extend(Some(std::mem::take(&mut word)).filter(|w| !w.is_empty())),
            c => word.push(c),
        }
    }
    out
}

fn included(pattern: &str, home: &Path) -> Vec<PathBuf> {
    let pattern = pattern.strip_prefix("~/").map_or_else(|| home.join(".ssh").join(pattern), |rest| home.join(rest));
    let mut found = vec![PathBuf::new()];
    for part in pattern.components() {
        let name = part.as_os_str().to_string_lossy();
        if !name.contains(['*', '?']) {
            found.iter_mut().for_each(|p| p.push(part));
            continue;
        }
        let inside = |dir: &PathBuf| {
            let names = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name());
            let mut names: Vec<_> = names.filter(|n| n.to_string_lossy().starts_with('.') == name.starts_with('.') && crate::glob::glob_match(&name, &n.to_string_lossy())).collect();
            names.sort();
            names.into_iter().map(|n| dir.join(n)).collect::<Vec<_>>()
        };
        found = found.iter().flat_map(inside).collect();
    }
    found
}

pub fn read_config(file: &Path, home: &Path, seen: &mut std::collections::HashSet<PathBuf>) -> String {
    let mut out = String::new();
    if !file.is_file() || !seen.insert(file.to_path_buf()) {
        return out;
    }
    for line in String::from_utf8_lossy(&std::fs::read(file).unwrap_or_default()).lines() {
        match line.trim().split_once(|c: char| c.is_whitespace() || c == '=') {
            Some((word, rest)) if word.eq_ignore_ascii_case("include") => {
                let files = words(rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=')).into_iter().flat_map(|p| included(&p, home));
                files.for_each(|f| out.push_str(&read_config(&f, home, seen)));
            }
            _ => out.extend([line, "\n"]),
        }
    }
    out
}

pub fn config_hosts(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for line in text.lines().map(str::trim) {
        let (word, rest) = line.split_once(|c: char| c.is_whitespace() || c == '=').unwrap_or((line, ""));
        if !word.eq_ignore_ascii_case("host") {
            continue;
        }
        let names = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=').split_whitespace().take_while(|n| !n.starts_with('#'));
        for name in names.map(|n| n.trim_matches('"')) {
            if word_ok(name, "._-") && !out.iter().any(|o| o == name) {
                out.push(name.to_owned());
            }
        }
    }
    out
}

fn arg(path: &str) -> Result<String, String> {
    match path.is_empty() || path.contains('\0') {
        true => Err("The remote path is empty or holds a NUL character.".into()),
        false => Ok(shell_quote(path)),
    }
}

pub fn escape(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() + 8);
    for (at, b) in bytes.iter().enumerate() {
        match *b {
            b'\\' => out.push_str("\\\\"),
            b'%' => out.push_str("%%"),
            b'-' if at == 0 => out.push_str("\\055"),
            b'\'' => out.push_str("\\047"),
            0x20..=0x7e => out.push(*b as char),
            other => out.push_str(&format!("\\{other:03o}")),
        }
    }
    out
}

pub fn login_script(dir: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"/._-".contains(&b);
    let path: String = dir.bytes().map(|b| if plain(b) { (b as char).to_string() } else if b == b'%' { "%%".into() } else { format!("\\{b:03o}") }).collect();
    format!("exec sh -c 'd=$(printf \"{path}x\"); cd -- \"${{d%x}}\" && exec \"${{SHELL:-sh}}\" -l'")
}

pub fn join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

pub fn parent(path: &str) -> String {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some(("", _)) | None => "/".into(),
        Some((dir, _)) => dir.to_owned(),
    }
}

pub fn name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() || name == "." || name == ".." {
        return Some("is not a usable name");
    }
    if name.chars().any(|c| (c as u32) < 32 || "<>:\"/\\|?*".contains(c)) {
        return Some("has characters Windows does not allow");
    }
    if name.ends_with(['.', ' ']) {
        return Some("ends with a dot or a space, which Windows does not allow");
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let numbered = stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && matches!(stem.as_bytes()[3], b'1'..=b'9');
    (numbered || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")).then_some("is a reserved name on Windows")
}

fn host_dir(key: &str) -> String {
    let mut hash = std::hash::DefaultHasher::new();
    hash.write(key.as_bytes());
    let clean: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).take(40).collect();
    format!("{}-{:08x}", clean.trim_end_matches('.'), hash.finish() as u32)
}

pub fn cache_path(cache: &Path, key: &str, path: &str) -> Result<PathBuf, String> {
    if !path.starts_with('/') {
        return Err(format!("{path} is not an absolute path on the host."));
    }
    let base = cache.join(host_dir(key));
    let mut out = base.clone();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        if let Some(why) = name_problem(part) {
            return Err(format!("{path} cannot be opened here: {part} {why}."));
        }
        out.push(part);
    }
    match out != base && out.starts_with(&base) {
        true => Ok(out),
        false => Err(format!("{path} is not a file.")),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub problem: Option<&'static str>,
    pub lossy: bool,
    pub link: bool,
}

pub fn parse_listing(data: &[u8]) -> Vec<Entry> {
    let mut out: Vec<Entry> = data
        .split(|b| *b == b'/')
        .filter(|p| p.len() > 1 && matches!(p[0], b'd' | b'l' | b'f'))
        .filter_map(|p| {
            let (name, problem, lossy) = match std::str::from_utf8(&p[1..]) {
                Ok(".." | ".") => return None,
                Ok(name) => (name.to_owned(), name_problem(name), false),
                Err(_) => (String::from_utf8_lossy(&p[1..]).into_owned(), Some("is not valid UTF-8"), true),
            };
            Some(Entry { name, dir: p[0] != b'f', problem, lossy, link: p[0] == b'l' })
        })
        .collect();
    out.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: String,
    pub line: usize,
    pub text: String,
}

pub fn parse_hit(dir: &str, line: &str) -> Option<Hit> {
    let line = line.strip_prefix("./")?;
    for (at, _) in line.match_indices(':') {
        let rest = &line[at + 1..];
        let digits = rest.find(|c: char| !c.is_ascii_digit())?;
        if digits > 0 && rest[digits..].starts_with(':') && at > 0 {
            let text: String = rest[digits + 1..].trim().chars().take(400).collect();
            return Some(Hit { path: join(dir, &line[..at]), line: rest[..digits].parse().ok()?, text });
        }
    }
    None
}

pub fn search_script(dir: &str, needle: &str, exclude_git: bool) -> Result<String, String> {
    let exclude = if exclude_git { " --exclude-dir=.git" } else { "" };
    Ok(format!("cd -- {} || exit 1\ngrep -rnIiF{exclude} -e {} . 2>/dev/null | head -n {HITS}\necho {SEARCHED}\n", arg(dir)?, shell_quote(needle)))
}

pub fn spawn(mut command: Command) -> Result<Child, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound if program != "ssh" => format!("{program} was not found. Install it and make sure it is on PATH."),
        std::io::ErrorKind::NotFound => format!("{program} was not found. Install the OpenSSH client (Windows ships it as an optional feature) and make sure ssh is on PATH."),
        _ => format!("Could not start {program}: {e}"),
    })
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Info {
    pub home: String,
    pub grep_exclude: bool,
    pub missing: Vec<String>,
}

impl Info {
    pub fn lacks(&self) -> Option<String> {
        let required: Vec<&str> = self.missing.iter().map(String::as_str).filter(|m| REQUIRED.contains(m)).collect();
        let grep = self.missing.iter().any(|m| m == "grep");
        match (required.is_empty(), grep) {
            (true, false) => None,
            (true, true) => Some("The host has no grep, so Search on Host does not work.".into()),
            (false, _) => Some(format!("The host lacks {}, so some file operations fail{}.", required.join(", "), if grep { "; it also has no grep for search" } else { "" })),
        }
    }
}

fn stage_script(path: &str, id: &str) -> Result<String, String> {
    let (file, dir) = (arg(path)?, arg(&join(&parent(path), ""))?);
    let stage = format!(".halo-{}", &id[id.len().saturating_sub(16)..]);
    Ok(format!(
        "_f={file}; _h={stage}; _g={dir}; _w=$_f; _k=0; _d=1; _e=\n\
         if [ -L \"$_f\" ]; then _w=$(readlink -f -- \"$_f\" 2>/dev/null); if [ -n \"$_w\" ]; then _g=${{_w%/*}}/; else _w=$_f; _d=0; fi; fi\n\
         [ ! -e \"$_w\" ] || [ -w \"$_w\" ] || {{ _e='The file is read-only for this user.'; _k=1; }}\n\
         [ $_k = 1 ] || {{ _j=$_g$_h; _e=$( {{ umask 077; mkdir -- \"$_j\"; }} 2>&1 ) || {{ _j=; _k=1; }}; }}\n\
         [ $_k = 0 ] || [ ! -w \"$_w\" ] || {{ _d=0; _k=0; _j=${{TMPDIR:-/tmp}}/$_h; _e=$( {{ umask 077; mkdir -- \"$_j\"; }} 2>&1 ) || {{ _j=; _k=1; }}; }}\n\
         [ $_k = 1 ] || {{ cd -- \"$_j\" && _e=$( {{ set -C; : > \"$_h\"; }} 2>&1 ) && _x=$(_a .) && _y=$(_a \"$_h\") && [ \"${{_x##* }}\" = \"${{_y##* }}\" ]; }} || _k=1\n\
         [ $_k = 1 ] || [ $_d = 0 ] || [ ! -e \"$_w\" ] || {{ cp -p -- \"$_w\" \"$_h\" 2>/dev/null && [ \"$(_a \"$_w\")\" = \"$(_a \"$_h\")\" ] || _d=0; _e=$( {{ : > \"$_h\"; }} 2>&1 ) || _k=1; }}\n"
    ))
}

pub struct Session {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    seed: String,
    count: u64,
    pub broken: bool,
    pub written: std::collections::HashMap<String, String>,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().to_owned()
}

impl Session {
    pub fn open(command: Command) -> Result<(Session, ChildStderr, Info), String> {
        let mut child = spawn(command)?;
        let (Some(input), Some(output), Some(mut err)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            return Err("Could not connect to the process pipes.".into());
        };
        let seed = format!("{:x}{:x}", RandomState::new().hash_one(std::process::id()), RandomState::new().hash_one(child.id()));
        let mut session = Session { child, input, output: BufReader::new(output), seed, count: 0, broken: false, written: Default::default() };
        match session.hello() {
            Ok(info) => Ok((session, err, info)),
            Err(error) => {
                let _ = session.child.kill();
                let _ = session.child.wait();
                let mut message = String::new();
                let _ = err.read_to_string(&mut message);
                let message = message.trim();
                Err(if message.is_empty() { error } else { message.chars().rev().take(2000).collect::<Vec<_>>().into_iter().rev().collect() })
            }
        }
    }

    fn id(&mut self) -> String {
        self.count += 1;
        format!("h{}x{}", self.seed, self.count)
    }

    fn lost(&mut self, why: impl std::fmt::Display) -> String {
        self.broken = true;
        format!("The connection to the host was lost: {why}.")
    }

    fn send(&mut self, script: &str) -> Result<(), String> {
        let sent = self.input.write_all(script.as_bytes()).and_then(|_| self.input.flush());
        sent.map_err(|e| self.lost(e))
    }

    pub fn exchange(&mut self, script: impl FnOnce(&str) -> String) -> Result<(i32, Vec<u8>), String> {
        let id = self.id();
        self.send(&(script(&id) + "\n"))?;
        self.frame(&id)
    }

    fn frame(&mut self, id: &str) -> Result<(i32, Vec<u8>), String> {
        let tag = format!("{id} ");
        let mut skipped = 0;
        let (code, len) = loop {
            let mut line = vec![];
            match self.output.read_until(b'\n', &mut line) {
                Ok(0) => return Err(self.lost("it closed")),
                Err(e) => return Err(self.lost(e)),
                Ok(_) => {}
            }
            let line_text = String::from_utf8_lossy(&line);
            if let Some(at) = line_text.find(&tag) {
                let mut parts = line_text[at + tag.len()..].split_whitespace();
                if let (Some(Ok(code)), Some(Ok(len))) = (parts.next().map(str::parse::<i32>), parts.next().map(str::parse::<u64>)) {
                    break (code, len);
                }
            }
            skipped += line.len();
            if skipped > 1 << 16 {
                return Err(self.lost("it printed unexpected output"));
            }
        };
        if len > LIMIT + 4096 {
            return Err(self.lost("a reply was too large"));
        }
        let mut data = vec![0; len as usize];
        let read = self.output.read_exact(&mut data);
        read.map_err(|e| self.lost(e))?;
        let mut end = vec![0; id.len() + 2];
        let read = self.output.read_exact(&mut end);
        read.map_err(|e| self.lost(e))?;
        if end != format!("\n{id}\n").as_bytes() {
            return Err(self.lost("a reply was malformed"));
        }
        Ok((code, data))
    }

    fn hello(&mut self) -> Result<Info, String> {
        let id = self.id();
        let tools = REQUIRED.iter().filter(|t| **t != "stat").copied().collect::<Vec<_>>().join(" ");
        self.send(&format!(
            "{PRELUDE}_m=; for _x in {tools} grep; do command -v $_x >/dev/null 2>&1 || _m=\"$_m $_x\"; done; [ -n \"$(_s / 2>/dev/null)\" ] || _m=\"$_m stat\"\n\
             _g=0; grep --exclude-dir=.git -q x /dev/null 2>/dev/null; [ $? = 1 ] && _g=1\n\
             _r {id} 0 \"$_g$_m\"; _r {id} 0 \"${{HOME:-$(pwd)}}\"\n"
        ))?;
        let (_, flags) = self.frame(&id)?;
        let (_, home) = self.frame(&id)?;
        let flags = String::from_utf8_lossy(&flags);
        let home = String::from_utf8_lossy(&home).into_owned();
        let home = if home.starts_with('/') { home.trim_end_matches('/').to_owned() } else { "/".into() };
        Ok(Info { home: if home.is_empty() { "/".into() } else { home }, grep_exclude: flags.starts_with('1'), missing: flags.get(1..).unwrap_or_default().split_whitespace().map(str::to_owned).collect() })
    }

    fn done(&mut self, script: impl FnOnce(&str) -> String, fallback: &str) -> Result<(), String> {
        match self.exchange(script)? {
            (0, _) => Ok(()),
            (_, e) if text(&e).is_empty() => Err(fallback.to_owned()),
            (_, e) => Err(text(&e)),
        }
    }

    pub fn list(&mut self, dir: &str) -> Result<Vec<Entry>, String> {
        let d = arg(dir)?;
        let script = |id: &str| format!(
            "( cd -- {d} 2>/dev/null || exit 1; _o=; _n=0; for _x in .* *; do case $_x in .|..) continue;; esac; [ -e \"$_x\" ] || [ -L \"$_x\" ] || continue; \
             if ! [ -d \"$_x\" ]; then _o=\"$_o/f$_x\"; elif [ -L \"$_x\" ]; then _o=\"$_o/l$_x\"; else _o=\"$_o/d$_x\"; fi; \
             _n=$((_n+1)); [ $_n -le {ENTRIES} ] || break; done; _r {id} 0 \"$_o\" ) || _r {id} 1 ''\n"
        );
        match self.exchange(script)? {
            (0, data) => Ok(parse_listing(&data)),
            _ => Err(format!("{dir} cannot be listed: it is missing or not readable.")),
        }
    }

    pub fn stat(&mut self, path: &str) -> Result<Option<String>, String> {
        let f = arg(path)?;
        let script = |id: &str| format!("_f={f}; if [ -e \"$_f\" ] || [ -L \"$_f\" ]; then _r {id} 0 \"$(_s \"$_f\" 2>/dev/null)\"; else _r {id} 2 ''; fi\n");
        Ok(match self.exchange(script)? {
            (0, sig) => Some(text(&sig)),
            _ => None,
        })
    }

    pub fn read(&mut self, path: &str) -> Result<(Vec<u8>, String), String> {
        let (id, f) = (self.id(), arg(path)?);
        self.send(&format!(
            "_f={f}; if [ -f \"$_f\" ] && [ -r \"$_f\" ] && _z=$(_s \"$_f\" 2>/dev/null); then _n=${{_z%% *}}; case $_n in ''|*[!0-9]*) _r {id} 1 '';; *) \
             if [ \"$_n\" -gt {LIMIT} ]; then _r {id} 3 \"$_n\"; else _r {id} 0 \"$_z\"; printf '%s 0 %s\\n' {id} \"$_n\"; \
             {{ cat -- \"$_f\"; head -c \"$_n\" /dev/zero; }} 2>/dev/null | head -c \"$_n\"; _t {id}; _r {id} 0 \"$(_s \"$_f\" 2>/dev/null)\"; fi;; esac; \
             else _r {id} 1 ''; fi\n"
        ))?;
        let (code, before) = self.frame(&id)?;
        match code {
            0 => {}
            3 => return Err(format!("{path} is too large to open ({} bytes).", text(&before))),
            _ => return Err(format!("{path} is not a readable file.")),
        }
        let (_, data) = self.frame(&id)?;
        let (_, after) = self.frame(&id)?;
        match before == after {
            true => Ok((data, text(&before))),
            false => Err(format!("{path} changed on the host while it was read. Try again.")),
        }
    }

    pub fn write(&mut self, path: &str, bytes: &[u8]) -> Result<String, String> {
        let id = self.id();
        self.send(&stage_script(path, &id)?)?;
        for chunk in bytes.chunks(CHUNK) {
            self.send(&format!("[ $_k = 1 ] || printf '{}' >> \"$_h\" || _k=1\n", escape(chunk)))?;
        }
        self.send(&format!(
            "[ $_k = 1 ] || if [ $_d = 1 ]; then _e=$(mv -f -- \"$_h\" \"$_w\" 2>&1) || _k=1; else _e=$( {{ cat -- \"$_h\" > \"$_w\"; }} 2>&1 ) || _k=1; fi\n\
             _q\n\
             if [ $_k = 0 ]; then _r {id} 0 \"$(_s \"$_f\" 2>/dev/null)\"; else _r {id} 1 \"$_e\"; fi\n"
        ))?;
        match self.frame(&id)? {
            (0, sig) => Ok(text(&sig)),
            (_, e) if text(&e).is_empty() => Err(format!("Could not write {path}: no safe place for the unfinished copy was found on the host.")),
            (_, e) => Err(format!("Could not write {path}. {}", text(&e)).trim().to_owned()),
        }
    }

    pub fn create(&mut self, path: &str, dir: bool) -> Result<(), String> {
        let (f, make) = (arg(path)?, if dir { "mkdir --" } else { "cp -- /dev/null" });
        self.done(|id| format!("_f={f}; if [ -e \"$_f\" ] || [ -L \"$_f\" ]; then _r {id} 1 \"$_f already exists.\"; else _c {id} {make} \"$_f\"; fi\n"), "Could not create it.")
    }

    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        let (a, b) = (arg(from)?, arg(to)?);
        let taken = match from.to_lowercase() == to.to_lowercase() {
            true => format!("( for _x in {0}/.* {0}/*; do [ \"$_x\" != \"$_b\" ] || exit 0; done; exit 1 )", shell_quote(parent(to).trim_end_matches('/'))),
            false => "[ -e \"$_b\" ] || [ -L \"$_b\" ]".into(),
        };
        self.done(|id| format!("_b={b}; if {taken}; then _r {id} 1 \"$_b already exists.\"; else _c {id} mv -- {a} \"$_b\"; fi\n"), "Could not rename it.")
    }

    pub fn delete(&mut self, path: &str) -> Result<(), String> {
        if path.trim_end_matches('/').is_empty() {
            return Err("Halo does not delete the root folder.".into());
        }
        let f = arg(path)?;
        let gone = "It is no longer on the host, or its name is not valid UTF-8, which Halo cannot send.";
        self.done(|id| format!("_f={f}; if [ -e \"$_f\" ] || [ -L \"$_f\" ]; then _c {id} rm -rf -- \"$_f\"; else _r {id} 1 '{gone}'; fi\n"), "Could not delete it.")
    }
}

pub fn start_search(command: Command, script: &str) -> Result<(Child, ChildStdout, ChildStderr), String> {
    let mut child = spawn(command)?;
    let (Some(mut input), Some(out), Some(err)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        return Err("Could not connect to the search process.".into());
    };
    if let Err(e) = input.write_all(script.as_bytes()) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("Could not start the search: {e}"));
    }
    Ok((child, out, err))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    pub(crate) fn local_sh() -> Option<PathBuf> {
        let git = Path::new(r"C:\Program Files\Git\bin\sh.exe");
        match cfg!(windows) {
            true => git.is_file().then(|| git.to_path_buf()),
            false => Some(PathBuf::from("/bin/sh")).filter(|p| p.exists()),
        }
    }

    pub(crate) struct Local(pub PathBuf, pub Option<&'static str>);

    impl Transport for Local {
        fn command(&self) -> Command {
            let mut command = Command::new(&self.0);
            match self.1 {
                Some(script) => command.args(["-c", script]),
                None => command.arg("-s"),
            };
            command
        }
    }

    pub(crate) fn posix(path: &Path) -> String {
        let text = path.to_string_lossy().replace('\\', "/");
        match text.as_bytes() {
            [drive, b':', ..] if cfg!(windows) => format!("/{}{}", (*drive as char).to_ascii_lowercase(), &text[2..]),
            _ => text,
        }
    }

    pub(crate) fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-remote-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sh_print(sh: &Path, script: &str) -> Vec<u8> {
        let mut child = Local(sh.to_path_buf(), None).command().stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
        child.wait_with_output().unwrap().stdout
    }

    #[test]
    fn quotes_paths_for_the_shell() {
        assert_eq!(shell_quote("plain"), "'plain'");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote("-rf"), "'-rf'");
        assert_eq!(shell_quote("a b\nc"), "'a b\nc'");
        assert!(arg("").is_err() && arg("a\0b").is_err());
        let Some(sh) = local_sh() else { return };
        for tricky in ["it's", "a b", "line\nbreak", "-n", "--", "$HOME `id` \"q\" \\", "'''", "tab\there", "* ?"] {
            assert_eq!(sh_print(&sh, &format!("printf '%s' {}", shell_quote(tricky))), tricky.as_bytes(), "{tricky:?}");
        }
    }

    #[test]
    fn escapes_bytes_for_printf() {
        assert_eq!(escape(b"a%b\\c'd"), "a%%b\\\\c\\047d");
        assert_eq!(escape(b"-x-"), "\\055x-");
        assert_eq!(escape(&[0, 10, 255, b'1']), "\\000\\012\\3771");
        let Some(sh) = local_sh() else { return };
        let all: Vec<u8> = (0..=255u8).chain(*b"-%\\'1").collect();
        assert_eq!(sh_print(&sh, &format!("printf '{}'", escape(&all))), all);
    }

    #[test]
    fn parses_targets_and_ssh_config() {
        let t = |u: Option<&str>, h: &str, p: Option<u16>| Ok(Target { user: u.map(str::to_owned), host: h.into(), port: p });
        assert_eq!(parse_target("me@box"), t(Some("me"), "box", None));
        assert_eq!(parse_target(" me@box.lan:2222 "), t(Some("me"), "box.lan", Some(2222)));
        assert_eq!(parse_target("box"), t(None, "box", None));
        assert_eq!(parse_target("ssh://pi@[fe80::1]:22"), t(Some("pi"), "fe80::1", Some(22)));
        assert_eq!(parse_target("fe80::1"), t(None, "fe80::1", None));
        for bad in ["", "me@", "@box", "-oProxyCommand=x", "me@-box", "box:0", "box:99999", "box:x", "a b", "me@box;rm", "[::1"] {
            assert!(parse_target(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_target("pi@[fe80::1]:22").unwrap().key(), "pi@[fe80::1]:22");
        assert_eq!(parse_target("me@box:2222").unwrap().args(), ["-p", "2222", "-l", "me", "--", "box"]);
        assert_eq!(parse_target("box").unwrap().args(), ["--", "box"]);
        let config = "# comment\nHost web db\n  HostName 10.0.0.2\nhost=pi\nHost *.lan !bad gw?\nHost  \"quoted\" # tail\nMatch host x\nHost web\nHost -evil\n";
        assert_eq!(config_hosts(config), ["web", "db", "pi", "quoted"]);
    }

    #[test]
    fn validates_container_names() {
        for ok in ["web", "web-proxy-1", "a.b_c", " db ", "0abc"] {
            assert!(container_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-rm", "_x", ".x", "a b", "a;b", "a/b", "a$b", "a\nb", "a\0b", "ü", &"a".repeat(129)] {
            assert!(container_name(bad).is_err(), "{bad:?}");
        }
        assert_eq!(container_of("docker://web"), Ok("web"));
        for bad in ["docker://", "docker://-x", "docker://a b", "web", "me@box"] {
            assert!(container_of(bad).is_err(), "{bad}");
        }
        assert!(is_container("docker://web") && !is_container("me@box") && parse_target("docker://22").is_err());
    }

    #[test]
    fn maps_remote_paths_into_the_cache() {
        let cache = Path::new("C:/cache");
        let ok = cache_path(cache, "me@box:22", "/home/me/src/main.rs").unwrap();
        assert!(ok.starts_with(cache) && ok.ends_with("home/me/src/main.rs"), "{ok:?}");
        assert_ne!(cache_path(cache, "me@box", "/a").unwrap(), cache_path(cache, "me_box", "/a").unwrap());
        for bad in ["/home/../../x", "relative/x", "/a/./b", "/a/b:c", "/a/b\\c", "/a/CON", "/a/com1.txt", "/a/x.", "/a/x ", "/", "/a\0b", "/C:/Windows"] {
            assert!(cache_path(cache, "box", bad).is_err(), "{bad:?}");
        }
        assert!(cache_path(cache, "box", "//a//b").is_ok());
        assert_eq!((parent("/a/b"), parent("/a"), parent("/"), join("/", "x"), join("/a/", "x"), name("/a/b")), ("/a".into(), "/".into(), "/".into(), "/x".into(), "/a/x".into(), "b"));
    }

    #[test]
    fn parses_listings_and_search_hits() {
        let list = parse_listing(b"/fzeta/dsrc/f../d./fa:b/fCON/f\xff\xfe/x/f/lAlpha");
        assert!(list[0].link && !list[1].link);
        let names: Vec<(&str, bool, bool, bool)> = list.iter().map(|e| (e.name.as_str(), e.dir, e.problem.is_some(), e.lossy)).collect();
        assert_eq!(names, [("Alpha", true, false, false), ("src", true, false, false), ("a:b", false, true, false), ("CON", false, true, false), ("zeta", false, false, false), ("\u{fffd}\u{fffd}", false, true, true)]);
        assert_eq!(parse_hit("/srv", "./a/b.rs:12:  let x = 1;"), Some(Hit { path: "/srv/a/b.rs".into(), line: 12, text: "let x = 1;".into() }));
        assert_eq!(parse_hit("/", "./odd:name.txt:3:a:1:b"), Some(Hit { path: "/odd:name.txt".into(), line: 3, text: "a:1:b".into() }));
        assert_eq!(parse_hit("/", "garbage"), None);
        assert!(search_script("/x", "a'b", true).unwrap().contains("--exclude-dir=.git -e 'a'\\''b'"));
    }

    fn session(sh: &Path) -> Session {
        Session::open(Local(sh.to_path_buf(), None).command()).map(|s| s.0).unwrap()
    }

    #[test]
    fn local_host_lists_reads_and_writes() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("rw");
        let root = posix(&dir);
        std::fs::create_dir_all(dir.join("sub dir")).unwrap();
        let odd = if cfg!(windows) { "it's a file.txt" } else { "it's\na file.txt" };
        std::fs::write(dir.join(odd), b"hello").unwrap();
        let (mut s, _err, info) = Session::open(Local(sh.clone(), None).command()).unwrap();
        assert!(info.home.starts_with('/'), "{info:?}");
        assert!(info.missing.is_empty(), "{info:?}");
        let list = s.list(&root).unwrap();
        assert_eq!(list.iter().map(|e| (e.name.as_str(), e.dir)).collect::<Vec<_>>(), [("sub dir", true), (odd, false)]);
        let file = join(&root, odd);
        let (data, sig) = s.read(&file).unwrap();
        assert_eq!(data, b"hello");
        assert_eq!(s.stat(&file).unwrap().as_deref(), Some(sig.as_str()));
        assert!(s.read(&join(&root, "sub dir")).is_err() && s.list(&join(&root, "missing")).is_err());
        let all: Vec<u8> = (0..=255u8).cycle().take(3 * 256 + 7).collect();
        let bin = join(&root, "bin.dat");
        s.write(&bin, &all).unwrap();
        assert_eq!(std::fs::read(dir.join("bin.dat")).unwrap(), all);
        assert_eq!(s.read(&bin).unwrap().0, all);
        let big: Vec<u8> = (0..2 * 1024 * 1024u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let sig = s.write(&join(&root, "big.bin"), &big).unwrap();
        assert_eq!(std::fs::read(dir.join("big.bin")).unwrap(), big);
        assert!(sig.starts_with(&big.len().to_string()), "{sig}");
        assert_eq!(s.read(&join(&root, "big.bin")).unwrap().0, big);
        std::fs::write(dir.join("run.sh"), "#!/bin/sh\necho one\n").unwrap();
        let mode = |s: &mut Session| s.exchange(|id| format!("_r {id} 0 \"$(ls -ln {} | cut -c1-10)\"", shell_quote(&join(&root, "run.sh")))).unwrap().1;
        let _ = s.exchange(|id| format!("chmod 750 {}; _r {id} 0 ''", shell_quote(&join(&root, "run.sh"))));
        let before = mode(&mut s);
        s.write(&join(&root, "run.sh"), b"#!/bin/sh\necho two\n").unwrap();
        assert_eq!(mode(&mut s), before);
        assert_eq!(std::fs::read_to_string(dir.join("run.sh")).unwrap(), "#!/bin/sh\necho two\n");
        let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.contains(".halo-")).collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let (target, link) = (join(&root, "sub dir/real.txt"), join(&root, "link.txt"));
        s.write(&target, b"old").unwrap();
        let made = s.exchange(|id| format!("MSYS=winsymlinks:nativestrict ln -s 'sub dir/real.txt' {0} 2>/dev/null; if [ -L {0} ]; then _r {id} 0 ''; else _r {id} 1 ''; fi\n", shell_quote(&link))).unwrap().0 == 0;
        if made {
            s.write(&link, b"new text").unwrap();
            assert_eq!(std::fs::read(dir.join("sub dir").join("real.txt")).unwrap(), b"new text");
            assert_eq!(s.exchange(|id| format!("if [ -L {} ]; then _r {id} 0 ''; else _r {id} 1 ''; fi\n", shell_quote(&link))).unwrap().0, 0);
            assert_eq!(std::fs::read_dir(dir.join("sub dir")).unwrap().count(), 1);
            s.delete(&link).unwrap();
        }
        s.create(&join(&root, "new.txt"), false).unwrap();
        assert!(s.create(&join(&root, "new.txt"), false).is_err());
        s.create(&join(&root, "made"), true).unwrap();
        s.rename(&join(&root, "new.txt"), &join(&root, "made/moved.txt")).unwrap();
        assert!(dir.join("made").join("moved.txt").is_file());
        assert!(s.rename(&join(&root, "bin.dat"), &join(&root, "big.bin")).is_err());
        s.delete(&join(&root, "made")).unwrap();
        assert!(!dir.join("made").exists());
        assert!(s.delete("/").is_err() && !s.broken);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saves_keep_links_owners_and_read_only_folders_and_leave_nothing_behind() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("save");
        let (root, tmp) = (posix(&dir), dir.join("tmp"));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::create_dir_all(dir.join("in")).unwrap();
        std::fs::write(dir.join("in/a.txt"), "one").unwrap();
        std::fs::hard_link(dir.join("in/a.txt"), dir.join("twin.txt")).unwrap();
        let mut s = session(&sh);
        s.write(&join(&root, "in/a.txt"), b"two").unwrap();
        assert_eq!(std::fs::read(dir.join("twin.txt")).unwrap(), b"two", "a save keeps hard links");
        s.exchange(|id| format!("export TMPDIR={}; mkdir() {{ case $2 in */in/*) echo no >&2; return 1;; esac; command mkdir \"$@\"; }}; _r {id} 0 ''", shell_quote(&posix(&tmp)))).unwrap();
        s.write(&join(&root, "in/a.txt"), b"three").unwrap();
        assert_eq!(std::fs::read(dir.join("in/a.txt")).unwrap(), b"three", "a folder that takes no new files still saves");
        assert!(s.write(&join(&root, "in/new.txt"), b"x").unwrap_err().ends_with("no"));
        std::fs::write(dir.join("victim"), "safe").unwrap();
        s.exchange(|id| format!("mkdir() {{ command mkdir \"$@\" && ln {} \"$2/$_h\"; }}; _r {id} 0 ''", shell_quote(&join(&root, "victim")))).unwrap();
        assert!(s.write(&join(&root, "in/new.txt"), b"x").is_err() && !dir.join("in/new.txt").exists());
        assert_eq!(std::fs::read(dir.join("victim")).unwrap(), b"safe", "a planted file is never written to");
        s.exchange(|id| format!("unset -f mkdir; _r {id} 0 ''")).unwrap();
        s.exchange(|id| format!("chmod 444 {}; _r {id} 0 ''", shell_quote(&join(&root, "in/a.txt")))).unwrap();
        if std::fs::metadata(dir.join("in/a.txt")).unwrap().permissions().readonly() {
            assert!(s.write(&join(&root, "in/a.txt"), b"four").is_err());
        }
        s.exchange(|id| format!("chmod 644 {}; _r {id} 0 ''", shell_quote(&join(&root, "in/a.txt")))).unwrap();
        s.write(&join(&root, "in/new.txt"), b"fresh").unwrap();
        let names = |dir: &Path| { let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(); names.sort(); names };
        assert_eq!((names(&dir.join("in")), names(&tmp)), (vec!["a.txt".into(), "new.txt".into()], vec![]));
        let cut = format!("{PRELUDE}{}printf 'abc' >> \"$_h\"; ls -A {}; cat \"$_h\"\nprintf 'unfini", stage_script(&join(&root, "in/a.txt"), "h123456789012345678").unwrap(), shell_quote(&join(&root, "in")));
        let seen = String::from_utf8(sh_print(&sh, &cut)).unwrap();
        assert!(seen.contains(".halo-3456789012345678") && seen.ends_with("abc"), "{seen}");
        assert_eq!(names(&dir.join("in")), ["a.txt", "new.txt"], "an upload that is cut off cleans up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renames_by_letter_case_and_reports_missing_files() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("case");
        let root = posix(&dir);
        std::fs::write(dir.join("readme.md"), "x").unwrap();
        let mut s = session(&sh);
        s.rename(&join(&root, "readme.md"), &join(&root, "README.md")).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>(), ["README.md"]);
        assert!(s.rename(&join(&root, "README.md"), &join(&root, "README.md")).unwrap_err().contains("already exists"));
        assert!(s.delete(&join(&root, "\u{fffd}")).unwrap_err().contains("no longer on the host"));
        s.delete(&join(&root, "README.md")).unwrap();
        assert!(!dir.join("README.md").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_name_cannot_leave_the_terminal_command() {
        let script = login_script("/srv/it's \\'; touch x; $(y) `z` \"q\" 100%/\u{e9}\n");
        let inner = script.strip_prefix("exec sh -c '").and_then(|s| s.strip_suffix('\'')).unwrap();
        assert!(!inner.contains(['\'', '`', '!']) && !inner.contains("\\\\") && !inner.contains("touch x"), "{script}");
        let Some(sh) = local_sh() else { return };
        let dir = temp("login");
        let odd = "it's $(x) %s `y` ; é";
        std::fs::create_dir_all(dir.join(odd)).unwrap();
        std::fs::write(dir.join("fake"), "#!/bin/sh\npwd\n").unwrap();
        let fake = shell_quote(&join(&posix(&dir), "fake"));
        let out = sh_print(&sh, &format!("chmod +x {fake}; export SHELL={fake}\n{}\n", login_script(&join(&posix(&dir), odd))));
        assert!(String::from_utf8_lossy(&out).trim().ends_with(odd), "{}", String::from_utf8_lossy(&out));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ssh_config_follows_include_lines() {
        let home = temp("config");
        let ssh = home.join(".ssh");
        std::fs::create_dir_all(ssh.join("conf.d")).unwrap();
        std::fs::write(ssh.join("config"), "Include conf.d/*.conf \"~/my hosts\"\ninclude=missing\nHost main\n").unwrap();
        std::fs::write(ssh.join("conf.d/b.conf"), "Host two\n").unwrap();
        std::fs::write(ssh.join("conf.d/a.conf"), "Host one\nInclude config\n").unwrap();
        std::fs::write(ssh.join("conf.d/skip.txt"), "Host no\n").unwrap();
        std::fs::write(home.join("my hosts"), "Host three\n").unwrap();
        let text = read_config(&ssh.join("config"), &home, &mut Default::default());
        assert_eq!(config_hosts(&text), ["one", "two", "three", "main"]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn hostile_listing_and_changed_files_are_caught() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("hostile");
        let mut s = session(&sh);
        let (code, data) = s.exchange(|id| format!("_r {id} 0 '/d../f..\\\\x/fC:evil/f../../Windows/fCON/dok'\n")).unwrap();
        assert_eq!(code, 0);
        let list = parse_listing(&data);
        assert_eq!(list.iter().map(|e| (e.name.as_str(), e.problem.is_none())).collect::<Vec<_>>(), [("ok", true), ("..\\\\x", false), ("C:evil", false), ("CON", false)]);
        let cache = dir.join("cache");
        for e in &list {
            let mapped = cache_path(&cache, "box", &join("/srv", &e.name));
            assert_eq!(mapped.is_ok(), e.problem.is_none(), "{e:?}");
            if let Ok(p) = mapped {
                assert!(p.starts_with(&cache));
            }
        }
        let fake = s.exchange(|id| format!("printf '%s 0 99999999999\\n' {id}; _r {id} 0 ''\n"));
        assert!(fake.is_err() && s.broken);
        let mut s = session(&sh);
        let file = join(&posix(&dir), "a.txt");
        std::fs::write(dir.join("a.txt"), "one").unwrap();
        let (_, sig) = s.read(&file).unwrap();
        std::fs::write(dir.join("a.txt"), "two!").unwrap();
        assert_ne!(s.stat(&file).unwrap(), Some(sig));
        assert_eq!(s.stat(&join(&posix(&dir), "gone")).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dropped_connection_mid_read_fails_cleanly() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("drop");
        std::fs::write(dir.join("big"), vec![b'x'; 1 << 20]).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let (cut, file) = (Local(sh.clone(), Some("cat() { head -c 300000 -- \"$2\"; kill -9 $$; }; export -f cat; exec sh -s")), join(&posix(&dir), "big"));
        std::thread::spawn(move || {
            let (mut s, _err, _) = Session::open(cut.command()).unwrap();
            let _ = tx.send((s.read(&file).map(|r| r.1), s.broken));
        });
        let (result, broken) = rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
        assert!(result.as_ref().is_err_and(|e| e.contains("lost")) && broken, "{result:?}");
        let failed = Session::open(Local(sh.clone(), Some("echo 'Host key verification failed.' >&2; exit 255")).command()).err();
        assert_eq!(failed.as_deref(), Some("Host key verification failed."));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_streams_and_cancels() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("search");
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        std::fs::write(dir.join("a.txt"), "alpha\nneedle here\n").unwrap();
        std::fs::write(dir.join(".git").join("x"), "needle in git\n").unwrap();
        let script = search_script(&posix(&dir), "NEEDLE", true).unwrap();
        let (mut child, out, _) = start_search(Local(sh.clone(), None).command(), &script).unwrap();
        let hits: Vec<Hit> = BufReader::new(out).lines().map_while(Result::ok).filter_map(|l| parse_hit(&posix(&dir), &l)).collect();
        let _ = child.wait();
        assert_eq!(hits, [Hit { path: join(&posix(&dir), "a.txt"), line: 2, text: "needle here".into() }]);
        let (child, out, _) = start_search(Local(sh.clone(), None).command(), "while :; do :; done\n").unwrap();
        let child = Arc::new(Mutex::new(child));
        let reader = std::thread::spawn(move || BufReader::new(out).lines().count());
        let started = std::time::Instant::now();
        let _ = child.lock().unwrap().kill();
        let _ = child.lock().unwrap().wait();
        let _ = reader.join();
        assert!(started.elapsed() < std::time::Duration::from_secs(15));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
