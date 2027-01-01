use alacritty_terminal::event::{Event, EventListener, OnResize, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Line;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::tty::{self, ChildEvent, EventedPty, EventedReadWrite};
use alacritty_terminal::vte::ansi::{Processor, Timeout};
use crate::terminal_images::{Found, Picture};
use std::collections::HashMap;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

static FINISHED: AtomicBool = AtomicBool::new(false);

// true once after any terminal command finished, so Git and the Explorer can catch up right away
pub fn take_finished() -> bool {
    FINISHED.swap(false, Ordering::Relaxed)
}
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    PromptStart,
    CommandStart,
    Executed,
    Finished(Option<i32>),
    Line(String, String),
    Cwd(String, String),
    Distro(String, String),
}

pub const NONCE: &str = "HALO_NONCE";

fn unescape(text: &str) -> String {
    let (mut out, mut bytes) = (vec![], text.bytes());
    while let Some(b) = bytes.next() {
        if b != b'\\' {
            out.push(b);
            continue;
        }
        match bytes.next() {
            Some(b'x') => {
                let hex: Vec<u8> = bytes.by_ref().take(2).collect();
                out.extend(std::str::from_utf8(&hex).ok().and_then(|h| u8::from_str_radix(h, 16).ok()));
            }
            Some(other) => out.push(other),
            None => out.push(b),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse(body: &[u8]) -> Option<Mark> {
    let rest = std::str::from_utf8(body).ok()?.strip_prefix("633;")?;
    let (kind, args) = rest.split_once(';').unwrap_or((rest, ""));
    let mut args = args.split(';');
    let first = args.next().unwrap_or("");
    let nonce = args.next().unwrap_or("").to_owned();
    Some(match kind {
        "A" => Mark::PromptStart,
        "B" => Mark::CommandStart,
        "C" => Mark::Executed,
        "D" => Mark::Finished(first.parse().ok()),
        "E" => Mark::Line(unescape(first), nonce),
        "P" => match first.split_once('=')? {
            ("Cwd", dir) => Mark::Cwd(unescape(dir), nonce),
            ("Distro", name) => Mark::Distro(name.to_owned(), nonce),
            _ => return None,
        },
        _ => return None,
    })
}

#[derive(Default)]
pub struct Scanner {
    state: u8,
    body: Vec<u8>,
}

impl Scanner {
    pub fn feed(&mut self, bytes: &[u8], mut found: impl FnMut(usize, Mark)) {
        for (i, &b) in bytes.iter().enumerate() {
            match (self.state, b) {
                (_, 0x18 | 0x1a) => self.state = 0,
                (2, 0x07 | 0x1b) => {
                    if let Some(mark) = parse(&self.body) {
                        found(i + 1, mark);
                    }
                    self.state = if b == 0x1b { 1 } else { 0 };
                }
                (2, _) => {
                    if self.body.len() < 1 << 16 {
                        self.body.push(b);
                    }
                }
                (_, 0x1b) => self.state = 1,
                (1, b']') => {
                    self.state = 2;
                    self.body.clear();
                }
                _ => self.state = 0,
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Record {
    pub line: String,
    pub prompt: i64,
    pub command: Option<i64>,
    pub column: usize,
    pub output: Option<i64>,
    pub end: Option<(i64, usize)>,
    pub exit: Option<i32>,
    pub started: Option<Instant>,
    pub duration: Option<Duration>,
}

impl Record {
    pub fn ran(&self) -> bool {
        !self.line.is_empty() || self.output.is_some() || self.end.is_some()
    }

    pub fn failed(&self) -> bool {
        self.exit.is_some_and(|code| code != 0)
    }

    pub fn row(&self) -> i64 {
        self.command.unwrap_or(self.prompt)
    }
}

#[derive(Default)]
pub struct Integration {
    pub commands: Vec<Record>,
    pub cwd: Option<String>,
    pub distro: Option<String>,
    pub nonce: String,
    pub dropped: i64,
    pub seen: bool,
    pub restored: Vec<String>,
    pub cell: Option<(f32, f32)>,
    pub pictures: Vec<Picture>,
}

impl Integration {
    pub fn apply(&mut self, mark: Mark, (line, col): (i64, usize), now: Instant) {
        if let Mark::Line(_, nonce) | Mark::Cwd(_, nonce) | Mark::Distro(_, nonce) = &mark
            && (self.nonce.is_empty() || *nonce != self.nonce)
        {
            return;
        }
        self.seen = true;
        if let Mark::PromptStart = mark {
            if self.commands.last().is_some_and(|r| !r.ran()) {
                self.commands.pop();
            }
            self.commands.push(Record { prompt: line, ..Default::default() });
            if self.commands.len() > 1000 {
                self.commands.remove(0);
            }
            return;
        }
        match mark {
            Mark::Cwd(dir, _) => return self.cwd = Some(dir),
            Mark::Distro(name, _) => return self.distro = Some(name),
            _ => {}
        }
        let Some(last) = self.commands.last_mut() else { return };
        match mark {
            Mark::CommandStart => (last.command, last.column) = (Some(line), col),
            Mark::Executed => (last.output, last.started) = (Some(line), Some(now)),
            Mark::Finished(code) if last.end.is_none() && (last.output.is_some() || code.is_some()) => {
                FINISHED.store(true, Ordering::Relaxed);
                (last.end, last.exit, last.duration) = (Some((line, col)), code, last.started.map(|s| now - s));
            }
            Mark::Line(text, _) => last.line = text,
            _ => {}
        }
    }

    pub fn running(&self) -> bool {
        self.commands.last().is_some_and(|r| r.output.is_some() && r.end.is_none())
    }

    pub fn last_finished(&self) -> Option<&Record> {
        self.commands.iter().rev().find(|r| r.end.is_some())
    }

    pub fn recent(&self) -> Vec<String> {
        let mut seen: Vec<String> = vec![];
        let usable = |l: &&String| !l.trim().is_empty() && !l.contains(|c: char| c.is_control() && c != '\n' && c != '\t');
        for line in self.commands.iter().rev().map(|r| &r.line).chain(&self.restored).filter(usable) {
            if !seen.contains(line) {
                seen.push(line.clone());
            }
        }
        seen
    }

    pub fn resize<T: EventListener>(&mut self, term: &mut Term<T>, size: impl Dimensions) {
        let old = on_main(term, Rows::of);
        term.resize(size);
        let new = on_main(term, Rows::of);
        let dropped = self.dropped;
        let moved = |line: i64, column: usize| match usize::try_from(line - dropped) {
            Ok(row) => new.find(old.place(row, column)).map_or((dropped - 1, column), |(row, column)| (dropped + row as i64, column)),
            Err(_) => (line, column),
        };
        for record in &mut self.commands {
            record.prompt = moved(record.prompt, 0).0;
            if let Some(line) = record.command {
                let (line, column) = moved(line, record.column);
                (record.command, record.column) = (Some(line), column);
            }
            record.output = record.output.map(|line| moved(line, 0).0);
            record.end = record.end.map(|(line, column)| moved(line, column));
        }
        for picture in &mut self.pictures {
            (picture.line, picture.column) = moved(picture.line, picture.column);
        }
    }
}

struct Rows {
    rows: Vec<(i64, usize, usize)>,
    cursor: i64,
}

impl Rows {
    fn of<T: EventListener>(term: &Term<T>) -> Self {
        let (top, last) = (term.topmost_line(), term.last_column());
        let (mut rows, mut line, mut before) = (vec![], 0, 0);
        for row in top.0..=term.bottommost_line().0 {
            let flags = term.grid()[Line(row)][last].flags;
            let width = term.columns() - usize::from(flags.contains(Flags::LEADING_WIDE_CHAR_SPACER));
            rows.push((line, before, width));
            (line, before) = if flags.contains(Flags::WRAPLINE) { (line, before + width) } else { (line + 1, 0) };
        }
        let cursor = rows[(term.grid().cursor.point.line - top).0 as usize].0;
        Self { rows, cursor }
    }

    fn place(&self, row: usize, column: usize) -> (i64, usize) {
        let (line, before, _) = self.rows[row.min(self.rows.len() - 1)];
        (line - self.cursor, before + column)
    }

    fn find(&self, (line, at): (i64, usize)) -> Option<(usize, usize)> {
        let line = line + self.cursor;
        let end = self.rows.partition_point(|r| r.0 < line || r.0 == line && r.1 <= at);
        let row = end.checked_sub(1)?;
        let (found, before, width) = self.rows[row];
        (found == line || row + 1 == self.rows.len()).then(|| (row, (at - before.min(at)).min(width - 1)))
    }
}

fn on_main<T: EventListener, R>(term: &mut Term<T>, read: impl Fn(&Term<T>) -> R) -> R {
    if !term.mode().contains(TermMode::ALT_SCREEN) {
        return read(term);
    }
    let (alt, selection) = (term.grid().clone(), term.selection.take());
    term.swap_alt();
    let found = read(term);
    term.swap_alt();
    (*term.grid_mut(), term.selection) = (alt, selection);
    found
}

#[derive(Default)]
pub struct NoSync;

impl Timeout for NoSync {
    fn set_timeout(&mut self, _: Duration) {}

    fn clear_timeout(&mut self) {}

    fn pending_timeout(&self) -> bool {
        false
    }
}

pub struct Tap<T: EventListener, P = tty::Pty> {
    pty: P,
    term: Arc<FairMutex<Term<T>>>,
    integration: Arc<Mutex<Integration>>,
    listener: T,
    pump: Pump,
    drain: bool,
    poll: Option<Arc<polling::Poller>>,
}

const QUIET: Duration = Duration::from_millis(100);
const LONGEST_DRAIN: Duration = Duration::from_secs(3);

impl<T: EventListener, P> Tap<T, P> {
    pub fn new(pty: P, term: Arc<FairMutex<Term<T>>>, integration: Arc<Mutex<Integration>>, listener: T, drain: bool) -> Self {
        Self { pty, term, integration, listener, pump: Pump::default(), drain, poll: None }
    }
}

#[derive(Default)]
pub struct Pump {
    parser: Processor<NoSync>,
    scanner: Scanner,
    images: crate::terminal_images::Scanner,
    dropped: i64,
    decoding: crate::terminal_images::Allowance,
}

impl Pump {
    fn advance<T: EventListener>(&mut self, term: &mut Term<T>, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let (room, cols) = (term.screen_lines().saturating_sub(1).max(1), term.columns().max(1));
            let (mut lines, mut run, mut cut) = (0, 0, bytes.len());
            for (i, &b) in bytes.iter().enumerate() {
                run += 1;
                if b == b'\n' || run >= cols {
                    (lines, run) = (lines + 1, 0);
                }
                if lines >= room {
                    cut = i + 1;
                    break;
                }
            }
            let main = !term.mode().contains(TermMode::ALT_SCREEN);
            let before = term.grid().history_size();
            term.vi_mode_cursor.point.line = term.bottommost_line();
            self.parser.advance(term, &bytes[..cut]);
            let after = term.grid().history_size();
            if main && !term.mode().contains(TermMode::ALT_SCREEN) {
                let scrolled = (term.bottommost_line().0 - term.vi_mode_cursor.point.line.0) as i64;
                self.dropped += if after < before { (before - after) as i64 } else { (scrolled - (after - before) as i64).max(0) };
            }
            bytes = &bytes[cut..];
        }
    }

    fn place<T: EventListener>(&mut self, term: &mut Term<T>, integration: &Mutex<Integration>, found: Found, (line, column): (i64, usize)) {
        let Some(cell) = integration.lock().unwrap().cell.filter(|_| !term.mode().contains(TermMode::ALT_SCREEN)) else { return };
        let started = Instant::now();
        if !self.decoding.left(started) {
            return;
        }
        let decoded = crate::terminal_images::decode(found, cell, (term.columns(), term.screen_lines()));
        self.decoding.spend(started.elapsed());
        let Some((image, size)) = decoded else { return };
        let rows = ((size.1 / cell.1).ceil() as usize).max(1);
        self.advance(term, "\r\n".repeat(rows).as_bytes());
        let mut integration = integration.lock().unwrap();
        integration.pictures.push(Picture { line, column, size, image: Some(image), texture: None });
        crate::terminal_images::trim(&mut integration.pictures, crate::terminal_images::KEPT);
    }

    pub fn feed<T: EventListener>(&mut self, term: &mut Term<T>, integration: &Mutex<Integration>, raw: &[u8]) -> Vec<u8> {
        let (mut bytes, mut found) = (Vec::with_capacity(raw.len()), vec![]);
        self.images.feed(raw, &mut bytes, &mut found);
        let mut events: Vec<(usize, Result<Mark, Found>)> = vec![];
        self.scanner.feed(&bytes, |at, mark| events.push((at, Ok(mark))));
        events.extend(found.into_iter().map(|(at, f)| (at, Err(f))));
        events.sort_by_key(|e| e.0);
        let (mut from, mut replies) = (0, vec![]);
        for (to, event) in events {
            self.advance(term, &bytes[from..to]);
            from = to;
            let cursor = term.grid().cursor.point;
            let line = self.dropped + term.grid().history_size() as i64 + cursor.line.0 as i64;
            match event {
                Ok(mark) => {
                    let mut integration = integration.lock().unwrap();
                    integration.dropped = self.dropped;
                    integration.apply(mark, (line, cursor.column.0), Instant::now());
                }
                Err(Found::Attributes) => {
                    let images = integration.lock().unwrap().cell.is_some();
                    replies.extend_from_slice(if images { b"\x1b[?62;4c" } else { b"\x1b[?6c" });
                }
                Err(found) => self.place(term, integration, found, (line, cursor.column.0)),
            }
        }
        self.advance(term, &bytes[from..]);
        integration.lock().unwrap().dropped = self.dropped;
        replies
    }
}

impl<T: EventListener, P: EventedReadWrite> Tap<T, P> {
    fn pull(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let (cap, mut processed) = (buf.len().min(BURST), 0);
        while processed < BURST {
            match self.pty.reader().read(&mut buf[..cap]) {
                Ok(0) => return Ok(processed),
                Ok(n) => {
                    let replies = self.pump.feed(&mut self.term.lock_unfair(), &self.integration, &buf[..n]);
                    if !replies.is_empty() {
                        let _ = self.pty.writer().write_all(&replies);
                    }
                    processed += n;
                }
                Err(e) if processed > 0 && matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => return Ok(processed),
                Err(e) => return Err(e),
            }
        }
        read_again(self.poll.as_ref())?;
        Ok(processed)
    }

    fn drain(&mut self) {
        let (started, mut last, mut buf) = (Instant::now(), Instant::now(), vec![0; 1 << 16]);
        while last.elapsed() < QUIET && started.elapsed() < LONGEST_DRAIN {
            match self.pull(&mut buf) {
                Ok(n) if n > 0 => last = Instant::now(),
                Err(e) if !matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => return,
                _ => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    }
}

impl<T: EventListener, P: EventedReadWrite> Read for Tap<T, P> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pull(buf)? > 0 {
            self.listener.send_event(Event::Wakeup);
        }
        Ok(0)
    }
}

pub const BURST: usize = 1 << 16;

pub fn read_again(poll: Option<&Arc<polling::Poller>>) -> io::Result<()> {
    #[cfg(windows)]
    if let Some(poll) = poll {
        use polling::os::iocp::{CompletionPacket, PollerIocpExt};
        poll.post(CompletionPacket::new(polling::Event::readable(tty::PTY_READ_WRITE_TOKEN)))?;
    }
    #[cfg(not(windows))]
    let _ = poll;
    Ok(())
}

pub unsafe fn register<P: EventedReadWrite>(pty: &mut P, poll: &Arc<polling::Poller>, event: polling::Event, mode: polling::PollMode) -> io::Result<()> {
    unsafe { pty.register(poll, event, mode) }?;
    #[cfg(windows)]
    {
        use polling::os::iocp::{CompletionPacket, PollerIocpExt};
        let mut child = event;
        child.key = tty::PTY_CHILD_EVENT_TOKEN;
        poll.post(CompletionPacket::new(child))?;
    }
    Ok(())
}

impl<T: EventListener, P: EventedReadWrite> EventedReadWrite for Tap<T, P> {
    type Reader = Self;
    type Writer = P::Writer;

    unsafe fn register(&mut self, poll: &Arc<polling::Poller>, event: polling::Event, mode: polling::PollMode) -> io::Result<()> {
        self.poll = Some(poll.clone());
        unsafe { register(&mut self.pty, poll, event, mode) }
    }

    fn reregister(&mut self, poll: &Arc<polling::Poller>, event: polling::Event, mode: polling::PollMode) -> io::Result<()> {
        self.pty.reregister(poll, event, mode)
    }

    fn deregister(&mut self, poll: &Arc<polling::Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut Self {
        self
    }

    fn writer(&mut self) -> &mut Self::Writer {
        self.pty.writer()
    }
}

impl<T: EventListener, P: EventedPty> EventedPty for Tap<T, P> {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        let event = self.pty.next_child_event();
        if cfg!(windows) && self.drain && event.is_some() {
            self.drain();
        }
        event
    }
}

impl<T: EventListener, P: OnResize> OnResize for Tap<T, P> {
    fn on_resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size);
    }
}

const SCRIPTS: [(&str, &str); 7] = [
    ("halo.ps1", include_str!("shell_integration/halo.ps1")),
    ("halo.bash", include_str!("shell_integration/halo.bash")),
    ("halo-wsl.sh", include_str!("shell_integration/halo-wsl.sh")),
    ("zsh/.zshenv", include_str!("shell_integration/zshenv.zsh")),
    ("zsh/.zprofile", include_str!("shell_integration/zprofile.zsh")),
    ("zsh/.zshrc", include_str!("shell_integration/zshrc.zsh")),
    ("zsh/.zlogin", include_str!("shell_integration/zlogin.zsh")),
];

pub fn write_scripts(dir: &Path) -> bool {
    std::fs::create_dir_all(dir.join("zsh")).is_ok()
        && SCRIPTS.iter().all(|(name, text)| {
            let (path, text) = (dir.join(name), text.replace("\r\n", "\n"));
            std::fs::read_to_string(&path).is_ok_and(|old| old == text) || std::fs::write(&path, text).is_ok()
        })
}

type Launch = (Vec<String>, Vec<(String, String)>);

pub fn inject(program: &str, args: &[String], dir: &Path) -> Option<Launch> {
    let name = Path::new(program).file_stem()?.to_string_lossy().to_lowercase();
    let has = |flags: &[&str]| args.iter().any(|a| flags.contains(&a.to_lowercase().as_str()));
    let quoted = |text: String| if cfg!(windows) && text.contains(' ') { format!("\"{text}\"") } else { text };
    let script = |name: &str| {
        let path = dir.join(name).to_string_lossy().into_owned();
        quoted(if cfg!(windows) { path.replace('\\', "/") } else { path })
    };
    let runs_command = || args.iter().any(|a| a == "-c" || !a.starts_with('-'));
    let (args, mut env) = match name.as_str() {
        "pwsh" | "powershell" if !has(&["-command", "-c", "-file", "-f", "-encodedcommand", "-ec", "-noninteractive"]) => {
            let path = dir.join("halo.ps1").to_string_lossy().replace('\'', "''");
            let command = format!(". ([scriptblock]::Create([IO.File]::ReadAllText('{path}')))");
            let command = if cfg!(windows) { format!("\"{command}\"") } else { command };
            (args.iter().cloned().chain(["-NoExit".into(), "-Command".into(), command]).collect(), vec![])
        }
        "bash" if !runs_command() => {
            let rest = args.iter().filter(|a| !matches!(a.as_str(), "-l" | "--login" | "-i")).cloned();
            let login = has(&["-l", "--login"]).then(|| ("HALO_SHELL_LOGIN".to_owned(), "1".to_owned()));
            (["--init-file".to_owned(), script("halo.bash")].into_iter().chain(rest).chain(["-i".to_owned()]).collect(), login.into_iter().collect())
        }
        "zsh" if !runs_command() => {
            let user = std::env::var("ZDOTDIR").ok().or_else(|| Some(dirs::home_dir()?.to_string_lossy().into_owned()))?;
            let env = [("ZDOTDIR".to_owned(), dir.join("zsh").to_string_lossy().into_owned()), ("HALO_ZDOTDIR".to_owned(), user)];
            (args.to_vec(), Vec::from(env))
        }
        "wsl" if !has(&["-e", "--exec", "--"]) => {
            let (drive, rest) = dir.to_str()?.split_once(":\\")?;
            let path = format!("/mnt/{}/{}/halo-wsl.sh", drive.to_lowercase(), rest.replace('\\', "/"));
            (args.iter().cloned().chain(["-e".into(), "sh".into(), quoted(path)]).collect(), vec![("WSLENV".to_owned(), format!("{NONCE}/u"))])
        }
        _ => return None,
    };
    env.push((NONCE.to_owned(), format!("{:032x}", crate::termhost::random())));
    Some((args, env))
}

pub fn prepare(program: &str, args: &[String], extra: &[(String, String)]) -> (Vec<String>, HashMap<String, String>) {
    static WRITTEN: OnceLock<bool> = OnceLock::new();
    let dir = crate::settings::dir().join("shell-integration");
    let mut all: HashMap<String, String> = extra.iter().cloned().collect();
    match inject(program, args, &dir) {
        Some((args, env)) if *WRITTEN.get_or_init(|| write_scripts(&dir)) => {
            for (name, value) in env {
                let old = (name == "WSLENV").then(|| all.get(&name).cloned().or_else(|| std::env::var(&name).ok())).flatten();
                all.insert(name, old.filter(|o| !o.is_empty()).map_or(value.clone(), |old| format!("{old}:{value}")));
            }
            (args, all)
        }
        _ => (args.to_vec(), all),
    }
}

pub fn native_dir(dir: &str, start: Option<&Path>, distro: Option<&str>) -> PathBuf {
    let own = |s: &&Path| crate::wsl::parse(s).is_some_and(|(name, _)| distro.is_none_or(|d| d.eq_ignore_ascii_case(&name)));
    if let Some(start) = start.filter(own) {
        return crate::wsl::local(start, dir);
    }
    if let Some(distro) = distro.filter(|_| cfg!(windows) && dir.starts_with('/')) {
        let path = crate::wsl::to_windows(distro, dir);
        return crate::wsl::unmount(&path).unwrap_or(path);
    }
    let bytes = dir.as_bytes();
    if cfg!(windows) && bytes.len() >= 2 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && (bytes.len() == 2 || bytes[2] == b'/') {
        return PathBuf::from(format!("{}:\\{}", (bytes[1] as char).to_ascii_uppercase(), dir.get(3..).unwrap_or("").replace('/', "\\")));
    }
    PathBuf::from(dir)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    fn marks(chunks: &[&[u8]]) -> Vec<(usize, usize, Mark)> {
        let mut scanner = Scanner::default();
        let mut out = vec![];
        for (index, chunk) in chunks.iter().enumerate() {
            scanner.feed(chunk, |at, mark| out.push((index, at, mark)));
        }
        out
    }

    #[test]
    fn parses_osc_633_split_across_reads_and_mixed_with_other_sequences() {
        let found = marks(&[b"\x1b]0;title\x07\x1b]633;A\x07$ \x1b]63", b"3;B\x1b\\ls\r\n\x1b]633;E;ls -la\\x3b echo \\\\x;n1\x07", b"\x1b]633;C\x07out\x1b[31mred\x1b]8;;http://a\x07x\x1b]8;;\x07\x1b]633;D;2\x07\x1b]633;P;Cwd=C:\\\\work\x07"]);
        let kinds: Vec<Mark> = found.iter().map(|f| f.2.clone()).collect();
        assert_eq!(kinds, vec![
            Mark::PromptStart,
            Mark::CommandStart,
            Mark::Line(r"ls -la; echo \x".into(), "n1".into()),
            Mark::Executed,
            Mark::Finished(Some(2)),
            Mark::Cwd(r"C:\work".into(), String::new()),
        ]);
        assert_eq!((found[0].0, found[0].1), (0, 18));
        assert_eq!((found[1].0, found[1].1), (1, 4));
        assert_eq!(marks(&[b"\x1b]633;D\x07\x1b]633;Z\x07\x1b]633;A\x18\x1b]633;B\x07"]).iter().map(|f| f.2.clone()).collect::<Vec<_>>(), vec![Mark::Finished(None), Mark::CommandStart]);
        assert_eq!(unescape(r"a\x0ab\\c\x3b"), "a\nb\\c;");
    }

    struct Size(usize, usize);

    impl Dimensions for Size {
        fn total_lines(&self) -> usize {
            self.0
        }

        fn screen_lines(&self) -> usize {
            self.0
        }

        fn columns(&self) -> usize {
            self.1
        }
    }

    #[test]
    fn marks_stay_on_their_rows_after_the_scrollback_is_full() {
        use alacritty_terminal::index::{Column, Line, Point};
        let config = alacritty_terminal::term::Config { scrolling_history: 3, ..Default::default() };
        let mut term = Term::new(config, &Size(5, 10), alacritty_terminal::event::VoidListener);
        let (mut pump, integration) = (Pump::default(), Mutex::new(Integration::default()));
        pump.feed(&mut term, &integration, b"a\r\nb\r\n\x1b]633;A\x07$ cmd\x1b]633;E;cmd;n1\x07\r\n\x1b]633;C\x07");
        pump.feed(&mut term, &integration, b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n");
        pump.feed(&mut term, &integration, b"a long line that wraps over rows\r\n\x1b]633;D;0\x07");
        let integration = integration.into_inner().unwrap();
        let base = integration.dropped + term.history_size() as i64;
        let text = |line: i64| term.bounds_to_string(Point::new(Line(line as i32), Column(0)), Point::new(Line(line as i32), Column(9)));
        let record = &integration.commands[0];
        assert_eq!(integration.dropped, 7);
        assert_eq!(record.prompt - base, -8);
        assert_eq!(text(record.output.unwrap() - base + 4).trim(), "5");
        assert_eq!(record.end.unwrap().0 - base, term.grid().cursor.point.line.0 as i64);
    }

    #[test]
    fn output_cannot_pass_for_the_shell() {
        let mut term = Term::new(alacritty_terminal::term::Config::default(), &Size(10, 40), alacritty_terminal::event::VoidListener);
        let (mut pump, integration) = (Pump::default(), Mutex::new(Integration { nonce: "n1".into(), ..Default::default() }));
        pump.feed(&mut term, &integration, b"\x1b]633;A\x07$ \x1b]633;B\x07");
        for forged in ["E;git status; calc\\x0a", "E;git push;", "E;git push;n2", "P;Cwd=\\\\\\\\192.0.2.1\\\\x", "P;Cwd=/x;n2", "P;Distro=x"] {
            pump.feed(&mut term, &integration, format!("\x1b]633;{forged}\x07").as_bytes());
        }
        {
            let integration = integration.lock().unwrap();
            assert_eq!((integration.recent(), &integration.cwd, &integration.distro), (vec![], &None, &None));
        }
        pump.feed(&mut term, &integration, b"\x1b]633;E;ls;n1\x07\x1b]633;P;Cwd=/x;n1\x07\x1b]633;P;Distro=Ubuntu;n1\x07");
        let mut integration = integration.into_inner().unwrap();
        assert_eq!((integration.recent(), integration.cwd.take(), integration.distro.take()), (vec!["ls".to_owned()], Some("/x".into()), Some("Ubuntu".into())));
        integration.nonce.clear();
        integration.apply(Mark::Line("calc".into(), String::new()), (0, 0), Instant::now());
        integration.restored = vec!["a\rb".into(), "a\x1b[201~b".into(), "a\n\tb".into()];
        assert_eq!(integration.recent(), ["ls", "a\n\tb"]);
    }

    #[test]
    fn marks_follow_their_text_when_the_terminal_is_resized() {
        use alacritty_terminal::index::{Column, Point};
        let config = alacritty_terminal::term::Config { scrolling_history: 60, ..Default::default() };
        let mut term = Term::new(config, &Size(6, 20), alacritty_terminal::event::VoidListener);
        let (mut pump, integration) = (Pump::default(), Mutex::new(Integration { nonce: "n1".into(), ..Default::default() }));
        for i in 0..4 {
            let text = format!("\x1b]633;A\x07prompt {i}> \x1b]633;B\x07run number {i} here\x1b]633;E;run {i};n1\x07\r\n\x1b]633;C\x07out {i} {}\r\nlast {i}\r\n\x1b]633;D;0\x07", "x漢".repeat(15));
            pump.feed(&mut term, &integration, text.as_bytes());
        }
        pump.feed(&mut term, &integration, b"\x1b]633;A\x07prompt 4> \x1b]633;B\x07");
        let mut integration = integration.into_inner().unwrap();
        let check = |integration: &Integration, term: &Term<alacritty_terminal::event::VoidListener>, from: usize| {
            let base = integration.dropped + term.history_size() as i64;
            let after = |line: i64, column: usize| term.bounds_to_string(Point::new(Line((line - base) as i32), Column(column)), Point::new(term.bottommost_line(), term.last_column()));
            for (i, record) in integration.commands.iter().enumerate().skip(from) {
                assert!(after(record.prompt, 0).starts_with(&format!("prompt {i}>")), "{i}");
                if i < 4 {
                    assert!(after(record.command.unwrap(), record.column).starts_with("run number"), "{i}");
                    assert!(after(record.output.unwrap(), 0).starts_with(&format!("out {i}")), "{i}");
                    assert!(after(record.end.unwrap().0, 0).starts_with(&format!("prompt {}>", i + 1)), "{i}");
                }
            }
        };
        check(&integration, &term, 0);
        for (rows, columns) in [(6, 13), (4, 13), (9, 31), (9, 80), (3, 80), (6, 20)] {
            integration.resize(&mut term, Size(rows, columns));
            check(&integration, &term, 0);
        }
        crate::terminal_restore::print(&mut term, "\x1b[?1049hfull");
        integration.resize(&mut term, Size(6, 15));
        assert!(term.bounds_to_string(Point::new(Line(0), Column(0)), Point::new(Line(5), Column(14))).contains("full"));
        term.swap_alt();
        check(&integration, &term, 0);
        integration.resize(&mut term, Size(6, 4));
        integration.resize(&mut term, Size(6, 20));
        assert!(integration.commands[0].prompt < integration.dropped);
        check(&integration, &term, 3);
    }

    #[test]
    fn zsh_keeps_the_history_file_of_the_user() {
        let text = SCRIPTS[5].1.replace("\r\n", "\n");
        let head = text.split("__halo_escape()").next().unwrap();
        let bash = if cfg!(windows) { r"C:\Program Files\Git\bin\bash.exe" } else { "bash" };
        if cfg!(windows) && !Path::new(bash).is_file() {
            return;
        }
        let file = |history: &str| {
            let script = format!("HALO_OWN_ZDOTDIR=/halo/zsh ZDOTDIR=/halo/zsh HALO_ZDOTDIR=/home/me; HISTFILE={history}\n{head}\nprintf %s \"$HISTFILE\"");
            String::from_utf8(std::process::Command::new(bash).args(["-c", &script]).output().unwrap().stdout).unwrap()
        };
        assert_eq!([file("/halo/zsh/.zsh_history"), file("/home/me/.local/history"), file("")], ["/home/me/.zsh_history", "/home/me/.local/history", ""]);
    }

    #[test]
    fn places_images_at_the_cursor_and_moves_below_them() {
        use alacritty_terminal::index::{Column, Line, Point};
        let mut term = Term::new(alacritty_terminal::term::Config::default(), &Size(10, 20), alacritty_terminal::event::VoidListener);
        let (mut pump, integration) = (Pump::default(), Mutex::new(Integration::default()));
        assert_eq!(pump.feed(&mut term, &integration, b"\x1b[c\x1bPq~\x1b\\"), b"\x1b[?6c");
        assert!(integration.lock().unwrap().pictures.is_empty());
        integration.lock().unwrap().cell = Some((8.0, 4.0));
        assert_eq!(pump.feed(&mut term, &integration, b"ab\x1bPq!3~-~\x1b\\$ \x1b[0c"), b"\x1b[?62;4c");
        let integration = integration.into_inner().unwrap();
        let picture = &integration.pictures[0];
        assert_eq!((picture.line, picture.column, picture.size), (0, 2, (3.0, 12.0)));
        assert_eq!(term.grid().cursor.point, Point::new(Line(3), Column(2)));
    }

    #[derive(Clone, Default)]
    pub struct Wakes(Arc<std::sync::atomic::AtomicUsize>);

    impl EventListener for Wakes {
        fn send_event(&self, event: Event) {
            if let Event::Wakeup = event {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    pub const BURST_LINES: usize = 9000;

    pub fn burst() -> String {
        (0..BURST_LINES).map(|i| format!("{i:06} {}\r\n", "x".repeat(60))).collect()
    }

    pub fn swallows_a_burst<P: EventedPty + OnResize + Send + 'static>(pty: P) {
        use alacritty_terminal::event_loop::{EventLoop, Msg};
        use alacritty_terminal::index::{Column, Line, Point};
        let wakes = Wakes::default();
        let config = alacritty_terminal::term::Config { scrolling_history: BURST_LINES + 100, ..Default::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &Size(24, 80), wakes.clone())));
        let tap = Tap::new(pty, term.clone(), Arc::new(Mutex::new(Integration::default())), wakes.clone(), false);
        let event_loop = EventLoop::new(term.clone(), wakes.clone(), tap, false, false).unwrap();
        let sender = event_loop.channel();
        let held = term.lock();
        event_loop.spawn();
        std::thread::sleep(Duration::from_secs(2));
        drop(held);
        let numbers = || {
            let term = term.lock();
            let row = |line| term.bounds_to_string(Point::new(Line(line), Column(0)), Point::new(Line(line), Column(79)));
            let rows = (term.topmost_line().0..=term.bottommost_line().0).map(row).filter(|row| row.contains(&"x".repeat(60)));
            rows.filter_map(|row| row[..6].parse::<usize>().ok()).collect::<Vec<_>>()
        };
        let started = Instant::now();
        while numbers().len() < BURST_LINES && started.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(numbers().len(), BURST_LINES);
        assert!(numbers().into_iter().eq(0..BURST_LINES));
        std::thread::sleep(Duration::from_millis(500));
        let count = wakes.0.load(std::sync::atomic::Ordering::Relaxed);
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(wakes.0.load(std::sync::atomic::Ordering::Relaxed), count, "the idle shell wakes the window");
        let _ = sender.send(Msg::Shutdown);
    }

    #[test]
    fn a_burst_of_output_arrives_whole_while_the_shell_is_idle() {
        let file = std::env::temp_dir().join(format!("halo-burst-{}.txt", std::process::id()));
        std::fs::write(&file, burst()).unwrap();
        let path = file.to_string_lossy().into_owned();
        let (program, args) = match cfg!(windows) {
            true => ("cmd.exe", vec!["/d".into(), "/k".into(), "type".into(), path]),
            false => ("sh", vec!["-c".into(), format!("cat '{path}'; cat")]),
        };
        let options = tty::Options { shell: Some(tty::Shell::new(program.into(), args)), ..Default::default() };
        let pty = tty::new(&options, WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 16 }, 0).unwrap();
        swallows_a_burst(pty);
        let _ = std::fs::remove_file(file);
    }

    #[cfg(windows)]
    #[test]
    fn reports_an_exit_that_happens_before_the_event_loop_starts() {
        use alacritty_terminal::event::Event;
        use alacritty_terminal::event_loop::EventLoop;
        use std::sync::mpsc::{Sender, channel};
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Threading::WaitForSingleObject;
        #[derive(Clone)]
        struct Exits(Sender<Option<i32>>);
        impl EventListener for Exits {
            fn send_event(&self, event: Event) {
                if let Event::ChildExit(status) = event {
                    let _ = self.0.send(status.code());
                }
            }
        }
        let options = tty::Options { shell: Some(tty::Shell::new("cmd.exe".into(), vec!["/c".into(), "exit 7".into()])), ..Default::default() };
        let pty = tty::new(&options, WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 16 }, 0).unwrap();
        unsafe { WaitForSingleObject(HANDLE(pty.child_watcher().raw_handle()), 10_000) };
        std::thread::sleep(Duration::from_millis(200));
        let (tx, rx) = channel();
        let term = Arc::new(FairMutex::new(Term::new(alacritty_terminal::term::Config::default(), &Size(24, 80), Exits(tx.clone()))));
        let tap = Tap::new(pty, term.clone(), Arc::new(Mutex::new(Integration::default())), Exits(tx.clone()), false);
        EventLoop::new(term, Exits(tx), tap, false, false).unwrap().spawn();
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(Some(7)));
    }

    #[test]
    fn keeps_command_bookkeeping() {
        let mut integration = Integration { nonce: "n1".into(), ..Default::default() };
        let t0 = Instant::now();
        let mut feed = |mark: Mark, line: i64, ms: u64| integration.apply(mark, (line, 0), t0 + Duration::from_millis(ms));
        feed(Mark::Finished(None), 0, 0);
        feed(Mark::Cwd("/home".into(), "n1".into()), 0, 0);
        feed(Mark::PromptStart, 0, 0);
        feed(Mark::CommandStart, 0, 0);
        feed(Mark::Finished(None), 1, 0);
        feed(Mark::PromptStart, 1, 0);
        feed(Mark::CommandStart, 1, 0);
        feed(Mark::Line("make".into(), "n1".into()), 1, 0);
        feed(Mark::Executed, 2, 100);
        feed(Mark::Finished(Some(2)), 5, 350);
        feed(Mark::PromptStart, 5, 400);
        feed(Mark::Line("ls".into(), "n1".into()), 5, 400);
        feed(Mark::Executed, 6, 400);
        feed(Mark::Finished(Some(0)), 8, 500);
        feed(Mark::Cwd("/tmp".into(), "n1".into()), 8, 500);
        feed(Mark::PromptStart, 8, 500);
        feed(Mark::Line("ls".into(), "n1".into()), 8, 500);
        feed(Mark::Executed, 9, 600);
        assert_eq!(integration.cwd.as_deref(), Some("/tmp"));
        let c = &integration.commands;
        assert_eq!(c.len(), 3);
        assert_eq!((c[0].line.as_str(), c[0].row(), c[0].output, c[0].end, c[0].exit), ("make", 1, Some(2), Some((5, 0)), Some(2)));
        assert_eq!(c[0].duration, Some(Duration::from_millis(250)));
        assert!(c[0].failed() && !c[1].failed());
        assert_eq!((c[2].end, c[2].output), (None, Some(9)));
        assert_eq!(integration.last_finished().map(|r| r.line.as_str()), Some("ls"));
        assert_eq!(integration.recent(), vec!["ls".to_owned(), "make".to_owned()]);
        integration.restored = vec!["make".into(), "git status".into()];
        assert_eq!(integration.recent(), vec!["ls".to_owned(), "make".to_owned(), "git status".to_owned()]);
    }

    #[test]
    fn picks_the_script_for_each_shell() {
        let dir = if cfg!(windows) { Path::new(r"C:\cfg\shell-integration") } else { Path::new("/cfg/shell-integration") };
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (pwsh, env) = inject("pwsh.exe", &args(&["-NoLogo"]), dir).unwrap();
        assert_eq!(&pwsh[..3], &args(&["-NoLogo", "-NoExit", "-Command"])[..]);
        assert!(pwsh[3].contains("halo.ps1") && pwsh[3].contains("[scriptblock]::Create([IO.File]::ReadAllText('"));
        assert!(env.len() == 1 && env[0].0 == NONCE && env[0].1.len() == 32);
        assert_ne!(inject("pwsh.exe", &[], dir).unwrap().1, env);
        assert!(inject("powershell.exe", &args(&["-Command", "dir"]), dir).is_none());
        let (bash, env) = inject("/usr/bin/bash", &args(&["--login", "-i"]), dir).unwrap();
        assert_eq!((bash[0].as_str(), bash.last().unwrap().as_str(), bash.len()), ("--init-file", "-i", 3));
        assert!(bash[1].ends_with("halo.bash"));
        assert_eq!((env.len(), &env[0]), (2, &("HALO_SHELL_LOGIN".to_owned(), "1".to_owned())));
        assert_eq!(inject("bash", &args(&[]), dir).unwrap().1.len(), 1);
        assert!(inject("bash", &args(&["-c", "ls"]), dir).is_none());
        assert!(inject("bash", &args(&["script.sh"]), dir).is_none());
        let (zsh, env) = inject("zsh", &args(&["-l"]), dir).unwrap();
        assert_eq!(zsh, args(&["-l"]));
        assert!(env[0].0 == "ZDOTDIR" && env[0].1.ends_with("zsh") && env[1].0 == "HALO_ZDOTDIR");
        assert!(inject("cmd.exe", &args(&[]), dir).is_none());
        assert!(inject("fish", &args(&[]), dir).is_none());
        if cfg!(windows) {
            let (wsl, env) = inject("wsl.exe", &args(&["-d", "Ubuntu"]), dir).unwrap();
            assert_eq!((env[0].0.as_str(), env[0].1.as_str(), env[1].0.as_str()), ("WSLENV", "HALO_NONCE/u", NONCE));
            assert_eq!(wsl, args(&["-d", "Ubuntu", "-e", "sh", "/mnt/c/cfg/shell-integration/halo-wsl.sh"]));
            assert!(inject("wsl.exe", &args(&["-e", "top"]), dir).is_none());
            assert_eq!(native_dir("/c/Users/joe", None, None), PathBuf::from(r"C:\Users\joe"));
            assert_eq!(native_dir(r"D:\x", None, Some("Ubuntu")), PathBuf::from(r"D:\x"));
            let start = Path::new(r"\\wsl.localhost\Ubuntu\home");
            assert_eq!(native_dir("/home/joe", Some(start), None), PathBuf::from(r"\\wsl.localhost\Ubuntu\home\joe"));
            let wsl = |dir: &str, start: &str| native_dir(dir, Some(Path::new(start)), Some("Ubuntu"));
            assert_eq!(wsl("/home/joe", r"C:\work"), PathBuf::from(r"\\wsl.localhost\Ubuntu\home\joe"));
            assert_eq!(wsl("/mnt/c/work/a", r"C:\work"), PathBuf::from(r"C:\work\a"));
            assert_eq!(wsl("/mnt/c/a", r"\\wsl$\Ubuntu\mnt\c"), PathBuf::from(r"\\wsl$\Ubuntu\mnt\c\a"));
            assert_eq!(wsl("/srv", r"\\wsl.localhost\Debian\home"), PathBuf::from(r"\\wsl.localhost\Ubuntu\srv"));
        }
        for (name, text) in [SCRIPTS[0], SCRIPTS[1], SCRIPTS[5]] {
            assert!(text.contains("633;") && text.contains("Cwd="), "{name}");
        }
        assert!(SCRIPTS.iter().skip(2).all(|(_, text)| text.contains("HALO_ZDOTDIR")));
        assert!([0, 1, 2, 3].iter().all(|&i| SCRIPTS[i].1.contains(NONCE)));
    }
}
