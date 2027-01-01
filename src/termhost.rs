use crate::shell_integration::{BURST, Integration, Pump};
use crate::terminal::Size;
use crate::terminal_restore::{lines, serialize};
use crate::util::{hex, same_secret, unhex};
use alacritty_terminal::event::{Event, EventListener, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty::{self, ChildEvent, EventedPty, EventedReadWrite};
use polling::{Event as Interest, PollMode, Poller};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, BufRead, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

#[cfg(windows)]
use alacritty_terminal::tty::{PTY_CHILD_EVENT_TOKEN as CHILD, PTY_READ_WRITE_TOKEN as DATA};
#[cfg(not(windows))]
const CHILD: usize = 1;
#[cfg(not(windows))]
const DATA: usize = 0;

const VAR: &str = "HALO_TERMINAL_HOST";
const MAX: usize = 1 << 20;
const OUTPUT: u8 = 1;
const EXIT: u8 = 2;
const READY: u8 = 3;
const ATTACH: u8 = 4;
const INPUT: u8 = 5;
const RESIZE: u8 = 6;
const KILL: u8 = 7;
const IDLE: Duration = Duration::from_secs(7 * 86400);

const MODES: [(TermMode, &str); 8] = [
    (TermMode::APP_CURSOR, "\x1b[?1h"),
    (TermMode::APP_KEYPAD, "\x1b="),
    (TermMode::MOUSE_REPORT_CLICK, "\x1b[?1000h"),
    (TermMode::MOUSE_DRAG, "\x1b[?1002h"),
    (TermMode::MOUSE_MOTION, "\x1b[?1003h"),
    (TermMode::FOCUS_IN_OUT, "\x1b[?1004h"),
    (TermMode::SGR_MOUSE, "\x1b[?1006h"),
    (TermMode::BRACKETED_PASTE, "\x1b[?2004h"),
];

#[derive(Serialize, Deserialize)]
struct Spec {
    file: PathBuf,
    program: String,
    args: Vec<String>,
    env: HashMap<String, String>,
    cwd: Option<PathBuf>,
    size: (u16, u16),
    scrollback: usize,
    check: u64,
}

#[derive(Serialize, Deserialize)]
struct Info {
    port: u16,
    pid: u32,
    token: String,
    #[serde(default)]
    proof: String,
    #[serde(default)]
    nonce: String,
}

fn frame(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 5);
    out.push(kind);
    out.extend((body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    out
}

fn send(stream: &mut impl Write, kind: u8, body: &[u8]) -> io::Result<()> {
    if body.is_empty() {
        return stream.write_all(&frame(kind, body));
    }
    body.chunks(MAX).try_for_each(|part| stream.write_all(&frame(kind, part)))
}

fn length(head: &[u8]) -> io::Result<usize> {
    let len = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
    match len > MAX {
        true => Err(io::Error::new(ErrorKind::InvalidData, "a terminal host message is too large")),
        false => Ok(len),
    }
}

fn take(buf: &mut Vec<u8>) -> io::Result<Option<(u8, Vec<u8>)>> {
    if buf.len() < 5 {
        return Ok(None);
    }
    let len = length(buf)?;
    if buf.len() < 5 + len {
        return Ok(None);
    }
    let body = buf[5..5 + len].to_vec();
    let kind = buf[0];
    buf.drain(..5 + len);
    Ok(Some((kind, body)))
}

fn read_frame(stream: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0; 5];
    stream.read_exact(&mut head)?;
    let mut body = vec![0; length(&head)?];
    stream.read_exact(&mut body)?;
    Ok((head[0], body))
}

fn encode(size: WindowSize) -> Vec<u8> {
    [size.num_cols, size.num_lines, size.cell_width, size.cell_height].iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn decode(body: &[u8]) -> Option<WindowSize> {
    let values: Vec<u16> = body.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let [cols, rows, width, height] = values[..] else { return None };
    Some(WindowSize { num_cols: cols.clamp(2, 1000), num_lines: rows.clamp(1, 1000), cell_width: width, cell_height: height })
}

pub fn random() -> u128 {
    use std::hash::BuildHasher;
    let half = || std::collections::hash_map::RandomState::new().hash_one((std::process::id(), Instant::now())) as u128;
    (half() << 64) | half()
}

fn expired(exists: bool, detached: Option<Duration>, running: bool) -> bool {
    !exists || detached.is_some_and(|idle| idle >= IDLE) && !running
}

fn snapshot<T: EventListener>(term: &mut Term<T>, limit: usize) -> String {
    let rows = term.screen_lines() as i32;
    let mut out = match term.mode().contains(TermMode::ALT_SCREEN) {
        true => serialize(term, limit) + "\x1b[?1049h\x1b[H",
        false => lines(term, term.topmost_line().0.max(-(limit as i32)), -1, true),
    };
    out += &lines(term, 0, rows - 1, false);
    let cursor = term.grid().cursor.point;
    out += &format!("\x1b[{};{}H", cursor.line.0 + 1, cursor.column.0 + 1);
    out.extend(MODES.iter().filter(|(mode, _)| term.mode().contains(*mode)).map(|(_, code)| *code));
    if !term.mode().contains(TermMode::SHOW_CURSOR) {
        out += "\x1b[?25l";
    }
    out
}

struct Host {
    client: Mutex<Option<(u64, TcpStream)>>,
    attached: AtomicBool,
    since: Mutex<Instant>,
    integration: Mutex<Integration>,
    code: Mutex<Option<i32>>,
    sender: OnceLock<EventLoopSender>,
    scrollback: usize,
    proof: String,
}

impl Host {
    fn send(&self, msg: Msg) {
        if let Some(sender) = self.sender.get() {
            let _ = sender.send(msg);
        }
    }

    fn detach(&self, slot: &mut Option<(u64, TcpStream)>) {
        *slot = None;
        self.attached.store(false, Ordering::Relaxed);
        *self.since.lock().unwrap() = Instant::now();
    }

    fn resize(&self, term: &mut Term<Events>, size: WindowSize) {
        let (cols, rows) = (size.num_cols as usize, size.num_lines as usize);
        if (cols, rows) != (term.columns(), term.screen_lines()) {
            term.resize(Size { cols, rows });
            self.send(Msg::Resize(size));
        }
    }
}

#[derive(Clone)]
struct Events(Arc<Host>);

impl EventListener for Events {
    fn send_event(&self, event: Event) {
        match event {
            Event::ChildExit(status) => *self.0.code.lock().unwrap() = status.code(),
            Event::PtyWrite(text) if !self.0.attached.load(Ordering::Relaxed) => self.0.send(Msg::Input(text.into_bytes().into())),
            _ => {}
        }
    }
}

struct Relay {
    pty: tty::Pty,
    term: Arc<FairMutex<Term<Events>>>,
    host: Arc<Host>,
    pump: Pump,
    poll: Option<Arc<Poller>>,
}

impl Relay {
    fn forward(&mut self, bytes: &[u8]) {
        let mut client = self.host.client.lock().unwrap();
        let replies = self.pump.feed(&mut self.term.lock_unfair(), &self.host.integration, bytes);
        if client.is_none() && !replies.is_empty() {
            let _ = self.pty.writer().write_all(&replies);
        }
        if let Some((_, stream)) = client.as_mut()
            && send(stream, OUTPUT, bytes).is_err()
        {
            let _ = stream.shutdown(Shutdown::Both);
            self.host.detach(&mut client);
        }
    }
}

impl Read for Relay {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let (cap, mut processed) = (buf.len().min(BURST), 0);
        while processed < BURST {
            match self.pty.reader().read(&mut buf[..cap]) {
                Ok(0) => return Ok(0),
                Ok(n) => {
                    self.forward(&buf[..n]);
                    processed += n;
                }
                Err(e) if processed > 0 && matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => return Ok(0),
                Err(e) => return Err(e),
            }
        }
        crate::shell_integration::read_again(self.poll.as_ref())?;
        Ok(0)
    }
}

impl EventedReadWrite for Relay {
    type Reader = Self;
    type Writer = <tty::Pty as EventedReadWrite>::Writer;

    unsafe fn register(&mut self, poll: &Arc<Poller>, event: Interest, mode: PollMode) -> io::Result<()> {
        self.poll = Some(poll.clone());
        unsafe { crate::shell_integration::register(&mut self.pty, poll, event, mode) }
    }

    fn reregister(&mut self, poll: &Arc<Poller>, event: Interest, mode: PollMode) -> io::Result<()> {
        self.pty.reregister(poll, event, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut Self {
        self
    }

    fn writer(&mut self) -> &mut Self::Writer {
        self.pty.writer()
    }
}

impl EventedPty for Relay {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.pty.next_child_event()
    }
}

impl OnResize for Relay {
    fn on_resize(&mut self, size: WindowSize) {
        self.pty.on_resize(size);
    }
}

fn client(mut stream: TcpStream, token: [u8; 16], host: Arc<Host>, term: Arc<FairMutex<Term<Events>>>, generation: u64) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut given = [0; 16];
    stream.read_exact(&mut given)?;
    if !same_secret(&given, &token) {
        return Ok(());
    }
    let (kind, body) = read_frame(&mut stream)?;
    if kind == KILL && !host.attached.load(Ordering::Relaxed) {
        host.send(Msg::Shutdown);
    }
    let Some(size) = decode(&body).filter(|_| kind == ATTACH) else { return Ok(()) };
    {
        let mut slot = host.client.lock().unwrap();
        if slot.is_some() {
            return Ok(());
        }
        let mut writer = stream.try_clone()?;
        let text = {
            let mut term = term.lock();
            host.resize(&mut term, size);
            snapshot(&mut term, host.scrollback)
        };
        send(&mut writer, READY, host.proof.as_bytes())?;
        send(&mut writer, OUTPUT, text.as_bytes())?;
        *slot = Some((generation, writer));
        host.attached.store(true, Ordering::Relaxed);
    }
    stream.set_read_timeout(None)?;
    loop {
        match read_frame(&mut stream) {
            Ok((INPUT, body)) => host.send(Msg::Input(body.into())),
            Ok((RESIZE, body)) => {
                if let Some(size) = decode(&body) {
                    host.resize(&mut term.lock(), size);
                }
            }
            Ok((KILL, _)) => host.send(Msg::Shutdown),
            _ => break,
        }
    }
    let mut slot = host.client.lock().unwrap();
    if slot.as_ref().is_some_and(|(g, _)| *g == generation) {
        host.detach(&mut slot);
    }
    Ok(())
}

fn publish(file: &Path, text: &str) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(text.as_bytes())
}

