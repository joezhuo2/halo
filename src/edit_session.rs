use crate::secrets;
use crate::sync::SESSION_PREFIX;
use crate::theme::Theme;
use crate::ui;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

const LIMIT: usize = 900_000;
const FILE_LIMIT: u64 = 200_000;
const LISTED: usize = 5;
const VERSION: u32 = 1;

pub trait Gist {
    fn get(&self, name: &str) -> Result<Option<String>, String>;
    fn put(&self, name: &str, text: &str) -> Result<(), String>;
}

struct Remote(PathBuf);

impl Gist for Remote {
    fn get(&self, name: &str) -> Result<Option<String>, String> {
        crate::sync::read_file(&self.0, name)
    }

    fn put(&self, name: &str, text: &str) -> Result<(), String> {
        crate::sync::write_file(&self.0, name, text)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Untracked {
    path: String,
    content: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    version: u32,
    repo: String,
    branch: String,
    head: String,
    machine: String,
    time: u64,
    patch: String,
    untracked: Vec<Untracked>,
}

impl Session {
    fn files(&self) -> usize {
        self.patch.lines().filter(|l| l.starts_with("diff --git ")).count() + self.untracked.len()
    }
}

struct Patch(PathBuf, String);

impl Patch {
    fn new(dir: &Path, text: &str) -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("halo-edit-session-{}-{}.patch", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let arg = format!("{}/{name}", crate::git::exec(dir, &["rev-parse", "--absolute-git-dir"])?.trim());
        let path = crate::wsl::local(dir, &arg);
        std::fs::write(&path, text).map_err(|e| format!("Could not write a temporary patch: {e}"))?;
        Ok(Self(path, arg))
    }

    fn arg(&self) -> String {
        self.1.clone()
    }
}

impl Drop for Patch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[derive(Default)]
struct Written {
    saved: Vec<(PathBuf, Option<Vec<u8>>)>,
    dirs: Vec<PathBuf>,
}

impl Written {
    fn undo(self) {
        for (path, before) in self.saved.iter().rev() {
            let _ = match before {
                Some(bytes) => std::fs::write(path, bytes),
                None => std::fs::remove_file(path),
            };
        }
        for dir in &self.dirs {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn normalise(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let scheme = url.contains("://");
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = match rest.split_once('@') {
        Some((user, rest)) if !user.contains('/') => rest,
        _ => rest,
    };
    let (host, path) = rest.split_once(['/', ':']).unwrap_or((rest, ""));
    let path = match path.split_once('/') {
        Some((port, rest)) if scheme && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => rest,
        _ => path,
    };
    format!("{host}/{}", path.trim_matches('/')).to_lowercase()
}

fn identify(dir: &Path) -> (String, String) {
    let url = crate::git::exec(dir, &["config", "--get", "remote.origin.url"]).ok().map(|u| u.trim().to_owned()).filter(|u| !u.is_empty());
    let key = match url {
        Some(url) => normalise(&url),
        None => format!("local/{}", dir.file_name().map_or_else(|| "folder".into(), |n| n.to_string_lossy().to_lowercase())),
    };
    let slug: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '-' }).collect();
    (format!("{SESSION_PREFIX}{slug}.json"), key)
}

fn safe(path: &str) -> bool {
    !path.contains(['\0', '\\', ':']) && path.split('/').all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}

fn through_link(dir: &Path, path: &str) -> bool {
    let mut at = dir.to_path_buf();
    path.split('/').any(|part| {
        at.push(part);
        std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_symlink())
    })
}

fn machine() -> String {
    ["COMPUTERNAME", "HOSTNAME"].iter().find_map(|name| std::env::var(name).ok()).or_else(|| std::fs::read_to_string("/etc/hostname").ok()).map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| "an unknown machine".into())
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn when(time: u64) -> String {
    let z = (time / 86_400) as i64 + 719_468;
    let (era, day_of_era) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let seconds = time % 86_400;
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02} UTC", seconds / 3600, seconds % 3600 / 60)
}

fn has_secret(path: &Path, text: &str) -> bool {
    let Some(kind) = secrets::kind(path) else { return false };
    let mut inside = false;
    text.lines().any(|line| {
        let found = !secrets::ranges(kind, line, inside).is_empty();
        inside = secrets::after(Some(kind), line, inside);
        found
    })
}

fn listed(skipped: &[String]) -> String {
    if skipped.is_empty() {
        return String::new();
    }
    let more = skipped.len().saturating_sub(LISTED);
    format!(" Skipped: {}{}.", skipped[..skipped.len() - more].join(", "), if more > 0 { format!(" and {more} more") } else { String::new() })
}

fn short(hash: &str) -> &str {
    &hash[..hash.len().min(8)]
}

pub fn store(dir: &Path, gist: &dyn Gist) -> Result<String, String> {
    let git = |args: &[&str]| crate::git::exec(dir, args).map(|text| text.trim().to_owned());
    let head = git(&["rev-parse", "HEAD"]).map_err(|_| "This folder is not a Git repository with at least one commit.".to_owned())?;
    let branch = git(&["rev-parse", "--abbrev-ref", "HEAD"])?;
    let (name, repo) = identify(dir);
    let patch = crate::git::exec(dir, &["-c", "core.quotepath=false", "diff", "HEAD", "--binary", "--no-color", "--no-ext-diff", "--src-prefix=a/", "--dst-prefix=b/"])?;
    if patch.contains('\u{FFFD}') {
        return Err("A changed file is not valid UTF-8 text, which a gist cannot hold. Nothing was stored.".into());
    }
    let mut skipped = vec![];
    let mut untracked = vec![];
    for path in crate::git::exec(dir, &["ls-files", "--others", "--exclude-standard", "-z"])?.split('\0').filter(|p| !p.is_empty()) {
        let target = dir.join(path);
        let meta = std::fs::symlink_metadata(&target);
        let reason = match &meta {
            _ if !safe(path) => Some("unsafe name"),
            Ok(m) if !m.is_file() => Some("not a regular file"),
            Ok(m) if m.len() > FILE_LIMIT => Some("large"),
            Err(_) => Some("unreadable"),
            Ok(_) => None,
        };
        if let Some(reason) = reason {
            skipped.push(format!("{path} ({reason})"));
            continue;
        }
        match std::fs::read(&target).map(String::from_utf8) {
            Ok(Ok(content)) if !content.contains('\0') => match has_secret(Path::new(path), &content) {
                true => skipped.push(format!("{path} (secrets)")),
                false => untracked.push(Untracked { path: path.to_owned(), content }),
            },
            Ok(_) => skipped.push(format!("{path} (binary)")),
            Err(e) => skipped.push(format!("{path} ({e})")),
        }
    }
    let session = Session { version: VERSION, repo: repo.clone(), branch, head, machine: machine(), time: now(), patch, untracked };
    if session.files() == 0 {
        return Err(format!("There are no working changes to store.{}", listed(&skipped)));
    }
    let text = serde_json::to_string(&session).map_err(|e| e.to_string())?;
    if text.len() > LIMIT {
        return Err(format!("The working changes come to {} KB, over the {} KB a gist reads back safely. Nothing was stored; commit part of them first.", text.len() / 1000, LIMIT / 1000));
    }
    gist.put(&name, &text)?;
    Ok(format!("Stored {} changed files ({} untracked) for {repo}.{}", session.files(), session.untracked.len(), listed(&skipped)))
}

fn patch_paths(dir: &Path, session: &Session, patch: &Patch) -> Result<Vec<String>, String> {
    let out = crate::git::exec(dir, &["apply", "--numstat", "-z", &patch.arg()])?;
    let mut parts = out.split('\0');
    let mut paths = vec![];
    while let Some(entry) = parts.next().filter(|e| !e.is_empty()) {
        match entry.splitn(3, '\t').nth(2) {
            Some("") => paths.extend(parts.by_ref().take(2).map(str::to_owned)),
            Some(path) => paths.push(path.to_owned()),
            None => return Err("The stored patch is damaged.".into()),
        }
    }
    let headers = ["rename from ", "rename to ", "copy from ", "copy to "];
    paths.extend(session.patch.lines().filter_map(|line| headers.iter().find_map(|h| line.strip_prefix(h))).map(str::to_owned));
    Ok(paths)
}

fn inspect(dir: &Path, session: &Session) -> Result<(Vec<String>, Option<bool>), String> {
    let rejected = |path: &str| format!("The stored session names a path outside the repository ({path}), so it was rejected.");
    if session.version != VERSION {
        return Err("This session was stored by a different version of Halo.".into());
    }
    if let Some(file) = session.untracked.iter().find(|f| !safe(&f.path) || through_link(dir, &f.path)) {
        return Err(rejected(&file.path));
    }
    let mut mode = None;
    if !session.patch.is_empty() {
        let patch = Patch::new(dir, &session.patch)?;
        if let Some(path) = patch_paths(dir, session, &patch)?.iter().find(|p| !safe(p)) {
            return Err(rejected(path));
        }
        let file = patch.arg();
        mode = Some(match crate::git::exec(dir, &["apply", "--3way", "--check", &file]) {
            Ok(_) => true,
            Err(_) => crate::git::exec(dir, &["apply", "--check", &file]).map(|_| false).map_err(|e| format!("The changes do not apply here, nothing was changed: {e}"))?,
        });
    }
    let overwrites = session.untracked.iter().filter(|f| std::fs::read(dir.join(&f.path)).is_ok_and(|now| now != f.content.as_bytes())).map(|f| f.path.clone()).collect();
    Ok((overwrites, mode))
}

pub fn prepare(dir: &Path, gist: &dyn Gist) -> Result<Option<(Session, String)>, String> {
    let (name, repo) = identify(dir);
    let Some(text) = gist.get(&name)? else { return Ok(None) };
    let session: Session = serde_json::from_str(&text).map_err(|e| format!("The stored session is damaged: {e}"))?;
    if session.repo != repo {
        return Err("The stored session belongs to a different repository.".into());
    }
    let (overwrites, _) = inspect(dir, &session)?;
    let mut text = format!("Resume the changes {} stored on {} (branch {}, {} files, {} untracked)?", session.machine, when(session.time), session.branch, session.files(), session.untracked.len());
    let head = crate::git::exec(dir, &["rev-parse", "HEAD"]).map(|h| h.trim().to_owned()).unwrap_or_default();
    if head != session.head {
        text += &format!("\nThis repository is at commit {}, the session was stored at {}.", short(&head), short(&session.head));
    }
    if !crate::git::exec(dir, &["status", "--porcelain"])?.trim().is_empty() {
        text += "\nThe working tree has uncommitted changes.";
    }
    if !overwrites.is_empty() {
        text += &format!("\nThese untracked files will be overwritten: {}.", overwrites.join(", "));
    }
    Ok(Some((session, text)))
}

fn write_one(dir: &Path, file: &Untracked, done: &mut Written) -> std::io::Result<()> {
    let target = dir.join(&file.path);
    let before = std::fs::read(&target).ok();
    if before.as_deref() == Some(file.content.as_bytes()) {
        return Ok(());
    }
    done.saved.push((target.clone(), before));
    if let Some(parent) = target.parent() {
        if let Some(first) = parent.ancestors().take_while(|p| !p.exists()).last() {
            done.dirs.push(first.to_path_buf());
        }
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&target, &file.content)
}

pub fn apply(dir: &Path, session: &Session) -> Result<String, String> {
    let (_, mode) = inspect(dir, session)?;
    let mut done = Written::default();
    for file in &session.untracked {
        if let Err(e) = write_one(dir, file, &mut done) {
            done.undo();
            return Err(format!("{}: {e}", file.path));
        }
    }
    if let Some(three_way) = mode {
        let patch = Patch::new(dir, &session.patch)?;
        let file = patch.arg();
        let args: &[&str] = if three_way { &["apply", "--3way", &file] } else { &["apply", &file] };
        let unmerged = || crate::git::exec(dir, &["-c", "core.quotepath=off", "diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
        let before = unmerged();
        if let Err(e) = crate::git::exec(dir, args) {
            let after = unmerged();
            let conflicts: Vec<&str> = after.lines().filter(|f| !before.lines().any(|b| b == *f)).collect();
            if !conflicts.is_empty() {
                return Err(format!("resumed {} files from {}, but these have conflicts to resolve: {}", session.files(), session.machine, conflicts.join(", ")));
            }
            done.undo();
            return Err(e);
        }
    }
    Ok(format!("Resumed {} files from {}.", session.files(), session.machine))
}

enum Done {
    Say(Result<String, String>),
    Ask(PathBuf, Session, String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Store,
    Resume,
}

#[derive(Default)]
pub struct EditSessions {
    rx: Option<Receiver<Done>>,
    ask: Option<(PathBuf, Session, String)>,
}

impl EditSessions {
    pub fn start(&mut self, job: Job, dir: PathBuf, ctx: &egui::Context) {
        if self.rx.is_some() {
            return ui::notify_info("Edit Sessions is already running.");
        }
        self.ask = None;
        self.spawn(ctx, move || {
            let gist = Remote(crate::settings::dir());
            match job {
                Job::Store => Done::Say(store(&dir, &gist)),
                Job::Resume => match prepare(&dir, &gist) {
                    Ok(Some((session, text))) => Done::Ask(dir, session, text),
                    Ok(None) => Done::Say(Ok("There is nothing to resume: no edit session is stored for this repository.".into())),
                    Err(e) => Done::Say(Err(e)),
                },
            }
        });
    }

    fn spawn(&mut self, ctx: &egui::Context, work: impl FnOnce() -> Done + Send + 'static) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    pub fn ui(&mut self, ctx: &egui::Context, theme: &Theme) {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(done) => {
                    self.rx = None;
                    match done {
                        Done::Say(Ok(message)) => ui::notify_info(message),
                        Done::Say(Err(error)) => ui::notify(format!("Edit Sessions: {error}")),
                        Done::Ask(dir, session, text) => self.ask = Some((dir, session, text)),
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.rx = None;
                    ui::notify("Edit Sessions stopped unexpectedly.");
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        let Some((_, _, text)) = &self.ask else { return };
        let (mut resume, mut cancel) = (false, false);
        let modal = ui::modal(ctx, "edit_session_resume", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(460.0);
            ui.heading("Resume Latest Changes");
            ui.add_space(6.0);
            ui.label(egui::RichText::new(text.as_str()).color(theme.text_dim));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                resume = keys.primary(ui, "Resume Changes", true);
                cancel = ui.button("Cancel").clicked();
            });
        });
        if resume {
            if let Some((dir, session, _)) = self.ask.take() {
                self.spawn(ctx, move || Done::Say(apply(&dir, &session)));
            }
        } else if cancel || modal.should_close() {
            self.ask = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Memory(RefCell<HashMap<String, String>>);

    impl Gist for Memory {
        fn get(&self, name: &str) -> Result<Option<String>, String> {
            Ok(self.0.borrow().get(name).cloned())
        }

        fn put(&self, name: &str, text: &str) -> Result<(), String> {
            self.0.borrow_mut().insert(name.to_owned(), text.to_owned());
            Ok(())
        }
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        crate::git::exec(dir, args).unwrap_or_else(|e| panic!("git {args:?}: {e}"))
    }

    fn setup(dir: &Path) {
        git(dir, &["config", "user.email", "t@example.com"]);
        git(dir, &["config", "user.name", "t"]);
        git(dir, &["config", "core.autocrlf", "false"]);
    }

    fn pair(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("halo-edit-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        git(&a, &["init", "-q", "-b", "main"]);
        setup(&a);
        for (file, text) in [("f.txt", "one\ntwo\nthree\n"), ("gone.txt", "bye\n"), ("old.txt", "renamed\ncontent\nhere\n"), ("keep.txt", "keep\n")] {
            std::fs::write(a.join(file), text).unwrap();
        }
        std::fs::write(a.join("b.bin"), (0..=255u8).collect::<Vec<_>>()).unwrap();
        git(&a, &["add", "."]);
        git(&a, &["commit", "-q", "-m", "init"]);
        git(&a, &["remote", "add", "origin", "https://github.com/Owner/Repo.git"]);
        git(&root, &["clone", "-q", "-c", "core.autocrlf=false", a.to_str().unwrap(), "b"]);
        setup(&b);
        git(&b, &["remote", "set-url", "origin", "git@github.com:owner/repo"]);
        (root, a, b)
    }

    fn change(a: &Path) {
        std::fs::write(a.join("f.txt"), "one\nTWO\nthree\n").unwrap();
        std::fs::write(a.join("new.txt"), "added\n").unwrap();
        git(a, &["add", "new.txt"]);
        std::fs::remove_file(a.join("gone.txt")).unwrap();
        git(a, &["mv", "old.txt", "renamed.txt"]);
        std::fs::write(a.join("b.bin"), (0..=255u8).rev().collect::<Vec<_>>()).unwrap();
        std::fs::write(a.join("u.txt"), "untracked\n").unwrap();
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::write(a.join("sub/deep.txt"), "deep\n").unwrap();
    }

    fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut all = vec![];
        let mut stack = vec![dir.to_path_buf()];
        while let Some(at) = stack.pop() {
            for entry in std::fs::read_dir(&at).unwrap().flatten() {
                let path = entry.path();
                match path.is_dir() {
                    true if entry.file_name() != ".git" => stack.push(path),
                    true => {}
                    false => all.push((path.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read(&path).unwrap())),
                }
            }
        }
        all.sort();
        all
    }

    #[test]
    fn stores_and_resumes_every_kind_of_change() {
        let (root, a, b) = pair("roundtrip");
        change(&a);
        std::fs::write(a.join("x.bin"), [0u8, 1, 2]).unwrap();
        std::fs::write(a.join("big.txt"), "x".repeat(250_000)).unwrap();
        std::fs::write(a.join(".env"), "API_KEY=abcdef0123456789secret\n").unwrap();
        let gist = Memory::default();
        let message = store(&a, &gist).unwrap();
        assert!(message.contains("x.bin (binary)") && message.contains("big.txt (large)") && message.contains(".env (secrets)"), "{message}");
        assert_eq!(gist.0.borrow().keys().collect::<Vec<_>>(), ["edit-session-github.com-owner-repo.json"]);
        let (session, text) = prepare(&b, &gist).unwrap().unwrap();
        assert!(text.contains("branch main") && !text.contains("uncommitted") && !text.contains("overwritten"), "{text}");
        apply(&b, &session).unwrap();
        for skipped in ["x.bin", "big.txt", ".env"] {
            std::fs::remove_file(a.join(skipped)).unwrap();
        }
        assert_eq!(files(&a), files(&b));
        assert!(!b.join("gone.txt").exists() && !b.join("old.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn resumes_onto_another_head_and_names_overwrites() {
        let (root, a, b) = pair("head");
        change(&a);
        let gist = Memory::default();
        store(&a, &gist).unwrap();
        std::fs::write(b.join("other.txt"), "other\n").unwrap();
        git(&b, &["add", "other.txt"]);
        git(&b, &["commit", "-q", "-m", "other"]);
        std::fs::write(b.join("u.txt"), "different\n").unwrap();
        let (session, text) = prepare(&b, &gist).unwrap().unwrap();
        assert!(text.contains("is at commit") && text.contains("uncommitted") && text.contains("overwritten: u.txt"), "{text}");
        apply(&b, &session).unwrap();
        assert_eq!(std::fs::read_to_string(b.join("f.txt")).unwrap(), "one\nTWO\nthree\n");
        assert_eq!(std::fs::read_to_string(b.join("u.txt")).unwrap(), "untracked\n");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_merge_conflict_keeps_what_was_resumed() {
        let (root, a, b) = pair("markers");
        change(&a);
        let gist = Memory::default();
        store(&a, &gist).unwrap();
        std::fs::write(b.join("f.txt"), "one\nTHEIRS\nthree\n").unwrap();
        git(&b, &["commit", "-q", "-am", "theirs"]);
        let (session, _) = prepare(&b, &gist).unwrap().unwrap();
        let error = apply(&b, &session).unwrap_err();
        assert!(error.ends_with("conflicts to resolve: f.txt"), "{error}");
        assert_eq!(std::fs::read_to_string(b.join("u.txt")).unwrap(), "untracked\n");
        assert!(std::fs::read_to_string(b.join("f.txt")).unwrap().contains("<<<<<<<"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_a_conflicting_tree_and_changes_nothing() {
        let (root, a, b) = pair("conflict");
        change(&a);
        let gist = Memory::default();
        store(&a, &gist).unwrap();
        std::fs::write(b.join("f.txt"), "one\nLOCAL\nthree\n").unwrap();
        let before = files(&b);
        let status = git(&b, &["status", "--porcelain"]);
        let error = prepare(&b, &gist).unwrap_err();
        assert!(error.contains("nothing was changed"), "{error}");
        assert_eq!((files(&b), git(&b, &["status", "--porcelain"])), (before, status));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_sessions_with_unsafe_paths() {
        let (root, _, b) = pair("hostile");
        let gist = Memory::default();
        let (name, repo) = identify(&b);
        let session = |patch: &str, path: &str| Session { version: VERSION, repo: repo.clone(), branch: "main".into(), head: "0".into(), machine: "m".into(), time: 0, patch: patch.into(), untracked: vec![Untracked { path: path.into(), content: "x".into() }] };
        let escape = "diff --git a/../evil.txt b/../evil.txt\nnew file mode 100644\n--- /dev/null\n+++ b/../evil.txt\n@@ -0,0 +1 @@\n+x\n";
        let rename = "diff --git a/keep.txt b/z.txt\nsimilarity index 100%\nrename from keep.txt\nrename to ../z.txt\n";
        for hostile in [session("", "../evil.txt"), session("", "/tmp/evil.txt"), session("", "C:/evil.txt"), session("", "a/../../evil.txt"), session("", ".git/hooks/pre-commit"), session(escape, "ok.txt"), session(rename, "ok.txt")] {
            gist.put(&name, &serde_json::to_string(&hostile).unwrap()).unwrap();
            assert!(prepare(&b, &gist).is_err(), "{hostile:?}");
            assert!(apply(&b, &hostile).is_err());
        }
        assert!(!root.join("evil.txt").exists() && !b.join("ok.txt").exists() && !b.join("z.txt").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn says_so_when_nothing_is_stored_and_refuses_oversize_sessions() {
        let (root, a, b) = pair("limit");
        let gist = Memory::default();
        assert!(prepare(&b, &gist).unwrap().is_none());
        assert!(store(&a, &gist).unwrap_err().contains("no working changes"));
        for n in 0..6 {
            std::fs::write(a.join(format!("part{n}.txt")), "y".repeat(190_000)).unwrap();
        }
        let error = store(&a, &gist).unwrap_err();
        assert!(error.contains("over the 900 KB") && gist.0.borrow().is_empty(), "{error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn normalises_remote_urls() {
        let same = ["https://github.com/Owner/Repo.git", "https://github.com/owner/repo", "git@github.com:owner/repo.git", "ssh://git@github.com/owner/repo.git", "ssh://git@github.com:22/owner/repo/", "https://me:token@GitHub.com/owner/repo.git/"];
        for url in same {
            assert_eq!(normalise(url), "github.com/owner/repo", "{url}");
        }
        assert_ne!(normalise("https://github.com/owner/other"), normalise(same[0]));
        assert_eq!(when(0), "1970-01-01 00:00 UTC");
        assert_eq!(when(1_800_000_000), "2027-01-15 08:00 UTC");
    }
}
