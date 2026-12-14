use crate::app::{Halo, note};
use crate::command::Command;
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::{self, Align2, Color32, FontId, Key, Modifiers, RichText, ScrollArea, Sense, TextEdit, Ui, pos2, vec2};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};

const IDLE: f64 = 120.0;
const SHELL: &str = "command -v bash >/dev/null && exec bash || exec sh";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Refresh,
    Prune,
    Start,
    Stop,
    Restart,
    Pause,
    Unpause,
    Remove,
    Logs,
    Shell,
    Inspect,
    Browse,
    CopyId,
    CopyName,
    Up,
    Down,
    Run,
    Pull,
    Files,
}

use Op::*;

pub const OPS: [Op; 19] = [Refresh, Prune, Start, Stop, Restart, Pause, Unpause, Remove, Logs, Shell, Inspect, Browse, CopyId, CopyName, Up, Down, Run, Pull, Files];

impl Op {
    pub fn label(self) -> &'static str {
        match self {
            Refresh => "Docker: Refresh",
            Prune => "Docker Images: Prune Dangling Images",
            Start => "Docker: Start...",
            Stop => "Docker: Stop...",
            Restart => "Docker: Restart...",
            Pause => "Docker Containers: Pause...",
            Unpause => "Docker Containers: Unpause...",
            Remove => "Docker: Remove...",
            Logs => "Docker: View Logs...",
            Shell => "Docker Containers: Attach Shell...",
            Inspect => "Docker: Inspect...",
            Browse => "Docker Containers: Open in Browser...",
            CopyId => "Docker: Copy ID...",
            CopyName => "Docker Containers: Copy Name...",
            Up => "Docker Compose: Up...",
            Down => "Docker Compose: Down...",
            Run => "Docker Images: Run...",
            Pull => "Docker Images: Pull...",
            Files => "Docker Containers: Browse Files in Remote View...",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Refresh => "Refresh",
            Prune => "Prune Dangling Images",
            Start => "Start",
            Stop => "Stop",
            Restart => "Restart",
            Pause => "Pause",
            Unpause => "Unpause",
            Remove => "Remove",
            Logs => "View Logs",
            Shell => "Attach Shell",
            Inspect => "Inspect",
            Browse => "Open in Browser",
            CopyId => "Copy ID",
            CopyName => "Copy Name",
            Up => "Compose Up",
            Down => "Compose Down",
            Run => "Run",
            Pull => "Pull",
            Files => "Browse Files",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Start | Up | Run => icons::PLAY,
            Stop | Down => icons::STOP,
            Restart => icons::ARROW_CLOCKWISE,
            Pause | Unpause => icons::PAUSE,
            Remove => icons::TRASH,
            Logs => icons::SCROLL,
            Shell => icons::TERMINAL,
            Pull => icons::DOWNLOAD_SIMPLE,
            Files => icons::FOLDER_OPEN,
            _ => icons::INFO,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Container(String),
    Project(String),
    Image(String),
    Volume(String),
    Network(String),
    Images,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    Refresh,
    Inspect(String),
    Prune,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    Run(Vec<String>, Then),
    Confirm(String, String, Vec<String>, Then),
    Terminal(String, Vec<String>),
    Copy(String),
    Browse(String),
    Files(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: Vec<u16>,
    pub project: Option<String>,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Image {
    pub id: String,
    pub repo: String,
    pub tag: String,
    pub size: String,
    pub age: String,
}

impl Image {
    fn tagged(&self) -> bool {
        self.repo != "<none>" && self.tag != "<none>"
    }

    fn name(&self) -> String {
        if self.tagged() { format!("{}:{}", self.repo, self.tag) } else { self.id.clone() }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lists {
    pub os: String,
    pub containers: Vec<Container>,
    pub images: Vec<Image>,
    pub volumes: Vec<(String, String)>,
    pub networks: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    Missing(String),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Ready,
    Missing(String),
    Down(String),
}

enum Msg {
    Listed(bool, Result<Lists, Fail>),
    Done(Target, Result<String, String>, Then),
    Changed,
    Ended,
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    section: usize,
    depth: usize,
    state: String,
    label: String,
    detail: String,
    tip: String,
    target: Target,
    fold: Option<bool>,
}

type Confirm = (String, String, Target, Vec<String>, Then);

pub struct Docker {
    bin: String,
    pub lists: Lists,
    pub state: State,
    loading: bool,
    pending: bool,
    via_wsl: bool,
    pub attach: bool,
    wsl: Option<PathBuf>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    events: Option<Events>,
    painted: u64,
    wanted: bool,
    blurred: Option<f64>,
    due: Option<f64>,
    busy: Vec<Target>,
    confirm: Option<Confirm>,
    selected: Option<Target>,
    filter: String,
    open: [bool; 4],
    collapsed: Vec<String>,
}

impl Default for Docker {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            bin: "docker".into(),
            lists: Lists::default(),
            state: State::Idle,
            loading: false,
            pending: false,
            via_wsl: false,
            attach: false,
            wsl: None,
            tx,
            rx,
            events: None,
            painted: 0,
            wanted: false,
            blurred: None,
            due: None,
            busy: vec![],
            confirm: None,
            selected: None,
            filter: String::new(),
            open: [true, true, false, false],
            collapsed: vec![],
        }
    }
}

struct Events(Child);

impl Drop for Events {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

pub fn exec_args(tty: bool, dir: Option<&str>, user: Option<&str>, container: &str, tail: &[&str]) -> Vec<String> {
    let mut args = strings(&["exec", if tty { "-it" } else { "-i" }]);
    for (flag, value) in [("-w", dir), ("-u", user)] {
        if let Some(value) = value {
            args.extend([flag.to_owned(), value.to_owned()]);
        }
    }
    args.push(container.to_owned());
    args.extend(strings(tail));
    args
}

pub fn shell_args(container: &str, dir: Option<&str>, user: Option<&str>) -> Vec<String> {
    exec_args(true, dir, user, container, &["sh", "-c", SHELL])
}

fn win_quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_owned();
    }
    let (mut out, mut slashes) = (String::from('"'), 0);
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

pub fn native(args: Vec<String>) -> Vec<String> {
    match cfg!(windows) {
        true => args.iter().map(|a| win_quote(a)).collect(),
        false => args,
    }
}

pub(crate) fn exec(program: &str, args: &[String]) -> Result<String, Fail> {
    match crate::terminal::hidden_command(program).args(args).stdin(Stdio::null()).output() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(Fail::Missing(format!("{program}: {error}"))),
        Err(error) => Err(Fail::Failed(format!("Could not run {program}: {error}"))),
        Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            Err(Fail::Failed(if err.is_empty() { format!("{program} {} failed ({})", args.join(" "), out.status) } else { err }))
        }
    }
}

fn labels(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for piece in text.split(',') {
        match (piece.split_once('='), out.last_mut()) {
            (Some((k, v)), _) => out.push((k.to_owned(), v.to_owned())),
            (None, Some(last)) => last.1 = format!("{},{piece}", last.1),
            (None, None) => {}
        }
    }
    out
}

fn ports(text: &str) -> Vec<u16> {
    let mut out = vec![];
    for (host, inner) in text.split(", ").filter_map(|p| p.split_once("->")) {
        if let Some(port) = host.rsplit(':').next().and_then(|p| p.parse().ok()).filter(|p| inner.ends_with("/tcp") && !out.contains(p)) {
            out.push(port);
        }
    }
    out
}

fn objects(text: &str) -> impl Iterator<Item = Value> + '_ {
    text.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).filter(Value::is_object)
}