fn serve(spec: Spec) -> io::Result<()> {
    if !spec.file.is_absolute() || spec.file.extension().is_none_or(|e| e != "json") {
        return Err(io::Error::new(ErrorKind::InvalidInput, "the terminal host needs an absolute .json file"));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let token = random().to_le_bytes();
    let window = WindowSize { num_cols: spec.size.0.clamp(2, 1000), num_lines: spec.size.1.clamp(1, 1000), cell_width: 8, cell_height: 16 };
    let shell = tty::Shell::new(spec.program.clone(), spec.args.clone());
    let options = tty::Options { shell: Some(shell), working_directory: spec.cwd.clone(), env: spec.env.clone(), ..Default::default() };
    crate::shell::leave_folder();
    let pty = tty::new(&options, window, 0)?;
    let host = Arc::new(Host {
        client: Mutex::new(None),
        attached: AtomicBool::new(false),
        since: Mutex::new(Instant::now()),
        integration: Mutex::new(Integration::default()),
        code: Mutex::new(None),
        sender: OnceLock::new(),
        scrollback: spec.scrollback,
        proof: hex(&random().to_le_bytes()),
    });
    let events = Events(host.clone());
    let config = Config { scrolling_history: spec.scrollback, ..Default::default() };
    let term = Arc::new(FairMutex::new(Term::new(config, &Size { cols: window.num_cols as usize, rows: window.num_lines as usize }, events.clone())));
    let relay = Relay { pty, term: term.clone(), host: host.clone(), pump: Pump::default(), poll: None };
    let event_loop = EventLoop::new(term.clone(), events, relay, true, false)?;
    let _ = host.sender.set(event_loop.channel());
    let running = event_loop.spawn();
    let nonce = spec.env.get(crate::shell_integration::NONCE).cloned().unwrap_or_default();
    let text = serde_json::to_string(&Info { port: listener.local_addr()?.port(), pid: std::process::id(), token: hex(&token), proof: host.proof.clone(), nonce })?;
    publish(&spec.file, &text)?;
    let mut out = io::stdout();
    let _ = writeln!(out, "{text}").and_then(|()| out.flush());
    let shared = (host.clone(), term);
    std::thread::spawn(move || {
        for (generation, stream) in (0..).zip(listener.incoming()) {
            match stream {
                Ok(stream) => {
                    let (host, term) = (shared.0.clone(), shared.1.clone());
                    std::thread::spawn(move || client(stream, token, host, term, generation));
                }
                Err(e) if matches!(e.kind(), ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset | ErrorKind::Interrupted) => {}
                Err(_) => return,
            }
        }
    });
    let (file, check, watcher) = (spec.file.clone(), Duration::from_secs(spec.check), host.clone());
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(check);
            let detached = (!watcher.attached.load(Ordering::Relaxed)).then(|| watcher.since.lock().unwrap().elapsed());
            if expired(file.exists(), detached, watcher.integration.lock().unwrap().running()) {
                return watcher.send(Msg::Shutdown);
            }
        }
    });
    let ended = running.join();
    if let Some((_, stream)) = host.client.lock().unwrap().as_mut() {
        let code = *host.code.lock().unwrap();
        let _ = send(stream, EXIT, &code.map(|c| c.to_le_bytes().to_vec()).unwrap_or_default());
    }
    drop(ended);
    let _ = std::fs::remove_file(&spec.file);
    Ok(())
}

