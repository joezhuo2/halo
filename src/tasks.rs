#[cfg(test)]
mod tests;

use crate::app::Halo;
use crate::command::Command;
use crate::lsp::Diagnostic;
use crate::settings::Settings;
use crate::terminal::BottomPanel;
use crate::ui;
use crate::workspace::Workspace;
use eframe::egui;
use fancy_regex::{Captures, Regex};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(150);

#[derive(Clone, Default)]
pub(crate) struct Vars {
    pub workspace: PathBuf,
    pub file: Option<PathBuf>,
    pub all: Workspace,
}

fn linux_vars(vars: &Vars) -> Vars {
    let linux = |path: &Path| PathBuf::from(crate::wsl::shell_path(path));
    let mut vars = Vars { workspace: linux(&vars.workspace), file: vars.file.as_deref().map(linux), all: vars.all.clone() };
    vars.all.folders.iter_mut().for_each(|f| f.path = linux(&f.path));
    vars
}

fn wsl_args(cwd: &Path, process: bool, command: &str, args: &[String]) -> (String, Vec<String>) {
    let line = std::iter::once(command.to_owned()).chain(args.iter().map(|a| quote(a))).collect::<Vec<_>>().join(" ");
    let (program, args) = match process {
        true => crate::wsl::wrap(Some(cwd), command, args),
        false => crate::wsl::wrap(Some(cwd), "sh", &["-lc".to_owned(), line]),
    };
    (program, crate::docker::native(args))
}

fn wslenv(env: &mut BTreeMap<String, String>, outer: Option<String>) {
    let names = outer.into_iter().filter(|v| !v.is_empty()).chain(env.keys().filter(|k| *k != "WSLENV").cloned()).collect::<Vec<_>>().join(":");
    env.insert("WSLENV".to_owned(), names);
}

