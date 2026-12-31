use crate::{output, trust, ui, wsl};
use crate::git::exec;
use eframe::egui;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const CHANNEL: &str = "Bisect";
const PREFIX: &str = "halo-bisect-";
const SKIP: i32 = 125;

#[derive(Clone, Debug)]
pub struct Plan {
    pub top: PathBuf,
    pub good: String,
    pub bad: String,
    pub command: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vote {
    Good,
    Bad,
    Skip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Good,
    Bad,
    Skipped,
    Current,
    Suspect,
    Culprit,
}

impl Mark {
    pub fn label(self) -> &'static str {
        match self {
            Self::Good => "good",
            Self::Bad => "bad",
            Self::Skipped => "skipped",
            Self::Current => "testing",
            Self::Suspect => "suspect",
            Self::Culprit => "first bad",
        }
    }

    pub fn color(self, theme: &crate::theme::Theme) -> egui::Color32 {
        match self {
            Self::Good => theme.added,
            Self::Bad => ui::with_alpha(theme.deleted, 0.8),
            Self::Skipped => theme.text_dim,
            Self::Current => theme.accent,
            Self::Suspect => theme.warning,
            Self::Culprit => theme.error,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub subject: String,
    pub author: String,
    pub ago: String,
}

impl Commit {
    pub fn short(&self) -> &str {
        self.hash.get(..8).unwrap_or(&self.hash)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    Preparing,
    Testing,
    Waiting,
    Found,
    Unsure,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub stage: Stage,
    pub good: Vec<String>,
    pub bad: Vec<String>,
    pub skipped: Vec<String>,
    pub suspects: Vec<String>,
    pub current: Option<Commit>,
    pub left: usize,
    pub tree: PathBuf,
}

impl State {
    pub fn running(&self) -> bool {
        matches!(self.stage, Stage::Preparing | Stage::Testing | Stage::Waiting)
    }

    pub fn mark(&self, hash: &str) -> Option<Mark> {
        let has = |list: &[String]| list.iter().any(|h| h == hash);
        let current = self.current.as_ref().is_some_and(|c| c.hash == hash);
        match &self.stage {
            Stage::Testing | Stage::Waiting if current => Some(Mark::Current),
            Stage::Found if current => Some(Mark::Culprit),
            Stage::Unsure if has(&self.suspects) => Some(Mark::Suspect),
            _ if has(&self.skipped) => Some(Mark::Skipped),
            _ if has(&self.good) => Some(Mark::Good),
            _ if has(&self.bad) => Some(Mark::Bad),
            _ => None,
        }
    }

    pub fn steps(&self) -> u32 {
        usize::BITS - self.left.leading_zeros()
    }
}

pub(crate) struct Job {
    pid: u32,
    wsl: Option<(PathBuf, String)>,
    #[cfg(windows)]
    group: Option<windows::Win32::Foundation::HANDLE>,
}

#[cfg(windows)]
unsafe impl Send for Job {}

impl Job {
    pub(crate) fn new(child: &std::process::Child, wsl: Option<(PathBuf, String)>) -> Self {
        Self {
            pid: child.id(),
            wsl,
            #[cfg(windows)]
            group: group(child),
        }
    }

    pub(crate) fn kill(&self, alive: bool) {
        if let Some((top, tag)) = &self.wsl {
            let sweep = format!("for n in 1 2; do for p in /proc/[0-9]*; do grep -qs '{tag}' \"$p/environ\" && kill -9 \"${{p#/proc/}}\"; done; done; true");
            if let Err(error) = crate::git::command("sh", top, &["-c", &sweep]) {
                output::log(CHANNEL, format!("Could not stop the test command in WSL: {error}"));
            }
        }
        #[cfg(windows)]
        {
            if alive {
                let _ = crate::terminal::hidden_command("taskkill").args(["/T", "/F", "/PID", &self.pid.to_string()]).output();
            }
            if let Some(group) = self.group {
                let _ = unsafe { windows::Win32::System::JobObjects::TerminateJobObject(group, 1) };
            }
        }
        #[cfg(not(windows))]
        {
            let _ = alive;
            let _ = std::process::Command::new("kill").args(["-KILL", "--", &format!("-{}", self.pid)]).stderr(Stdio::null()).status();
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        if let Some(group) = self.group.take() {
            let _ = unsafe { windows::Win32::Foundation::CloseHandle(group) };
        }
    }
}

#[cfg(windows)]
fn group(child: &std::process::Child) -> Option<windows::Win32::Foundation::HANDLE> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    unsafe {
        let job = CreateJobObjectW(None, None).ok()?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32);
        if set.and_then(|()| AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()))).is_err() {
            let _ = CloseHandle(job);
            return None;
        }
        Some(job)
    }
}

#[derive(Default)]
pub(crate) struct Control(Mutex<(bool, Option<Job>)>);

impl Control {
    pub(crate) fn cancelled(&self) -> bool {
        self.0.lock().unwrap().0
    }