pub fn main() -> i32 {
    let Some(spec) = std::env::var(VAR).ok().and_then(|text| serde_json::from_str::<Spec>(&text).ok()) else { return 2 };
    unsafe { std::env::remove_var(VAR) };
    match serve(spec) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

pub struct Hosted {
    pub id: String,
    pub nonce: String,
    kill: Arc<AtomicBool>,
}

impl Hosted {
    pub fn kill(&self) {
        self.kill.store(true, Ordering::Relaxed);
    }
}

pub struct Remote {
    stream: TcpStream,
    inbox: Vec<u8>,
    left: usize,
    head: Vec<u8>,
    pending: usize,
    resize: Option<WindowSize>,
    exit: Option<Option<i32>>,
    poll: Option<Arc<Poller>>,
    ended: bool,
    kill: Arc<AtomicBool>,
}

#[cfg(windows)]
fn status(code: i32) -> ExitStatus {
    std::os::windows::process::ExitStatusExt::from_raw(code as u32)
}

#[cfg(not(windows))]
fn status(code: i32) -> ExitStatus {
    std::os::unix::process::ExitStatusExt::from_raw(code << 8)
}

impl Remote {
    fn receive(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left > 0 {
            let want = self.left.min(buf.len());
            let n = self.stream.read(&mut buf[..want])?;
            self.left -= n;
            return if n == 0 { Err(ErrorKind::UnexpectedEof.into()) } else { Ok(n) };
        }
        let body = if self.inbox.len() < 5 { 0 } else { length(&self.inbox)? };
        let mut part = vec![0; 5 + body - self.inbox.len()];
        let n = self.stream.read(&mut part)?;
        if n == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        self.inbox.extend_from_slice(&part[..n]);
        if self.inbox.len() == 5 && self.inbox[0] == OUTPUT {
            self.left = length(&self.inbox)?;
            self.inbox.clear();
        } else if let Some((EXIT, body)) = take(&mut self.inbox)? {
            self.exit = Some(<[u8; 4]>::try_from(body).ok().map(i32::from_le_bytes));
        }
        Ok(0)
    }

    fn end(&mut self) -> io::Result<()> {
        if !self.ended
            && let Some(poll) = &self.poll
        {
            let _ = self.stream.shutdown(Shutdown::Both);
            poll.modify_with_mode(&self.stream, Interest::readable(CHILD), PollMode::Level)?;
            self.ended = true;
        }
        Ok(())
    }

    fn send_head(&mut self) -> io::Result<()> {
        while !self.head.is_empty() {
            match self.stream.write(&self.head)? {
                0 => return Err(ErrorKind::WriteZero.into()),
                n => drop(self.head.drain(..n)),
            }
        }
        Ok(())
    }
}

impl Read for Remote {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.exit.is_none() {
            match self.receive(buf) {
                Ok(0) => {}
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Err(e),
                Err(_) => self.exit = Some(None),
            }
        }
        self.end()?;
        Ok(0)
    }
}