pub(crate) fn substitute(text: &str, vars: &Vars) -> Result<String, String> {
    let linux = vars.workspace.to_string_lossy().starts_with('/');
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let Some(len) = rest[start..].find('}') else {
            rest = &rest[start..];
            break;
        };
        let name = &rest[start + 2..start + len];
        let file = || vars.file.clone().ok_or_else(|| format!("${{{name}}} needs an open file."));
        let name_of = |p: Option<&std::ffi::OsStr>| p.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let text_of = |p: Option<&Path>| p.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let relative = |file: &Path| file.strip_prefix(&vars.workspace).unwrap_or(file).to_path_buf();
        let value = match name {
            "workspaceFolder" | "workspaceRoot" | "cwd" => vars.workspace.to_string_lossy().into_owned(),
            "workspaceFolderBasename" | "workspaceRootFolderName" => name_of(vars.workspace.file_name()),
            "userHome" if !(linux && cfg!(windows)) => text_of(dirs::home_dir().as_deref()),
            "pathSeparator" | "/" => String::from(if linux { "/" } else { std::path::MAIN_SEPARATOR_STR }),
            "fileWorkspaceFolder" => text_of(Some(&vars.all.owner_path(&file()?).unwrap_or_else(|| vars.workspace.clone()))),
            "fileExtname" => file()?.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default(),
            "fileDirnameBasename" => name_of(file()?.parent().and_then(Path::file_name)),
            "relativeFileDirname" => match text_of(relative(&file()?).parent()) {
                dir if dir.is_empty() => ".".to_owned(),
                dir => dir,
            },
            "file" => file()?.to_string_lossy().into_owned(),
            "fileBasename" => name_of(file()?.file_name()),
            "fileBasenameNoExtension" => name_of(file()?.file_stem()),
            "fileDirname" => text_of(file()?.parent()),
            "relativeFile" => text_of(Some(&relative(&file()?))),
            _ => match (name.strip_prefix("env:"), name.strip_prefix("workspaceFolder:").and_then(|n| vars.all.find(n))) {
                (Some(var), _) => std::env::var(var).unwrap_or_default(),
                (_, Some(index)) => vars.all.folders[index].path.to_string_lossy().into_owned(),
                _ => rest[start..start + len + 1].to_owned(),
            },
        };
        out.push_str(&value);
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for n in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&n) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(n) = chars.next() {
                    if n == '\u{7}' {
                        break;
                    }
                    if n == '\u{1b}' {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[derive(Clone)]
struct Pattern {
    re: Regex,
    groups: [usize; 10],
    looped: bool,
}

const FILE: usize = 0;
const LINE: usize = 1;
const COLUMN: usize = 2;
const END_LINE: usize = 3;
const END_COLUMN: usize = 4;
const SEVERITY: usize = 5;
const CODE: usize = 6;
const MESSAGE: usize = 7;
const LOCATION: usize = 8;

#[derive(Clone)]
struct Background {
    active: bool,
    begins: Regex,
    ends: Regex,
}

#[derive(Clone)]
struct Matcher {
    owner: String,
    patterns: Vec<Pattern>,
    base: Option<String>,
    severity: u8,
    background: Option<Background>,
}

fn severity_of(text: &str) -> u8 {
    let text = text.to_lowercase();
    if text.contains("warn") {
        2
    } else if text.contains("err") || text.contains("fatal") {
        1
    } else {
        3
    }
}

fn parse_matcher(v: &Value) -> Result<Matcher, String> {
    let list: Vec<&Value> = match &v["pattern"] {
        Value::Array(list) => list.iter().collect(),
        one @ Value::Object(_) => vec![one],
        _ => return Err("A problem matcher needs a pattern.".into()),
    };
    let names = ["file", "line", "column", "endLine", "endColumn", "severity", "code", "message", "location"];
    let mut patterns = vec![];
    for p in list {
        let source = p["regexp"].as_str().ok_or("A problem pattern needs a regexp.")?;
        let re = Regex::new(source).map_err(|e| format!("Invalid problem pattern {source}: {e}"))?;
        let mut groups = [0; 10];
        for (slot, name) in groups.iter_mut().zip(names) {
            *slot = p[name].as_u64().unwrap_or(0) as usize;
        }
        patterns.push(Pattern { re, groups, looped: p["loop"].as_bool().unwrap_or(false) });
    }
    if patterns.is_empty() {
        return Err("A problem matcher needs a pattern.".into());
    }
    let compile = |key: &str| v["background"][key].as_str().map(|s| Regex::new(s).map_err(|e| e.to_string())).transpose();
    let (begins, ends) = (compile("beginsPattern")?, compile("endsPattern")?);
    let never = || Regex::new(r"[^\s\S]").unwrap();
    let background = (begins.is_some() || ends.is_some()).then(|| Background {
        active: v["background"]["activeOnStart"].as_bool().unwrap_or(false),
        begins: begins.unwrap_or_else(never),
        ends: ends.unwrap_or_else(never),
    });
    let base = match &v["fileLocation"] {
        Value::Array(list) if list.first().and_then(Value::as_str) == Some("relative") => {
            Some(list.get(1).and_then(Value::as_str).unwrap_or("${workspaceFolder}").to_owned())
        }
        Value::String(s) if s == "relative" => Some("${workspaceFolder}".to_owned()),
        _ => None,
    };
    Ok(Matcher {
        owner: v["owner"].as_str().unwrap_or("external").to_owned(),
        patterns,
        base,
        severity: v["severity"].as_str().map_or(1, severity_of),
        background,
    })
}

fn builtin(name: &str) -> Option<Matcher> {
    let one = |regexp: &str, groups: Value| {
        let mut p = groups;
        p["regexp"] = json!(regexp);
        p
    };
    let relative = json!(["relative", "${workspaceFolder}"]);
    let tsc = r"^([^\s].*)[\(:](\d+)[,:](\d+)(?:\):\s+|\s+-\s+)(error|warning|info)\s+(TS\d+)\s*:\s*(.*)$";
    let tsc_groups = json!({"file": 1, "line": 2, "column": 3, "severity": 4, "code": 5, "message": 6});
    let spec = match name.trim_start_matches('$') {
        "rustc" => json!({"owner": "rustc", "fileLocation": relative, "pattern": [
            one(r"^(warning|warn|error)(\[(.*)\])?: (.*)$", json!({"severity": 1, "code": 3, "message": 4})),
            one(r"^[\s\->=]*(.*?):(\d*):(\d*)\s*$", json!({"file": 1, "line": 2, "column": 3})),
        ]}),
        "tsc" => json!({"owner": "typescript", "fileLocation": relative, "pattern": one(tsc, tsc_groups)}),
        "tsc-watch" => json!({
            "owner": "typescript", "fileLocation": relative, "pattern": one(tsc, tsc_groups),
            "background": {
                "activeOnStart": true,
                "beginsPattern": r"^\s*(?:message TS6032:|\[?\d{1,2}:\d{1,2}:\d{1,2}(?: AM| PM)?\]? (?:- )?File change detected\. Starting incremental compilation\.\.\.)",
                "endsPattern": r"^\s*(?:message TS6042:|\[?\d{1,2}:\d{1,2}:\d{1,2}(?: AM| PM)?\]? (?:- )?Found \d+ errors?\. Watching for file changes\.)",
            }}),
        "eslint-stylish" => json!({"owner": "eslint", "pattern": [
            one(r"^([^\s].*)$", json!({"file": 1})),
            one(r"^\s+(\d+):(\d+)\s+(error|warning|info)\s+(.+?)(?:\s\s+(.*))?$", json!({"line": 1, "column": 2, "severity": 3, "message": 4, "code": 5, "loop": true})),
        ]}),
        "eslint-compact" => json!({"owner": "eslint", "pattern": one(
            r"^(.+):\sline\s(\d+),\scol\s(\d+),\s(Error|Warning|Info)\s-\s(.+)\s\((.+)\)$",
            json!({"file": 1, "line": 2, "column": 3, "severity": 4, "message": 5, "code": 6}))}),
        "gcc" => json!({"owner": "cpp", "fileLocation": relative, "pattern": one(
            r"^(.*):(\d+):(\d+):\s+(warning|error|fatal error):\s+(.*)$",
            json!({"file": 1, "line": 2, "column": 3, "severity": 4, "message": 5}))}),
        "msCompile" => json!({"owner": "msCompile", "pattern": one(
            r"^\s*(?:\s*\d+>)?\s*(\S.*?)\((\d+|\d+,\d+|\d+,\d+,\d+,\d+)\)\s*:\s+((?:fatal +)?error|warning|info)\s+(\w{1,2}\d+)\s*:\s*(.*)$",
            json!({"file": 1, "location": 2, "severity": 3, "code": 4, "message": 5}))}),
        "go" => json!({"owner": "go", "fileLocation": relative, "pattern": one(
            r"^\s*(\S.*?\.go):(\d+)(?::(\d+))?:\s+(.*)$",
            json!({"file": 1, "line": 2, "column": 3, "message": 4}))}),
        _ => return None,
    };
    parse_matcher(&spec).ok()
}

#[derive(Clone, Debug, PartialEq)]
struct Found {
    owner: String,
    file: String,
    line: usize,
    column: usize,
    end: Option<(usize, usize)>,
    severity: u8,
    code: Option<String>,
    message: String,
}

#[derive(Debug, PartialEq)]
enum Event {
    Found(Found),
    Begin,
    End,
}

#[derive(Clone, Default)]
struct Fields {
    file: Option<String>,
    line: Option<usize>,
    column: Option<usize>,
    end_line: Option<usize>,
    end_column: Option<usize>,
    severity: Option<u8>,
    code: Option<String>,
    message: Option<String>,
}

impl Fields {
    fn extract(p: &Pattern, c: &Captures) -> Self {
        let text = |slot: usize| {
            let group = p.groups[slot];
            (group > 0).then(|| c.get(group)).flatten().map(|m| m.as_str().to_owned()).filter(|s| !s.is_empty())
        };
        let number = |slot| text(slot).and_then(|s| s.trim().parse().ok());
        let mut fields = Self {
            file: text(FILE),
            line: number(LINE),
            column: number(COLUMN),
            end_line: number(END_LINE),
            end_column: number(END_COLUMN),
            severity: text(SEVERITY).map(|s| severity_of(&s)),
            code: text(CODE),
            message: text(MESSAGE),
        };
        if let Some(location) = text(LOCATION) {
            let n: Vec<usize> = location.split([',', ':']).filter_map(|s| s.trim().parse().ok()).collect();
            fields.line = n.first().copied();
            fields.column = n.get(1).copied();
            fields.end_line = n.get(2).copied();
            fields.end_column = n.get(3).copied();
        }
        fields
    }

    fn over(&mut self, f: &Fields) {
        self.file = f.file.clone().or(self.file.take());
        self.line = f.line.or(self.line);
        self.column = f.column.or(self.column);
        self.end_line = f.end_line.or(self.end_line);
        self.end_column = f.end_column.or(self.end_column);
        self.severity = f.severity.or(self.severity);
        self.code = f.code.clone().or(self.code.take());
        self.message = f.message.clone().or(self.message.take());
    }
}

struct Scan {
    matcher: Matcher,
    index: usize,
    fields: Vec<Fields>,
    active: bool,
}

impl Scan {
    fn new(mut matcher: Matcher, background: bool) -> Self {
        if !background {
            matcher.background = None;
        }
        let active = matcher.background.as_ref().is_none_or(|b| b.active);
        let fields = vec![Fields::default(); matcher.patterns.len()];
        Self { matcher, index: 0, fields, active }
    }

    fn reset(&mut self) {
        self.index = 0;
        self.fields.fill(Fields::default());
    }

    fn feed(&mut self, raw: &str) -> Vec<Event> {
        let line = strip_ansi(raw);
        let mut events = vec![];
        if let Some(bg) = &self.matcher.background {
            let (begins, ends) = (bg.begins.is_match(&line).unwrap_or(false), bg.ends.is_match(&line).unwrap_or(false));
            if begins {
                self.active = true;
                self.reset();
                events.push(Event::Begin);
            }
            if ends {
                self.active = false;
                events.push(Event::End);
                return events;
            }
        }
        if self.active {
            events.extend(self.find(&line).map(Event::Found));
        }
        events
    }

    fn find(&mut self, line: &str) -> Option<Found> {
        let last = self.matcher.patterns.len() - 1;
        let mut at = self.index;
        loop {
            let pattern = &self.matcher.patterns[at];
            if let Ok(Some(c)) = pattern.re.captures(line) {
                self.fields[at] = Fields::extract(pattern, &c);
                self.fields[at + 1..].fill(Fields::default());
                if at < last {
                    self.index = at + 1;
                    return None;
                }
                self.index = if pattern.looped { last } else { 0 };
                return self.found();
            }
            if at == 0 {
                self.index = 0;
                return None;
            }
            (at, self.index) = (0, 0);
        }
    }

    fn found(&mut self) -> Option<Found> {
        let mut all = Fields::default();
        self.fields.iter().for_each(|f| all.over(f));
        let found = Found {
            owner: self.matcher.owner.clone(),
            file: all.file?,
            line: all.line.unwrap_or(1),
            column: all.column.unwrap_or(1),
            end: all.end_column.map(|c| (all.end_line.or(all.line).unwrap_or(1), c)),
            severity: all.severity.unwrap_or(self.matcher.severity),
            code: all.code,
            message: all.message.unwrap_or_default(),
        };
        if self.matcher.patterns.last().is_some_and(|p| !p.looped) {
            self.reset();
        }
        Some(found)
    }
}

fn fresh(old: &[String], new: &[String]) -> usize {
    (0..=old.len()).find_map(|skip| {
        let keep = old.len() - skip;
        (new.len() >= keep && old[skip..] == new[..keep]).then_some(keep)
    })
    .unwrap_or(0)
}

fn locate(file: &str, base: Option<&str>, cwd: &Path, vars: &Vars) -> PathBuf {
    let root = base.and_then(|b| substitute(b, vars).ok()).map_or_else(|| cwd.to_path_buf(), PathBuf::from);
    root.join(file.trim()).components().collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Origin {
    Config,
    Settings,
    Detected,
}

#[derive(Clone)]
struct Def {
    label: String,
    command: String,
    args: Vec<String>,
    process: bool,
    cwd: Option<String>,
    env: BTreeMap<String, String>,
    group: Option<String>,
    default: bool,
    depends: Vec<String>,
    sequence: bool,
    background: bool,
    matchers: Vec<Matcher>,
    reveal: bool,
    origin: Origin,
    raw: Value,
    folder: PathBuf,
    base: String,
}

pub(crate) fn os_key() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    }
}

fn merge(into: &mut Value, over: &Value) {
    match (into, over) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                merge(a.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (into, over) => *into = over.clone(),
    }
}

fn parse_def(raw: &Value, origin: Origin, os: &str) -> Result<Def, String> {
    let mut v = raw.clone();
    if let Some(over) = raw.get(os).filter(|o| o.is_object()) {
        merge(&mut v, over);
    }
    let text = |k: &str| v[k].as_str().map(str::to_owned);
    let mut args: Vec<String> =
        v["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().or_else(|| a["value"].as_str())).map(str::to_owned).collect();
    let kind = text("type").unwrap_or_else(|| "shell".into());
    let (label, command, process) = match kind.as_str() {
        "npm" => {
            let script = text("script").ok_or("An npm task needs a script.")?;
            args.splice(0..0, ["run".to_owned(), script.clone()]);
            (text("label").unwrap_or(format!("npm: {script}")), "npm".to_owned(), false)
        }
        "cargo" => {
            let sub = text("command").ok_or("A cargo task needs a command.")?;
            args.insert(0, sub.clone());
            (text("label").unwrap_or(format!("cargo {sub}")), "cargo".to_owned(), false)
        }
        _ => (text("label").ok_or("A task needs a label.")?, text("command").unwrap_or_default(), kind == "process"),
    };
    let depends: Vec<String> = match &v["dependsOn"] {
        Value::String(s) => vec![s.clone()],
        Value::Array(list) => list.iter().filter_map(|d| d.as_str().or_else(|| d["task"].as_str())).map(str::to_owned).collect(),
        other => other["task"].as_str().map(str::to_owned).into_iter().collect(),
    };
    if command.is_empty() && depends.is_empty() {
        return Err(format!("The task '{label}' has no command."));
    }
    let (group, default) = match &v["group"] {
        Value::String(s) => (Some(s.clone()), false),
        Value::Object(o) => (o.get("kind").and_then(Value::as_str).map(str::to_owned), o.get("isDefault").and_then(Value::as_bool).unwrap_or(false)),
        _ => (None, false),
    };
    let matchers = match &v["problemMatcher"] {
        Value::Null => vec![],
        Value::Array(list) => list.iter().map(matcher_of).collect::<Result<_, _>>()?,
        one => vec![matcher_of(one)?],
    };
    let env = v["options"]["env"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, val)| (k.clone(), val.as_str().map_or_else(|| val.to_string(), str::to_owned)))
        .collect();
    Ok(Def {
        cwd: v["options"]["cwd"].as_str().map(str::to_owned),
        env,
        group,
        default,
        sequence: v["dependsOrder"].as_str() == Some("sequence"),
        background: v["isBackground"].as_bool().unwrap_or(false),
        reveal: !matches!(v["presentation"]["reveal"].as_str(), Some("never" | "silent")),
        matchers,
        depends,
        base: label.clone(),
        label,
        command,
        args,
        process,
        origin,
        raw: raw.clone(),
        folder: PathBuf::new(),
    })
}

fn matcher_of(v: &Value) -> Result<Matcher, String> {
    match v.as_str() {
        Some(name) => builtin(name).ok_or_else(|| format!("Unknown problem matcher {name}.")),
        None => parse_matcher(v),
    }
}

fn defs_from(text: &str, origin: Origin, os: &str) -> (Vec<Def>, Vec<String>) {
    let doc = match crate::jsonc::parse(text) {
        Ok(doc) => doc,
        Err(e) => return (vec![], vec![format!("tasks.json could not be read: {e}")]),
    };
    let (mut defs, mut errors) = (vec![], vec![]);
    for raw in doc["tasks"].as_array().into_iter().flatten() {
        match parse_def(raw, origin, os) {
            Ok(def) => defs.push(def),
            Err(e) => errors.push(format!("tasks.json: {e}")),
        }
    }
    (defs, errors)
}

fn package_manager(root: &Path) -> &'static str {
    let has = |name: &str| root.join(name).exists();
    if has("bun.lockb") || has("bun.lock") {
        "bun"
    } else if has("pnpm-lock.yaml") {
        "pnpm"
    } else if has("yarn.lock") {
        "yarn"
    } else {
        "npm"
    }
}

