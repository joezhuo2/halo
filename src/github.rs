use crate::app::Halo;
use crate::command::Command;
use crate::ui::{self, Severity, icons};
use eframe::egui;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Forge {
    GitHub,
    GitLab,
    Bitbucket,
    Other,
}

pub fn remote_web(remote: &str) -> Option<(Forge, String)> {
    let remote = remote.trim().trim_end_matches('/');
    let remote = remote.strip_suffix(".git").unwrap_or(remote);
    let (authority, path) = match remote.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?,
        None => remote.split_once(':')?,
    };
    let host = authority.rsplit('@').next()?.split(':').next()?;
    let host = host.trim_start_matches("ssh.").trim_start_matches("altssh.");
    let path = path.trim_matches('/');
    let lower = host.to_ascii_lowercase();
    let forge = match () {
        _ if lower.ends_with("azure.com") || lower.ends_with("visualstudio.com") => return None,
        _ if lower.contains("github") => Forge::GitHub,
        _ if lower.contains("gitlab") => Forge::GitLab,
        _ if lower.contains("bitbucket") => Forge::Bitbucket,
        _ => Forge::Other,
    };
    (!path.is_empty() && host.len() > 1 && !path.contains('\\')).then(|| (forge, format!("https://{host}/{path}")))
}

fn encode(path: &str) -> String {
    let keep = |b: u8| b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@".contains(&b);
    path.split('/').map(|seg| seg.bytes().map(|b| if keep(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>()).collect::<Vec<_>>().join("/")
}

pub fn file_url(forge: Forge, base: &str, rev: &str, path: &str, folder: bool, lines: Option<(usize, usize)>) -> String {
    let (rev, path) = (encode(rev), encode(path));
    let kind = if folder { "tree" } else { "blob" };
    let mut url = match forge {
        Forge::GitLab => format!("{base}/-/{kind}/{rev}/{path}"),
        Forge::Bitbucket => format!("{base}/src/{rev}/{path}"),
        _ => format!("{base}/{kind}/{rev}/{path}"),
    };
    if path.is_empty() {
        url.pop();
    }
    if let Some((a, b)) = lines.filter(|_| !folder) {
        url += &match (forge, a == b) {
            (Forge::Bitbucket, true) => format!("#lines-{a}"),
            (Forge::Bitbucket, false) => format!("#lines-{a}:{b}"),
            (Forge::GitLab, false) => format!("#L{a}-{b}"),
            (_, true) => format!("#L{a}"),
            (_, false) => format!("#L{a}-L{b}"),
        };
    }
    url
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Link {
    Permalink,
    Branch,
    Open,
}

fn pick_remote(dir: &Path) -> Result<(String, String, Option<String>), String> {
    let git = |args: &[&str]| crate::git::read(dir, args).map(|s| s.trim().to_owned());
    let branch = git(&["symbolic-ref", "--short", "-q", "HEAD"]).unwrap_or_default();
    let config = |key: String| git(&["config", "--get", &key]).ok().filter(|v| !v.is_empty());
    let (upstream, merge) = match branch.is_empty() {
        true => (None, None),
        false => (config(format!("branch.{branch}.remote")), config(format!("branch.{branch}.merge"))),
    };
    let remotes = git(&["remote"])?;
    let remotes: Vec<&str> = remotes.lines().map(str::trim).filter(|r| !r.is_empty()).collect();
    let remote = upstream.as_deref().filter(|r| remotes.contains(r)).or(remotes.iter().copied().find(|r| *r == "origin")).or(remotes.first().copied());
    let remote = remote.ok_or_else(|| "This repository has no remote.".to_owned())?.to_owned();
    let merge = merge.filter(|_| upstream.as_deref() == Some(remote.as_str())).and_then(|m| m.strip_prefix("refs/heads/").map(str::to_owned));
    Ok((remote, branch, merge))
}

fn locate(path: &Path, link: Link, lines: Option<(usize, usize)>) -> Result<(String, bool), String> {
    let folder = path.is_dir();
    let dir = if folder { path } else { path.parent().unwrap_or(path) };
    let name = if folder { String::new() } else { path.file_name().unwrap_or_default().to_string_lossy().into_owned() };
    let shown = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let git = |args: &[&str]| crate::git::read(dir, args).map(|s| s.trim().to_owned());
    let prefix = match git(&["rev-parse", "--show-prefix"]) {
        Err(error) if error.starts_with("Could not run") => return Err(error),
        Err(_) => return Err(format!("{shown} is not in a Git repository, so it has no link.")),
        Ok(prefix) => prefix,
    };
    let rel = format!("{prefix}{name}").trim_end_matches('/').to_owned();
    if git(&["cat-file", "-e", &format!("HEAD:{rel}")]).is_err() {
        return Err(format!("{shown} is not in the current commit (untracked or not committed yet), so it has no link."));
    }
    let (remote, branch, merge) = pick_remote(dir)?;
    let url = git(&["remote", "get-url", &remote])?;
    let (forge, base) = remote_web(&url).ok_or_else(|| format!("The remote {remote} is not a GitHub, GitLab or Bitbucket address."))?;
    let sha = git(&["rev-parse", "HEAD"])?;
    let (rev, pushed) = match link {
        Link::Branch => (merge.or(Some(branch).filter(|b| !b.is_empty())).unwrap_or(sha), true),
        _ => (sha, !git(&["branch", "-r", "--contains", "HEAD"]).is_ok_and(|s| s.is_empty())),
    };
    Ok((file_url(forge, &base, &rev, &rel, folder, lines), pushed))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    Running,
    Success,
    Failure,
    #[default]
    Skipped,
}

#[derive(Clone, PartialEq, Eq, Debug, serde::Deserialize)]
pub struct Rollup {
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
}

pub fn rollup(items: &[Rollup]) -> Option<(Combined, String)> {
    let lower = |s: &Option<String>| s.as_deref().unwrap_or_default().to_ascii_lowercase();
    let checks: Vec<Check> = items
        .iter()
        .map(|r| Check {
            state: match r.state.as_deref() {
                Some("SUCCESS") => State::Success,
                Some("PENDING" | "EXPECTED") => State::Running,
                Some(_) => State::Failure,
                None => state(&lower(&r.status), &lower(&r.conclusion)),
            },
            ..Default::default()
        })
        .collect();
    Some((combined(&checks), summary(&checks))).filter(|c| c.0 != Combined::None)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Combined {
    None,
    Running,
    Success,
    Failure,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Check {
    pub name: String,
    pub group: String,
    pub state: State,
    pub url: String,
    pub job: Option<u64>,
    pub run: Option<u64>,
    pub seconds: Option<u64>,
    pub step: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Repo {
    top: PathBuf,
    host: String,
    name: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Snapshot {
    repo: Repo,
    sha: String,
    checks: Vec<Check>,
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn state(status: &str, conclusion: &str) -> State {
    match (status, conclusion) {
        ("completed", "success") => State::Success,
        ("completed", "neutral" | "skipped" | "stale") => State::Skipped,
        ("completed", _) => State::Failure,
        _ => State::Running,
    }
}

fn epoch(s: &str) -> Option<i64> {
    let n = |at: usize, len: usize| -> Option<i64> { s.get(at..at + len)?.parse().ok() };
    let (y, m, d) = (n(0, 4)?, n(5, 2)?, n(8, 2)?);
    let y = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    Some((era * 146097 + doe - 719468) * 86400 + n(11, 2)? * 3600 + n(14, 2)? * 60 + n(17, 2)?)
}

fn seconds(started: &str, completed: &str) -> Option<u64> {
    Some((epoch(completed)? - epoch(started)?).max(0) as u64)
}

pub fn duration(s: u64) -> String {
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, s / 60 % 60),
    }
}

pub fn parse_check_runs(json: &str) -> Result<Vec<Check>, String> {
    let json: Value = serde_json::from_str(json).map_err(|e| format!("Could not read the check runs: {e}"))?;
    let runs = json["check_runs"].as_array().into_iter().flatten();
    Ok(runs
        .map(|c| Check {
            name: text(&c["name"]).to_owned(),
            group: text(&c["app"]["name"]).to_owned(),
            state: state(text(&c["status"]), text(&c["conclusion"])),
            url: text(&c["html_url"]).to_owned(),
            job: c["id"].as_u64().filter(|_| text(&c["app"]["slug"]) == "github-actions"),
            run: None,
            seconds: seconds(text(&c["started_at"]), text(&c["completed_at"])),
            step: None,
        })
        .collect())
}

pub fn parse_statuses(json: &str) -> Vec<Check> {
    let json: Value = serde_json::from_str(json).unwrap_or_default();
    let statuses = json["statuses"].as_array().into_iter().flatten();
    statuses
        .map(|s| Check {
            name: text(&s["context"]).to_owned(),
            group: "Commit Statuses".to_owned(),
            state: match text(&s["state"]) {
                "success" => State::Success,
                "pending" => State::Running,
                _ => State::Failure,
            },
            url: text(&s["target_url"]).to_owned(),
            job: None,
            run: None,
            seconds: None,
            step: None,
        })
        .collect()
}

fn parse_runs(json: &str) -> Vec<(u64, String)> {
    let json: Value = serde_json::from_str(json).unwrap_or_default();
    json["workflow_runs"].as_array().into_iter().flatten().filter_map(|r| Some((r["id"].as_u64()?, text(&r["name"]).to_owned()))).collect()
}

fn enrich(checks: &mut [Check], json: &str, run: u64, workflow: &str) {
    let json: Value = serde_json::from_str(json).unwrap_or_default();
    for job in json["jobs"].as_array().into_iter().flatten() {
        let Some(check) = checks.iter_mut().find(|c| c.job.is_some() && c.job == job["id"].as_u64()) else { continue };
        check.group = workflow.to_owned();
        check.run = Some(run);
        let mut steps = job["steps"].as_array().into_iter().flatten();
        check.step = steps.find(|s| matches!(text(&s["conclusion"]), "failure" | "timed_out")).map(|s| text(&s["name"]).to_owned());
    }
}

pub fn combined(checks: &[Check]) -> Combined {
    let any = |state| checks.iter().any(|c| c.state == state);
    match () {
        _ if any(State::Running) => Combined::Running,
        _ if any(State::Failure) => Combined::Failure,
        _ if any(State::Success) => Combined::Success,
        _ => Combined::None,
    }
}

pub fn summary(checks: &[Check]) -> String {
    let parts = [(State::Success, "passed"), (State::Failure, "failed"), (State::Running, "running"), (State::Skipped, "skipped")];
    let count = |state| checks.iter().filter(|c| c.state == state).count();
    parts.iter().filter(|(s, _)| count(*s) > 0).map(|(s, word)| format!("{} {word}", count(*s))).collect::<Vec<_>>().join(", ")
}

pub fn finished(prev: Option<&Snapshot>, next: &Snapshot) -> Option<Combined> {
    let prev = prev.filter(|p| p.sha == next.sha && p.repo == next.repo)?;
    let now = combined(&next.checks);
    (combined(&prev.checks) == Combined::Running && matches!(now, Combined::Success | Combined::Failure)).then_some(now)
}

pub fn interval(running: bool, focused: bool, shown: bool) -> Option<Duration> {
    (focused && shown).then(|| Duration::from_secs(if running { 30 } else { 300 }))
}

fn first_error(log: &str) -> Option<usize> {
    log.lines().position(|l| l.contains("##[error]")).map(|i| i + 1)
}

fn unavailable(error: &str) -> bool {
    ["Could not run", "gh auth login", "HTTP 401", "HTTP 404"].iter().any(|e| error.contains(e))
}

fn gh(repo: &Repo, args: &[&str]) -> Result<String, String> {
    let mut all = vec!["api"];
    if repo.host != "github.com" {
        all.extend(["--hostname", repo.host.as_str()]);
    }
    all.extend(args);
    crate::git::command("gh", &repo.top, &all)
}

fn load_checks(top: &Path) -> Result<Snapshot, (bool, String)> {
    let hide = |e: String| (true, e);
    let git = |args: &[&str]| crate::git::read(top, args).map(|s| s.trim().to_owned());
    let (remote, ..) = pick_remote(top).map_err(hide)?;
    let url = git(&["remote", "get-url", &remote]).map_err(hide)?;
    let base = match remote_web(&url) {
        Some((Forge::GitHub | Forge::Other, base)) => base,
        _ => return Err(hide(format!("The remote {remote} is not on GitHub."))),
    };
    let (host, name) = base.trim_start_matches("https://").split_once('/').unwrap_or_default();
    let repo = Repo { top: top.to_path_buf(), host: host.to_owned(), name: name.to_owned() };
    let sha = git(&["rev-parse", "@{upstream}"]).or_else(|_| git(&["rev-parse", "HEAD"])).map_err(hide)?;
    let call = |path: String| {
        gh(&repo, &[&path]).map_err(|e| match e.starts_with("Could not run") {
            true => (true, "Install the GitHub CLI (gh) and sign in with gh auth login to see checks.".to_owned()),
            false => (unavailable(&e), e),
        })
    };
    let mut checks = parse_check_runs(&call(format!("repos/{name}/commits/{sha}/check-runs?per_page=100"))?).map_err(|e| (false, e))?;
    checks.extend(parse_statuses(&call(format!("repos/{name}/commits/{sha}/status")).unwrap_or_default()));
    if checks.iter().any(|c| c.job.is_some()) {
        for (id, workflow) in call(format!("repos/{name}/actions/runs?head_sha={sha}&per_page=100")).map(|t| parse_runs(&t)).unwrap_or_default() {
            if let Ok(jobs) = call(format!("repos/{name}/actions/runs/{id}/jobs?per_page=100")) {
                enrich(&mut checks, &jobs, id, &workflow);
            }
        }
    }
    checks.sort_by(|a, b| (&a.group, &a.name).cmp(&(&b.group, &b.name)));
    Ok(Snapshot { repo, sha, checks })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CheckOp {
    Open,
    Log,
    RerunFailed,
    RerunAll,
    Cancel,
}

impl CheckOp {
    pub fn label(self) -> &'static str {
        match self {
            CheckOp::Open => "Open in Browser",
            CheckOp::Log => "View Log",
            CheckOp::RerunFailed => "Re-run Failed Jobs",
            CheckOp::RerunAll => "Re-run All",
            CheckOp::Cancel => "Cancel Run",
        }
    }
}

type Key = (PathBuf, String, Option<(usize, usize)>);

enum Msg {
    Link(Link, Result<(String, bool), String>),
    Checks(PathBuf, Box<Result<Snapshot, (bool, String)>>),
    Log(String, Result<String, String>),
    Done(Result<String, String>),
}

pub struct GitHub {
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    key: Option<Key>,
    snapshot: Option<Snapshot>,
    error: Option<String>,
    hidden: bool,
    loading: bool,
    stale: bool,
    fetched: Option<Instant>,
    picked: Option<(Repo, Vec<Check>)>,
}

impl Default for GitHub {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, key: None, snapshot: None, error: None, hidden: false, loading: false, stale: false, fetched: None, picked: None }
    }
}

impl GitHub {
    fn spawn(&self, ctx: &egui::Context, work: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    fn fetch(&mut self, ctx: &egui::Context) {
        let Some((top, ..)) = self.key.clone() else { return };
        self.loading = true;
        self.spawn(ctx, move || Msg::Checks(top.clone(), Box::new(load_checks(&top))));
    }

    fn tick(&mut self, key: Option<Key>, enabled: bool, focused: bool, ctx: &egui::Context) {
        let Some(key) = key.filter(|_| enabled) else {
            (self.key, self.snapshot, self.error, self.hidden) = (None, None, None, false);
            return;
        };
        if self.key.as_ref() != Some(&key) || std::mem::take(&mut self.stale) {
            if self.key.as_ref().map(|k| &k.0) != Some(&key.0) {
                (self.snapshot, self.error, self.hidden) = (None, None, false);
            }
            self.key = Some(key);
            return self.fetch(ctx);
        }
        let running = self.snapshot.as_ref().is_some_and(|s| combined(&s.checks) == Combined::Running);
        let (Some(every), false) = (interval(running, focused, self.shown()), self.loading) else { return };
        match self.fetched.and_then(|at| (at + every).checked_duration_since(Instant::now())) {
            Some(wait) if !wait.is_zero() => ctx.request_repaint_after(wait),
            _ => self.fetch(ctx),
        }
    }

    fn shown(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| !self.hidden && self.key.is_some() && combined(&s.checks) != Combined::None)
    }

    pub fn status(&self) -> Option<(Combined, String)> {
        let snap = self.snapshot.as_ref().filter(|_| self.shown())?;
        let state = combined(&snap.checks);
        let mut tip = format!("Checks on {}: {}", &snap.sha[..snap.sha.len().min(7)], summary(&snap.checks));
        if let Some(error) = &self.error {
            tip += &format!("\nThe last refresh failed: {}", error.lines().next().unwrap_or_default());
        }
        Some((state, tip + "\nClick to list them"))
    }

    fn take_checks(&mut self, top: PathBuf, result: Result<Snapshot, (bool, String)>, notify: bool) {
        if self.key.as_ref().map(|k| &k.0) != Some(&top) {
            return;
        }
        (self.loading, self.fetched) = (false, Some(Instant::now()));
        match result {
            Ok(next) => {
                if notify && let Some(done) = finished(self.snapshot.as_ref(), &next) {
                    self.announce(done, &next);
                }
                (self.snapshot, self.error, self.hidden) = (Some(next), None, false);
            }
            Err((hidden, error)) => (self.hidden, self.error) = (hidden || self.hidden, Some(error)),
        }
    }

    fn announce(&mut self, done: Combined, snap: &Snapshot) {
        self.picked = Some((snap.repo.clone(), snap.checks.clone()));
        if done == Combined::Success {
            return ui::notify_with(Severity::Info, "CI passed", vec![("Show Checks".into(), Command::ShowChecks)]);
        }
        let failed = snap.checks.iter().position(|c| c.state == State::Failure);
        let name = failed.map_or("", |i| snap.checks[i].name.as_str());
        let log = failed.filter(|i| snap.checks[*i].job.is_some()).map(|i| ("View Log".to_owned(), Command::CheckRun(CheckOp::Log, i, true)));
        ui::notify_with(Severity::Error, format!("CI failed: {name}"), log.into_iter().chain([("Show Checks".to_owned(), Command::ShowChecks)]).collect());
    }
}

fn icon(state: State) -> &'static str {
    match state {
        State::Running => icons::CIRCLE_NOTCH,
        State::Success => icons::CHECK_CIRCLE,
        State::Failure => icons::X_CIRCLE,
        State::Skipped => icons::MINUS_CIRCLE,
    }
}

impl Halo {
    pub(crate) fn poll_github(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        let key = self.git.top().map(|top| (top.to_path_buf(), self.git.branch().unwrap_or_default().to_owned(), self.git.tracking()));
        self.github.tick(key, self.settings.github_checks, focused, ctx);
        while let Ok(msg) = self.github.rx.try_recv() {
            match msg {
                Msg::Link(link, Ok((url, pushed))) => {
                    let warn = "this commit has not been pushed, so the link does not work yet";
                    match (link, pushed) {
                        (Link::Open, true) => ui::open_url(&url),
                        (Link::Open, false) => {
                            ui::open_url(&url);
                            ui::notify(format!("Opened {url}, but {warn}."));
                        }
                        (_, true) => ui::notify_info(format!("Copied {url}")),
                        (_, false) => ui::notify(format!("Copied {url}, but {warn}.")),
                    }
                    if link != Link::Open {
                        ctx.copy_text(url);
                    }
                }
                Msg::Checks(top, result) => self.github.take_checks(top, *result, self.settings.github_checks_notify),
                Msg::Log(title, Ok(text)) => {
                    self.editors.open_text(&title, &text, None);
                    if let Some(line) = first_error(&text) {
                        self.editors.exec(&Command::GoTo(line, 1), &self.settings, ctx);
                    }
                }
                Msg::Done(Ok(text)) => {
                    ui::notify_info(text);
                    self.github.stale = true;
                }
                Msg::Link(_, Err(error)) | Msg::Log(_, Err(error)) | Msg::Done(Err(error)) => ui::notify(error.lines().next().unwrap_or_default()),
            }
        }
    }

    pub(crate) fn exec_github(&mut self, cmd: &Command, ctx: &egui::Context) -> bool {
        use Command::*;
        let result = match cmd {
            CopyPermalink(target) | CopyFileLink(target) | OpenFileOnGitHub(target) => {
                let link = match cmd {
                    CopyPermalink(_) => Link::Permalink,
                    CopyFileLink(_) => Link::Branch,
                    _ => Link::Open,
                };
                let target = match target {
                    Some(path) => Some((path.clone(), None)),
                    None => self.editors.selected_lines().map(|(p, a, b)| (p, Some((a, b)))).or_else(|| self.editors.active_path().map(|p| (p, None))),
                };
                match target {
                    Some((path, lines)) => {
                        self.github.spawn(ctx, move || Msg::Link(link, locate(&path, link, lines)));
                        Ok(())
                    }
                    None => Err("Open a saved file first.".to_owned()),
                }
            }
            ShowChecks => match self.github.snapshot.clone().filter(|_| !self.github.hidden && self.github.key.is_some()) {
                Some(snap) if !snap.checks.is_empty() => {
                    let items = snap.checks.iter().enumerate().map(|(i, c)| {
                        let mut detail: Vec<String> = c.seconds.map(duration).into_iter().collect();
                        detail.extend(c.step.as_ref().map(|s| format!("failed at: {s}")));
                        (format!("{} {} / {}", icon(c.state), c.group, c.name), detail.join(", "), CheckItem(i))
                    });
                    self.search.pick(&format!("Checks on {}", &snap.sha[..snap.sha.len().min(7)]), items.collect());
                    self.github.picked = Some((snap.repo, snap.checks));
                    Ok(())
                }
                Some(_) => Err("No checks ran on the head commit of this branch.".to_owned()),
                None => {
                    self.github.stale = true;
                    Err(self.github.error.clone().unwrap_or_else(|| "The checks of this branch are not loaded yet.".to_owned()))
                }
            },
            CheckItem(i) => match self.github.picked.as_ref().and_then(|(_, list)| list.get(*i)) {
                Some(check) => {
                    let mut ops = vec![CheckOp::Open];
                    ops.extend(check.job.map(|_| CheckOp::Log));
                    if check.run.is_some() {
                        match check.state {
                            State::Running => ops.push(CheckOp::Cancel),
                            State::Failure => ops.extend([CheckOp::RerunFailed, CheckOp::RerunAll]),
                            _ => ops.push(CheckOp::RerunAll),
                        }
                    }
                    let items = ops.into_iter().map(|op| (op.label().to_owned(), check.group.clone(), CheckRun(op, *i, false))).collect();
                    self.search.pick(&check.name, items);
                    Ok(())
                }
                None => Err("The check list changed. Open it again.".to_owned()),
            },
            CheckRun(op, i, confirmed) => match self.github.picked.clone().and_then(|(repo, list)| Some((repo, list.get(*i)?.clone()))) {
                None => Err("The check list changed. Open it again.".to_owned()),
                Some((_, check)) if *op == CheckOp::Open => {
                    ui::open_url(&check.url);
                    Ok(())
                }
                Some((repo, check)) if *op == CheckOp::Log => match check.job {
                    Some(job) => {
                        let title = format!("Log: {}", check.name);
                        self.github.spawn(ctx, move || Msg::Log(title, gh(&repo, &[&format!("repos/{}/actions/jobs/{job}/logs", repo.name)])));
                        Ok(())
                    }
                    None => Err("Only GitHub Actions jobs have a log here.".to_owned()),
                },
                Some((repo, check)) => match check.run {
                    None => Err("This check is not a GitHub Actions run.".to_owned()),
                    Some(_) if !confirmed => {
                        let text = format!("{} of {} ({})?", op.label(), check.group, check.name);
                        ui::notify_with(Severity::Info, text, vec![(op.label().to_owned(), CheckRun(*op, *i, true))]);
                        Ok(())
                    }
                    Some(run) => {
                        let (op, path) = (*op, match op {
                            CheckOp::RerunFailed => "rerun-failed-jobs",
                            CheckOp::Cancel => "cancel",
                            _ => "rerun",
                        });
                        let endpoint = format!("repos/{}/actions/runs/{run}/{path}", repo.name);
                        let done = format!("{} requested for {}.", op.label(), check.group);
                        self.github.spawn(ctx, move || Msg::Done(gh(&repo, &["-X", "POST", &endpoint]).map(|_| done)));
                        Ok(())
                    }
                },
            },
            _ => return false,
        };
        if let Err(error) = result {
            ui::notify(error);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remotes_of_every_form() {
        let gh = remote_web;
        assert_eq!(gh("git@github.com:owner/repo.git"), Some((Forge::GitHub, "https://github.com/owner/repo".into())));
        assert_eq!(gh("ssh://git@github.com:22/owner/repo.git"), Some((Forge::GitHub, "https://github.com/owner/repo".into())));
        assert_eq!(gh("https://user:tok3n@github.com/owner/repo/"), Some((Forge::GitHub, "https://github.com/owner/repo".into())));
        assert_eq!(gh("git@ssh.github.com:owner/repo"), Some((Forge::GitHub, "https://github.com/owner/repo".into())));
        assert_eq!(gh("https://gitlab.com/group/sub/repo.git"), Some((Forge::GitLab, "https://gitlab.com/group/sub/repo".into())));
        assert_eq!(gh("git@bitbucket.org:team/repo.git"), Some((Forge::Bitbucket, "https://bitbucket.org/team/repo".into())));
        assert_eq!(gh("git@git.corp.example:team/repo.git"), Some((Forge::Other, "https://git.corp.example/team/repo".into())));
        assert_eq!(gh("https://dev.azure.com/org/project/_git/repo"), None);
        assert_eq!(gh("/srv/repos/repo.git"), None);
        assert_eq!(gh("file:///srv/repo"), None);
        assert_eq!(gh(r"C:\repos\repo"), None);
    }

    #[test]
    fn builds_file_and_folder_urls_for_each_host() {
        let base = "https://github.com/o/r";
        assert_eq!(file_url(Forge::GitHub, base, "abc", "src/main.rs", false, Some((10, 10))), "https://github.com/o/r/blob/abc/src/main.rs#L10");
        assert_eq!(file_url(Forge::GitHub, base, "abc", "src/main.rs", false, Some((10, 20))), "https://github.com/o/r/blob/abc/src/main.rs#L10-L20");
        assert_eq!(file_url(Forge::Other, "https://ghe.corp/o/r", "abc", "a.rs", false, None), "https://ghe.corp/o/r/blob/abc/a.rs");
        assert_eq!(file_url(Forge::GitLab, "https://gitlab.com/g/r", "abc", "a.rs", false, Some((1, 2))), "https://gitlab.com/g/r/-/blob/abc/a.rs#L1-2");
        assert_eq!(file_url(Forge::GitLab, "https://gitlab.com/g/r", "abc", "a.rs", false, Some((3, 3))), "https://gitlab.com/g/r/-/blob/abc/a.rs#L3");
        assert_eq!(file_url(Forge::Bitbucket, "https://bitbucket.org/t/r", "abc", "a.rs", false, Some((1, 2))), "https://bitbucket.org/t/r/src/abc/a.rs#lines-1:2");
        assert_eq!(file_url(Forge::Bitbucket, "https://bitbucket.org/t/r", "abc", "a.rs", false, Some((4, 4))), "https://bitbucket.org/t/r/src/abc/a.rs#lines-4");
        assert_eq!(file_url(Forge::GitHub, base, "feature/x y", "my dir/a#b?.rs", false, None), "https://github.com/o/r/blob/feature/x%20y/my%20dir/a%23b%3F.rs");
        assert_eq!(file_url(Forge::GitHub, base, "main", "docs/ünï", true, Some((1, 1))), "https://github.com/o/r/tree/main/docs/%C3%BCn%C3%AF");
        assert_eq!(file_url(Forge::GitHub, base, "main", "", true, None), "https://github.com/o/r/tree/main");
        assert_eq!(file_url(Forge::GitLab, "https://gitlab.com/g/r", "main", "src", true, None), "https://gitlab.com/g/r/-/tree/main/src");
    }

    #[test]
    fn locates_files_in_a_repository_and_refuses_untracked_ones() {
        let dir = std::env::temp_dir().join(format!("halo-permalink-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let git = |args: &[&str]| crate::git::run(&dir, args).unwrap();
        git(&["init", "-q", "-b", "trunk"]);
        git(&["config", "user.email", "t@example.com"]);
        git(&["config", "user.name", "t"]);
        std::fs::write(dir.join("src/a b.rs"), "x\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "init"]);
        std::fs::write(dir.join("new.txt"), "x").unwrap();
        assert!(locate(&dir.join("src/a b.rs"), Link::Permalink, None).unwrap_err().contains("no remote"));
        git(&["remote", "add", "upstream", "https://gitlab.com/g/other.git"]);
        git(&["remote", "add", "origin", "git@github.com:o/r.git"]);
        let sha = git(&["rev-parse", "HEAD"]).trim().to_owned();
        let (url, pushed) = locate(&dir.join("src/a b.rs"), Link::Permalink, Some((2, 3))).unwrap();
        assert_eq!(url, format!("https://github.com/o/r/blob/{sha}/src/a%20b.rs#L2-L3"));
        assert!(!pushed);
        assert_eq!(locate(&dir.join("src"), Link::Branch, None).unwrap(), ("https://github.com/o/r/tree/trunk/src".into(), true));
        assert!(locate(&dir.join("new.txt"), Link::Permalink, None).unwrap_err().contains("not in the current commit"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    const RUNS: &str = r#"{"total_count":3,"check_runs":[
        {"id":11,"name":"test","status":"completed","conclusion":"failure","html_url":"https://github.com/o/r/runs/11","started_at":"2026-11-29T10:00:00Z","completed_at":"2026-11-29T10:01:05Z","app":{"slug":"github-actions","name":"GitHub Actions"}},
        {"id":12,"name":"build","status":"in_progress","conclusion":null,"html_url":"https://github.com/o/r/runs/12","started_at":"2026-11-29T10:00:00Z","completed_at":null,"app":{"slug":"github-actions","name":"GitHub Actions"}},
        {"id":13,"name":"codecov","status":"completed","conclusion":"skipped","html_url":"https://codecov.io/x","app":{"slug":"codecov","name":"Codecov"}}]}"#;
    const JOBS: &str = r#"{"jobs":[{"id":11,"run_id":5,"name":"test","steps":[{"name":"Checkout","conclusion":"success"},{"name":"Run cargo test","conclusion":"failure"}]},{"id":12,"run_id":5,"name":"build","steps":[]}]}"#;

    fn snapshot(checks: Vec<Check>) -> Snapshot {
        Snapshot { repo: Repo { top: "/r".into(), host: "github.com".into(), name: "o/r".into() }, sha: "abc".into(), checks }
    }

    #[test]
    fn parses_check_runs_statuses_and_jobs_into_a_combined_state() {
        let mut checks = parse_check_runs(RUNS).unwrap();
        assert_eq!(checks.iter().map(|c| (c.name.as_str(), c.state, c.job)).collect::<Vec<_>>(), [("test", State::Failure, Some(11)), ("build", State::Running, Some(12)), ("codecov", State::Skipped, None)]);
        assert_eq!(checks[0].seconds.map(duration).as_deref(), Some("1m 5s"));
        assert_eq!(checks[1].seconds, None);
        assert_eq!(parse_runs(r#"{"workflow_runs":[{"id":5,"name":"CI"}]}"#), [(5, "CI".to_owned())]);
        enrich(&mut checks, JOBS, 5, "CI");
        assert_eq!((checks[0].group.as_str(), checks[0].run, checks[0].step.as_deref()), ("CI", Some(5), Some("Run cargo test")));
        assert_eq!((checks[2].group.as_str(), checks[2].run), ("Codecov", None));
        assert_eq!(combined(&checks), Combined::Running);
        assert_eq!(summary(&checks), "1 failed, 1 running, 1 skipped");
        checks[1].state = State::Success;
        assert_eq!(combined(&checks), Combined::Failure);
        let statuses = parse_statuses(r#"{"state":"pending","statuses":[{"context":"ci/jenkins","state":"pending","target_url":"https://ci/1"},{"context":"lint","state":"success","target_url":null}]}"#);
        assert_eq!(statuses.iter().map(|c| (c.name.as_str(), c.state)).collect::<Vec<_>>(), [("ci/jenkins", State::Running), ("lint", State::Success)]);
        assert_eq!(combined(&statuses[1..]), Combined::Success);
        assert_eq!(combined(&[]), Combined::None);
        assert!(parse_check_runs("Not Found").is_err());
        assert_eq!(first_error("a\n2026 ##[group]Run x\n2026 ##[error]boom\n"), Some(3));
        let rolled: Vec<Rollup> = serde_json::from_str(r#"[{"__typename":"CheckRun","status":"COMPLETED","conclusion":"SUCCESS"},{"__typename":"CheckRun","status":"COMPLETED","conclusion":"FAILURE"},{"__typename":"StatusContext","state":"SUCCESS"}]"#).unwrap();
        assert_eq!(rollup(&rolled), Some((Combined::Failure, "2 passed, 1 failed".into())));
        assert_eq!(rollup(&rolled[2..]).map(|r| r.0), Some(Combined::Success));
        assert_eq!(rollup(&[]), None);
        assert!(unavailable("HTTP 404: Not Found") &&unavailable("To get started with GitHub CLI, please run:  gh auth login") && !unavailable("HTTP 403: API rate limit exceeded"));
    }

    #[test]
    fn notifies_once_when_a_running_commit_settles() {
        let check = |state| Check { name: "test".into(), group: "CI".into(), state, url: String::new(), job: None, run: None, seconds: None, step: None };
        let (running, passed, failed) = (snapshot(vec![check(State::Running)]), snapshot(vec![check(State::Success)]), snapshot(vec![check(State::Failure)]));
        assert_eq!(finished(None, &passed), None);
        assert_eq!(finished(Some(&running), &running), None);
        assert_eq!(finished(Some(&running), &passed), Some(Combined::Success));
        assert_eq!(finished(Some(&running), &failed), Some(Combined::Failure));
        assert_eq!(finished(Some(&passed), &passed), None);
        let other = Snapshot { sha: "def".into(), ..passed.clone() };
        assert_eq!(finished(Some(&running), &other), None);

        let mut hub = GitHub { key: Some(("/r".into(), "main".into(), None)), ..Default::default() };
        hub.take_checks("/r".into(), Ok(running.clone()), true);
        hub.take_checks("/r".into(), Ok(failed.clone()), true);
        assert!(hub.picked.is_some());
        hub.picked = None;
        hub.take_checks("/r".into(), Ok(failed), true);
        assert!(hub.picked.is_none());
        hub.take_checks("/elsewhere".into(), Ok(running), true);
        assert_eq!(hub.status().map(|s| s.0), Some(Combined::Failure));
        hub.take_checks("/r".into(), Err((false, "HTTP 403: rate limit".into())), true);
        assert!(hub.status().unwrap().1.contains("rate limit"));
        hub.take_checks("/r".into(), Err((true, "gh auth login".into())), true);
        assert_eq!(hub.status(), None);
    }

    #[test]
    fn refreshes_fast_while_running_slowly_when_settled_and_never_unfocused_or_hidden() {
        assert_eq!(interval(true, true, true), Some(Duration::from_secs(30)));
        assert_eq!(interval(false, true, true), Some(Duration::from_secs(300)));
        assert_eq!(interval(true, false, true), None);
        assert_eq!(interval(true, true, false), None);
        let ctx = egui::Context::default();
        let mut hub = GitHub::default();
        let key = Some((PathBuf::from("/nowhere/halo-checks"), "main".to_owned(), None));
        hub.tick(key.clone(), false, true, &ctx);
        assert!(!hub.loading && hub.key.is_none());
        hub.tick(key.clone(), true, true, &ctx);
        assert!(hub.loading);
        hub.loading = false;
        hub.fetched = Some(Instant::now());
        hub.snapshot = Some(snapshot(vec![]));
        hub.tick(key.clone(), true, true, &ctx);
        assert!(!hub.loading);
        hub.fetched = None;
        hub.tick(key.clone(), true, true, &ctx);
        assert!(!hub.loading, "nothing is shown, so nothing is polled");
        hub.snapshot = Some(snapshot(vec![Check { name: "t".into(), group: "CI".into(), state: State::Running, url: String::new(), job: None, run: None, seconds: None, step: None }]));
        hub.fetched = Some(Instant::now());
        hub.tick(key.clone(), true, true, &ctx);
        assert!(!hub.loading, "not due for 30 s");
        hub.fetched = None;
        hub.tick(key.clone(), true, false, &ctx);
        assert!(!hub.loading, "unfocused windows do not poll");
        hub.tick(key, true, true, &ctx);
        assert!(hub.loading);
    }
}