    pub(crate) fn stop(&self) -> Option<Job> {
        let mut control = self.0.lock().unwrap();
        control.0 = true;
        control.1.take()
    }

    pub(crate) fn hold(&self, job: Option<Job>) {
        self.0.lock().unwrap().1 = job;
    }

    fn cancel(&self) {
        if let Some(job) = self.stop() {
            job.kill(true);
        }
    }
}

fn verdict(code: Option<i32>) -> Result<Vote, String> {
    match code {
        Some(0) => Ok(Vote::Good),
        Some(SKIP) => Ok(Vote::Skip),
        Some(126 | 127) => Err("The test command could not be started. The output shows why.".into()),
        Some(1..=127) => Ok(Vote::Bad),
        Some(code) => Err(format!("The test command ended with code {code}. Only 0 (good), 125 (skip) and 1 to 124 (bad) count.")),
        None => Err("The test command was stopped by the system.".into()),
    }
}

fn shell(command: &str, tree: &Path, tag: &str) -> std::process::Command {
    let mut child = if wsl::parse(tree).is_some() {
        let (program, args) = wsl::wrap(Some(tree), "env", &[tag, "sh", "-lc", command].map(str::to_owned));
        let mut child = crate::terminal::hidden_command(&program);
        child.args(args);
        child
    } else {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut child = crate::terminal::hidden_command("cmd.exe");
            child.raw_arg(format!("/d /s /c \"{command}\"")).current_dir(tree);
            child
        }
        #[cfg(not(windows))]
        {
            let mut child = crate::terminal::hidden_command("sh");
            child.args(["-c", command]).current_dir(tree);
            std::os::unix::process::CommandExt::process_group(&mut child, 0);
            child
        }
    };
    child.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    child
}

#[cfg(windows)]
const NAME: &str = "halo-bisect-missing";

#[cfg(windows)]
fn said() -> &'static [Vec<u8>; 2] {
    static SAID: std::sync::OnceLock<[Vec<u8>; 2]> = std::sync::OnceLock::new();
    SAID.get_or_init(|| [NAME.to_owned(), format!("{NAME}\\x")].map(|probe| {
        let said = crate::terminal::hidden_command("cmd.exe").args(["/d", "/c", &probe]).output().map(|o| o.stderr).unwrap_or_default();
        said.split(|b| *b == b'\n').next().unwrap_or_default().trim_ascii().to_vec()
    }))
}

#[cfg(windows)]
fn absent(command: &str, tree: &Path) -> Option<String> {
    const BUILT_IN: [&str; 47] = [
        "assoc", "break", "call", "cd", "chdir", "cls", "color", "copy", "date", "del", "dir", "echo", "endlocal", "erase", "exit", "for", "ftype", "goto", "if", "md",
        "mkdir", "mklink", "move", "path", "pause", "popd", "prompt", "pushd", "rd", "rem", "ren", "rename", "rmdir", "set", "setlocal", "shift", "start", "time", "title",
        "type", "ver", "verify", "vol", "dpath", "keys", "append", "else",
    ];
    let mut rest = command.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '@' | '('));
    if rest.get(..5).is_some_and(|word| word.eq_ignore_ascii_case("call ")) {
        rest = rest[5..].trim_start();
    }
    let word = match rest.strip_prefix('"').map(|quoted| quoted.split_once('"').unwrap_or((quoted, ""))) {
        Some((word, after)) if after.is_empty() || after.starts_with([' ', '\t', '&', '|', '<', '>', '(', ')', ',', ';', '=']) => word,
        Some(_) => return None,
        None => rest.split([' ', '\t', '&', '|', '<', '>', '(', ')', ',', ';', '=', '/']).next().unwrap_or_default(),
    };
    let lower = word.to_ascii_lowercase();
    let script = [".cmd", ".bat", ".exe", ".com"].iter().any(|end| lower.ends_with(end));
    let built_in = !script && lower.split(['.', '\\', ':']).next().is_some_and(|stem| BUILT_IN.contains(&stem));
    let redirected = word.bytes().all(|b| b.is_ascii_digit()) && rest[word.len()..].starts_with(['<', '>']);
    if word.is_empty() || word.ends_with(':') || word.contains(['%', '^', '!', '"']) || built_in || redirected {
        return None;
    }
    let ends = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    let holds = |dir: &Path| {
        std::iter::once("").chain(ends.split(';')).any(|end| std::fs::symlink_metadata(dir.join(format!("{word}{end}"))).is_ok_and(|found| !found.is_dir()))
    };
    let path = crate::login_path::get().unwrap_or_default();
    let found = holds(tree) || (!word.contains(['\\', ':']) && std::env::split_paths(&path).any(|dir| holds(&dir)));
    (!found).then(|| word.to_owned())
}

#[cfg(not(windows))]
fn absent(_: &str, _: &Path) -> Option<String> {
    None
}