fn field(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}

pub fn parse_containers(text: &str) -> Vec<Container> {
    objects(text)
        .map(|v| {
            let labels = labels(v["Labels"].as_str().unwrap_or_default());
            let label = |k: &str| labels.iter().find(|l| l.0 == k).map(|l| l.1.clone()).filter(|l| !l.is_empty());
            Container {
                id: field(&v, "ID"),
                name: field(&v, "Names").split(',').next().unwrap_or_default().to_owned(),
                image: field(&v, "Image"),
                state: field(&v, "State").to_lowercase(),
                status: field(&v, "Status"),
                ports: ports(&field(&v, "Ports")),
                project: label("com.docker.compose.project"),
                files: label("com.docker.compose.project.config_files").map_or(vec![], |f| f.split(',').map(str::to_owned).collect()),
            }
        })
        .collect()
}

pub fn parse_images(text: &str) -> Vec<Image> {
    objects(text).map(|v| Image { id: field(&v, "ID"), repo: field(&v, "Repository"), tag: field(&v, "Tag"), size: field(&v, "Size"), age: field(&v, "CreatedSince") }).collect()
}

fn parse_named(text: &str) -> Vec<(String, String)> {
    objects(text).map(|v| (field(&v, "Name"), field(&v, "Driver"))).collect()
}

pub fn event_matters(line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return false };
    let action = v["Action"].as_str().or(v["status"].as_str()).unwrap_or_default();
    let quiet = ["exec_", "health_status", "attach", "detach", "resize", "top", "archive-path", "extract-to-dir"];
    matches!(v["Type"].as_str(), Some("container" | "image" | "volume" | "network")) && !quiet.iter().any(|q| action.starts_with(q))
}

fn list(bin: &str, wsl: Option<&Path>) -> (bool, Result<Lists, Fail>) {
    let run = |via: bool, args: &[&str]| {
        let args = strings(args);
        let (program, args) = if via { crate::wsl::wrap(wsl, bin, &args) } else { (bin.to_owned(), args) };
        exec(&program, &args)
    };
    let version = ["version", "--format", "{{.Server.Os}}"];
    let (via, os) = match run(false, &version) {
        Err(Fail::Missing(_)) if wsl.is_some() => (true, run(true, &version)),
        other => (false, other),
    };
    let json = |args: &[&str]| run(via, &[args, &["--format", "{{json .}}"]].concat());
    let lists = os.and_then(|os| {
        Ok(Lists {
            os: os.trim().to_owned(),
            containers: parse_containers(&json(&["ps", "-a"])?),
            images: parse_images(&json(&["images"])?),
            volumes: parse_named(&json(&["volume", "ls"])?),
            networks: parse_named(&json(&["network", "ls"])?),
        })
    });
    (via, lists)
}

fn dot(theme: &Theme, state: &str) -> Option<Color32> {
    match state {
        "running" => Some(theme.added),
        "paused" => Some(theme.warning),
        "restarting" => Some(theme.accent),
        "" => None,
        _ => Some(theme.text_dim),
    }
}

impl Docker {
    pub fn command(&self, args: Vec<String>) -> (String, Vec<String>) {
        match &self.wsl {
            Some(dir) if self.via_wsl => crate::wsl::wrap(Some(dir), &self.bin, &args),
            _ => (self.bin.clone(), args),
        }
    }

    fn container(&self, id: &str) -> Option<&Container> {
        self.lists.containers.iter().find(|c| c.id == id)
    }

