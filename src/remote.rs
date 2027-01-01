pub(crate) mod proto;
mod view;

use crate::app::Halo;
use crate::command::Command;
use crate::settings::Settings;
use crate::theme::Theme;
use crate::ui::{self, icons};
use crate::workbench::View;
use eframe::egui::{self, Align2, FontId, Key, Rect, RichText, ScrollArea, Sense, TextEdit, Ui, UiBuilder, pos2, vec2};
use proto::{Entry, Exec, Hit, Info, Session, Transport};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Connect,
    Disconnect,
    OpenFolder,
    NewFile,
    NewFolder,
    Rename,
    Delete,
    Download,
    Upload,
    Refresh,
    CopyPath,
    Terminal,
    Search,
    Forward,
    StopForward,
    Open,
    Forget,
    Attach,
    AttachPick,
    AttachTo,
    Share,
    StopShare,
}

impl Op {
    pub const PALETTE: &[Op] = &[
        Op::Connect, Op::Disconnect, Op::OpenFolder, Op::NewFile, Op::NewFolder, Op::Rename, Op::Delete, Op::Download, Op::Upload, Op::Refresh, Op::CopyPath,
        Op::Terminal, Op::Search, Op::Forward, Op::StopForward, Op::Attach, Op::Share, Op::StopShare,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Op::Connect => "Remote: Connect to Host...",
            Op::Disconnect => "Remote: Disconnect",
            Op::OpenFolder => "Remote: Open Remote Folder...",
            Op::NewFile => "Remote: New File...",
            Op::NewFolder => "Remote: New Folder...",
            Op::Rename => "Remote: Rename...",
            Op::Delete => "Remote: Delete...",
            Op::Download => "Remote: Download to Local Folder...",
            Op::Upload => "Remote: Upload Local File...",
            Op::Refresh => "Remote: Refresh",
            Op::CopyPath => "Remote: Copy Remote Path",
            Op::Terminal => "Remote: Open Terminal on Host",
            Op::Search => "Remote: Search on Host",
            Op::Forward => "Remote: Forward a Port...",
            Op::StopForward => "Remote: Stop Port Forward...",
            Op::Open => "Remote: Open File",
            Op::Forget => "Remote: Forget Host",
            Op::Attach | Op::AttachPick => "Remote: Attach to Running Container...",
            Op::AttachTo => "Remote: Attach to Container",
            Op::Share => "Ports: Share a Port Publicly...",
            Op::StopShare => "Ports: Stop Sharing a Port...",
        }
    }

    fn short(self) -> &'static str {
        self.label().trim_start_matches("Remote: ")
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Node {
    pub host: String,
    pub path: String,
    pub dir: bool,
    pub line: usize,
}

pub fn cache_dir() -> PathBuf {
    crate::settings::dir().join("remote-cache")
}

pub fn container_node(name: &str) -> Node {
    host_node(&format!("{}{name}", proto::CONTAINER))
}

fn prune(dir: &Path, keep: &HashSet<&Path>) {
    for path in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        match std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
            true => {
                prune(&path, keep);
                let _ = std::fs::remove_dir(&path);
            }
            false if keep.contains(path.as_path()) => {}
            false => drop(std::fs::remove_file(&path)),
        }
    }
}

pub(crate) fn clear_cache(keep: &[File]) {
    prune(&cache_dir(), &keep.iter().map(|f| f.local.as_path()).collect());
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    List(String),
    Open { path: String, local: PathBuf, part: PathBuf, have: Option<String> },
    Save { path: String, local: PathBuf, expect: String, force: bool },
    Create { path: String, dir: bool },
    Rename(String, String),
    Delete(String),
    Download { path: String, dir: bool, to: PathBuf },
    Upload { from: PathBuf, to: String, replace: bool },
}

enum Event {
    Connected(Result<Info, String>),
    Dropped(String),
    Listed(String, Result<Vec<Entry>, String>),
    Opened { path: String, local: PathBuf, part: Option<PathBuf>, sig: String },
    NotOpened { local: PathBuf, error: String },
    Saved { local: PathBuf, result: Result<String, String> },
    Conflict(Job),
    Exists(Job),
    Changed { dir: String, open: Option<String> },
    Renamed(String, String),
    Done(String),
    Failed(String),
    Hits(Vec<Hit>),
    Searched(Option<String>),
    ForwardEnded(String),
}

struct Msg {
    host: String,
    seq: u64,
    event: Event,
}

#[derive(Clone)]
struct Wire {
    host: String,
    seq: u64,
    tx: Sender<Msg>,
    ctx: egui::Context,
}

impl Wire {
    fn send(&self, event: Event) {
        let _ = self.tx.send(Msg { host: self.host.clone(), seq: self.seq, event });
        self.ctx.request_repaint();
    }
}

pub(crate) struct Kill(pub(crate) Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn last_line(text: &str, fallback: &str) -> String {
    text.trim().lines().last().unwrap_or(fallback).trim().to_owned()
}

struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn work(transport: Arc<dyn Transport>, jobs: Receiver<Job>, stop: Arc<AtomicBool>, wire: Wire) {
    match Session::open(transport.command()) {
        Ok((session, err, info)) => {
            wire.send(Event::Connected(Ok(info)));
            let watch = wire.clone();
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = BufReader::new(err).read_to_string(&mut text);
                watch.send(Event::Dropped(last_line(&text, "The connection ended.")));
            });
            serve(session, &jobs, &stop, &wire);
        }
        Err(error) => wire.send(Event::Connected(Err(error))),
    }
    for job in jobs {
        wire.send(refuse(job));
    }
}

fn serve(mut session: Session, jobs: &Receiver<Job>, stop: &AtomicBool, wire: &Wire) {
    for job in jobs {
        if stop.load(Ordering::Relaxed) {
            return wire.send(refuse(job));
        }
        wire.send(run(&mut session, job, stop));
        if session.broken {
            return;
        }
    }
}

fn refuse(job: Job) -> Event {
    const WHY: &str = "The connection to the host ended first.";
    match job {
        Job::List(dir) => Event::Listed(dir, Err(WHY.into())),
        Job::Open { path, local, .. } => Event::NotOpened { local, error: format!("{path} was not opened. {WHY}") },
        Job::Save { local, .. } => Event::Saved { local, result: Err(WHY.into()) },
        Job::Create { path, .. } => Event::Failed(format!("{path} was not created. {WHY}")),
        Job::Rename(path, _) => Event::Failed(format!("{path} was not renamed. {WHY}")),
        Job::Delete(path) => Event::Failed(format!("{path} was not deleted. {WHY}")),
        Job::Download { path, .. } => Event::Failed(format!("{path} was not downloaded. {WHY}")),
        Job::Upload { to, .. } => Event::Failed(format!("{to} was not uploaded. {WHY}")),
    }
}

fn store(local: &Path, data: &[u8]) -> Result<(), String> {
    let write = local.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(local, data));
    write.map_err(|e| format!("Could not write {}: {e}", local.display()))
}

fn read_local(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))
}

fn read_upload(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    match std::fs::metadata(path).map(|m| m.len()) {
        Ok(len) if len > limit => Err(format!("{} is larger than {} MB, the most Halo uploads. Copy it with scp instead.", path.display(), limit >> 20)),
        _ => read_local(path),
    }
}

#[derive(Default)]
struct Tally {
    files: usize,
    skipped: Vec<String>,
}

impl Tally {
    fn text(&self, to: &Path) -> String {
        let done = format!("Downloaded {} files to {}.", self.files, to.display());
        match self.skipped.len() {
            0 => done,
            n => format!("{done} {n} skipped: {}{}", self.skipped[..n.min(3)].join("; "), if n > 3 { format!("; and {} more.", n - 3) } else { String::new() }),
        }
    }
}

fn download(s: &mut Session, path: &str, dir: bool, to: &Path, tally: &mut Tally, depth: usize, stop: &AtomicBool) -> Result<(), String> {
    let name = proto::name(path);
    if let Some(why) = proto::name_problem(name) {
        return Err(format!("{path} cannot be downloaded: {name} {why}."));
    }
    let target = to.join(name);
    if target.exists() {
        if depth == 0 {
            return Err(format!("{} already exists.", target.display()));
        }
        tally.skipped.push(format!("{path} (its name differs only in letter case from another one)"));
        return Ok(());
    }
    if !dir {
        let data = match s.read(path) {
            Ok((data, _)) => data,
            Err(error) if depth == 0 || s.broken => return Err(error),
            Err(error) => {
                tally.skipped.push(error.trim_end_matches('.').to_owned());
                return Ok(());
            }
        };
        tally.files += 1;
        return store(&target, &data);
    }
    std::fs::create_dir_all(&target).map_err(|e| format!("Could not create {}: {e}", target.display()))?;
    let entries = match s.list(path) {
        Ok(entries) => entries,
        Err(error) if depth == 0 || s.broken => return Err(error),
        Err(error) => {
            tally.skipped.push(error.trim_end_matches('.').to_owned());
            return Ok(());
        }
    };
    for entry in &entries {
        if stop.load(Ordering::Relaxed) {
            return Err(format!("Stopped after {} files: the host was disconnected.", tally.files));
        }
        if tally.files >= 10_000 || depth >= 32 || entries.len() > proto::ENTRIES {
            return Err(format!("Stopped after {} files: the folder is too large or too deep.", tally.files));
        }
        let inner = proto::join(path, &entry.name);
        match entry.problem {
            Some(why) => tally.skipped.push(format!("{inner} {why}")),
            None if entry.link => tally.skipped.push(format!("{inner} is a link to a folder")),
            None => download(s, &inner, entry.dir, &target, tally, depth + 1, stop)?,
        }
    }
    Ok(())
}