fn detect(root: &Path) -> Vec<Value> {
    let mut out = vec![];
    let package = std::fs::read_to_string(root.join("package.json")).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok());
    if let Some(scripts) = package.as_ref().and_then(|p| p["scripts"].as_object()) {
        let pm = package_manager(root);
        for name in scripts.keys() {
            let mut task = json!({"label": format!("npm: {name}"), "type": "shell", "command": format!("{pm} run {name}")});
            if name == "build" || name == "test" {
                task["group"] = json!(name);
            }
            out.push(task);
        }
    }
    if root.join("Cargo.toml").exists() {
        for sub in ["build", "check", "test", "run", "clippy"] {
            let mut task = json!({"label": format!("cargo {sub}"), "type": "shell", "command": "cargo", "args": [sub], "problemMatcher": ["$rustc"]});
            if sub == "build" || sub == "test" {
                task["group"] = json!(sub);
            }
            out.push(task);
        }
    }
    out
}

fn load(root: &Path, settings: &Settings, os: &str) -> (Vec<Def>, Vec<String>) {
    if !crate::trust::trusted(root) {
        return (vec![], vec![]);
    }
    let (mut defs, mut errors) = match std::fs::read_to_string(tasks_path(root)) {
        Ok(text) => defs_from(&text, Origin::Config, os),
        Err(_) => (vec![], vec![]),
    };
    let from_settings = settings.tasks.iter().map(|t| (json!({"label": t.name, "type": "shell", "command": t.command}), Origin::Settings));
    let detected = detect(root).into_iter().map(|raw| (raw, Origin::Detected));
    for (raw, origin) in from_settings.chain(detected) {
        match parse_def(&raw, origin, os) {
            Ok(def) => defs.push(def),
            Err(e) => errors.push(e),
        }
    }
    let mut seen = std::collections::HashSet::new();
    defs.retain(|d| seen.insert(d.label.clone()));
    (defs, errors)
}