    pub fn plan(&self, op: Op, target: &Target) -> Option<Plan> {
        let run = |args: &[&str]| Some(Plan::Run(strings(args), Then::Refresh));
        let confirm = |text: String, button: &str, args: &[&str]| Some(Plan::Confirm(text, button.to_owned(), strings(args), Then::Refresh));
        match target {
            Target::Container(id) => {
                let c = self.container(id)?;
                let (running, paused) = (c.state == "running", c.state == "paused");
                let id = id.as_str();
                match op {
                    Start if !running && !paused => run(&["start", id]),
                    Stop if running || paused || c.state == "restarting" => run(&["stop", id]),
                    Restart => run(&["restart", id]),
                    Pause if running => run(&["pause", id]),
                    Unpause if paused => run(&["unpause", id]),
                    Remove if running || paused => confirm(format!("Force remove the running container {}?", c.name), "Force Remove", &["rm", "-f", id]),
                    Remove => confirm(format!("Remove the container {}?", c.name), "Remove", &["rm", id]),
                    Logs => Some(Plan::Terminal(c.name.clone(), strings(&["logs", "-f", "--tail", "500", id]))),
                    Shell if running && self.lists.os == "windows" => Some(Plan::Terminal(format!("{} (shell)", c.name), strings(&["exec", "-it", id, "cmd"]))),
                    Shell if running => Some(Plan::Terminal(format!("{} (shell)", c.name), strings(&["exec", "-it", id, "sh", "-c", SHELL]))),
                    Inspect => Some(Plan::Run(strings(&["container", "inspect", id]), Then::Inspect(c.name.clone()))),
                    Files if running => Some(Plan::Files(c.name.clone())),
                    Browse => c.ports.first().map(|p| Plan::Browse(format!("http://localhost:{p}"))),
                    CopyId => Some(Plan::Copy(c.id.clone())),
                    CopyName => Some(Plan::Copy(c.name.clone())),
                    _ => None,
                }
            }
            Target::Project(name) => {
                let files = &self.lists.containers.iter().find(|c| c.project.as_ref() == Some(name) && !c.files.is_empty())?.files;
                let mut args = strings(&["compose", "-p", name]);
                args.extend(files.iter().flat_map(|f| ["-f".to_owned(), f.clone()]));
                let tail = match op {
                    Up => &["up", "-d"][..],
                    Down => &["down"],
                    Restart => &["restart"],
                    Logs => &["logs", "-f", "--tail", "500"],
                    _ => return None,
                };
                args.extend(strings(tail));
                Some(match op {
                    Down => Plan::Confirm(format!("Stop and remove the containers of the Compose project {name}?"), "Down".into(), args, Then::Refresh),
                    Logs => Plan::Terminal(name.clone(), args),
                    _ => Plan::Run(args, Then::Refresh),
                })
            }
            Target::Image(id) => {
                let image = self.lists.images.iter().find(|i| i.id == *id)?;
                let name = image.name();
                match op {
                    Run => Some(Plan::Terminal(name.clone(), strings(&["run", "--rm", "-it", &name]))),
                    Pull if image.tagged() => run(&["pull", &name]),
                    Remove => confirm(format!("Remove the image {name}?"), "Remove", &["image", "rm", id]),
                    Inspect => Some(Plan::Run(strings(&["image", "inspect", id]), Then::Inspect(name))),
                    CopyId => Some(Plan::Copy(id.clone())),
                    _ => None,
                }
            }
            Target::Volume(name) | Target::Network(name) => {
                let kind = if matches!(target, Target::Volume(_)) { "volume" } else { "network" };
                match op {
                    Remove => confirm(format!("Remove the {kind} {name}?"), "Remove", &[kind, "rm", name]),
                    Inspect => Some(Plan::Run(strings(&[kind, "inspect", name]), Then::Inspect(name.clone()))),
                    _ => None,
                }
            }
            Target::Images if op == Prune => Some(Plan::Confirm("Remove all dangling images?".into(), "Prune".into(), strings(&["image", "prune", "-f"]), Then::Prune)),
            Target::Images => None,
        }
    }

    fn ops(&self, target: &Target) -> Vec<Op> {
        OPS.into_iter().filter(|op| self.plan(*op, target).is_some()).collect()
    }

    pub fn targets(&self, op: Op) -> Vec<(String, String, Target)> {
        let l = &self.lists;
        let mut projects: Vec<&String> = vec![];
        for p in l.containers.iter().filter_map(|c| c.project.as_ref()) {
            if !projects.contains(&p) {
                projects.push(p);
            }
        }
        let all = l.containers.iter().map(|c| (c.name.clone(), "container", Target::Container(c.id.clone())))
            .chain(projects.into_iter().map(|p| (p.clone(), "compose project", Target::Project(p.clone()))))
            .chain(l.images.iter().map(|i| (i.name(), "image", Target::Image(i.id.clone()))))
            .chain(l.volumes.iter().map(|v| (v.0.clone(), "volume", Target::Volume(v.0.clone()))))
            .chain(l.networks.iter().map(|n| (n.0.clone(), "network", Target::Network(n.0.clone()))));
        all.filter(|t| self.plan(op, &t.2).is_some()).map(|(label, kind, t)| (label, kind.to_owned(), t)).collect()
    }

