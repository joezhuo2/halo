mod panel;
#[cfg(test)]
mod tests;

use crate::command::Command;
use crate::lsp::{Diagnostic, Lsp};
use crate::settings::{Settings, ShellProfile};
use crate::shell::Shell;
use crate::shell_integration::{Integration, NONCE, Record, Tap};
use crate::terminal_find::FindBar;
use crate::terminal_links::{Link, Target};
use crate::terminal_quickfix::Fix;
use crate::terminal_restore::{Place, Saved};
use crate::terminal_suggest::{Item, Kind};
use crate::theme::Theme;
use crate::ui::{self, icons};
use crate::util::background;
use alacritty_terminal::event::{Event as TermEvent, EventListener, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty::{self, EventedPty};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Event, EventFilter, FontId, Id, Key, Layout, Modifiers, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
pub use panel::{BottomPanel, PanelTab};
use panel::{PortRow, list_ports};

const SHOWN_GAP: Duration = Duration::from_millis(16);
const HIDDEN_GAP: Duration = Duration::from_millis(500);
const BURST: Duration = Duration::from_millis(48);
const EGUI_EARLY: Duration = Duration::from_micros(16_667);

static FRAMES: AtomicU64 = AtomicU64::new(0);

pub fn begin_frame() {
    FRAMES.fetch_add(1, Ordering::Relaxed);
}

#[derive(Default)]
struct Pace {
    next: Option<Instant>,
    planned: Option<Instant>,
    frame: u64,
}

impl Pace {
    fn wait(&mut self, now: Instant, frame: u64, gap: Duration) -> Option<Duration> {
        let waiting = self.planned.filter(|at| *at > now);
        if waiting.is_some() && self.frame == frame {
            return None;
        }
        let at = waiting.unwrap_or_else(|| {
            let floor = now.checked_sub(BURST).unwrap_or(now);
            let from = self.next.map_or(floor, |at| at.clamp(floor, now + gap));
            self.next = Some(from + gap);
            from.max(now)
        });
        (self.planned, self.frame) = (Some(at), frame);
        Some((at - now).min(gap))
    }
}

struct Shared {
    pace: Mutex<Pace>,
    written: AtomicU64,
    drawn: AtomicU64,
    exited: AtomicBool,
    title: Mutex<Option<String>>,
    sender: Mutex<Option<EventLoopSender>>,
    code: Mutex<Option<i32>>,
    window: Mutex<WindowSize>,
    bells: AtomicU64,
    typed: Mutex<Option<Instant>>,
    entered: AtomicBool,
}

#[derive(Clone)]
struct Proxy {
    ctx: egui::Context,
    shared: Arc<Shared>,
}

impl Proxy {
    fn reply(&self, text: String) {
        if let Some(sender) = self.shared.sender.lock().unwrap().as_ref() {
            let _ = sender.send(Msg::Input(text.into_bytes().into()));
        }
    }

    fn output(&self) {
        self.shared.written.fetch_add(1, Ordering::Relaxed);
        let frame = FRAMES.load(Ordering::Relaxed);
        let gap = if self.shared.drawn.load(Ordering::Relaxed) + 1 < frame { HIDDEN_GAP } else { SHOWN_GAP };
        let wait = self.shared.pace.lock().unwrap().wait(Instant::now(), frame, gap);
        if let Some(wait) = wait {
            self.ctx.request_repaint_after(wait + EGUI_EARLY);
        }
    }
}

impl EventListener for Proxy {
    fn send_event(&self, event: TermEvent) {
        match event {
            TermEvent::Title(title) => *self.shared.title.lock().unwrap() = Some(title),
            TermEvent::ResetTitle => *self.shared.title.lock().unwrap() = None,
            TermEvent::ChildExit(status) => *self.shared.code.lock().unwrap() = Some(code_of(status)),
            TermEvent::Exit => self.shared.exited.store(true, Ordering::Relaxed),
            TermEvent::Bell => drop(self.shared.bells.fetch_add(1, Ordering::Relaxed)),
            TermEvent::PtyWrite(text) => return self.reply(text),
            TermEvent::TextAreaSizeRequest(format) => return self.reply(format(*self.shared.window.lock().unwrap())),
            _ => return self.output(),
        }
        self.ctx.request_repaint();
    }
}

fn code_of(status: std::process::ExitStatus) -> i32 {
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
        return 128 + signal;
    }
    status.code().unwrap_or(-1)
}

enum Choice {
    Complete(Item),
    Fix(Fix),
}

struct Pick {
    rows: Vec<(String, &'static str, &'static str, Choice)>,
    selected: Option<usize>,
    reveal: bool,
    fixes: bool,
    at: Option<Pos2>,
}

fn kind_look(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::History => (icons::CLOCK_COUNTER_CLOCKWISE, "history"),
        Kind::Command => (icons::TERMINAL_WINDOW, "command"),
        Kind::Sub => (icons::CARET_RIGHT, "subcommand"),
        Kind::Flag => (icons::FLAG, "flag"),
        Kind::Folder => (icons::FOLDER, "folder"),
        Kind::File => (icons::FILE, "file"),
    }
}

fn owners(port: u16, rows: &[PortRow]) -> Vec<(String, Fix)> {
    let used = || rows.iter().filter(|r| r.port == port);
    let stop = |r: &PortRow| {
        let fix = Fix::Stop { port, pid: r.pid.clone(), process: r.process.clone() };
        r.pid.parse::<u32>().is_ok_and(|pid| pid > 0).then(|| (format!("Free port {port}: stop {} (PID {})", r.process, r.pid), fix))
    };
    let stops: Vec<_> = used().filter_map(stop).collect();
    match (stops.is_empty(), used().next()) {
        (false, _) => stops,
        (_, Some(_)) => vec![(format!("Port {port} is used by a process of another user, which Halo cannot stop"), Fix::FreePort(port))],
        _ => vec![(format!("No process that you can stop is listening on port {port}"), Fix::FreePort(port))],
    }
}

fn free_port(port: u16, pid: String, process: String) {
    std::thread::spawn(move || {
        if !list_ports().iter().any(|r| (r.port, &r.pid, &r.process) == (port, &pid, &process)) {
            return ui::notify(format!("{process} (PID {pid}) is no longer listening on port {port}."));
        }
        let (program, args) = if cfg!(windows) { ("taskkill", vec!["/PID", pid.as_str(), "/F"]) } else { ("kill", vec![pid.as_str()]) };
        let stopped = hidden_command(program).args(args).status().is_ok_and(|s| s.success());
        ui::notify(match stopped {
            true => format!("Stopped {process} (PID {pid}) to free port {port}."),
            false => format!("Could not stop {process} (PID {pid}) on port {port}."),
        });
    });
}