#[cfg(windows)]
fn unknown(command: &str, tree: &Path, line: &[u8]) -> bool {
    let [program, folder] = said();
    let line = line.trim_ascii();
    let named = program.windows(NAME.len()).position(|w| w == NAME.as_bytes())
        .and_then(|at| line.strip_prefix(&program[..at])?.strip_suffix(&program[at + NAME.len()..]));
    let lost = |word: &str| Path::new(word).parent().is_some_and(|dir| !tree.join(dir).is_dir());
    named.is_some_and(|name| !name.is_ascii() || command.contains(&*String::from_utf8_lossy(name)))
        || (!folder.is_empty() && line == folder && command.split([' ', '"', '>', '&', '|', '(']).any(lost))
}

#[cfg(not(windows))]
fn unknown(_: &str, _: &Path, _: &[u8]) -> bool {
    false
}

fn test(command: &str, top: &Path, tree: &Path, control: &Control) -> Result<Option<i32>, String> {
    if trust::locked(top) {
        return Err("The folder is no longer trusted.".into());
    }
    let tag = format!("HALO_BISECT={}", tree.file_name().unwrap_or_default().to_string_lossy());
    let (done, ended) = channel();
    let local = wsl::parse(tree).is_none();
    #[cfg(windows)]
    if local {
        said();
    }
    let absent = if local { absent(command, tree) } else { None };
    let mut child = {
        let mut control = control.0.lock().unwrap();
        if control.0 {
            return Ok(None);
        }
        let child = shell(command, tree, &tag).spawn().map_err(|e| format!("Could not run the test command: {e}"))?;
        control.1 = Some(Job::new(&child, wsl::parse(tree).map(|_| (top.to_path_buf(), tag))));
        child
    };
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [child.stdout.take().map(|p| Box::new(p) as _), child.stderr.take().map(|p| Box::new(p) as _)];
    let missing = Arc::<AtomicBool>::default();
    for pipe in pipes.into_iter().flatten() {
        let (done, missing) = (done.clone(), missing.clone());
        let (command, tree) = (command.to_owned(), tree.to_path_buf());
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
                if local && unknown(&command, &tree, &line) {
                    missing.store(true, Ordering::Relaxed);
                }
                output::log(CHANNEL, String::from_utf8_lossy(&line).trim_end_matches('\r'));
            }
            let _ = done.send(());
        });
    }
    let status = child.wait().map_err(|e| format!("The test command failed: {e}"));
    let job = control.0.lock().unwrap().1.take();
    if let Some(job) = job {
        job.kill(false);
    }
    for _ in 0..2 {
        let _ = ended.recv_timeout(Duration::from_secs(1));
    }
    let code = status?.code();
    if let Some(program) = absent.as_ref().filter(|_| code == Some(1)) {
        output::log(CHANNEL, format!("{program} was not found in this commit or on PATH."));
    }
    Ok(if code == Some(1) && (absent.is_some() || missing.load(Ordering::Relaxed)) { Some(127) } else { code })
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Record {
    top: PathBuf,
    tree: PathBuf,
}

struct Tree {
    top: PathBuf,
    path: PathBuf,
    record: PathBuf,
    lock: std::fs::File,
}

fn records() -> PathBuf {
    crate::settings::dir().join("bisect")
}

impl Tree {
    fn create(top: &Path, records: &Path, at: &str) -> Result<Self, String> {
        let name = format!("{PREFIX}{}-{}", std::process::id(), crate::history::now());
        let base = if wsl::parse(top).is_some() { wsl::local(top, "/tmp") } else { std::env::temp_dir() };
        let (path, record) = (base.join(&name), records.join(format!("{name}.json")));
        let failed = |e: std::io::Error| format!("Cannot prepare a temporary worktree: {e}");
        std::fs::create_dir_all(records).map_err(failed)?;
        let mut lock = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&record).map_err(failed)?;
        lock.lock().map_err(failed)?;
        let text = serde_json::to_vec(&Record { top: top.to_path_buf(), tree: path.clone() }).map_err(|e| e.to_string())?;
        lock.write_all(&text).and_then(|()| lock.sync_all()).map_err(failed)?;
        let tree = Self { top: top.to_path_buf(), path, record, lock };
        #[cfg(not(unix))]
        let dir = std::fs::DirBuilder::new();
        #[cfg(unix)]
        let dir = {
            let mut dir = std::fs::DirBuilder::new();
            std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
            dir
        };
        let made = dir.create(&tree.path).map_err(failed)
            .and_then(|()| exec(top, &["worktree", "add", "--detach", "--", &wsl::shell_path(&tree.path), at]));
        match made {
            Ok(_) => Ok(tree),
            Err(error) => {
                let _ = tree.remove();
                Err(error)
            }
        }
    }

    fn remove(self) -> Result<(), String> {
        discard(&self.top, &self.path, true)?;
        drop(self.lock);
        std::fs::remove_file(&self.record).map_err(|e| format!("Cannot remove {}: {e}", self.record.display()))
    }
}