    fn rows(&self) -> Vec<Row> {
        let filter = self.filter.trim().to_lowercase();
        let hit = |texts: &[&str]| filter.is_empty() || texts.iter().any(|t| t.to_lowercase().contains(&filter));
        let mut rows = vec![];
        let mut containers: Vec<&Container> = self.lists.containers.iter().filter(|c| hit(&[&c.name, &c.image, &c.status, c.project.as_deref().unwrap_or_default()])).collect();
        containers.sort_by_key(|c| (c.state != "running", c.name.to_lowercase()));
        let mut groups: Vec<(Option<&String>, Vec<&Container>)> = vec![];
        for c in containers {
            match groups.iter_mut().find(|g| g.0 == c.project.as_ref()) {
                Some(g) => g.1.push(c),
                None => groups.push((c.project.as_ref(), vec![c])),
            }
        }
        groups.sort_by_key(|g| g.0.is_none());
        let container_row = |c: &Container, depth| {
            let ports: Vec<String> = c.ports.iter().map(u16::to_string).collect();
            let detail = [c.image.as_str(), &c.status, &ports.join(", ")].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("  ");
            Row { section: 0, depth, state: c.state.clone(), label: c.name.clone(), detail, tip: format!("{} ({})", c.id, c.image), target: Target::Container(c.id.clone()), fold: None }
        };
        for (project, members) in groups {
            let Some(project) = project else {
                rows.extend(members.into_iter().map(|c| container_row(c, 0)));
                continue;
            };
            let open = !self.collapsed.contains(project);
            let state = if members.iter().any(|c| c.state == "running") { "running" } else { "exited" };
            let detail = format!("{} of {} running", members.iter().filter(|c| c.state == "running").count(), members.len());
            rows.push(Row { section: 0, depth: 0, state: state.into(), label: project.clone(), detail, tip: format!("Compose project {project}"), target: Target::Project(project.clone()), fold: Some(open) });
            if open {
                rows.extend(members.into_iter().map(|c| container_row(c, 1)));
            }
        }
        for i in self.lists.images.iter().filter(|i| hit(&[&i.name()])) {
            rows.push(Row { section: 1, depth: 0, state: String::new(), label: i.name(), detail: format!("{}  {}", i.size, i.age), tip: i.id.clone(), target: Target::Image(i.id.clone()), fold: None });
        }
        for (section, list) in [(2, &self.lists.volumes), (3, &self.lists.networks)] {
            for (name, driver) in list.iter().filter(|n| hit(&[&n.0])) {
                let target = if section == 2 { Target::Volume(name.clone()) } else { Target::Network(name.clone()) };
                rows.push(Row { section, depth: 0, state: String::new(), label: name.clone(), detail: driver.clone(), tip: name.clone(), target, fold: None });
            }
        }
        rows
    }