pub struct Size {
    pub cols: usize,
    pub rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

pub fn xterm_color(index: u8) -> Color32 {
    if index >= 232 {
        let level = 8 + 10 * (index - 232);
        return Color32::from_rgb(level, level, level);
    }
    let i = index.saturating_sub(16);
    let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
    Color32::from_rgb(level(i / 36), level((i / 6) % 6), level(i % 6))
}

fn resolve(color: AnsiColor, theme: &Theme) -> Option<Color32> {
    Some(match color {
        AnsiColor::Spec(rgb) => Color32::from_rgb(rgb.r, rgb.g, rgb.b),
        AnsiColor::Indexed(i) if i < 16 => theme.ansi[i as usize],
        AnsiColor::Indexed(i) => xterm_color(i),
        AnsiColor::Named(name) => match name as usize {
            i @ 0..=15 => theme.ansi[i],
            i @ 259..=266 => ui::mix(theme.ansi[i - 259], theme.panel, 0.35),
            i if i == NamedColor::Background as usize => return None,
            i if i == NamedColor::Cursor as usize => theme.accent,
            i if i == NamedColor::DimForeground as usize => theme.text_dim,
            _ => theme.text,
        },
    })
}

fn word_step(line: &[char], col: usize, forward: bool, word: bool) -> usize {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let len = line.len();
    let mut i = col.min(len);
    match (word, forward) {
        (false, true) => return (i + 1).min(len),
        (false, false) => return i.saturating_sub(1),
        (true, true) => {
            while i < len && !is_word(line[i]) {
                i += 1;
            }
            while i < len && is_word(line[i]) {
                i += 1;
            }
        }
        (true, false) => {
            while i > 0 && !is_word(line[i - 1]) {
                i -= 1;
            }
            while i > 0 && is_word(line[i - 1]) {
                i -= 1;
            }
        }
    }
    i
}

fn windows_word_erase(program: &str) -> bool {
    cfg!(windows) && Shell::of(program) != Shell::Posix
}

fn is_shell(program: &str) -> bool {
    let name = program.trim_matches('"').rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    ["cmd", "powershell", "pwsh", "pwsh-preview", "bash", "sh", "zsh", "fish", "dash", "ksh", "csh", "tcsh", "nu", "elvish", "xonsh"].contains(&name)
}

fn encode_mouse(button: u8, pressed: bool, column: usize, row: usize, sgr: bool) -> Vec<u8> {
    if sgr {
        return format!("\x1b[<{button};{};{}{}", column + 1, row + 1, if pressed { 'M' } else { 'm' }).into_bytes();
    }
    let byte = |n: usize| (n + 33).min(255) as u8;
    vec![0x1b, b'[', b'M', 32 + if pressed { button } else { button | 3 }, byte(column), byte(row)]
}

fn encode_wheel(up: bool, column: usize, row: usize, sgr: bool) -> Vec<u8> {
    encode_mouse(if up { 64 } else { 65 }, true, column, row, sgr)
}

fn one_for_alt(events: &mut Vec<Event>, mac: bool) {
    let mut at = 0;
    while at + 1 < events.len() {
        if let [Event::Key { key, pressed: true, modifiers, .. }, Event::Text(_)] = &events[at..at + 2]
            && modifiers.alt
            && !modifiers.ctrl
            && !modifiers.command
        {
            if mac {
                events.remove(at);
            } else if encode_key(*key, *modifiers, false, false).is_some() {
                events.remove(at + 1);
            } else if let Event::Text(text) = &mut events[at + 1]
                && matches!(text.as_bytes(), [b] if b.is_ascii_punctuation() && *b != b'[')
            {
                text.insert(0, '\x1b');
            }
        }
        at += 1;
    }
}

fn encode_key(key: Key, m: Modifiers, app_cursor: bool, windows_word_erase: bool) -> Option<Vec<u8>> {
    let mods = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
    let arrow = |c: char| match (mods > 1, app_cursor) {
        (true, _) => format!("\x1b[1;{mods}{c}"),
        (false, true) => format!("\x1bO{c}"),
        (false, false) => format!("\x1b[{c}"),
    };
    let tilde = |n: u8| if mods > 1 { format!("\x1b[{n};{mods}~") } else { format!("\x1b[{n}~") };
    let low_f = |c: char| if mods > 1 { format!("\x1b[1;{mods}{c}") } else { format!("\x1bO{c}") };
    let alt = |s: &str| if m.alt { format!("\x1b{s}") } else { s.to_owned() };
    let text = match key {
        Key::ArrowUp => arrow('A'),
        Key::ArrowDown => arrow('B'),
        Key::ArrowRight => arrow('C'),
        Key::ArrowLeft => arrow('D'),
        Key::Home => arrow('H'),
        Key::End => arrow('F'),
        Key::Insert => tilde(2),
        // readline and PSReadLine both delete the word to the right on Alt+D
        Key::Delete if m.ctrl && !m.shift && !m.alt => "d".to_owned(),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F1 => low_f('P'),
        Key::F2 => low_f('Q'),
        Key::F3 => low_f('R'),
        Key::F4 => low_f('S'),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        Key::Enter => alt("\r"),
        Key::Tab if m.shift => "\x1b[Z".to_owned(),
        Key::Tab => "\t".to_owned(),
        Key::Backspace if m.ctrl => alt(if windows_word_erase { "\x08" } else { "\x17" }),
        Key::Backspace => alt("\x7f"),
        Key::Escape => "\x1b".to_owned(),
        Key::Space if m.ctrl => "\0".to_owned(),
        other => {
            let name = other.name();
            let byte = match name.as_bytes() {
                [b] if b.is_ascii_alphabetic() => *b,
                _ => match other {
                    Key::OpenBracket => b'[',
                    Key::Backslash => b'\\',
                    Key::CloseBracket => b']',
                    Key::Slash if m.ctrl && !m.alt => b'_',
                    Key::Minus if m.ctrl && m.shift && !m.alt => b'_',
                    Key::Num6 if m.ctrl && !m.alt => b'^',
                    _ => return None,
                },
            };
            if m.ctrl {
                alt(&((byte.to_ascii_uppercase() & 0x1f) as char).to_string())
            } else if m.alt && byte.is_ascii_alphabetic() {
                let c = if m.shift { byte.to_ascii_uppercase() } else { byte.to_ascii_lowercase() };
                format!("\x1b{}", c as char)
            } else {
                return None;
            }
        }
    };
    Some(text.into_bytes())
}

#[derive(Clone, Default)]
pub struct Look {
    font: bool,
    size: f32,
    line_height: f32,
    cursor: String,
    blink: bool,
    scrollback: usize,
    copy_on_select: bool,
    right_click: String,
    suggest: bool,
    sticky: bool,
    images: bool,
}

static LOOK: Mutex<Option<Look>> = Mutex::new(None);

#[cfg(test)]
thread_local!(static HERE: std::cell::RefCell<Option<Look>> = const { std::cell::RefCell::new(None) });

pub fn configure(s: &Settings) {
    *LOOK.lock().unwrap() = Some(Look {
        font: !s.terminal_font_family.is_empty(),
        size: s.terminal_font_size,
        line_height: s.terminal_line_height,
        cursor: s.terminal_cursor_style.clone(),
        blink: s.terminal_cursor_blinking && !crate::a11y::reduced(),
        scrollback: s.terminal_scrollback,
        copy_on_select: s.terminal_copy_on_selection,
        right_click: s.terminal_right_click.clone(),
        suggest: s.terminal_suggest,
        sticky: s.terminal_sticky_scroll,
        images: s.terminal_images,
    });
}

fn look() -> Look {
    #[cfg(test)]
    if let Some(look) = HERE.with_borrow(Clone::clone) {
        return look;
    }
    let fallback = Look { line_height: 1.15, blink: true, scrollback: 5000, suggest: true, sticky: true, images: true, ..Default::default() };
    LOOK.lock().unwrap().clone().unwrap_or(fallback)
}

type HoveredLink = (i32, Vec<(usize, usize)>, Link);

fn grid_rows(term: &Term<Proxy>, from: i32, to: i32) -> Vec<(Vec<char>, bool)> {
    let last = term.last_column();
    let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
    (from..=to)
        .map(|line| {
            let row = &term.grid()[Line(line)];
            let chars = (0..=last.0).map(|c| if row[Column(c)].flags.intersects(spacer) { '\0' } else { row[Column(c)].c }).collect();
            (chars, row[last].flags.contains(Flags::WRAPLINE))
        })
        .collect()
}

fn find_text(term: &Term<Proxy>) -> (String, Vec<(usize, usize)>) {
    let top = term.topmost_line().0;
    let (text, cells) = crate::terminal_links::join(&grid_rows(term, top, term.bottommost_line().0));
    let (mut out, mut at) = (String::with_capacity(text.len()), Vec::with_capacity(cells.len()));
    for (c, cell) in text.chars().zip(cells) {
        let marks = if c == '\n' { None } else { term.grid()[Line(top + cell.0 as i32)][Column(cell.1)].zerowidth() };
        for c in std::iter::once(c).chain(marks.into_iter().flatten().copied()) {
            out.push(c);
            at.push(cell);
        }
    }
    (out, at)
}

pub struct Terminal {
    term: Arc<FairMutex<Term<Proxy>>>,
    sender: EventLoopSender,
    shared: Arc<Shared>,
    pub name: String,
    pub id: u64,
    pub home: Option<PathBuf>,
    size: (usize, usize),
    focused: bool,
    want_focus: bool,
    wheel: f32,
    presses: u8,
    wheeled: bool,
    reporting: bool,
    held: Option<u8>,
    mouse_at: Point,
    last_input: f64,
    task: Option<String>,
    pub pid: Option<u32>,
    start_dir: Option<PathBuf>,
    integration: Arc<Mutex<Integration>>,
    links: (i32, String, Vec<(usize, usize)>, Vec<Link>),
    find: FindBar,
    pub label: Option<String>,
    pub color: Option<usize>,
    pub profile: Option<ShellProfile>,
    restored: bool,
    key_sel: Option<Point>,
    windows_word_erase: bool,
    shell: Shell,
    pick: Option<Pick>,
    looking: Option<Receiver<Vec<PortRow>>>,
    suggest_for: Option<String>,
    force_suggest: bool,
    fixes: (i64, Vec<(String, Fix)>),
    pub hit: Option<(egui::Response, egui::Vec2)>,
    host: Option<crate::termhost::Hosted>,
    recalled: usize,
    all: Option<Input>,
    interrupt: Option<(f64, usize)>,
    settled: bool,
    #[cfg(test)]
    sent: Mutex<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Input {
    start: Point,
    end: Point,
    before: usize,
    after: usize,
    last: bool,
}

enum Backend<'a> {
    Local,
    Start(&'a Path, usize),
    Attach(crate::termhost::Remote, crate::termhost::Hosted),
}

const START: WindowSize = WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 16 };

static TOLD: AtomicBool = AtomicBool::new(false);

fn run<P: EventedPty + OnResize + Send + 'static>(
    pty: P,
    term: &Arc<FairMutex<Term<Proxy>>>,
    proxy: Proxy,
    integration: Arc<Mutex<Integration>>,
    drain: bool,
) -> std::io::Result<EventLoopSender> {
    let event_loop = EventLoop::new(term.clone(), proxy.clone(), Tap::new(pty, term.clone(), integration, proxy, drain), drain, false)?;
    let sender = event_loop.channel();
    event_loop.spawn();
    Ok(sender)
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

impl Terminal {
    #[cfg(test)]
    pub fn spawn(id: u64, name: &str, program: &str, args: &[String], cwd: Option<&Path>, ctx: egui::Context) -> std::io::Result<Self> {
        Self::start(id, name, program, args, &HashMap::new(), cwd, None, "", Backend::Local, ctx)
    }

    pub fn spawn_with(id: u64, name: &str, program: &str, args: &[String], cwd: Option<&Path>, env: &[(String, String)], ctx: egui::Context) -> std::io::Result<Self> {
        Self::start(id, name, program, args, &env.iter().cloned().collect(), cwd, None, "", Backend::Local, ctx)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_shell(id: u64, profile: &ShellProfile, cwd: Option<&Path>, integrate: bool, prelude: &str, extra: &[(String, String)], link: Backend, ctx: egui::Context) -> std::io::Result<Self> {
        let (args, env) = match integrate {
            true => crate::shell_integration::prepare(&profile.program, &profile.args, extra),
            false => (profile.args.clone(), extra.iter().cloned().collect()),
        };
        let mut terminal = Self::start(id, &profile.name, &profile.program, &args, &env, cwd, None, prelude, link, ctx)?;
        terminal.profile = Some(profile.clone());
        Ok(terminal)
    }

    #[allow(clippy::too_many_arguments)]
    fn start(
        id: u64,
        name: &str,
        program: &str,
        args: &[String],
        env: &HashMap<String, String>,
        cwd: Option<&Path>,
        task: Option<&str>,
        prelude: &str,
        link: Backend,
        ctx: egui::Context,
    ) -> std::io::Result<Self> {
        let mut options = tty::Options {
            working_directory: cwd.map(Path::to_path_buf).or_else(dirs::home_dir),
            env: env.clone(),
            ..Default::default()
        };
        if crate::login_path::found() {
            options.env.entry("PATH".to_owned()).or_insert_with(crate::login_path::text);
        }
        let paths = options.env.iter().find(|(name, _)| name.eq_ignore_ascii_case("PATH")).map(|(_, value)| value.into()).or_else(|| std::env::var_os("PATH")).unwrap_or_default();
        let (shell, program) = (Shell::of(program), &crate::shell::runnable(program, &paths)?);
        options.shell = Some(tty::Shell::new(program.clone(), args.to_vec()));
        options.env.insert("TERM".to_owned(), "xterm-256color".to_owned());
        options.env.insert("COLORTERM".to_owned(), "truecolor".to_owned());
        let shared = Arc::new(Shared {
            pace: Mutex::default(),
            written: AtomicU64::new(0),
            drawn: AtomicU64::new(0),
            exited: AtomicBool::new(false),
            title: Mutex::new(None),
            sender: Mutex::new(None),
            code: Mutex::new(None),
            window: Mutex::new(START),
            bells: AtomicU64::new(0),
            typed: Mutex::new(None),
            entered: AtomicBool::new(false),
        });
        let proxy = Proxy { ctx, shared: shared.clone() };
        let config = Config { scrolling_history: look().scrollback, ..Default::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &Size { cols: 80, rows: 24 }, proxy.clone())));
        crate::terminal_restore::print(&mut term.lock(), prelude);
        let integration = Arc::new(Mutex::new(Integration::default()));
        crate::terminal_suggest::warm();
        let link = match link {
            Backend::Start(dir, lines) => match crate::termhost::start(dir, program, args, &options.env, options.working_directory.as_deref(), START, lines) {
                Ok((remote, hosted)) => Backend::Attach(remote, hosted),
                Err(error) => {
                    if !TOLD.swap(true, Ordering::Relaxed) {
                        ui::notify(format!("Keep Alive could not start a background host, so this terminal runs inside Halo and ends with it: {error}"));
                    }
                    Backend::Local
                }
            },
            link => link,
        };
        integration.lock().unwrap().nonce = match &link {
            Backend::Attach(_, hosted) => hosted.nonce.clone(),
            _ => options.env.get(NONCE).cloned().unwrap_or_default(),
        };
        let (sender, pid, host) = match link {
            Backend::Attach(remote, hosted) => (run(remote, &term, proxy, integration.clone(), false)?, None, Some(hosted)),
            _ => {
                crate::shell::leave_folder();
                let pty = tty::new(&options, START, id)?;
                #[cfg(windows)]
                let pid = pty.child_watcher().pid().map(|p| p.get());
                #[cfg(not(windows))]
                let pid = Some(pty.child().id());
                (run(pty, &term, proxy, integration.clone(), true)?, pid, None)
            }
        };
        *shared.sender.lock().unwrap() = Some(sender.clone());
        Ok(Self {
            term,
            sender,
            shared,
            name: name.to_owned(),
            id,
            home: None,
            size: (80, 24),
            focused: false,
            want_focus: task.is_none(),
            wheel: 0.0,
            presses: 1,
            wheeled: false,
            reporting: false,
            held: None,
            mouse_at: Point::default(),
            last_input: 0.0,
            task: task.map(str::to_owned),
            pid,
            start_dir: options.working_directory,
            integration,
            links: Default::default(),
            find: FindBar::default(),
            label: None,
            color: None,
            profile: None,
            restored: !prelude.is_empty(),
            key_sel: None,
            windows_word_erase: windows_word_erase(program),
            shell,
            pick: None,
            looking: None,
            suggest_for: None,
            force_suggest: false,
            fixes: (i64::MIN, vec![]),
            hit: None,
            host,
            recalled: 0,
            all: None,
            interrupt: None,
            settled: false,
            #[cfg(test)]
            sent: Mutex::default(),
        })
    }

    pub fn kill(&self) {
        if let Some(host) = &self.host {
            host.kill();
        }
    }

    pub fn is_alive(&self) -> bool {
        !self.shared.exited.load(Ordering::Relaxed)
    }

    pub fn exit_code(&self) -> Option<i32> {
        (!self.is_alive()).then(|| self.shared.code.lock().unwrap().unwrap_or(-1))
    }

    pub fn running(&self) -> Option<bool> {
        let (seen, running) = { let integration = self.integration.lock().unwrap(); (integration.seen, integration.running()) };
        match &self.profile {
            _ if !self.is_alive() => Some(false),
            None => Some(true),
            Some(_) if seen || self.host.is_some() => Some(running),
            Some(profile) if is_shell(&profile.program) => self.pid.and_then(crate::editor::process_view::has_children),
            Some(_) => None,
        }
    }

    pub fn settle(&mut self) -> bool {
        let Some(code) = self.exit_code().filter(|_| self.task.is_none()) else { return true };
        let (seen, entered) = (self.integration.lock().unwrap().seen, self.shared.entered.load(Ordering::Relaxed));
        let stays = match &self.profile {
            None => true,
            Some(profile) => code != 0 && !(entered && (seen || is_shell(&profile.program))),
        };
        if stays && !std::mem::replace(&mut self.settled, true) {
            self.note(&format!("\r\n\x1b[2m[{} finished: exit {code}]\x1b[0m\r\n", self.name));
        }
        stays
    }

    pub fn written(&self) -> u64 {
        self.shared.written.load(Ordering::Relaxed)
    }

    pub fn signs(&self) -> crate::ai_watch::Signs {
        crate::ai_watch::Signs {
            written: self.written(),
            bells: self.shared.bells.load(Ordering::Relaxed),
            typed: *self.shared.typed.lock().unwrap(),
            entered: self.shared.entered.load(Ordering::Relaxed),
            alive: self.is_alive(),
        }
    }

    pub fn snapshot(&self, finished: bool) -> (Vec<String>, usize) {
        let term = self.term.lock();
        let (top, bottom) = (term.topmost_line(), term.bottommost_line());
        let text = term.bounds_to_string(Point::new(top, Column(0)), Point::new(bottom, term.last_column()));
        let partial = !finished && term.grid().cursor.point.column.0 > 0;
        let mut lines: Vec<String> = text.lines().map(|l| l.trim_end().to_owned()).collect();
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        let complete = lines.len().saturating_sub(partial as usize);
        (lines, complete)
    }

    pub fn note(&self, text: &str) {
        let mut processor = alacritty_terminal::vte::ansi::Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::default();
        processor.advance(&mut *self.term.lock(), text.as_bytes());
    }

    fn caret_line(&self) -> (String, usize, usize, (usize, usize), usize) {
        let term = self.term.lock();
        let point = term.grid().cursor.point;
        let (text, _) = grid_rows(&term, point.line.0, point.line.0).pop().unwrap_or_default();
        let text: String = text.into_iter().filter(|c| *c != '\0').collect::<String>().trim_end().to_owned();
        let column = point.column.0.min(text.chars().count());
        (text, point.line.0.max(0) as usize, column, (column, column), 0)
    }

    pub fn title(&self) -> String {
        if let Some(label) = &self.label {
            return label.clone();
        }
        if self.task.is_some() {
            return self.name.clone();
        }
        self.shared.title.lock().unwrap().clone().filter(|t| !t.is_empty()).unwrap_or_else(|| self.name.clone())
    }

    pub fn rename(&self, id: u64) -> (u64, String, bool, String) {
        (id, self.title(), true, self.title())
    }

    pub fn renamed(&mut self, ui: &Ui, text: &str, before: &str) -> bool {
        let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
        if !escape && text.trim() != before.trim() {
            self.label = Some(text.trim().to_owned()).filter(|t| !t.is_empty());
        }
        enter || escape
    }

    pub fn has_focus(&self) -> bool {
        self.focused || self.find.has_focus
    }

    pub fn exec(&mut self, cmd: &Command, ctx: &egui::Context) -> bool {
        match cmd {
            Command::Find | Command::Replace => self.find.show(),
            Command::Copy => {
                if let Some(text) = self.selection() {
                    ctx.copy_text(text);
                }
            }
            Command::Paste => {
                self.focus();
                ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
            }
            Command::ScrollToPrevMark | Command::ScrollToNextMark => self.scroll_to_command(*cmd == Command::ScrollToNextMark),
            Command::CopyLastCommandOutput => match self.last_output() {
                Some(text) => ctx.copy_text(text),
                None => ui::notify("No finished command output was found. It needs shell integration in the active terminal."),
            },
            Command::RunCommandLine(line) => {
                match crate::terminal_suggest::typing(line, self.bracketed()) {
                    Some(text) => self.write(format!("{text}\r")),
                    None => ui::notify("This command has more than one line, and this shell would run each line on its own. Paste it into the terminal instead."),
                }
                self.focus();
            }
            Command::SetTerminalColor(color) => self.color = *color,
            Command::ClearRestoredHistory => self.clear_restored(),
            _ => return false,
        }
        ctx.request_repaint();
        true
    }

    pub fn tint(&self, theme: &Theme) -> Color32 {
        match (self.failed(), self.color) {
            (true, _) => theme.error,
            (_, Some(color)) => theme.ansi[color],
            _ => theme.text_dim,
        }
    }

    fn reveal(&self, line: i32) {
        let mut term = self.term.lock();
        let (rows, offset) = (term.screen_lines() as i32, term.grid().display_offset() as i32);
        if !(0..rows).contains(&(line + offset)) {
            let target = (rows / 2 - line).clamp(0, term.history_size() as i32);
            term.scroll_display(Scroll::Delta(target - offset));
        }
    }

    pub fn focus(&mut self) {
        self.want_focus = true;
    }

    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        let bytes: Vec<u8> = bytes.into();
        #[cfg(test)]
        self.sent.lock().unwrap().extend(&bytes);
        *self.shared.typed.lock().unwrap() = Some(Instant::now());
        if bytes.last() == Some(&b'\r') {
            self.shared.entered.store(true, Ordering::Relaxed);
        }
        let _ = self.sender.send(Msg::Input(bytes.into()));
    }

    pub fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        if bracketed {
            self.write(format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")));
        } else {
            self.write(text.replace("\r\n", "\r").replace('\n', "\r"));
        }
    }

    pub fn text(&self) -> String {
        let term = self.term.lock();
        let first = term.topmost_line().max(term.bottommost_line() - 500);
        let text = term.bounds_to_string(Point::new(first, Column(0)), Point::new(term.bottommost_line(), term.last_column()));
        text.trim_end().to_owned()
    }

    fn shell_selects(&self) -> bool {
        self.profile.as_ref().is_some_and(|p| {
            let program = p.program.to_lowercase();
            program.contains("pwsh") || program.contains("powershell")
        })
    }

    fn to_prompt(&self) {
        let mut term = self.term.lock();
        term.selection = None;
        term.scroll_display(Scroll::Bottom);
    }

    fn clear_key_selection(&mut self) {
        self.all = None;
        if self.key_sel.take().is_some() {
            self.term.lock().selection = None;
        }
    }

    fn select_by_key(&mut self, forward: bool, word: bool) {
        let mut term = self.term.lock();
        let cursor = term.grid().cursor.point;
        let from = self.key_sel.filter(|_| term.selection.is_some()).unwrap_or(cursor);
        let cols = term.columns();
        let line: Vec<char> = (0..cols).map(|c| term.grid()[from.line][Column(c)].c).collect();
        let to = word_step(&line, from.column.0, forward, word);
        let (end, side) = if to >= cols { (Point::new(from.line, Column(cols - 1)), Side::Right) } else { (Point::new(from.line, Column(to)), Side::Left) };
        if self.key_sel.is_none() || term.selection.is_none() {
            term.selection = Some(Selection::new(SelectionType::Simple, cursor, Side::Left));
        }
        if let Some(selection) = term.selection.as_mut() {
            selection.update(end, side);
        }
        self.key_sel = Some(Point::new(from.line, Column(to)));
    }

    pub fn selection(&self) -> Option<String> {
        self.term.lock().selection_to_string().filter(|s| !s.is_empty())
    }

    pub fn bracketed(&self) -> bool {
        self.term.lock().mode().contains(TermMode::BRACKETED_PASTE)
    }

    pub fn rows(&self, theme: &Theme, visible_above: Option<usize>) -> (i32, i32, Vec<crate::ai_blocks::Row>) {
        let term = self.term.lock();
        let (top, bottom, offset) = (term.topmost_line().0, term.bottommost_line().0, term.grid().display_offset() as i32);
        let from = visible_above.map_or(top, |above| (-offset - above as i32).max(top));
        let last = term.last_column();
        let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
        let rows = (from..=bottom)
            .map(|line| {
                let row = &term.grid()[Line(line)];
                let cells: Vec<_> = (0..=last.0).map(|c| &row[Column(c)]).filter(|c| !c.flags.intersects(spacer)).collect();
                let text = cells.iter().map(|c| c.c).collect::<String>().trim_end().to_owned();
                let shade = |c: &&alacritty_terminal::term::cell::Cell| resolve(c.bg, theme).filter(|_| c.bg != AnsiColor::Named(NamedColor::Background));
                let mut colors: Vec<AnsiColor> = cells.iter().filter(|c| c.c != ' ').map(|c| c.fg).collect();
                colors.dedup();
                colors.sort_by_key(|c| format!("{c:?}"));
                colors.dedup();
                let bg = cells.iter().find(|c| c.c != ' ').and_then(shade).or_else(|| cells.first().and_then(shade));
                crate::ai_blocks::Row { text, bg, colors: colors.len(), wrapped: row[last].flags.contains(Flags::WRAPLINE) }
            })
            .collect();
        (from, offset, rows)
    }

    fn point_at(&self, rect: Rect, pos: Pos2, cell: egui::Vec2, offset: usize) -> (Point, Side) {
        let x = ((pos.x - rect.left()) / cell.x).max(0.0);
        let column = (x as usize).min(self.size.0.saturating_sub(1));
        let row = (((pos.y - rect.top()) / cell.y).max(0.0) as usize).min(self.size.1.saturating_sub(1));
        let side = if x.fract() < 0.5 && (x as usize) < self.size.0 { Side::Left } else { Side::Right };
        (Point::new(Line(row as i32 - offset as i32), Column(column)), side)
    }

    pub fn cwd(&self) -> Option<PathBuf> {
        let integration = self.integration.lock().unwrap();
        let (reported, distro) = (integration.cwd.clone(), integration.distro.clone());
        drop(integration);
        reported.map(|dir| crate::shell_integration::native_dir(&dir, self.start_dir.as_deref(), distro.as_deref())).or_else(|| self.start_dir.clone())
    }

    pub fn failed(&self) -> bool {
        self.integration.lock().unwrap().last_finished().is_some_and(Record::failed)
    }

    pub fn recent(&self) -> Vec<String> {
        self.integration.lock().unwrap().recent()
    }

    fn clear_restored(&mut self) {
        self.integration.lock().unwrap().restored.clear();
        let mut term = self.term.lock();
        let (top, bottom, cols) = (term.topmost_line().0, term.bottommost_line().0, term.columns());
        let marker = crate::terminal_restore::MARKER;
        let starts = |line: i32| (0..marker.len().min(cols)).map(|c| term.grid()[Line(line)][Column(c)].c).eq(marker.chars().take(cols));
        match (top..=bottom).rev().find(|&line| self.restored && starts(line)) {
            Some(end) => (top..=end).for_each(|line| term.grid_mut()[Line(line)].reset(&alacritty_terminal::term::cell::Cell::default())),
            None => ui::notify("The active terminal has no restored history."),
        }
        self.restored = false;
    }

    pub fn persist(&self, limit: usize) -> Option<Saved> {
        if self.task.is_some() || !self.is_alive() {
            return None;
        }
        let text = crate::terminal_restore::serialize(&mut self.term.lock(), limit);
        let title = self.shared.title.lock().unwrap().clone().unwrap_or_default();
        let host = self.host.as_ref().map(|h| h.id.clone());
        let launched = self.profile.is_none().then(|| self.name.clone());
        Some(Saved { id: self.id, launched, profile: self.profile.clone(), cwd: self.cwd(), label: self.label.clone(), title, color: self.color, recent: self.recent(), text, host, ..Default::default() })
    }

    pub fn scroll_to_command(&self, forward: bool) {
        let mut term = self.term.lock();
        let (offset, history) = (term.grid().display_offset() as i64, term.history_size() as i64);
        let integration = self.integration.lock().unwrap();
        let base = integration.dropped + history;
        let lines = integration.commands.iter().filter(|r| r.ran()).map(|r| r.prompt - base);
        let target = if forward { lines.filter(|l| *l > -offset).min() } else { lines.filter(|l| *l < -offset).max() };
        drop(integration);
        match target {
            Some(line) => term.scroll_display(Scroll::Delta(((-line).clamp(0, history) - offset) as i32)),
            None if forward => term.scroll_display(Scroll::Bottom),
            None => {}
        }
    }

    pub fn last_output(&self) -> Option<String> {
        let record = self.integration.lock().unwrap().commands.iter().rev().find(|r| r.output.is_some() && r.end.is_some())?.clone();
        self.output_of(&record)
    }

    fn input_start(&self, term: &Term<Proxy>) -> Option<Point> {
        if term.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let integration = self.integration.lock().unwrap();
        let record = integration.commands.last().filter(|r| r.output.is_none() && r.end.is_none())?;
        let start = Point::new(Line((record.command? - integration.dropped - term.history_size() as i64) as i32), Column(record.column));
        let cursor = term.grid().cursor.point;
        (cursor >= start && start.line >= term.topmost_line() && cursor.line.0 - start.line.0 <= 20).then_some(start)
    }

    fn input(&self) -> Option<Input> {
        let term = self.term.lock();
        let start = self.input_start(&term)?;
        let cursor = term.grid().cursor.point;
        let bottom = term.bottommost_line();
        let mut last = cursor.line;
        while last < bottom && term.grid()[last][term.last_column()].flags.contains(Flags::WRAPLINE) {
            last += 1;
        }
        let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
        let (mut before, mut cells, mut gap, mut after, mut end, mut ghost) = (0, 0, 0, 0, cursor, true);
        for line in start.line.0..=last.0 {
            for column in 0..term.columns() {
                let at = Point::new(Line(line), Column(column));
                let cell = &term.grid()[at.line][at.column];
                if at < start || cell.flags.intersects(spacer) {
                    continue;
                }
                if at < cursor {
                    before += 1;
                    continue;
                }
                cells += 1;
                if cell.c != ' ' {
                    if after == 0 {
                        gap = cells - 1;
                    }
                    (after, end) = (cells, at);
                    ghost &= cell.flags.contains(Flags::DIM) || matches!(cell.fg, AnsiColor::Named(NamedColor::BrightBlack) | AnsiColor::Indexed(8 | 232..=245));
                }
            }
        }
        let blank = |line: Line| (0..term.columns()).all(|c| term.grid()[line][Column(c)].c == ' ');
        let right_prompt = gap > 1 && last == cursor.line && end.column + 2 > term.last_column();
        if ghost || right_prompt {
            (after, end) = (0, cursor);
        }
        Some(Input { start, end, before, after, last: last == bottom || blank(last + 1) })
    }

    fn select_all(&mut self) {
        let input = self.input().filter(|i| i.before + i.after > 0 && self.all.is_none());
        let mut term = self.term.lock();
        let (from, to, side) = match input {
            Some(i) if i.after > 0 => (i.start, i.end, Side::Right),
            Some(i) => (i.start, i.end, Side::Left),
            None => (Point::new(term.topmost_line(), Column(0)), Point::new(term.bottommost_line(), term.last_column()), Side::Right),
        };
        let mut selection = Selection::new(SelectionType::Simple, from, Side::Left);
        selection.update(to, side);
        term.selection = Some(selection);
        self.key_sel = Some(to);
        self.all = input;
    }

    fn caret_to_end(&self, when: impl Fn(&Input) -> bool) -> bool {
        let after = self.input().filter(when).map_or(0, |i| i.after);
        if after > 0 {
            self.write("\x1b[C".repeat(after));
        }
        after > 0
    }

    fn erase_all(&mut self) -> bool {
        let Some(input) = self.all.take() else { return false };
        self.to_prompt();
        self.write(format!("{}{}", "\x1b[C".repeat(input.after), "\x7f".repeat(input.before + input.after)));
        true
    }

    fn typed(&self) -> Option<String> {
        let term = self.term.lock();
        if term.grid().display_offset() != 0 {
            return None;
        }
        let start = self.input_start(&term)?;
        let cursor = term.grid().cursor.point;
        let rows = grid_rows(&term, start.line.0, cursor.line.0);
        let last = rows.len() - 1;
        let mut text = String::new();
        for (i, (chars, _)) in rows.iter().enumerate() {
            let (from, to) = (if i == 0 { start.column.0 } else { 0 }, if i == last { cursor.column.0 } else { chars.len() });
            text.extend(chars[from.min(to)..to.min(chars.len())].iter().filter(|c| **c != '\0'));
        }
        Some(text)
    }

    fn refresh_suggest(&mut self) {
        let typed = self.typed();
        if typed == self.suggest_for && !self.force_suggest {
            return;
        }
        let force = std::mem::take(&mut self.force_suggest);
        let items = match typed.as_deref() {
            Some(text) => {
                let (mut recent, bracketed) = (self.recent(), self.bracketed());
                recent.retain(|line| crate::terminal_suggest::typing(line, bracketed).is_some());
                crate::terminal_suggest::complete(text, &recent, self.cwd().as_deref(), self.shell, force)
            }
            None => vec![],
        };
        let rows: Vec<_> = items
            .into_iter()
            .map(|item| {
                let (icon, detail) = kind_look(item.kind);
                (item.label.clone(), icon, detail, Choice::Complete(item))
            })
            .collect();
        self.pick = (!rows.is_empty()).then_some(Pick { rows, selected: None, reveal: true, fixes: false, at: None });
        self.suggest_for = typed;
    }

    fn open_fixes(&mut self, at: Option<Pos2>, ctx: &egui::Context) {
        let row = |(label, fix): &(String, Fix)| match fix {
            Fix::FreePort(port) => (format!("Free port {port}: looking for its process..."), icons::LIGHTBULB, "", Choice::Fix(fix.clone())),
            _ => (label.clone(), icons::LIGHTBULB, "", Choice::Fix(fix.clone())),
        };
        let rows = self.fixes.1.iter().map(row).collect();
        self.looking = self.fixes.1.iter().any(|(_, fix)| matches!(fix, Fix::FreePort(_))).then(|| background(ctx, list_ports));
        self.pick = Some(Pick { rows, selected: Some(0), reveal: true, fixes: true, at });
    }

    fn name_port_owners(&mut self) {
        if !self.pick.as_ref().is_some_and(|p| p.fixes) {
            self.looking = None;
        }
        let Some(ports) = self.looking.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.looking = None;
        if let Some(pick) = self.pick.as_mut() {
            let rows = std::mem::take(&mut pick.rows).into_iter().flat_map(|row| match row.3 {
                Choice::Fix(Fix::FreePort(port)) => owners(port, &ports).into_iter().map(|(label, fix)| (label, icons::LIGHTBULB, "", Choice::Fix(fix))).collect(),
                _ => vec![row],
            });
            pick.rows = rows.collect();
        }
    }

    fn accept(&mut self, index: usize) {
        let named = |p: &Pick| !matches!(p.rows.get(index), Some((_, _, _, Choice::Fix(Fix::FreePort(_)))));
        if self.looking.is_some() && !self.pick.as_ref().is_some_and(named) {
            return;
        }
        let Some(pick) = self.pick.take() else { return };
        match pick.rows.into_iter().nth(index).map(|row| (row.0, row.3)) {
            Some((_, Choice::Complete(item))) => {
                if let Some(text) = crate::terminal_suggest::typing(&item.insert, self.bracketed()) {
                    self.write(format!("{}{text}", "\x7f".repeat(item.replace)));
                }
            }
            Some((_, Choice::Fix(Fix::Run(line)))) => self.write(format!("{line}\r")),
            Some((_, Choice::Fix(Fix::Open(url)))) => ui::open_url(&url),
            Some((label, Choice::Fix(Fix::FreePort(_)))) => ui::notify(format!("{label}.")),
            Some((_, Choice::Fix(Fix::Stop { port, pid, process }))) => free_port(port, pid, process),
            None => {}
        }
        self.want_focus = true;
    }

    fn output_of(&self, record: &Record) -> Option<String> {
        let term = self.term.lock();
        let base = self.integration.lock().unwrap().dropped + term.history_size() as i64;
        let (from, (end, col)) = ((record.output? - base).max(term.topmost_line().0 as i64), record.end?);
        let end = end - base;
        if end < term.topmost_line().0 as i64 || end > term.bottommost_line().0 as i64 {
            return None;
        }
        let last = match col {
            0 if end <= from => return Some(String::new()),
            0 => Point::new(Line(end as i32 - 1), term.last_column()),
            _ => Point::new(Line(end as i32), Column(col - 1)),
        };
        Some(term.bounds_to_string(Point::new(Line(from as i32), Column(0)), last).trim_end().to_owned())
    }

    fn hovered_link(&mut self, point: Point) -> Option<HoveredLink> {
        let term = self.term.lock();
        let wrapped = |line: i32| term.grid()[Line(line)][term.last_column()].flags.contains(Flags::WRAPLINE);
        let (top, bottom, at) = (term.topmost_line().0, term.bottommost_line().0, point.line.0);
        let (mut from, mut to) = (at, at);
        while from > top && at - from < 40 && wrapped(from - 1) {
            from -= 1;
        }
        while to < bottom && to - at < 40 && wrapped(to) {
            to += 1;
        }
        let (text, cells) = crate::terminal_links::join(&grid_rows(&term, from, to));
        drop(term);
        if self.links.0 != from || self.links.1 != text {
            let (cwd, home) = (self.cwd(), dirs::home_dir());
            let links = crate::terminal_links::find(&text, cwd.as_deref(), home.as_deref(), |p| !crate::wsl::network(p) && p.is_file());
            self.links = (from, text, cells, links);
        }
        let index = self.links.2.iter().position(|&(r, c)| from + r as i32 == at && c == point.column.0)?;
        let link = self.links.3.iter().find(|l| l.start <= index && index < l.end)?.clone();
        Some((from, self.links.2[link.start..link.end].to_vec(), link))
    }

    fn report_mouse(&mut self, ui: &Ui, resp: &egui::Response, cell: egui::Vec2, mode: TermMode, on_link: bool) {
        let over = resp.hovered() || resp.is_pointer_button_down_on();
        let (events, held_keys) = ui.input(|i| (i.events.clone(), i.modifiers));
        let asks = mode.intersects(TermMode::MOUSE_MODE);
        let code = |button| match button {
            egui::PointerButton::Primary => Some(0),
            egui::PointerButton::Middle => Some(1),
            egui::PointerButton::Secondary => Some(2),
            _ => None,
        };
        for event in events {
            let (pos, button, pressed, keys) = match event {
                Event::PointerButton { pos, button, pressed: true, modifiers } if over => {
                    self.reporting = asks && !modifiers.shift && !on_link;
                    let Some(button) = code(button).filter(|_| self.reporting) else { continue };
                    self.held = Some(button);
                    self.clear_key_selection();
                    self.term.lock().selection = None;
                    (pos, button, true, modifiers)
                }
                Event::PointerButton { pos, button, pressed: false, modifiers } if self.held.is_some() && self.held == code(button) => (pos, self.held.take().unwrap_or(0), false, modifiers),
                Event::PointerMoved(pos) if self.held.is_some() && mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => (pos, 32 + self.held.unwrap_or(0), true, held_keys),
                Event::PointerMoved(pos) if self.held.is_none() && resp.hovered() && !resp.is_pointer_button_down_on() && !held_keys.shift && mode.contains(TermMode::MOUSE_MOTION) => (pos, 35, true, held_keys),
                Event::PointerMoved(pos) => {
                    self.mouse_at = self.point_at(resp.rect, pos, cell, 0).0;
                    continue;
                }
                _ => continue,
            };
            let at = self.point_at(resp.rect, pos, cell, 0).0;
            if asks && (button < 32 || at != self.mouse_at) {
                let button = button + 8 * u8::from(keys.alt) + 16 * u8::from(keys.ctrl);
                self.write(encode_mouse(button, pressed, at.column.0, at.line.0 as usize, mode.contains(TermMode::SGR_MOUSE)));
            }
            self.mouse_at = at;
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, font_size: f32, cmds: &mut Vec<Command>) {
        let ctx = ui.ctx().clone();
        let rect = ui.available_rect_before_wrap().shrink2(vec2(10.0, 4.0));
        let id = Id::new(("terminal", self.id));
        let resp = ui.interact(rect, id, Sense::click_and_drag());
        if ctx.input(|i| i.viewport().minimized) != Some(true) {
            self.shared.drawn.store(FRAMES.load(Ordering::Relaxed), Ordering::Relaxed);
        }
        crate::a11y::line_node(ui, id, ui::Role::Terminal, &self.title(), || self.caret_line());
        let look = look();
        let size = if look.size > 0.0 { look.size } else { font_size };
        let font = if look.font { FontId::new(size, egui::FontFamily::Name("terminal".into())) } else { FontId::monospace(size) };
        let (cw, rh) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
        let cell = vec2(cw, (rh * look.line_height.clamp(1.0, 3.0)).round());
        let cols = ((rect.width() / cell.x) as usize).max(2);
        let rows = ((rect.height() / cell.y) as usize).max(1);
        self.hit = Some((resp.clone(), cell));
        if (cols, rows) != self.size {
            self.size = (cols, rows);
            self.clear_key_selection();
            let mut term = self.term.lock();
            self.integration.lock().unwrap().resize(&mut term, Size { cols, rows });
            drop(term);
            let window = WindowSize { num_lines: rows as u16, num_cols: cols as u16, cell_width: cell.x as u16, cell_height: cell.y as u16 };
            *self.shared.window.lock().unwrap() = window;
            let _ = self.sender.send(Msg::Resize(window));
        }
        self.integration.lock().unwrap().cell = look.images.then_some((cell.x, cell.y));
        if self.want_focus || resp.clicked() || resp.drag_started() {
            resp.request_focus();
            self.want_focus = false;
        }
        self.focused = resp.has_focus();
        let now = ui.input(|i| i.time);
        let mode = *self.term.lock().mode();
        let program_keys = mode.intersects(TermMode::ALT_SCREEN | TermMode::MOUSE_MODE);
        let mut step = 0;

        if ui.input(|i| i.pointer.any_pressed() && !i.pointer.secondary_pressed()) {
            self.clear_key_selection();
        }
        let mut composing = String::new();
        if self.focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
            });
            let mut events = ui.input(|i| i.events.clone());
            one_for_alt(&mut events, cfg!(target_os = "macos"));
            composing = ui::compose(&ctx, id, &mut events);
            for event in events {
                if matches!(event, Event::Key { pressed: true, .. } | Event::Text(_) | Event::Paste(_) | Event::Copy | Event::Cut) && self.interrupt.take().is_some() {
                    self.write([3u8]);
                }
                match &event {
                    Event::Key { key: Key::A, pressed: true, modifiers, .. }
                        if modifiers.command && !modifiers.shift && !modifiers.alt && self.input().is_some() =>
                    {
                        self.select_all();
                        continue;
                    }
                    Event::Key { key: Key::Backspace | Key::Delete, pressed: true, .. } if self.erase_all() => {
                        self.clear_key_selection();
                        continue;
                    }
                    Event::Cut if self.all.is_some() => {
                        ctx.copy_text(self.selection().unwrap_or_default());
                        self.erase_all();
                        self.clear_key_selection();
                        continue;
                    }
                    Event::Text(_) | Event::Paste(_) if self.erase_all() => self.clear_key_selection(),
                    Event::Key { key: key @ (Key::ArrowLeft | Key::ArrowRight), pressed: true, modifiers, .. }
                        if modifiers.shift && !modifiers.alt && !program_keys && !self.shell_selects() =>
                    {
                        self.select_by_key(*key == Key::ArrowRight, modifiers.ctrl);
                        continue;
                    }
                    Event::Key { key, pressed: true, modifiers, .. } if encode_key(*key, *modifiers, false, false).is_none() => {}
                    Event::Key { pressed: true, .. } | Event::Text(_) | Event::Paste(_) | Event::Cut => self.clear_key_selection(),
                    _ => {}
                }
                if let Event::Key { key, pressed: true, modifiers, .. } = &event {
                    if *key == Key::Space && modifiers.ctrl && !modifiers.shift && !modifiers.alt && look.suggest && self.input().is_some() {
                        self.force_suggest = true;
                        continue;
                    }
                    if *key == Key::Period && modifiers.command && !self.fixes.1.is_empty() {
                        self.open_fixes(None, &ctx);
                        continue;
                    }
                    let (mut chosen, mut close, recalled) = (None, false, self.recalled > 0);
                    if let Some(pick) = self.pick.as_mut().filter(|_| modifiers.is_none()) {
                        let last = pick.rows.len().saturating_sub(1);
                        match key {
                            Key::ArrowDown if !recalled || pick.fixes || pick.selected.is_some() => pick.selected = Some(pick.selected.map_or(0, |s| (s + 1).min(last))),
                            Key::ArrowUp if pick.selected.is_some() => pick.selected = pick.selected.map(|s| s.saturating_sub(1)),
                            Key::Escape => close = true,
                            Key::Tab => chosen = Some(pick.selected.unwrap_or(0)),
                            Key::Enter if pick.selected.is_some() => chosen = pick.selected,
                            Key::Enter => self.pick = None,
                            _ if pick.fixes => self.pick = None,
                            _ => {}
                        }
                        if let Some(pick) = self.pick.as_mut() {
                            pick.reveal = true;
                        }
                    }
                    if close {
                        self.pick = None;
                        continue;
                    }
                    if let Some(index) = chosen {
                        self.accept(index);
                        continue;
                    }
                    if matches!(key, Key::ArrowDown | Key::ArrowUp) && self.pick.as_ref().is_some_and(|p| p.selected.is_some()) {
                        continue;
                    }
                }
                match event {
                    Event::Text(text) => {
                        self.to_prompt();
                        self.write(text);
                    }
                    Event::Paste(text) => {
                        self.to_prompt();
                        self.paste(&text);
                    }
                    Event::Copy => {
                        let selection = self.selection();
                        self.recalled = 0;
                        self.clear_key_selection();
                        match selection {
                            Some(text) => {
                                ctx.copy_text(text);
                                self.term.lock().selection = None;
                            }
                            None => {
                                self.to_prompt();
                                match !self.shell_selects() && self.caret_to_end(|_| true) {
                                    true => self.interrupt = Some((now + 1.0, usize::MAX)),
                                    false => self.write([3u8]),
                                }
                            }
                        }
                    }
                    Event::Cut => {
                        self.to_prompt();
                        self.write([0x18u8]);
                    }
                    Event::Key { key: Key::F, pressed: true, modifiers, .. } if modifiers.command && !modifiers.alt => {
                        self.find.show();
                        continue;
                    }
                    Event::Key { key: key @ (Key::ArrowUp | Key::ArrowDown), pressed: true, modifiers, .. }
                        if modifiers.command && !modifiers.shift && !modifiers.alt && !program_keys && self.integration.lock().unwrap().seen =>
                    {
                        self.scroll_to_command(key == Key::ArrowDown);
                        continue;
                    }
                    Event::Key { key: Key::F3, pressed: true, modifiers, .. } if self.find.open => {
                        step = if modifiers.shift { -1 } else { 1 };
                        continue;
                    }
                    Event::Key { key: Key::ArrowDown, pressed: true, modifiers, .. }
                        if modifiers.is_none() && self.recalled == 0 && self.caret_to_end(|i| i.last) =>
                    {
                        self.to_prompt();
                    }
                    Event::Key { key, pressed: true, modifiers, .. } => {
                        match key {
                            Key::ArrowUp => self.recalled += 1,
                            Key::ArrowDown => self.recalled = self.recalled.saturating_sub(1),
                            Key::Enter => self.recalled = 0,
                            _ if self.shell_selects() => self.recalled = 0,
                            _ => {}
                        }
                        if let Some(bytes) = encode_key(key, modifiers, mode.contains(TermMode::APP_CURSOR), self.windows_word_erase) {
                            self.to_prompt();
                            self.write(bytes);
                        }
                    }
                    _ => continue,
                }
                self.last_input = now;
            }
        }

        if let Some((due, left)) = self.interrupt {
            let after = self.input().map_or(0, |i| i.after);
            if after == left && now >= due {
                self.interrupt = None;
                self.write([3u8]);
            } else {
                if after != left {
                    self.interrupt = Some((now + if after == 0 { 0.05 } else { 1.0 }, after));
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(15));
            }
        }
        if self.recalled > 0 && self.input().is_none() {
            self.recalled = 0;
        }

        self.name_port_owners();
        if look.suggest && self.focused && !self.pick.as_ref().is_some_and(|p| p.fixes) {
            self.refresh_suggest();
        } else if !self.focused && self.pick.as_ref().is_some_and(|p| !p.fixes) {
            (self.pick, self.suggest_for) = (None, None);
        }
        if resp.clicked() {
            self.pick = None;
        }

        let mut scroll_to = None;
        if let Some(fresh) = self.find.due(now) {
            let term = self.term.lock();
            let top = term.topmost_line().0;
            let (text, cells) = find_text(&term);
            drop(term);
            self.find.run(&text, &cells, top, now, fresh);
            if fresh {
                scroll_to = self.find.current.and_then(|c| self.find.matches[c].first()).map(|s| s.0);
            }
        }
        if self.find.open {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        if resp.hovered() {
            self.wheel += ui.input(|i| i.smooth_scroll_delta.y);
            let lines = (self.wheel / cell.y) as i32;
            if lines != 0 {
                self.wheel -= lines as f32 * cell.y;
                if mode.intersects(TermMode::MOUSE_MODE) {
                    let at = resp.hover_pos().map(|pos| self.point_at(rect, pos, cell, 0).0).unwrap_or_default();
                    let report = encode_wheel(lines > 0, at.column.0, at.line.0 as usize, mode.contains(TermMode::SGR_MOUSE));
                    for _ in 0..lines.unsigned_abs() {
                        self.write(report.clone());
                    }
                } else if mode.contains(TermMode::ALT_SCREEN) {
                    let key = if lines > 0 { Key::ArrowUp } else { Key::ArrowDown };
                    for _ in 0..lines.unsigned_abs() {
                        if let Some(bytes) = encode_key(key, Modifiers::NONE, mode.contains(TermMode::APP_CURSOR), self.windows_word_erase) {
                            self.write(bytes);
                        }
                    }
                } else {
                    self.term.lock().scroll_display(Scroll::Delta(lines));
                    self.wheeled |= resp.is_pointer_button_down_on();
                }
            }
        }
        let selecting = resp.dragged() && self.term.lock().selection.is_some();
        if selecting
            && let Some(pos) = resp.interact_pointer_pos()
            && !rect.y_range().contains(pos.y)
        {
            let over = if pos.y < rect.top() { rect.top() - pos.y } else { pos.y - rect.bottom() };
            let lines = ((over / cell.y).ceil() as i32).clamp(1, 5);
            self.term.lock().scroll_display(Scroll::Delta(if pos.y < rect.top() { lines } else { -lines }));
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let offset = self.term.lock().grid().display_offset();
        let link = match (ui.input(|i| i.modifiers.command), resp.hover_pos()) {
            (true, Some(pos)) => self.hovered_link(self.point_at(rect, pos, cell, offset).0),
            _ => None,
        };
        self.report_mouse(ui, &resp, cell, mode, link.is_some());
        if let Some((_, _, link)) = link.as_ref().filter(|_| resp.clicked()) {
            match &link.target {
                Target::Url(url) => ui::open_url(url),
                Target::File(path, place) => {
                    cmds.push(Command::OpenPath(path.clone()));
                    cmds.extend(place.map(|(line, col)| Command::GoTo(line, col)));
                }
            }
        }
        if let Some(pos) = resp.interact_pointer_pos().filter(|_| !self.reporting) {
            let (point, side) = self.point_at(rect, pos, cell, offset);
            let mut term = self.term.lock();
            if ui.input(|i| i.pointer.primary_pressed()) && resp.is_pointer_button_down_on() {
                self.wheeled = false;
                self.presses = ui::press_count(ui, id, pos);
                if self.presses > 1 {
                    term.selection = Some(Selection::new(if self.presses == 2 { SelectionType::Semantic } else { SelectionType::Lines }, point, side));
                }
            }
            if resp.drag_started() && self.presses == 1 {
                let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                drop(term);
                let (start, start_side) = self.point_at(rect, origin, cell, offset);
                term = self.term.lock();
                term.selection = Some(Selection::new(SelectionType::Simple, start, start_side));
            }
            if resp.dragged() && let Some(selection) = term.selection.as_mut() {
                selection.update(point, side);
            } else if resp.triple_clicked() {
                term.selection = Some(Selection::new(SelectionType::Lines, point, side));
            } else if resp.double_clicked() {
                term.selection = Some(Selection::new(SelectionType::Semantic, point, side));
            } else if resp.clicked() && link.is_none() && !self.wheeled {
                term.selection = None;
            }
            if resp.secondary_clicked() {
                let by_key = self.key_sel.take().is_some() | self.all.take().is_some();
                if by_key && look.right_click != "copyPaste" {
                    term.selection = None;
                }
                match look.right_click.as_str() {
                    "selectWord" => term.selection = Some(Selection::new(SelectionType::Semantic, point, side)),
                    "copyPaste" if term.selection.is_some() => {
                        ctx.copy_text(term.selection_to_string().unwrap_or_default());
                        term.selection = None;
                    }
                    "copyPaste" | "paste" => {
                        resp.request_focus();
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    }
                    _ => {}
                }
            }
        }
        if look.copy_on_select && !self.reporting && (resp.drag_stopped() || resp.clicked() && self.presses > 1) && let Some(text) = self.selection() {
            ctx.copy_text(text);
        }
        if resp.hovered() {
            ctx.set_cursor_icon(if link.is_some() { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Text });
        }

        let fade = ui::fade_in(ui, id.with("born"));
        if let Some(color) = self.color {
            ui.painter().vline(rect.left() - 9.0, rect.expand2(vec2(0.0, 4.0)).y_range(), Stroke::new(2.0, theme.ansi[color]));
        }
        let painter = ui.painter().with_clip_rect(rect.expand(2.0));
        let term = self.term.lock();
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let cell_pos = |row: i32, column: usize| pos2(rect.left() + column as f32 * cell.x, rect.top() + row as f32 * cell.y);
        let text_dy = (cell.y - rh) / 2.0;
        let mut run = String::new();
        let mut run_at = (0i32, 0usize, Color32::TRANSPARENT);
        let mut bg_run: Option<(i32, usize, usize, Color32)> = None;
        let flush = |run: &mut String, at: (i32, usize, Color32)| {
            if !run.trim_end().is_empty() {
                let pos = cell_pos(at.0, at.1) + vec2(0.0, text_dy);
                painter.text(pos, Align2::LEFT_TOP, run.trim_end(), font.clone(), ui::with_alpha(at.2, fade));
            }
            run.clear();
        };
        let under_text = painter.add(egui::Shape::Noop);
        let mut backgrounds = vec![];
        let mut flush_bg = |bg: &mut Option<(i32, usize, usize, Color32)>| {
            if let Some((row, from, to, color)) = bg.take() {
                backgrounds.push(egui::Shape::rect_filled(Rect::from_min_max(cell_pos(row, from), cell_pos(row + 1, to)), CornerRadius::ZERO, color));
            }
        };
        for indexed in content.display_iter {
            let flags = indexed.flags;
            if flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let row = indexed.point.line.0 + offset;
            let column = indexed.point.column.0;
            let mut fg = resolve(indexed.fg, theme).unwrap_or(theme.text);
            let mut bg = resolve(indexed.bg, theme).filter(|_| indexed.bg != AnsiColor::Named(NamedColor::Background));
            if flags.contains(Flags::INVERSE) {
                (fg, bg) = (bg.unwrap_or(theme.panel), Some(fg));
            }
            if content.selection.is_some_and(|s| s.contains(indexed.point)) {
                bg = Some(theme.selection);
            }
            if flags.intersects(Flags::DIM) {
                fg = ui::mix(fg, theme.panel, 0.4);
            }
            if flags.contains(Flags::HIDDEN) {
                fg = Color32::TRANSPARENT;
            }
            let width = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            match (&mut bg_run, bg) {
                (Some((r, _, to, c)), Some(color)) if *r == row && *to == column && *c == color => *to += width,
                (_, bg) => {
                    flush_bg(&mut bg_run);
                    bg_run = bg.map(|color| (row, column, column + width, color));
                }
            }
            if flags.intersects(Flags::ALL_UNDERLINES) {
                let y = cell_pos(row + 1, column).y - 2.0;
                painter.hline(cell_pos(row, column).x..=cell_pos(row, column + width).x, y, Stroke::new(1.0, fg));
            }
            let c = indexed.c;
            let marks = indexed.zerowidth().unwrap_or_default();
            let contiguous = !run.is_empty() && run_at.0 == row && run_at.1 + run.len() == column;
            if matches!(c, ' ' | '\0' | '\t') && marks.is_empty() {
                if contiguous {
                    run.push(' ');
                }
                continue;
            }
            if !c.is_ascii() || !marks.is_empty() {
                flush(&mut run, run_at);
                let whole: String = std::iter::once(c).chain(marks.iter().copied()).collect();
                painter.text(cell_pos(row, column) + vec2(0.0, text_dy), Align2::LEFT_TOP, whole, font.clone(), ui::with_alpha(fg, fade));
                continue;
            }
            if !contiguous || run_at.2 != fg {
                flush(&mut run, run_at);
                run_at = (row, column, fg);
            }
            run.push(c);
        }
        flush(&mut run, run_at);
        flush_bg(&mut bg_run);
        for (index, segments) in self.find.matches.iter().enumerate() {
            let alpha = if self.find.current == Some(index) { 0.6 } else { 0.25 };
            for &(line, from, to) in segments.iter().filter(|s| (0..self.size.1 as i32).contains(&(s.0 + offset))) {
                let r = Rect::from_min_max(cell_pos(line + offset, from), cell_pos(line + offset + 1, to));
                backgrounds.push(egui::Shape::rect_filled(r, CornerRadius::same(2), ui::with_alpha(theme.accent, alpha)));
            }
        }
        painter.set(under_text, egui::Shape::Vec(backgrounds));
        if let Some((top, cells, _)) = &link {
            for &(r, c) in cells {
                let row = top + r as i32 + offset;
                painter.hline(cell_pos(row, c).x..=cell_pos(row, c + 1).x, cell_pos(row + 1, c).y - 2.0, Stroke::new(1.0, theme.accent));
            }
        }

        if !content.mode.contains(TermMode::ALT_SCREEN) {
            let mut integration = self.integration.lock().unwrap();
            let (dropped, history) = (integration.dropped, term.history_size() as i64);
            integration.pictures.retain(|p| p.line + (p.size.1 / cell.y).ceil() as i64 > dropped);
            for (n, picture) in integration.pictures.iter_mut().enumerate() {
                let row = picture.line - dropped - history + offset as i64;
                if row > self.size.1 as i64 || (row as f32) * cell.y + picture.size.1 < 0.0 {
                    continue;
                }
                let texture = picture
                    .texture
                    .get_or_insert_with(|| ui::texture(&ctx, format!("terminal-image-{}-{n}", self.id), picture.image.take().unwrap_or_default()));
                let area = Rect::from_min_size(cell_pos(row as i32, picture.column), vec2(picture.size.0, picture.size.1));
                painter.image(texture.id(), area, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), ui::with_alpha(Color32::WHITE, fade));
            }
        }

        if content.mode.contains(TermMode::SHOW_CURSOR) && content.cursor.shape != CursorShape::Hidden {
            let point = content.cursor.point;
            let min = cell_pos(point.line.0 + offset, point.column.0);
            let block = Rect::from_min_size(min, cell);
            let idle = now - self.last_input;
            let blinking = if look.blink && ctx.input(|i| i.focused) { "smooth" } else { "solid" };
            let blink = 0.1 + 0.9 * crate::editor::caret_alpha(blinking, idle);
            if !self.focused {
                painter.rect_stroke(block, CornerRadius::ZERO, Stroke::new(1.0, theme.text_dim), StrokeKind::Inside);
            } else {
                let shape = match (content.cursor.shape, look.cursor.as_str()) {
                    (CursorShape::Beam, _) | (CursorShape::Block, "line") => Rect::from_min_size(min, vec2(2.0, cell.y)),
                    (CursorShape::Underline, _) | (CursorShape::Block, "underline") => Rect::from_min_max(pos2(min.x, block.bottom() - 2.0), block.max),
                    _ => block,
                };
                let strength = if shape == block { 0.55 } else { 1.0 };
                painter.rect_filled(shape, CornerRadius::ZERO, ui::with_alpha(theme.accent, blink * strength));
                if let Some(wait) = crate::editor::caret_wait(blinking, idle) {
                    ctx.request_repaint_after(wait);
                }
            }
        }
        if self.focused {
            let point = content.cursor.point;
            ui::ime(ui, Rect::from_min_size(cell_pos(point.line.0 + offset, point.column.0), cell), &composing, &font, theme);
        }
        let marks: Vec<(i64, Record)> = {
            let integration = self.integration.lock().unwrap();
            let base = integration.dropped + term.history_size() as i64 - offset as i64;
            let shown = |r: &&Record| r.ran() && (0..self.size.1 as i64).contains(&(r.row() - base));
            integration.commands.iter().filter(shown).map(|r| (r.row() - base, r.clone())).collect()
        };
        let caret = cell_pos(content.cursor.point.line.0 + offset, content.cursor.point.column.0) + vec2(0.0, cell.y + 2.0);
        let sticky = match look.sticky && !content.mode.contains(TermMode::ALT_SCREEN) {
            true => {
                let integration = self.integration.lock().unwrap();
                let (base, top) = (integration.dropped + term.history_size() as i64, -(offset as i64));
                let record = integration.commands.iter().rev().find(|r| r.ran() && r.row() - base < top);
                record.filter(|r| r.end.is_none_or(|(end, _)| end - base > top)).map(|r| {
                    let line = r.row() - base;
                    let text = match line >= term.topmost_line().0 as i64 {
                        true => grid_rows(&term, line as i32, line as i32).pop().map(|row| row.0.into_iter().filter(|c| *c != '\0').collect::<String>()),
                        false => None,
                    };
                    (line, text.map(|t| t.trim_end().to_owned()).unwrap_or_else(|| r.line.clone()))
                })
            }
            false => None,
        };
        drop(term);
        let last = self.integration.lock().unwrap().last_finished().cloned();
        if let Some(record) = last.filter(|r| r.row() != self.fixes.0) {
            let output = self.output_of(&record).unwrap_or_default();
            self.fixes = (record.row(), crate::terminal_quickfix::find(&record.line, &output));
        }
        for (row, record) in marks {
            let y = rect.top() + row as f32 * cell.y;
            if record.row() == self.fixes.0 && !self.fixes.1.is_empty() {
                let bulb = Rect::from_center_size(pos2(rect.right() - 8.0, y + cell.y / 2.0), vec2(16.0, cell.y.max(16.0)));
                let hit = ui.interact(bulb, id.with("bulb"), Sense::click()).on_hover_text("Quick fixes (Ctrl+.)");
                ui.painter().text(bulb.center(), Align2::CENTER_CENTER, icons::LIGHTBULB, FontId::proportional(ui::BODY), theme.warning);
                if hit.clicked() {
                    self.open_fixes(Some(pos2((bulb.right() - 462.0).max(rect.left()), bulb.bottom())), &ctx);
                }
            }
            let mark = Rect::from_min_max(pos2(rect.left() - 8.0, y + 2.0), pos2(rect.left() - 5.0, y + cell.y - 2.0));
            let color = match (record.end, record.failed()) {
                (None, _) => theme.text_dim,
                (_, true) => theme.error,
                _ => theme.accent,
            };
            ui.painter().rect_filled(mark, CornerRadius::same(1), color);
            let mut tip = if record.line.is_empty() { "Command".to_owned() } else { record.line.clone() };
            match (record.end, record.duration, record.started) {
                (None, _, Some(started)) => tip += &format!("\nRunning for {:.1} s", started.elapsed().as_secs_f32()),
                (_, Some(took), _) => tip += &format!("\nTook {:.1} s", took.as_secs_f32()),
                _ => {}
            }
            if let Some(code) = record.exit {
                tip += &format!("\nExit code {code}");
            }
            ui.interact(mark.expand2(vec2(3.0, 0.0)), id.with(("mark", row)), Sense::hover()).on_hover_text(tip);
        }
        if let Some((line, text)) = sticky {
            let bar = Rect::from_min_size(rect.min, vec2(rect.width(), cell.y));
            let hit = ui.interact(bar, id.with("sticky"), Sense::click()).on_hover_text("Scroll to this command").on_hover_cursor(egui::CursorIcon::PointingHand);
            let fill = if hit.hovered() { ui::mix(theme.panel, theme.text, 0.06) } else { theme.panel };
            ui.painter().rect_filled(bar.expand2(vec2(4.0, 0.0)), CornerRadius::ZERO, fill);
            ui.painter().hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, theme.border));
            ui.painter().with_clip_rect(bar).text(bar.min + vec2(0.0, text_dy), Align2::LEFT_TOP, text, font.clone(), theme.text);
            if hit.clicked() {
                let mut term = self.term.lock();
                let (history, offset) = (term.history_size() as i64, term.grid().display_offset() as i64);
                term.scroll_display(Scroll::Delta(((-line).clamp(0, history) - offset) as i32));
            }
        }
        let clicked = self.pick.as_mut().and_then(|pick| {
            let rows: Vec<(&str, &str, &str)> = pick.rows.iter().map(|r| (r.1, r.0.as_str(), r.2)).collect();
            let reveal = std::mem::take(&mut pick.reveal);
            let selected = (pick.selected.unwrap_or(usize::MAX), 8);
            crate::editor::list_popup(&ctx, theme, &format!("terminal_pick_{}", self.id), (pick.at.unwrap_or(caret), cell.y), &rows, selected, reveal, &font).0
        });
        if let Some(index) = clicked {
            self.accept(index);
        }
        if self.find.open {
            let (bar_step, closed) = self.find.ui(ui, rect.expand2(vec2(10.0, 4.0)), theme);
            step += bar_step;
            self.want_focus |= closed;
        }
        if step != 0 {
            scroll_to = self.find.step(step > 0);
        }
        if let Some(line) = scroll_to {
            self.reveal(line);
            ctx.request_repaint();
        }
    }
}

pub fn color_names() -> [(Option<usize>, &'static str); 9] {
    [
        (None, "None"), (Some(1), "Red"), (Some(2), "Green"), (Some(3), "Yellow"), (Some(4), "Blue"),
        (Some(5), "Magenta"), (Some(6), "Cyan"), (Some(7), "White"), (Some(0), "Black"),
    ]
}

pub fn hidden_command(program: &str) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    crate::login_path::apply(&mut command);
    command
}

pub(crate) fn output_of(program: &str, args: &[&str]) -> String {
    hidden_command(program).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}