fn discard(top: &Path, tree: &Path, trusted: bool) -> Result<(), String> {
    let name = tree.file_name().unwrap_or_default().to_string_lossy();
    if !name.starts_with(PREFIX) {
        return Err(format!("{} is not a worktree that Halo made.", tree.display()));
    }
    let gone = || matches!(tree.try_exists(), Ok(false));
    let repo = trusted && !matches!(top.try_exists(), Ok(false));
    let text = wsl::shell_path(tree);
    let forget = || exec(top, &["worktree", "remove", "--force", "--force", "--", &text]);
    let removed = repo && forget().is_ok();
    for wait in [0, 200, 400, 800, 1600] {
        if gone() {
            break;
        }
        std::thread::sleep(Duration::from_millis(wait));
        if wsl::parse(tree).is_some() {
            let _ = crate::git::command("rm", top, &["-rf", "--", &text]);
        } else {
            let _ = std::fs::remove_dir_all(tree);
        }
    }
    if !gone() {
        return Err(format!("The temporary worktree {} is still in use. Close the programs that use it; Halo removes it at the next start.", tree.display()));
    }
    if !trusted && !matches!(top.try_exists(), Ok(false)) {
        return Err(format!("Git may still list the temporary worktree {}. Trust {} and Halo removes the entry at the next start.", tree.display(), top.display()));
    }
    if repo && !removed {
        let _ = forget();
        if exec(top, &["worktree", "list", "--porcelain"])?.contains(&*name) {
            return Err(format!("Git still lists the temporary worktree {}.", tree.display()));
        }
    }
    Ok(())
}

pub fn sweep() {
    sweep_in(&records());
}

fn sweep_in(records: &Path) {
    for path in std::fs::read_dir(records).into_iter().flatten().flatten().map(|e| e.path()) {
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Ok(mut file) = std::fs::OpenOptions::new().read(true).write(true).open(&path) else { continue };
        if file.try_lock().is_err() {
            continue;
        }
        let mut text = String::new();
        let read = file.rewind().and_then(|()| file.read_to_string(&mut text)).is_ok();
        let record = serde_json::from_str::<Record>(&text).ok().filter(|_| read);
        let done = match &record {
            Some(record) => discard(&record.top, &record.tree, trust::trusted(&record.top) || trust::trusted_inside(&record.top)),
            None => Ok(()),
        };
        match done {
            Ok(()) => {
                drop(file);
                let _ = std::fs::remove_file(&path);
                if let Some(record) = record {
                    output::log(CHANNEL, format!("Removed {}, left by an earlier bisect.", record.tree.display()));
                }
            }
            Err(error) => output::log(CHANNEL, error),
        }
    }
}

fn commit_of(top: &Path, name: &str) -> Result<String, String> {
    if name.is_empty() || name.starts_with('-') {
        return Err(format!("\"{name}\" is not a commit."));
    }
    exec(top, &["rev-parse", "--verify", "--quiet", &format!("{name}^{{commit}}")])
        .map(|hash| hash.trim().to_owned())
        .map_err(|_| format!("\"{name}\" is not a commit in this repository."))
}

fn describe(top: &Path, hash: &str) -> Commit {
    let text = exec(top, &["log", "-1", "--format=%s%x00%an%x00%ar", hash]).unwrap_or_default();
    let mut fields = text.trim_end().splitn(3, '\0').map(str::to_owned);
    let mut field = || fields.next().unwrap_or_default();
    Commit { hash: hash.to_owned(), subject: field(), author: field(), ago: field() }
}

fn candidates(top: &Path, state: &State) -> Result<Vec<String>, String> {
    let bad = state.bad.last().map_or("", String::as_str);
    let mut args = vec!["rev-list", "--bisect-all", bad, "--not"];
    args.extend(state.good.iter().map(String::as_str));
    args.push("--");
    let text = exec(top, &args)?;
    Ok(text.lines().filter_map(|line| line.split_whitespace().next()).map(str::to_owned).collect())
}

struct Run<'a> {
    plan: &'a Plan,
    control: &'a Control,
    votes: &'a Receiver<(String, Vote)>,
    send: &'a dyn Fn(&State),
}

