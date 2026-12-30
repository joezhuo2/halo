use crate::command::Command;
use crate::explorer::{file_icon, state_color};
use crate::git::{Change, FileState};
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::{self, Align2, CornerRadius, FontId, Id, Rect, ScrollArea, Sense, Stroke, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

const BASE: &str = "halo-agent-base";
const CURRENT: &str = "halo-agent-current";
const POLL: Duration = Duration::from_secs(2);
const LARGEST: u64 = 5 << 20;
const MOST_LINES: usize = 2000;
const BLOB: &str = "halo-agent-blob";
const NOTE: f32 = 26.0;
const HEADER: f32 = ui::SECTION;
const ROW: f32 = 22.0;
const MIN_LIST: f32 = HEADER + ROW + 4.0;
const NOT_GIT: &str = "Reviewing agent changes needs a Git folder.";
const ALL: [(&str, &str); 3] =
    [(icons::ARROW_CLOCKWISE, "Refresh"), (icons::CHECK, "Keep All"), (icons::ARROW_COUNTER_CLOCKWISE, "Undo All")];
const ONE: [(&str, &str); 2] = [(icons::CHECK, "Keep"), (icons::ARROW_COUNTER_CLOCKWISE, "Undo")];

#[derive(Clone, Debug, PartialEq)]
enum Op {
    Reset,
    Track,
    Refresh,
    Keep(Option<Vec<String>>),
    Undo(Option<Vec<String>>),
    KeepHunk(String, Hunk),
    UndoHunk(String, Hunk),
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Hunk {
    old_at: usize,
    new_at: usize,
    old: Vec<String>,
    new: Vec<String>,
    mine: bool,
    unsure: bool,
}

impl Hunk {
    fn same(&self, other: &Hunk) -> bool {
        self.old == other.old && self.new == other.new
    }

    fn near(&self, other: &Hunk) -> bool {
        self.old_at <= other.old_at + other.old.len() && other.old_at <= self.old_at + self.old.len()
    }

    fn label(&self) -> &str {
        let lines = if self.new.is_empty() { &self.old } else { &self.new };
        lines.iter().map(|l| l.trim()).find(|l| !l.is_empty()).unwrap_or("Blank lines")
    }
}

#[derive(Debug, Default)]
struct Snapshot {
    tree: String,
    entries: Vec<(Change, Option<(usize, usize)>)>,
    undone: Vec<PathBuf>,
    top: PathBuf,
    hunks: HashMap<String, Vec<Hunk>>,
    refused: Option<String>,
}

struct Repo {
    top: PathBuf,
    local: PathBuf,
    git_dir: String,
}

impl Repo {
    fn open(dir: &Path) -> Result<Repo, String> {
        let out = crate::git::exec(dir, &["rev-parse", "--show-toplevel", "--absolute-git-dir"]).map_err(|_| NOT_GIT.to_owned())?;
        let mut lines = out.lines().map(str::trim).filter(|l| !l.is_empty());
        let (Some(top), Some(git_dir)) = (lines.next(), lines.next()) else { return Err(NOT_GIT.into()) };
        Ok(Repo { top: crate::wsl::local(dir, top), local: crate::wsl::local(dir, git_dir), git_dir: git_dir.to_owned() })
    }

    fn git(&self, index: &str, args: &[&str]) -> Result<String, String> {
        let index = format!("{}/{index}", self.git_dir);
        crate::git::exec_env(&self.top, &[("GIT_INDEX_FILE", &index), ("GIT_LITERAL_PATHSPECS", "1")], args)
    }

    fn each(&self, index: &str, head: &[&str], paths: &[&str]) -> Result<(), String> {
        for chunk in paths.chunks(100) {
            self.git(index, &[head, &["--"], chunk].concat())?;
        }
        Ok(())
    }
}

fn stage(repo: &Repo, index: &str) -> Result<(), String> {
    repo.git(index, &["add", "-u"])?;
    let others = repo.git(index, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let small = |path: &&str| !path.is_empty() && repo.top.join(path).symlink_metadata().is_ok_and(|m| m.len() <= LARGEST);
    repo.each(index, &["add", "-A"], &others.split('\0').filter(small).collect::<Vec<_>>())
}

fn rebase(repo: &Repo) -> Result<(), String> {
    stage(repo, BASE)?;
    std::fs::copy(repo.local.join(BASE), repo.local.join(CURRENT)).map(drop).map_err(|e| format!("Could not save the agent changes baseline: {e}"))
}

fn reset(repo: &Repo) -> Result<(), String> {
    if std::fs::copy(repo.local.join("index"), repo.local.join(BASE)).is_err() {
        repo.git(BASE, &["read-tree", "--empty"])?;
    }
    rebase(repo)
}

fn numstat(text: &str) -> HashMap<String, Option<(usize, usize)>> {
    let parse = |line: &str| {
        let mut parts = line.splitn(3, '\t');
        let (added, removed, path) = (parts.next()?, parts.next()?, parts.next()?);
        Some((path.to_owned(), added.parse().ok().zip(removed.parse().ok())))
    };
    text.split('\0').filter_map(parse).collect()
}

fn snapshot(repo: &Repo) -> Result<Snapshot, String> {
    stage(repo, CURRENT)?;
    let tree = repo.git(BASE, &["write-tree"])?.trim().to_owned();
    let diff = |format: &str| repo.git(CURRENT, &["diff", "--cached", "--no-renames", "--no-ext-diff", "--no-color", "-z", format, &tree]);
    let counts = numstat(&diff("--numstat")?);
    let changes = crate::git::parse_name_status(&diff("--name-status")?);
    let entries: Vec<_> = changes.into_iter().map(|c| {
        let lines = counts.get(&c.path).copied().flatten();
        (c, lines)
    }).collect();
    let hunks = hunks(repo, &tree, &entries)?;
    Ok(Snapshot { tree, entries, hunks, top: repo.top.clone(), ..Default::default() })
}

fn hunks(repo: &Repo, tree: &str, entries: &[(Change, Option<(usize, usize)>)]) -> Result<HashMap<String, Vec<Hunk>>, String> {
    let fits = |(change, lines): &&(Change, Option<(usize, usize)>)| {
        change.state == FileState::Modified
            && lines.is_some_and(|(a, r)| (1..=MOST_LINES).contains(&(a + r)))
            && repo.top.join(&change.path).symlink_metadata().is_ok_and(|m| m.is_file())
    };
    let paths: Vec<&str> = entries.iter().filter(fits).map(|(c, _)| c.path.as_str()).collect();
    let mut found = HashMap::new();
    for chunk in paths.chunks(100) {
        let head = ["diff", "--cached", "-U0", "--inter-hunk-context=0", "--no-renames", "--no-ext-diff", "--no-textconv", "--no-color", tree, "--"];
        let files = parse_hunks(&repo.git(CURRENT, &[&head[..], chunk].concat())?);
        if files.len() == chunk.len() {
            found.extend(chunk.iter().map(|p| p.to_string()).zip(files).filter(|(_, h)| !h.is_empty()));
        }
    }
    Ok(found)
}

fn parse_hunks(text: &str) -> Vec<Vec<Hunk>> {
    let mut files: Vec<Vec<Hunk>> = vec![];
    for line in text.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            files.push(vec![]);
            continue;
        }
        let Some(file) = files.last_mut() else { continue };
        if let Some(rest) = line.strip_prefix("@@ -") {
            let mut sides = rest.split([' ', '+']).filter(|s| !s.is_empty()).map(|side| {
                let (at, count) = side.split_once(',').unwrap_or((side, "1"));
                let at = at.parse::<usize>().unwrap_or(0);
                if count == "0" { at } else { at.saturating_sub(1) }
            });
            let (old_at, new_at) = (sides.next().unwrap_or(0), sides.next().unwrap_or(0));
            file.push(Hunk { old_at, new_at, ..Default::default() });
            continue;
        }
        let Some(hunk) = file.last_mut() else { continue };
        match line.split_at(1) {
            ("-", text) => hunk.old.push(text.to_owned()),
            ("+", text) => hunk.new.push(text.to_owned()),
            ("\\", _) => {
                let side = if hunk.new.is_empty() { &mut hunk.old } else { &mut hunk.new };
                if let Some(last) = side.last_mut().filter(|l| l.ends_with('\n')) {
                    last.pop();
                }
            }
            _ => {}
        }
    }
    let lossy = |file: &Vec<Hunk>| file.iter().any(|h| h.old.iter().chain(&h.new).any(|l| l.contains('\u{FFFD}')));
    files.into_iter().map(|file| if lossy(&file) { vec![] } else { file }).collect()
}

fn swap(lines: &[&str], at: usize, out: &[String], with: &[String]) -> Option<String> {
    let end = at + out.len();
    (lines.get(at..end)?.iter().eq(out.iter())).then(|| lines[..at].iter().copied().chain(with.iter().map(String::as_str)).chain(lines[end..].iter().copied()).collect())
}

fn blob(repo: &Repo, index: &str, path: &str) -> Result<String, String> {
    repo.git(index, &["cat-file", "blob", &format!(":0:{path}")])
}

fn keep_hunk(repo: &Repo, path: &str, hunk: &Hunk) -> Result<(), String> {
    let base = blob(repo, BASE, path)?;
    let next = swap(&crate::editor::diff::split(&base), hunk.old_at, &hunk.old, &hunk.new).filter(|_| !base.contains('\u{FFFD}')).ok_or_else(|| moved(path, "kept"))?;
    let entry = repo.git(BASE, &["ls-files", "-s", "--", path])?;
    let mode = entry.split(' ').next().filter(|m| !m.is_empty()).ok_or_else(|| moved(path, "kept"))?;
    std::fs::write(repo.local.join(BLOB), next).map_err(|e| format!("Could not save the kept change: {e}"))?;
    let id = repo.git(BASE, &["hash-object", "-w", "--no-filters", "--", &format!("{}/{BLOB}", repo.git_dir)]);
    let _ = std::fs::remove_file(repo.local.join(BLOB));
    repo.git(BASE, &["update-index", "--cacheinfo", mode, id?.trim(), path]).map(drop)
}

fn undo_hunk(repo: &Repo, path: &str, hunk: &Hunk) -> Result<(), String> {
    let full = repo.top.join(path);
    let bytes = std::fs::read(&full).map_err(|e| format!("Could not read {path}: {e}"))?;
    let seen = blob(repo, CURRENT, path)?;
    let next = std::str::from_utf8(&bytes).ok().and_then(|disk| restored(disk, &seen, hunk)).ok_or_else(|| moved(path, "undone"))?;
    if std::fs::read(&full).ok().as_ref() != Some(&bytes) {
        return Err(moved(path, "undone"));
    }
    crate::wsl::write_file(&full, next.as_bytes()).map_err(|e| format!("Could not write {path}: {e}"))
}

fn restored(disk: &str, seen: &str, hunk: &Hunk) -> Option<String> {
    let (disk, seen) = (crate::editor::diff::split(disk), crate::editor::diff::split(seen));
    let bare = |line: &str| line.trim_end_matches(['\r', '\n']).to_owned();
    if disk.len() != seen.len() || disk.iter().zip(&seen).any(|(d, s)| bare(d) != bare(s)) {
        return None;
    }
    let end = hunk.new_at + hunk.new.len();
    if !seen.get(hunk.new_at..end)?.iter().eq(hunk.new.iter()) {
        return None;
    }
    let crlf = disk.iter().zip(&seen).any(|(d, s)| d.ends_with("\r\n") && !s.ends_with("\r\n"));
    let old = hunk.old.iter().map(|line| match line.strip_suffix('\n') {
        Some(text) if crlf && !text.ends_with('\r') => format!("{text}\r\n"),
        _ => line.clone(),
    });
    let lines = |part: &[&str]| part.concat();
    Some(lines(&disk[..hunk.new_at]) + &old.collect::<String>() + &lines(&disk[end..]))
}

fn moved(path: &str, what: &str) -> String {
    format!("The change in {path} no longer matches the file, so it was not {what}. Look at the updated list and try again.")
}

fn one_hunk(repo: &Repo, path: &str, hunk: &Hunk, act: fn(&Repo, &str, &Hunk) -> Result<(), String>, what: &str) -> Result<Snapshot, String> {
    let before = snapshot(repo)?;
    let found = before.hunks.get(path).and_then(|all| all.iter().find(|h| h.old_at == hunk.old_at && h.same(hunk)));
    match found.ok_or_else(|| moved(path, what)).and_then(|h| act(repo, path, h)) {
        Ok(()) => snapshot(repo),
        Err(error) => Ok(Snapshot { refused: Some(error), ..before }),
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    a == b || name(a) == name(b) && a.canonicalize().is_ok_and(|a| b.canonicalize().is_ok_and(|b| a == b))
}

fn claim(before: Option<&Snapshot>, now: &mut Snapshot, saved: &[PathBuf]) {
    let none = vec![];
    for (path, hunks) in &mut now.hunks {
        let known = before.and_then(|b| b.hunks.get(path)).unwrap_or(&none);
        let touched = saved.iter().any(|p| same_file(p, &now.top.join(path)));
        for hunk in hunks {
            (hunk.mine, hunk.unsure) = match known.iter().filter(|k| k.same(hunk)).min_by_key(|k| k.old_at.abs_diff(hunk.old_at)) {
                Some(same) => (same.mine, same.unsure),
                None => (touched || known.iter().any(|k| k.mine && k.near(hunk)), before.is_none() || known.iter().any(|k| k.unsure && k.near(hunk))),
            };
        }
    }
}

fn undo(repo: &Repo, paths: Option<Vec<String>>, remove: fn(&Path) -> Result<(), String>) -> Result<Snapshot, String> {
    let before = snapshot(repo)?;
    let chosen: Vec<&Change> = before.entries.iter().map(|e| &e.0).filter(|c| paths.as_ref().is_none_or(|p| p.contains(&c.path))).collect();
    let mut undone = vec![];
    for change in chosen.iter().filter(|c| c.state == FileState::Added) {
        let full = repo.top.join(&change.path);
        remove(&full).map_err(|e| format!("Could not remove {}: {e}", change.path))?;
        undone.push(full);
    }
    let restore: Vec<&str> = chosen.iter().filter(|c| c.state != FileState::Added).map(|c| c.path.as_str()).collect();
    repo.each(BASE, &["checkout-index", "-f"], &restore)?;
    undone.extend(restore.iter().map(|p| repo.top.join(p)));
    Ok(Snapshot { undone, ..snapshot(repo)? })
}

fn run(dir: &Path, op: Op, remove: fn(&Path) -> Result<(), String>) -> Result<Snapshot, String> {
    let repo = Repo::open(dir)?;
    match op {
        Op::Reset => reset(&repo)?,
        Op::Track if !repo.local.join(BASE).is_file() => reset(&repo)?,
        _ if !repo.local.join(BASE).is_file() => return Err("The agent changes baseline is missing. Run Agent Changes: Reset Baseline.".into()),
        Op::Refresh | Op::Track => {}
        Op::KeepHunk(path, hunk) => return one_hunk(&repo, &path, &hunk, keep_hunk, "kept"),
        Op::UndoHunk(path, hunk) => {
            let after = one_hunk(&repo, &path, &hunk, undo_hunk, "undone")?;
            let undone = if after.refused.is_none() { vec![repo.top.join(&path)] } else { vec![] };
            return Ok(Snapshot { undone, ..after });
        }
        Op::Keep(None) => rebase(&repo)?,
        Op::Keep(Some(paths)) => repo.each(BASE, &["add", "-A"], &paths.iter().map(String::as_str).collect::<Vec<_>>())?,
        Op::Undo(paths) => return undo(&repo, paths, remove),
    }
    snapshot(&repo)
}

fn trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|e| e.to_string())
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Strip {
    pub open: bool,
    pub size: Option<f32>,
}

impl Default for Strip {
    fn default() -> Self {
        Self { open: true, size: None }
    }
}

fn clamp_list(size: f32, max: f32) -> f32 {
    size.clamp(MIN_LIST, (max * 0.8).max(MIN_LIST))
}

#[derive(Default)]
pub struct Review {
    dir: Option<PathBuf>,
    snapshot: Option<Snapshot>,
    error: Option<String>,
    job: Option<Receiver<Result<Snapshot, String>>>,
    queued: Option<Op>,
    polled: Option<Instant>,
    wait: Duration,
    alive: bool,
    confirm: Option<Option<String>>,
    doubt: Option<(String, Hunk)>,
    worktree: bool,
    open: HashSet<String>,
    saved: Vec<PathBuf>,
    checking: Vec<PathBuf>,
    pub unsaved: Vec<PathBuf>,
}

impl Review {
    pub fn of_worktree(root: &Path) -> Self {
        Self { dir: Some(root.to_path_buf()), worktree: true, ..Default::default() }
    }

    pub fn track(&mut self, ctx: &egui::Context) {
        self.run(Op::Track, ctx);
    }

    pub fn merged(&mut self, ctx: &egui::Context) {
        self.run(Op::Keep(None), ctx);
    }

    pub fn saved(&mut self, paths: &[PathBuf], ctx: &egui::Context) {
        if (self.snapshot.is_some() || self.job.is_some()) && !paths.is_empty() {
            self.saved.extend_from_slice(paths);
            self.run(Op::Refresh, ctx);
        }
    }

    fn rows(&self) -> usize {
        let Some(snapshot) = &self.snapshot else { return 0 };
        let shown = |path: &String| snapshot.hunks.get(path).filter(|_| self.open.contains(path)).map_or(0, Vec::len);
        snapshot.entries.iter().map(|(c, _)| 1 + shown(&c.path)).sum()
    }

    fn run(&mut self, op: Op, ctx: &egui::Context) {
        let Some(dir) = self.dir.clone() else {
            self.error = Some(NOT_GIT.into());
            return;
        };
        if self.job.is_some() {
            if op != Op::Refresh || self.queued.is_none() {
                self.queued = Some(op);
            }
            return;
        }
        self.checking.append(&mut self.saved);
        self.polled = Some(Instant::now());
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(run(&dir, op, trash));
            ctx.request_repaint();
        });
        self.job = Some(rx);
    }

    fn reset(&mut self, dir: Option<&Path>, ctx: &egui::Context) {
        self.dir = dir.map(Path::to_path_buf);
        (self.snapshot, self.error, self.queued) = (None, None, None);
        self.saved.clear();
        self.checking.clear();
        self.run(Op::Reset, ctx);
    }

    fn count(&self) -> usize {
        self.snapshot.as_ref().map_or(0, |s| s.entries.len())
    }

    pub fn started(&mut self, dir: Option<&Path>, ctx: &egui::Context) {
        if self.worktree {
            self.track(ctx);
        } else if dir.is_some() && self.dir.as_deref() == dir && self.count() > 0 {
            self.run(Op::Refresh, ctx);
        } else {
            self.reset(dir, ctx);
        }
    }

    pub fn exec(&mut self, cmd: &Command, folder: Option<&Path>, ctx: &egui::Context) {
        let tracking = self.snapshot.is_some();
        match cmd {
            Command::AgentChangesKeepAll if tracking => self.run(Op::Keep(None), ctx),
            Command::AgentChangesUndoAll if self.count() > 0 => self.confirm = Some(None),
            Command::AgentChangesShow if tracking => self.run(Op::Refresh, ctx),
            Command::AgentChangesResetBaseline if self.worktree => self.run(Op::Reset, ctx),
            Command::AgentChangesResetBaseline => self.reset(folder, ctx),
            _ => {}
        }
    }

    pub fn tick(&mut self, alive: bool, ctx: &egui::Context, cmds: &mut Vec<Command>) {
        let done = match self.job.as_ref().map(Receiver::try_recv) {
            Some(Ok(result)) => Some(result),
            Some(Err(TryRecvError::Disconnected)) => Some(Err("Agent change review stopped unexpectedly.".into())),
            _ => None,
        };
        if let Some(result) = done {
            self.job = None;
            self.wait = self.polled.replace(Instant::now()).map_or(POLL, |t| t.elapsed() * 5).max(POLL);
            match result {
                Ok(mut snapshot) => {
                    let undone = std::mem::take(&mut snapshot.undone);
                    cmds.extend(undone.iter().filter(|p| !p.exists()).map(|p| Command::PathChanged(p.clone(), None)));
                    if !undone.is_empty() {
                        cmds.push(Command::RefreshExplorer);
                    }
                    if let Some(reason) = snapshot.refused.take() {
                        ui::notify(reason);
                    }
                    let saved = std::mem::take(&mut self.checking);
                    claim(self.snapshot.as_ref(), &mut snapshot, &[&saved[..], &self.saved].concat());
                    self.open.retain(|p| snapshot.hunks.contains_key(p));
                    (self.snapshot, self.error) = (Some(snapshot), None);
                }
                Err(error) => self.error = Some(error),
            }
            if let Some(op) = self.queued.take() {
                self.run(op, ctx);
            }
        }
        let ended = std::mem::replace(&mut self.alive, alive) && !alive;
        if self.snapshot.is_some() && (ended || alive && self.job.is_none() && self.polled.is_none_or(|t| t.elapsed() >= self.wait)) {
            self.run(Op::Refresh, ctx);
        }
        if alive && self.snapshot.is_some() {
            ctx.request_repaint_after(self.wait);
        }
    }

    fn note(&self) -> f32 {
        if self.error.is_some() { NOTE } else { 0.0 }
    }

    pub fn height(&self, max: f32, strip: &Strip) -> f32 {
        let list = match self.count() {
            0 => 0.0,
            _ if !strip.open => HEADER,
            _ => strip.size.map_or_else(|| clamp_list(max * 0.45, max).min(HEADER + self.rows() as f32 * ROW + 4.0), |size| clamp_list(size, max)),
        };
        self.note() + list
    }

    pub fn splitter(&self, ui: &mut Ui, theme: &Theme, rect: Rect, strip: &mut Strip, max: f32) {
        if !strip.open || self.count() == 0 {
            return;
        }
        let line = Rect::from_x_y_ranges(rect.x_range(), rect.bottom() - 0.5..=rect.bottom() + 0.5);
        let resp = ui::splitter(ui, theme, Id::new("agent_changes_split"), line, false);
        if resp.double_clicked() {
            strip.size = None;
        } else if resp.dragged() {
            strip.size = Some(clamp_list(rect.height() - self.note() + resp.drag_delta().y, max));
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, strip: &mut Strip, cmds: &mut Vec<Command>) {
        let rect = ui.max_rect();
        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, theme.border));
        if let Some(error) = &self.error {
            let (_, bar) = ui.allocate_space(vec2(rect.width(), NOTE));
            let color = if error == NOT_GIT { theme.text_dim } else { theme.error };
            ui.painter().rect_filled(bar, CornerRadius::ZERO, ui::mix(theme.panel, color, 0.12));
            ui::fit(ui, pos2(bar.left() + 12.0, bar.center().y), Align2::LEFT_CENTER, error, FontId::proportional(ui::BODY), color, bar.width() - 24.0);
        }
        let Some(snapshot) = self.snapshot.as_ref().filter(|s| !s.entries.is_empty()) else { return };
        let busy = self.job.is_some();
        let head = ui::section(ui, theme, &format!("AGENT CHANGES  {}", snapshot.entries.len()), &mut strip.open).rect;
        let y = head.center().y;
        if busy {
            ui::spinner(ui, pos2(head.right() - 80.0, y), 5.0, theme.text_dim);
        }
        let (mut op, mut confirm, mut doubt) = (None, None, None);
        match crate::scm::buttons(ui, theme, head, !busy, &ALL) {
            Some(0) => op = Some(Op::Refresh),
            Some(1) => op = Some(Op::Keep(None)),
            Some(_) => confirm = Some(None),
            None => {}
        }
        ScrollArea::vertical().id_salt("agent_changes").auto_shrink([false; 2]).show(ui, |ui| {
            if !strip.open {
                return;
            }
            for (change, lines) in &snapshot.entries {
                let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW));
                let id = Id::new(("agent_change", &change.path));
                let resp = ui.interact(rect, id, Sense::click());
                let hunks = snapshot.hunks.get(&change.path);
                let open = hunks.is_some() && self.open.contains(&change.path);
                let shown = ui::reveal(ui, id.with("open"), open);
                let hovered = ui.rect_contains_pointer(rect);
                ui::row_bg(ui, theme, rect, id, hovered, false);
                if hunks.is_some() {
                    ui::caret(ui.painter(), pos2(rect.left() + 12.0, rect.center().y), shown, theme.text_dim);
                }
                ui::item(ui, &resp, ui::Role::ListItem, &format!("{}, {:?}", change.path, change.state), false);
                let (dir, name) = change.path.rsplit_once('/').unwrap_or(("", &change.path));
                let color = state_color(theme, Some(change.state));
                let badge = match change.state {
                    FileState::Added => "A",
                    FileState::Deleted => "D",
                    _ => "M",
                };
                let y = rect.center().y;
                let small = FontId::proportional(ui::NOTE);
                ui.painter().text(pos2(rect.right() - 14.0, y), Align2::CENTER_CENTER, badge, small.clone(), color);
                let mut right = rect.right() - 30.0;
                if hovered {
                    right -= 44.0;
                    match crate::scm::buttons(ui, theme, rect.with_max_x(rect.right() - 22.0), !busy, &ONE) {
                        Some(0) => op = Some(Op::Keep(Some(vec![change.path.clone()]))),
                        Some(_) => confirm = Some(Some(change.path.clone())),
                        None => {}
                    }
                } else if let Some((added, removed)) = lines {
                    let drawn = ui.painter().text(pos2(right, y), Align2::RIGHT_CENTER, format!("−{removed}"), small.clone(), theme.deleted);
                    let drawn = ui.painter().text(pos2(drawn.left() - 5.0, y), Align2::RIGHT_CENTER, format!("+{added}"), small.clone(), theme.added);
                    right = drawn.left() - 6.0;
                }
                let painter = ui.painter().with_clip_rect(rect.with_max_x(right));
                let x = rect.left() + 22.0;
                if !crate::icon_theme::paint(&painter, pos2(x + 7.5, y), 15.0, name, crate::icon_theme::Kind::File, 1.0) {
                    let (icon, color) = file_icon(name, theme);
                    painter.text(pos2(x, y), Align2::LEFT_CENTER, icon, FontId::proportional(ui::LARGE), color);
                }
                let drawn = ui::fit(ui, pos2(x + 21.0, y), Align2::LEFT_CENTER, name, FontId::proportional(ui::BODY), color, right - x - 21.0);
                ui::fit(ui, pos2(drawn.right() + 8.0, y), Align2::LEFT_CENTER, dir, small, theme.text_dim, right - drawn.right() - 8.0);
                if hunks.is_some() && resp.clicked() && resp.interact_pointer_pos().is_some_and(|p| p.x < x) {
                    if !self.open.remove(&change.path) {
                        self.open.insert(change.path.clone());
                    }
                } else if resp.clicked() {
                    let args = ["diff", &snapshot.tree, "--", &change.path].map(str::to_owned).to_vec();
                    let title = format!("{name} (Agent Changes)");
                    cmds.push(if self.worktree { Command::OpenDiffIn(snapshot.top.clone(), title, args) } else { Command::OpenDiff(title, args) });
                }
                let hunks = hunks.filter(|_| shown > 0.0).map_or(&[][..], Vec::as_slice);
                for (i, hunk) in hunks.iter().enumerate() {
                    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), ROW * shown));
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    match hunk_row(ui, theme, rect, id.with(i), hunk, &change.path, busy) {
                        Some(0) => op = Some(Op::KeepHunk(change.path.clone(), hunk.clone())),
                        Some(1) if hunk.mine => ui::notify(format!("This change in {} includes your own edits, so it was not undone. Edit the file by hand to change it.", change.path)),
                        Some(1) if self.unsaved.iter().any(|p| same_file(p, &snapshot.top.join(&change.path))) => {
                            ui::notify(format!("{} has unsaved edits. Save them, then undo the change.", change.path));
                        }
                        Some(1) if hunk.unsure => doubt = Some((change.path.clone(), hunk.clone())),
                        Some(1) => op = Some(Op::UndoHunk(change.path.clone(), hunk.clone())),
                        Some(_) => cmds.extend([Command::OpenPath(snapshot.top.join(&change.path)), Command::GoTo(hunk.new_at + 1, 1)]),
                        None => {}
                    }
                }
            }
        });
        if let Some(op) = op {
            self.run(op, ui.ctx());
        }
        if confirm.is_some() {
            self.confirm = confirm;
        }
        if doubt.is_some() {
            self.doubt = doubt;
        }
    }

    fn has_own_edits(&self, target: Option<&String>) -> bool {
        let Some(snapshot) = &self.snapshot else { return false };
        snapshot.hunks.iter().any(|(path, hunks)| target.is_none_or(|t| t == path) && hunks.iter().any(|h| h.mine || h.unsure))
    }

    pub fn dialog(&mut self, ui: &Ui) {
        if let Some((path, hunk)) = self.doubt.clone() {
            let text = format!("This change in {path} was made before the worktree was opened here, so it may include your own edits. Undo it?");
            if let Some(confirmed) = ask(ui, "Undo change", |ui| drop(ui.label(text))) {
                self.doubt = None;
                if confirmed {
                    self.run(Op::UndoHunk(path, hunk), ui.ctx());
                }
            }
            return;
        }
        let Some(target) = self.confirm.clone() else { return };
        let count = self.count();
        let own = self.has_own_edits(target.as_ref());
        let choice = ask(ui, "Undo agent changes", |ui| {
            ui.label(match &target {
                Some(path) => format!("Undo the agent's changes to {path}?"),
                None => format!("Undo all {count} agent changes?"),
            });
            ui.label("Edited and deleted files get back their content from when the session started. Files the agent created move to the recycle bin.");
            if own {
                ui.label("Your own edits to these files since then are undone too. To keep them, undo single changes instead.");
            }
        });
        if let Some(confirmed) = choice {
            self.confirm = None;
            if confirmed {
                self.run(Op::Undo(target.map(|p| vec![p])), ui.ctx());
            }
        }
    }
}