    pub fn refresh(&mut self, ctx: &egui::Context) {
        if self.loading {
            self.pending = true;
            return;
        }
        self.loading = true;
        let (bin, wsl, tx, ctx) = (self.bin.clone(), self.wsl.clone(), self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let (via, result) = list(&bin, wsl.as_deref());
            let _ = tx.send(Msg::Listed(via, result));
            ctx.request_repaint();
        });
    }

    fn spawn(&mut self, target: Target, args: Vec<String>, then: Then, ctx: &egui::Context) {
        let (program, args) = self.command(args);
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        self.busy.push(target.clone());
        std::thread::spawn(move || {
            let result = exec(&program, &args).map_err(|(Fail::Missing(e) | Fail::Failed(e))| e);
            let _ = tx.send(Msg::Done(target, result, then));
            ctx.request_repaint();
        });
    }

    pub fn act(&mut self, target: Target, plan: Plan, ctx: &egui::Context) {
        match plan {
            Plan::Run(args, then) => self.spawn(target, args, then, ctx),
            Plan::Confirm(text, button, args, then) => self.confirm = Some((text, button, target, args, then)),
            Plan::Copy(text) => ctx.copy_text(text),
            Plan::Browse(url) => ui::open_url(&url),
            Plan::Terminal(..) | Plan::Files(_) => {}
        }
    }

    fn start_events(&mut self, ctx: &egui::Context) {
        let (program, args) = self.command(strings(&["events", "--format", "{{json .}}"]));
        let child = crate::terminal::hidden_command(&program).args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let Ok(mut child) = child else { return };
        let Some(out) = child.stdout.take() else { return };
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if event_matters(&line) {
                    let _ = tx.send(Msg::Changed);
                    ctx.request_repaint();
                }
            }
            let _ = tx.send(Msg::Ended);
            ctx.request_repaint();
        });
        self.events = Some(Events(child));
    }

    fn stop(&mut self) {
        self.events = None;
    }

    fn receive(&mut self, msg: Msg, ctx: &egui::Context, cmds: &mut Vec<Command>) {
        match msg {
            Msg::Listed(via, result) => {
                (self.loading, self.via_wsl) = (false, via);
                match result {
                    Ok(lists) => (self.state, self.lists) = (State::Ready, lists),
                    Err(Fail::Missing(e)) => self.state = State::Missing(e),
                    Err(Fail::Failed(e)) => self.state = State::Down(e),
                }
                if std::mem::take(&mut self.attach) {
                    cmds.push(Command::RemoteAt(crate::remote::Op::AttachPick, Default::default()));
                }
                if std::mem::take(&mut self.pending) {
                    self.refresh(ctx);
                } else if self.wanted && self.events.is_none() && self.state == State::Ready {
                    self.start_events(ctx);
                }
            }
            Msg::Done(target, result, then) => {
                self.busy.retain(|t| *t != target);
                match (result, then) {
                    (Err(error), _) => ui::notify_error(error),
                    (Ok(out), Then::Inspect(name)) => cmds.push(Command::OpenText(format!("{name} (inspect)"), out, PathBuf::from("inspect.json"))),
                    (Ok(out), Then::Prune) => ui::notify_info(out.lines().rev().find(|l| l.contains("reclaimed")).unwrap_or("Pruned dangling images.").trim().to_owned()),
                    (Ok(_), Then::Refresh) => {}
                }
                self.refresh(ctx);
            }
            Msg::Changed => self.due = Some(ctx.input(|i| i.time) + 0.4),
            Msg::Ended => {
                self.stop();
                if self.wanted {
                    self.refresh(ctx);
                }
            }
        }
    }

    pub fn frame(&mut self, ctx: &egui::Context, wsl: Option<PathBuf>, cmds: &mut Vec<Command>) {
        if self.wsl != wsl {
            (self.wsl, self.via_wsl) = (wsl, false);
        }
        let (now, focused) = ctx.input(|i| (i.time, i.viewport().focused.unwrap_or(true)));
        self.blurred = if focused { None } else { Some(self.blurred.unwrap_or(now)) };
        let visible = self.painted > 0 && self.painted + 2 >= ctx.cumulative_pass_nr();
        let want = visible && self.blurred.is_none_or(|at| now - at < IDLE);
        if want && !self.wanted {
            self.refresh(ctx);
        }
        self.wanted = want;
        if !want {
            self.stop();
        } else if let Some(at) = self.blurred {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((at + IDLE - now).max(0.1)));
        }
        while let Ok(msg) = self.rx.try_recv() {
            self.receive(msg, ctx, cmds);
        }
        match self.due {
            Some(at) if now >= at => {
                self.due = None;
                self.refresh(ctx);
            }
            Some(at) => ctx.request_repaint_after(std::time::Duration::from_secs_f64(at - now)),
            None => {}
        }
        self.confirm_ui(ctx);
    }

    fn confirm_ui(&mut self, ctx: &egui::Context) {
        let Some((text, button, target, args, then)) = self.confirm.clone() else { return };
        let mut choice = None;
        let modal = ui::modal(ctx, "docker_confirm", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(360.0);
            ui.heading("Docker");
            ui.label(text);
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if keys.primary(ui, button, true) {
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
        if let Some(yes) = choice {
            self.confirm = None;
            if yes {
                self.spawn(target, args, then, ctx);
            }
        }
    }

    fn row(&mut self, ui: &mut Ui, theme: &Theme, row: &Row, cmds: &mut Vec<Command>) {
        let selected = self.selected.as_ref() == Some(&row.target);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
        ui::row_bg(ui, theme, r, resp.id, resp.hovered(), selected);
        ui::tree_item(ui, &resp, &format!("{}, {}", row.label, if row.state.is_empty() { &row.detail } else { &row.state }), selected, row.depth, row.fold);
        let x = r.left() + 12.0 + row.depth as f32 * 14.0;
        let painter = ui.painter().with_clip_rect(r);
        if let Some(open) = row.fold {
            ui::caret(&painter, pos2(x, r.center().y), ui::anim(ui, resp.id.with("open"), open), theme.text_dim);
        }
        let icon_at = pos2(x + 20.0, r.center().y);
        if self.busy.contains(&row.target) {
            ui::spinner(ui, icon_at, 5.0, theme.accent);
        } else if let Some(color) = dot(theme, &row.state) {
            painter.circle_filled(icon_at, 4.0, color);
        }
        let max = r.right() - 12.0;
        let end = ui::fit(ui, pos2(x + 32.0, r.center().y), Align2::LEFT_CENTER, &row.label, FontId::proportional(ui::BODY), theme.text, max - x - 32.0);
        if !resp.hovered() {
            ui::fit(ui, pos2(end.right() + 8.0, r.center().y), Align2::LEFT_CENTER, &row.detail, FontId::proportional(ui::NOTE), theme.text_dim, max - end.right() - 8.0);
        }
        let ops = self.ops(&row.target);
        let mut used = false;
        if resp.hovered() {
            let inline = match &row.target {
                Target::Container(_) => [Start, Stop, Logs, Shell].as_slice(),
                Target::Project(_) => &[Up, Down, Logs],
                Target::Image(_) => &[Run, Inspect],
                _ => &[Remove],
            };
            for (slot, op) in inline.iter().filter(|op| ops.contains(op)).enumerate() {
                if crate::testing::hover_button(ui, theme, r, slot, op.icon(), op.short()) {
                    cmds.push(Command::DockerOn(*op, row.target.clone()));
                    used = true;
                }
            }
        }
        let resp = resp.on_hover_text(&row.tip);
        if resp.clicked() && !used {
            self.selected = Some(row.target.clone());
            resp.request_focus();
            if let (Some(_), Target::Project(name)) = (row.fold, &row.target) {
                match self.collapsed.iter().position(|c| c == name) {
                    Some(at) => drop(self.collapsed.remove(at)),
                    None => self.collapsed.push(name.clone()),
                }
            }
        }
        if selected && resp.has_focus() {
            let key = |k| ui.input_mut(|i| i.consume_key(Modifiers::NONE, k));
            let op = if key(Key::Delete) { Some(Remove) } else if key(Key::Enter) { Some(if matches!(row.target, Target::Container(_) | Target::Project(_)) { Logs } else { Inspect }) } else { None };
            if let Some(op) = op.filter(|op| ops.contains(op)) {
                cmds.push(Command::DockerOn(op, row.target.clone()));
            }
        }
        resp.context_menu(|ui| {
            ui::menu_pad(ui);
            for op in &ops {
                if ui::menu_item(ui, op.short()).clicked() {
                    cmds.push(Command::DockerOn(*op, row.target.clone()));
                    ui.close();
                }
            }
        });
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, cmds: &mut Vec<Command>) {
        self.painted = ui.ctx().cumulative_pass_nr();
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ui::section_header(ui, theme, "Docker");
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            if ui::icon_button(ui, theme, icons::ARROWS_CLOCKWISE, 24.0, false, "Refresh").clicked() {
                cmds.push(Command::Docker(Refresh));
            }
            if self.state == State::Ready && ui::icon_button(ui, theme, icons::BROOM, 24.0, false, "Prune Dangling Images").clicked() {
                cmds.push(Command::DockerOn(Prune, Target::Images));
            }
            if self.loading {
                let at = ui.cursor().min + vec2(14.0, 12.0);
                ui::spinner(ui, at, 5.0, theme.accent);
            }
        });
        let problem = match &self.state {
            State::Idle => return ui::skeleton(ui, theme, 6),
            State::Ready => None,
            State::Missing(e) => Some(("Docker was not found. Install Docker and make sure the docker command is on PATH.", e)),
            State::Down(e) => Some(("Docker is not running. Start Docker, then retry.", e)),
        };
        if let Some((text, error)) = problem {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(14, 6)).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                ui.add(egui::Label::new(RichText::new(text).size(ui::BODY).color(theme.text)).wrap());
                ui.add(egui::Label::new(RichText::new(error).size(ui::NOTE).color(theme.error)).wrap());
                if ui.button("Retry").clicked() {
                    cmds.push(Command::Docker(Refresh));
                }
            });
            return;
        }
        egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
            ui.add(TextEdit::singleline(&mut self.filter).hint_text("Filter").desired_width(f32::INFINITY).margin(ui::FIELD));
        });
        let rows = self.rows();
        ScrollArea::vertical().id_salt("docker").auto_shrink(false).show(ui, |ui| {
            for (section, title) in ["CONTAINERS", "IMAGES", "VOLUMES", "NETWORKS"].into_iter().enumerate() {
                ui::section(ui, theme, title, &mut self.open[section]);
                if !self.open[section] {
                    continue;
                }
                let mut any = false;
                for row in rows.iter().filter(|r| r.section == section) {
                    self.row(ui, theme, row, cmds);
                    any = true;
                }
                if !any {
                    note(ui, theme, if self.filter.trim().is_empty() { "None." } else { "Nothing matches the filter." });
                }
            }
        });
    }
}