fn load_all(workspace: &Workspace, settings: &Settings, os: &str) -> (Vec<Def>, Vec<String>) {
    let (mut tagged, mut errors): (Vec<(Def, String)>, Vec<String>) = (vec![], vec![]);
    for (root, name) in workspace.roots().into_iter().zip(workspace.names()) {
        let (defs, found) = load(&root, settings, os);
        errors.extend(found);
        for def in defs {
            if def.origin != Origin::Settings || !tagged.iter().any(|(d, _)| d.label == def.label) {
                tagged.push((Def { folder: root.clone(), ..def }, name.clone()));
            }
        }
    }
    if let (Some(tasks), Some(first)) = (workspace.section("tasks"), workspace.first().filter(|f| crate::trust::trusted(f))) {
        let (defs, found) = defs_from(&tasks.to_string(), Origin::Config, os);
        errors.extend(found);
        tagged.extend(defs.into_iter().map(|d| (Def { folder: first.clone(), ..d }, "workspace".to_owned())));
    }
    let clash = |label: &str| tagged.iter().filter(|(d, _)| d.base == label).count() > 1;
    let renamed: Vec<Def> = tagged
        .iter()
        .map(|(def, tag)| {
            let name = |label: &String| if clash(label) { format!("{label} ({tag})") } else { label.clone() };
            Def { label: name(&def.base), depends: def.depends.iter().map(name).collect(), ..def.clone() }
        })
        .collect();
    (renamed, errors)
}