impl Run<'_> {
    fn check(&self, state: &mut State, hash: &str) -> Result<Option<Vote>, String> {
        let Plan { top, command, .. } = self.plan;
        exec(&state.tree, &["checkout", "--quiet", "--force", "--detach", hash, "--"])?;
        let commit = describe(top, hash);
        output::log(CHANNEL, format!("Checking {} {}", commit.short(), commit.subject));
        state.current = Some(commit);
        state.stage = if command.is_empty() { Stage::Waiting } else { Stage::Testing };
        if self.control.cancelled() {
            return Ok(None);
        }
        (self.send)(state);
        if command.is_empty() {
            return Ok(self.votes.iter().find(|(voted, _)| voted == hash || self.control.cancelled()).filter(|_| !self.control.cancelled()).map(|(_, vote)| vote));
        }
        let code = test(command, top, &state.tree, self.control)?;
        if self.control.cancelled() {
            return Ok(None);
        }
        let vote = verdict(code)?;
        output::log(CHANNEL, format!("{} is {}", hash.get(..8).unwrap_or(hash), match vote {
            Vote::Good => "good",
            Vote::Bad => "bad",
            Vote::Skip => "skipped",
        }));
        Ok(Some(vote))
    }

    fn hunt(&self, state: &mut State) -> Result<(), String> {
        let Plan { top, command, .. } = self.plan;
        loop {
            if self.control.cancelled() {
                state.stage = Stage::Cancelled;
                return Ok(());
            }
            let all = candidates(top, state)?;
            let bad = state.bad.last().cloned().unwrap_or_default();
            state.left = all.len().saturating_sub(1);
            let next = all.iter().find(|hash| **hash != bad && !state.skipped.contains(hash));
            let Some(next) = next else {
                let ends = [(state.good.len() == 1, state.good[0].clone(), Vote::Good), (state.bad.len() == 1, bad.clone(), Vote::Bad)];
                for (_, hash, expected) in ends.into_iter().filter(|(untested, ..)| *untested && !command.is_empty()) {
                    let Some(vote) = self.check(state, &hash)? else {
                        state.stage = Stage::Cancelled;
                        return Ok(());
                    };
                    if vote != expected {
                        return Err(match expected {
                            Vote::Good => "The test command does not pass on the good commit, so it cannot tell good from bad.",
                            _ => "The test command does not fail on the bad commit, so it cannot tell good from bad.",
                        }.into());
                    }
                }
                state.current = Some(describe(top, &bad));
                state.stage = if all.len() <= 1 { Stage::Found } else { Stage::Unsure };
                state.suspects = all;
                return Ok(());
            };
            match self.check(state, next)? {
                Some(Vote::Good) => state.good.push(next.clone()),
                Some(Vote::Bad) => state.bad.push(next.clone()),
                Some(Vote::Skip) => state.skipped.push(next.clone()),
                None => {
                    state.stage = Stage::Cancelled;
                    return Ok(());
                }
            }
        }
    }

    fn begin(&self, state: &mut State, records: &Path) -> Result<Tree, String> {
        let Plan { top, good, bad, .. } = self.plan;
        if trust::locked(top) {
            return Err("Trust this folder first: a bisect runs commands in it.".into());
        }
        let (good, bad) = (commit_of(top, good)?, commit_of(top, bad)?);
        if good == bad {
            return Err("The good and the bad commit are the same.".into());
        }
        let base = exec(top, &["merge-base", &good, &bad]).unwrap_or_default();
        if base.trim() == bad {
            return Err("The good commit is newer than the bad one. Swap them.".into());
        }
        if base.trim() != good {
            return Err("The good commit is not in the history of the bad one. Pick an older commit.".into());
        }
        (state.good, state.bad) = (vec![good], vec![bad.clone()]);
        (self.send)(state);
        Tree::create(top, records, &bad)
    }

    fn all(&self, records: &Path) -> State {
        let mut state = State::default();
        let tree = match self.begin(&mut state, records) {
            Ok(tree) => tree,
            Err(error) => {
                state.stage = Stage::Failed(error);
                (self.send)(&state);
                return state;
            }
        };
        state.tree = tree.path.clone();
        if let Err(error) = self.hunt(&mut state) {
            state.stage = Stage::Failed(error);
        }
        (self.send)(&state);
        if let Err(error) = tree.remove() {
            ui::notify_warning(error);
        }
        state
    }
}

fn announce(state: &State) {
    let current = state.current.clone().unwrap_or_default();
    match &state.stage {
        Stage::Found => ui::notify_info(format!("Bisect: {} {} is the first bad commit.", current.short(), current.subject)),
        Stage::Unsure => ui::notify_warning(format!("Bisect: skipped commits hide the answer. It is one of {} commits.", state.suspects.len())),
        Stage::Failed(error) => ui::notify_error(format!("Bisect stopped: {error}")),
        _ => {}
    }
}

pub struct Bisect {
    pub top: PathBuf,
    pub command: String,
    pub state: State,
    pub stopping: bool,
    rx: Receiver<State>,
    votes: Sender<(String, Vote)>,
    control: Arc<Control>,
}

impl Bisect {
    pub fn start(plan: Plan, ctx: &egui::Context) -> Self {
        let ((tx, rx), (votes, voted)) = (channel(), channel());
        let control = Arc::<Control>::default();
        let (top, command) = (plan.top.clone(), plan.command.clone());
        let (shared, ctx) = (control.clone(), ctx.clone());
        std::thread::spawn(move || {
            let send = |state: &State| {
                let _ = tx.send(state.clone());
                ctx.request_repaint();
            };
            let state = Run { plan: &plan, control: &shared, votes: &voted, send: &send }.all(&records());
            announce(&state);
            ctx.request_repaint();
        });
        Self { top, command, state: State::default(), stopping: false, rx, votes, control }
    }