impl Write for Remote {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.pending == 0 {
            self.send_head()?;
            self.pending = buf.len().min(MAX);
            self.head = frame(INPUT, &[]);
            self.head[1..5].copy_from_slice(&(self.pending as u32).to_le_bytes());
        }
        self.send_head()?;
        let n = self.stream.write(&buf[..self.pending.min(buf.len())])?;
        self.pending -= n;
        if self.pending == 0
            && let Some(size) = self.resize.take()
        {
            self.head.extend(frame(RESIZE, &encode(size)));
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl EventedReadWrite for Remote {
    type Reader = Self;
    type Writer = Self;

    unsafe fn register(&mut self, poll: &Arc<Poller>, mut event: Interest, mode: PollMode) -> io::Result<()> {
        self.poll = Some(poll.clone());
        event.key = DATA;
        unsafe { poll.add_with_mode(&self.stream, event, mode) }
    }

    fn reregister(&mut self, poll: &Arc<Poller>, mut event: Interest, mode: PollMode) -> io::Result<()> {
        if self.ended {
            return Ok(());
        }
        event.key = DATA;
        poll.modify_with_mode(&self.stream, event, mode)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        poll.delete(&self.stream)
    }

    fn reader(&mut self) -> &mut Self {
        self
    }

    fn writer(&mut self) -> &mut Self {
        self
    }
}

impl EventedPty for Remote {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.ended.then(|| ChildEvent::Exited(self.exit.flatten().map(status)))
    }
}

impl OnResize for Remote {
    fn on_resize(&mut self, size: WindowSize) {
        match self.pending {
            0 => {
                self.head.extend(frame(RESIZE, &encode(size)));
                let _ = self.send_head();
            }
            _ => self.resize = Some(size),
        }
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        if self.kill.load(Ordering::Relaxed) {
            let mut tail = std::mem::take(&mut self.head);
            tail.resize(tail.len() + self.pending, 0);
            tail.extend(frame(KILL, &[]));
            let _ = self.stream.set_nonblocking(false);
            let _ = self.stream.set_write_timeout(Some(Duration::from_secs(2)));
            let _ = self.stream.write_all(&tail);
        }
    }
}

#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0;
        let running = GetExitCodeProcess(handle, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
        let _ = CloseHandle(handle);
        running
    }
}