fn ask(ui: &Ui, title: &str, body: impl FnOnce(&mut Ui)) -> Option<bool> {
    let mut choice = None;
    let modal = ui::modal(ui.ctx(), "agent_changes_undo", ui::Enter::Primary, |ui, keys| {
        ui::outline(ui);
        ui.set_width(360.0);
        ui.heading(title);
        body(ui);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if keys.primary(ui, "Undo", true) {
                choice = Some(true);
            }
            if ui.button("Cancel").clicked() {
                choice = Some(false);
            }
        });
    });
    if choice.is_none() && modal.should_close() {
        choice = Some(false);
    }
    choice
}

fn hunk_row(ui: &mut Ui, theme: &Theme, rect: Rect, id: Id, hunk: &Hunk, path: &str, busy: bool) -> Option<usize> {
    let resp = ui.interact(rect, id, Sense::click());
    let hovered = ui.rect_contains_pointer(rect);
    ui::row_bg(ui, theme, rect, id, hovered, false);
    let line = hunk.new_at + 1;
    ui::item(ui, &resp, ui::Role::ListItem, &format!("{path} line {line}, {} added, {} removed", hunk.new.len(), hunk.old.len()), false);
    ui::focus_ring(ui, theme, rect, id);
    let mut hit = resp.clicked().then_some(2);
    let y = rect.center().y;
    let small = FontId::proportional(ui::NOTE);
    let mut right = rect.right() - 8.0;
    if hovered {
        right = rect.right() - 52.0;
        hit = crate::scm::buttons(ui, theme, rect, !busy, &ONE).or(hit);
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    if !hovered {
        for (sign, count, color) in [("−", hunk.old.len(), theme.deleted), ("+", hunk.new.len(), theme.added)] {
            if count > 0 {
                right = painter.text(pos2(right, y), Align2::RIGHT_CENTER, format!("{sign}{count}"), small.clone(), color).left() - 6.0;
            }
        }
    }
    let number = painter.text(pos2(rect.left() + 43.0, y), Align2::LEFT_CENTER, line, small, theme.text_dim);
    let left = number.right() + 8.0;
    let text = ui::elide(ui, hunk.label(), FontId::proportional(ui::BODY), theme.text, right - left - 6.0);
    let at = Align2::LEFT_CENTER.anchor_size(pos2(left, y), text.size());
    painter.galley(at.min, text.clone(), theme.text);
    ui::elided_tip(ui, at, &text, hunk.label());
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Event, PointerButton, RawInput, Rect};

    fn remove(path: &Path) -> Result<(), String> {
        std::fs::remove_file(path).map_err(|e| e.to_string())
    }

    fn states(snapshot: &Snapshot) -> Vec<(&str, FileState)> {
        snapshot.entries.iter().map(|(c, _)| (c.path.as_str(), c.state)).collect()
    }

    #[test]
    fn large_untracked_files_are_left_out_and_never_undone() {
        let dir = std::env::temp_dir().join(format!("halo-agent-large-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::git::exec(&dir, &["init", "-q"]).unwrap();
        let big = |name: &str| std::fs::File::create(dir.join(name)).unwrap().set_len(LARGEST + 1).unwrap();
        big("old.bin");
        std::fs::write(dir.join("grows.txt"), "small\n").unwrap();
        assert!(run(&dir, Op::Reset, remove).unwrap().entries.is_empty());
        big("new.bin");
        big("grows.txt");
        std::fs::write(dir.join("new.txt"), "x\n").unwrap();
        assert_eq!(states(&run(&dir, Op::Refresh, remove).unwrap()), [("grows.txt", FileState::Modified), ("new.txt", FileState::Added)]);
        assert!(run(&dir, Op::Undo(None), remove).unwrap().entries.is_empty());
        assert!(dir.join("old.bin").is_file() && dir.join("new.bin").is_file() && !dir.join("new.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_slow_pass_waits_longer_before_the_next() {
        let (tx, rx) = channel();
        tx.send(Ok(Snapshot::default())).unwrap();
        let mut review = Review { job: Some(rx), polled: Instant::now().checked_sub(Duration::from_secs(3)), ..Default::default() };
        review.tick(true, &egui::Context::default(), &mut vec![]);
        assert!(review.wait >= Duration::from_secs(15) && review.error.is_none());
    }

    #[test]
    fn reviews_keeps_and_undoes_agent_edits_without_touching_the_real_index() {
        let dir = std::env::temp_dir().join(format!("halo-agent-changes-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let git = |args: &[&str]| crate::git::exec(&dir, args).unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        git(&["init", "-q", "-b", "trunk"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "t"]);
        git(&["config", "core.autocrlf", "false"]);
        write(".gitignore", "out/\n");
        write("a.txt", "one\ntwo\n");
        write("sub/b.txt", "bee\n");
        write("staged.txt", "s\n");
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);
        write("staged.txt", "stash me\n");
        git(&["stash", "-q"]);
        write("staged.txt", "staged\n");
        git(&["add", "staged.txt"]);
        write("untracked.txt", "mine\n");
        let real = || (git(&["ls-files", "-s"]), git(&["stash", "list"]), git(&["diff", "--cached", "--name-status"]));
        let before = real();

        assert!(run(&dir, Op::Refresh, remove).unwrap_err().contains("missing"));
        assert!(run(&dir.join("sub"), Op::Reset, remove).unwrap().entries.is_empty());
        write("a.txt", "one\nTWO\nthree\n");
        std::fs::remove_file(dir.join("sub/b.txt")).unwrap();
        write("sub/new.txt", "fresh\n");
        write("untracked.txt", "changed\n");
        std::fs::create_dir_all(dir.join("out")).unwrap();
        write("out/build.log", "ignored\n");
        let seen = run(&dir, Op::Refresh, remove).unwrap();
        let mut list = states(&seen);
        list.sort_by_key(|e| e.0);
        assert_eq!(
            list,
            [("a.txt", FileState::Modified), ("sub/b.txt", FileState::Deleted), ("sub/new.txt", FileState::Added), ("untracked.txt", FileState::Modified)]
        );
        assert_eq!(seen.entries.iter().find(|(c, _)| c.path == "a.txt").unwrap().1, Some((2, 1)));
        assert_eq!(git(&["show", &format!("{}:untracked.txt", seen.tree)]), "mine\n");

        let kept = run(&dir, Op::Keep(Some(vec!["a.txt".into()])), remove).unwrap();
        assert!(states(&kept).iter().all(|(p, _)| *p != "a.txt"));
        assert_eq!(kept.entries.len(), 3);

        let undone = run(&dir, Op::Undo(Some(vec!["untracked.txt".into()])), remove).unwrap();
        assert_eq!(read("untracked.txt"), "mine\n");
        assert_eq!(undone.undone, [dir.join("untracked.txt")]);
        assert_eq!(undone.entries.len(), 2);

        let all = run(&dir, Op::Undo(None), remove).unwrap();
        assert!(all.entries.is_empty());
        assert_eq!(read("sub/b.txt"), "bee\n");
        assert!(!dir.join("sub/new.txt").exists());
        assert_eq!(read("a.txt"), "one\nTWO\nthree\n");
        assert!(dir.join("out/build.log").exists());

        write("a.txt", "again\n");
        assert_eq!(states(&run(&dir, Op::Refresh, remove).unwrap()), [("a.txt", FileState::Modified)]);
        assert!(run(&dir, Op::Keep(None), remove).unwrap().entries.is_empty());
        assert_eq!(real(), before);
        assert_eq!(git(&["stash", "list"]).lines().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_and_undoes_single_hunks_around_other_edits() {
        let dir = std::env::temp_dir().join(format!("halo-agent-hunks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| crate::git::exec(&dir, args).unwrap();
        let write = |text: &str| std::fs::write(dir.join("a.txt"), text.replace('\n', "\r\n")).unwrap();
        let read = || std::fs::read_to_string(dir.join("a.txt")).unwrap().replace("\r\n", "\n");
        git(&["init", "-q"]);
        git(&["config", "core.autocrlf", "true"]);
        write("one\ntwo\nthree\nfour\nfive\nsix\n");
        run(&dir, Op::Reset, remove).unwrap();
        write("ONE\ntwo\nthree\nnew\nfour\nsix\n");
        let seen = run(&dir, Op::Refresh, remove).unwrap();
        let hunks = seen.hunks["a.txt"].clone();
        let shape: Vec<_> = hunks.iter().map(|h| (h.old_at, h.new_at, h.old.concat(), h.new.concat())).collect();
        assert_eq!(shape, [(0, 0, "one\n".into(), "ONE\n".into()), (3, 3, "".into(), "new\n".into()), (4, 5, "five\n".into(), "".into())]);

        let kept = run(&dir, Op::KeepHunk("a.txt".into(), hunks[1].clone()), remove).unwrap();
        assert!(kept.refused.is_none() && kept.hunks["a.txt"].len() == 2);
        assert_eq!(read(), "ONE\ntwo\nthree\nnew\nfour\nsix\n");

        write("ONE\ntwo by me\nthree\nnew\nfour\nsix\n");
        let last = kept.hunks["a.txt"][1].clone();
        let undone = run(&dir, Op::UndoHunk("a.txt".into(), last), remove).unwrap();
        assert_eq!((undone.refused, undone.undone), (None, vec![undone.top.join("a.txt")]));
        assert_eq!(read(), "ONE\ntwo by me\nthree\nnew\nfour\nfive\nsix\n");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap().matches("\r\n").count(), 7);

        write("ONE edited\ntwo\nthree\nnew\nfour\nfive\nsix\n");
        let refused = run(&dir, Op::UndoHunk("a.txt".into(), hunks[0].clone()), remove).unwrap();
        assert!(refused.refused.unwrap().contains("no longer matches") && refused.undone.is_empty());
        assert!(read().starts_with("ONE edited\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_hunks_with_missing_final_newlines_and_restores_them() {
        let text = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -2 +2,2 @@ fn a() {\n-b\n\\ No newline at end of file\n+b\n+--c\n\\ No newline at end of file\ndiff --git a/y b/y\nold mode 1\n";
        let files = parse_hunks(text);
        assert_eq!(files.len(), 2);
        assert!(files[1].is_empty());
        let hunk = &files[0][0];
        assert_eq!((hunk.old_at, hunk.new_at, hunk.old.concat(), hunk.new.concat()), (1, 1, "b".into(), "b\n--c".into()));
        assert_eq!(restored("a\nb\n--c", "a\nb\n--c", hunk).unwrap(), "a\nb");
        assert_eq!(restored("a\nb\n--c\nd", "a\nb\n--c", hunk), None);
        assert_eq!(swap(&["a\n", "b"], 1, &hunk.old, &hunk.new).unwrap(), "a\nb\n--c");
        assert_eq!(swap(&["a\n", "x"], 1, &hunk.old, &hunk.new), None);
    }

    #[test]
    fn edits_saved_in_the_editor_are_told_apart_from_the_agents() {
        let hunk = |at: usize, old: &str, new: &str| Hunk { old_at: at, new_at: at, old: vec![old.into()], new: vec![new.into()], ..Default::default() };
        let snap = |hunks: Vec<Hunk>| Snapshot { top: "/repo".into(), hunks: [("src/a.rs".to_owned(), hunks)].into(), ..Default::default() };
        let mine = |s: &Snapshot| s.hunks["src/a.rs"].iter().map(|h| h.mine).collect::<Vec<_>>();
        let saved = [PathBuf::from("/repo/src/a.rs")];
        let first = snap(vec![hunk(1, "a", "A"), hunk(9, "b", "B")]);
        let mut second = snap(vec![hunk(1, "a", "A by me"), hunk(9, "b", "B"), hunk(20, "c", "C")]);
        claim(Some(&first), &mut second, &saved);
        assert_eq!(mine(&second), [true, false, true]);
        let mut third = snap(vec![hunk(1, "a", "A again"), hunk(9, "b", "B"), hunk(20, "c", "C"), hunk(40, "d", "D")]);
        claim(Some(&second), &mut third, &[]);
        assert_eq!(mine(&third), [true, false, true, false]);
        let mut elsewhere = snap(vec![hunk(1, "a", "A by the agent")]);
        claim(Some(&snap(vec![])), &mut elsewhere, &[PathBuf::from("/other/src/a.rs")]);
        assert_eq!((mine(&elsewhere), elsewhere.hunks["src/a.rs"][0].unsure), (vec![false], false));
        let mut reopened = snap(vec![hunk(1, "a", "A")]);
        claim(None, &mut reopened, &[]);
        let mut later = snap(vec![hunk(1, "a", "A"), hunk(9, "b", "B")]);
        claim(Some(&reopened), &mut later, &[]);
        assert_eq!(later.hunks["src/a.rs"].iter().map(|h| (h.mine, h.unsure)).collect::<Vec<_>>(), [(false, true), (false, false)]);
        let review = Review { snapshot: Some(third), ..Default::default() };
        assert!(review.has_own_edits(None) && !review.has_own_edits(Some(&"b.rs".into())));
    }

    #[test]
    fn non_git_folders_get_a_note() {
        let dir = std::env::temp_dir().join(format!("halo-agent-changes-plain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        if crate::git::exec(&dir, &["rev-parse", "--show-toplevel"]).is_err() {
            assert_eq!(run(&dir, Op::Reset, remove).unwrap_err(), NOT_GIT);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rows_open_the_baseline_diff_and_undo_all_asks_first() {
        let ctx = egui::Context::default();
        let mut review = Review::default();
        let change = Change { path: "src/a.rs".into(), state: FileState::Modified };
        review.snapshot = Some(Snapshot { tree: "abc123".into(), entries: vec![(change, Some((3, 1)))], ..Default::default() });
        assert_eq!(review.height(600.0, &Strip::default()), HEADER + ROW + 4.0);
        let frame = |review: &mut Review, events: Vec<Event>| {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 600.0))), events, focused: true, ..Default::default() };
            let mut cmds = vec![];
            let mut out = ctx.run_ui(input, |ui| review.ui(ui, &Theme::dark(), &mut Strip::default(), &mut cmds));
            out.textures_delta.clear();
            cmds
        };
        let click = |review: &mut Review, x: f32, y: f32| {
            let pos = pos2(x, y);
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(review, vec![Event::PointerMoved(pos)]);
            frame(review, vec![button(true)]);
            frame(review, vec![button(false)])
        };
        let cmds = click(&mut review, 60.0, HEADER + ROW / 2.0);
        let args = ["diff", "abc123", "--", "src/a.rs"].map(str::to_owned).to_vec();
        assert_eq!(cmds, [Command::OpenDiff("a.rs (Agent Changes)".into(), args)]);
        assert!(review.confirm.is_none());
        click(&mut review, 244.0, HEADER / 2.0);
        assert_eq!(review.confirm, Some(None));
    }

    #[test]
    fn strip_collapses_resizes_within_limits_and_round_trips() {
        let mut review = Review::default();
        let rows = (0..30).map(|i| (Change { path: format!("f{i}.rs"), state: FileState::Modified }, None)).collect();
        review.snapshot = Some(Snapshot { tree: "abc".into(), entries: rows, ..Default::default() });
        let mut strip = Strip::default();
        assert_eq!(review.height(600.0, &strip), 270.0);
        strip.size = Some(5.0);
        assert_eq!(review.height(600.0, &strip), MIN_LIST);
        strip.size = Some(5000.0);
        assert_eq!(review.height(600.0, &strip), 480.0);
        assert_eq!(review.height(20.0, &strip), MIN_LIST);
        strip.open = false;
        assert_eq!(review.height(600.0, &strip), HEADER);
        let back: Strip = serde_json::from_str(&serde_json::to_string(&strip).unwrap()).unwrap();
        assert_eq!(back, strip);
        assert_eq!(serde_json::from_str::<Strip>("{}").unwrap(), Strip::default());

        let ctx = egui::Context::default();
        let mut strip = Strip::default();
        let mut frame = |strip: &mut Strip, events: Vec<Event>| {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 600.0))), events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, review.height(600.0, strip)));
                ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| review.ui(ui, &Theme::dark(), strip, &mut vec![]));
                review.splitter(ui, &Theme::dark(), rect, strip, 600.0);
            });
            out.textures_delta.clear();
        };
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let (from, to) = (pos2(150.0, 270.0), pos2(150.0, 370.0));
        frame(&mut strip, vec![Event::PointerMoved(from)]);
        frame(&mut strip, vec![button(from, true)]);
        frame(&mut strip, vec![Event::PointerMoved(to)]);
        frame(&mut strip, vec![button(to, false)]);
        assert_eq!(strip.size, Some(370.0));
        let head = pos2(60.0, HEADER / 2.0);
        frame(&mut strip, vec![Event::PointerMoved(head)]);
        frame(&mut strip, vec![button(head, true)]);
        frame(&mut strip, vec![button(head, false)]);
        assert!(!strip.open);
    }
}