pub fn tasks_path(root: &Path) -> PathBuf {
    root.join(".vscode").join("tasks.json")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Status {
    Waiting,
    Running,
    Ready,
    Done(bool),
}

struct Node {
    label: String,
    deps: Vec<usize>,
    sequence: bool,
    runs: bool,
    status: Status,
}

struct Sched {
    nodes: Vec<Node>,
}

impl Sched {
    fn new(defs: &[Def], root: &str) -> Result<Self, String> {
        let mut sched = Self { nodes: vec![] };
        sched.add(defs, root, &mut vec![])?;
        Ok(sched)
    }

    fn add(&mut self, defs: &[Def], label: &str, stack: &mut Vec<String>) -> Result<usize, String> {
        if let Some(at) = stack.iter().position(|l| l == label) {
            return Err(format!("Task dependency cycle: {} -> {label}", stack[at..].join(" -> ")));
        }
        if let Some(index) = self.nodes.iter().position(|n| n.label == label) {
            return Ok(index);
        }
        let def = defs.iter().find(|d| d.label == label).ok_or_else(|| format!("There is no task named '{label}'."))?;
        let index = self.nodes.len();
        self.nodes.push(Node { label: label.to_owned(), deps: vec![], sequence: def.sequence, runs: !def.command.is_empty(), status: Status::Waiting });
        stack.push(label.to_owned());
        for dep in &def.depends {
            let child = self.add(defs, dep, stack)?;
            self.nodes[index].deps.push(child);
        }
        stack.pop();
        Ok(index)
    }

    fn satisfied(&self, index: usize) -> bool {
        matches!(self.nodes[index].status, Status::Ready | Status::Done(true))
    }

    fn release(&self, index: usize, out: &mut [bool]) {
        if std::mem::replace(&mut out[index], true) {
            return;
        }
        let node = &self.nodes[index];
        if node.status != Status::Waiting {
            return;
        }
        for &dep in &node.deps {
            self.release(dep, out);
            if node.sequence && !self.satisfied(dep) {
                break;
            }
        }
    }

    fn start(&mut self) -> Vec<usize> {
        let mut launch = vec![];
        while !self.nodes.iter().any(|n| n.status == Status::Done(false)) {
            let mut released = vec![false; self.nodes.len()];
            self.release(0, &mut released);
            let next = (0..self.nodes.len()).find(|&i| {
                released[i] && self.nodes[i].status == Status::Waiting && self.nodes[i].deps.iter().all(|&d| self.satisfied(d))
            });
            let Some(i) = next else { break };
            if self.nodes[i].runs {
                self.nodes[i].status = Status::Running;
                launch.push(i);
            } else {
                self.nodes[i].status = Status::Done(true);
            }
        }
        launch
    }

    fn ready(&mut self, index: usize) {
        if self.nodes[index].status == Status::Running {
            self.nodes[index].status = Status::Ready;
        }
    }

    fn finish(&mut self, index: usize, ok: bool) {
        self.nodes[index].status = Status::Done(ok);
    }

    fn outcome(&self) -> Option<bool> {
        if self.satisfied(0) {
            Some(true)
        } else {
            self.nodes.iter().any(|n| n.status == Status::Done(false)).then_some(false)
        }
    }

    fn busy(&self) -> bool {
        self.nodes.iter().any(|n| matches!(n.status, Status::Running | Status::Ready))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub ok: bool,
    pub error: Option<String>,
}

struct Exec {
    node: usize,
    folder: PathBuf,
    label: String,
    pane: u64,
    cwd: PathBuf,
    scans: Vec<Scan>,
    seen: Vec<String>,
    polled: Instant,
    read: u64,
}

struct Run {
    sched: Sched,
    vars: Vars,
    execs: Vec<Exec>,
    waiters: Vec<Sender<Outcome>>,
    quiet: bool,
    told: bool,
    error: Option<String>,
}

struct Problem {
    owner: String,
    path: PathBuf,
    diagnostic: Diagnostic,
}

#[derive(Default)]
pub struct Tasks {
    defs: Vec<Def>,
    errors: Vec<String>,
    runs: Vec<Run>,
    last: Option<String>,
    quiet: bool,
    problems: Vec<Problem>,
    pub ended: bool,
}

pub(crate) fn quote(arg: &str) -> String {
    if arg.is_empty() || (arg.contains(char::is_whitespace) && !arg.starts_with(['"', '\''])) {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_owned()
    }
}

fn launch_args(process: bool, command: &str, args: &[String]) -> (String, Vec<String>) {
    let quoted: Vec<String> = args.iter().map(|a| quote(a)).collect();
    if process {
        return (command.to_owned(), if cfg!(windows) { quoted } else { args.to_vec() });
    }
    let line = std::iter::once(command.to_owned()).chain(quoted).collect::<Vec<_>>().join(" ");
    if cfg!(windows) {
        ("cmd.exe".to_owned(), vec!["/d".into(), "/s".into(), "/c".into(), format!("\"{line}\"")])
    } else {
        ("sh".to_owned(), vec!["-c".into(), line])
    }
}

fn with_default_build(text: Option<&str>, label: &str, raw: &Value, os: &str) -> Result<String, String> {
    let mut doc = match text {
        Some(text) => crate::jsonc::parse(text).map_err(|e| format!("tasks.json could not be read, so it was not changed: {e}"))?,
        None => json!({"version": "2.0.0", "tasks": []}),
    };
    let object = doc.as_object_mut().ok_or("tasks.json must contain an object.")?;
    let tasks = object.entry("tasks").or_insert_with(|| json!([]));
    let tasks = tasks.as_array_mut().ok_or("\"tasks\" in tasks.json must be an array.")?;
    for task in tasks.iter_mut() {
        let default = task["group"]["isDefault"].as_bool() == Some(true) && task["group"]["kind"].as_str() == Some("build");
        if default {
            task["group"] = json!("build");
        }
    }
    let group = json!({"kind": "build", "isDefault": true});
    match tasks.iter_mut().find(|t| parse_def(t, Origin::Config, os).is_ok_and(|d| d.label == label)) {
        Some(task) => task["group"] = group,
        None => {
            let mut task = raw.clone();
            task["group"] = group;
            tasks.push(task);
        }
    }
    serde_json::to_string_pretty(&doc).map(|s| s + "\n").map_err(|e| e.to_string())
}

impl Tasks {
    pub fn refresh(&mut self, workspace: &Workspace, settings: &Settings) {
        if workspace.folders.is_empty() {
            return;
        }
        let (defs, errors) = load_all(workspace, settings, os_key());
        if errors != self.errors {
            errors.iter().for_each(|e| ui::notify(e.clone()));
        }
        (self.defs, self.errors) = (defs, errors);
    }

    fn def(&self, label: &str) -> Option<&Def> {
        self.defs.iter().find(|d| d.label == label)
    }

    fn resolve_label(&self, label: &str, file: Option<&Path>) -> String {
        if self.def(label).is_some() {
            return label.to_owned();
        }
        let mut found = self.defs.iter().filter(|d| d.base == label);
        let owned = found.clone().find(|d| file.is_some_and(|f| f.starts_with(&d.folder)));
        owned.or_else(|| found.next()).map_or_else(|| label.to_owned(), |d| d.label.clone())
    }

    fn picks(&self, kind: Option<&str>) -> Vec<crate::search::Choice> {
        let detail = |d: &Def| match d.origin {
            Origin::Config => "tasks.json",
            Origin::Settings => "settings.json",
            Origin::Detected => "detected",
        };
        let listed = self.defs.iter().filter(|d| kind.is_none_or(|k| d.group.as_deref() == Some(k)));
        listed.map(|d| (d.label.clone(), detail(d).to_owned(), Command::RunTaskLabel(d.label.clone()))).collect()
    }

    fn running(&self) -> Vec<(String, u64)> {
        self.runs.iter().flat_map(|r| &r.execs).map(|e| (e.label.clone(), e.pane)).collect()
    }

    pub fn running_count(&self) -> usize {
        self.runs.iter().map(|r| r.execs.len()).sum()
    }

    pub fn counts(&self) -> (usize, usize) {
        let count = |severity| self.problems.iter().filter(|p| p.diagnostic.severity == severity).count();
        (count(1), count(2))
    }

    pub fn files(&self) -> Vec<(PathBuf, Vec<Diagnostic>)> {
        let mut files: BTreeMap<PathBuf, Vec<Diagnostic>> = BTreeMap::new();
        for p in &self.problems {
            files.entry(p.path.clone()).or_default().push(p.diagnostic.clone());
        }
        files.into_iter().map(|(path, mut items)| (path, { items.sort_by_key(|d| d.start); items })).collect()
    }

    pub fn knows(&self, label: &str) -> bool {
        self.def(&self.resolve_label(label, None)).is_some()
    }

    pub fn run_quiet(
        &mut self,
        label: &str,
        workspace: &Workspace,
        file: PathBuf,
        settings: &Settings,
        bottom: &mut BottomPanel,
        ctx: &egui::Context,
    ) -> Result<Receiver<Outcome>, String> {
        self.quiet = true;
        let rx = self.run_label(label, workspace, Some(file), settings, bottom, ctx);
        self.quiet = false;
        rx
    }

    pub fn run_label(
        &mut self,
        label: &str,
        workspace: &Workspace,
        file: Option<PathBuf>,
        settings: &Settings,
        bottom: &mut BottomPanel,
        ctx: &egui::Context,
    ) -> Result<Receiver<Outcome>, String> {
        let root = workspace.first().ok_or("Open a folder to run tasks.")?;
        self.refresh(workspace, settings);
        let label = &self.resolve_label(label, file.as_deref());
        let sched = Sched::new(&self.defs, label)?;
        for node in &sched.nodes {
            self.terminate(&node.label, bottom);
        }
        let (tx, rx) = channel();
        if !self.quiet {
            self.last = Some(label.to_owned());
        }
        let vars = Vars { workspace: root, file, all: workspace.clone() };
        let mut run = Run { sched, vars, execs: vec![], waiters: vec![tx], quiet: self.quiet, told: false, error: None };
        self.step(&mut run, bottom, ctx);
        self.runs.push(run);
        Ok(rx)
    }

    pub fn terminate(&mut self, label: &str, bottom: &mut BottomPanel) {
        for run in &mut self.runs {
            let stopped: Vec<(usize, u64)> = run.execs.iter().filter(|e| e.label == label).map(|e| (e.node, e.pane)).collect();
            for (node, pane) in stopped {
                bottom.kill_task(pane);
                run.sched.finish(node, false);
                run.error = Some(format!("The task '{label}' was terminated."));
            }
            run.execs.retain(|e| e.label != label);
        }
    }

    pub fn poll(&mut self, bottom: &mut BottomPanel, ctx: &egui::Context) {
        if self.runs.is_empty() {
            return;
        }
        let mut runs = std::mem::take(&mut self.runs);
        for run in &mut runs {
            self.step(run, bottom, ctx);
        }
        runs.retain(|r| !r.told || r.sched.busy());
        runs.append(&mut self.runs);
        self.runs = runs;
    }

    fn step(&mut self, run: &mut Run, bottom: &mut BottomPanel, ctx: &egui::Context) {
        let mut exited = vec![];
        let mut ready = vec![];
        for exec in &mut run.execs {
            let Some(pane) = bottom.task_pane(exec.pane) else {
                exited.push((exec.node, exec.pane, None));
                continue;
            };
            let code = pane.exit_code();
            let written = pane.written();
            if exec.scans.is_empty() || (code.is_none() && (written == exec.read || exec.polled.elapsed() < POLL)) {
                if code.is_some() {
                    exited.push((exec.node, exec.pane, code));
                } else if !exec.scans.is_empty() && written != exec.read {
                    ctx.request_repaint_after(POLL);
                }
                continue;
            }
            (exec.polled, exec.read) = (Instant::now(), written);
            let (lines, complete) = pane.snapshot(code.is_some());
            let new = &lines[..complete];
            for line in &new[fresh(&exec.seen, new)..] {
                for scan in &mut exec.scans {
                    for event in scan.feed(line) {
                        match event {
                            Event::Found(found) => {
                                let vars = Vars { workspace: exec.folder.clone(), ..run.vars.clone() };
                                add_problem(&mut self.problems, &found, scan.matcher.base.as_deref(), &exec.cwd, &vars)
                            }
                            Event::Begin => self.problems.retain(|p| p.owner != scan.matcher.owner),
                            Event::End => ready.push(exec.node),
                        }
                    }
                }
            }
            exec.seen = new.to_vec();
            if code.is_some() {
                exited.push((exec.node, exec.pane, code));
            }
        }
        self.ended |= !ready.is_empty() || !exited.is_empty();
        for node in ready {
            run.sched.ready(node);
        }
        for (node, pane, code) in exited {
            let label = run.sched.nodes[node].label.clone();
            let ok = code == Some(0);
            match code {
                Some(code) => crate::output::log("Tasks", format!("'{label}' ended with exit code {code}")),
                None => crate::output::log("Tasks", format!("'{label}' was terminated")),
            }
            if code.is_some() {
                bottom.finish_task(pane, &label, code);
            }
            if !ok {
                run.error = Some(match code {
                    Some(code) => format!("The task '{label}' terminated with exit code {code}."),
                    None => format!("The task '{label}' was terminated."),
                });
            }
            run.sched.finish(node, ok);
            run.execs.retain(|e| e.node != node);
        }
        loop {
            let nodes = run.sched.start();
            if nodes.is_empty() {
                break;
            }
            for node in nodes {
                crate::output::log("Tasks", format!("Started '{}'", run.sched.nodes[node].label));
                if let Err(error) = self.launch(run, node, bottom, ctx) {
                    crate::output::log("Tasks", format!("[error] {error}"));
                    ui::notify(error.clone());
                    run.error = Some(error);
                    run.sched.finish(node, false);
                }
            }
        }
        if !run.told && let Some(ok) = run.sched.outcome() {
            run.told = true;
            ctx.request_repaint();
            let error = (!ok).then(|| run.error.clone().unwrap_or_else(|| "The task failed.".to_owned()));
            run.waiters.drain(..).for_each(|w| drop(w.send(Outcome { ok, error: error.clone() })));
        }
    }

    fn launch(&mut self, run: &mut Run, node: usize, bottom: &mut BottomPanel, ctx: &egui::Context) -> Result<(), String> {
        let label = run.sched.nodes[node].label.clone();
        let def = self.def(&label).cloned().ok_or_else(|| format!("There is no task named '{label}'."))?;
        let vars = &Vars { workspace: def.folder.clone(), ..run.vars.clone() };
        let cwd = match &def.cwd {
            Some(cwd) => match substitute(cwd, vars)? {
                linux if linux.starts_with('/') && crate::wsl::parse(&vars.workspace).is_some() => crate::wsl::local(&vars.workspace, &linux),
                cwd => vars.workspace.join(cwd),
            },
            None => vars.workspace.clone(),
        };
        let wsl = crate::wsl::parse(&cwd).is_some();
        let vars = &if wsl { linux_vars(vars) } else { vars.clone() };
        let command = substitute(&def.command, vars)?;
        let args = def.args.iter().map(|a| substitute(a, vars)).collect::<Result<Vec<_>, _>>()?;
        let mut env = def.env.iter().map(|(k, v)| Ok((k.clone(), substitute(v, vars)?))).collect::<Result<BTreeMap<_, _>, String>>()?;
        if wsl && !env.is_empty() {
            wslenv(&mut env, std::env::var("WSLENV").ok());
        }
        let (program, args) = match wsl {
            true => wsl_args(&cwd, def.process, &command, &args),
            false => launch_args(def.process, &command, &args),
        };
        let owners: Vec<&str> = def.matchers.iter().map(|m| m.owner.as_str()).collect();
        self.problems.retain(|p| !owners.contains(&p.owner.as_str()));
        let pane = bottom.run_task(&label, (program.as_str(), args.as_slice()), &env, Some(&cwd), def.reveal && !run.quiet, ctx)?;
        let scans: Vec<Scan> = def.matchers.iter().map(|m| Scan::new(m.clone(), def.background)).collect();
        if def.background && !scans.iter().any(|s| s.matcher.background.is_some()) {
            run.sched.ready(node);
        }
        run.execs.push(Exec { node, folder: def.folder.clone(), label, pane, cwd, scans, seen: vec![], polled: Instant::now(), read: 0 });
        Ok(())
    }
}

fn add_problem(problems: &mut Vec<Problem>, found: &Found, base: Option<&str>, cwd: &Path, vars: &Vars) {
    let path = locate(&found.file, base, cwd, vars);
    let start = (found.line.saturating_sub(1), found.column.saturating_sub(1));
    let end = found.end.map_or((start.0, start.1 + 1), |(l, c)| (l.saturating_sub(1), c.saturating_sub(1)));
    let message = match &found.code {
        Some(code) => format!("{} [{code}]", found.message),
        None => found.message.clone(),
    };
    let diagnostic = Diagnostic { start, end, severity: found.severity, message, source: found.owner.clone(), raw: Value::Null };
    let same = |p: &Problem| p.path == path && p.diagnostic.start == start && p.diagnostic.message == diagnostic.message;
    if !problems.iter().any(same) {
        problems.push(Problem { owner: found.owner.clone(), path, diagnostic });
    }
}

impl Halo {
    pub(crate) fn task_picks(&mut self) -> Vec<crate::search::Choice> {
        if self.active_root().is_none() {
            return vec![];
        }
        self.tasks.refresh(&self.session.workspace, &self.settings);
        self.tasks.picks(None)
    }

    pub(crate) fn task_command(&mut self, cmd: Command, ctx: &egui::Context) {
        use Command::*;
        let Some(root) = self.active_root() else { return ui::notify("Open a folder to use tasks.") };
        if matches!(cmd, OpenTasksJson) {
            let path = tasks_path(&root);
            if !path.exists()
                && let Err(error) = crate::jsonc::write(&path, "{\n  \"version\": \"2.0.0\",\n  \"tasks\": []\n}\n")
            {
                return ui::notify(error);
            }
            return self.editors.open(&path);
        }
        self.tasks.refresh(&self.session.workspace, &self.settings);
        let pick = |app: &mut Self, hint: &str, items: Vec<crate::search::Choice>, empty: &str| match items.is_empty() {
            true => ui::notify(empty),
            false => app.search.pick(hint, items),
        };
        let retarget = |items: Vec<crate::search::Choice>, to: fn(String) -> Command| {
            items.into_iter().map(|(label, detail, _)| (label.clone(), detail, to(label))).collect::<Vec<_>>()
        };
        match cmd {
            RunTaskPicker => {
                let items = self.tasks.picks(None);
                pick(self, "Select the task to run", items, "No tasks were found in this folder.");
            }
            RunBuildTask | RunTestTask => {
                let kind = if cmd == RunBuildTask { "build" } else { "test" };
                let default = self.tasks.defs.iter().find(|d| d.group.as_deref() == Some(kind) && d.default);
                match default.map(|d| d.label.clone()) {
                    Some(label) => self.task_command(RunTaskLabel(label), ctx),
                    None => {
                        let items = self.tasks.picks(Some(kind));
                        pick(self, &format!("Select the {kind} task to run"), items, &format!("No {kind} task was found. Add a \"group\": \"{kind}\" to a task."));
                    }
                }
            }
            RerunLastTask => match self.tasks.last.clone() {
                Some(label) => self.task_command(RunTaskLabel(label), ctx),
                None => ui::notify("No task has been run yet."),
            },
            TerminateTask | ShowRunningTasks => {
                let to = if cmd == TerminateTask { TerminateTaskLabel } else { RevealTask };
                let items = self.tasks.running().into_iter().map(|(label, _)| (label.clone(), "running".to_owned(), to(label))).collect();
                pick(self, "Select a running task", items, "No task is running.");
            }
            ConfigureDefaultBuildTask => {
                let items = retarget(self.tasks.picks(None), SetDefaultBuild);
                pick(self, "Select the task to use as the default build task", items, "No tasks were found in this folder.");
            }
            RunTaskLabel(label) => {
                let file = self.editors.active_path();
                match self.tasks.run_label(&label, &self.session.workspace, file, &self.settings, &mut self.bottom, ctx) {
                    Ok(_) => self.session.panel |= self.tasks.def(&label).is_none_or(|d| d.reveal),
                    Err(error) => ui::notify(error),
                }
            }
            TerminateTaskLabel(label) => self.tasks.terminate(&label, &mut self.bottom),
            RevealTask(label) => {
                if let Some((_, pane)) = self.tasks.running().into_iter().find(|(l, _)| *l == label) {
                    self.session.panel = true;
                    self.bottom.reveal_task(pane);
                }
            }
            SetDefaultBuild(label) => {
                let Some((raw, root)) = self.tasks.def(&label).map(|d| (d.raw.clone(), d.folder.clone())) else { return };
                let label = self.tasks.def(&label).map_or(label, |d| d.base.clone());
                let path = tasks_path(&root);
                match crate::jsonc::load(&path).and_then(|text| with_default_build(text.as_deref(), &label, &raw, os_key())) {
                    Ok(text) => match crate::jsonc::write(&path, &text) {
                        Ok(()) => ui::notify(format!("{label} is now the default build task.")),
                        Err(error) => ui::notify(error),
                    },
                    Err(error) => ui::notify(error),
                }
            }
            _ => {}
        }
    }
}