#[cfg(not(windows))]
pub fn alive(_: u32) -> bool {
    true
}

fn knock(dir: &Path, id: &str) -> io::Result<(TcpStream, Info)> {
    if id.is_empty() || id.len() > 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::Error::new(ErrorKind::InvalidInput, "not a terminal host id"));
    }
    let file = dir.join(format!("{id}.json"));
    let info: Info = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    let token = unhex::<16>(&info.token).ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "the terminal host file has no valid token"))?;
    if !alive(info.pid) {
        let _ = std::fs::remove_file(&file);
        return Err(io::Error::new(ErrorKind::NotFound, "the terminal host is gone"));
    }
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, info.port));
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(1)).inspect_err(|e| {
        if e.kind() == ErrorKind::ConnectionRefused {
            let _ = std::fs::remove_file(&file);
        }
    })?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(&token)?;
    Ok((stream, info))
}

pub fn attach(dir: &Path, id: &str, window: WindowSize) -> io::Result<(Remote, Hosted)> {
    let (mut stream, info) = knock(dir, id)?;
    stream.write_all(&frame(ATTACH, &encode(window)))?;
    let (kind, proof) = read_frame(&mut stream)?;
    if kind != READY || proof != info.proof.as_bytes() {
        return Err(io::Error::new(ErrorKind::ConnectionRefused, "the terminal host refused the connection"));
    }
    stream.set_read_timeout(None)?;
    let (remote, kill) = remote(stream)?;
    Ok((remote, Hosted { id: id.to_owned(), nonce: info.nonce, kill }))
}

fn remote(stream: TcpStream) -> io::Result<(Remote, Arc<AtomicBool>)> {
    stream.set_nonblocking(true)?;
    let kill = Arc::new(AtomicBool::new(false));
    let remote = Remote {
        stream,
        inbox: vec![],
        left: 0,
        head: vec![],
        pending: 0,
        resize: None,
        exit: None,
        poll: None,
        ended: false,
        kill: kill.clone(),
    };
    Ok((remote, kill))
}

pub fn reap(dir: &Path, keep: &[&str]) {
    let ids = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some(e.path().file_stem()?.to_str()?.to_owned()));
    for id in ids.filter(|id| !keep.contains(&id.as_str())) {
        if let Ok((mut stream, _)) = knock(dir, &id) {
            let _ = stream.write_all(&frame(KILL, &[]));
        }
    }
}

fn command() -> io::Result<Command> {
    let mut command = Command::new(crate::update::exe()?);
    match cfg!(test) {
        true => command.args(["termhost::tests::host_process", "--exact", "--ignored", "--nocapture"]),
        false => command.arg("--terminal-host"),
    };
    Ok(command)
}

fn spawn(mut command: Command) -> io::Result<Child> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED: u32 = 0x8 | 0x200;
        const BREAKAWAY: u32 = 0x0100_0000;
        if let Ok(child) = command.creation_flags(DETACHED | BREAKAWAY).spawn() {
            return Ok(child);
        }
        command.creation_flags(DETACHED);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.spawn()
}

