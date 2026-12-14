use crate::app::Halo;
use crate::command::Command;
use crate::docker;
use crate::remote::proto;
use crate::settings::ShellProfile;
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::{self, RichText, ScrollArea, Ui};
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const POLL: Duration = Duration::from_millis(300);
const LABEL: &str = "halo.devcontainer";
const IGNORED: [&str; 5] = ["$schema", "customizations", "hostRequirements", "portsAttributes", "otherPortsAttributes"];
const WIDE: [&str; 13] = ["--privileged", "--publish", "--publish-all", "--network", "--net", "--cap-add", "--device", "--pid", "--ipc", "--userns", "--security-opt", "--volume", "--mount"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Reopen,
    ReopenLocal,
    Rebuild,
}

impl Op {
    pub const PALETTE: [Op; 3] = [Op::Reopen, Op::ReopenLocal, Op::Rebuild];

    pub fn label(self) -> &'static str {
        match self {
            Op::Reopen => "Dev Containers: Reopen Folder in Container",
            Op::ReopenLocal => "Dev Containers: Reopen Folder Locally",
            Op::Rebuild => "Dev Containers: Rebuild Container",
        }
    }

    pub fn id(self) -> String {
        let name = format!("{self:?}");
        name[..1].to_lowercase() + &name[1..]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Post {
    Shell(String),
    Argv(Vec<String>),
}

#[derive(Debug, Default, PartialEq)]
pub struct Config {
    pub name: Option<String>,
    pub image: Option<String>,
    pub dockerfile: Option<String>,
    pub context: Option<String>,
    pub build_args: Vec<(String, String)>,
    pub workspace_folder: Option<String>,
    pub workspace_mount: Option<String>,
    pub mounts: Vec<String>,
    pub ports: Vec<u16>,
    pub env: Vec<(String, String)>,
    pub user: Option<String>,
    pub run_args: Vec<String>,
    pub post: Option<Post>,
    pub keep_command: bool,
    pub unsupported: Vec<String>,
}

fn text(key: &str, value: &Value) -> Result<String, String> {
    match value.as_str() {
        Some(text) if !text.contains('\0') => Ok(text.to_owned()),
        _ => Err(format!("{key} must be text.")),
    }
}

fn texts(key: &str, value: &Value) -> Result<Vec<String>, String> {
    let list = value.as_array().ok_or_else(|| format!("{key} must be a list of text values."))?;
    list.iter().map(|item| text(key, item)).collect()
}

fn name_ok(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn table(key: &str, value: &Value) -> Result<Vec<(String, String)>, String> {
    let object = value.as_object().ok_or_else(|| format!("{key} must be an object of text values."))?;
    let mut out = vec![];
    for (name, item) in object {
        if !name_ok(name) {
            return Err(format!("{key} has the name {name:?}, which is not a valid variable name."));
        }
        out.push((name.clone(), text(key, item)?));
    }
    Ok(out)
}

fn image_ok(image: &str) -> bool {
    image.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && image.len() <= 255 && image.chars().all(|c| c.is_ascii_alphanumeric() || "._/:@-".contains(c))
}

fn user_ok(user: &str) -> bool {
    user.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') && user.len() <= 64 && user.chars().all(|c| c.is_ascii_alphanumeric() || "_.-:".contains(c))
}

fn skip(c: &mut Config, what: String) {
    c.unsupported.push(format!("{what} is not supported and was ignored."));
}

pub fn parse(source: &str) -> Result<Config, String> {
    let doc = crate::jsonc::parse(source).map_err(|e| format!("devcontainer.json is not valid JSON: {e}"))?;
    let object = doc.as_object().ok_or("devcontainer.json must hold one object.")?;
    let mut c = Config::default();
    let (mut legacy_file, mut legacy_context) = (None, None);
    for (key, value) in object {
        match key.as_str() {
            "name" => c.name = Some(text(key, value)?),
            "image" => {
                let image = text(key, value)?;
                if !image_ok(&image) {
                    return Err(format!("image {image:?} is not a usable image name."));
                }
                c.image = Some(image);
            }
            "dockerFile" => legacy_file = Some(text(key, value)?),
            "context" => legacy_context = Some(text(key, value)?),
            "build" => {
                let build = value.as_object().ok_or("build must be an object.")?;
                for (name, item) in build {
                    match name.as_str() {
                        "dockerfile" => c.dockerfile = Some(text("build.dockerfile", item)?),
                        "context" => c.context = Some(text("build.context", item)?),
                        "args" => c.build_args = table("build.args", item)?,
                        other => skip(&mut c, format!("build.{other}")),
                    }
                }
            }
            "workspaceFolder" => c.workspace_folder = Some(text(key, value)?),
            "workspaceMount" => c.workspace_mount = Some(text(key, value)?),
            "mounts" => {
                for item in value.as_array().ok_or("mounts must be a list.")? {
                    match item.as_str() {
                        Some(mount) if !mount.contains('\0') => c.mounts.push(mount.to_owned()),
                        _ => skip(&mut c, "A mounts entry that is not a string".into()),
                    }
                }
            }
            "forwardPorts" => {
                for item in value.as_array().ok_or("forwardPorts must be a list.")? {
                    match item.as_u64().and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0) {
                        Some(port) => c.ports.push(port),
                        None => skip(&mut c, format!("The forwardPorts entry {item}")),
                    }
                }
            }
            "containerEnv" => c.env = table(key, value)?,
            "remoteUser" => {
                let user = text(key, value)?;
                if !user_ok(&user) {
                    return Err(format!("remoteUser {user:?} is not a usable user name."));
                }
                c.user = Some(user);
            }
            "runArgs" => c.run_args = texts(key, value)?,
            "postCreateCommand" => match value {
                Value::String(_) => c.post = Some(Post::Shell(text(key, value)?)),
                Value::Array(_) => c.post = Some(Post::Argv(texts(key, value)?)).filter(|p| *p != Post::Argv(vec![])),
                _ => skip(&mut c, "postCreateCommand in object form".into()),
            },
            "overrideCommand" => c.keep_command = value.as_bool() == Some(false),
            other if IGNORED.contains(&other) => {}
            other => skip(&mut c, other.to_owned()),
        }
    }
    c.dockerfile = c.dockerfile.take().or(legacy_file);
    c.context = c.context.take().or(legacy_context);
    if c.image.is_none() && c.dockerfile.is_none() {
        let ignored = if c.unsupported.is_empty() { String::new() } else { format!(" Ignored: {}", c.unsupported.join(" ")) };
        return Err(format!("devcontainer.json needs an image or a build.dockerfile. Halo does not support Compose-based dev containers.{ignored}"));
    }
    Ok(c)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub folder: PathBuf,
    pub file: PathBuf,
    pub title: String,
    pub container: String,
    pub id: String,
    pub workspace: String,
    pub user: Option<String>,
    pub build: Option<Vec<String>>,
    pub run: Vec<String>,
    pub post: Option<Vec<String>>,
    pub notes: Vec<String>,
}

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, b| (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn host(path: &Path) -> String {
    crate::wsl::shell_path(path)
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

fn slug(name: &str) -> String {
    let mapped: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let cut: String = mapped.trim_matches('-').chars().take(24).collect();
    match cut.trim_end_matches('-') {
        "" => "workspace".to_owned(),
        cut => cut.to_owned(),
    }
}

fn safe(name: &str) -> String {
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).collect();
    if safe.is_empty() || safe.chars().all(|c| c == '.') { "workspace".to_owned() } else { safe }
}

fn posix_ok(path: &str) -> bool {
    path.starts_with('/') && !path.contains([',', '"']) && !path.chars().any(char::is_control)
}

fn expand(text: &str, vars: &[(&str, &str)], left: &mut Vec<String>) -> String {
    let mut out = text.to_owned();
    for (name, value) in vars {
        out = out.replace(name, value);
    }
    if let Some(at) = out.find("${") {
        let token: String = out[at..].chars().take_while(|c| *c != '}').chain(['}']).collect();
        if !left.contains(&token) {
            left.push(token);
        }
    }
    out
}

fn within(base: &Path, relative: &str, folder: &Path, what: &str) -> Result<PathBuf, String> {
    let mut out = PathBuf::new();
    for part in base.join(relative).components() {
        match part {
            Component::ParentDir if !out.pop() => return Err(format!("{what} {relative:?} leaves the folder, so Halo will not use it.")),
            Component::ParentDir | Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    match out.starts_with(folder) {
        true => Ok(out),
        false => Err(format!("{what} {relative:?} is outside {}, so Halo will not use it.", folder.display())),
    }
}

fn wide(args: &[String]) -> Vec<String> {
    let flagged = |a: &&String| {
        let long = WIDE.iter().any(|f| a.as_str() == *f || a.strip_prefix(f).is_some_and(|rest| rest.starts_with('=')));
        long || ["-p", "-P", "-v"].iter().any(|f| a.starts_with(f))
    };
    args.iter().filter(flagged).cloned().collect()
}

fn word(arg: &str) -> String {
    match !arg.is_empty() && arg.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c)) {
        true => arg.to_owned(),
        false => format!("'{}'", arg.replace('\'', "'\\''")),
    }
}

fn show(args: &[String]) -> String {
    format!("docker {}", args.iter().map(|a| word(a)).collect::<Vec<_>>().join(" "))
}

pub fn plan(folder: &Path, file: &Path, source: &str, trusted: bool) -> Result<Plan, String> {
    if !trusted {
        return Err(format!("{} is not trusted, so Halo will not run its dev container configuration. Trust the folder first with Workspaces: Manage Workspace Trust.", folder.display()));
    }
    let config = parse(source)?;
    let dir = file.parent().unwrap_or(folder);
    let local = host(folder);
    if local.contains([',', '"']) || local.chars().any(char::is_control) {
        return Err(format!("The folder path {local:?} has a comma, a quote or a control character, which docker --mount cannot take. Rename the folder."));
    }
    let id = format!("{:016x}", fnv(&if cfg!(windows) { local.to_lowercase() } else { local.clone() }));
    let short = id[..8].to_owned();
    let folder_name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let slug = slug(&folder_name);
    let container = format!("halo-{slug}-{short}");
    let mut left = vec![];
    let local_vars = [("${localWorkspaceFolderBasename}", folder_name.as_str()), ("${localWorkspaceFolder}", local.as_str())];
    let workspace = match &config.workspace_folder {
        Some(w) => expand(w, &local_vars, &mut left),
        None => format!("/workspaces/{}", safe(&folder_name)),
    };
    if !posix_ok(&workspace) {
        return Err(format!("workspaceFolder {workspace:?} must be an absolute path such as /workspaces/app, without commas, quotes or control characters."));
    }
    let workspace_name = workspace.trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned();
    let vars = [local_vars[0], local_vars[1], ("${containerWorkspaceFolderBasename}", workspace_name.as_str()), ("${containerWorkspaceFolder}", workspace.as_str())];
    let mut notes = config.unsupported.clone();
    let tag = format!("halo-devcontainer-{slug}-{short}");
    let (image, build) = match &config.dockerfile {
        Some(dockerfile) => {
            let dockerfile = within(dir, dockerfile, folder, "build.dockerfile")?;
            let context = within(dir, config.context.as_deref().unwrap_or("."), folder, "build.context")?;
            let mut args = strings(&["build", "-t", tag.as_str(), "-f", host(&dockerfile).as_str()]);
            for (name, value) in &config.build_args {
                args.extend(["--build-arg".to_owned(), format!("{name}={}", expand(value, &vars, &mut left))]);
            }
            args.push(host(&context));
            if config.image.is_some() {
                notes.push("image is ignored because build.dockerfile is set.".into());
            }
            (tag.clone(), Some(args))
        }
        None => (config.image.clone().ok_or("devcontainer.json needs an image or a build.dockerfile.")?, None),
    };
    let mount = match &config.workspace_mount {
        Some(mount) => expand(mount, &vars, &mut left),
        None => format!("type=bind,source={local},target={workspace}"),
    };
    let mut mounts = vec![mount];
    mounts.extend(config.mounts.iter().map(|m| expand(m, &vars, &mut left)));
    if mounts.iter().any(|m| m.chars().any(char::is_control)) {
        return Err("A mount has a control character, so Halo will not use it.".into());
    }
    let label = format!("{LABEL}={id}");
    let folder_label = format!("{LABEL}.folder={local}");
    let mut run = strings(&["run", "-d", "--name", container.as_str(), "--label", label.as_str(), "--label", folder_label.as_str()]);
    run.extend(mounts.into_iter().flat_map(|m| ["--mount".to_owned(), m]));
    run.extend(config.ports.iter().flat_map(|p| ["-p".to_owned(), format!("127.0.0.1:{p}:{p}")]));
    for (name, value) in &config.env {
        run.extend(["-e".to_owned(), format!("{name}={}", expand(value, &vars, &mut left))]);
    }
    let run_args: Vec<String> = config.run_args.iter().map(|a| expand(a, &vars, &mut left)).collect();
    let flagged = wide(&run_args);
    if !flagged.is_empty() {
        notes.push(format!("runArgs passes {} to docker run, which can widen what the container reaches on this computer.", flagged.join(" ")));
    }
    run.extend(run_args);
    match config.keep_command {
        true => run.push(image),
        false => run.extend([String::from("--entrypoint"), "sh".into(), image, "-c".into(), "while sleep 1000; do :; done".into()]),
    }
    let post = config.post.as_ref().map(|post| {
        let argv: Vec<String> = match post {
            Post::Shell(command) => vec!["sh".into(), "-c".into(), expand(command, &vars, &mut left)],
            Post::Argv(argv) => argv.iter().map(|a| expand(a, &vars, &mut left)).collect(),
        };
        let tail: Vec<&str> = argv.iter().map(String::as_str).collect();
        docker::exec_args(false, Some(workspace.as_str()), config.user.as_deref(), &container, &tail)
    });
    notes.extend(left.into_iter().map(|token| format!("{token} is not expanded by Halo and is passed as written.")));
    let title = config.name.clone().unwrap_or(folder_name);
    Ok(Plan { folder: folder.to_owned(), file: file.to_owned(), title, container, id, workspace, user: config.user, build, run, post, notes })
}

impl Plan {
    pub fn lines(&self) -> Vec<String> {
        let mut out: Vec<String> = self.build.iter().map(|b| show(b)).collect();
        out.push(show(&self.run));
        out.extend(self.post.iter().map(|p| format!("{}   (once, after the first start)", show(p))));
        out
    }

    pub fn digest(&self) -> String {
        format!("{:016x}", fnv(&self.lines().join("\n")))
    }
}

pub fn config_path(folder: &Path) -> Option<PathBuf> {
    [folder.join(".devcontainer").join("devcontainer.json"), folder.join(".devcontainer.json")].into_iter().find(|p| p.is_file())
}

fn store() -> PathBuf {
    crate::settings::dir().join("devcontainers.json")
}

fn folder_key(folder: &Path) -> String {
    let key = folder.to_string_lossy().replace('\\', "/");
    if cfg!(windows) { key.to_lowercase() } else { key }
}

fn read_store(path: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn confirmed(path: &Path, folder: &Path, digest: &str) -> bool {
    read_store(path).get(&folder_key(folder)).is_some_and(|d| d == digest)
}

pub fn remember(path: &Path, folder: &Path, digest: &str) {
    let mut all = read_store(path);
    all.insert(folder_key(folder), digest.to_owned());
    crate::settings::write(path, &all);
}

pub fn parse_found(text: &str) -> Option<(String, bool)> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let (name, state) = line.split_once(' ')?;
    proto::container_name(name).ok().map(|name| (name.to_owned(), state.trim() == "running"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Inside {
    pub title: String,
    pub container: String,
    pub program: String,
    pub head: Vec<String>,
    pub user: Option<String>,
    pub local: PathBuf,
    pub workspace: String,
}

impl Inside {
    pub fn dir(&self, cwd: Option<&Path>) -> String {
        let rest: Vec<String> = cwd
            .and_then(|c| c.strip_prefix(&self.local).ok())
            .map(|r| r.components().filter_map(|c| if let Component::Normal(n) = c { n.to_str().map(str::to_owned) } else { None }).collect())
            .unwrap_or_default();
        match rest.is_empty() {
            true => self.workspace.clone(),
            false => format!("{}/{}", self.workspace.trim_end_matches('/'), rest.join("/")),
        }
    }

    pub fn profile(&self, cwd: Option<&Path>) -> ShellProfile {
        let mut args = self.head.clone();
        args.extend(docker::shell_args(&self.container, Some(&self.dir(cwd)), self.user.as_deref()));
        ShellProfile { name: format!("{} (container)", self.title), program: self.program.clone(), args: docker::native(args) }
    }
}

struct Step {
    label: String,
    args: Vec<String>,
}

struct Job {
    plan: Plan,
    rebuild: bool,
    finding: bool,
    container: String,
    queue: VecDeque<Step>,
    current: Option<(u64, String)>,
}

pub struct Active {
    pub inside: Inside,
}

type Found = Result<Option<(String, bool)>, String>;

pub struct Dev {
    pub active: Option<Active>,
    job: Option<Job>,
    confirm: Option<(Plan, bool)>,
    tx: Sender<Found>,
    rx: Receiver<Found>,
}

impl Default for Dev {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { active: None, job: None, confirm: None, tx, rx }
    }
}

impl Halo {
    pub(crate) fn devcontainer_exec(&mut self, cmd: Command, ctx: &egui::Context) {
        let Command::DevContainer(op) = cmd else { return };
        match op {
            Op::Reopen | Op::Rebuild => self.dev_prepare(op == Op::Rebuild, ctx),
            Op::ReopenLocal => match self.dev.active.take() {
                Some(active) => {
                    self.bottom.inside = None;
                    self.dev.job = None;
                    ui::notify_info(format!("New terminals open on this computer again. The container {} keeps running; stop it from the Docker view.", active.inside.container));
                }
                None => ui::notify_info("This folder is not open in a container."),
            },
        }
    }

    fn dev_prepare(&mut self, rebuild: bool, ctx: &egui::Context) {
        let Some(folder) = self.active_root() else { return ui::notify("Open a folder first.") };
        if self.dev.job.is_some() || self.dev.confirm.is_some() {
            return ui::notify_info("A dev container is already being set up.");
        }
        if !rebuild && self.dev.active.as_ref().is_some_and(|a| a.inside.local == folder) {
            return ui::notify_info("This folder is already open in its container. Use Dev Containers: Rebuild Container to recreate it.");
        }
        let Some(file) = config_path(&folder) else {
            return ui::notify_error(format!("{} has no .devcontainer/devcontainer.json or .devcontainer.json.", folder.display()));
        };
        let source = match std::fs::metadata(&file).map(|m| m.len()) {
            Ok(len) if len <= 1 << 20 => std::fs::read_to_string(&file).map_err(|e| e.to_string()),
            Ok(_) => Err("the file is larger than 1 MB".to_owned()),
            Err(e) => Err(e.to_string()),
        };
        let source = match source {
            Ok(source) => source,
            Err(error) => return ui::notify_error(format!("Could not read {}: {error}", file.display())),
        };
        let plan = match plan(&folder, &file, &source, crate::trust::trusted(&folder)) {
            Ok(plan) => plan,
            Err(error) => return ui::notify_error(error),
        };
        match confirmed(&store(), &folder, &plan.digest()) {
            true => self.dev_begin(plan, rebuild, ctx),
            false => {
                self.dev.confirm = Some((plan, rebuild));
                ctx.request_repaint();
            }
        }
    }

    fn dev_begin(&mut self, plan: Plan, rebuild: bool, ctx: &egui::Context) {
        let filter = format!("label={LABEL}={}", plan.id);
        let (program, args) = self.docker.command(strings(&["ps", "-a", "--filter", filter.as_str(), "--format", "{{.Names}} {{.State}}"]));
        let (tx, ctx) = (self.dev.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found = docker::exec(&program, &args)
                .map(|out| parse_found(&out))
                .map_err(|(docker::Fail::Missing(e) | docker::Fail::Failed(e))| format!("Could not ask Docker for the existing container: {e}"));
            let _ = tx.send(found);
            ctx.request_repaint();
        });
        let container = plan.container.clone();
        self.dev.job = Some(Job { plan, rebuild, finding: true, container, queue: VecDeque::new(), current: None });
    }

    fn dev_found(&mut self, found: Found, ctx: &egui::Context) {
        let Some(mut job) = self.dev.job.take() else { return };
        if !job.finding {
            self.dev.job = Some(job);
            return;
        }
        let found = match found {
            Ok(found) => found,
            Err(error) => return ui::notify_error(error),
        };
        let step = |label: &str, args: Vec<String>| Step { label: format!("Dev Container: {label}"), args };
        match (&found, job.rebuild) {
            (Some((name, true)), false) => {
                let name = name.clone();
                return self.dev_activate(&job.plan, &name);
            }
            (Some((name, false)), false) => {
                job.container = name.clone();
                job.queue.push_back(step("start", strings(&["start", name.as_str()])));
            }
            _ => {
                if let Some((name, _)) = &found {
                    job.queue.push_back(step("remove", strings(&["rm", "-f", name.as_str()])));
                }
                job.queue.extend(job.plan.build.clone().map(|b| step("build", b)));
                job.queue.push_back(step("run", job.plan.run.clone()));
                job.queue.extend(job.plan.post.clone().map(|p| step("postCreateCommand", p)));
            }
        }
        job.finding = false;
        self.dev.job = Some(job);
        self.session.panel = true;
        self.dev_step(ctx);
    }

    fn dev_activate(&mut self, plan: &Plan, container: &str) {
        let (program, head) = self.docker.command(vec![]);
        let inside = Inside { title: plan.title.clone(), container: container.to_owned(), program, head, user: plan.user.clone(), local: plan.folder.clone(), workspace: plan.workspace.clone() };
        self.bottom.inside = Some(inside.clone());
        self.dev.active = Some(Active { inside });
        ui::notify_info(format!("{} is open in the container {container}. New terminals start inside it; files are edited here through the bind mount at {}.", plan.title, plan.workspace));
        if !plan.notes.is_empty() {
            ui::notify_warning(format!("Not applied: {}", plan.notes.join(" ")));
        }
    }

    fn dev_step(&mut self, ctx: &egui::Context) {
        let Some(mut job) = self.dev.job.take() else { return };
        if job.finding {
            self.dev.job = Some(job);
            return;
        }
        if let Some((id, label)) = job.current.clone() {
            match self.bottom.task_pane(id).map(|p| p.exit_code()) {
                None => return ui::notify_error(format!("{label} was closed before it finished, so the dev container was not opened.")),
                Some(None) => {
                    ctx.request_repaint_after(POLL);
                    self.dev.job = Some(job);
                    return;
                }
                Some(Some(code)) => {
                    self.bottom.finish_task(id, &label, Some(code));
                    if code != 0 {
                        return ui::notify_error(format!("{label} failed with exit code {code}. Its output is in the Terminal panel."));
                    }
                    job.current = None;
                }
            }
        }
        let Some(step) = job.queue.pop_front() else {
            let name = job.container.clone();
            return self.dev_activate(&job.plan, &name);
        };
        let (program, args) = self.docker.command(step.args);
        let args = docker::native(args);
        let cwd = Some(job.plan.folder.as_path()).filter(|f| crate::wsl::parse(f).is_none());
        match self.bottom.run_task(&step.label, (program.as_str(), args.as_slice()), &BTreeMap::new(), cwd, true, ctx) {
            Ok(id) => {
                job.current = Some((id, step.label));
                self.session.panel = true;
                ctx.request_repaint_after(POLL);
                self.dev.job = Some(job);
            }
            Err(error) => ui::notify_error(error),
        }
    }

    pub(crate) fn devcontainer_frame(&mut self, ctx: &egui::Context) {
        while let Ok(found) = self.dev.rx.try_recv() {
            self.dev_found(found, ctx);
        }
        self.dev_step(ctx);
        if self.dev.active.as_ref().is_some_and(|a| !self.session.workspace.roots().contains(&a.inside.local)) {
            self.dev.active = None;
            self.bottom.inside = None;
        }
        if self.dev.confirm.is_some()
            && let Some(accepted) = self.dev_confirm_ui(ctx)
            && let Some((plan, rebuild)) = self.dev.confirm.take()
            && accepted
        {
            remember(&store(), &plan.folder, &plan.digest());
            self.dev_begin(plan, rebuild, ctx);
        }
    }

    fn dev_confirm_ui(&mut self, ctx: &egui::Context) -> Option<bool> {
        let theme = self.theme.clone();
        let (plan, rebuild) = self.dev.confirm.as_ref()?;
        let mut choice = None;
        let modal = ui::modal(ctx, "devcontainer_confirm", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(560.0);
            ui.heading(if *rebuild { "Rebuild the dev container?" } else { "Reopen in a dev container?" });
            ui.add(egui::Label::new(format!("Halo will run these commands, taken from {}. They run with your Docker access, and {} is mounted into the container.", plan.file.display(), plan.folder.display())).wrap());
            ui.add_space(6.0);
            ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                for line in plan.lines() {
                    ui.add(egui::Label::new(RichText::new(line).monospace().size(ui::NOTE)).wrap());
                }
                for note in &plan.notes {
                    ui.add(egui::Label::new(RichText::new(note).size(ui::NOTE).color(theme.warning)).wrap());
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if keys.primary(ui, if *rebuild { "Rebuild" } else { "Build and Run" }, true) {
                    choice = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(false);
                }
            });
        });
        choice.or(modal.should_close().then_some(false))
    }

    pub(crate) fn devcontainer_status(&mut self, ui: &mut Ui, theme: &Theme) {
        if let Some(job) = &self.dev.job {
            let what = job.current.as_ref().map_or("starting", |c| c.1.trim_start_matches("Dev Container: "));
            let label = format!("{} Dev Container: {what}...", icons::CUBE);
            crate::statusbar::item(ui, theme, &label, true, "The dev container is being built or started. Progress is in the Terminal panel.");
            return;
        }
        let Some(active) = &self.dev.active else { return };
        let label = format!("{} Dev Container: {}", icons::CUBE, active.inside.title);
        let tip = format!("This folder is open in the container {}. Click for actions.", active.inside.container);
        let resp = crate::statusbar::item(ui, theme, &label, true, &tip);
        egui::Popup::menu(&resp).show(|ui| {
            ui::menu_pad(ui);
            for op in [Op::ReopenLocal, Op::Rebuild] {
                if ui.button(op.label().trim_start_matches("Dev Containers: ")).clicked() {
                    self.cmds.push(Command::DevContainer(op));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (PathBuf, PathBuf) {
        let folder = std::env::temp_dir().join("halo dev test").join("my app");
        let file = folder.join(".devcontainer").join("devcontainer.json");
        (folder, file)
    }

    const FULL: &str = r#"{
        // comment
        "name": "App",
        "build": { "dockerfile": "Dockerfile", "context": "..", "args": { "NODE": "20" }, },
        "workspaceFolder": "/work/app",
        "mounts": ["type=volume,source=cache,target=/cache"],
        "forwardPorts": [3000, "db:5432", 0],
        "containerEnv": { "MODE": "dev" },
        "remoteUser": "vscode",
        "runArgs": ["--cap-add=SYS_PTRACE", "--name=x"],
        "postCreateCommand": "npm install && echo \"done\"",
        "features": { "ghcr.io/devcontainers/features/node:1": {} },
        "customizations": { "vscode": {} },
        "initializeCommand": "echo hi",
    }"#;

    fn sorted(mut list: Vec<String>) -> Vec<String> {
        list.sort();
        list
    }

    #[test]
    fn parses_comments_both_dockerfile_spellings_and_reports_unsupported_keys() {
        let c = parse(FULL).unwrap();
        assert_eq!((c.name.as_deref(), c.dockerfile.as_deref(), c.context.as_deref()), (Some("App"), Some("Dockerfile"), Some("..")));
        assert_eq!((c.build_args.clone(), c.ports.clone(), c.user.as_deref()), (vec![("NODE".into(), "20".into())], vec![3000], Some("vscode")));
        assert_eq!(c.post, Some(Post::Shell("npm install && echo \"done\"".into())));
        assert_eq!(
            sorted(c.unsupported),
            [
                "The forwardPorts entry \"db:5432\" is not supported and was ignored.",
                "The forwardPorts entry 0 is not supported and was ignored.",
                "features is not supported and was ignored.",
                "initializeCommand is not supported and was ignored."
            ]
        );
        let legacy = parse(r#"{ "dockerFile": "Dockerfile.dev", "context": "src", "postCreateCommand": ["make", "setup"], "overrideCommand": false, "dockerComposeFile": "x.yml" }"#).unwrap();
        assert_eq!((legacy.dockerfile.as_deref(), legacy.context.as_deref(), legacy.keep_command), (Some("Dockerfile.dev"), Some("src"), true));
        assert_eq!(legacy.post, Some(Post::Argv(vec!["make".into(), "setup".into()])));
        assert_eq!(legacy.unsupported, ["dockerComposeFile is not supported and was ignored."]);
        let nested = parse(r#"{ "image": "alpine", "build": { "dockerfile": "A", "dockerFile": "B", "target": "dev" }, "mounts": [{"source": "a"}] }"#).unwrap();
        assert_eq!(nested.dockerfile.as_deref(), Some("A"));
        assert_eq!(
            sorted(nested.unsupported),
            ["A mounts entry that is not a string is not supported and was ignored.", "build.dockerFile is not supported and was ignored.", "build.target is not supported and was ignored."]
        );
    }

    #[test]
    fn rejects_unusable_configuration() {
        for bad in [
            "{ not json",
            "[]",
            "{}",
            r#"{ "dockerComposeFile": "x.yml", "service": "app" }"#,
            r#"{ "image": "-v /:/host" }"#,
            r#"{ "image": "a b" }"#,
            r#"{ "image": 3 }"#,
            r#"{ "image": "alpine", "remoteUser": "a b" }"#,
            r#"{ "image": "alpine", "containerEnv": { "A-B": "x" } }"#,
            r#"{ "image": "alpine", "runArgs": "--rm" }"#,
            r#"{ "image": "alpine", "mounts": "x" }"#,
            r#"{ "image": "alpine", "build": 1 }"#,
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse(r#"{ "dockerComposeFile": "x.yml" }"#).unwrap_err().contains("Compose"));
    }

    #[test]
    fn builds_docker_build_run_and_exec_arguments_for_a_path_with_spaces() {
        let (folder, file) = sample();
        let plan = plan(&folder, &file, FULL, true).unwrap();
        let local = host(&folder);
        let (id, short) = (plan.id.clone(), plan.id[..8].to_owned());
        let name = format!("halo-my-app-{short}");
        let tag = format!("halo-devcontainer-my-app-{short}");
        assert_eq!(plan.container, name);
        let dockerfile = host(&folder.join(".devcontainer").join("Dockerfile"));
        assert_eq!(plan.build, Some(strings(&["build", "-t", &tag, "-f", &dockerfile, "--build-arg", "NODE=20", &local])));
        let expected = strings(&[
            "run", "-d", "--name", &name, "--label", &format!("halo.devcontainer={id}"), "--label", &format!("halo.devcontainer.folder={local}"),
            "--mount", &format!("type=bind,source={local},target=/work/app"), "--mount", "type=volume,source=cache,target=/cache",
            "-p", "127.0.0.1:3000:3000", "-e", "MODE=dev", "--cap-add=SYS_PTRACE", "--name=x",
            "--entrypoint", "sh", &tag, "-c", "while sleep 1000; do :; done",
        ]);
        assert_eq!(plan.run, expected);
        assert!(plan.run.windows(2).all(|w| w[0] != "-p" || w[1].starts_with("127.0.0.1:")));
        assert_eq!(plan.post, Some(strings(&["exec", "-i", "-w", "/work/app", "-u", "vscode", &name, "sh", "-c", "npm install && echo \"done\""])));
        assert!(plan.notes.iter().any(|n| n.contains("features is not supported")));
        assert!(plan.notes.iter().any(|n| n.contains("--cap-add=SYS_PTRACE") && n.contains("widen")));
        let lines = plan.lines();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("docker build -t ") && lines[1].starts_with("docker run -d --name "), "{lines:?}");
        assert!(lines[2].ends_with("(once, after the first start)"));
        assert_eq!(plan.digest(), plan.digest());
    }

    #[test]
    fn image_only_plans_use_default_workspace_mount_and_variables() {
        let (folder, file) = sample();
        let text = r#"{ "image": "mcr.microsoft.com/devcontainers/base:ubuntu", "workspaceMount": "source=${localWorkspaceFolder},target=/w/${localWorkspaceFolderBasename},type=bind", "workspaceFolder": "/w/${localWorkspaceFolderBasename}", "containerEnv": { "HOME_DIR": "${containerWorkspaceFolder}", "X": "${localEnv:HOME}" }, "overrideCommand": false, "postCreateCommand": ["make", "setup"] }"#;
        let plan = plan(&folder, &file, text, true).unwrap();
        let local = host(&folder);
        assert_eq!(plan.build, None);
        assert_eq!(plan.workspace, "/w/my app");
        assert!(plan.run.contains(&format!("source={local},target=/w/my app,type=bind")), "{:?}", plan.run);
        assert!(plan.run.contains(&"HOME_DIR=/w/my app".to_owned()) && plan.run.contains(&"X=${localEnv:HOME}".to_owned()));
        assert_eq!(plan.run.last().map(String::as_str), Some("mcr.microsoft.com/devcontainers/base:ubuntu"));
        assert!(!plan.run.contains(&"--entrypoint".to_owned()) && !plan.run.contains(&"-p".to_owned()));
        assert!(plan.notes.iter().any(|n| n.starts_with("${localEnv:HOME}")), "{:?}", plan.notes);
        assert_eq!(plan.post, Some(strings(&["exec", "-i", "-w", "/w/my app", &plan.container, "make", "setup"])));
        let default = super::plan(&folder, &file, r#"{ "image": "alpine" }"#, true).unwrap();
        assert_eq!(default.workspace, "/workspaces/my_app");
        assert!(default.run.contains(&format!("type=bind,source={local},target=/workspaces/my_app")));
    }

    #[test]
    fn refuses_untrusted_folders_and_paths_outside_the_folder() {
        let (folder, file) = sample();
        let error = plan(&folder, &file, FULL, false).unwrap_err();
        assert!(error.contains("not trusted") && error.contains("Manage Workspace Trust"), "{error}");
        assert!(plan(&folder, &file, "{ not even json", false).unwrap_err().contains("not trusted"));
        let outside = |extra: &str| plan(&folder, &file, &format!(r#"{{ "build": {{ {extra} }} }}"#), true);
        assert!(outside(r#""dockerfile": "../../Dockerfile""#).unwrap_err().contains("outside"));
        assert!(outside(r#""dockerfile": "Dockerfile", "context": "../../..""#).is_err());
        assert!(outside(r#""dockerfile": "Dockerfile", "context": "../..""#).is_err());
        assert!(outside(r#""dockerfile": "../Dockerfile", "context": "..""#).is_ok());
        assert!(outside(r#""dockerfile": "sub/../Dockerfile""#).is_ok());
        for bad in ["relative", "/a,b", "/a\"b", "/a\nb", ""] {
            let text = format!(r#"{{ "image": "alpine", "workspaceFolder": {} }}"#, serde_json::to_string(bad).unwrap());
            assert!(plan(&folder, &file, &text, true).is_err(), "{bad:?}");
        }
        let comma = std::env::temp_dir().join("a,b");
        assert!(plan(&comma, &comma.join("devcontainer.json"), r#"{ "image": "alpine" }"#, true).unwrap_err().contains("comma"));
    }

    #[test]
    fn remembers_a_confirmed_plan_until_it_changes() {
        let (folder, file) = sample();
        let path = std::env::temp_dir().join(format!("halo-devcontainers-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let first = plan(&folder, &file, r#"{ "image": "alpine" }"#, true).unwrap();
        let second = plan(&folder, &file, r#"{ "image": "alpine", "runArgs": ["--privileged"] }"#, true).unwrap();
        assert_ne!(first.digest(), second.digest());
        assert!(!confirmed(&path, &folder, &first.digest()));
        remember(&path, &folder, &first.digest());
        assert!(confirmed(&path, &folder, &first.digest()) && !confirmed(&path, &folder, &second.digest()));
        assert!(!confirmed(&path, &folder.join("other"), &first.digest()));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn finds_the_container_and_maps_terminal_folders() {
        assert_eq!(parse_found("halo-app-1a2b3c4d running\n"), Some(("halo-app-1a2b3c4d".into(), true)));
        assert_eq!(parse_found("\nhalo-app exited"), Some(("halo-app".into(), false)));
        for bad in ["", "   ", "-rm running", "a;b running", "onlyname"] {
            assert_eq!(parse_found(bad), None, "{bad:?}");
        }
        let (folder, _) = sample();
        let inside = Inside { title: "App".into(), container: "halo-app".into(), program: "docker".into(), head: vec![], user: Some("vscode".into()), local: folder.clone(), workspace: "/work/app".into() };
        assert_eq!(inside.dir(None), "/work/app");
        assert_eq!(inside.dir(Some(&folder)), "/work/app");
        assert_eq!(inside.dir(Some(&folder.join("src").join("ui"))), "/work/app/src/ui");
        assert_eq!(inside.dir(Some(&std::env::temp_dir().join("elsewhere"))), "/work/app");
        let profile = inside.profile(Some(&folder.join("src")));
        assert_eq!((profile.name.as_str(), profile.program.as_str()), ("App (container)", "docker"));
        assert_eq!(profile.args, docker::native(docker::shell_args("halo-app", Some("/work/app/src"), Some("vscode"))));
        let wrapped = Inside { program: "wsl.exe".into(), head: strings(&["-d", "Ubuntu", "-e", "docker"]), ..inside };
        assert_eq!(wrapped.profile(None).args[..4], strings(&["-d", "Ubuntu", "-e", "docker"])[..]);
    }

    #[test]
    fn commands_are_in_the_palette() {
        assert_eq!(Command::DevContainer(Op::Reopen).id(), "devcontainer.reopen");
        let all = crate::command::all();
        for (id, label) in [("devcontainer.reopen", "Dev Containers: Reopen Folder in Container"), ("devcontainer.reopenLocal", "Dev Containers: Reopen Folder Locally"), ("devcontainer.rebuild", "Dev Containers: Rebuild Container")] {
            assert!(all.iter().any(|c| c.id() == id && c.label() == label), "{id}");
        }
        assert!(all.iter().any(|c| c.id() == "remote.attach" && c.label() == "Remote: Attach to Running Container..."));
        assert!(all.iter().any(|c| c.id() == "remote.share" && c.label() == "Ports: Share a Port Publicly..."));
    }
}
