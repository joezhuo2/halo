#[path = "git_ops.rs"]
pub mod ops;

use crate::util::drain;
use eframe::egui;
use ropey::Rope;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileState {
    Added,
    Modified,
    Deleted,
    Conflicted,
    Ignored,
}

impl FileState {
    pub fn strength(self) -> u8 {
        match self {
            FileState::Ignored => 0,
            FileState::Added => 1,
            FileState::Modified => 2,
            FileState::Deleted => 3,
            FileState::Conflicted => 4,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineChange {
    Added,
    Modified,
    Deleted,
}

pub type LineChanges = Arc<Vec<(usize, LineChange, bool)>>;

#[derive(PartialEq, Debug)]
pub enum Base {
    Untracked,
    Text { head: String, index: Option<String> },
    Fixed(LineChanges),
}

#[derive(Default)]
struct Marks {
    fresh: bool,
    asked: u64,
    idle: u8,
    running: bool,
    base: Option<Arc<Base>>,
    shown: Option<(Rope, LineChanges)>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Change {
    pub path: String,
    pub state: FileState,
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date: String,
    pub refs: String,
    pub subject: String,
    pub col: usize,
    pub up: Vec<usize>,
    pub through: Vec<usize>,
    pub down: Vec<usize>,
}

#[derive(Clone, PartialEq, Eq, Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pr {
    pub number: u64,
    pub title: String,
    pub head_ref_name: String,
    pub mergeable: String,
    pub review_decision: String,
    pub is_draft: bool,
    #[serde(default)]
    pub status_check_rollup: Option<Vec<crate::github::Rollup>>,
}

const PR_FIELDS: &str = "number,title,headRefName,mergeable,reviewDecision,isDraft,statusCheckRollup";

#[derive(PartialEq, Eq, Debug)]
struct Entry {
    path: String,
    state: FileState,
    staged: Option<FileState>,
    unstaged: Option<FileState>,
}

struct Tree {
    branch: Option<String>,
    tracking: Option<(usize, usize)>,
    staged: Vec<Change>,
    unstaged: Vec<Change>,
    files: HashMap<String, FileState>,
    folders: HashMap<String, FileState>,
}

struct Status {
    details: Option<Result<ops::Details, String>>,
    top: PathBuf,
    branch: String,
    tracking: Option<(usize, usize)>,
    branches: Vec<String>,
    log: Vec<Commit>,
    unsynced: HashMap<String, bool>,
    more: bool,
    staged: Vec<Change>,
    unstaged: Vec<Change>,
    files: HashMap<String, FileState>,
    folders: HashMap<String, FileState>,
    nested: bool,
}

#[allow(clippy::large_enum_variant)]
enum Msg {
    Status(PathBuf, u64, Result<Status, String>),
    Tree(PathBuf, u64, Tree),
    Outside(PathBuf),
    Trashed(Vec<PathBuf>),
    Base(PathBuf, u64, Base),
    Marks(PathBuf, Rope, Arc<Base>, LineChanges),
    Done(Option<PathBuf>, Result<Option<PathBuf>, String>),
    Repos(PathBuf, Vec<PathBuf>, bool),
    Files(String, Vec<Change>),
    Text(String, String),
    Prs(PathBuf, Result<Vec<Pr>, String>),
    Page(u64, Vec<Commit>),
}

pub struct Git {
    folder: Option<PathBuf>,
    folder_repo: Option<bool>,
    parent_repo: Option<PathBuf>,
    allow_parent: bool,
    repos: Vec<PathBuf>,
    followed: Option<PathBuf>,
    shown: Option<(String, Vec<Change>)>,
    texts: Vec<(String, String)>,
    prs: Option<Result<Vec<Pr>, String>>,
    prs_loading: bool,
    prs_stale: bool,
    root: Option<PathBuf>,
    ctx: Option<egui::Context>,
    status: Option<Status>,
    repo_name: Option<String>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    running: bool,
    pending: bool,
    details_requested: bool,
    cloned: Option<PathBuf>,
    trashed: Vec<PathBuf>,
    busy: bool,
    shifted: bool,
    queue: Vec<Vec<String>>,
    epoch: u64,
    outside: bool,
    watched: Watched,
    watching: bool,
    error: Option<String>,
    status_error: Option<String>,
    marks: RefCell<HashMap<PathBuf, Marks>>,
    page: u64,
    paging: bool,
}

pub fn run(dir: &Path, args: &[&str]) -> Option<String> {
    exec(dir, args).ok()
}

pub fn exec(dir: &Path, args: &[&str]) -> Result<String, String> {
    command("git", dir, args)
}

const PATHS: usize = 100;
const READ_LIMIT: Duration = Duration::from_secs(30);

pub fn read(dir: &Path, args: &[&str]) -> Result<String, String> {
    command_within("git", dir, args, Some(READ_LIMIT), &[])
}

pub fn read_bytes(dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    bytes_within("git", dir, args, Some(READ_LIMIT), &[])
}

pub fn exec_all<const N: usize>(dir: &Path, all: [&[&str]; N]) -> [Result<String, String>; N] {
    std::thread::scope(|s| all.map(|args| s.spawn(move || read(dir, args))).map(|h| h.join().unwrap_or_else(|_| Err("Git stopped unexpectedly.".into()))))
}

pub fn tracked<T>(title: Option<String>, work: impl FnOnce(&dyn Fn(String)) -> Result<T, String>) -> Result<T, String> {
    let Some(title) = title else { return work(&|_| {}) };
    let progress = crate::ui::progress(title.clone());
    let result = work(&|text| progress.set(text, None));
    match &result {
        Ok(_) => progress.done(format!("{title} finished")),
        Err(error) => progress.failed(format!("{title} failed: {}", error.lines().next().unwrap_or_default())),
    }
    result
}

pub fn command(program: &str, dir: &Path, args: &[&str]) -> Result<String, String> {
    command_within(program, dir, args, None, &[])
}

fn output_within(mut command: std::process::Command, limit: Duration) -> std::io::Result<Option<std::process::Output>> {
    use std::process::Stdio;
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    Ok(Some(std::process::Output { status, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() }))
}

pub fn exec_env(dir: &Path, env: &[(&str, &str)], args: &[&str]) -> Result<String, String> {
    command_within("git", dir, args, None, env)
}

pub fn locate(path: &Path) -> Result<(PathBuf, String, String), String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let out = exec(dir, &["rev-parse", "--show-toplevel", "--show-prefix"]).map_err(|_| format!("{name} is not in a Git repository."))?;
    let mut lines = out.lines();
    let top = crate::wsl::local(dir, lines.next().unwrap_or_default().trim());
    let rel = format!("{}{name}", lines.next().unwrap_or_default().trim());
    Ok((top, rel, name))
}

fn first_with(path: &std::ffi::OsStr, program: &str) -> Option<PathBuf> {
    std::env::split_paths(path).find(|dir| dir.join(program).is_file())
}

fn installed() -> std::io::Result<()> {
    static FOUND: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !cfg!(target_os = "macos") || FOUND.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(());
    }
    let stub = first_with(&std::env::var_os("PATH").unwrap_or_default(), "git").is_some_and(|dir| dir == Path::new("/usr/bin"));
    if stub && !std::process::Command::new("/usr/bin/xcode-select").arg("-p").output().is_ok_and(|o| o.status.success()) {
        return Err(std::io::Error::other("Git is not installed. Run xcode-select --install in a terminal, then try again"));
    }
    FOUND.store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

fn output(program: &str, dir: &Path, args: &[&str], limit: Option<Duration>, env: &[(&str, &str)]) -> (String, std::io::Result<Option<std::process::Output>>) {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let (wrapped, wrapped_args) = crate::wsl::wrap(Some(dir), program, &args);
    let shown = format!("{wrapped} {}", wrapped_args.join(" ").replace('\n', " "));
    if crate::trust::locked(dir) {
        return (shown, Err(std::io::Error::other("this folder is not trusted")));
    }
    if let (Err(error), "git") = (installed(), program) {
        return (shown, Err(error));
    }
    #[cfg(windows)]
    if let Some(output) = env.is_empty().then(|| crate::wsl::pool::run(dir, program, &args, limit)).flatten() {
        return (shown, output);
    }
    let mut command = std::process::Command::new(&wrapped);
    crate::login_path::apply(&mut command);
    let shared: String = env.iter().map(|(name, _)| format!(":{name}")).collect();
    command.args(wrapped_args).current_dir(dir).env("GIT_TERMINAL_PROMPT", "0").envs(env.iter().copied()).env("WSLENV", format!("GIT_TERMINAL_PROMPT{shared}"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = match limit {
        Some(limit) => output_within(command, limit),
        None => command.output().map(Some),
    };
    (shown, output)
}

fn quiet(dir: &Path, args: &[&str]) -> Option<String> {
    let output = output("git", dir, args, Some(READ_LIMIT), &[]).1.ok()??;
    output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn command_within(program: &str, dir: &Path, args: &[&str], limit: Option<Duration>, env: &[(&str, &str)]) -> Result<String, String> {
    bytes_within(program, dir, args, limit, env).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn bytes_within(program: &str, dir: &Path, args: &[&str], limit: Option<Duration>, env: &[(&str, &str)]) -> Result<Vec<u8>, String> {
    let started = std::time::Instant::now();
    let (shown, output) = output(program, dir, args, limit, env);
    let program = shown.split(' ').next().unwrap_or_default();
    let output = output.map_err(|e| {
        crate::output::log("Git", format!("$ {shown} could not run: {e}"));
        format!("Could not run {program}: {e}")
    })?;
    let Some(output) = output else {
        let error = format!("{shown} did not finish within {} s and was stopped.", limit.unwrap_or_default().as_secs_f32());
        crate::output::log("Git", &error);
        return Err(error);
    };
    let exit = output.status.code().map_or("none".to_owned(), |code| code.to_string());
    crate::output::log("Git", format!("$ {shown} ({} ms) exit {exit}", started.elapsed().as_millis()));
    if output.status.success() {
        return Ok(output.stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    crate::output::log("Git", &stderr);
    Err(if stderr.is_empty() { String::from_utf8_lossy(&output.stdout).trim().to_owned() } else { stderr })
}

fn unmarked(top: &Path, files: &[&str]) -> Result<String, String> {
    for file in files {
        let bytes = std::fs::read(top.join(file)).unwrap_or_default();
        let has = |mark: &[u8]| bytes.split(|b| *b == b'\n').any(|line| line.starts_with(mark));
        if has(b"<<<<<<<") && has(b">>>>>>>") {
            return Err(format!("{file} still has conflict markers. Resolve them, then stage it."));
        }
    }
    Ok(String::new())
}

type Watched = Arc<Mutex<Option<(PathBuf, Duration)>>>;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn FindFirstChangeNotificationW(path: *const u16, subtree: i32, filter: u32) -> isize;
    fn FindNextChangeNotification(handle: isize) -> i32;
    fn FindCloseChangeNotification(handle: isize) -> i32;
    fn WaitForSingleObject(handle: isize, ms: u32) -> u32;
}

struct Changes(#[cfg(windows)] isize);

#[cfg(windows)]
impl Changes {
    fn open(dir: &Path) -> Option<Self> {
        const NAMES_SIZES_AND_WRITES: u32 = 0x1 | 0x2 | 0x8 | 0x10;
        let name: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(dir.as_os_str()).chain([0]).collect();
        if name.starts_with(&[92, 92]) {
            return None;
        }
        let handle = unsafe { FindFirstChangeNotificationW(name.as_ptr(), 1, NAMES_SIZES_AND_WRITES) };
        (handle != -1).then_some(Self(handle))
    }

    fn wait(&self, limit: Duration) -> bool {
        let hit = unsafe { WaitForSingleObject(self.0, limit.as_millis() as u32) } == 0;
        if hit {
            unsafe { FindNextChangeNotification(self.0) };
        }
        hit
    }
}

#[cfg(windows)]
impl Drop for Changes {
    fn drop(&mut self) {
        unsafe { FindCloseChangeNotification(self.0) };
    }
}

#[cfg(not(windows))]
impl Changes {
    fn open(_dir: &Path) -> Option<Self> {
        None
    }

    fn wait(&self, _limit: Duration) -> bool {
        true
    }
}

fn watch(watched: Weak<Mutex<Option<(PathBuf, Duration)>>>, tx: Sender<Msg>, ctx: egui::Context) {
    const IDLE: Duration = Duration::from_secs(1);
    const UNSEEN: Duration = Duration::from_secs(10);
    let mut last: Option<(PathBuf, String)> = None;
    let mut wait = IDLE;
    let mut changes: Option<(PathBuf, Changes)> = None;
    let mut checked = std::time::Instant::now();
    loop {
        std::thread::sleep(wait);
        let Some(target) = watched.upgrade().map(|w| w.lock().unwrap().clone()) else { return };
        wait = IDLE;
        let Some((top, gap)) = target else {
            changes = None;
            continue;
        };
        match changes.as_ref().filter(|c| c.0 == top) {
            Some((_, changes)) => {
                let limit = if top.join(".git").is_dir() { UNSEEN } else { gap };
                if !changes.wait(IDLE) && checked.elapsed() < limit {
                    wait = Duration::ZERO;
                    continue;
                }
            }
            None => changes = Changes::open(&top).map(|c| (top.clone(), c)),
        }
        let started = std::time::Instant::now();
        checked = started;
        let Some(text) = quiet(&top, &["--no-optional-locks", "status", "--porcelain=v2", "-z", "--branch"]) else {
            changes = None;
            continue;
        };
        wait = gap.max(started.elapsed() * 20);
        let now = Some((top, text));
        if now != last {
            let same = now.as_ref().zip(last.as_ref()).is_some_and(|(now, last)| now.0 == last.0);
            last = now;
            if let Some((top, _)) = last.as_ref().filter(|_| same) {
                let _ = tx.send(Msg::Outside(top.clone()));
                ctx.request_repaint();
            }
        }
    }
}

fn load_base(top: &Path, path: &Path) -> Base {
    let dir = path.parent().unwrap_or(top);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let blob = |rev: &str| quiet(dir, &["cat-file", "blob", &format!("{rev}:./{name}")]);
    let (head, index) = std::thread::scope(|s| {
        let head = s.spawn(|| blob("HEAD"));
        let index = blob("");
        (head.join().unwrap_or_default(), index)
    });
    let index = match index.or_else(|| head.clone()) {
        Some(index) => index,
        None => return Base::Untracked,
    };
    let head = head.unwrap_or_default();
    if [&head, &index].iter().any(|t| t.contains(['\u{fffd}', '\0']) || t.starts_with("version https://git-lfs")) {
        let file = crate::wsl::shell_path(path);
        let [all, unstaged] =
            exec_all(top, [&["diff", "--no-color", "-U0", "HEAD", "--", &file], &["diff", "--no-color", "-U0", "--", &file]]).map(Result::unwrap_or_default);
        return Base::Fixed(Arc::new(mark_staged(parse_diff(&all), &parse_diff(&unstaged))));
    }
    let plain = |text: String| text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let (head, index) = (plain(head), plain(index));
    Base::Text { index: (index != head).then_some(index), head }
}

const CONTEXT: usize = 128;

fn same_bytes<'a>(a: impl ExactSizeIterator<Item = &'a u8>, b: impl ExactSizeIterator<Item = &'a u8>) -> usize {
    a.zip(b).take_while(|(x, y)| x == y).count()
}

fn changed(old: &str, new: &Rope) -> Option<(usize, Range<usize>, Range<usize>)> {
    let (old, len) = (old.as_bytes(), new.len_bytes());
    let (mut head, mut tail) = (0, 0);
    for chunk in new.chunks().map(str::as_bytes) {
        let same = if old[head..].starts_with(chunk) { chunk.len() } else { same_bytes(chunk.iter(), old[head..].iter()) };
        head += same;
        if same < chunk.len() {
            break;
        }
    }
    if head == old.len() && head == len {
        return None;
    }
    let most = old.len().min(len) - head;
    for chunk in new.chunks_at_byte(len).0.reversed().map(str::as_bytes) {
        let rest = &old[head..old.len() - tail];
        let same = if rest.ends_with(chunk) { chunk.len() } else { same_bytes(chunk.iter().rev(), rest.iter().rev()) };
        tail = (tail + same).min(most);
        if same < chunk.len() || tail == most {
            break;
        }
    }
    let mut above = Some(head);
    for _ in 0..=CONTEXT {
        above = above.and_then(|at| old[..at].iter().rposition(|b| *b == b'\n'));
    }
    let start = above.map_or(0, |at| at + 1);
    let mut end = old.len() - tail;
    for _ in 0..=CONTEXT {
        end = old[end..].iter().position(|b| *b == b'\n').map_or(old.len(), |at| end + at + 1);
    }
    let line = old[..start].iter().filter(|b| **b == b'\n').count();
    Some((line, start..end, start..len - (old.len() - end)))
}

fn mark(base: &Base, text: &Rope) -> LineChanges {
    let (head, index) = match base {
        Base::Untracked => return LineChanges::default(),
        Base::Fixed(changes) => return changes.clone(),
        Base::Text { head, index } => (head, index),
    };
    let against = |old: &str| {
        let mut out = vec![];
        let Some((above, left, right)) = changed(old, text) else { return out };
        for hunk in crate::editor::diff::lines_with(&old[left], &text.byte_slice(right).to_string(), false) {
            if hunk.right.is_empty() {
                out.push((above + hunk.right.start, LineChange::Deleted));
            } else {
                let kind = if hunk.left.is_empty() { LineChange::Added } else { LineChange::Modified };
                out.extend(hunk.right.map(|line| (above + line, kind)));
            }
        }
        out
    };
    let all = against(head);
    let unstaged = index.as_ref().map_or_else(|| all.clone(), |index| against(index));
    Arc::new(mark_staged(all, &unstaged))
}

fn key(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('\\', "/");
    while text.len() > 1 && text.ends_with('/') {
        text.pop();
    }
    if cfg!(windows) { text.to_lowercase() } else { text }
}

fn parse_branch(header: &str) -> Option<String> {
    let rest = header.strip_prefix("## ")?;
    if let Some(name) = rest.strip_prefix("No commits yet on ") {
        return name.split("...").next().map(str::to_owned);
    }
    if rest.starts_with("HEAD (no branch)") {
        return None;
    }
    let name = rest.split("...").next()?.split(' ').next()?;
    Some(name.to_owned())
}

fn parse_tracking(header: &str) -> Option<(usize, usize)> {
    let rest = header.split_once("...")?.1;
    if rest.ends_with(" [gone]") {
        return None;
    }
    let count = |key: &str| {
        let digits = rest.split_once(key)?.1.split(|c: char| !c.is_ascii_digit()).next()?;
        digits.parse().ok()
    };
    Some((count("ahead ").unwrap_or(0), count("behind ").unwrap_or(0)))
}

fn parse_status(text: &str) -> (Option<String>, Option<(usize, usize)>, Vec<Entry>) {
    let mut branch = None;
    let mut tracking = None;
    let mut files = vec![];
    let mut entries = text.split('\0');
    while let Some(entry) = entries.next() {
        if entry.starts_with("## ") {
            branch = parse_branch(entry);
            tracking = parse_tracking(entry);
            continue;
        }
        if entry.len() < 4 {
            continue;
        }
        let (x, y) = (entry.as_bytes()[0], entry.as_bytes()[1]);
        let path = entry[3..].to_owned();
        if x == b'R' || x == b'C' || y == b'R' || y == b'C' {
            entries.next();
        }
        let state = match (x, y) {
            (b'?', b'?') => FileState::Added,
            (b'!', b'!') => FileState::Ignored,
            (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => FileState::Conflicted,
            (b'D', _) | (_, b'D') => FileState::Deleted,
            (b'A', _) => FileState::Added,
            _ => FileState::Modified,
        };
        let side = |c: u8| match c {
            b' ' => None,
            b'A' => Some(FileState::Added),
            b'D' => Some(FileState::Deleted),
            _ => Some(FileState::Modified),
        };
        let (staged, unstaged) = match state {
            FileState::Ignored => (None, None),
            FileState::Conflicted => (None, Some(state)),
            _ if x == b'?' => (None, Some(state)),
            _ => (side(x), side(y)),
        };
        files.push(Entry { path, state, staged, unstaged });
    }
    (branch, tracking, files)
}

fn mark_staged(all: Vec<(usize, LineChange)>, unstaged: &[(usize, LineChange)]) -> Vec<(usize, LineChange, bool)> {
    all.into_iter().map(|(line, kind)| (line, kind, unstaged.binary_search_by_key(&line, |u| u.0).is_err())).collect()
}

fn parse_diff(text: &str) -> Vec<(usize, LineChange)> {
    let mut out = vec![];
    for line in text.lines().filter(|l| l.starts_with("@@ ")) {
        let mut parts = line.split(' ');
        let (Some(old), Some(new)) = (parts.nth(1), parts.next()) else { continue };
        let range = |s: &str| {
            let mut it = s[1..].split(',');
            let start = it.next().and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
            let count = it.next().and_then(|v| v.parse::<usize>().ok()).unwrap_or(1);
            (start, count)
        };
        let (_, removed) = range(old);
        let (start, added) = range(new);
        if added == 0 {
            out.push((start, LineChange::Deleted));
        } else {
            let kind = if removed == 0 { LineChange::Added } else { LineChange::Modified };
            out.extend((start - 1..start - 1 + added).map(|l| (l, kind)));
        }
    }
    out
}

const LOG_FORMAT: &str = "--format=%H%x1f%P%x1f%an%x1f%ar%x1f%D%x1f%s";

fn parse_log(text: &str) -> Vec<Commit> {
    let mut commits: Vec<Commit> = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\x1f').map(str::to_owned);
            Some(Commit {
                hash: fields.next()?,
                parents: fields.next()?.split_whitespace().map(str::to_owned).collect(),
                author: fields.next()?,
                date: fields.next()?,
                refs: fields.next()?,
                subject: fields.next()?,
                ..Default::default()
            })
        })
        .collect();
    lay_out(&mut commits);
    commits
}

fn lay_out(commits: &mut [Commit]) {
    let mut lanes: Vec<Option<String>> = vec![];
    let free = |lanes: &mut Vec<Option<String>>| {
        lanes.iter().position(Option::is_none).unwrap_or_else(|| {
            lanes.push(None);
            lanes.len() - 1
        })
    };
    for commit in commits {
        commit.down.clear();
        let waiting: Vec<usize> = (0..lanes.len()).filter(|i| lanes[*i].as_deref() == Some(&commit.hash)).collect();
        commit.col = waiting.first().copied().unwrap_or_else(|| free(&mut lanes));
        commit.through = (0..lanes.len()).filter(|i| lanes[*i].is_some() && !waiting.contains(i)).collect();
        for i in &waiting {
            lanes[*i] = None;
        }
        commit.up = waiting;
        for (n, parent) in commit.parents.iter().enumerate() {
            let lane = lanes.iter().position(|l| l.as_ref() == Some(parent)).unwrap_or_else(|| {
                let lane = if n == 0 { commit.col } else { free(&mut lanes) };
                lanes[lane] = Some(parent.clone());
                lane
            });
            commit.down.push(lane);
        }
    }
}

const LOG_FIRST: usize = 10;
const LOG_PAGE: usize = 30;

fn log_page(root: &Path, upstream: bool, skip: usize, count: usize) -> Vec<Commit> {
    let (skip, count) = (format!("--skip={skip}"), count.to_string());
    let log = ["log", "--topo-order", &skip, "-n", &count, LOG_FORMAT, "HEAD", "@{upstream}"];
    parse_log(&run(root, &log[..7 + upstream as usize]).or_else(|| run(root, &log[..7])).unwrap_or_default())
}

fn parse_sides(text: &str) -> HashMap<String, bool> {
    text.lines().filter_map(|l| match l.trim().split_at_checked(1)? {
        (side @ ("<" | ">"), hash) if !hash.is_empty() => Some((hash.to_owned(), side == ">")),
        _ => None,
    }).collect()
}

pub fn parse_name_status(text: &str) -> Vec<Change> {
    let mut out = vec![];
    let mut parts = text.split('\0');
    while let (Some(code), Some(mut path)) = (parts.next(), parts.next()) {
        let code = code.trim_start();
        if code.starts_with(['R', 'C']) {
            path = parts.next().unwrap_or(path);
        }
        let state = match code.as_bytes().first() {
            Some(b'A') => FileState::Added,
            Some(b'D') => FileState::Deleted,
            _ => FileState::Modified,
        };
        out.push(Change { path: path.to_owned(), state });
    }
    out
}

fn find_repos(folder: &Path) -> (Vec<PathBuf>, bool) {
    let own = run(folder, &["rev-parse", "--show-toplevel"]).is_some();
    let mut repos = if own { vec![folder.to_path_buf()] } else { vec![] };
    let children = |dir: &Path| {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                p.is_dir() && !name.starts_with('.') && name != "node_modules" && name != "target"
            })
            .collect();
        dirs.sort();
        dirs
    };
    for child in children(folder) {
        if child.join(".git").exists() {
            repos.push(child.clone());
        }
        repos.extend(children(&child).into_iter().filter(|p| p.join(".git").exists()));
    }
    (repos, own)
}

fn tree(top: &Path, text: &str) -> Tree {
    let (branch, tracking, entries) = parse_status(text);
    let top_key = key(top);
    let mut files = HashMap::new();
    let mut folders: HashMap<String, FileState> = HashMap::new();
    let (mut staged, mut unstaged) = (vec![], vec![]);
    for Entry { path, state, staged: x, unstaged: y } in entries {
        if let Some(state) = x {
            staged.push(Change { path: path.clone(), state });
        }
        if let Some(state) = y {
            unstaged.push(Change { path: path.clone(), state });
        }
        let full = key(&top.join(&path));
        if state != FileState::Ignored {
            let mut parent = full.as_str();
            while let Some(i) = parent.rfind('/') {
                parent = &parent[..i];
                if parent.len() < top_key.len() {
                    break;
                }
                let slot = folders.entry(parent.to_owned()).or_insert(state);
                if state.strength() > slot.strength() {
                    *slot = state;
                }
            }
        }
        files.insert(full, state);
    }
    Tree { branch, tracking, staged, unstaged, files, folders }
}

fn load_status(root: &Path, known: Option<&Path>, details: bool, count: usize, early: &dyn Fn(Tree)) -> Result<Status, String> {
    let status = ["--no-optional-locks", "status", "--porcelain=v1", "-z", "--branch", "--ignored"];
    let n = count.to_string();
    let log = ["log", "--topo-order", "-n", &n, LOG_FORMAT, "HEAD", "@{upstream}"];
    let refs = ["for-each-ref", "--format=%(refname:short)", "refs/heads"];
    let sides = ["rev-list", "--left-right", "--max-count=2000", "HEAD...@{upstream}"];
    let (text, rest, loaded) = std::thread::scope(|s| {
        let rest = s.spawn(|| exec_all(root, [&["rev-parse", "--show-toplevel", "--show-prefix"], &refs, &log, &log[..6], &["rev-parse", "--short", "HEAD"], &sides]));
        let loaded = known.filter(|_| details).map(|top| s.spawn(move || ops::load(top)));
        let text = read(root, &status);
        if let (Some(top), Ok(text)) = (known, &text) {
            early(tree(top, text));
        }
        (text, rest.join(), loaded.and_then(|l| l.join().ok()))
    });
    let [top, branches, upstream_log, head_log, short, sides] = rest.map_err(|_| "Git stopped unexpectedly.")?;
    let top = top?;
    let mut lines = top.lines();
    let top = crate::wsl::local(root, lines.next().unwrap_or_default().trim());
    let nested = lines.next().is_some_and(|p| !p.trim().is_empty());
    let Tree { branch, tracking, staged, unstaged, files, folders } = tree(&top, &text?);
    let branches = branches.unwrap_or_default().lines().map(str::to_owned).collect();
    let log = parse_log(&tracking.and(upstream_log.ok()).or(head_log.ok()).unwrap_or_default());
    let more = log.len() >= count;
    let unsynced = tracking.and(sides.ok()).map(|s| parse_sides(&s)).unwrap_or_default();
    let branch = branch.or_else(|| short.ok().map(|s| s.trim().to_owned())).unwrap_or_default();
    let details = details.then(|| loaded.unwrap_or_else(|| ops::load(&top)));
    Ok(Status { details, top, branch, tracking, branches, log, unsynced, more, staged, unstaged, files, folders, nested })
}

impl Git {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            folder: None,
            folder_repo: None,
            parent_repo: None,
            allow_parent: false,
            repos: vec![],
            followed: None,
            shown: None,
            texts: vec![],
            prs: None,
            prs_loading: false,
            prs_stale: false,
            root: None,
            ctx: None,
            status: None,
            repo_name: None,
            tx,
            rx,
            running: false,
            pending: false,
            details_requested: false,
            cloned: None,
            trashed: vec![],
            busy: false,
            shifted: false,
            queue: vec![],
            epoch: 0,
            outside: false,
            watched: Watched::default(),
            watching: false,
            error: None,
            status_error: None,
            marks: RefCell::new(HashMap::new()),
            page: 0,
            paging: false,
        }
    }

    pub fn set_roots(&mut self, roots: Vec<PathBuf>, ctx: &egui::Context) {
        let root = roots.first().cloned();
        self.folder = root.clone();
        self.folder_repo = None;
        (self.parent_repo, self.allow_parent) = (None, false);
        self.repos.clear();
        if let Some(folder) = root.clone() {
            let (tx, ctx) = (self.tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                let (mut repos, own) = find_repos(&folder);
                for (more, _) in roots[1..].iter().map(|r| find_repos(r)) {
                    let more: Vec<PathBuf> = more.into_iter().filter(|r| !repos.contains(r)).collect();
                    repos.extend(more);
                }
                let _ = tx.send(Msg::Repos(folder, repos, own));
                ctx.request_repaint();
            });
        }
        self.select(root, ctx);
    }

    pub fn follow(&mut self, active: Option<&Path>, ctx: &egui::Context) {
        if active == self.followed.as_deref() {
            return;
        }
        self.followed = active.map(Path::to_path_buf);
        let owner = active.and_then(|a| self.repos.iter().filter(|r| a.starts_with(r)).max_by_key(|r| r.components().count()));
        if let Some(repo) = owner.cloned().filter(|r| self.root.as_ref() != Some(r)) {
            self.select(Some(repo), ctx);
        }
    }

    pub fn select(&mut self, root: Option<PathBuf>, ctx: &egui::Context) {
        self.root = root;
        self.status = None;
        (self.page, self.paging) = (self.page + 1, false);
        self.repo_name = None;
        self.shown = None;
        self.prs = None;
        self.error = None;
        self.status_error = None;
        self.marks.borrow_mut().clear();
        self.queue.clear();
        self.refresh(ctx);
    }

    pub fn parent_repo(&self) -> Option<&Path> {
        self.parent_repo.as_deref()
    }

    pub fn open_parent_repo(&mut self) {
        self.allow_parent = true;
        if let Some(ctx) = self.ctx.clone() {
            self.parent_repo = None;
            self.refresh(&ctx);
        }
    }

    pub fn can_init(&self) -> bool {
        self.folder_repo == Some(false)
    }

    pub fn init(&mut self) {
        let (Some(folder), Some(ctx)) = (self.folder.clone(), self.ctx.clone()) else { return };
        if !self.can_init() || self.busy {
            return;
        }
        self.select(Some(folder.clone()), &ctx);
        let tx = self.tx.clone();
        self.job(move || {
            exec(&folder, &["init"])?;
            let (repos, own) = find_repos(&folder);
            let _ = tx.send(Msg::Repos(folder, repos, own));
            Ok(None)
        });
    }

    pub fn repos(&self) -> &[PathBuf] {
        &self.repos
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn log(&self) -> &[Commit] {
        self.status.as_ref().map(|s| s.log.as_slice()).unwrap_or_default()
    }

    pub fn unsynced(&self, hash: &str) -> Option<bool> {
        self.status.as_ref()?.unsynced.get(hash).copied()
    }

    pub fn log_loading(&self) -> bool {
        self.paging
    }

    pub fn load_more_log(&mut self) {
        let (Some(status), Some(ctx)) = (&self.status, &self.ctx) else { return };
        if !status.more || self.paging {
            return;
        }
        self.paging = true;
        let (top, upstream, skip, page) = (status.top.clone(), status.tracking.is_some(), status.log.len(), self.page);
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Page(page, log_page(&top, upstream, skip, LOG_PAGE)));
            ctx.request_repaint();
        });
    }

    pub fn files(&self, hash: &str) -> Option<&[Change]> {
        self.shown.as_ref().filter(|(shown, _)| shown == hash).map(|(_, files)| files.as_slice())
    }

    pub fn show(&mut self, hash: &str) {
        let (Some(status), Some(ctx)) = (&self.status, &self.ctx) else { return };
        let (top, tx, ctx, hash) = (status.top.clone(), self.tx.clone(), ctx.clone(), hash.to_owned());
        std::thread::spawn(move || {
            let args = ["show", "--format=", "--name-status", "-z", "--diff-merges=first-parent", &hash];
            let files = parse_name_status(&run(&top, &args).unwrap_or_default());
            let _ = tx.send(Msg::Files(hash, files));
            ctx.request_repaint();
        });
    }

    pub fn diff(&mut self, title: String, args: Vec<String>) {
        let Some(ctx) = &self.ctx else { return };
        let top = self.status.as_ref().map_or_else(std::env::temp_dir, |status| status.top.clone());
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let text = match crate::history::diff_text(&top, &args) {
                Err(error) if error.starts_with("Could not run") => return crate::ui::notify(error),
                result => result.unwrap_or_else(|error| error),
            };
            let _ = tx.send(Msg::Text(title, text));
            ctx.request_repaint();
        });
    }

    pub fn take_texts(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.texts)
    }

    pub fn prs(&self) -> Option<&Result<Vec<Pr>, String>> {
        self.prs.as_ref()
    }

    pub fn refresh_prs(&mut self) {
        self.prs = None;
    }

    pub fn load_prs(&mut self) {
        let (Some(status), Some(ctx)) = (&self.status, &self.ctx) else { return };
        if self.prs.is_some() || self.prs_loading {
            return;
        }
        self.prs_loading = true;
        let (top, tx, ctx) = (status.top.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let prs = command("gh", &top, &["pr", "list", "--limit", "30", "--json", PR_FIELDS])
                .and_then(|text| serde_json::from_str(&text).map_err(|e| format!("Could not read the pull request list: {e}")));
            let _ = tx.send(Msg::Prs(top, prs));
            ctx.request_repaint();
        });
    }

    pub fn pr(&mut self, args: &[&str]) {
        self.act(&[&[&["gh", "pr"], args].concat()]);
    }

    pub fn create_pr(&mut self, title: &str, body: &str) {
        self.act(&[&["push", "-u", "origin", "HEAD"], &["gh", "pr", "create", "--title", title, "--body", body]]);
    }

    pub fn stash(&mut self, pop: bool) {
        match pop {
            true => self.act(&[&["stash", "pop"]]),
            false => self.act(&[&["stash", "push", "--include-untracked"]]),
        }
    }

    pub fn refresh(&mut self, ctx: &egui::Context) {
        self.ctx = Some(ctx.clone());
        let Some(root) = self.root.clone() else { return };
        if self.running {
            self.pending = true;
            return;
        }
        self.running = true;
        let details = self.details_requested;
        let count = self.log().len().max(LOG_FIRST);
        let (tx, ctx, epoch, known) = (self.tx.clone(), ctx.clone(), self.epoch, self.top().map(Path::to_path_buf));
        std::thread::spawn(move || {
            let early = |tree| {
                let _ = tx.send(Msg::Tree(root.clone(), epoch, tree));
                ctx.request_repaint();
            };
            let work = std::panic::AssertUnwindSafe(|| load_status(&root, known.as_deref(), details, count, &early));
            let status = std::panic::catch_unwind(work).unwrap_or_else(|_| Err("Git status stopped unexpectedly.".into()));
            let _ = tx.send(Msg::Status(root.clone(), epoch, status));
            ctx.request_repaint();
        });
    }

    pub fn watch(&mut self, gap: Option<Duration>, ctx: &egui::Context) {
        *self.watched.lock().unwrap() = gap.and_then(|gap| Some((self.top()?.to_path_buf(), gap)));
        if !std::mem::replace(&mut self.watching, true) {
            let (watched, tx, ctx) = (Arc::downgrade(&self.watched), self.tx.clone(), ctx.clone());
            std::thread::spawn(move || watch(watched, tx, ctx));
        }
    }

    pub fn take_outside(&mut self) -> bool {
        std::mem::take(&mut self.outside)
    }

    pub fn poll(&mut self) -> bool {
        let mut acted = false;
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Tree(root, epoch, tree) => {
                    let keep = self.shifted || epoch != self.epoch;
                    if let Some(status) = self.status.as_mut().filter(|_| self.root.as_ref() == Some(&root)) {
                        if !keep {
                            (status.staged, status.unstaged) = (tree.staged, tree.unstaged);
                        }
                        (status.files, status.folders, status.tracking) = (tree.files, tree.folders, tree.tracking);
                        status.branch = tree.branch.unwrap_or(std::mem::take(&mut status.branch));
                    }
                }
                Msg::Outside(top) => {
                    if self.top() == Some(top.as_path())
                        && let Some(ctx) = self.ctx.clone()
                    {
                        self.outside = true;
                        self.refresh(&ctx);
                    }
                }
                Msg::Status(root, epoch, status) => {
                    self.running = false;
                    let current = self.root.as_ref() == Some(&root);
                    let status = match status {
                        Ok(s) if s.nested && current && !self.allow_parent && self.folder.as_ref() == Some(&root) => {
                            self.parent_repo = Some(s.top);
                            Err("not a git repository".into())
                        }
                        status => status,
                    };
                    if current {
                        self.status_error = status.as_ref().err().filter(|e| !e.contains("not a git repository")).cloned();
                    }
                    if current && self.status_error.is_none() {
                        let mut status = status.ok();
                        // a status read before the stage or unstage finished would move the rows back
                        if let (true, Some(new), Some(old)) = (self.shifted || epoch != self.epoch, status.as_mut(), self.status.as_mut()) {
                            new.staged = std::mem::take(&mut old.staged);
                            new.unstaged = std::mem::take(&mut old.unstaged);
                        }
                        self.repo_name = status
                            .as_ref()
                            .and_then(|s| s.top.file_name())
                            .map(|n| n.to_string_lossy().into_owned());
                        self.status = status;
                        (self.page, self.paging) = (self.page + 1, false);
                        // keep the old marks on screen until the new diff arrives so the gutter does not flash
                        self.stale_marks();
                    }
                    if (self.pending || !current)
                        && let Some(ctx) = self.ctx.clone()
                    {
                        self.pending = false;
                        self.refresh(&ctx);
                    }
                }
                Msg::Base(path, asked, base) => {
                    if let Some(marks) = self.marks.borrow_mut().get_mut(&path).filter(|m| m.asked == asked && m.base.as_deref() != Some(&base)) {
                        (marks.base, marks.shown) = (Some(Arc::new(base)), None);
                    }
                }
                Msg::Marks(path, rope, base, changes) => {
                    if let Some(marks) = self.marks.borrow_mut().get_mut(&path) {
                        marks.running = false;
                        if marks.base.as_ref().is_some_and(|b| Arc::ptr_eq(b, &base)) {
                            marks.shown = Some((rope, changes));
                        }
                    }
                }
                Msg::Repos(folder, repos, own) => {
                    if self.folder.as_ref() == Some(&folder) {
                        self.folder_repo = Some(own);
                        if !own
                            && self.root == self.folder
                            && let (Some(first), Some(ctx)) = (repos.first(), self.ctx.clone())
                        {
                            self.select(Some(first.clone()), &ctx);
                        }
                        self.repos = repos;
                        self.followed = None;
                    }
                }
                Msg::Page(page, commits) if page == self.page => {
                    self.paging = false;
                    if let Some(status) = &mut self.status {
                        status.more = commits.len() >= LOG_PAGE;
                        status.log.extend(commits);
                        lay_out(&mut status.log);
                    }
                }
                Msg::Page(..) => {}
                Msg::Files(hash, files) => self.shown = Some((hash, files)),
                Msg::Text(title, text) => self.texts.push((title, text)),
                Msg::Prs(top, prs) => {
                    self.prs_loading = false;
                    if self.top() == Some(top.as_path()) {
                        self.prs = Some(prs);
                    }
                }
                Msg::Trashed(paths) => self.trashed.extend(paths),
                Msg::Done(root, result) => {
                    acted = true;
                    self.busy = false;
                    self.stale_marks();
                    let queued = std::mem::take(&mut self.queue);
                    if result.is_ok() && !queued.is_empty() {
                        self.start(queued);
                        continue;
                    }
                    self.shifted = false;
                    self.epoch += 1;
                    if std::mem::take(&mut self.prs_stale) {
                        self.prs = None;
                    }
                    match result {
                        Ok(Some(path)) => self.cloned = Some(path),
                        Ok(None) => {}
                        Err(error) if root == self.root => self.error = Some(error),
                        Err(error) => crate::ui::notify(error),
                    }
                    if let Some(ctx) = self.ctx.clone() {
                        self.refresh(&ctx);
                    }
                }
            }
        }
        acted
    }

    pub fn branch(&self) -> Option<&str> {
        self.status.as_ref().map(|s| s.branch.as_str())
    }

    pub fn repo_name(&self) -> Option<&str> {
        self.repo_name.as_deref()
    }

    pub fn top(&self) -> Option<&Path> {
        self.status.as_ref().map(|s| s.top.as_path())
    }

    pub fn changes(&self, staged: bool) -> &[Change] {
        match &self.status {
            Some(s) if staged => &s.staged,
            Some(s) => &s.unstaged,
            None => &[],
        }
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref().or(self.status_error.as_deref())
    }

    pub fn set_error(&mut self, error: String) {
        self.error = Some(error);
    }

    pub fn tracking(&self) -> Option<(usize, usize)> {
        self.status.as_ref()?.tracking
    }

    pub fn branches(&self) -> &[String] {
        self.status.as_ref().map(|s| s.branches.as_slice()).unwrap_or_default()
    }

    pub fn stage(&mut self, paths: &[String]) {
        if !self.blocked() {
            let conflicted = self.changes(false).iter().filter(|c| c.state == FileState::Conflicted && (paths.is_empty() || paths.contains(&c.path)));
            let check: Vec<String> = std::iter::once("markers".to_owned()).chain(conflicted.map(|c| c.path.clone())).collect();
            self.shift(paths, true);
            if check.len() > 1 {
                self.enqueue(&[&check.iter().map(String::as_str).collect::<Vec<_>>()]);
            }
            self.act_on(&["--literal-pathspecs", "add", "-A", "--"], paths);
        }
    }

    pub fn unstage(&mut self, paths: &[String]) {
        if !self.blocked() {
            self.shift(paths, false);
            self.act_on(&["--literal-pathspecs", "reset", "-q", "--"], paths);
        }
    }

    pub fn blocked(&self) -> bool {
        self.busy && !self.shifted
    }

    // the rows move at once; the status read after the command replaces them
    fn shift(&mut self, paths: &[String], staged: bool) {
        let paths: HashSet<&str> = paths.iter().map(String::as_str).collect();
        let Some(status) = self.status.as_mut() else { return };
        let (from, to) = match staged {
            true => (&mut status.unstaged, &mut status.staged),
            false => (&mut status.staged, &mut status.unstaged),
        };
        let (moved, kept): (Vec<Change>, Vec<Change>) = std::mem::take(from).into_iter().partition(|c| paths.is_empty() || paths.contains(c.path.as_str()));
        *from = kept;
        let there: HashSet<String> = to.iter().map(|c| c.path.clone()).collect();
        to.extend(moved.into_iter().filter(|c| !there.contains(&c.path)));
        // git lists untracked files after the tracked ones
        to.sort_by_key(|c| (!staged && c.state == FileState::Added, c.path.clone()));
        self.shifted = true;
    }

    pub fn discard(&mut self, target: &[String]) {
        let Some(top) = self.top().map(Path::to_path_buf) else { return };
        let picked: HashSet<&str> = target.iter().map(String::as_str).collect();
        let hit = self.changes(false).iter().filter(|c| picked.is_empty() || picked.contains(c.path.as_str()));
        if let Some(change) = hit.clone().find(|c| c.state == FileState::Conflicted) {
            self.error = Some(format!("{} has merge conflicts, so nothing was discarded. Resolve it or abort the merge first.", change.path));
            return;
        }
        let (new, tracked): (Vec<&Change>, Vec<&Change>) = hit.partition(|c| c.state == FileState::Added);
        let new: Vec<PathBuf> = new.into_iter().map(|c| top.join(&c.path)).collect();
        let tracked: Vec<String> = tracked.into_iter().map(|c| c.path.clone()).collect();
        let tx = self.tx.clone();
        self.job(move || {
            if !new.is_empty() {
                let done = crate::explorer_ops::trash(new);
                let left: Vec<String> = done.remaining.iter().map(|p| p.display().to_string()).chain(done.errors).collect();
                let _ = tx.send(Msg::Trashed(done.removed));
                if !left.is_empty() {
                    return Err(format!("Could not move to the recycle bin, so nothing else was discarded: {}", left.join(", ")));
                }
            }
            for paths in tracked.chunks(PATHS) {
                exec(&top, &["--literal-pathspecs", "checkout", "--"].into_iter().chain(paths.iter().map(String::as_str)).collect::<Vec<_>>())?;
            }
            Ok(None)
        });
    }

    pub fn take_trashed(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.trashed)
    }

    fn act_on(&mut self, command: &[&str], paths: &[String]) {
        let whole = [".".to_owned()];
        let paths = if paths.is_empty() { &whole[..] } else { paths };
        let steps: Vec<Vec<&str>> = paths.chunks(PATHS).map(|some| command.iter().copied().chain(some.iter().map(String::as_str)).collect()).collect();
        self.enqueue(&steps.iter().map(Vec::as_slice).collect::<Vec<_>>());
    }

    fn enqueue(&mut self, steps: &[&[&str]]) {
        match self.busy && self.shifted {
            true => self.queue.extend(steps.iter().map(|s| s.iter().map(|a| a.to_string()).collect::<Vec<_>>())),
            false => self.act(steps),
        }
    }

    pub fn commit(&mut self, message: &str) -> bool {
        if let Some(change) = self.changes(false).iter().find(|c| c.state == FileState::Conflicted) {
            self.error = Some(format!("{} still has merge conflicts. Resolve and stage it before you commit.", change.path));
            return false;
        }
        let Some(status) = self.status.as_mut().filter(|_| !self.busy || self.shifted) else { return false };
        let all = status.staged.is_empty();
        status.staged.clear();
        if all {
            status.unstaged.clear();
        }
        self.shifted = true;
        match all {
            true => self.enqueue(&[&["add", "-A", "--", "."], &["commit", "-q", "-m", message]]),
            false => self.enqueue(&[&["commit", "-q", "-m", message]]),
        }
        true
    }

    pub fn push(&mut self) {
        match self.tracking() {
            Some(_) => self.act(&[&["push"]]),
            None => self.act(&[&["push", "-u", "origin", "HEAD"]]),
        }
    }

    pub fn sync(&mut self) {
        match self.tracking() {
            Some(_) => self.act(&[&["pull"], &["push"]]),
            None => self.push(),
        }
    }

    pub fn switch(&mut self, branch: &str, create: bool) {
        match create {
            true => self.act(&[&["switch", "-c", branch]]),
            false => self.act(&[&["switch", branch]]),
        }
    }

    pub fn request_details(&mut self, ctx: &egui::Context) {
        if !self.details_requested {
            self.details_requested = true;
            self.refresh(ctx);
        }
    }

    pub fn loading(&self) -> bool {
        self.running
    }

    pub fn details(&self) -> Option<&Result<ops::Details, String>> {
        self.status.as_ref()?.details.as_ref()
    }

    pub fn take_cloned(&mut self) -> Option<PathBuf> {
        self.cloned.take()
    }

    pub fn job(&mut self, work: impl FnOnce() -> Result<Option<PathBuf>, String> + Send + 'static) {
        let Some(ctx) = self.ctx.clone() else { return };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let (tx, root) = (self.tx.clone(), self.root.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Done(root, work()));
            ctx.request_repaint();
        });
    }

    pub fn act(&mut self, steps: &[&[&str]]) {
        if !self.busy {
            self.start(steps.iter().map(|s| s.iter().map(|a| a.to_string()).collect()).collect());
        }
    }

    fn start(&mut self, steps: Vec<Vec<String>>) {
        let Some(top) = self.top().map(Path::to_path_buf) else { return };
        self.prs_stale = steps.iter().any(|s| ["gh", "push", "pull", "fetch"].contains(&s[0].as_str()));
        let names: Vec<&str> = steps.iter().filter_map(|s| s.first().map(String::as_str)).filter(|n| ["fetch", "pull", "push"].contains(n)).collect();
        let title = (!names.is_empty()).then(|| format!("Git {}", names.join(" + ")));
        self.job(move || tracked(title, |step| {
            for args in &steps {
                step(format!("Git {}", args.join(" ")));
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                match args.split_first() {
                    Some((&"gh", rest)) => command("gh", &top, rest)?,
                    Some((&"markers", files)) => unmarked(&top, files)?,
                    _ => exec(&top, &args)?,
                };
            }
            Ok(None)
        }));
    }

    #[cfg(test)]
    #[track_caller]
    pub fn wait(&mut self, done: impl Fn(&Git) -> bool) {
        for _ in 0..1000 {
            self.poll();
            if done(self) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("git did not settle: {:?}", self.error);
    }

    pub fn state(&self, path: &Path) -> Option<FileState> {
        let status = self.status.as_ref()?;
        let full = key(path);
        if let Some(state) = status.files.get(&full).or_else(|| status.folders.get(&full)) {
            return Some(*state);
        }
        let top_len = status.top.as_os_str().len();
        let mut parent = full.as_str();
        while let Some(i) = parent.rfind('/') {
            parent = &parent[..i];
            if parent.len() < top_len {
                break;
            }
            if let Some(state @ (FileState::Ignored | FileState::Added)) = status.files.get(parent) {
                return Some(*state);
            }
        }
        None
    }

    fn stale_marks(&self) {
        let mut marks = self.marks.borrow_mut();
        marks.retain(|_, m| m.idle < 20);
        marks.values_mut().for_each(|m| (m.fresh, m.idle) = (false, m.idle + 1));
    }

    pub fn line_base(&self, path: &Path) -> Option<Arc<Base>> {
        self.marks.borrow().get(path)?.base.clone()
    }

    pub fn line_changes(&self, path: &Path, text: &Rope) -> Option<LineChanges> {
        let mut all = self.marks.borrow_mut();
        let marks = all.entry(path.to_path_buf()).or_default();
        marks.idle = 0;
        let ctx = self.ctx.as_ref()?;
        if let Some(status) = self.status.as_ref().filter(|_| !marks.fresh) {
            (marks.fresh, marks.asked) = (true, marks.asked + 1);
            let (top, tx, ctx, path, asked) = (status.top.clone(), self.tx.clone(), ctx.clone(), path.to_path_buf(), marks.asked);
            std::thread::spawn(move || {
                let base = load_base(&top, &path);
                let _ = tx.send(Msg::Base(path, asked, base));
                ctx.request_repaint();
            });
        }
        let base = marks.base.clone()?;
        if !marks.shown.as_ref().is_some_and(|(seen, _)| seen.is_instance(text)) {
            if text.len_bytes() < 400_000 {
                marks.shown = Some((text.clone(), mark(&base, text)));
            } else if !std::mem::replace(&mut marks.running, true) {
                let (tx, ctx, path, text) = (self.tx.clone(), ctx.clone(), path.to_path_buf(), text.clone());
                std::thread::spawn(move || {
                    let changes = mark(&base, &text);
                    let _ = tx.send(Msg::Marks(path, text, base, changes));
                    ctx.request_repaint();
                });
            }
        }
        marks.shown.as_ref().map(|(_, changes)| changes.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_the_same_lines_as_a_diff_of_the_whole_file() {
        let mut seed = 3u64;
        let mut next = |limit: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % limit
        };
        for round in 0..300 {
            let kinds = ["}\n", "\n", "    x();\n", "    é();\n", "fn f() {\n", "a b\n"];
            let count = next(900);
            let mut old: Vec<String> = (0..count).map(|_| kinds[next(kinds.len())].to_owned()).collect();
            old.push(["", "end"][next(2)].to_owned());
            let mut new = old.clone();
            for _ in 0..next(4) {
                let at = next(new.len());
                match next(4) {
                    0 => new.insert(at, kinds[next(kinds.len())].to_owned()),
                    1 => drop(new.drain(at..(at + next(9)).min(new.len() - 1).max(at))),
                    2 => new[at] = new[at].replacen(['x', ' '], "yy", 1),
                    _ => (0..next(5)).for_each(|k| new.insert(at, format!("    n{k}\n"))),
                }
            }
            let (old, new) = (old.concat(), new.concat());
            let mut whole = vec![];
            for hunk in crate::editor::diff::lines_with(&old, &new, false) {
                let kind = if hunk.left.is_empty() { LineChange::Added } else { LineChange::Modified };
                match hunk.right.is_empty() {
                    true => whole.push((hunk.right.start, LineChange::Deleted, false)),
                    false => whole.extend(hunk.right.map(|line| (line, kind, false))),
                }
            }
            let marks = mark(&Base::Text { head: old.clone(), index: None }, &Rope::from_str(&new));
            assert_eq!(*marks, whole, "round {round}\n{old}\n---\n{new}");
        }
    }

    #[test]
    fn parses_porcelain_entries_and_renames() {
        let text = "## main...origin/main [ahead 1]\0 M src/a.rs\0?? new.txt\0R  b.rs\0old.rs\0!! target/\0UU c.rs\0 D gone.rs\0AM both.rs\0";
        let (branch, tracking, files) = parse_status(text);
        assert_eq!(branch.as_deref(), Some("main"));
        assert_eq!(tracking, Some((1, 0)));
        assert_eq!(parse_tracking("## dev...origin/dev [ahead 12, behind 3]"), Some((12, 3)));
        assert_eq!(parse_tracking("## dev...origin/dev"), Some((0, 0)));
        assert_eq!(parse_tracking("## dev"), None);
        assert_eq!(parse_tracking("## dev...origin/dev [gone]"), None);
        assert_eq!(parse_branch("## No commits yet on main...origin/main [gone]").as_deref(), Some("main"));
        assert_eq!(parse_branch("## No commits yet on main").as_deref(), Some("main"));
        use FileState::*;
        let entry = |path: &str, state, staged, unstaged| Entry { path: path.into(), state, staged, unstaged };
        assert_eq!(
            files,
            vec![
                entry("src/a.rs", Modified, None, Some(Modified)),
                entry("new.txt", Added, None, Some(Added)),
                entry("b.rs", Modified, Some(Modified), None),
                entry("target/", Ignored, None, None),
                entry("c.rs", Conflicted, None, Some(Conflicted)),
                entry("gone.rs", Deleted, None, Some(Deleted)),
                entry("both.rs", Added, Some(Added), Some(Modified)),
            ]
        );
        assert_eq!(parse_branch("## No commits yet on dev").as_deref(), Some("dev"));
        assert_eq!(parse_branch("## HEAD (no branch)"), None);
    }

    #[test]
    fn parses_diff_hunks() {
        let text = "@@ -3,0 +4,2 @@ ctx\n+a\n+b\n@@ -10 +12 @@\n-x\n+y\n@@ -20,3 +21,0 @@\n-a\n";
        assert_eq!(
            parse_diff(text),
            vec![
                (3, LineChange::Added),
                (4, LineChange::Added),
                (11, LineChange::Modified),
                (21, LineChange::Deleted),
            ]
        );
    }

    #[test]
    fn reads_a_real_repository() {
        let dir = std::env::temp_dir().join(format!("halo-git-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let git = |args: &[&str]| run(&dir, args).unwrap();
        git(&["init", "-q", "-b", "trunk"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "t"]);
        std::fs::write(dir.join("sub/a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(dir.join(".gitignore"), "out/\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);
        std::fs::write(dir.join("sub/a.txt"), "one\nTWO\nthree\n").unwrap();
        std::fs::write(dir.join("new.txt"), "x").unwrap();
        std::fs::create_dir_all(dir.join("out")).unwrap();
        std::fs::write(dir.join("out/o.bin"), "x").unwrap();

        let status = load_status(&dir.join("sub"), None, false, 10, &|_| {}).unwrap();
        assert_eq!(status.branch, "trunk");
        assert!(status.nested);
        let paths = |list: &[Change]| list.iter().map(|c| c.path.clone()).collect::<Vec<_>>();
        assert!(status.staged.is_empty());
        assert_eq!(paths(&status.unstaged), ["sub/a.txt", "new.txt"]);
        git(&["add", "-A", "--", "new.txt"]);
        let staged = load_status(&dir, None, false, 10, &|_| {}).unwrap();
        assert!(!staged.nested);
        assert_eq!(staged.staged, [Change { path: "new.txt".into(), state: FileState::Added }]);
        assert_eq!(paths(&staged.unstaged), ["sub/a.txt"]);
        git(&["reset", "-q", "--", "new.txt"]);
        assert!(exec(&dir, &["commit", "-q", "-m", "nothing staged"]).is_err());
        let mut g = Git::new();
        g.status = Some(status);
        assert_eq!(g.state(&dir.join("sub/a.txt")), Some(FileState::Modified));
        assert_eq!(g.state(&dir.join("sub")), Some(FileState::Modified));
        assert_eq!(g.state(&dir.join("new.txt")), Some(FileState::Added));
        assert_eq!(g.state(&dir.join("out/o.bin")), Some(FileState::Ignored));
        assert_eq!(g.state(&dir.join(".gitignore")), None);

        let diff = git(&["diff", "--no-color", "-U0", "HEAD", "--", "sub/a.txt"]);
        assert_eq!(parse_diff(&diff), vec![(1, LineChange::Modified), (2, LineChange::Modified)]);
        let marked = mark_staged(parse_diff(&diff), &[(2, LineChange::Modified)]);
        assert_eq!(marked, vec![(1, LineChange::Modified, true), (2, LineChange::Modified, false)]);
        assert!(load_status(&std::env::temp_dir(), None, false, 10, &|_| {}).is_err() || std::env::temp_dir().join(".git").exists());

        let ctx = egui::Context::default();
        let mut g = Git::new();
        g.set_roots(vec![dir.clone()], &ctx);
        g.wait(|g| !g.loading() && g.top().is_some());
        assert_eq!(g.error(), None);
        std::fs::write(dir.join(".git/index"), "broken").unwrap();
        g.refresh(&ctx);
        g.wait(|g| !g.loading() && g.error().is_some());
        assert!(g.top().is_some(), "the last good status stays on screen");
        std::fs::remove_file(dir.join(".git/index")).unwrap();
        git(&["reset", "-q"]);
        g.refresh(&ctx);
        g.wait(|g| !g.loading() && g.error().is_none());

        g.stage(&["new.txt".into()]);
        assert_eq!(paths(g.changes(true)), ["new.txt"], "the row moves before git answers");
        assert_eq!(paths(g.changes(false)), ["sub/a.txt"]);
        g.wait(|g| !g.busy() && !g.loading());
        assert_eq!(g.changes(true), [Change { path: "new.txt".into(), state: FileState::Added }]);
        g.unstage(&[]);
        assert!(g.changes(true).is_empty());
        assert_eq!(paths(g.changes(false)), ["sub/a.txt", "new.txt"]);
        g.wait(|g| !g.busy() && !g.loading());
        assert_eq!(paths(g.changes(false)), ["sub/a.txt", "new.txt"]);

        let nap = ["-c", "alias.nap=!sleep 5", "nap"];
        let started = std::time::Instant::now();
        let error = command_within("git", &dir, &nap, Some(Duration::from_millis(300)), &[]).unwrap_err();
        assert!(error.contains("did not finish") && started.elapsed() < Duration::from_secs(4), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn marks_follow_the_buffer_queued_stages_all_land_and_outside_changes_are_seen() {
        let dir = std::env::temp_dir().join(format!("halo-git-live-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| exec(&dir, args).unwrap();
        git(&["init", "-q", "-b", "trunk"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "t"]);
        let file = dir.join("a.txt");
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(dir.join(name), "one\ntwo\nthree\n").unwrap();
        }
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);
        let ctx = egui::Context::default();
        let mut g = Git::new();
        g.set_roots(vec![dir.clone()], &ctx);
        g.wait(|g| !g.loading() && g.top().is_some());

        let mut text = Rope::from_str("one\ntwo\nthree\n");
        g.wait(|g| g.line_changes(&file, &text).is_some());
        assert!(g.line_changes(&file, &text).unwrap().is_empty());
        text.insert(4, "new\n");
        assert_eq!(*g.line_changes(&file, &text).unwrap(), [(1, LineChange::Added, false)], "marks change in the frame of the edit, before a save");
        text.remove(8..12);
        assert_eq!(*g.line_changes(&file, &text).unwrap(), [(1, LineChange::Modified, false)]);
        let fresh = Rope::from_str("x\n");
        g.wait(|g| g.line_changes(&dir.join("untracked.txt"), &fresh).is_some_and(|c| c.is_empty()));

        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(dir.join(name), "one\nnew\nthree\n").unwrap();
        }
        g.refresh(&ctx);
        g.wait(|g| !g.loading() && g.changes(false).len() == 3);
        for name in ["a.txt", "b.txt", "c.txt"] {
            g.stage(&[name.into()]);
        }
        assert_eq!((g.changes(true).len(), g.changes(false).len()), (3, 0));
        g.wait(|g| !g.busy() && !g.loading());
        assert_eq!((g.changes(true).len(), g.changes(false).len()), (3, 0));
        g.wait(|g| *g.line_changes(&file, &text).unwrap() == [(1, LineChange::Modified, true)]);
        g.commit("all three");
        assert!(g.changes(true).is_empty(), "the rows leave before git answers");
        g.wait(|g| !g.busy() && !g.loading());
        assert_eq!((g.error(), g.log()[0].subject.as_str()), (None, "all three"));
        g.wait(|g| g.line_changes(&file, &text).unwrap().is_empty());

        std::fs::write(dir.join("b.txt"), "again\n").unwrap();
        g.refresh(&ctx);
        g.wait(|g| !g.loading() && g.changes(false).len() == 1);
        std::fs::write(dir.join(".git/hooks/pre-commit"), "#!/bin/sh\nexit 1\n").unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(dir.join(".git/hooks/pre-commit"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        g.commit("refused");
        g.wait(|g| !g.busy() && !g.loading());
        assert_eq!(g.changes(true).len() + g.changes(false).len(), 1, "a refused commit brings the rows back");

        g.watch(Some(Duration::from_millis(200)), &ctx);
        std::thread::sleep(Duration::from_millis(2500));
        g.poll();
        g.take_outside();
        std::fs::write(dir.join("outside.txt"), "x").unwrap();
        g.wait(|g| g.changes(false).iter().any(|c| c.path == "outside.txt"));
        assert!(g.take_outside());
        drop(g);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pages_the_commit_log() {
        let dir = std::env::temp_dir().join(format!("halo-git-page-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| exec(&dir, args).unwrap();
        git(&["init", "-q", "-b", "trunk"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "t"]);
        for n in 0..25 {
            git(&["commit", "-q", "--allow-empty", "-m", &format!("c{n}")]);
        }
        let subjects = |log: &[Commit]| log.iter().map(|c| c.subject.clone()).collect::<Vec<_>>();
        let names = |range: std::ops::Range<usize>| range.rev().map(|n| format!("c{n}")).collect::<Vec<_>>();
        let status = load_status(&dir, None, false, LOG_FIRST, &|_| {}).unwrap();
        assert_eq!((subjects(&status.log), status.more), (names(15..25), true));
        let next = log_page(&dir, false, LOG_FIRST, LOG_PAGE);
        assert_eq!(subjects(&next), names(0..15));

        let mut g = Git::new();
        (g.status, g.page, g.paging) = (Some(status), 5, true);
        g.tx.send(Msg::Page(4, next.clone())).unwrap();
        g.poll();
        assert_eq!((g.log().len(), g.paging), (10, true));
        g.tx.send(Msg::Page(5, next)).unwrap();
        g.poll();
        assert_eq!((subjects(g.log()), g.paging), (names(0..25), false));
        assert!(!g.status.as_ref().unwrap().more && g.log().iter().all(|c| c.col == 0 && c.through.is_empty()));
        g.select(None, &egui::Context::default());
        assert!(g.log().is_empty() && g.page == 6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lays_out_lanes_and_parses_commit_files() {
        let text = "a\x1fc\x1fme\x1fnow\x1fHEAD -> main\x1flocal\nb\x1fc\x1fyou\x1fnow\x1forigin/main\x1fremote\n\
                    m\x1fc x\x1fme\x1fnow\x1f\x1fmerge\nx\x1fd\x1fme\x1fnow\x1f\x1fside\nc\x1fd\x1fme\x1fnow\x1f\x1fbase\nd\x1f\x1fme\x1fnow\x1f\x1froot\n";
        let log = parse_log(text);
        let lanes = |i: usize| (log[i].col, log[i].up.clone(), log[i].through.clone(), log[i].down.clone());
        assert_eq!(log[0].refs, "HEAD -> main");
        assert_eq!(log[5].subject, "root");
        assert_eq!(lanes(0), (0, vec![], vec![], vec![0]));
        assert_eq!(lanes(1), (1, vec![], vec![0], vec![0]));
        assert_eq!(lanes(2), (1, vec![], vec![0], vec![0, 1]));
        assert_eq!(lanes(3), (1, vec![1], vec![0], vec![1]));
        assert_eq!(lanes(4), (0, vec![0], vec![1], vec![1]));
        assert_eq!(lanes(5), (1, vec![1], vec![], vec![]));

        let json = r#"[{"headRefName":"fix","isDraft":false,"mergeable":"CONFLICTING","number":7,"reviewDecision":"","title":"Fix it"}]"#;
        let prs: Vec<Pr> = serde_json::from_str(json).unwrap();
        assert_eq!((prs[0].number, prs[0].head_ref_name.as_str(), prs[0].mergeable.as_str()), (7, "fix", "CONFLICTING"));

        let files = parse_name_status("M\0src/a.rs\0A\0new.txt\0R100\0old.rs\0b.rs\0D\0gone.rs\0");
        let expect = [("src/a.rs", FileState::Modified), ("new.txt", FileState::Added), ("b.rs", FileState::Modified), ("gone.rs", FileState::Deleted)];
        assert_eq!(files, expect.map(|(path, state)| Change { path: path.into(), state }));
    }

    #[test]
    fn marks_incoming_and_outgoing_commits() {
        assert_eq!(parse_sides("<a\n>b\n\nc\n<\n"), HashMap::from([("a".into(), false), ("b".into(), true)]));
        let base = std::env::temp_dir().join(format!("halo-git-sides-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, remote) = (base.join("work"), base.join("remote.git"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&remote).unwrap();
        exec(&remote, &["init", "-q", "--bare"]).unwrap();
        let git = |args: &[&str]| exec(&dir, args).unwrap();
        git(&["init", "-q", "-b", "trunk"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "t"]);
        git(&["remote", "add", "origin", remote.to_str().unwrap()]);
        git(&["commit", "-q", "--allow-empty", "-m", "base"]);
        assert!(load_status(&dir, None, false, 10, &|_| {}).unwrap().unsynced.is_empty());
        git(&["push", "-q", "-u", "origin", "trunk"]);
        git(&["commit", "-q", "--allow-empty", "-m", "remote only"]);
        git(&["push", "-q"]);
        git(&["reset", "-q", "--hard", "HEAD~1"]);
        git(&["commit", "-q", "--allow-empty", "-m", "local only"]);
        let status = load_status(&dir, None, false, 10, &|_| {}).unwrap();
        assert_eq!(status.tracking, Some((1, 1)));
        let side = |subject: &str| status.log.iter().find(|c| c.subject == subject).and_then(|c| status.unsynced.get(&c.hash).copied());
        assert_eq!((side("remote only"), side("local only"), side("base")), (Some(true), Some(false), None));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_mixed_discard_restores_tracked_files_and_takes_names_literally() {
        let dir = std::env::temp_dir().join(format!("halo-git-mixed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| exec(&dir, args).unwrap();
        run(&["init", "-q", "-b", "trunk"]);
        run(&["config", "user.email", "t@example.com"]);
        run(&["config", "user.name", "t"]);
        run(&["config", "core.autocrlf", "false"]);
        let many: Vec<String> = (0..250).map(|i| format!("m{i}.txt")).collect();
        for name in ["[id].txt", "i.txt", "caf\u{e9}.txt"].into_iter().chain(many.iter().map(String::as_str)) {
            std::fs::write(dir.join(name), "one").unwrap();
        }
        run(&["add", "."]);
        run(&["commit", "-q", "-m", "init"]);
        assert!(crate::search::list_files(&dir).contains(&"caf\u{e9}.txt".to_owned()));
        for name in ["[id].txt", "i.txt", "new.txt"].into_iter().chain(many.iter().map(String::as_str)) {
            std::fs::write(dir.join(name), "two").unwrap();
        }
        let ctx = egui::Context::default();
        let mut g = Git::new();
        g.set_roots(vec![dir.clone()], &ctx);
        g.wait(|g| g.changes(false).len() == 253);
        g.discard(&["[id].txt".into(), "new.txt".into()]);
        g.wait(|g| !g.busy() && !g.loading() && g.changes(false).len() == 251);
        assert_eq!(g.error(), None);
        assert_eq!(g.take_trashed().len(), 1);
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        assert_eq!((read("[id].txt").as_str(), read("i.txt").as_str(), dir.join("new.txt").exists()), ("one", "two", false));
        g.stage(&many);
        g.wait(|g| !g.busy() && !g.loading() && g.changes(true).len() == 250);
        g.unstage(&[]);
        g.wait(|g| !g.busy() && !g.loading() && g.changes(true).is_empty());
        g.discard(&[]);
        g.wait(|g| !g.busy() && !g.loading() && g.changes(false).is_empty());
        assert_eq!((g.error(), read("m249.txt").as_str()), (None, "one"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pushes_pulls_switches_and_discards() {
        let base = std::env::temp_dir().join(format!("halo-git-sync-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, remote) = (base.join("work"), base.join("remote.git"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&remote).unwrap();
        exec(&remote, &["init", "-q", "--bare"]).unwrap();
        let git = |args: &[&str]| exec(&dir, args).unwrap();
        git(&["init", "-q", "-b", "trunk"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "t"]);
        git(&["remote", "add", "origin", remote.to_str().unwrap()]);
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);

        let mut g = Git::new();
        g.set_roots(vec![dir.clone()], &egui::Context::default());
        g.wait(|g| g.branch() == Some("trunk"));
        assert_eq!(g.tracking(), None);
        g.push();
        g.wait(|g| g.tracking() == Some((0, 0)));

        git(&["commit", "-q", "--allow-empty", "-m", "second"]);
        g.sync();
        g.wait(|g| !g.busy() && g.tracking() == Some((0, 0)));
        assert_eq!(g.error(), None);
        assert_eq!(exec(&remote, &["log", "--format=%s", "trunk"]).unwrap(), "second\ninit\n");

        g.switch("feature", true);
        g.wait(|g| g.branch() == Some("feature") && !g.loading());
        assert_eq!(g.branches(), ["feature", "trunk"]);
        g.switch("trunk", false);
        g.wait(|g| g.branch() == Some("trunk"));

        std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
        g.refresh(&egui::Context::default());
        g.wait(|g| g.changes(false).len() == 1);
        g.diff("a.txt (changes)".into(), vec!["diff".into(), "--".into(), "a.txt".into()]);
        g.wait(|g| !g.texts.is_empty());
        let texts = g.take_texts();
        assert_eq!(texts[0].0, "a.txt (changes)");
        assert!(texts[0].1.contains("-one") && texts[0].1.contains("+changed"));
        g.discard(&["a.txt".into()]);
        g.wait(|g| !g.busy() && g.changes(false).is_empty());
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap().replace('\r', ""), "one\n");

        assert_eq!(g.log().iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["second", "init"]);
        assert!(g.log()[0].refs.contains("origin/trunk"));
        let first = g.log()[1].hash.clone();
        g.show(&first);
        g.wait(|g| g.files(&first).is_some());
        assert_eq!(g.files(&first).unwrap(), [Change { path: "a.txt".into(), state: FileState::Added }]);

        std::fs::write(dir.join("a.txt"), "stashed\n").unwrap();
        std::fs::write(dir.join("extra.txt"), "x").unwrap();
        g.refresh(&egui::Context::default());
        g.wait(|g| g.changes(false).len() == 2);
        g.stash(false);
        g.wait(|g| !g.busy() && g.changes(false).is_empty());
        g.stash(true);
        g.wait(|g| !g.busy() && g.changes(false).len() == 2);
        assert_eq!(g.error(), None);
        g.commit("everything");
        g.wait(|g| !g.busy() && g.changes(false).is_empty() && g.changes(true).is_empty());
        assert_eq!(exec(&dir, &["log", "-1", "--format=%s"]).unwrap(), "everything\n");
        git(&["reset", "-q", "HEAD~1"]);
        g.refresh(&egui::Context::default());
        g.wait(|g| g.changes(false).len() == 2);

        let nested = dir.join("libs").join("inner");
        std::fs::create_dir_all(&nested).unwrap();
        exec(&nested, &["init", "-q"]).unwrap();
        assert_eq!(find_repos(&dir), (vec![dir.clone(), nested.clone()], true));
        assert_eq!(find_repos(&base), (vec![dir.clone()], false));
        g.set_roots(vec![base.clone()], &egui::Context::default());
        g.wait(|g| g.branch() == Some("trunk") && g.repos().len() == 1);
        assert_eq!(g.root(), Some(dir.as_path()));
        g.set_roots(vec![nested.clone(), dir.clone()], &egui::Context::default());
        g.wait(|g| g.repos().len() == 2);
        assert_eq!(g.repos(), [nested.clone(), dir.clone()]);
        g.follow(Some(&dir.join("a.txt")), &egui::Context::default());
        assert_eq!(g.root(), Some(dir.as_path()));
        g.follow(Some(&nested.join("x.rs")), &egui::Context::default());
        assert_eq!(g.root(), Some(nested.as_path()));
        g.set_roots(vec![base.clone()], &egui::Context::default());
        g.wait(|g| g.branch() == Some("trunk") && g.repos().len() == 1);

        g.switch("missing", false);
        g.wait(|g| g.error().is_some());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn conflicted_files_are_not_committed_staged_or_discarded() {
        let dir = std::env::temp_dir().join(format!("halo-git-conflict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| exec(&dir, args);
        for args in [&["init", "-q", "-b", "trunk"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "t"], &["config", "core.autocrlf", "false"]] {
            git(args).unwrap();
        }
        let write = |text: &str| std::fs::write(dir.join("a.txt"), text).unwrap();
        write("one\n");
        git(&["add", "."]).unwrap();
        git(&["commit", "-qm", "base"]).unwrap();
        git(&["checkout", "-qb", "side"]).unwrap();
        write("theirs\n");
        git(&["commit", "-qam", "theirs"]).unwrap();
        git(&["checkout", "-q", "trunk"]).unwrap();
        write("ours\n");
        git(&["commit", "-qam", "ours"]).unwrap();
        assert!(git(&["merge", "-q", "side"]).is_err());
        std::fs::write(dir.join("new.txt"), "x").unwrap();

        let mut g = Git::new();
        g.set_roots(vec![dir.clone()], &egui::Context::default());
        g.wait(|g| !g.loading() && g.changes(false).len() == 2);
        assert!(!g.commit("merge"));
        assert!(g.error().is_some_and(|e| e.contains("a.txt still has merge conflicts")));
        g.discard(&[]);
        assert!(g.error().is_some_and(|e| e.contains("nothing was discarded")));
        assert!(!g.busy() && dir.join("new.txt").exists());
        g.stage(&[]);
        g.wait(|g| !g.busy() && !g.loading() && g.changes(false).len() == 2);
        assert!(g.error().is_some_and(|e| e.contains("a.txt still has conflict markers")), "{:?}", g.error());
        assert!(git(&["status", "--porcelain"]).unwrap().contains("UU a.txt"));
        write("both\n");
        g.stage(&["a.txt".to_owned()]);
        g.wait(|g| !g.busy() && !g.loading() && g.changes(true).len() == 1);
        assert_eq!(g.error(), None);
        assert!(g.commit("merge"));
        g.wait(|g| !g.busy() && !g.loading() && g.changes(true).is_empty());
        assert_eq!(git(&["show", "HEAD:a.txt"]).unwrap(), "both\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_the_folder_that_a_program_runs_from() {
        let dir = std::env::temp_dir().join(format!("halo-path-{}", std::process::id()));
        let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("c"));
        [&a, &b, &c].iter().for_each(|d| std::fs::create_dir_all(d).unwrap());
        [&b, &c].iter().for_each(|d| std::fs::write(d.join("git"), "").unwrap());
        let path = std::env::join_paths([&a, &b, &c]).unwrap();
        assert_eq!(first_with(&path, "git"), Some(b));
        assert_eq!(first_with(&path, "none"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