pub fn start(dir: &Path, program: &str, args: &[String], env: &HashMap<String, String>, cwd: Option<&Path>, window: WindowSize, scrollback: usize) -> io::Result<(Remote, Hosted)> {
    let id = format!("{:016x}", random() as u64);
    let file = dir.join(format!("{id}.json"));
    let size = (window.num_cols, window.num_lines);
    let check = if cfg!(test) { 1 } else { 600 };
    let spec = Spec { file, program: program.to_owned(), args: args.to_vec(), env: env.clone(), cwd: cwd.map(Path::to_path_buf), size, scrollback, check };
    std::fs::create_dir_all(dir)?;
    let mut command = command()?;
    command.env(VAR, serde_json::to_string(&spec)?).current_dir(std::env::temp_dir());
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = spawn(command)?;
    let out = child.stdout.take().ok_or_else(|| io::Error::other("the terminal host has no output pipe"))?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(io::BufReader::new(out).lines().map_while(Result::ok).any(|line| line.contains("\"token\""))));
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(true) => attach(dir, &id, window),
        _ => {
            let _ = child.kill();
            Err(io::Error::other("the terminal host did not start"))
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::index::{Column, Line, Point};

    #[test]
    #[ignore]
    fn host_process() {
        if std::env::var_os(VAR).is_some() {
            std::process::exit(main());
        }
    }

    pub struct Hosts {
        pub dir: PathBuf,
        pids: Mutex<Vec<u32>>,
    }

    impl Hosts {
        pub fn new(name: &str) -> Self {
            Self::at(std::env::temp_dir().join(format!("halo-hosts-{name}-{}", std::process::id())))
        }

        pub fn at(dir: PathBuf) -> Self {
            let _ = std::fs::remove_dir_all(&dir);
            Self { dir, pids: Mutex::new(vec![]) }
        }

        pub fn pid(&self, id: &str) -> u32 {
            let info: Info = serde_json::from_str(&std::fs::read_to_string(self.dir.join(format!("{id}.json"))).unwrap()).unwrap();
            self.pids.lock().unwrap().push(info.pid);
            info.pid
        }

        pub fn gone(&self, id: &str, pid: u32) -> bool {
            until(|| !alive(pid) && !self.dir.join(format!("{id}.json")).exists())
        }
    }

    impl Drop for Hosts {
        fn drop(&mut self) {
            let files = std::fs::read_dir(&self.dir).into_iter().flatten().flatten();
            let found = files.filter_map(|e| serde_json::from_str::<Info>(&std::fs::read_to_string(e.path()).ok()?).ok()).map(|info| info.pid);
            let mut pids = self.pids.lock().unwrap().clone();
            pids.extend(found);
            for pid in pids.into_iter().filter(|pid| alive(*pid)) {
                let _ = match cfg!(windows) {
                    true => Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).output(),
                    false => Command::new("kill").args(["-9", &pid.to_string()]).output(),
                };
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    pub fn until(what: impl Fn() -> bool) -> bool {
        until_mut(what)
    }

    fn until_mut(mut what: impl FnMut() -> bool) -> bool {
        let started = Instant::now();
        while !what() && started.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(50));
        }
        what()
    }

    const WINDOW: WindowSize = WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 16 };

    fn shell(hosts: &Hosts) -> (Remote, Hosted, u32) {
        let (program, args): (&str, Vec<String>) = if cfg!(windows) { ("cmd.exe", vec![]) } else { ("sh", vec![]) };
        let (remote, hosted) = start(&hosts.dir, program, &args, &HashMap::new(), None, WINDOW, 1000).unwrap();
        let pid = hosts.pid(&hosted.id);
        (remote, hosted, pid)
    }

    fn blocking(remote: &Remote) -> TcpStream {
        let stream = remote.stream.try_clone().unwrap();
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        stream
    }

    #[test]
    fn frames_survive_split_reads_and_refuse_oversized_ones() {
        let mut wire = [frame(OUTPUT, b"hello"), frame(EXIT, &7i32.to_le_bytes()), frame(READY, &[])].concat();
        let mut inbox = wire[..3].to_vec();
        assert_eq!(take(&mut inbox).unwrap(), None);
        inbox.extend_from_slice(&wire[3..9]);
        assert_eq!(take(&mut inbox).unwrap(), None);
        inbox.extend_from_slice(&wire[9..]);
        assert_eq!(take(&mut inbox).unwrap(), Some((OUTPUT, b"hello".to_vec())));
        assert_eq!(take(&mut inbox).unwrap(), Some((EXIT, 7i32.to_le_bytes().to_vec())));
        assert_eq!(take(&mut inbox).unwrap(), Some((READY, vec![])));
        assert!(inbox.is_empty());
        assert_eq!(read_frame(&mut &wire[..]).unwrap(), (OUTPUT, b"hello".to_vec()));
        wire[1..5].copy_from_slice(&(MAX as u32 + 1).to_le_bytes());
        assert!(take(&mut wire.clone()).is_err() && read_frame(&mut &wire[..]).is_err());
        let mut sent = vec![];
        send(&mut sent, OUTPUT, &vec![b'x'; MAX + 3]).unwrap();
        assert_eq!((take(&mut sent).unwrap().unwrap().1.len(), take(&mut sent).unwrap().unwrap().1.len()), (MAX, 3));
        let size = WindowSize { num_cols: 120, num_lines: 40, cell_width: 9, cell_height: 18 };
        let parts = |s: Option<WindowSize>| s.map(|s| (s.num_cols, s.num_lines, s.cell_width, s.cell_height));
        assert_eq!(parts(decode(&encode(size))), Some((120, 40, 9, 18)));
        assert_eq!(parts(decode(&encode(WindowSize { num_cols: 0, num_lines: 0, ..size }))), Some((2, 1, 9, 18)));
        assert!(decode(&[1, 2, 3]).is_none());
        let token = random().to_le_bytes();
        assert_eq!(unhex(&hex(&token)), Some(token));
        assert!(unhex::<16>("zz").is_none() && same_secret(&token, &token) && !same_secret(&token, &[0; 16]));
        assert_ne!(random(), random());
    }

    #[test]
    fn a_kept_alive_client_reads_a_burst_and_then_the_exit() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let (client, _) = remote(TcpStream::connect(listener.local_addr().unwrap()).unwrap()).unwrap();
        let mut stream = listener.accept().unwrap().0;
        std::thread::spawn({
            let mut stream = stream.try_clone().unwrap();
            move || send(&mut stream, OUTPUT, crate::shell_integration::tests::burst().as_bytes())
        });
        crate::shell_integration::tests::swallows_a_burst(client);

        let (mut client, _) = remote(TcpStream::connect(listener.local_addr().unwrap()).unwrap()).unwrap();
        stream = listener.accept().unwrap().0;
        let wire = [frame(READY, &[]), frame(OUTPUT, b"hello"), frame(OUTPUT, b""), frame(EXIT, &7i32.to_le_bytes())].concat();
        for byte in &wire {
            stream.write_all(&[*byte]).unwrap();
        }
        let (mut text, mut buf) = (vec![], [0; 3]);
        assert!(until_mut(|| {
            if let Ok(n) = client.read(&mut buf) {
                text.extend_from_slice(&buf[..n]);
            }
            client.exit.is_some()
        }));
        assert_eq!((text.as_slice(), client.exit), (&b"hello"[..], Some(Some(7))));
    }

    #[cfg(windows)]
    #[test]
    fn a_host_passes_on_a_burst_that_waited_for_its_client() {
        let hosts = Hosts::new("burst");
        let (remote, hosted, pid) = shell(&hosts);
        let file = hosts.dir.join("burst.txt");
        let lines = 40_000;
        std::fs::write(&file, (0..lines).map(|i| format!("{i:06} {}\r\n", "x".repeat(60))).collect::<String>()).unwrap();
        let mut stream = blocking(&remote);
        send(&mut stream, INPUT, format!("type {}\r", file.display()).as_bytes()).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        let mut text = vec![];
        let last = format!("{:06} {}", lines - 1, "x".repeat(60)).into_bytes();
        let mut from = 0;
        while !text[from..].windows(last.len()).any(|w| w == last) {
            from = text.len().saturating_sub(last.len());
            let (kind, body) = read_frame(&mut stream).expect("the host goes on sending");
            assert_eq!(kind, OUTPUT);
            text.extend(body);
        }
        hosted.kill();
        drop(remote);
        assert!(hosts.gone(&hosted.id, pid));
    }

    #[test]
    fn a_program_that_took_over_the_port_of_a_host_gets_no_terminal() {
        let dir = std::env::temp_dir().join(format!("halo-hosts-port-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let text = serde_json::to_string(&Info { port: listener.local_addr().unwrap().port(), pid: std::process::id(), token: hex(&[7; 16]), proof: "ab".into(), nonce: "n1".into() }).unwrap();
        let taken = std::thread::spawn(move || {
            for proof in [&b""[..], b"wrong", b"ab"] {
                let mut stream = listener.accept().unwrap().0;
                stream.read_exact(&mut [0; 16]).unwrap();
                read_frame(&mut stream).unwrap();
                stream.write_all(&frame(READY, proof)).unwrap();
            }
        });
        std::fs::write(dir.join("00ff.json"), text).unwrap();
        let found: Vec<_> = (0..3).map(|_| attach(&dir, "00ff", WINDOW).ok().map(|(_, hosted)| hosted.nonce)).collect();
        assert_eq!(found, [None, None, Some("n1".to_owned())]);
        taken.join().unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn idle_hosts_end_only_when_detached_long_enough_and_quiet_or_when_their_file_is_gone() {
        let week = Some(IDLE);
        assert!(expired(false, None, true));
        assert!(expired(true, week, false));
        assert!(!expired(true, week, true));
        assert!(!expired(true, None, false));
        assert!(!expired(true, Some(IDLE - Duration::from_secs(1)), false));
    }

    #[test]
    fn a_snapshot_rebuilds_the_screen_cursor_and_modes() {
        let make = |text: &str| {
            let mut term = Term::new(Config { scrolling_history: 100, ..Default::default() }, &Size { cols: 10, rows: 4 }, VoidListener);
            crate::terminal_restore::print(&mut term, text);
            term
        };
        let screen = |term: &Term<VoidListener>| (0..4).map(|l| term.bounds_to_string(Point::new(Line(l), Column(0)), Point::new(Line(l), Column(9)))).collect::<Vec<_>>();
        let mut original = make("one\r\ntwo\r\nthree\r\nfour\r\nfive\r\n\x1b[31mred\x1b[0m\r\n$ ab\x1b[2D\x1b[?2004h\x1b[?1h");
        let mut copy = make("History restored\r\n");
        crate::terminal_restore::print(&mut copy, &snapshot(&mut original, 1000));
        assert_eq!(screen(&copy), screen(&original));
        assert_eq!(copy.grid().cursor.point, original.grid().cursor.point);
        assert!(copy.mode().contains(TermMode::BRACKETED_PASTE | TermMode::APP_CURSOR));
        assert!(copy.bounds_to_string(Point::new(Line(-3), Column(0)), Point::new(Line(-1), Column(9))).contains("two"));
        let mut full = make("shell\r\n\x1b[?1049h\x1b[2;3Hvim\x1b[?25l");
        let mut copy = make("");
        crate::terminal_restore::print(&mut copy, &snapshot(&mut full, 1000));
        assert!(copy.mode().contains(TermMode::ALT_SCREEN) && !copy.mode().contains(TermMode::SHOW_CURSOR));
        assert_eq!((screen(&copy), copy.grid().cursor.point), (screen(&full), full.grid().cursor.point));
        copy.swap_alt();
        assert!(screen(&copy)[0].starts_with("shell"));
    }

    #[cfg(windows)]
    #[test]
    fn a_host_refuses_a_wrong_token_and_a_second_client_and_ends_when_killed() {
        let hosts = Hosts::new("refuse");
        let (remote, hosted, pid) = shell(&hosts);
        let info: Info = serde_json::from_str(&std::fs::read_to_string(hosts.dir.join(format!("{}.json", hosted.id))).unwrap()).unwrap();
        let mut wrong = TcpStream::connect((Ipv4Addr::LOCALHOST, info.port)).unwrap();
        wrong.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        wrong.write_all(&[&[0; 16][..], &frame(ATTACH, &encode(WINDOW))].concat()).unwrap();
        assert!(!matches!(wrong.read(&mut [0; 16]), Ok(n) if n > 0));
        assert!(attach(&hosts.dir, &hosted.id, WINDOW).is_err());
        reap(&hosts.dir, &[]);
        std::thread::sleep(Duration::from_millis(500));
        assert!(alive(pid), "a host with a client is not reaped");
        hosted.kill();
        drop(remote);
        assert!(hosts.gone(&hosted.id, pid));
    }

    #[cfg(windows)]
    #[test]
    fn a_host_ends_when_its_shell_exits_and_reports_the_code() {
        let hosts = Hosts::new("exit");
        let (remote, hosted, pid) = shell(&hosts);
        let mut stream = blocking(&remote);
        send(&mut stream, INPUT, b"exit 3\r").unwrap();
        let code = std::iter::from_fn(|| read_frame(&mut stream).ok()).find(|(kind, _)| *kind == EXIT).map(|(_, body)| body);
        assert_eq!(code, Some(3i32.to_le_bytes().to_vec()));
        assert!(hosts.gone(&hosted.id, pid));
    }

    #[cfg(windows)]
    #[test]
    fn detached_hosts_end_when_their_file_is_deleted_or_they_are_reaped() {
        let hosts = Hosts::new("reap");
        let (first, kept, first_pid) = shell(&hosts);
        let (second, gone, second_pid) = shell(&hosts);
        drop((first, second));
        std::thread::sleep(Duration::from_millis(500));
        std::fs::remove_file(hosts.dir.join(format!("{}.json", gone.id))).unwrap();
        assert!(until(|| !alive(second_pid)));
        let (third, reaped, third_pid) = shell(&hosts);
        drop(third);
        assert!(until(|| {
            reap(&hosts.dir, &[&kept.id]);
            !alive(third_pid)
        }));
        assert!(hosts.gone(&reaped.id, third_pid) && alive(first_pid));
    }
}
