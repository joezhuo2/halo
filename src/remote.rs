pub(crate) mod proto;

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

    pub fn id(self) -> String {
        let name = format!("{self:?}");
        name[..1].to_lowercase() + &name[1..]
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

pub fn clear_cache() {
    let _ = std::fs::remove_dir_all(cache_dir());
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    List(String),
    Open { path: String, local: PathBuf, line: usize },
    Save { path: String, local: PathBuf, expect: String, version: Option<u64>, force: bool },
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
    Opened { path: String, local: PathBuf, sig: String, line: usize },
    Saved { local: PathBuf, version: Option<u64>, result: Result<String, String> },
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

fn work(transport: Arc<dyn Transport>, jobs: Receiver<Job>, wire: Wire) {
    let (mut session, err, info) = match Session::open(transport.command()) {
        Ok(opened) => opened,
        Err(error) => return wire.send(Event::Connected(Err(error))),
    };
    wire.send(Event::Connected(Ok(info)));
    let watch = wire.clone();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = BufReader::new(err).read_to_string(&mut text);
        watch.send(Event::Dropped(last_line(&text, "The connection ended.")));
    });
    for job in jobs {
        let event = run(&mut session, job);
        wire.send(event);
        if session.broken {
            break;
        }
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

fn download(s: &mut Session, path: &str, dir: bool, to: &Path, count: &mut (usize, usize), depth: usize) -> Result<(), String> {
    let name = proto::name(path);
    if let Some(why) = proto::name_problem(name) {
        return Err(format!("{path} cannot be downloaded: {name} {why}."));
    }
    let target = to.join(name);
    if depth == 0 && target.exists() {
        return Err(format!("{} already exists.", target.display()));
    }
    if !dir {
        count.0 += 1;
        return store(&target, &s.read(path)?.0);
    }
    std::fs::create_dir_all(&target).map_err(|e| format!("Could not create {}: {e}", target.display()))?;
    for entry in s.list(path)? {
        if count.0 >= 10_000 || depth >= 32 {
            return Err(format!("Stopped after {} files: the folder is too large or too deep.", count.0));
        }
        match entry.problem {
            Some(_) => count.1 += 1,
            None => download(s, &proto::join(path, &entry.name), entry.dir, &target, count, depth + 1)?,
        }
    }
    Ok(())
}

fn run(s: &mut Session, job: Job) -> Event {
    match job {
        Job::List(dir) => {
            let result = s.list(&dir);
            Event::Listed(dir, result)
        }
        Job::Open { path, local, line } => match s.read(&path).and_then(|(data, sig)| store(&local, &data).map(|_| sig)) {
            Ok(sig) => Event::Opened { path, local, sig, line },
            Err(error) => Event::Failed(error),
        },
        Job::Save { path, local, expect, version, force } => {
            let changed = if force { Ok(false) } else { s.stat(&path).map(|sig| sig.as_deref() != Some(expect.as_str()) && (sig.is_none() || sig.as_ref() != s.written.get(&path))) };
            match changed {
                Ok(true) => Event::Conflict(Job::Save { path, local, expect, version, force: true }),
                Ok(false) => {
                    let result = read_local(&local).and_then(|bytes| s.write(&path, &bytes));
                    if let Ok(sig) = &result {
                        s.written.insert(path, sig.clone());
                    }
                    Event::Saved { local, version, result }
                }
                Err(error) => Event::Saved { local, version, result: Err(error) },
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
            let mut count = (0, 0);
            match download(s, &path, dir, &to, &mut count, 0) {
                Ok(()) if count.1 > 0 => Event::Done(format!("Downloaded {} files to {}. {} names Windows does not allow were skipped.", count.0, to.display(), count.1)),
                Ok(()) => Event::Done(format!("Downloaded {} files to {}.", count.0, to.display())),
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
    root: Option<String>,
    dirs: HashMap<String, Listing>,
    open: HashSet<String>,
    expanded: bool,
    save: bool,
}

struct File {
    host: String,
    path: String,
    local: PathBuf,
    sig: String,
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
    files: Vec<File>,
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
            files: vec![],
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
        if self.config.is_none() {
            let file = dirs::home_dir().map(|h| h.join(".ssh").join("config"));
            self.config = Some(proto::config_hosts(&file.and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default()));
        }
    }

    fn connect(&mut self, host: &str, transport: Arc<dyn Transport>, save: bool, ctx: &egui::Context) {
        self.next += 1;
        let (seq, (jobs, rx)) = (self.next, channel());
        let wire = Wire { host: host.to_owned(), seq, tx: self.tx.clone(), ctx: ctx.clone() };
        let worker = transport.clone();
        std::thread::spawn(move || work(worker, rx, wire));
        let fresh = Link { host: host.to_owned(), transport, seq, state: State::Connecting, jobs: Some(jobs), root: None, dirs: HashMap::new(), open: HashSet::new(), expanded: true, save };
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
            None => link.dirs.keys().filter(|d| link.open.contains(*d)).cloned().collect(),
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
            let (mut reader, mut batch, mut line, mut any) = (BufReader::new(out), vec![], vec![], false);
            while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
                batch.extend(proto::parse_hit(&base, String::from_utf8_lossy(&line).trim_end_matches(['\n', '\r'])));
                line.clear();
                if batch.len() >= 64 || (reader.buffer().is_empty() && !batch.is_empty()) {
                    any = true;
                    wire.send(Event::Hits(std::mem::take(&mut batch)));
                }
            }
            let mut text = String::new();
            let _ = BufReader::new(err).read_to_string(&mut text);
            wire.send(Event::Searched((!any && !text.trim().is_empty()).then(|| last_line(&text, ""))));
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
        for e in entries {
            let path = proto::join(dir, &e.name);
            let node = Node { host: link.host.clone(), path: path.clone(), dir: e.dir, line: 0 };
            let open = (e.dir && !e.lossy).then(|| link.open.contains(&path));
            let problem = if e.lossy || !e.dir { e.problem } else { None };
            rows.push(Row { node, kind: if e.dir { Kind::Dir } else { Kind::File }, depth, label: e.name.clone(), detail: String::new(), open, problem });
            if open == Some(true) && depth < 64 {
                self.tree(link, &path, depth + 1, rows);
            }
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

    fn row_ui(&mut self, ui: &mut Ui, theme: &Theme, row: &Row, settings: &Settings, cmds: &mut Vec<Command>) {
        let x0 = 12.0 + row.depth as f32 * 14.0;
        if matches!(row.kind, Kind::Note | Kind::Problem) {
            let color = if row.kind == Kind::Problem { theme.error } else { theme.text_dim };
            egui::Frame::new().inner_margin(egui::Margin { left: (x0 as i32 + 8).min(120) as i8, right: 8, top: 3, bottom: 3 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                ui.add(egui::Label::new(RichText::new(&row.label).size(ui::NOTE).color(color)).wrap());
                if row.kind == Kind::Problem {
                    ui.horizontal(|ui| {
                        if ui.button("Reconnect").clicked() {
                            cmds.push(Command::RemoteAt(Op::Connect, row.node.clone()));
                        }
                        if ui.button("Open Terminal").on_hover_text("Run ssh in a terminal to accept a host key or fix the setup").clicked() {
                            cmds.push(Command::RemoteAt(Op::Terminal, row.node.clone()));
                        }
                    });
                }
            });
            return;
        }
        let selected = self.selected.as_ref() == Some(&row.node);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
        ui::row_bg(ui, theme, r, resp.id, resp.hovered(), selected);
        ui::tree_item(ui, &resp, &format!("{}, {}", row.label, if row.detail.is_empty() { row.problem.unwrap_or_default() } else { &row.detail }), selected, row.depth, row.open);
        let painter = ui.painter().with_clip_rect(r);
        let x = r.left() + x0;
        if let Some(open) = row.open {
            ui::caret(&painter, pos2(x, r.center().y), ui::anim(ui, resp.id.with("open"), open), theme.text_dim);
        }
        let (icon, tint) = match row.kind {
            Kind::Host => (if proto::is_container(&row.node.host) { icons::CUBE } else { icons::DESKTOP_TOWER }, if self.info(&row.node.host).is_some() { theme.accent } else { theme.text_dim }),
            Kind::Dir => (if row.open == Some(true) { icons::FOLDER_OPEN } else { icons::FOLDER }, theme.text_dim),
            _ => crate::explorer::file_icon(&row.label, theme),
        };
        painter.text(pos2(x + 14.0, r.center().y), Align2::LEFT_CENTER, icon, FontId::proportional(ui::BODY), tint);
        let color = if row.problem.is_some() { theme.text_dim } else { theme.text };
        let max = r.right() - 10.0;
        let end = ui::fit(ui, pos2(x + 32.0, r.center().y), Align2::LEFT_CENTER, &row.label, FontId::proportional(ui::BODY), color, max - x - 32.0).right();
        ui::fit(ui, pos2(end + 8.0, r.center().y), Align2::LEFT_CENTER, &row.detail, FontId::proportional(ui::NOTE), theme.text_dim, max - end - 8.0);
        let tip = match (row.kind, row.problem) {
            (_, Some(why)) => format!("{} {why}, so it cannot be opened here.", row.label),
            (Kind::Host, _) => format!("{} ({})", row.label, row.detail),
            _ => format!("{}:{}", row.node.host, row.node.path),
        };
        let resp = resp.on_hover_text(tip);
        if resp.clicked() {
            self.selected = Some(row.node.clone());
            resp.request_focus();
            self.click(row, cmds);
        }
        let ops = self.ops(row, settings);
        resp.context_menu(|ui| {
            ui::menu_pad(ui);
            for op in ops {
                if ui::menu_item(ui, op.short()).clicked() {
                    cmds.push(Command::RemoteAt(op, row.node.clone()));
                    ui.close();
                }
            }
        });
    }

    fn click(&mut self, row: &Row, cmds: &mut Vec<Command>) {
        let host = row.node.host.clone();
        match row.kind {
            Kind::Host if self.info(&host).is_some() => self.link_mut(&host).into_iter().for_each(|l| l.expanded ^= true),
            Kind::Host if self.link(&host).is_some_and(|l| l.state == State::Connecting) => {}
            Kind::Host => cmds.push(Command::RemoteAt(Op::Connect, row.node.clone())),
            Kind::Dir if row.open.is_some() => {
                let path = row.node.path.clone();
                let Some(link) = self.link_mut(&host) else { return };
                if !link.open.remove(&path) {
                    link.open.insert(path.clone());
                    if !link.dirs.contains_key(&path) {
                        self.list(&host, &path);
                    }
                }
            }
            Kind::File if row.problem.is_none() => cmds.push(Command::RemoteAt(Op::Open, row.node.clone())),
            _ => {}
        }
    }

    fn ui(&mut self, ui: &mut Ui, theme: &Theme, settings: &Settings, cmds: &mut Vec<Command>) {
        self.load_config();
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ui::section_header(ui, theme, "Remote");
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            for (icon, op) in [(icons::PLUS, Op::Connect), (icons::FOLDER_OPEN, Op::OpenFolder), (icons::ARROWS_CLOCKWISE, Op::Refresh)] {
                if ui::icon_button(ui, theme, icon, 22.0, false, op.short()).clicked() {
                    cmds.push(Command::Remote(op));
                }
            }
        });
        if !self.ready().is_empty() || self.search.is_some() {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let width = ui.available_width() - if self.search.is_some() { 28.0 } else { 0.0 };
                    let edit = ui.add(TextEdit::singleline(&mut self.query).hint_text("Search on host (Enter)").desired_width(width).margin(ui::FIELD));
                    if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        cmds.push(Command::Remote(Op::Search));
                    }
                    if self.search.is_some() && ui::icon_button(ui, theme, icons::STOP, 22.0, false, "Cancel Search").clicked() {
                        self.cancel_search();
                    }
                });
            });
        }
        let rows = self.rows(settings);
        if rows.is_empty() {
            crate::app::note(ui, theme, "No hosts yet. Connect to one with user@host, add Host entries to ~/.ssh/config, or attach to a running container with Remote: Attach to Running Container.");
        }
        ScrollArea::vertical().id_salt("remote").auto_shrink(false).show(ui, |ui| {
            for row in &rows {
                self.row_ui(ui, theme, row, settings, cmds);
            }
            self.hits_ui(ui, theme, cmds);
        });
    }

    fn hits_ui(&mut self, ui: &mut Ui, theme: &Theme, cmds: &mut Vec<Command>) {
        if self.search.is_none() && self.hits.is_empty() && self.hits_note.is_none() {
            return;
        }
        let (host, dir) = self.hits_at.clone();
        ui.add_space(6.0);
        ui::section_header(ui, theme, if self.search.is_some() { "Searching..." } else { "Search results" });
        for (index, hit) in self.hits.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
            ui::row_bg(ui, theme, r, resp.id, resp.hovered(), false);
            ui::list_item(ui, &resp, &format!("{} line {}: {}", hit.path, hit.line, hit.text), false, (index, self.hits.len()));
            let shown = hit.path.strip_prefix(&dir).unwrap_or(&hit.path).trim_start_matches('/');
            let end = ui::fit(ui, pos2(r.left() + 14.0, r.center().y), Align2::LEFT_CENTER, &format!("{shown}:{}", hit.line), FontId::proportional(ui::NOTE), theme.accent, r.width() * 0.5).right();
            ui::fit(ui, pos2(end + 8.0, r.center().y), Align2::LEFT_CENTER, &hit.text, FontId::proportional(ui::NOTE), theme.text, r.right() - end - 16.0);
            if resp.on_hover_text(format!("{host}:{}", hit.path)).clicked() {
                cmds.push(Command::RemoteAt(Op::Open, Node { host: host.clone(), path: hit.path.clone(), dir: false, line: hit.line }));
            }
        }
        if let Some(note) = &self.hits_note {
            crate::app::note(ui, theme, note);
        }
    }

    fn dialog_ui(&mut self, ctx: &egui::Context, theme: &Theme) -> Option<Answer> {
        let dialog = self.dialog.as_mut()?;
        let mut choice = None;
        let modal = ui::modal(ctx, "remote_dialog", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(380.0);
            match dialog {
                Dialog::Input { ask, title, text, local } => {
                    ui.heading(title.as_str());
                    if matches!(ask, Ask::Connect) {
                        ui.label("Halo runs your ssh client with your keys, agent and ~/.ssh/config. It never asks for or stores a password.");
                    }
                    ui.add_space(6.0);
                    let hint = match ask {
                        Ask::Connect => "user@host or user@host:port",
                        Ask::Forward(_) => "Remote port",
                        _ => "",
                    };
                    let edit = ui.add(TextEdit::singleline(text).hint_text(hint).margin(ui::FIELD).desired_width(f32::INFINITY));
                    if ui.memory(|m| m.focused().is_none()) {
                        edit.request_focus();
                    }
                    if matches!(ask, Ask::Forward(_)) {
                        ui.add_space(6.0);
                        ui.add(TextEdit::singleline(local).hint_text("Local port (same as remote when empty)").margin(ui::FIELD).desired_width(f32::INFINITY));
                    }
                    let valid = check(ask, text, local);
                    if let (Err(error), false) = (&valid, text.trim().is_empty()) {
                        ui.add_space(4.0);
                        ui.colored_label(theme.error, error);
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if keys.primary(ui, "OK", valid.is_ok()) {
                            choice = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(false);
                        }
                    });
                }
                Dialog::Confirm { title, text, button, .. } | Dialog::Share { title, text, button, .. } => {
                    ui.heading(title.as_str());
                    ui.add(egui::Label::new(text.as_str()).wrap());
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if keys.primary(ui, button.as_str(), true) {
                            choice = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(false);
                        }
                    });
                }
            }
        });
        let ok = choice.or(modal.should_close().then_some(false))?;
        let dialog = self.dialog.take()?;
        match (ok, dialog) {
            (false, _) => None,
            (true, Dialog::Input { ask, text, local, .. }) => Some(Answer::Input(ask, text.trim().to_owned(), local.trim().to_owned())),
            (true, Dialog::Confirm { host, job, reconnect, .. }) => Some(Answer::Confirm(host, job, reconnect)),
            (true, Dialog::Share { port, client, .. }) => Some(Answer::Share(port, client)),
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
    pub(crate) fn remote_view(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        self.remote.ui(ui, &theme, &self.settings, &mut self.cmds);
    }

    pub(crate) fn remote_ports(&mut self, ui: &mut Ui, rect: Rect) -> Rect {
        let rows = self.remote.forwards.len() + self.remote.tunnels.items.len();
        let height = (52.0 + 22.0 * rows as f32).min(rect.height());
        let top = Rect::from_min_size(rect.min, vec2(rect.width(), height));
        let theme = self.theme.clone();
        ui.scope_builder(UiBuilder::new().max_rect(top.shrink2(vec2(14.0, 0.0))), |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            ui.painter().text(pos2(head.left(), head.center().y), Align2::LEFT_CENTER, "SSH PORT FORWARDS", FontId::proportional(ui::SMALL), theme.text_dim);
            if crate::testing::hover_button(ui, &theme, head, 0, icons::PLUS, "Forward a Port...") {
                self.cmds.push(Command::Remote(Op::Forward));
            }
            for f in &self.remote.forwards {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                ui::row_bg(ui, &theme, r, resp.id, resp.hovered(), false);
                let label = format!("127.0.0.1:{}  {}  {}:{}", f.local, icons::ARROW_RIGHT, f.host, f.remote);
                ui::item(ui, &resp, ui::Role::ListItem, &format!("Local port {} forwards to port {} on {}", f.local, f.remote, f.host), false);
                ui::fit(ui, pos2(r.left(), r.center().y), Align2::LEFT_CENTER, &label, FontId::proportional(ui::BODY), theme.text, r.width() - 40.0);
                if crate::testing::hover_button(ui, &theme, r, 0, icons::X, "Stop Forwarding") {
                    self.cmds.push(Command::RemoteAt(Op::StopForward, Node { host: f.host.clone(), line: f.id as usize, ..Default::default() }));
                }
            }
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            ui.painter().text(pos2(head.left(), head.center().y), Align2::LEFT_CENTER, "PUBLIC TUNNELS", FontId::proportional(ui::SMALL), theme.text_dim);
            if crate::testing::hover_button(ui, &theme, head, 0, icons::PLUS, "Share a Port Publicly...") {
                self.cmds.push(Command::Remote(Op::Share));
            }
            for t in &self.remote.tunnels.items {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                ui::row_bg(ui, &theme, r, resp.id, resp.hovered(), false);
                let (label, name) = match &t.url {
                    Some(url) => (format!("{url}  {}  localhost:{}", icons::ARROW_LEFT, t.port), format!("Port {} is public at {url}", t.port)),
                    None => (format!("Starting {} for port {}...", t.client.program(), t.port), format!("Starting a tunnel for port {}", t.port)),
                };
                ui::item(ui, &resp, ui::Role::ListItem, &name, false);
                let room = r.width() - if t.url.is_some() { 90.0 } else { 40.0 };
                ui::fit(ui, pos2(r.left(), r.center().y), Align2::LEFT_CENTER, &label, FontId::proportional(ui::BODY), theme.text, room);
                if crate::testing::hover_button(ui, &theme, r, 0, icons::X, "Stop Sharing") {
                    self.cmds.push(Command::RemoteAt(Op::StopShare, Node { line: t.id as usize, ..Default::default() }));
                }
                if let Some(url) = &t.url {
                    if crate::testing::hover_button(ui, &theme, r, 1, icons::ARROW_SQUARE_OUT, "Open in Browser") {
                        ui::open_url(url);
                    }
                    if crate::testing::hover_button(ui, &theme, r, 2, icons::COPY, "Copy Address") {
                        ui.ctx().copy_text(url.clone());
                    }
                }
            }
        });
        Rect::from_min_max(pos2(rect.left(), rect.top() + height), rect.max)
    }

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
            let Some(file) = self.remote.files.iter().find(|f| f.local == *local) else { continue };
            let (host, path) = (file.host.clone(), file.path.clone());
            let version = self.editors.hold(local);
            let job = Job::Save { path: path.clone(), local: local.clone(), expect: file.sig.clone(), version, force: false };
            if self.remote.info(&host).is_some() && self.remote.send(&host, job.clone()) {
                continue;
            }
            let text = format!("Halo is not connected to {host}, so {path} was saved only in Halo's cache and the tab stays unsaved. Reconnect and upload it?");
            self.remote.ask(Dialog::Confirm { title: "Not connected".into(), text, button: "Reconnect".into(), host, job, reconnect: true });
            ctx.request_repaint();
        }
    }

    pub(crate) fn remote_frame(&mut self, ctx: &egui::Context) {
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
        let editors = &self.editors;
        let closed: Vec<PathBuf> = self.remote.files.iter().filter(|f| !editors.held.contains(&f.local) && !editors.has_open(|p| p == f.local)).map(|f| f.local.clone()).collect();
        for local in closed {
            let _ = std::fs::remove_file(&local);
            self.remote.files.retain(|f| f.local != local);
            self.editors.remote.remove(&local);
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
                let Some(at) = remote.links.iter().position(|l| l.host == host && l.seq == seq) else { return };
                self.remote_link_event(at, host, event, ctx);
            }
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
                link.open.insert(root.clone());
                let remember = link.save && !self.settings.remote_hosts.contains(&host) && !self.remote.config.iter().flatten().any(|c| *c == host);
                self.remote.list(&host, &root);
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
                    self.remote.forwards.retain(|f| f.host != host);
                    if self.remote.search.is_some() && self.remote.hits_at.0 == host {
                        self.remote.cancel_search();
                    }
                    let action = vec![("Reconnect".to_owned(), Command::RemoteAt(Op::Connect, host_node(&host)))];
                    ui::notify_with(ui::Severity::Warning, format!("Lost the connection to {host}: {text} Open remote tabs stay open; save reconnects."), action);
                }
            }
            Event::Listed(dir, result) => drop(link.dirs.insert(dir, Some(result))),
            Event::Opened { path, local, sig, line } => {
                self.remote.files.retain(|f| f.local != local);
                self.remote.files.push(File { host: host.clone(), path: path.clone(), local: local.clone(), sig });
                self.editors.remote.insert(local.clone(), format!("{host}:{path}"));
                self.editors.held.remove(&local);
                self.editors.open(&local);
                if line > 0 {
                    self.cmds.push(Command::GoTo(line, 1));
                }
            }
            Event::Saved { local, version, result } => {
                let file = self.remote.files.iter_mut().find(|f| f.local == local);
                match (result, file) {
                    (Ok(sig), file) => {
                        file.into_iter().for_each(|f| f.sig = sig.clone());
                        self.editors.release(&local, version);
                    }
                    (Err(error), file) => {
                        let label = file.map_or(local.display().to_string(), |f| format!("{}:{}", f.host, f.path));
                        if !self.editors.has_open(|p| p == local) {
                            self.editors.open(&local);
                        }
                        ui::notify_error(format!("Could not upload {label}: {error} The tab stays unsaved; save again to retry."));
                    }
                }
            }
            Event::Conflict(job) => {
                let Job::Save { path, .. } = &job else { return };
                let text = format!("{host}:{path} changed on the host after Halo opened it. Overwrite it with your version? Cancel keeps your text in the unsaved tab.");
                self.remote.ask(Dialog::Confirm { title: "Changed on the host".into(), text, button: "Overwrite".into(), host, job, reconnect: false });
            }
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
                        f.path = format!("{to}{rest}");
                        self.editors.remote.insert(f.local.clone(), format!("{host}:{}", f.path));
                    }
                }
                for dir in [proto::parent(&from), proto::parent(&to)] {
                    if self.remote.link(&host).is_some_and(|l| l.dirs.contains_key(&dir)) {
                        self.remote.list(&host, &dir);
                    }
                }
            }
            Event::Done(text) => ui::notify_info(text),
            Event::Failed(text) => ui::notify_error(text),
            Event::Hits(_) | Event::Searched(_) | Event::ForwardEnded(_) => {}
        }
    }

    fn remote_open(&mut self, host: &str, path: &str, line: usize) {
        if let Some(f) = self.remote.files.iter().find(|f| f.host == host && f.path == path) {
            let local = f.local.clone();
            self.editors.open(&local);
            if line > 0 {
                self.cmds.push(Command::GoTo(line, 1));
            }
            return;
        }
        let local = match proto::cache_path(&cache_dir(), host, path) {
            Ok(local) => local,
            Err(error) => return ui::notify_error(error),
        };
        if self.remote.files.iter().any(|f| f.local.to_string_lossy().eq_ignore_ascii_case(&local.to_string_lossy())) {
            return ui::notify_error(format!("{path} differs only in letter case from an open remote file. Close that tab first."));
        }
        if !self.remote.send(host, Job::Open { path: path.to_owned(), local, line }) {
            ui::notify(format!("Connect to {host} first."));
        }
    }

    fn remote_answer(&mut self, answer: Answer, ctx: &egui::Context) {
        match answer {
            Answer::Confirm(host, job, reconnect) => {
                if reconnect && self.remote.link(&host).is_none_or(|l| l.jobs.is_none()) {
                    self.remote_connect(&host, false, ctx);
                }
                if !self.remote.send(&host, job) {
                    ui::notify(format!("Connect to {host} first."));
                }
            }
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
                    link.dirs.clear();
                }
                self.remote.list(&host, &path);
                self.reveal(View::Remote);
            }
            Answer::Input(ask @ (Ask::NewFile(..) | Ask::NewFolder(..)), name, _) => {
                let (Ask::NewFile(host, dir) | Ask::NewFolder(host, dir)) = &ask else { return };
                let job = Job::Create { path: proto::join(dir, &name), dir: matches!(ask, Ask::NewFolder(..)) };
                self.remote.send(host, job);
            }
            Answer::Input(Ask::Rename(host, path), name, _) => {
                self.remote.send(&host, Job::Rename(path.clone(), proto::join(&proto::parent(&path), &name)));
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
                        args.extend(dir.map(|d| format!("cd {} && exec $SHELL -l", proto::quote(&d))));
                        (format!("ssh {}", node.host), "ssh".to_owned(), args)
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
                let Some(node) = node.filter(|n| self.remote.info(&n.host).is_some()) else {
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
        assert_eq!(Op::Connect.id(), "connect");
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
            app.remote.files.push(File { host: "local".into(), path: "/x".into(), local: local.clone(), sig: String::new() });
        }
        app.remote_saved(&locals, &ctx);
        app.remote_saved(&locals[..1], &ctx);
        app.remote.ask(input(Ask::Connect, "Connect to Host", String::new()));
        assert_eq!((app.remote.dialog.as_ref().and_then(saves), app.remote.asks.len()), (Some(locals[0].as_path()), 3));
        for local in &locals[1..] {
            app.remote.dialog = None;
            settle(&mut app, &ctx, &|_| true);
            assert_eq!(app.remote.dialog.as_ref().and_then(saves), Some(local.as_path()));
        }
        assert!(locals.iter().all(|l| app.editors.held.contains(l)));
        app.remote.connect("local", Arc::new(Local(sh, None)), false, &ctx);
        let seq = app.remote.links[0].seq;
        app.remote_answer(Answer::Confirm("local".into(), Job::List("/".into()), true), &ctx);
        assert_eq!(app.remote.links[0].seq, seq, "a second answer keeps the new connection and its uploads");
        app.remote.disconnect("local");
        app.editors.held.clear();
        app.remote.files.clear();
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
        assert!(app.editors.held.contains(&local));
        assert!(settle(&mut app, &ctx, &|a| !a.editors.held.contains(&local)));
        assert_eq!(host_text(), "two\n");
        for text in ["quick\n", "quicker\n"] {
            std::fs::write(&local, text).unwrap();
            app.remote_saved(std::slice::from_ref(&local), &ctx);
        }
        assert!(settle(&mut app, &ctx, &|a| !a.editors.held.contains(&local) || a.remote.dialog.is_some()));
        settle(&mut app, &ctx, &|_| host_text() == "quicker\n");
        assert!(app.remote.dialog.is_none(), "a second save before the first ends is not a conflict");
        std::fs::write(dir.join("notes.txt"), "edited on host\n").unwrap();
        std::fs::write(&local, "three\n").unwrap();
        app.remote_saved(std::slice::from_ref(&local), &ctx);
        assert!(settle(&mut app, &ctx, &|a| a.remote.dialog.is_some()));
        let Some(Dialog::Confirm { host, job, reconnect: false, .. }) = app.remote.dialog.take() else { panic!("expected the conflict question") };
        assert_eq!(host_text(), "edited on host\n");
        assert!(app.editors.held.contains(&local));
        app.remote_answer(Answer::Confirm(host, job, false), &ctx);
        assert!(settle(&mut app, &ctx, &|a| !a.editors.held.contains(&local)));
        assert_eq!(host_text(), "three\n");
        app.remote.disconnect("local");
        app.remote_saved(std::slice::from_ref(&local), &ctx);
        assert!(app.editors.held.contains(&local) && matches!(app.remote.dialog, Some(Dialog::Confirm { reconnect: true, .. })));
        app.remote.dialog = None;
        app.editors.held.clear();
        app.editors.discard_all();
        app.editors.close_all_tabs();
        settle(&mut app, &ctx, &|_| true);
        assert!(!local.exists() && app.remote.files.is_empty() && app.editors.remote.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