impl Halo {
    pub(crate) fn docker_view(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        self.docker.ui(ui, &theme, &mut self.cmds);
    }

    pub(crate) fn docker_frame(&mut self, ctx: &egui::Context) {
        let wsl = self.active_root().filter(|f| crate::wsl::parse(f).is_some());
        self.docker.frame(ctx, wsl, &mut self.cmds);
    }

    pub(crate) fn docker_exec(&mut self, cmd: Command, ctx: &egui::Context) {
        match cmd {
            Command::Docker(Refresh) => self.docker.refresh(ctx),
            Command::Docker(Prune) => self.docker_exec(Command::DockerOn(Prune, Target::Images), ctx),
            Command::Docker(op) => {
                let items: Vec<_> = self.docker.targets(op).into_iter().map(|(label, kind, t)| (label, kind, Command::DockerOn(op, t))).collect();
                match (items.is_empty(), &self.docker.state) {
                    (false, _) => self.search.pick(op.label().trim_end_matches("..."), items),
                    (true, State::Ready) => ui::notify_info(format!("Nothing in Docker can use {}.", op.short())),
                    (true, _) => {
                        self.docker.refresh(ctx);
                        ui::notify_info("Loading Docker. Run the command again in a moment.");
                    }
                }
            }
            Command::DockerOn(op, target) => match self.docker.plan(op, &target) {
                Some(Plan::Terminal(title, args)) => {
                    let (program, args) = self.docker.command(args);
                    match self.bottom.launch(&title, &program, &args, None, &[], ctx) {
                        Ok(_) => self.session.panel = true,
                        Err(error) => ui::notify_error(error),
                    }
                }
                Some(Plan::Files(name)) => self.cmds.push(Command::RemoteAt(crate::remote::Op::AttachTo, crate::remote::container_node(&name))),
                Some(plan) => self.docker.act(target, plan, ctx),
                None => {}
            },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Rect;

    const PS: &str = r#"{"Command":"\"nginx\"","CreatedAt":"2026-11-01","ID":"a1","Image":"nginx:1.27","Labels":"com.docker.compose.project=web,com.docker.compose.project.config_files=/srv/web/compose.yml,/srv/web/compose.dev.yml,com.docker.compose.service=proxy","Names":"web-proxy-1","Ports":"0.0.0.0:8080->80/tcp, [::]:8080->80/tcp, 0.0.0.0:5353->53/udp","State":"running","Status":"Up 2 hours"}
{"ID":"b2","Image":"postgres:16","Labels":"com.docker.compose.project=web","Names":"web-db-1","Ports":"5432/tcp","State":"exited","Status":"Exited (0) 3 days ago"}
{"ID":"c3","Image":"redis","Labels":"","Names":"cache","Ports":"","State":"paused","Status":"Up 1 hour (Paused)"}
{"ID":"d4","Image":"alpine","Labels":"maintainer=me","Names":"zeta","Ports":"","State":"running","Status":"Up 5 seconds"}
not json"#;
    const IMAGES: &str = r#"{"CreatedSince":"2 weeks ago","ID":"i1","Repository":"nginx","Size":"192MB","Tag":"1.27"}
{"CreatedSince":"3 months ago","ID":"i2","Repository":"<none>","Size":"80MB","Tag":"<none>"}"#;

    fn docker() -> Docker {
        let lists = Lists {
            os: "linux".into(),
            containers: parse_containers(PS),
            images: parse_images(IMAGES),
            volumes: parse_named(r#"{"Driver":"local","Name":"pgdata"}"#),
            networks: parse_named(r#"{"Driver":"bridge","Name":"web_default"}"#),
        };
        Docker { lists, state: State::Ready, bin: "halo-no-such-docker-xyz".into(), ..Default::default() }
    }

    fn s(args: &[&str]) -> Vec<String> {
        strings(args)
    }

    #[test]
    fn parses_ps_images_and_events() {
        let c = parse_containers(PS);
        assert_eq!(c.len(), 4);
        assert_eq!((c[0].id.as_str(), c[0].name.as_str(), c[0].state.as_str(), c[0].ports.clone()), ("a1", "web-proxy-1", "running", vec![8080]));
        assert_eq!(c[0].project.as_deref(), Some("web"));
        assert_eq!(c[0].files, ["/srv/web/compose.yml", "/srv/web/compose.dev.yml"]);
        assert!(c[1].files.is_empty() && c[1].ports.is_empty());
        assert_eq!(c[2].project, None);
        let i = parse_images(IMAGES);
        assert_eq!((i[0].name(), i[1].name(), i[0].size.as_str(), i[0].age.as_str()), ("nginx:1.27".into(), "i2".into(), "192MB", "2 weeks ago"));
        assert!(event_matters(r#"{"status":"die","id":"a1","Type":"container","Action":"die","Actor":{"ID":"a1"},"scope":"local","time":1}"#));
        assert!(event_matters(r#"{"Type":"image","Action":"pull","Actor":{"ID":"nginx"}}"#));
        assert!(!event_matters(r#"{"Type":"container","Action":"exec_start: sh","Actor":{"ID":"a1"}}"#));
        assert!(!event_matters(r#"{"Type":"container","Action":"health_status: healthy"}"#));
        assert!(!event_matters(r#"{"Type":"daemon","Action":"reload"}"#));
        assert!(!event_matters("garbage"));
    }

    #[test]
    fn groups_compose_projects_running_first() {
        let mut d = docker();
        let rows = d.rows();
        let containers: Vec<(usize, &str, Option<bool>)> = rows.iter().filter(|r| r.section == 0).map(|r| (r.depth, r.label.as_str(), r.fold)).collect();
        assert_eq!(containers, [(0, "web", Some(true)), (1, "web-proxy-1", None), (1, "web-db-1", None), (0, "zeta", None), (0, "cache", None)]);
        assert_eq!(rows.iter().find(|r| r.label == "web").unwrap().detail, "1 of 2 running");
        assert_eq!(rows.iter().find(|r| r.label == "web-proxy-1").unwrap().detail, "nginx:1.27  Up 2 hours  8080");
        assert_eq!(rows.iter().filter(|r| r.section > 0).map(|r| r.label.as_str()).collect::<Vec<_>>(), ["nginx:1.27", "i2", "pgdata", "web_default"]);
        d.collapsed.push("web".into());
        assert_eq!(d.rows().iter().filter(|r| r.section == 0).count(), 3);
        d.filter = "POSTGRES".into();
        assert_eq!(d.rows().iter().map(|r| r.label.as_str()).collect::<Vec<_>>(), ["web"]);
    }

    #[test]
    fn builds_exec_arguments_and_quotes_them_for_windows() {
        assert_eq!(shell_args("a1", None, None), s(&["exec", "-it", "a1", "sh", "-c", SHELL]));
        assert_eq!(shell_args("a1", Some("/work space"), Some("vscode")), s(&["exec", "-it", "-w", "/work space", "-u", "vscode", "a1", "sh", "-c", SHELL]));
        assert_eq!(exec_args(false, None, None, "a1", &["sh"]), s(&["exec", "-i", "a1", "sh"]));
        let quoted: Vec<String> = ["plain", "has space", "", "q\"uote", "tail\\", "a b\\"].iter().map(|a| win_quote(a)).collect();
        assert_eq!(quoted, ["plain", "\"has space\"", "\"\"", "\"q\\\"uote\"", "tail\\", "\"a b\\\\\""]);
        assert_eq!(native(s(&["a b"])), if cfg!(windows) { s(&["\"a b\""]) } else { s(&["a b"]) });
    }

    #[test]
    fn builds_argument_vectors_for_actions() {
        let d = docker();
        let c = |id: &str| Target::Container(id.into());
        let refresh = |args: &[&str]| Some(Plan::Run(s(args), Then::Refresh));
        assert_eq!(d.plan(Stop, &c("a1")), refresh(&["stop", "a1"]));
        assert_eq!(d.plan(Start, &c("a1")), None);
        assert_eq!(d.plan(Start, &c("b2")), refresh(&["start", "b2"]));
        assert_eq!(d.plan(Pause, &c("a1")), refresh(&["pause", "a1"]));
        assert_eq!(d.plan(Unpause, &c("c3")), refresh(&["unpause", "c3"]));
        assert_eq!(d.plan(Restart, &c("b2")), refresh(&["restart", "b2"]));
        assert!(matches!(d.plan(Remove, &c("a1")), Some(Plan::Confirm(_, b, a, Then::Refresh)) if b == "Force Remove" && a == s(&["rm", "-f", "a1"])));
        assert!(matches!(d.plan(Remove, &c("b2")), Some(Plan::Confirm(_, b, a, _)) if b == "Remove" && a == s(&["rm", "b2"])));
        assert_eq!(d.plan(Logs, &c("a1")), Some(Plan::Terminal("web-proxy-1".into(), s(&["logs", "-f", "--tail", "500", "a1"]))));
        assert_eq!(d.plan(Shell, &c("a1")), Some(Plan::Terminal("web-proxy-1 (shell)".into(), s(&["exec", "-it", "a1", "sh", "-c", SHELL]))));
        assert_eq!(d.plan(Shell, &c("b2")), None);
        assert_eq!(d.plan(Inspect, &c("a1")), Some(Plan::Run(s(&["container", "inspect", "a1"]), Then::Inspect("web-proxy-1".into()))));
        assert_eq!(d.plan(Browse, &c("a1")), Some(Plan::Browse("http://localhost:8080".into())));
        assert_eq!(d.plan(Browse, &c("b2")), None);
        assert_eq!(d.plan(Files, &c("a1")), Some(Plan::Files("web-proxy-1".into())));
        assert_eq!(d.plan(Files, &c("b2")), None);
        assert_eq!(d.plan(CopyName, &c("a1")), Some(Plan::Copy("web-proxy-1".into())));
        assert_eq!(d.plan(Stop, &c("missing")), None);
        let web = Target::Project("web".into());
        let compose = s(&["compose", "-p", "web", "-f", "/srv/web/compose.yml", "-f", "/srv/web/compose.dev.yml"]);
        assert_eq!(d.plan(Up, &web), Some(Plan::Run([compose.clone(), s(&["up", "-d"])].concat(), Then::Refresh)));
        assert!(matches!(d.plan(Down, &web), Some(Plan::Confirm(_, _, a, _)) if a == [compose.clone(), s(&["down"])].concat()));
        assert_eq!(d.plan(Logs, &web), Some(Plan::Terminal("web".into(), [compose, s(&["logs", "-f", "--tail", "500"])].concat())));
        assert_eq!(d.plan(Up, &Target::Project("other".into())), None);
        let img = |id: &str| Target::Image(id.into());
        assert_eq!(d.plan(Run, &img("i1")), Some(Plan::Terminal("nginx:1.27".into(), s(&["run", "--rm", "-it", "nginx:1.27"]))));
        assert_eq!(d.plan(Pull, &img("i1")), refresh(&["pull", "nginx:1.27"]));
        assert_eq!(d.plan(Pull, &img("i2")), None);
        assert!(matches!(d.plan(Remove, &img("i2")), Some(Plan::Confirm(_, _, a, _)) if a == s(&["image", "rm", "i2"])));
        assert!(matches!(d.plan(Remove, &Target::Volume("pgdata".into())), Some(Plan::Confirm(_, _, a, _)) if a == s(&["volume", "rm", "pgdata"])));
        assert_eq!(d.plan(Inspect, &Target::Network("web_default".into())), Some(Plan::Run(s(&["network", "inspect", "web_default"]), Then::Inspect("web_default".into()))));
        assert!(matches!(d.plan(Prune, &Target::Images), Some(Plan::Confirm(_, _, a, Then::Prune)) if a == s(&["image", "prune", "-f"])));
        let mut win = docker();
        win.lists.os = "windows".into();
        assert_eq!(win.plan(Shell, &c("a1")), Some(Plan::Terminal("web-proxy-1 (shell)".into(), s(&["exec", "-it", "a1", "cmd"]))));
        assert_eq!(d.targets(Up).iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["web"]);
        assert_eq!(d.targets(Unpause).iter().map(|t| t.2.clone()).collect::<Vec<_>>(), [c("c3")]);
        assert_eq!(d.ops(&c("a1")), [Stop, Restart, Pause, Remove, Logs, Shell, Inspect, Browse, CopyId, CopyName, Files]);
    }

    #[test]
    fn missing_docker_and_daemon_down_show_retry() {
        let ctx = egui::Context::default();
        let mut d = Docker { bin: "halo-no-such-docker-xyz".into(), ..Default::default() };
        let mut cmds = vec![];
        d.refresh(&ctx);
        let start = std::time::Instant::now();
        while d.loading && start.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(10));
            while let Ok(msg) = d.rx.try_recv() {
                d.receive(msg, &ctx, &mut cmds);
            }
        }
        assert!(matches!(&d.state, State::Missing(e) if e.contains("halo-no-such-docker-xyz")), "{:?}", d.state);
        d.receive(Msg::Listed(false, Err(Fail::Failed("Cannot connect to the Docker daemon".into()))), &ctx, &mut cmds);
        assert_eq!(d.state, State::Down("Cannot connect to the Docker daemon".into()));
        let frame = |d: &mut Docker, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 400.0))), events, focused: true, ..Default::default() };
            let mut cmds = vec![];
            let mut out = ctx.run_ui(input, |ui| d.ui(ui, &Theme::dark(), &mut cmds));
            out.textures_delta.clear();
            cmds
        };
        frame(&mut d, vec![]);
        let click = |d: &mut Docker, y: f32| {
            let button = |pressed| egui::Event::PointerButton { pos: pos2(40.0, y), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(d, vec![egui::Event::PointerMoved(pos2(40.0, y))]);
            frame(d, vec![button(true)]);
            frame(d, vec![button(false)])
        };
        let retry = (60..300).step_by(4).map(|y| click(&mut d, y as f32)).find(|c| !c.is_empty());
        assert_eq!(retry, Some(vec![Command::Docker(Refresh)]));
    }

    #[test]
    fn view_paints_fixture_rows_and_selects_them() {
        let ctx = egui::Context::default();
        let mut d = docker();
        d.busy.push(Target::Container("d4".into()));
        let frame = |d: &mut Docker, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 600.0))), events, focused: true, ..Default::default() };
            let mut cmds = vec![];
            let mut out = ctx.run_ui(input, |ui| d.ui(ui, &Theme::dark(), &mut cmds));
            out.textures_delta.clear();
            (cmds, out.shapes)
        };
        let (_, shapes) = frame(&mut d, vec![]);
        let text = format!("{shapes:?}");
        for label in ["CONTAINERS", "web-proxy-1", "web-db-1", "cache", "nginx:1.27", "IMAGES", "VOLUMES"] {
            assert!(text.contains(label), "{label} was not painted");
        }
        assert!(!text.contains("pgdata"));
        let click = |d: &mut Docker, y: f32| {
            let button = |pressed| egui::Event::PointerButton { pos: pos2(60.0, y), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(d, vec![egui::Event::PointerMoved(pos2(60.0, y))]);
            frame(d, vec![button(true)]);
            frame(d, vec![button(false)]);
        };
        for y in (90..300).step_by(4) {
            click(&mut d, y as f32);
            if matches!(d.selected, Some(Target::Container(_))) {
                break;
            }
        }
        assert!(matches!(d.selected, Some(Target::Container(_))), "{:?}", d.selected);
        let (cmds, _) = frame(&mut d, vec![egui::Event::Key { key: Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        let Some(Target::Container(id)) = d.selected.clone() else { unreachable!() };
        assert_eq!(cmds, [Command::DockerOn(Remove, Target::Container(id))]);
    }
}