fn run(s: &mut Session, job: Job, stop: &AtomicBool) -> Event {
    match job {
        Job::List(dir) => {
            let result = s.list(&dir);
            Event::Listed(dir, result)
        }
        Job::Open { path, local, part, have } => {
            if let Some(sig) = have
                && s.stat(&path).is_ok_and(|now| now.as_ref() == Some(&sig))
            {
                return Event::Opened { path, local, part: None, sig };
            }
            match s.read(&path).and_then(|(data, sig)| store(&part, &data).map(|_| sig)) {
                Ok(sig) => Event::Opened { path, local, part: Some(part), sig },
                Err(error) => Event::NotOpened { local, error },
            }
        }
        Job::Save { path, local, expect, force } => {
            let changed = if force { Ok(false) } else { s.stat(&path).map(|sig| sig.as_deref() != Some(expect.as_str()) && (sig.is_none() || sig.as_ref() != s.written.get(&path))) };
            match changed {
                Ok(true) => Event::Conflict(Job::Save { path, local, expect, force: true }),
                Ok(false) => {
                    let result = read_local(&local).and_then(|bytes| s.write(&path, &bytes));
                    if let Ok(sig) = &result {
                        s.written.insert(path, sig.clone());
                    }
                    Event::Saved { local, result }
                }
                Err(error) => Event::Saved { local, result: Err(error) },
            }
        }
        Job::Create { path, dir } => match s.create(&path, dir) {
            Ok(()) => Event::Changed { dir: proto::parent(&path), open: (!dir).then_some(path) },
            Err(error) => Event::Failed(error),
        },
        Job::Rename(from, to) => match s.rename(&from, &to) {
            Ok(()) => Event::Renamed(from, to),
            Err(error) => Event::Failed(error),
        },
        Job::Delete(path) => match s.delete(&path) {
            Ok(()) => Event::Changed { dir: proto::parent(&path), open: None },
            Err(error) => Event::Failed(error),
        },
        Job::Download { path, dir, to } => {
            let mut tally = Tally::default();
            match download(s, &path, dir, &to, &mut tally, 0, stop) {
                Ok(()) => Event::Done(tally.text(&to)),
                Err(error) => Event::Failed(error),
            }
        }
        Job::Upload { from, to, replace } => {
            let exists = if replace { Ok(false) } else { s.stat(&to).map(|sig| sig.is_some()) };
            match exists.and_then(|exists| if exists { Ok(None) } else { read_upload(&from, proto::LIMIT).and_then(|bytes| s.write(&to, &bytes)).map(Some) }) {
                Ok(None) => Event::Exists(Job::Upload { from, to, replace: true }),
                Ok(Some(_)) => Event::Changed { dir: proto::parent(&to), open: None },
                Err(error) => Event::Failed(error),
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum State {
    Connecting,
    Ready(Info),
    Failed(String),
    Dropped(String),
}

type Listing = Option<Result<Vec<Entry>, String>>;

struct Link {
    host: String,
    transport: Arc<dyn Transport>,
    seq: u64,
    state: State,
    jobs: Option<Sender<Job>>,
    _stop: Stop,
    root: Option<String>,
    dirs: HashMap<String, Listing>,
    open: HashSet<String>,
    expanded: bool,
    save: bool,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct File {
    host: String,
    path: String,
    local: PathBuf,
    sig: String,
    held: bool,
    #[serde(skip)]
    uploads: usize,
    #[serde(skip)]
    moved: bool,
}

struct Forward {
    id: u64,
    host: String,
    local: u16,
    remote: u16,
    _child: Kill,
}

#[derive(Clone, Debug, PartialEq)]
enum Ask {
    Connect,
    Folder(String),
    NewFile(String, String),
    NewFolder(String, String),
    Rename(String, String),
    Forward(String),
}

enum Dialog {
    Input { ask: Ask, title: String, text: String, local: String },
    Confirm { title: String, text: String, button: String, host: String, job: Job, reconnect: bool },
    Share { title: String, text: String, button: String, port: u16, client: crate::tunnel::Client },
}

enum Answer {
    Input(Ask, String, String),
    Confirm(String, Job, bool),
    Share(u16, crate::tunnel::Client),
    Keep(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Host,
    Dir,
    File,
    Note,
    Problem,
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    node: Node,
    kind: Kind,
    depth: usize,
    label: String,
    detail: String,
    open: Option<bool>,
    problem: Option<&'static str>,
}

pub struct Remote {
    links: Vec<Link>,
    config: Option<Vec<String>>,
    config_read: Option<std::time::Instant>,
    files: Vec<File>,
    opening: HashMap<PathBuf, usize>,
    closed: HashMap<PathBuf, Node>,
    pub(crate) leaving: bool,
    forwards: Vec<Forward>,
    pub(crate) tunnels: crate::tunnel::Tunnels,
    search: Option<(u64, Kill)>,
    hits_at: (String, String),
    hits: Vec<Hit>,
    hits_note: Option<String>,
    query: String,
    selected: Option<Node>,
    dialog: Option<Dialog>,
    asks: std::collections::VecDeque<Dialog>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    next: u64,
}

impl Default for Remote {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            links: vec![],
            config: None,
            config_read: None,
            files: vec![],
            opening: HashMap::new(),
            closed: HashMap::new(),
            leaving: false,
            forwards: vec![],
            tunnels: Default::default(),
            search: None,
            hits_at: Default::default(),
            hits: vec![],
            hits_note: None,
            query: String::new(),
            selected: None,
            dialog: None,
            asks: Default::default(),
            tx,
            rx,
            next: 0,
        }
    }
}

fn host_node(host: &str) -> Node {
    Node { host: host.to_owned(), ..Default::default() }
}

fn input(ask: Ask, title: &str, text: String) -> Dialog {
    Dialog::Input { ask, title: title.to_owned(), text, local: String::new() }
}

fn saves(dialog: &Dialog) -> Option<&Path> {
    match dialog {
        Dialog::Confirm { job: Job::Save { local, .. }, .. } => Some(local),
        _ => None,
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

fn check(ask: &Ask, text: &str, local: &str) -> Result<(), String> {
    let text = text.trim();
    match ask {
        Ask::Connect => proto::parse_target(text).map(|_| ()),
        Ask::Folder(_) if text.starts_with('/') || text == "~" || text.starts_with("~/") => Ok(()),
        Ask::Folder(_) => Err("Type an absolute path such as /var/www, or ~ for the home folder.".into()),
        Ask::NewFile(..) | Ask::NewFolder(..) | Ask::Rename(..) if text.is_empty() || text == "." || text == ".." || text.contains(['/', '\0']) => {
            Err("Type a name without a slash.".into())
        }
        Ask::Forward(_) => {
            let port = |p: &str| p.trim().parse::<u16>().ok().filter(|p| *p > 0);
            match (port(text), local.trim().is_empty() || port(local).is_some()) {
                (Some(_), true) => Ok(()),
                _ => Err("Ports are numbers from 1 to 65535.".into()),
            }
        }
        _ => Ok(()),
    }
}

impl Remote {
    fn ask(&mut self, dialog: Dialog) {
        let same = self.dialog.iter_mut().chain(&mut self.asks).find(|d| saves(d).is_some() && saves(d) == saves(&dialog));
        if let Some(same) = same {
            *same = dialog;
        } else if self.dialog.is_none() {
            self.dialog = Some(dialog);
        } else {
            self.asks.push_back(dialog);
        }
    }

    fn waits(&self, file: &File) -> bool {
        file.uploads > 0 || self.dialog.iter().chain(&self.asks).any(|d| saves(d) == Some(&file.local))
    }

    pub(crate) fn pending(&self) -> bool {
        self.files.iter().any(|f| self.waits(f))
    }

    pub(crate) fn kept(&self, editors: &crate::editor::Editors) -> Vec<File> {
        let held = |f: &File| editors.held.contains_key(&f.local);
        self.files.iter().filter(|f| held(f) || editors.has_open(|p| p == f.local)).map(|f| File { held: held(f), ..f.clone() }).collect()
    }

    pub(crate) fn restore(&mut self, files: &[File], editors: &mut crate::editor::Editors) {
        for file in files.iter().filter(|f| f.local.starts_with(cache_dir()) && f.local.is_file()) {
            editors.remote.insert(file.local.clone(), format!("{}:{}", file.host, file.path));
            if file.held {
                editors.held.insert(file.local.clone(), None);
            }
            self.files.push(file.clone());
        }
    }

    fn link(&self, host: &str) -> Option<&Link> {
        self.links.iter().find(|l| l.host == host)
    }

    fn link_mut(&mut self, host: &str) -> Option<&mut Link> {
        self.links.iter_mut().find(|l| l.host == host)
    }

    fn info(&self, host: &str) -> Option<&Info> {
        match &self.link(host)?.state {
            State::Ready(info) => Some(info),
            _ => None,
        }
    }

    fn ready(&self) -> Vec<String> {
        self.links.iter().filter(|l| matches!(l.state, State::Ready(_))).map(|l| l.host.clone()).collect()
    }

    fn hosts(&self, settings: &Settings) -> Vec<(String, &'static str)> {
        let mut out: Vec<(String, &'static str)> = vec![];
        let config = self.config.iter().flatten();
        let all = settings.remote_hosts.iter().map(|h| (h, "saved")).chain(config.map(|h| (h, "ssh config"))).chain(self.links.iter().map(|l| (&l.host, "")));
        for (host, origin) in all {
            if !out.iter().any(|o| o.0 == *host) {
                out.push((host.clone(), origin));
            }
        }
        out
    }

    fn load_config(&mut self) {
        if self.config.is_none() || self.config_read.is_some_and(|at| at.elapsed().as_secs() >= 2) {
            let text = dirs::home_dir().map(|home| proto::read_config(&home.join(".ssh").join("config"), &home, &mut HashSet::new()));
            (self.config, self.config_read) = (Some(proto::config_hosts(&text.unwrap_or_default())), Some(std::time::Instant::now()));
        }
    }

    fn connect(&mut self, host: &str, transport: Arc<dyn Transport>, save: bool, ctx: &egui::Context) {
        self.next += 1;
        let (seq, (jobs, rx)) = (self.next, channel());
        let wire = Wire { host: host.to_owned(), seq, tx: self.tx.clone(), ctx: ctx.clone() };
        let worker = transport.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || work(worker, rx, stopped, wire));
        let fresh = Link { host: host.to_owned(), transport, seq, state: State::Connecting, jobs: Some(jobs), _stop: Stop(stop), root: None, dirs: HashMap::new(), open: HashSet::new(), expanded: true, save };
        match self.links.iter_mut().find(|l| l.host == host) {
            Some(link) => *link = Link { root: link.root.take(), open: std::mem::take(&mut link.open), save: save || link.save, ..fresh },
            None => self.links.push(fresh),
        }
    }

    fn disconnect(&mut self, host: &str) {
        self.links.retain(|l| l.host != host);
        self.forwards.retain(|f| f.host != host);
        if self.search.is_some() && self.hits_at.0 == host {
            self.cancel_search();
        }
    }

    fn send(&mut self, host: &str, job: Job) -> bool {
        self.link(host).and_then(|l| l.jobs.as_ref()).is_some_and(|jobs| jobs.send(job).is_ok())
    }

    fn list(&mut self, host: &str, dir: &str) {
        if let Some(link) = self.link_mut(host) {
            link.dirs.insert(dir.to_owned(), None);
        }
        self.send(host, Job::List(dir.to_owned()));
    }

    fn refresh(&mut self, host: &str, dir: Option<&str>) {
        let Some(link) = self.link(host) else { return };
        let dirs: Vec<String> = match dir {
            Some(dir) => vec![dir.to_owned()],
            None => {
                let root = link.root.as_deref().unwrap_or("/");
                let inside = |d: &str| d == root || d.strip_prefix(root.trim_end_matches('/')).is_some_and(|rest| rest.starts_with('/'));
                link.open.iter().filter(|d| inside(d)).cloned().collect()
            }
        };
        if dir.is_none() {
            self.link_mut(host).into_iter().for_each(|l| l.dirs.clear());
        }
        for dir in dirs {
            self.list(host, &dir);
        }
    }

    fn cancel_search(&mut self) {
        if self.search.take().is_some() {
            self.hits_note = Some("Search cancelled.".into());
        }
    }

    fn start_search(&mut self, host: &str, dir: &str, ctx: &egui::Context) -> Result<(), String> {
        let needle = self.query.trim().to_owned();
        if needle.is_empty() || needle.contains(['\n', '\0']) {
            return Err("Type one line of text to search for.".into());
        }
        let (Some(link), Some(info)) = (self.link(host), self.info(host)) else { return Err(format!("Connect to {host} first.")) };
        let script = proto::search_script(dir, &needle, info.grep_exclude)?;
        let (child, out, err) = proto::start_search(link.transport.command(), &script)?;
        self.next += 1;
        let wire = Wire { host: host.to_owned(), seq: self.next, tx: self.tx.clone(), ctx: ctx.clone() };
        let base = dir.to_owned();
        std::thread::spawn(move || {
            let (mut reader, mut batch, mut line, mut ended) = (BufReader::new(out), vec![], vec![], false);
            while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                let text = String::from_utf8_lossy(&line).trim_end_matches(['\n', '\r']).to_owned();
                ended |= text == proto::SEARCHED;
                batch.extend(proto::parse_hit(&base, &text));
                line.clear();
                if batch.len() >= 64 || (reader.buffer().is_empty() && !batch.is_empty()) {
                    wire.send(Event::Hits(std::mem::take(&mut batch)));
                }
            }
            let mut text = String::new();
            let _ = BufReader::new(err).read_to_string(&mut text);
            wire.send(Event::Searched((!ended).then(|| last_line(&text, "The connection ended."))));
        });
        (self.hits, self.hits_note, self.hits_at) = (vec![], None, (host.to_owned(), dir.to_owned()));
        self.search = Some((self.next, Kill(child)));
        Ok(())
    }

    fn forward(&mut self, host: &str, remote: u16, local: u16, ctx: &egui::Context) -> Result<(), String> {
        if self.forwards.iter().any(|f| f.local == local) {
            return Err(format!("Halo already forwards local port {local}."));
        }
        std::net::TcpListener::bind(("127.0.0.1", local)).map_err(|e| format!("Local port {local} is taken: {e}"))?;
        let target = proto::parse_target(host)?;
        let mut command = crate::terminal::hidden_command("ssh");
        let bind = format!("127.0.0.1:{local}:localhost:{remote}");
        command.args(["-N", "-n", "-T", "-o", "BatchMode=yes", "-o", "ExitOnForwardFailure=yes", "-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=15", "-L", &bind]).args(target.args());
        let mut child = proto::spawn(command)?;
        let err = child.stderr.take();
        self.next += 1;
        let wire = Wire { host: host.to_owned(), seq: self.next, tx: self.tx.clone(), ctx: ctx.clone() };
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut err) = err {
                let _ = err.read_to_string(&mut text);
            }
            wire.send(Event::ForwardEnded(last_line(&text, "ssh exited.")));
        });
        self.forwards.push(Forward { id: self.next, host: host.to_owned(), local, remote, _child: Kill(child) });
        Ok(())
    }

    fn tree(&self, link: &Link, dir: &str, depth: usize, rows: &mut Vec<Row>) {
        let note = |label: &str, kind| Row { node: host_node(&link.host), kind, depth, label: label.to_owned(), detail: String::new(), open: None, problem: None };
        let entries = match link.dirs.get(dir) {
            None | Some(None) => return rows.push(note("Loading...", Kind::Note)),
            Some(Some(Err(error))) => return rows.push(note(error, Kind::Note)),
            Some(Some(Ok(entries))) => entries,
        };
        if entries.is_empty() {
            rows.push(note("Empty folder.", Kind::Note));
        }
        for e in entries.iter().take(proto::ENTRIES) {
            let path = proto::join(dir, &e.name);
            let node = Node { host: link.host.clone(), path: path.clone(), dir: e.dir, line: 0 };
            let open = (e.dir && !e.lossy).then(|| link.open.contains(&path));
            let problem = if e.lossy || !e.dir { e.problem } else { None };
            rows.push(Row { node, kind: if e.dir { Kind::Dir } else { Kind::File }, depth, label: e.name.clone(), detail: String::new(), open, problem });
            if open == Some(true) && depth < 64 {
                self.tree(link, &path, depth + 1, rows);
            }
        }
        if entries.len() > proto::ENTRIES {
            rows.push(note(&format!("Only the first {} entries are shown.", proto::ENTRIES), Kind::Note));
        }
    }

    fn rows(&self, settings: &Settings) -> Vec<Row> {
        let mut rows = vec![];
        for (host, origin) in self.hosts(settings) {
            let link = self.link(&host);
            let detail = match link.map(|l| &l.state) {
                None => origin,
                Some(State::Connecting) => "connecting...",
                Some(State::Ready(_)) => "connected",
                Some(State::Failed(_)) => "could not connect",
                Some(State::Dropped(_)) => "disconnected",
            };
            let open = link.filter(|l| matches!(l.state, State::Ready(_))).map(|l| l.expanded);
            let label = host.strip_prefix(proto::CONTAINER).map_or_else(|| host.clone(), |name| format!("{name} (container)"));
            rows.push(Row { node: host_node(&host), kind: Kind::Host, depth: 0, label, detail: detail.into(), open, problem: None });
            let Some(link) = link else { continue };
            match &link.state {
                State::Failed(error) | State::Dropped(error) => rows.push(Row { node: host_node(&host), kind: Kind::Problem, depth: 1, label: error.clone(), detail: String::new(), open: None, problem: None }),
                State::Ready(_) if link.expanded => {
                    let root = link.root.clone().unwrap_or_else(|| "/".into());
                    let open = link.open.contains(&root);
                    rows.push(Row { node: Node { host: host.clone(), path: root.clone(), dir: true, line: 0 }, kind: Kind::Dir, depth: 1, label: root.clone(), detail: String::new(), open: Some(open), problem: None });
                    if open {
                        self.tree(link, &root, 2, &mut rows);
                    }
                }
                State::Connecting => rows.push(Row { node: host_node(&host), kind: Kind::Note, depth: 1, label: "Connecting...".into(), detail: String::new(), open: None, problem: None }),
                State::Ready(_) => {}
            }
        }
        rows
    }

    fn ops(&self, row: &Row, settings: &Settings) -> Vec<Op> {
        let ready = self.info(&row.node.host).is_some();
        match row.kind {
            Kind::Host if ready => {
                let mut ops = vec![Op::Disconnect, Op::OpenFolder, Op::Refresh, Op::Terminal];
                if !proto::is_container(&row.node.host) {
                    ops.push(Op::Forward);
                }
                ops
            }
            Kind::Host => {
                let mut ops = vec![Op::Connect, Op::Terminal];
                if !proto::is_container(&row.node.host) {
                    ops.push(Op::Forward);
                }
                if settings.remote_hosts.contains(&row.node.host) {
                    ops.push(Op::Forget);
                }
                ops
            }
            Kind::Dir if ready => vec![Op::NewFile, Op::NewFolder, Op::Upload, Op::Download, Op::Rename, Op::Delete, Op::Refresh, Op::CopyPath, Op::Terminal, Op::Search],
            Kind::File if ready && row.problem.is_none() => vec![Op::Open, Op::Download, Op::Rename, Op::Delete, Op::CopyPath, Op::Terminal],
            Kind::File if ready => vec![Op::Rename, Op::Delete, Op::CopyPath],
            _ => vec![],
        }
    }
}

fn share_text(port: u16, node: &Node, client: crate::tunnel::Client) -> String {
    let process = match (node.host.is_empty(), node.path.is_empty()) {
        (true, _) => "no process was found".to_owned(),
        (false, true) => node.host.clone(),
        (false, false) => format!("{} (pid {})", node.host, node.path),
    };
    format!(
        "This publishes port {port} of this computer to the internet. Listening on it: {process}. Halo will run: {}\n\nAnyone who gets the public address can reach that port without signing in until you stop the tunnel in the Ports tab or close Halo.",
        client.line(port)
    )
}

impl Halo {
    fn remote_transport(&self, host: &str) -> Result<Arc<dyn Transport>, String> {
        if proto::is_container(host) {
            let name = proto::container_of(host)?;
            let (program, args) = self.docker.command(crate::docker::exec_args(false, None, None, name, &["sh"]));
            return Ok(Arc::new(Exec(program, args)));
        }
        Ok(Arc::new(proto::Ssh(proto::parse_target(host)?)))
    }

    fn remote_connect(&mut self, host: &str, save: bool, ctx: &egui::Context) {
        match self.remote_transport(host) {
            Ok(transport) => {
                self.remote.connect(host, transport, save && !proto::is_container(host), ctx);
                self.reveal(View::Remote);
            }
            Err(error) => ui::notify_error(error),
        }
    }

    fn remote_hosts(&mut self, edit: impl FnOnce(&mut Vec<String>), ctx: &egui::Context) {
        use crate::layers::{self, Layer};
        let mut list = layers::scoped(Layer::User, None).remote_hosts;
        edit(&mut list);
        layers::write(Layer::User, None, &[("remote_hosts".to_owned(), serde_json::to_value(list).ok())]);
        self.settings = Settings::load();
        self.apply_settings(ctx);
    }

    pub(crate) fn remote_saved(&mut self, saved: &[PathBuf], ctx: &egui::Context) {
        for local in saved {
            if self.remote.files.iter().any(|f| f.local == *local) {
                self.editors.hold(local);
                self.remote_upload(local, false, ctx);
            }
        }
    }

    fn remote_upload(&mut self, local: &Path, force: bool, ctx: &egui::Context) {
        let Some(at) = self.remote.files.iter().position(|f| f.local == local) else { return };
        let File { host, path, sig, .. } = self.remote.files[at].clone();
        let job = Job::Save { path: path.clone(), local: local.to_path_buf(), expect: sig, force };
        if self.remote.send(&host, job.clone()) {
            self.remote.files[at].uploads += 1;
            return;
        }
        let text = format!("Halo is not connected to {host}, so {path} was saved only in Halo's cache and the tab stays unsaved. Reconnect and upload it?");
        self.remote.ask(Dialog::Confirm { title: "Not connected".into(), text, button: "Reconnect".into(), host, job, reconnect: true });
        ctx.request_repaint();
    }

    fn remote_keep(&mut self, local: &Path) {
        self.remote.leaving = false;
        if !self.editors.has_open(|p| p == local) {
            self.editors.held.insert(local.to_path_buf(), None);
            self.editors.open(local);
        }
    }

    pub(crate) fn remote_restore(&mut self) {
        let files = self.session.remote_files.clone();
        self.remote.restore(&files, &mut self.editors);
    }

    pub(crate) fn remote_reopen(&mut self) {
        let held: Vec<PathBuf> = self.remote.files.iter().filter(|f| f.held).map(|f| f.local.clone()).collect();
        held.iter().for_each(|local| self.remote_keep(local));
    }

    pub(crate) fn remote_closed(&mut self) -> bool {
        let Some(node) = self.editors.pop_closed(|p| self.remote.closed.contains_key(p)).and_then(|p| self.remote.closed.remove(&p)) else { return false };
        self.remote_open(&node.host, &node.path, 0);
        true
    }

    fn remote_settle(&mut self) {
        for at in (0..self.remote.files.len()).rev() {
            let file = self.remote.files[at].clone();
            if self.remote.waits(&file) {
                continue;
            }
            if !self.editors.has_open(|p| p == file.local) {
                let _ = std::fs::remove_file(&file.local);
                self.remote.files.remove(at);
                self.remote.opening.remove(&file.local);
                self.editors.remote.remove(&file.local);
                self.editors.held.remove(&file.local);
                self.remote.closed.insert(file.local, Node { host: file.host, path: file.path, ..Default::default() });
            } else if file.moved && !self.editors.loading(&file.local) {
                self.remote.files[at].moved = false;
                self.remote_follow(at, &file);
            }
        }
    }

    fn remote_follow(&mut self, at: usize, file: &File) {
        let Ok(local) = proto::cache_path(&cache_dir(), &file.host, &file.path) else { return };
        let taken = self.remote.files.iter().enumerate().any(|(i, f)| i != at && same_path(&f.local, &local));
        let moved = !taken && local != file.local && local.parent().is_some_and(|dir| std::fs::create_dir_all(dir).is_ok()) && std::fs::rename(&file.local, &local).is_ok();
        if !moved {
            return;
        }
        if let Some(label) = self.editors.remote.remove(&file.local) {
            self.editors.remote.insert(local.clone(), label);
        }
        if let Some(saved) = self.editors.held.remove(&file.local) {
            self.editors.held.insert(local.clone(), saved);
        }
        self.remote.opening.remove(&file.local);
        self.editors.path_changed(&file.local, Some(&local));
        self.remote.files[at].local = local;
    }

    pub(crate) fn remote_frame(&mut self, ctx: &egui::Context) {
        self.saved_files(ctx);
        while let Ok(msg) = self.remote.rx.try_recv() {
            self.remote_event(msg, ctx);
        }
        for note in self.remote.tunnels.poll() {
            match note {
                crate::tunnel::Note::Up(port, url) => ui::notify_info(format!("Port {port} is public at {url}. Stop it from the Ports tab.")),
                crate::tunnel::Note::Down(text) => ui::notify_error(text),
            }
        }
        if let Some(live) = &self.live {
            live.share(self.remote.tunnels.items.iter().filter(|t| t.port == live.port).filter_map(|t| t.url.as_deref()));
        }
        if self.remote.dialog.is_some()
            && let Some(answer) = self.remote.dialog_ui(ctx, &self.theme)
        {
            self.remote_answer(answer, ctx);
        }
        if self.remote.dialog.is_none()
            && let Some(next) = self.remote.asks.pop_front()
        {
            self.remote.dialog = Some(next);
            ctx.request_repaint();
        }
        self.remote_settle();
        if self.remote.leaving && !self.remote.pending() {
            self.remote.leaving = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn remote_event(&mut self, msg: Msg, ctx: &egui::Context) {
        let Msg { host, seq, event } = msg;
        let remote = &mut self.remote;
        match event {
            Event::Hits(_) | Event::Searched(_) if remote.search.as_ref().is_none_or(|s| s.0 != seq) => {}
            Event::Hits(hits) => {
                let room = proto::HITS.saturating_sub(remote.hits.len());
                remote.hits.extend(hits.into_iter().take(room));
            }
            Event::Searched(error) => {
                remote.search = None;
                remote.hits_note = Some(match (error, remote.hits.len()) {
                    (Some(error), _) => format!("Search failed: {error}"),
                    (None, 0) => "No results.".into(),
                    (None, n) if n >= proto::HITS => format!("Showing the first {n} results."),
                    (None, n) => format!("{n} results."),
                });
            }
            Event::ForwardEnded(text) => {
                if let Some(at) = remote.forwards.iter().position(|f| f.id == seq) {
                    let f = remote.forwards.remove(at);
                    ui::notify_error(format!("Forwarding 127.0.0.1:{} to {}:{} stopped: {text}", f.local, f.host, f.remote));
                }
            }
            event => {
                let at = remote.links.iter().position(|l| l.host == host && l.seq == seq);
                match (at, event) {
                    (at, event @ (Event::Opened { .. } | Event::NotOpened { .. } | Event::Saved { .. } | Event::Conflict(_) | Event::Done(_) | Event::Failed(_))) => self.remote_file_event(at.is_some(), host, event, ctx),
                    (Some(at), event) => self.remote_link_event(at, host, event, ctx),
                    (None, _) => {}
                }
            }
        }
    }

    fn remote_file_event(&mut self, current: bool, host: String, event: Event, ctx: &egui::Context) {
        match event {
            Event::Opened { path, local, part, sig } => {
                let line = self.remote.opening.remove(&local);
                let known = self.remote.files.iter().position(|f| f.local == local);
                let fresh = match (&part, known, line) {
                    (Some(_), Some(at), _) => {
                        let f = &self.remote.files[at];
                        current && f.host == host && f.path == path && !self.remote.waits(f) && !self.editors.loading(&local) && !self.editors.unsaved_paths().contains(&local)
                    }
                    (Some(_), None, Some(_)) => self.remote.link(&host).is_some(),
                    _ => false,
                };
                let Some(part) = part else { return };
                let moved = match fresh {
                    true => std::fs::create_dir_all(local.parent().unwrap_or(&local)).and_then(|_| std::fs::rename(&part, &local)),
                    false => return drop(std::fs::remove_file(&part)),
                };
                if let Err(error) = moved {
                    let _ = std::fs::remove_file(&part);
                    return ui::notify_error(format!("Could not write {}: {error}", local.display()));
                }
                if let Some(at) = known {
                    self.remote.files[at].sig = sig;
                    return self.editors.reread(&local);
                }
                self.editors.remote.insert(local.clone(), format!("{host}:{path}"));
                self.editors.held.remove(&local);
                self.editors.open(&local);
                self.remote.files.push(File { host, path, local, sig, ..Default::default() });
                if let Some(line) = line.filter(|l| *l > 0) {
                    self.cmds.push(Command::GoTo(line, 1));
                }
            }
            Event::NotOpened { local, error } => {
                self.remote.opening.remove(&local);
                ui::notify_error(error);
            }
            Event::Saved { local, result } => {
                let Some(file) = self.remote.files.iter_mut().find(|f| f.local == local) else { return };
                file.uploads = file.uploads.saturating_sub(1);
                match result {
                    Ok(sig) => {
                        file.sig = sig;
                        if file.uploads == 0 {
                            self.editors.release(&local);
                        }
                    }
                    Err(error) => {
                        let label = format!("{}:{}", file.host, file.path);
                        self.remote_keep(&local);
                        ui::notify_error(format!("Could not upload {label}: {error} The tab stays unsaved; save again to retry."));
                    }
                }
            }
            Event::Conflict(job) => {
                let Job::Save { path, local, .. } = &job else { return };
                let Some(file) = self.remote.files.iter_mut().find(|f| f.local == *local) else { return };
                file.uploads = file.uploads.saturating_sub(1);
                if file.path != *path {
                    return self.remote_upload(local, false, ctx);
                }
                let text = format!("{host}:{path} changed on the host after Halo opened it. Overwrite it with your version? Cancel keeps your text in the unsaved tab.");
                self.remote.ask(Dialog::Confirm { title: "Changed on the host".into(), text, button: "Overwrite".into(), host, job, reconnect: false });
            }
            Event::Done(text) => ui::notify_info(text),
            Event::Failed(text) => ui::notify_error(text),
            _ => {}
        }
    }

    fn remote_link_event(&mut self, at: usize, host: String, event: Event, ctx: &egui::Context) {
        let link = &mut self.remote.links[at];
        match event {
            Event::Connected(Ok(info)) => {
                if let Some(lacks) = info.lacks() {
                    ui::notify_warning(format!("{host}: {lacks}"));
                }
                let root = link.root.clone().unwrap_or_else(|| info.home.clone());
                (link.root, link.state) = (Some(root.clone()), State::Ready(info));
                link.open.insert(root);
                let remember = link.save && !self.settings.remote_hosts.contains(&host) && !self.remote.config.iter().flatten().any(|c| *c == host);
                self.remote.refresh(&host, None);
                if remember {
                    let added = host.clone();
                    self.remote_hosts(move |list| list.push(added), ctx);
                }
            }
            Event::Connected(Err(error)) => {
                (link.state, link.jobs) = (State::Failed(error.clone()), None);
                let action = vec![("Open Terminal".to_owned(), Command::RemoteAt(Op::Terminal, host_node(&host)))];
                ui::notify_with(ui::Severity::Error, format!("Could not connect to {host}: {error}"), action);
            }
            Event::Dropped(text) => {
                if matches!(link.state, State::Ready(_) | State::Connecting) {
                    (link.state, link.jobs) = (State::Dropped(text.clone()), None);
                    if self.remote.search.is_some() && self.remote.hits_at.0 == host {
                        self.remote.cancel_search();
                    }
                    let action = vec![("Reconnect".to_owned(), Command::RemoteAt(Op::Connect, host_node(&host)))];
                    ui::notify_with(ui::Severity::Warning, format!("Lost the connection to {host}: {text} Open remote tabs stay open; save reconnects."), action);
                }
            }
            Event::Listed(dir, result) => drop(link.dirs.insert(dir, Some(result))),
            Event::Exists(job) => {
                let Job::Upload { to, .. } = &job else { return };
                let text = format!("{to} already exists on {host}. Replace it?");
                self.remote.ask(Dialog::Confirm { title: "Replace file".into(), text, button: "Replace".into(), host, job, reconnect: false });
            }
            Event::Changed { dir, open } => {
                if link.dirs.contains_key(&dir) {
                    self.remote.list(&host, &dir);
                }
                if let Some(path) = open {
                    self.remote_open(&host, &path, 0);
                }
            }
            Event::Renamed(from, to) => {
                for f in self.remote.files.iter_mut().filter(|f| f.host == host) {
                    if let Some(rest) = f.path.strip_prefix(&from).filter(|r| r.is_empty() || r.starts_with('/')) {
                        (f.path, f.moved) = (format!("{to}{rest}"), true);
                        self.editors.remote.insert(f.local.clone(), format!("{host}:{}", f.path));
                    }
                }
                for dir in [proto::parent(&from), proto::parent(&to)] {
                    if self.remote.link(&host).is_some_and(|l| l.dirs.contains_key(&dir)) {
                        self.remote.list(&host, &dir);
                    }
                }
            }
            _ => {}
        }
    }

    fn remote_open(&mut self, host: &str, path: &str, line: usize) {
        if let Some(f) = self.remote.files.iter().find(|f| f.host == host && f.path == path) {
            let local = f.local.clone();
            let (sig, waits) = (f.sig.clone(), self.remote.waits(f));
            self.editors.open(&local);
            if line > 0 {
                self.cmds.push(Command::GoTo(line, 1));
            }
            if !waits && !self.editors.unsaved_paths().contains(&local) && !self.remote.opening.contains_key(&local) {
                self.remote_fetch(host, path, local, 0, Some(sig));
            }
            return;
        }
        let local = match proto::cache_path(&cache_dir(), host, path) {
            Ok(local) => local,
            Err(error) => return ui::notify_error(error),
        };
        if let Some(f) = self.remote.files.iter().find(|f| f.local == local) {
            return ui::notify_error(format!("{path} cannot open while {}, which had that name before, is open. Close that tab first.", f.path));
        }
        if self.remote.files.iter().map(|f| &f.local).chain(self.remote.opening.keys()).any(|l| *l != local && same_path(l, &local)) {
            return ui::notify_error(format!("{path} differs only in letter case from an open remote file. Close that tab first."));
        }
        if let Some(at) = self.remote.opening.get_mut(&local) {
            *at = line;
        } else if !self.remote_fetch(host, path, local, line, None) {
            ui::notify(format!("Connect to {host} first."));
        }
    }

    fn remote_fetch(&mut self, host: &str, path: &str, local: PathBuf, line: usize, have: Option<String>) -> bool {
        static PARTS: AtomicUsize = AtomicUsize::new(0);
        let part = cache_dir().join(format!("{}-{}.part", std::process::id(), PARTS.fetch_add(1, Ordering::Relaxed)));
        let sent = self.remote.send(host, Job::Open { path: path.to_owned(), local: local.clone(), part, have });
        if sent {
            self.remote.opening.insert(local, line);
        }
        sent
    }

    fn remote_answer(&mut self, answer: Answer, ctx: &egui::Context) {
        match answer {
            Answer::Confirm(host, job, reconnect) => {
                if reconnect && self.remote.link(&host).is_none_or(|l| l.jobs.is_none()) {
                    self.remote_connect(&host, false, ctx);
                }
                if let Job::Save { local, force, .. } = &job {
                    self.remote_upload(local, *force, ctx);
                } else if !self.remote.send(&host, job) {
                    ui::notify(format!("Connect to {host} first."));
                }
            }
            Answer::Keep(local) => self.remote_keep(&local),
            Answer::Share(port, client) => match self.remote.tunnels.start(client, port, ctx) {
                Ok(_) => {
                    self.session.panel = true;
                    self.reveal(View::Ports);
                    ui::notify_info(format!("Starting {} for port {port}. The public address appears in the Ports tab.", client.program()));
                }
                Err(error) => ui::notify_error(error),
            },
            Answer::Input(Ask::Connect, text, _) => match proto::parse_target(&text) {
                Ok(target) => self.remote_connect(&target.key(), true, ctx),
                Err(error) => ui::notify_error(error),
            },
            Answer::Input(Ask::Folder(host), text, _) => {
                let home = self.remote.info(&host).map(|i| i.home.clone()).unwrap_or_else(|| "/".into());
                let path = match text.strip_prefix('~') {
                    Some(rest) => format!("{home}{rest}"),
                    None => text,
                };
                let path = if path.len() > 1 { path.trim_end_matches('/').to_owned() } else { path };
                if let Some(link) = self.remote.link_mut(&host) {
                    (link.root, link.expanded) = (Some(path.clone()), true);
                    link.open.insert(path.clone());
                }
                self.remote.refresh(&host, None);
                self.reveal(View::Remote);
            }
            Answer::Input(ask @ (Ask::NewFile(..) | Ask::NewFolder(..)), name, _) => {
                let (Ask::NewFile(host, dir) | Ask::NewFolder(host, dir)) = &ask else { return };
                let job = Job::Create { path: proto::join(dir, &name), dir: matches!(ask, Ask::NewFolder(..)) };
                self.remote.send(host, job);
            }
            Answer::Input(Ask::Rename(host, path), name, _) => {
                if name != proto::name(&path) {
                    self.remote.send(&host, Job::Rename(path.clone(), proto::join(&proto::parent(&path), &name)));
                }
            }
            Answer::Input(Ask::Forward(host), remote, local) => {
                let remote: u16 = remote.parse().unwrap_or_default();
                let local = local.parse().unwrap_or(remote);
                match self.remote.forward(&host, remote, local, ctx) {
                    Ok(()) => {
                        self.session.panel = true;
                        self.reveal(View::Ports);
                        ui::notify_info(format!("Forwarding http://127.0.0.1:{local} to port {remote} on {host}."));
                    }
                    Err(error) => ui::notify_error(error),
                }
            }
        }
    }

    fn remote_attach_pick(&mut self) {
        let running: Vec<_> = self.docker.lists.containers.iter().filter(|c| c.state == "running" && proto::container_name(&c.name).is_ok()).collect();
        match (&self.docker.state, running.is_empty()) {
            (crate::docker::State::Missing(e) | crate::docker::State::Down(e), _) => ui::notify_error(format!("Could not list containers: {e}")),
            (_, true) => ui::notify_info("No containers are running."),
            _ => {
                let items = running.into_iter().map(|c| (c.name.clone(), format!("{}  {}", c.image, c.status), Command::RemoteAt(Op::AttachTo, container_node(&c.name))));
                self.search.pick("Select a running container", items.collect());
            }
        }
    }

    fn tunnel_share(&mut self, given: Option<Node>) {
        let Some(node) = given else {
            return match self.bottom.listening() {
                None => {
                    self.session.panel = true;
                    self.reveal(View::Ports);
                    ui::notify_info("Wait for the Ports tab to list the listening ports, then run the command again or use the share button of a port.");
                }
                Some(rows) if rows.is_empty() => ui::notify_info("No listening TCP ports were found."),
                Some(rows) => {
                    let items = rows.into_iter().map(|(port, process, pid)| (port.to_string(), process.clone(), Command::RemoteAt(Op::Share, Node { host: process, path: pid, dir: false, line: port as usize })));
                    self.search.pick("Select a port to share publicly", items.collect());
                }
            };
        };
        let Some(port) = u16::try_from(node.line).ok().filter(|p| *p > 0) else { return ui::notify_error("Ports are numbers from 1 to 65535.") };
        if self.remote.tunnels.items.iter().any(|t| t.port == port) {
            return ui::notify_info(format!("Port {port} is already shared."));
        }
        let client = match crate::tunnel::choose(&crate::tunnel::installed(), &self.settings.tunnel_client) {
            Ok(client) => client,
            Err(error) => return ui::notify_error(error),
        };
        let text = share_text(port, &node, client);
        self.remote.ask(Dialog::Share { title: format!("Share port {port} publicly?"), text, button: "Share Publicly".into(), port, client });
    }

    fn tunnel_stop(&mut self, given: Option<Node>) {
        match given {
            Some(node) => self.remote.tunnels.stop(node.line as u64),
            None if self.remote.tunnels.items.is_empty() => ui::notify_info("No ports are shared."),
            None => {
                let items = self.remote.tunnels.items.iter().map(|t| (format!("Port {}", t.port), t.url.clone().unwrap_or_default(), Command::RemoteAt(Op::StopShare, Node { line: t.id as usize, ..Default::default() })));
                self.search.pick("Select a shared port to stop", items.collect());
            }
        }
    }

    fn remote_pick(&mut self, op: Op, hosts: Vec<String>, hint: &str) {
        match hosts.is_empty() {
            true => ui::notify_info("Connect to a host first: Remote: Connect to Host..."),
            false => self.search.pick(hint, hosts.into_iter().map(|h| (h.clone(), String::new(), Command::RemoteAt(op, host_node(&h)))).collect()),
        }
    }

    pub(crate) fn remote_exec(&mut self, cmd: Command, ctx: &egui::Context) {
        let (op, given) = match cmd {
            Command::Remote(op) => (op, None),
            Command::RemoteAt(op, node) => (op, Some(node)),
            _ => return,
        };
        self.remote.load_config();
        let ready = self.remote.ready();
        let node = given.clone().or_else(|| self.remote.selected.clone()).or_else(|| (ready.len() == 1).then(|| host_node(&ready[0])));
        let known: Vec<String> = self.remote.hosts(&self.settings).into_iter().map(|h| h.0).collect();
        match op {
            Op::Connect => match given {
                Some(node) if !node.host.is_empty() => self.remote_connect(&node.host, false, ctx),
                Some(_) => self.remote.ask(input(Ask::Connect, "Connect to Host", String::new())),
                None => {
                    let hosts = self.remote.hosts(&self.settings).into_iter().map(|(h, origin)| (h.clone(), origin.to_owned(), Command::RemoteAt(Op::Connect, host_node(&h))));
                    let other = ("Connect to Another Host...".to_owned(), "user@host or user@host:port".to_owned(), Command::RemoteAt(Op::Connect, Node::default()));
                    self.search.pick("Select a host to connect to", hosts.chain(std::iter::once(other)).collect());
                }
            },
            Op::Disconnect => match given.or(node).filter(|n| self.remote.link(&n.host).is_some()) {
                Some(node) => self.remote.disconnect(&node.host),
                None => self.remote_pick(Op::Disconnect, self.remote.links.iter().map(|l| l.host.clone()).collect(), "Select a host to disconnect"),
            },
            Op::Forget => {
                let host = node.map(|n| n.host).unwrap_or_default();
                self.remote_hosts(move |list| list.retain(|h| *h != host), ctx);
            }
            Op::StopForward => match given {
                Some(node) => self.remote.forwards.retain(|f| f.id as usize != node.line),
                None if self.remote.forwards.is_empty() => ui::notify_info("No ports are forwarded."),
                None => {
                    let items = self.remote.forwards.iter().map(|f| (format!("127.0.0.1:{}", f.local), format!("{}:{}", f.host, f.remote), Command::RemoteAt(Op::StopForward, Node { host: f.host.clone(), line: f.id as usize, ..Default::default() })));
                    self.search.pick("Select a port forward to stop", items.collect());
                }
            },
            Op::Attach => {
                self.docker.attach = true;
                self.docker.refresh(ctx);
            }
            Op::AttachPick => self.remote_attach_pick(),
            Op::AttachTo => match given {
                Some(node) => match proto::container_of(&node.host) {
                    Ok(_) => self.remote_connect(&node.host, false, ctx),
                    Err(error) => ui::notify_error(error),
                },
                None => ui::notify_info("Pick a running container with Remote: Attach to Running Container."),
            },
            Op::Share => self.tunnel_share(given),
            Op::StopShare => self.tunnel_stop(given),
            Op::Terminal | Op::Forward if node.is_none() => {
                let hosts = known.into_iter().filter(|h| op == Op::Terminal || !proto::is_container(h)).collect();
                self.remote_pick(op, hosts, "Select a host")
            }
            Op::Forward if node.as_ref().is_some_and(|n| proto::is_container(&n.host)) => {
                ui::notify_info("Port forwarding does not apply to a running container: its ports are published when it is created (docker run -p, or forwardPorts in devcontainer.json).")
            }
            Op::Terminal => {
                let node = node.unwrap_or_default();
                let root = self.remote.info(&node.host).and(self.remote.link(&node.host)).and_then(|l| l.root.clone());
                let dir = match (node.path.is_empty(), node.dir) {
                    (true, _) => root,
                    (false, true) => Some(node.path.clone()),
                    (false, false) => Some(proto::parent(&node.path)),
                };
                let launch = if proto::is_container(&node.host) {
                    proto::container_of(&node.host).map(|name| {
                        let (program, args) = self.docker.command(crate::docker::shell_args(name, dir.as_deref(), None));
                        (format!("docker exec {name}"), program, crate::docker::native(args))
                    })
                } else {
                    proto::parse_target(&node.host).map(|target| {
                        let mut args = vec!["-t".to_owned()];
                        args.extend(target.args());
                        args.extend(dir.map(|d| proto::login_script(&d)));
                        (format!("ssh {}", node.host), "ssh".to_owned(), crate::docker::native(args))
                    })
                };
                let (title, program, args) = match launch {
                    Ok(launch) => launch,
                    Err(error) => return ui::notify_error(error),
                };
                match self.bottom.launch(&title, &program, &args, None, &[], ctx) {
                    Ok(_) => self.session.panel = true,
                    Err(error) => ui::notify_error(error),
                }
            }
            Op::Forward => self.remote.ask(Dialog::Input { ask: Ask::Forward(node.unwrap_or_default().host), title: "Forward a Port".into(), text: String::new(), local: String::new() }),
            Op::Search if self.remote.query.trim().is_empty() => {
                self.reveal(View::Remote);
                ui::notify_info("Type the text to find in the search box of the Remote view, then press Enter.");
            }
            _ => {
                let only = || (given.is_none() && ready.len() == 1).then(|| host_node(&ready[0]));
                let Some(node) = node.filter(|n| self.remote.info(&n.host).is_some()).or_else(only) else {
                    return match ready.is_empty() {
                        true => ui::notify_info("Connect to a host first: Remote: Connect to Host..."),
                        false => ui::notify_info("Select a remote file or folder in the Remote view first."),
                    };
                };
                self.remote_node(op, node, ctx);
            }
        }
    }

    fn remote_node(&mut self, op: Op, node: Node, ctx: &egui::Context) {
        let host = node.host.clone();
        let root = self.remote.link(&host).and_then(|l| l.root.clone()).unwrap_or_else(|| "/".into());
        let path = if node.path.is_empty() { root.clone() } else { node.path.clone() };
        let dir = if node.path.is_empty() || node.dir { path.clone() } else { proto::parent(&path) };
        let is_dir = node.path.is_empty() || node.dir;
        match op {
            Op::OpenFolder => self.remote.ask(input(Ask::Folder(host), "Open Remote Folder", root)),
            Op::NewFile => self.remote.ask(input(Ask::NewFile(host, dir), "New File", String::new())),
            Op::NewFolder => self.remote.ask(input(Ask::NewFolder(host, dir), "New Folder", String::new())),
            Op::Rename if node.path.is_empty() || path == root => ui::notify_info("Select a file or folder inside the remote folder to rename it."),
            Op::Rename => self.remote.ask(input(Ask::Rename(host, path.clone()), "Rename", proto::name(&path).to_owned())),
            Op::Delete if node.path.is_empty() || path == root || path == "/" => ui::notify_info("Select a file or folder inside the remote folder to delete it."),
            Op::Delete => {
                let text = format!("Delete {path} on {host}? {}This cannot be undone.", if is_dir { "Everything in the folder is deleted. " } else { "" });
                self.remote.ask(Dialog::Confirm { title: "Delete".into(), text, button: "Delete".into(), host, job: Job::Delete(path), reconnect: false });
            }
            Op::Download => {
                if let Some(to) = rfd::FileDialog::new().set_title("Download to folder").pick_folder() {
                    self.remote.send(&host, Job::Download { path, dir: is_dir, to });
                }
            }
            Op::Upload => {
                let Some(from) = rfd::FileDialog::new().set_title("Upload a file").pick_file() else { return };
                let Some(to) = from.file_name().and_then(|n| n.to_str()).map(|n| proto::join(&dir, n)) else { return ui::notify_error("The file name cannot be sent to the host.") };
                self.remote.send(&host, Job::Upload { from, to, replace: false });
            }
            Op::Refresh if node.path.is_empty() => self.remote.refresh(&host, None),
            Op::Refresh => self.remote.refresh(&host, Some(&dir)),
            Op::CopyPath => ctx.copy_text(path),
            Op::Open if !node.dir && !node.path.is_empty() => self.remote_open(&host, &path, node.line),
            Op::Search => {
                if let Err(error) = self.remote.start_search(&host, &dir, ctx) {
                    ui::notify_error(error);
                }
                self.reveal(View::Remote);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::proto::tests::{Local, local_sh, posix, temp};
    use super::*;
    use std::time::{Duration, Instant};

    fn pump(remote: &mut Remote, want: impl Fn(&Event) -> bool) -> Option<Event> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            while let Ok(Msg { host, seq, event }) = remote.rx.try_recv() {
                if matches!(event, Event::Hits(_) | Event::Searched(_)) && remote.search.as_ref().is_none_or(|s| s.0 != seq) {
                    continue;
                }
                if let Some(link) = remote.links.iter_mut().find(|l| l.host == host) {
                    match &event {
                        Event::Connected(Ok(info)) => link.state = State::Ready(info.clone()),
                        Event::Listed(dir, result) => drop(link.dirs.insert(dir.clone(), Some(result.clone()))),
                        _ => {}
                    }
                }
                match &event {
                    Event::Hits(hits) => remote.hits.extend(hits.clone()),
                    Event::Searched(_) => remote.search = None,
                    _ => {}
                }
                if want(&event) {
                    return Some(event);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    fn settle(app: &mut Halo, ctx: &egui::Context, done: &dyn Fn(&Halo) -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            ctx.run_ui(egui::RawInput::default(), |_| app.remote_frame(ctx)).textures_delta.clear();
            if done(app) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    #[test]
    fn a_file_over_the_limit_is_not_uploaded() {
        let dir = temp("upload");
        std::fs::write(dir.join("big.iso"), "12345").unwrap();
        assert_eq!(read_upload(&dir.join("big.iso"), 5).unwrap(), b"12345");
        assert!(read_upload(&dir.join("big.iso"), 4).unwrap_err().contains("the most Halo uploads"));
        assert!(read_upload(&dir.join("none"), 4).unwrap_err().starts_with("Could not read"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ops_have_ids_labels_and_checks() {
        assert_eq!(Command::Remote(Op::Connect).id(), "remote.connect");
        assert_eq!(Command::Remote(Op::StopForward).id(), "remote.stopForward");
        assert!(crate::command::all().iter().any(|c| c.id() == "remote.connect" && c.label() == "Remote: Connect to Host..."));
        assert!(check(&Ask::Connect, "me@box:22", "").is_ok() && check(&Ask::Connect, "-x", "").is_err());
        assert!(check(&Ask::NewFile("h".into(), "/".into()), "a/b", "").is_err() && check(&Ask::Rename("h".into(), "/a".into()), "b c", "").is_ok());
        assert!(check(&Ask::Forward("h".into()), "8080", "").is_ok() && check(&Ask::Forward("h".into()), "8080", "0").is_err());
        assert!(check(&Ask::Folder("h".into()), "relative", "").is_err() && check(&Ask::Folder("h".into()), "~/src", "").is_ok());
    }

    #[test]
    fn a_container_is_a_transport_like_an_ssh_host() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("container");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("a.txt"), "needle\n").unwrap();
        let ctx = egui::Context::default();
        let mut remote = Remote { config: Some(vec![]), ..Default::default() };
        let host = container_node("web").host;
        assert_eq!(host, "docker://web");
        remote.connect(&host, Arc::new(Exec(sh.to_string_lossy().into_owned(), vec!["-s".into()])), false, &ctx);
        let root = posix(&dir);
        remote.links[0].root = Some(root.clone());
        remote.links[0].open.insert(root.clone());
        assert!(pump(&mut remote, |e| matches!(e, Event::Connected(Ok(_)))).is_some());
        remote.list(&host, &root);
        assert!(pump(&mut remote, |e| matches!(e, Event::Listed(..))).is_some());
        let settings = Settings::default();
        let rows = remote.rows(&settings);
        let labels: Vec<(&str, Kind, usize)> = rows.iter().map(|r| (r.label.as_str(), r.kind, r.depth)).collect();
        assert_eq!(labels, [("web (container)", Kind::Host, 0), (root.as_str(), Kind::Dir, 1), ("src", Kind::Dir, 2), ("a.txt", Kind::File, 2)]);
        let ready = remote.ops(&rows[0], &settings);
        assert!(ready.contains(&Op::Terminal) && ready.contains(&Op::Disconnect) && !ready.contains(&Op::Forward), "{ready:?}");
        let idle = Row { node: container_node("db"), kind: Kind::Host, depth: 0, label: "db (container)".into(), detail: String::new(), open: None, problem: None };
        assert_eq!(remote.ops(&idle, &settings), [Op::Connect, Op::Terminal]);
        remote.query = "NEEDLE".into();
        remote.start_search(&host, &root, &ctx).unwrap();
        assert!(pump(&mut remote, |e| matches!(e, Event::Searched(None))).is_some());
        assert_eq!(remote.hits.iter().map(|h| (h.path.clone(), h.line)).collect::<Vec<_>>(), [(proto::join(&root, "a.txt"), 1)]);
        remote.disconnect(&host);
        assert!(remote.links.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn containers_are_validated_and_never_forwarded_or_shared_without_a_click() {
        let ctx = egui::Context::default();
        let mut app = Halo::build(&ctx, Settings::default(), crate::settings::Session::default());
        app.remote.config = Some(vec![]);
        assert!(app.remote_transport("docker://web").is_ok() && app.remote_transport("me@box:22").is_ok());
        for bad in ["docker://", "docker://-x", "docker://a b", "docker://a;b"] {
            assert!(app.remote_transport(bad).is_err(), "{bad}");
        }
        app.remote_exec(Command::RemoteAt(Op::Forward, container_node("web")), &ctx);
        assert!(app.remote.dialog.is_none() && app.remote.forwards.is_empty());
        app.remote_exec(Command::RemoteAt(Op::AttachTo, container_node("-x")), &ctx);
        app.remote_exec(Command::RemoteAt(Op::AttachTo, Node::default()), &ctx);
        assert!(app.remote.links.is_empty());
        assert!(app.remote.tunnels.items.is_empty());
        app.tunnel_share(Some(Node { host: "node".into(), path: "7".into(), dir: false, line: 0 }));
        app.tunnel_share(Some(Node { host: "node".into(), path: "7".into(), dir: false, line: 70000 }));
        assert!(app.remote.dialog.is_none());
        app.remote_answer(Answer::Share(0, crate::tunnel::Client::Cloudflared), &ctx);
        assert!(app.remote.tunnels.items.is_empty());
        let text = share_text(3000, &Node { host: "node.exe".into(), path: "812".into(), dir: false, line: 3000 }, crate::tunnel::Client::Devtunnel);
        assert!(text.contains("port 3000") && text.contains("node.exe (pid 812)") && text.contains("devtunnel host -p 3000 --allow-anonymous") && text.contains("without signing in"), "{text}");
        assert!(share_text(80, &Node::default(), crate::tunnel::Client::Cloudflared).contains("no process was found"));
    }

    #[test]
    fn refuses_a_taken_local_port() {
        let taken = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = taken.local_addr().unwrap().port();
        let mut remote = Remote::default();
        let error = remote.forward("box", 80, port, &egui::Context::default()).unwrap_err();
        assert!(error.contains(&format!("Local port {port} is taken")), "{error}");
        assert!(remote.forwards.is_empty());
    }

    #[test]
    fn view_expands_a_local_host_and_searches_it() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("view");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src").join("main.rs"), "fn main() { println!(); }\n").unwrap();
        let ctx = egui::Context::default();
        let mut remote = Remote { config: Some(vec![]), ..Default::default() };
        remote.connect("local", Arc::new(Local(sh.clone(), None)), false, &ctx);
        let root = posix(&dir);
        remote.links[0].root = Some(root.clone());
        remote.links[0].open.insert(root.clone());
        assert!(pump(&mut remote, |e| matches!(e, Event::Connected(Ok(_)))).is_some());
        remote.list("local", &root);
        assert!(pump(&mut remote, |e| matches!(e, Event::Listed(..))).is_some());
        let settings = Settings::default();
        let rows = remote.rows(&settings);
        let labels: Vec<(&str, Kind, usize)> = rows.iter().map(|r| (r.label.as_str(), r.kind, r.depth)).collect();
        assert_eq!(labels, [("local", Kind::Host, 0), (root.as_str(), Kind::Dir, 1), ("src", Kind::Dir, 2)]);
        let frame = |remote: &mut Remote, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 500.0))), events, focused: true, ..Default::default() };
            let mut cmds = vec![];
            let mut out = ctx.run_ui(input, |ui| remote.ui(ui, &Theme::dark(), &settings, &mut cmds));
            out.textures_delta.clear();
            (cmds, format!("{:?}", out.shapes))
        };
        let (_, shapes) = frame(&mut remote, vec![]);
        assert!(shapes.contains("src") && shapes.contains("local"), "rows were not painted");
        let src = proto::join(&root, "src");
        for y in (40..300).step_by(6) {
            let p = pos2(120.0, y as f32);
            let press = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(&mut remote, vec![egui::Event::PointerMoved(p)]);
            frame(&mut remote, vec![press(true)]);
            frame(&mut remote, vec![press(false)]);
            let link = &mut remote.links[0];
            link.expanded = true;
            link.open.insert(root.clone());
            if link.open.contains(&src) {
                break;
            }
        }
        assert!(remote.links[0].open.contains(&src), "clicking src did not expand it");
        assert!(pump(&mut remote, |e| matches!(e, Event::Listed(d, _) if *d == src)).is_some());
        assert!(remote.rows(&settings).iter().any(|r| r.label == "main.rs" && r.kind == Kind::File && r.depth == 3));
        remote.query = "PRINTLN".into();
        remote.start_search("local", &root, &ctx).unwrap();
        remote.cancel_search();
        assert!(remote.search.is_none() && remote.hits_note.as_deref() == Some("Search cancelled."));
        remote.start_search("local", &root, &ctx).unwrap();
        assert!(pump(&mut remote, |e| matches!(e, Event::Searched(None))).is_some());
        assert_eq!(remote.hits.iter().map(|h| (h.path.clone(), h.line)).collect::<Vec<_>>(), [(proto::join(&src, "main.rs"), 1)]);
        remote.disconnect("local");
        assert!(remote.links.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_all_offline_asks_about_every_file() {
        let Some(sh) = local_sh() else { return };
        let ctx = egui::Context::default();
        let mut app = Halo::build(&ctx, Settings::default(), crate::settings::Session::default());
        app.remote.config = Some(vec![]);
        let locals: Vec<PathBuf> = ["a", "b", "c"].iter().map(|n| cache_dir().join(format!("halo-asks-{n}"))).collect();
        for local in &locals {
            store(local, b"text").unwrap();
            app.remote.files.push(File { host: "local".into(), path: "/x".into(), local: local.clone(), ..Default::default() });
        }
        app.remote_saved(&locals, &ctx);
        app.remote_saved(&locals[..1], &ctx);
        app.remote.ask(input(Ask::Connect, "Connect to Host", String::new()));
        assert_eq!((app.remote.dialog.as_ref().and_then(saves), app.remote.asks.len()), (Some(locals[0].as_path()), 3));
        for (at, local) in locals.iter().enumerate() {
            assert_eq!(app.remote.dialog.take().as_ref().and_then(saves), Some(local.as_path()));
            app.remote_answer(Answer::Keep(local.clone()), &ctx);
            settle(&mut app, &ctx, &|_| true);
            assert_eq!(app.editors.dirty_count(), at + 1, "cancelling shows the closed tab again, unsaved");
        }
        assert!(locals.iter().all(|l| app.editors.held.contains_key(l)));
        app.remote.connect("local", Arc::new(Local(sh, None)), false, &ctx);
        let seq = app.remote.links[0].seq;
        app.remote_answer(Answer::Confirm("local".into(), Job::List("/".into()), true), &ctx);
        assert_eq!(app.remote.links[0].seq, seq, "a second answer keeps the new connection and its uploads");
        app.remote.disconnect("local");
        app.editors.discard_all();
        settle(&mut app, &ctx, &|_| true);
        assert!(app.remote.files.is_empty() && !app.editors.any_dirty() && locals.iter().all(|l| !l.exists()));
    }

    struct Host {
        app: Halo,
        ctx: egui::Context,
        dir: PathBuf,
        sh: PathBuf,
        name: String,
    }

    impl Host {
        fn new(name: &str, files: &[(&str, &str)]) -> Option<Self> {
            let (sh, dir, ctx) = (local_sh()?, temp(name), egui::Context::default());
            files.iter().for_each(|(name, text)| store(&dir.join(name), text.as_bytes()).unwrap());
            let settings = Settings { enable_preview: false, ..Default::default() };
            let mut app = Halo::build(&ctx, settings, crate::settings::Session::default());
            app.remote.config = Some(vec![]);
            let mut host = Self { app, ctx, dir, sh, name: name.to_owned() };
            host.connect();
            Some(host)
        }

        fn connect(&mut self) {
            self.app.remote.connect(&self.name, Arc::new(Local(self.sh.clone(), None)), false, &self.ctx);
            let name = self.name.clone();
            assert!(self.wait(|a| a.remote.info(&name).is_some()));
        }

        fn wait(&mut self, done: impl Fn(&Halo) -> bool) -> bool {
            settle(&mut self.app, &self.ctx, &done)
        }

        fn path(&self, name: &str) -> String {
            proto::join(&posix(&self.dir), name)
        }

        fn open(&mut self, name: &str) -> PathBuf {
            let (host, path) = (self.name.clone(), self.path(name));
            self.app.remote_open(&host, &path, 0);
            assert!(self.wait(|a| a.remote.opening.is_empty() && a.remote.files.iter().any(|f| f.path == path)));
            self.app.editors.finish_loads();
            self.app.remote.files.iter().find(|f| f.path == path).unwrap().local.clone()
        }

        fn save(&mut self, local: &PathBuf, text: &str) {
            std::fs::write(local, text).unwrap();
            self.app.remote_saved(std::slice::from_ref(local), &self.ctx);
        }

        fn text(&self, name: &str) -> String {
            std::fs::read_to_string(self.dir.join(name)).unwrap()
        }

        fn close_tabs(&mut self) {
            self.app.editors.release_all();
            self.app.editors.close_all_tabs();
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn closing_a_tab_keeps_every_queued_upload_and_then_drops_the_cache() {
        let Some(mut h) = Host::new("queued", &[("a.txt", "one")]) else { return };
        let local = h.open("a.txt");
        h.save(&local, "two");
        h.save(&local, "three");
        h.close_tabs();
        assert!(h.app.remote.pending());
        h.app.remote.leaving = true;
        let mut closed = false;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(120) {
            let mut out = h.ctx.run_ui(egui::RawInput::default(), |_| h.app.remote_frame(&h.ctx));
            out.textures_delta.clear();
            closed |= out.viewport_output.values().any(|v| v.commands.contains(&egui::ViewportCommand::Close));
            if closed {
                break;
            }
            assert!(h.app.remote.pending());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(closed, "the uploads did not end");
        assert_eq!(h.text("a.txt"), "three", "Halo closes only after the last upload");
        assert!(h.wait(|a| a.remote.files.is_empty()) && !local.exists() && h.app.editors.held.is_empty());
    }

    #[test]
    fn a_failed_upload_brings_the_closed_tab_back_unsaved_and_closing_it_drops_the_text() {
        let Some(mut h) = Host::new("failed", &[("a.txt", "one")]) else { return };
        let local = h.open("a.txt");
        h.app.remote.disconnect("failed");
        std::fs::write(&local, "two").unwrap();
        h.app.editors.hold(&local);
        h.app.remote.files[0].uploads = 1;
        h.close_tabs();
        h.wait(|_| true);
        assert!(h.app.remote.pending() && local.exists());
        h.app.remote_file_event(false, "failed".into(), Event::Saved { local: local.clone(), result: Err("disk full".into()) }, &h.ctx);
        assert!(h.app.editors.has_open(|p| p == local) && h.app.editors.any_dirty() && !h.app.editors.hex_dirty());
        assert!(h.wait(|a| !a.remote.pending()) && local.exists());
        assert_eq!(h.app.remote.kept(&h.app.editors).iter().map(|f| f.held).collect::<Vec<_>>(), [true]);
        h.app.editors.discard_all();
        h.wait(|_| true);
        assert!(!local.exists() && h.app.remote.files.is_empty() && h.app.editors.held.is_empty());
        std::fs::write(h.dir.join("a.txt"), "host").unwrap();
        h.connect();
        let local = h.open("a.txt");
        assert_eq!(std::fs::read_to_string(local).unwrap(), "host");
        assert!(!h.app.editors.any_dirty());
    }

    #[test]
    fn opening_an_open_file_again_takes_host_changes_but_never_replaces_an_edit() {
        let Some(mut h) = Host::new("again", &[("a.txt", "one")]) else { return };
        let local = h.open("a.txt");
        std::fs::write(h.dir.join("a.txt"), "from the host").unwrap();
        assert_eq!(h.open("a.txt"), local);
        assert_eq!(std::fs::read_to_string(&local).unwrap(), "from the host");
        h.save(&local, "mine");
        let (part, path) = (cache_dir().join("again.part"), h.path("a.txt"));
        store(&part, b"old").unwrap();
        h.app.remote.opening.insert(local.clone(), 0);
        h.app.remote_file_event(true, "again".into(), Event::Opened { path, local: local.clone(), part: Some(part.clone()), sig: "old".into() }, &h.ctx);
        assert!(std::fs::read_to_string(&local).unwrap() == "mine" && !part.exists());
        assert!(h.wait(|a| !a.remote.pending()) && h.app.remote.dialog.is_none());
        assert_eq!(h.text("a.txt"), "mine");
        assert!(!h.app.editors.any_dirty());
    }

    #[test]
    fn a_renamed_file_moves_with_its_tab_and_frees_the_old_name() {
        let Some(mut h) = Host::new("renamed", &[("a.txt", "one")]) else { return };
        let local = h.open("a.txt");
        let (from, to) = (h.path("a.txt"), h.path("b.txt"));
        assert!(h.app.remote.send("renamed", Job::Rename(from, to.clone())));
        assert!(h.wait(|a| a.remote.files[0].path == to && !a.remote.files[0].moved));
        let moved = h.app.remote.files[0].local.clone();
        assert!(moved.ends_with("b.txt") && moved.exists() && !local.exists());
        assert!(h.app.editors.has_open(|p| p == moved) && h.app.editors.remote.contains_key(&moved) && !h.app.editors.remote.contains_key(&local));
        h.save(&moved, "two");
        assert!(h.wait(|a| !a.remote.pending()) && h.app.remote.dialog.is_none());
        assert_eq!(h.text("b.txt"), "two");
        std::fs::write(h.dir.join("a.txt"), "new").unwrap();
        assert_eq!(std::fs::read_to_string(h.open("a.txt")).unwrap(), "new");
    }

    #[test]
    fn remote_files_survive_a_restart_with_their_unsaved_mark() {
        let Some(mut h) = Host::new("restart", &[("a.txt", "one"), ("b.txt", "two"), ("c.txt", "three")]) else { return };
        let (a, b, c) = (h.open("a.txt"), h.open("b.txt"), h.open("c.txt"));
        h.app.remote.disconnect("restart");
        h.save(&b, "edited");
        let Some(Dialog::Confirm { .. }) = h.app.remote.dialog.take() else { panic!("expected the question") };
        let text = serde_json::to_string(&h.app.remote.kept(&h.app.editors)).unwrap();
        let mut kept: Vec<File> = serde_json::from_str(&text).unwrap();
        kept.retain(|f| f.local != c);
        kept.push(File { local: std::env::temp_dir().join("elsewhere"), held: true, ..Default::default() });
        prune(a.parent().unwrap(), &[a.as_path(), b.as_path()].into());
        assert!(a.exists() && b.exists() && !c.exists());
        let mut app = Halo::build(&h.ctx, Settings::default(), crate::settings::Session { remote_files: kept, ..Default::default() });
        app.remote.config = Some(vec![]);
        app.remote_restore();
        app.editors.open_restored(&a);
        app.remote_reopen();
        assert_eq!(app.remote.files.len(), 2);
        assert!(app.editors.has_open(|p| p == b) && app.editors.unsaved_paths() == [b.clone()]);
        assert_eq!(app.editors.remote.get(&a), Some(&format!("restart:{}", h.path("a.txt"))));
        app.remote.connect("restart", Arc::new(Local(h.sh.clone(), None)), false, &h.ctx);
        app.remote_saved(std::slice::from_ref(&b), &h.ctx);
        assert!(settle(&mut app, &h.ctx, &|a| !a.remote.pending()) && app.remote.dialog.is_none());
        assert_eq!(h.text("b.txt"), "edited");
    }

    #[test]
    fn a_closed_remote_file_reopens_from_its_host() {
        let Some(mut h) = Host::new("reopen", &[("a.txt", "one")]) else { return };
        let local = h.open("a.txt");
        h.close_tabs();
        assert!(h.wait(|a| a.remote.files.is_empty()) && !local.exists());
        std::fs::write(h.dir.join("a.txt"), "two").unwrap();
        assert!(h.app.remote_closed());
        assert!(h.wait(|a| !a.remote.files.is_empty()));
        assert_eq!(std::fs::read_to_string(&local).unwrap(), "two");
        assert!(!h.app.remote_closed());
    }

    #[test]
    fn expanded_folders_are_listed_again_after_a_reconnect() {
        let Some(mut h) = Host::new("expanded", &[("sub/a.txt", "one")]) else { return };
        let (root, sub) = (posix(&h.dir), h.path("sub"));
        h.app.remote_answer(Answer::Input(Ask::Folder("expanded".into()), root.clone(), String::new()), &h.ctx);
        h.app.remote.link_mut("expanded").unwrap().open.insert(sub.clone());
        h.connect();
        let listed = |a: &Halo, dir: &str| a.remote.link("expanded").is_some_and(|l| matches!(l.dirs.get(dir), Some(Some(Ok(_)))));
        assert!(h.wait(|a| listed(a, &root) && listed(a, &sub)));
    }

    #[test]
    fn a_disconnect_stops_queued_work_and_answers_every_save() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("stop");
        std::fs::write(dir.join("a.txt"), "host").unwrap();
        let (tx, rx) = channel();
        let (jobs, queue) = channel();
        let local = dir.join("local.txt");
        std::fs::write(&local, "mine").unwrap();
        let path = proto::join(&posix(&dir), "a.txt");
        jobs.send(Job::Save { path: path.clone(), local: local.clone(), expect: String::new(), force: true }).unwrap();
        jobs.send(Job::Open { path: path.clone(), local: local.clone(), part: dir.join("part"), have: None }).unwrap();
        jobs.send(Job::Delete(path)).unwrap();
        drop(jobs);
        let stop = Arc::new(AtomicBool::new(false));
        drop(Stop(stop.clone()));
        work(Arc::new(Local(sh, None)), queue, stop, Wire { host: "stop".into(), seq: 1, tx, ctx: egui::Context::default() });
        let events: Vec<Event> = rx.iter().map(|m| m.event).filter(|e| !matches!(e, Event::Dropped(_))).collect();
        assert!(matches!(&events[..], [Event::Connected(Ok(_)), Event::Saved { result: Err(_), .. }, Event::NotOpened { .. }, Event::Failed(_)]));
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "host");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_downloads_name_what_they_skip() {
        let Some(sh) = local_sh() else { return };
        let (dir, to) = (temp("down"), temp("down-to"));
        std::fs::create_dir_all(dir.join("src/inner")).unwrap();
        std::fs::write(dir.join("src/a.txt"), "a").unwrap();
        std::fs::write(dir.join("src/inner/z.txt"), "z").unwrap();
        let mut s = Session::open(Local(sh, None).command()).map(|s| s.0).unwrap();
        let src = proto::join(&posix(&dir), "src");
        let made = s.exchange(|id| format!("( cd {} && export MSYS=winsymlinks:sys && ln -s missing broken && ln -s .. up && [ -L broken ] && [ -d up ] ); _r {id} $? ''", crate::util::shell_quote(&src))).unwrap().0 == 0;
        assert!(made || cfg!(windows));
        let (mut tally, go) = (Tally::default(), AtomicBool::new(false));
        download(&mut s, &src, true, &to, &mut tally, 0, &go).unwrap();
        assert_eq!((tally.files, std::fs::read_to_string(to.join("src/inner/z.txt")).unwrap().as_str()), (2, "z"));
        if made {
            assert_eq!(tally.skipped.len(), 2, "{:?}", tally.skipped);
            assert!(tally.text(&to).contains("2 skipped: ") && tally.skipped.iter().any(|s| s.ends_with("up is a link to a folder")) && !to.join("src/up").exists());
        }
        std::fs::write(to.join("A.TXT"), "kept").unwrap();
        std::fs::write(to.join("a.txt"), "kept").unwrap();
        let mut tally = Tally::default();
        download(&mut s, &proto::join(&src, "a.txt"), false, &to, &mut tally, 1, &go).unwrap();
        assert_eq!((tally.files, tally.skipped.len(), std::fs::read_to_string(to.join("a.txt")).unwrap().as_str()), (0, 1, "kept"));
        go.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(to.join("src"));
        assert!(download(&mut s, &src, true, &to, &mut tally, 0, &go).unwrap_err().contains("disconnected"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&to);
    }

    #[test]
    fn a_warning_from_ssh_is_not_a_failed_search() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("warn");
        std::fs::write(dir.join("a.txt"), "hay").unwrap();
        for (script, error) in [("echo careful >&2; exec sh -s", None), ("echo denied >&2; exit 255", Some("denied"))] {
            let ctx = egui::Context::default();
            let mut remote = Remote { config: Some(vec![]), query: "needle".into(), ..Default::default() };
            remote.connect("warn", Arc::new(Local(sh.clone(), Some(script))), false, &ctx);
            remote.links[0].state = State::Ready(Info::default());
            remote.start_search("warn", &posix(&dir), &ctx).unwrap();
            let Some(Event::Searched(found)) = pump(&mut remote, |e| matches!(e, Event::Searched(_))) else { panic!("the search did not end") };
            assert_eq!(found.as_deref(), error);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_dropped_host_keeps_its_forwards_and_a_stale_selection_does_not_block() {
        let Some(mut h) = Host::new("one", &[]) else { return };
        let child = Local(h.sh.clone(), None).command().stdin(std::process::Stdio::piped()).spawn().unwrap();
        h.app.remote.forwards.push(Forward { id: 9, host: "one".into(), local: 1, remote: 2, _child: Kill(child) });
        h.app.remote.selected = Some(Node { host: "gone".into(), path: "/x".into(), dir: true, line: 0 });
        h.app.remote_exec(Command::Remote(Op::OpenFolder), &h.ctx);
        assert!(matches!(&h.app.remote.dialog, Some(Dialog::Input { ask: Ask::Folder(host), .. }) if host == "one"));
        h.app.remote_link_event(0, "one".into(), Event::Dropped("bye".into()), &h.ctx);
        assert_eq!(h.app.remote.forwards.len(), 1);
        h.app.remote.disconnect("one");
        assert!(h.app.remote.forwards.is_empty());
    }

    #[test]
    fn a_huge_folder_shows_a_limited_list() {
        let mut remote = Remote { config: Some(vec![]), ..Default::default() };
        remote.connect("big", Arc::new(Exec("halo-no-such-program".into(), vec![])), false, &egui::Context::default());
        let listing: Vec<u8> = (0..=proto::ENTRIES).flat_map(|n| format!("/ff{n}").into_bytes()).collect();
        let link = &mut remote.links[0];
        (link.state, link.root) = (State::Ready(Info::default()), Some("/".into()));
        link.open.insert("/".into());
        link.dirs.insert("/".into(), Some(Ok(proto::parse_listing(&listing))));
        let rows = remote.rows(&Settings::default());
        assert_eq!(rows.len(), proto::ENTRIES + 3);
        assert_eq!(rows.last().unwrap().label, "Only the first 10000 entries are shown.");
    }

    #[test]
    fn halo_uploads_saves_and_asks_on_conflict() {
        let Some(sh) = local_sh() else { return };
        let dir = temp("halo");
        std::fs::write(dir.join("notes.txt"), "one\n").unwrap();
        let host_text = || std::fs::read_to_string(dir.join("notes.txt")).unwrap();
        let ctx = egui::Context::default();
        let mut app = Halo::build(&ctx, Settings::default(), crate::settings::Session::default());
        app.remote.config = Some(vec![]);
        app.remote.connect("local", Arc::new(Local(sh, None)), false, &ctx);
        assert!(settle(&mut app, &ctx, &|a| a.remote.info("local").is_some()));
        let file = proto::join(&posix(&dir), "notes.txt");
        app.remote_open("local", &file, 0);
        assert!(settle(&mut app, &ctx, &|a| !a.remote.files.is_empty()));
        let local = app.remote.files[0].local.clone();
        assert!(local.starts_with(cache_dir()) && app.editors.has_open(|p| p == local));
        assert_eq!(app.editors.remote.get(&local).cloned(), Some(format!("local:{file}")));
        std::fs::write(&local, "two\n").unwrap();
        app.remote_saved(std::slice::from_ref(&local), &ctx);
        assert!(app.editors.held.contains_key(&local));
        assert!(settle(&mut app, &ctx, &|a| !a.editors.held.contains_key(&local)));
        assert_eq!(host_text(), "two\n");
        for text in ["quick\n", "quicker\n"] {
            std::fs::write(&local, text).unwrap();
            app.remote_saved(std::slice::from_ref(&local), &ctx);
        }
        assert!(settle(&mut app, &ctx, &|a| !a.editors.held.contains_key(&local) || a.remote.dialog.is_some()));
        settle(&mut app, &ctx, &|_| host_text() == "quicker\n");
        assert!(app.remote.dialog.is_none(), "a second save before the first ends is not a conflict");
        std::fs::write(dir.join("notes.txt"), "edited on host\n").unwrap();
        std::fs::write(&local, "three\n").unwrap();
        app.remote_saved(std::slice::from_ref(&local), &ctx);
        assert!(settle(&mut app, &ctx, &|a| a.remote.dialog.is_some()));
        let Some(Dialog::Confirm { host, job, reconnect: false, .. }) = app.remote.dialog.take() else { panic!("expected the conflict question") };
        assert_eq!(host_text(), "edited on host\n");
        assert!(app.editors.held.contains_key(&local));
        app.remote_answer(Answer::Confirm(host, job, false), &ctx);
        assert!(settle(&mut app, &ctx, &|a| !a.editors.held.contains_key(&local)));
        assert_eq!(host_text(), "three\n");
        app.remote.disconnect("local");
        app.remote_saved(std::slice::from_ref(&local), &ctx);
        assert!(app.editors.held.contains_key(&local) && matches!(app.remote.dialog, Some(Dialog::Confirm { reconnect: true, .. })));
        app.remote.dialog = None;
        app.editors.held.clear();
        app.editors.discard_all();
        app.editors.close_all_tabs();
        settle(&mut app, &ctx, &|_| true);
        assert!(!local.exists() && app.remote.files.is_empty() && app.editors.remote.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