    pub fn poll(&mut self) {
        if let Some(state) = self.rx.try_iter().last() {
            self.state = state;
        }
    }

    pub fn vote(&mut self, vote: Vote) {
        if let Some(current) = self.state.current.as_ref().filter(|_| self.state.stage == Stage::Waiting) {
            let _ = self.votes.send((current.hash.clone(), vote));
            self.state.stage = Stage::Preparing;
        }
    }

    pub fn cancel(&mut self) {
        if self.state.running() && !std::mem::replace(&mut self.stopping, true) {
            let (control, votes) = (self.control.clone(), self.votes.clone());
            std::thread::spawn(move || {
                control.cancel();
                let _ = votes.send((String::new(), Vote::Skip));
            });
        }
    }
}

impl Drop for Bisect {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

fn commands() -> PathBuf {
    crate::settings::dir().join("bisect-commands.json")
}

fn saved_commands() -> BTreeMap<String, String> {
    std::fs::read_to_string(commands()).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

pub fn last_command(top: &Path) -> String {
    saved_commands().remove(&*top.to_string_lossy()).unwrap_or_default()
}

pub fn remember_command(top: &Path, command: &str) {
    let mut all = saved_commands();
    if all.insert(top.to_string_lossy().into_owned(), command.to_owned()).as_deref() != Some(command) {
        crate::settings::write(&commands(), &all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Repo {
        base: PathBuf,
        dir: PathBuf,
        records: PathBuf,
        commits: Vec<String>,
    }

    impl Repo {
        fn new(name: &str, values: &[&str]) -> Self {
            let base = std::env::temp_dir().join(format!("halo-bisecting-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            let (dir, records) = (base.join("repo with space"), base.join("records"));
            std::fs::create_dir_all(&dir).unwrap();
            for args in [["init", "-q", "-b", "trunk"].as_slice(), &["config", "user.email", "t@example.com"], &["config", "user.name", "t"], &["config", "core.autocrlf", "false"]] {
                exec(&dir, args).unwrap();
            }
            let commits = values.iter().enumerate().map(|(n, value)| {
                std::fs::write(dir.join("value.txt"), value).unwrap();
                std::fs::write(dir.join("n.txt"), n.to_string()).unwrap();
                exec(&dir, &["add", "."]).unwrap();
                exec(&dir, &["commit", "-qm", &format!("commit {n}")]).unwrap();
                exec(&dir, &["rev-parse", "HEAD"]).unwrap().trim().to_owned()
            }).collect();
            Self { base, dir, records, commits }
        }

        fn plan(&self, good: usize, bad: usize, command: &str) -> Plan {
            Plan { top: self.dir.clone(), good: self.commits[good].clone(), bad: self.commits[bad].clone(), command: command.to_owned() }
        }

        fn run(&self, plan: &Plan, control: &Control, votes: &Receiver<(String, Vote)>, send: &dyn Fn(&State)) -> State {
            Run { plan, control, votes, send }.all(&self.records)
        }

        fn auto(&self, good: usize, bad: usize, command: &str) -> State {
            self.run(&self.plan(good, bad, command), &Control::default(), &channel().1, &|_| {})
        }

        fn clean(&self, state: &State) {
            assert!(!state.tree.exists());
            assert_eq!(exec(&self.dir, &["worktree", "list", "--porcelain"]).unwrap().matches("worktree ").count(), 1);
            assert_eq!(std::fs::read_dir(&self.records).map_or(0, Iterator::count), 0);
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn by_value() -> &'static str {
        if cfg!(windows) {
            "findstr skip value.txt >nul && exit 125 || findstr bad value.txt >nul && exit 1 || exit 0"
        } else {
            "grep -q skip value.txt && exit 125; ! grep -q bad value.txt"
        }
    }

    #[test]
    fn finds_the_first_bad_commit_and_leaves_the_checkout_alone() {
        let repo = Repo::new("find", &["ok", "ok", "ok", "ok", "ok", "bad", "bad", "bad", "bad"]);
        std::fs::write(repo.dir.join("value.txt"), "unsaved work").unwrap();
        std::fs::write(repo.dir.join("new.txt"), "untracked").unwrap();
        let before = exec(&repo.dir, &["status", "--porcelain", "--branch"]).unwrap();
        let state = repo.auto(0, 8, by_value());
        assert_eq!(state.stage, Stage::Found, "{state:?}");
        assert_eq!(state.current.as_ref().unwrap().subject, "commit 5");
        assert_eq!(state.mark(&repo.commits[5]), Some(Mark::Culprit));
        assert_eq!(state.mark(&repo.commits[0]), Some(Mark::Good));
        assert_eq!(state.mark(&repo.commits[8]), Some(Mark::Bad));
        assert_eq!(exec(&repo.dir, &["status", "--porcelain", "--branch"]).unwrap(), before);
        assert_eq!(std::fs::read_to_string(repo.dir.join("value.txt")).unwrap(), "unsaved work");
        assert_eq!(exec(&repo.dir, &["for-each-ref", "refs/bisect"]).unwrap(), "");
        repo.clean(&state);
    }

    #[test]
    fn code_125_skips_and_names_the_suspects_when_skips_hide_the_answer() {
        let repo = Repo::new("skip", &["ok", "ok", "skip", "ok", "bad", "bad"]);
        let state = repo.auto(0, 5, by_value());
        assert_eq!((state.stage.clone(), state.current.as_ref().unwrap().subject.as_str()), (Stage::Found, "commit 4"));
        repo.clean(&state);

        let repo = Repo::new("hidden", &["ok", "skip", "skip", "bad", "bad"]);
        let state = repo.auto(0, 4, by_value());
        assert_eq!(state.stage, Stage::Unsure);
        assert_eq!(state.suspects.len(), 3);
        assert_eq!(state.mark(&repo.commits[2]), Some(Mark::Suspect));
        assert_eq!(state.mark(&repo.commits[4]), Some(Mark::Bad));
        repo.clean(&state);
    }

    #[test]
    fn refuses_wrong_ends_and_a_command_that_cannot_tell() {
        let repo = Repo::new("wrong", &["ok", "ok", "bad", "bad"]);
        let failed = |state: State, text: &str| assert!(matches!(&state.stage, Stage::Failed(e) if e.contains(text)), "{:?}", state.stage);
        failed(repo.auto(3, 0, "exit 0"), "Swap");
        failed(repo.auto(1, 1, "exit 0"), "same");
        failed(repo.auto(0, 3, "exit 1"), "does not pass on the good");
        failed(repo.auto(0, 3, "exit 0"), "does not fail on the bad");
        failed(repo.auto(0, 3, "exit 200"), "200");
        let odd = Plan { good: "--output=x".into(), ..repo.plan(0, 3, "") };
        failed(repo.run(&odd, &Control::default(), &channel().1, &|_| {}), "not a commit");
        exec(&repo.dir, &["switch", "-q", "--orphan", "other"]).unwrap();
        exec(&repo.dir, &["commit", "-q", "--allow-empty", "-m", "other"]).unwrap();
        let apart = Plan { good: "other".into(), ..repo.plan(0, 3, "") };
        failed(repo.run(&apart, &Control::default(), &channel().1, &|_| {}), "not in the history");
        assert_eq!(std::fs::read_dir(&repo.records).unwrap().count(), 0);
    }

    #[test]
    fn a_command_missing_in_some_commits_stops_the_bisect() {
        let mut repo = Repo::new("missing", &["ok"]);
        let script = repo.dir.join("check.cmd");
        for n in 1..8 {
            if n == 3 || n == 4 {
                let _ = std::fs::remove_file(&script);
            } else {
                std::fs::write(&script, if cfg!(windows) { "@findstr bad value.txt >nul && exit /b 1\r\n@exit /b 0\r\n" } else { "! grep -q bad value.txt\n" }).unwrap();
            }
            std::fs::write(repo.dir.join("value.txt"), if n < 6 { "ok" } else { "bad" }).unwrap();
            std::fs::write(repo.dir.join("n.txt"), n.to_string()).unwrap();
            exec(&repo.dir, &["add", "--chmod=+x", "."]).unwrap();
            exec(&repo.dir, &["commit", "-qm", &format!("commit {n}")]).unwrap();
            repo.commits.push(exec(&repo.dir, &["rev-parse", "HEAD"]).unwrap().trim().to_owned());
        }
        let command = if cfg!(windows) { ".\\check.cmd" } else { "./check.cmd" };
        let stopped = |state: &State| matches!(&state.stage, Stage::Failed(e) if e.contains("could not be started"));
        for errors in ["", " 2>&1", " > log.txt 2>&1"] {
            let state = repo.auto(1, 7, &format!("{command}{errors}"));
            assert!(stopped(&state), "{errors}: {:?}", state.stage);
        }
        let state = repo.auto(1, 7, if cfg!(windows) { "cd . && .\\check.cmd 2>&1" } else { "cd . && ./check.cmd 2>&1" });
        assert!(stopped(&state), "{:?}", state.stage);
        let state = repo.auto(5, 7, command);
        assert_eq!((state.stage.clone(), state.current.as_ref().unwrap().subject.as_str()), (Stage::Found, "commit 6"));
        let state = repo.auto(5, 7, if cfg!(windows) { "tools\\check.cmd" } else { "tools/check.cmd" });
        assert!(stopped(&state), "{:?}", state.stage);
        repo.clean(&state);
    }

    #[cfg(windows)]
    #[test]
    fn only_a_program_that_is_nowhere_counts_as_absent() {
        let dir = std::env::temp_dir().join(format!("halo-bisect-absent-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("my tools")).unwrap();
        std::fs::write(dir.join("my tools").join("check.cmd"), "").unwrap();
        for command in ["", "exit 1", "echo.x", "cd..", "@if exist a b", "(findstr x y)", "cmd /c x", "%TOOL% x", "2>nul .\\check.cmd", ".\\\"my tools\"\\check.cmd x", "\"my tools\\check.cmd\" x", "call \"my tools\\check\"", "\"my tools\"\\check.cmd x"] {
            assert_eq!(absent(command, &dir), None, "{command}");
        }
        for (command, program) in [(".\\check.cmd > log.txt 2>&1", ".\\check.cmd"), ("call no-such-tool x", "no-such-tool"), ("start.cmd>log.txt", "start.cmd"), ("\"my tools\\no.cmd\" x", "my tools\\no.cmd"), ("\"no.cmd\">log.txt", "no.cmd")] {
            assert_eq!(absent(command, &dir).as_deref(), Some(program), "{command}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn marks_by_hand_find_the_commit_too() {
        let repo = Repo::new("hand", &["ok", "ok", "ok", "bad", "bad", "bad"]);
        let (votes, voted) = channel();
        let seen = RefCell::new(0);
        let state = repo.run(&repo.plan(0, 5, ""), &Control::default(), &voted, &|state| {
            if state.stage == Stage::Waiting {
                *seen.borrow_mut() += 1;
                let hash = state.current.as_ref().unwrap().hash.clone();
                assert_eq!(state.mark(&hash), Some(Mark::Current));
                let bad = std::fs::read_to_string(state.tree.join("value.txt")).unwrap() == "bad";
                votes.send(("stale".into(), Vote::Skip)).unwrap();
                votes.send((hash, if bad { Vote::Bad } else { Vote::Good })).unwrap();
            }
        });
        assert_eq!((state.stage.clone(), state.current.as_ref().unwrap().subject.as_str()), (Stage::Found, "commit 3"));
        assert!((2..=3).contains(&*seen.borrow()));
        repo.clean(&state);
    }

    #[test]
    fn cancel_stops_the_command_with_its_children_and_cleans_up() {
        let repo = Repo::new("cancel", &["ok", "ok", "bad"]);
        let beat = repo.base.join("beat.txt");
        let command = if cfg!(windows) {
            format!("cmd /d /c \"for /l %i in (1,1,600) do @(echo x>>\"{}\" & ping -n 2 127.0.0.1 >nul)\"", beat.display())
        } else {
            format!("sh -c 'while true; do echo x >> \"{}\"; sleep 0.2; done'", beat.display())
        };
        let control = Control::default();
        let state = std::thread::scope(|s| {
            s.spawn(|| {
                let limit = std::time::Instant::now() + Duration::from_secs(30);
                while !beat.exists() && std::time::Instant::now() < limit {
                    std::thread::sleep(Duration::from_millis(20));
                }
                control.cancel();
            });
            repo.run(&repo.plan(0, 2, &command), &control, &channel().1, &|_| {})
        });
        assert_eq!(state.stage, Stage::Cancelled);
        let size = std::fs::metadata(&beat).unwrap().len();
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(std::fs::metadata(&beat).unwrap().len(), size);
        repo.clean(&state);
    }

    #[test]
    fn a_leftover_worktree_is_removed_at_the_next_start_but_not_one_in_use() {
        let repo = Repo::new("sweep", &["ok", "bad"]);
        let tree = Tree::create(&repo.dir, &repo.records, &repo.commits[1]).unwrap();
        let state = State { tree: tree.path.clone(), ..State::default() };
        std::fs::write(tree.path.join("build.log"), "output").unwrap();
        sweep_in(&repo.records);
        assert!(tree.path.exists());
        drop(tree);
        assert!(discard(&repo.dir, &state.tree, false).is_err());
        assert!(!state.tree.exists());
        assert_eq!(exec(&repo.dir, &["worktree", "list", "--porcelain"]).unwrap().matches("worktree ").count(), 2);
        std::fs::write(repo.records.join("broken.json"), "{").unwrap();
        sweep_in(&repo.records);
        repo.clean(&state);
        assert!(discard(&repo.dir, &repo.dir, true).is_err() && repo.dir.exists());
    }

    #[test]
    fn exit_codes_vote_as_git_does() {
        assert_eq!([0, 1, 124, 125].map(|c| verdict(Some(c)).unwrap()), [Vote::Good, Vote::Bad, Vote::Bad, Vote::Skip]);
        assert!([Some(126), Some(127), Some(128), Some(-1), None].into_iter().all(|c| verdict(c).is_err()));
        assert_eq!([0, 1, 2, 7, 8].map(|left| State { left, ..State::default() }.steps()), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn the_last_command_is_kept_per_repository() {
        let (a, b) = (Path::new("bisect-a"), Path::new("bisect-b"));
        remember_command(a, "cargo test");
        remember_command(b, "make");
        assert_eq!((last_command(a), last_command(b), last_command(Path::new("bisect-c"))), ("cargo test".into(), "make".into(), String::new()));
    }
}
