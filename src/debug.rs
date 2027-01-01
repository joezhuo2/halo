mod cursor;
mod follow;
pub use cursor::CursorCommands;

use crate::app::{Halo, note};
use crate::command::Command;
use crate::dap::{self, Incoming};
use crate::settings::Settings;
use crate::tasks::{Outcome, Tasks, Vars};
use crate::terminal::BottomPanel;
use crate::theme::Theme;
use crate::ui::{self, icons};
use crate::util::toggle;
use crate::workspace::Workspace;
use eframe::egui::{
    self, Align2, Color32, FontId, Id, Key, Pos2, Rect, Response, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui,
    pos2, vec2,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

mod array;
pub use array::ArrayView;
mod inputs;
mod procs;
mod views;
pub(crate) use views::base64;
mod breakpoints;
mod panel;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod flow_tests;
pub use breakpoints::{BreakpointCommands, FunctionBreakpoint};
use breakpoints::{DataBreakpoint, Verification};
pub use panel::{gutter_menu, hover_expression, hover_ui, paint_gutter};
use panel::{inline_edit, pair, row};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Breakpoint {
    pub line: usize,
    pub enabled: bool,
    pub condition: String,
    pub hit: String,
    pub log: String,
    #[serde(skip)]
    pub verified: bool,
    #[serde(skip)]
    seen: Vec<(u64, bool, Option<i64>)>,
}

impl Breakpoint {
    fn report(&mut self, session: u64, state: Option<(bool, Option<i64>)>) {
        self.seen.retain(|s| s.0 != session);
        self.seen.extend(state.map(|(verified, id)| (session, verified, id)));
        self.verified = self.seen.iter().any(|s| s.1);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Condition,
    Hit,
    Log,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gutter {
    Toggle(usize),
    Ask(usize, Ask),
    Enable(usize, bool),
    Remove(usize),
}

struct Hover {
    owner: (usize, u64),
    word: String,
    since: f64,
    asked: bool,
    value: Option<String>,
    container: bool,
    shown: Option<Rect>,
}

#[derive(Default)]
pub struct Marks {
    pub files: Vec<(PathBuf, Vec<Breakpoint>)>,
    functions: Vec<FunctionBreakpoint>,
    functions_changed: bool,
    changed: Vec<PathBuf>,
    texts: HashMap<u64, (u64, ropey::Rope)>,
    folder: Option<PathBuf>,
    pub live: bool,
    pub stopped: Option<(PathBuf, usize)>,
    pub paused: Vec<(PathBuf, usize)>,
    ask: Option<(PathBuf, usize, Ask)>,
    hover: Option<Hover>,
    pub cursor: CursorCommands,
    inline: HashMap<String, String>,
    pub band: Option<(String, usize)>,
    array: Option<String>,
}

fn same(a: &Path, b: &Path) -> bool {
    crate::lsp::key(a) == crate::lsp::key(b)
}

impl Marks {
    pub fn of(&self, path: &Path) -> &[Breakpoint] {
        self.files.iter().find(|f| same(&f.0, path)).map_or(&[], |f| f.1.as_slice())
    }

    pub fn stopped_line(&self, path: &Path) -> Option<usize> {
        self.stopped.as_ref().filter(|s| same(&s.0, path)).map(|s| s.1)
    }

    pub fn stopped_lines(&self, path: &Path) -> Vec<usize> {
        self.paused.iter().filter(|s| same(&s.0, path)).map(|s| s.1).collect()
    }

    fn list(&mut self, path: &Path) -> &mut Vec<Breakpoint> {
        let at = match self.files.iter().position(|f| same(&f.0, path)) {
            Some(at) => at,
            None => {
                self.files.push((path.to_path_buf(), vec![]));
                self.files.len() - 1
            }
        };
        if !self.changed.iter().any(|c| same(c, path)) {
            self.changed.push(self.files[at].0.clone());
        }
        &mut self.files[at].1
    }

    fn tidy(&mut self) {
        for (_, list) in &mut self.files {
            list.sort_by_key(|b| b.line);
            list.dedup_by_key(|b| b.line);
        }
        self.files.retain(|f| !f.1.is_empty());
    }

    pub fn toggle(&mut self, path: &Path, line: usize) {
        self.apply(path, Gutter::Toggle(line));
    }

    pub fn apply(&mut self, path: &Path, action: Gutter) {
        let list = self.list(path);
        let at = |list: &Vec<Breakpoint>, line: usize| list.iter().position(|b| b.line == line);
        match action {
            Gutter::Toggle(line) => match at(list, line) {
                Some(found) => drop(list.remove(found)),
                None => list.push(Breakpoint { line, enabled: true, ..Default::default() }),
            },
            Gutter::Enable(line, on) => list.iter_mut().filter(|b| b.line == line).for_each(|b| b.enabled = on),
            Gutter::Remove(line) => list.retain(|b| b.line != line),
            Gutter::Ask(line, ask) => self.ask = Some((path.to_path_buf(), line, ask)),
        }
        self.tidy();
    }

    fn set(&mut self, path: &Path, line: usize, texts: [String; 3]) {
        let list = self.list(path);
        if !list.iter().any(|b| b.line == line) {
            list.push(Breakpoint { line, enabled: true, ..Default::default() });
        }
        if let Some(b) = list.iter_mut().find(|b| b.line == line) {
            [b.condition, b.hit, b.log] = texts;
        }
        self.tidy();
    }

    pub fn clear(&mut self) {
        self.functions.clear();
        self.functions_changed = true;
        for (path, _) in std::mem::take(&mut self.files) {
            self.changed.push(path);
        }
    }

    fn verify(&mut self, session: u64, path: &Path, body: &Value) {
        let Some(at) = self.files.iter().position(|f| same(&f.0, path)) else { return };
        let reported = body["breakpoints"].as_array().map_or(&[] as &[Value], Vec::as_slice);
        let mut reported = reported.iter();
        for b in self.files[at].1.iter_mut() {
            let found = b.enabled.then(|| reported.next()).flatten();
            b.report(session, found.map(|f| (f["verified"] == true, f["id"].as_i64())));
        }
    }

    fn update(&mut self, session: u64, found: &Value) {
        let Some(id) = found["id"].as_i64() else { return };
        for b in self.files.iter_mut().flat_map(|f| f.1.iter_mut()).filter(|b| b.seen.iter().any(|s| (s.0, s.2) == (session, Some(id)))) {
            b.report(session, Some((found["verified"] == true, Some(id))));
        }
    }

    fn leave(&mut self, session: u64) {
        self.files.iter_mut().flat_map(|f| f.1.iter_mut()).for_each(|b| b.report(session, None));
    }

    fn reset(&mut self, live: bool) {
        self.live = live;
        self.cursor = CursorCommands::default();
        self.inline.clear();
        self.stopped = None;
        self.paused.clear();
        self.hover = None;
        for b in self.files.iter_mut().flat_map(|f| f.1.iter_mut()) {
            b.verified = false;
            b.seen.clear();
        }
    }
}

pub fn store(session: &mut crate::settings::Session, marks: &Marks, watches: &[String]) {
    let Some(folder) = &marks.folder else { return };
    if watches.is_empty() {
        session.watches.remove(folder);
    } else {
        session.watches.insert(folder.clone(), watches.to_vec());
    }
    let files: BTreeMap<PathBuf, Vec<Breakpoint>> = marks.files.iter().filter(|f| !f.1.is_empty()).cloned().collect();
    if marks.functions.is_empty() {
        session.function_breakpoints.remove(folder);
    } else {
        session.function_breakpoints.insert(folder.clone(), marks.functions.clone());
    }
    if files.is_empty() {
        session.breakpoints.remove(folder);
    } else {
        session.breakpoints.insert(folder.clone(), files);
    }
}

pub fn carry(session: &mut crate::settings::Session, marks: &mut Marks, watches: &mut Vec<String>, folder: PathBuf) {
    store(session, marks, watches);
    for (path, list) in session.breakpoints.get(&folder).cloned().unwrap_or_default() {
        if marks.of(&path).is_empty() {
            marks.files.push((path, list));
        }
    }
    for point in session.function_breakpoints.get(&folder).cloned().unwrap_or_default() {
        if !marks.functions.iter().any(|f| f.same_as(&point)) {
            marks.functions.push(point);
        }
    }
    for watch in session.watches.get(&folder).cloned().unwrap_or_default() {
        if !watches.contains(&watch) {
            watches.push(watch);
        }
    }
    marks.folder = Some(folder);
}

pub fn restore(session: &crate::settings::Session, marks: &mut Marks, watches: &mut Vec<String>) {
    let before: Vec<PathBuf> = std::mem::take(&mut marks.files).into_iter().map(|f| f.0).collect();
    marks.folder = session.folder.clone();
    *watches = marks.folder.as_ref().and_then(|f| session.watches.get(f)).cloned().unwrap_or_default();
    marks.functions = marks.folder.as_ref().and_then(|f| session.function_breakpoints.get(f)).cloned().unwrap_or_default();
    marks.functions_changed = true;
    marks.files = marks.folder.as_ref().and_then(|f| session.breakpoints.get(f)).map(|m| m.clone().into_iter().collect()).unwrap_or_default();
    marks.changed = marks.files.iter().map(|f| f.0.clone()).collect();
    for path in before {
        if !marks.changed.iter().any(|c| same(c, &path)) {
            marks.changed.push(path);
        }
    }
}

pub fn source_breakpoints(path: &Path, list: &[Breakpoint]) -> Value {
    let sent: Vec<Value> = list
        .iter()
        .filter(|b| b.enabled)
        .map(|b| {
            let mut item = json!({"line": b.line + 1});
            for (key, text) in [("condition", &b.condition), ("hitCondition", &b.hit), ("logMessage", &b.log)] {
                if !text.trim().is_empty() {
                    item[key] = json!(text.trim());
                }
            }
            item
        })
        .collect();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    json!({"source": {"name": name, "path": path.to_string_lossy()}, "breakpoints": sent, "sourceModified": false})
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub name: String,
    pub kind: String,
    pub request: String,
    pub pre_launch_task: Option<String>,
    pub raw: Map<String, Value>,
    pub folder: Option<PathBuf>,
    pub source: PathBuf,
    pub inputs: Vec<inputs::Input>,
    pub secrets: Vec<String>,
}

pub fn parse_launch(text: &str) -> Result<Vec<Config>, String> {
    let value = crate::jsonc::parse(text).map_err(|e| format!("launch.json could not be read: {e}"))?;
    let inputs = inputs::parse(&value["inputs"]);
    let configs = value["configurations"].as_array().into_iter().flatten().filter_map(|item| {
        let mut raw = item.as_object()?.clone();
        for os in ["windows", "osx", "linux"] {
            if let Some(Value::Object(over)) = raw.remove(os).filter(|_| os == crate::tasks::os_key()) {
                raw.extend(over);
            }
        }
        let text = |key: &str| raw.get(key).and_then(Value::as_str).map(str::to_owned);
        Some(Config {
            name: text("name").unwrap_or_else(|| "Unnamed".into()),
            kind: text("type").unwrap_or_default(),
            request: text("request").unwrap_or_else(|| "launch".into()),
            pre_launch_task: text("preLaunchTask"),
            raw,
            folder: None,
            source: PathBuf::new(),
            inputs: inputs.clone(),
            secrets: vec![],
        })
    });
    Ok(configs.collect())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Compound {
    pub name: String,
    pub configurations: Vec<String>,
    pub stop_all: bool,
    pub pre_launch_task: Option<String>,
    pub source: PathBuf,
}

pub fn parse_compounds(text: &str) -> Vec<Compound> {
    let Ok(value) = crate::jsonc::parse(text) else { return vec![] };
    let compounds = value["compounds"].as_array().into_iter().flatten().map(|item| Compound {
        name: item["name"].as_str().unwrap_or("Unnamed").to_owned(),
        configurations: item["configurations"].as_array().into_iter().flatten().filter_map(|c| c.as_str().or(c["name"].as_str())).map(str::to_owned).collect(),
        stop_all: item["stopAll"] == true,
        pre_launch_task: item["preLaunchTask"].as_str().map(str::to_owned),
        source: PathBuf::new(),
    });
    compounds.collect()
}

fn launch_configs(texts: &[(PathBuf, String, String, PathBuf)]) -> (Vec<Config>, Vec<Compound>, Option<String>) {
    let (mut configs, mut compounds, mut error) = (vec![], vec![], None);
    for (folder, tag, text, source) in texts {
        match parse_launch(text) {
            Ok(found) => {
                configs.extend(found.into_iter().map(|c| (Config { folder: Some(folder.clone()), source: source.clone(), ..c }, tag)));
                compounds.extend(parse_compounds(text).into_iter().map(|c| (Compound { source: source.clone(), ..c }, folder)));
            }
            Err(e) => error = error.or(Some(e)),
        }
    }
    if error.is_some() {
        return (vec![], vec![], error);
    }
    let clash = |name: &str| texts.len() > 1 && configs.iter().filter(|(c, _)| c.name == name).count() > 1;
    let shown = |c: &Config, tag: &str| if clash(&c.name) { format!("{} ({tag})", c.name) } else { c.name.clone() };
    let compounds = compounds.into_iter().map(|(c, folder)| {
        let find = |name: &String| configs.iter().find(|(x, _)| x.name == *name && x.folder.as_ref() == Some(folder)).or_else(|| configs.iter().find(|(x, _)| x.name == *name));
        Compound { configurations: c.configurations.iter().map(|name| find(name).map_or(name.clone(), |(x, tag)| shown(x, tag))).collect(), ..c }
    });
    let compounds = compounds.collect();
    let named = configs.iter().map(|(c, tag)| Config { name: shown(c, tag), ..c.clone() });
    (named.collect(), compounds, None)
}

const UNKNOWN: [&str; 5] = ["${command:", "${lineNumber}", "${columnNumber}", "${selectedText}", "${defaultBuildTask}"];

fn substitute(value: &mut Value, vars: &Vars, answers: &inputs::Answers) -> Result<(), String> {
    match value {
        Value::String(text) => {
            *text = crate::tasks::substitute(text, vars)?;
            let left = text.match_indices("${").map(|(at, _)| &text[at..]).find(|rest| UNKNOWN.iter().any(|u| rest.starts_with(u)) && !procs::pick(rest));
            if let Some(rest) = left {
                return Err(format!("Halo cannot fill in {}", &rest[..rest.find('}').map_or(rest.len(), |end| end + 1)]));
            }
            *text = inputs::fill(text, answers)?;
            Ok(())
        }
        Value::Array(items) => items.iter_mut().try_for_each(|item| substitute(item, vars, answers)),
        Value::Object(map) => map.iter_mut().try_for_each(|(key, item)| {
            if let (true, Value::Object(env)) = (key == "env", &mut *item) {
                return env.values_mut().try_for_each(|item| substitute(item, vars, answers));
            }
            let Some((text, name)) = item.as_str().and_then(|text| Some((text, inputs::first(text)?))) else { return substitute(item, vars, answers) };
            if key == "command" || key == "miDebuggerArgs" {
                return Err(format!("${{{name}}} is part of \"{key}\", which is read as a command line. Put it in \"args\" instead."));
            }
            if !inputs::list_key(key) {
                return substitute(item, vars, answers);
            }
            *item = json!(inputs::words(text));
            substitute(item, vars, answers)
        }),
        _ => Ok(()),
    }
}

fn parse_env(text: &str) -> Vec<(String, String)> {
    let entry = |line: &str| {
        let line = line.trim();
        let (key, value) = line.strip_prefix("export ").unwrap_or(line).split_once('=').filter(|_| !line.starts_with('#'))?;
        let value = value.trim();
        let quoted = |mark: char| value.strip_prefix(mark).and_then(|rest| rest.split_once(mark)).map(|(inner, _)| inner);
        let value = match (quoted('"'), quoted('\'')) {
            (Some(inner), _) => inner.replace("\\n", "\n"),
            (_, Some(inner)) => inner.to_owned(),
            _ => value.split(" #").next().unwrap_or_default().trim_end().to_owned(),
        };
        Some((key.trim().to_owned(), value)).filter(|(key, _)| !key.is_empty())
    };
    text.trim_start_matches('\u{feff}').lines().filter_map(entry).collect()
}

fn read_env_files(raw: &mut Map<String, Value>, folder: &Path) -> Result<(), String> {
    let files: Vec<PathBuf> = match raw.remove("envFile") {
        Some(Value::String(file)) if !file.is_empty() => vec![folder.join(file)],
        Some(Value::Array(files)) => files.iter().filter_map(Value::as_str).map(|f| folder.join(f)).collect(),
        _ => return Ok(()),
    };
    let mut found = BTreeMap::new();
    for file in files {
        match std::fs::read_to_string(&file) {
            Ok(text) => found.extend(parse_env(&text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => ui::notify(format!("The envFile {} was not found, so its variables are not set.", file.display())),
            Err(e) => return Err(format!("the envFile {} could not be read: {e}", file.display())),
        }
    }
    match raw.entry("env").or_insert(Value::Null) {
        Value::Array(list) => {
            let known = |key: &str| list.iter().filter_map(Value::as_str).any(|e| e.split('=').next() == Some(key));
            let fresh: Vec<Value> = found.iter().filter(|(key, _)| !known(key)).map(|(key, value)| json!(format!("{key}={value}"))).collect();
            list.extend(fresh);
        }
        Value::Object(map) => found.into_iter().for_each(|(key, value)| _ = map.entry(key).or_insert(Value::String(value))),
        env => *env = json!(found),
    }
    Ok(())
}

impl Config {
    fn resolve(&self, vars: &Vars, answers: &inputs::Answers) -> Result<Config, String> {
        let mut raw = Value::Object(self.raw.clone());
        let failed = |error: String| format!("\"{}\" was not started: {error}", self.name);
        substitute(&mut raw, vars, answers).map_err(failed)?;
        let Value::Object(mut raw) = raw else { unreachable!() };
        read_env_files(&mut raw, &vars.workspace).map_err(failed)?;
        let pre_launch_task = raw.get("preLaunchTask").and_then(Value::as_str).map(str::to_owned);
        let secrets = self.inputs.iter().filter(|i| i.secret()).filter_map(|i| answers.get(&i.name())).filter(|s| !s.is_empty()).cloned().collect();
        Ok(Config { raw, pre_launch_task, secrets, ..self.clone() })
    }

    fn hide(&self, text: String) -> String {
        self.secrets.iter().fold(text, |text, secret| text.replace(secret, "***"))
    }

    fn post_task(&self) -> Option<&str> {
        self.raw.get("postDebugTask").and_then(Value::as_str).filter(|t| !t.is_empty())
    }
}

pub fn launch_path(folder: &Path) -> PathBuf {
    folder.join(".vscode").join("launch.json")
}

fn template(folder: &Path, file: Option<&Path>) -> Value {
    let ext = file.and_then(|f| f.extension()).map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let exe = std::env::consts::EXE_SUFFIX;
    let crate_name = folder.file_name().unwrap_or_default().to_string_lossy();
    match ext.as_str() {
        "py" => json!({"type": "debugpy", "request": "launch", "name": "Python: Current File", "program": "${file}", "console": "integratedTerminal", "cwd": "${workspaceFolder}"}),
        "go" => json!({"type": "go", "request": "launch", "name": "Go: Launch Package", "mode": "debug", "program": "${fileDirname}"}),
        "rs" => json!({"type": "lldb", "request": "launch", "name": "Rust: Debug", "program": format!("${{workspaceFolder}}/target/debug/{crate_name}{exe}"), "args": [], "cwd": "${workspaceFolder}"}),
        "c" | "cc" | "cpp" | "cxx" | "h" | "hpp" | "zig" => {
            json!({"type": "lldb-dap", "request": "launch", "name": "Debug Program", "program": format!("${{fileDirname}}/${{fileBasenameNoExtension}}{exe}"), "args": [], "cwd": "${workspaceFolder}"})
        }
        _ => json!({"type": "gdb", "request": "launch", "name": "Debug Program", "program": format!("${{fileDirname}}/${{fileBasenameNoExtension}}{exe}"), "args": [], "cwd": "${workspaceFolder}"}),
    }
}

pub fn add_configuration(folder: &Path, file: Option<&Path>) -> Result<PathBuf, String> {
    let path = launch_path(folder);
    let entry = serde_json::to_string_pretty(&template(folder, file)).unwrap_or_default().replace('\n', "\n    ");
    let text = match crate::jsonc::load(&path)? {
        Some(text) => {
            let at = crate::jsonc::list_start(&text, "configurations").ok_or("launch.json has no \"configurations\" list to add to.")?;
            let tail = if text[at..].trim_start().starts_with(']') { "\n  " } else { "," };
            format!("{}\n    {entry}{tail}{}", &text[..at], &text[at..])
        }
        None => format!("{{\n  \"version\": \"0.2.0\",\n  \"configurations\": [\n    {entry}\n  ]\n}}\n"),
    };
    crate::jsonc::write(&path, &text)?;
    Ok(path)
}

const LONGEST: usize = 64 * 1024;
const LEVELS: usize = 50;
const ROWS: usize = 1000;

#[derive(Default)]
pub struct Console {
    pub active: bool,
    pub shown: bool,
    lines: Vec<(String, String)>,
    heights: (f32, f32, Vec<f32>),
    input: String,
    history: Vec<String>,
    at: Option<usize>,
    submitted: Vec<String>,
}

impl Console {
    fn begin(&mut self, name: &str) {
        (self.active, self.shown) = (true, true);
        self.lines.clear();
        self.heights.2.clear();
        self.push("console", &format!("Starting {name}\n"));
    }

    pub fn push(&mut self, category: &str, text: &str) {
        self.tagged("", category, text);
    }

    fn tagged(&mut self, tag: &str, category: &str, text: &str) {
        let head = if tag.is_empty() { String::new() } else { format!("[{tag}] ") };
        let last = if tag.is_empty() { self.lines.len().checked_sub(1) } else { self.lines.iter().rposition(|l| l.1.starts_with(&head)) };
        match last.filter(|&i| self.lines[i].0 == category && !self.lines[i].1.ends_with('\n') && self.lines[i].1.len() < LONGEST) {
            Some(i) => {
                self.lines[i].1.push_str(text);
                self.heights.2.get_mut(i).into_iter().for_each(|h| *h = 0.0);
            }
            None => self.lines.push((category.to_owned(), head + text)),
        }
        let extra = self.lines.len().saturating_sub(5000);
        self.lines.drain(..extra);
        self.heights.2.drain(..extra.min(self.heights.2.len()));
    }

    #[cfg(test)]
    fn text(&self) -> String {
        self.lines.iter().map(|l| l.1.as_str()).collect()
    }

    pub fn ui(&mut self, ui: &mut Ui, body: Rect, theme: &Theme, font_size: f32) {
        let font = FontId::monospace(font_size);
        let input_h = if self.active { 30.0 } else { 0.0 };
        let list = body.shrink2(vec2(14.0, 4.0)).with_max_y(body.bottom() - input_h);
        ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
            ScrollArea::vertical().id_salt("debug_console").auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                let selecting = ui.ctx().with_plugin(|s: &mut egui::text_selection::LabelSelectionState| s.has_selection()).unwrap_or(false);
                let (width, clip) = (ui.available_width(), ui.clip_rect());
                if (self.heights.0, self.heights.1) != (width, font_size) {
                    self.heights = (width, font_size, vec![]);
                }
                self.heights.2.resize(self.lines.len(), 0.0);
                for ((category, text), height) in self.lines.iter().zip(&mut self.heights.2) {
                    let row = Rect::from_min_size(ui.cursor().min, vec2(width, *height));
                    if *height > 0.0 && !selecting && !row.intersects(clip) {
                        ui.allocate_space(row.size());
                        continue;
                    }
                    let color = match category.as_str() {
                        "stderr" => theme.error,
                        "important" => theme.warning,
                        "console" => theme.text_dim,
                        "input" => theme.accent,
                        _ => theme.text,
                    };
                    *height = ui.add(egui::Label::new(RichText::new(text.trim_end_matches('\n')).font(font.clone()).color(color)).wrap()).rect.height();
                }
            });
        });
        if !self.active {
            return;
        }
        let line = Rect::from_min_max(pos2(body.left(), body.bottom() - input_h), body.max);
        ui.painter().hline(line.x_range(), line.top(), Stroke::new(1.0, theme.border));
        let id = Id::new("debug_console_input");
        ui::recall(ui, id, &self.history, &mut self.at, &mut self.input);
        ui.painter().text(pos2(line.left() + 14.0, line.center().y), Align2::LEFT_CENTER, icons::CARET_RIGHT, FontId::proportional(ui::BODY), theme.accent);
        let edit = TextEdit::singleline(&mut self.input).id(id).font(font).hint_text("Evaluate an expression").frame(egui::Frame::NONE).desired_width(f32::INFINITY);
        let resp = ui.put(line.shrink2(vec2(14.0, 6.0)).with_min_x(line.left() + 30.0), edit);
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let text = std::mem::take(&mut self.input);
            if !text.trim().is_empty() {
                self.history.retain(|h| *h != text);
                self.history.push(text.clone());
                self.push("input", &format!("> {text}\n"));
                self.submitted.push(text);
            }
            self.at = None;
            resp.request_focus();
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Starting,
    Running,
    Stopped,
}

#[derive(Clone, Debug)]
struct Frame {
    id: i64,
    name: String,
    path: Option<PathBuf>,
    line: usize,
    column: usize,
    ip: Option<String>,
}

#[derive(Clone, Debug)]
struct Var {
    name: String,
    value: String,
    kind: String,
    reference: i64,
    expensive: bool,
    memory: Option<String>,
    indexed: usize,
    expression: Option<String>,
}

fn vars(list: &Value, key: &str) -> Vec<Var> {
    let items = list[key].as_array().map_or(&[] as &[Value], Vec::as_slice);
    let text = |item: &Value, key: &str| item[key].as_str().unwrap_or_default().to_owned();
    let var = |item: &Value| Var {
        name: text(item, "name"),
        value: text(item, "value"),
        kind: text(item, "type"),
        reference: item["variablesReference"].as_i64().unwrap_or(0),
        expensive: item["expensive"] == true,
        memory: item["memoryReference"].as_str().map(str::to_owned),
        indexed: item["indexedVariables"].as_u64().unwrap_or(0) as usize,
        expression: item["evaluateName"].as_str().filter(|e| !e.is_empty()).map(str::to_owned),
    };
    items.iter().map(var).collect()
}

enum Want {
    Initialize,
    Launch,
    Breakpoints(PathBuf),
    Functions(Vec<String>),
    DataInfo(String),
    Data(Vec<String>),
    Plain(String),
    Threads,
    Stack(usize),
    Scopes(i64),
    Variables(i64, usize),
    Watch(String),
    Repl,
    Hover(String),
    SetVariable(i64, String),
    Run,
    RunTo(i64, usize),
    GotoTargets(i64),
    Goto,
    Disconnect,
    Restart,
    Disassemble(String),
    ReadMemory(String),
    MemoryAt(String),
    Array(u64, u64, array::Ask),
}

struct Live {
    client: dap::Client,
    config: Config,
    no_debug: bool,
    caps: Value,
    state: State,
    reason: String,
    threads: Vec<(i64, String)>,
    thread: Option<i64>,
    frames: Vec<Frame>,
    frame: usize,
    more_frames: bool,
    scopes: Vec<Var>,
    children: HashMap<i64, Vec<Var>>,
    shown: HashMap<i64, usize>,
    asked: HashSet<i64>,
    watch: HashMap<String, Result<String, String>>,
    wants: HashMap<i64, Want>,
    function_status: HashMap<String, Verification>,
    data: Vec<DataBreakpoint>,
    configured: bool,
    stopping: u8,
    exited: bool,
    restart: bool,
    temporary: Option<(PathBuf, usize)>,
    id: u64,
    epoch: u64,
    group: Option<String>,
    place: Option<(PathBuf, usize)>,
}

impl Live {
    fn shown_state(&self) -> &'static str {
        match self.state {
            State::Starting => "starting",
            State::Running => "running",
            State::Stopped => "paused",
        }
    }

    fn ask(&mut self, command: &str, args: Value, want: Want) {
        let request = self.client.request(command, args);
        self.wants.insert(request, want);
    }

    fn can(&self, capability: &str) -> bool {
        self.caps[capability] == true
    }

    fn frame_id(&self) -> Option<i64> {
        self.frames.get(self.frame).map(|f| f.id).filter(|_| self.state == State::Stopped)
    }

    fn evaluate(&mut self, expression: &str, context: &str, want: Want) {
        let mut args = json!({"expression": expression, "context": context});
        if let Some(frame) = self.frame_id() {
            args["frameId"] = json!(frame);
        }
        self.ask("evaluate", args, want);
    }

    fn watch_all(&mut self, watches: &[String]) {
        self.watch.clear();
        if self.state != State::Stopped {
            return;
        }
        for expression in watches {
            self.evaluate(expression, "watch", Want::Watch(expression.clone()));
        }
    }

    fn select(&mut self, index: usize, watches: &[String], marks: &mut Marks, cmds: &mut Vec<Command>) {
        self.place = None;
        marks.inline.clear();
        marks.stopped = None;
        marks.cursor = self.cursor_commands();
        self.wants.retain(|_, w| !matches!(w, Want::Scopes(_) | Want::Variables(..) | Want::SetVariable(..)));
        self.frame = index;
        (self.scopes, self.children, self.asked, self.shown) = (vec![], HashMap::new(), HashSet::new(), HashMap::new());
        let Some(frame) = self.frames.get(index).cloned() else { return };
        marks.hover = None;
        if let Some(path) = frame.path.filter(|p| p.is_file()) {
            self.place = Some((path.clone(), frame.line.saturating_sub(1)));
            marks.stopped.clone_from(&self.place);
            cmds.extend([Command::OpenPath(path), Command::GoTo(frame.line.max(1), frame.column.max(1))]);
        }
        self.ask("scopes", json!({"frameId": frame.id}), Want::Scopes(frame.id));
        self.watch_all(watches);
    }

    fn focus_marks(&self, marks: &mut Marks) {
        marks.stopped.clone_from(&self.place);
        marks.cursor = self.cursor_commands();
        self.refresh_inline(marks);
        marks.hover = None;
    }

    fn running(&mut self, marks: Option<&mut Marks>) {
        self.wants.retain(|_, w| !matches!(w, Want::Threads | Want::Stack(_) | Want::Scopes(_) | Want::Variables(..) | Want::SetVariable(..)
            | Want::Run | Want::RunTo(..) | Want::GotoTargets(_) | Want::Goto));
        self.state = State::Running;
        self.clear_frames();
        self.watch.clear();
        if let Some(marks) = marks {
            self.focus_marks(marks);
        }
    }

    fn clear_frames(&mut self) {
        (self.frames, self.scopes, self.children, self.asked, self.shown) = (vec![], vec![], HashMap::new(), HashSet::new(), HashMap::new());
        (self.more_frames, self.place) = (false, None);
    }

    fn arguments(&self) -> Value {
        let mut args = Value::Object(self.config.raw.clone());
        if self.no_debug {
            args["noDebug"] = json!(true);
        }
        args
    }

    fn values_changed(&mut self, watches: &[String]) {
        self.epoch += 1;
        self.asked.clear();
        self.watch_all(watches);
    }

    fn send_breakpoints(&mut self, path: &Path, list: &[Breakpoint]) {
        let list = if self.no_debug { &[] } else { list };
        let mut args = source_breakpoints(path, list);
        if let Some((_, line)) = self.temporary.as_ref().filter(|(p, _)| same(p, path)) {
            args = cursor::with_cursor(args, *line).0;
        }
        self.ask("setBreakpoints", args, Want::Breakpoints(path.to_path_buf()));
    }

    fn stack(&mut self, thread: i64) {
        let start = self.frames.len();
        self.ask("stackTrace", json!({"threadId": thread, "startFrame": start, "levels": LEVELS}), Want::Stack(start));
    }

    fn pick_thread(&mut self, thread: i64) {
        self.wants.retain(|_, w| !matches!(w, Want::Stack(_) | Want::Scopes(_) | Want::Variables(..) | Want::SetVariable(..)));
        self.clear_frames();
        self.thread = Some(thread);
        self.stack(thread);
    }

    fn send_filters(&mut self, filters: &[(String, String, bool)]) {
        let known = self.caps["exceptionBreakpointFilters"].as_array().map_or(&[] as &[Value], Vec::as_slice);
        let on: Vec<&str> = filters.iter().filter(|f| f.2 && !self.no_debug && known.iter().any(|k| k["filter"] == f.0.as_str())).map(|f| f.0.as_str()).collect();
        self.ask("setExceptionBreakpoints", json!({"filters": on}), Want::Plain("setExceptionBreakpoints".into()));
    }

    fn configure(&mut self, marks: &mut Marks, filters: &[(String, String, bool)]) {
        for (path, list) in marks.files.clone() {
            if list.iter().any(|b| b.enabled) && !self.no_debug {
                self.send_breakpoints(&path, &list);
            }
        }
        marks.changed.clear();
        self.send_functions(&marks.functions);
        if !filters.is_empty() {
            self.send_filters(filters);
        }
        if self.can("supportsConfigurationDoneRequest") {
            self.ask("configurationDone", json!({}), Want::Plain("configurationDone".into()));
        }
        self.configured = true;
    }

    fn fetch(&mut self, expanded: &HashSet<String>, inline: bool) {
        fn walk(children: &HashMap<i64, Vec<Var>>, vars: &[Var], prefix: &str, expanded: &HashSet<String>, wanted: &mut Vec<(i64, usize)>) {
            for var in vars.iter().filter(|v| v.reference > 0) {
                let path = format!("{prefix}/{}", var.name);
                if expanded.contains(&path) {
                    wanted.push((var.reference, var.indexed));
                    if let Some(found) = children.get(&var.reference) {
                        walk(children, found, &path, expanded, wanted);
                    }
                }
            }
        }
        let mut wanted = vec![];
        walk(&self.children, &self.scopes, "", expanded, &mut wanted);
        if inline {
            wanted.extend(self.scopes.iter().filter(|s| !s.expensive && s.reference > 0).map(|s| (s.reference, s.indexed)));
        }
        for (reference, indexed) in wanted {
            if self.asked.insert(reference) {
                let args = match indexed > ROWS {
                    true => json!({"variablesReference": reference, "start": 0, "count": ROWS}),
                    false => json!({"variablesReference": reference}),
                };
                self.ask("variables", args, Want::Variables(reference, 0));
            }
        }
    }

    fn show_more(&mut self, reference: i64, indexed: usize) {
        let shown = self.shown.entry(reference).or_insert(ROWS);
        *shown += ROWS;
        let (shown, held) = (*shown, self.children.get(&reference).map_or(0, Vec::len));
        if held < shown.min(indexed) {
            self.ask("variables", json!({"variablesReference": reference, "start": held, "count": ROWS}), Want::Variables(reference, held));
        }
    }
}

pub struct Env<'a> {
    pub folder: Option<&'a Path>,
    pub workspace: &'a Workspace,
    pub file: Option<PathBuf>,
    pub cursor_line: Option<usize>,
    pub settings: &'a Settings,
    pub marks: &'a mut Marks,
    pub bottom: &'a mut BottomPanel,
    pub tasks: &'a mut Tasks,
    pub panel: &'a mut bool,
    pub cmds: &'a mut Vec<Command>,
    pub ctx: &'a egui::Context,
}

struct Dialog {
    path: PathBuf,
    line: usize,
    ask: Ask,
    texts: [String; 3],
    focus: bool,
}

enum Editing {
    Watch(Option<usize>, String),
    FunctionName(String),
    FunctionCondition(String, Ask, String),
    PickData(u64),
    Value(i64, String, String),
}

#[derive(Clone)]
struct Start {
    config: Config,
    no_debug: bool,
    group: Option<String>,
    built: bool,
}

struct Pending {
    task: String,
    starts: Vec<Start>,
    done: std::sync::mpsc::Receiver<Outcome>,
}

type Picking = (Vec<Start>, Option<std::sync::mpsc::Receiver<Vec<procs::Process>>>);

type LaunchFile = (Option<SystemTime>, PathBuf);

pub struct Debug {
    configs: Vec<Config>,
    error: Option<String>,
    present: bool,
    untrusted: bool,
    fallback: Option<PathBuf>,
    stamp: (Option<PathBuf>, (u64, Vec<LaunchFile>), f64),
    selected: String,
    live: Vec<Live>,
    focus: usize,
    next: u64,
    compounds: Vec<Compound>,
    pending: Vec<Pending>,
    pub watches: Vec<String>,
    filters: Vec<(String, String, bool)>,
    chosen: HashMap<String, bool>,
    open: [bool; 4],
    expanded: HashSet<String>,
    editing: Option<Editing>,
    dialog: Option<Dialog>,
    confirm_clear: bool,
    views: views::Views,
    picking: Option<Picking>,
    asking: Option<inputs::Asking>,
    choices: Option<Vec<crate::search::Choice>>,
}

impl Default for Debug {
    fn default() -> Self {
        Self {
            configs: vec![],
            error: None,
            present: false,
            untrusted: false,
            fallback: None,
            stamp: (None, Default::default(), f64::NEG_INFINITY),
            selected: String::new(),
            live: vec![],
            focus: 0,
            next: 0,
            compounds: vec![],
            pending: vec![],
            watches: vec![],
            filters: vec![],
            chosen: HashMap::new(),
            open: [true; 4],
            expanded: HashSet::new(),
            editing: None,
            dialog: None,
            confirm_clear: false,
            views: Default::default(),
            picking: None,
            asking: None,
            choices: None,
        }
    }
}

fn terminal_command(args: &Value) -> Result<Vec<String>, String> {
    let list: Vec<String> = args["args"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    match list.split_first() {
        Some((program, rest)) if cfg!(windows) && crate::shell::batch(program) => {
            let rest = rest.iter().map(|arg| crate::shell::batch_argument(arg));
            crate::docker::native(vec![program.clone()]).into_iter().map(Ok).chain(rest).collect()
        }
        _ => Ok(crate::docker::native(list)),
    }
}

fn run_in_terminal(args: &Value, env: &mut Env) -> Result<Value, String> {
    let list = terminal_command(args)?;
    let (program, rest) = list.split_first().ok_or("runInTerminal was sent without a command.")?;
    let vars: Vec<(String, String)> = args["env"].as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect();
    let cwd = args["cwd"].as_str().filter(|c| !c.is_empty()).map(PathBuf::from).or_else(|| env.folder.map(Path::to_path_buf));
    let title = args["title"].as_str().unwrap_or("Debug");
    let pid = env.bottom.launch(title, program, rest, cwd.as_deref(), &vars, env.ctx)?;
    *env.panel = true;
    Ok(pid.map_or(json!({}), |pid| json!({"processId": pid})))
}

fn not_trusted(folder: &Path) {
    ui::notify(format!("{} is not trusted, so nothing was started in it.", folder.display()));
}

fn adapter_command(command: &str, found: impl Fn(&str) -> bool) -> Vec<String> {
    let mut parts = crate::lsp::split_command(command);
    if let Some(program) = parts.first_mut().filter(|p| *p == "python" && !found("python") && found("python3")) {
        *program = "python3".into();
    }
    parts
}

impl Debug {
    pub fn active(&self) -> bool {
        !self.live.is_empty()
    }

    pub fn paused(&self) -> bool {
        self.live.get(self.focus).is_some_and(|l| l.state == State::Stopped)
    }

    fn tag(&self, index: usize) -> String {
        if self.live.len() > 1 { self.live[index].config.name.clone() } else { String::new() }
    }

    fn focus_on(&mut self, index: usize, marks: &mut Marks, cmds: &mut Vec<Command>) {
        self.focus = index;
        let live = &self.live[index];
        live.focus_marks(marks);
        let Some(frame) = live.frames.get(live.frame) else { return };
        if let Some(path) = frame.path.clone().filter(|p| p.is_file()) {
            cmds.extend([Command::OpenPath(path), Command::GoTo(frame.line.max(1), frame.column.max(1))]);
        }
    }

    fn reload(&mut self, workspace: &Workspace, folder: Option<&Path>, now: f64, force: bool) {
        if !force && self.stamp.0.as_deref() == folder && now - self.stamp.2 < 1.0 {
            return;
        }
        let multi = workspace.is_multi();
        let roots: Vec<(PathBuf, String)> = match multi {
            true => workspace.roots().into_iter().zip(workspace.names()).collect(),
            false => folder.map(|f| (f.to_path_buf(), String::new())).into_iter().collect(),
        };
        let file = workspace.file.clone().filter(|_| multi);
        let files = roots.iter().map(|(r, _)| launch_path(r)).chain(file.clone());
        let read = (crate::trust::generation(), files.map(|p| (std::fs::metadata(&p).and_then(|m| m.modified()).ok(), p)).collect());
        let unchanged = self.stamp.0.as_deref() == folder && self.stamp.1 == read && self.stamp.2 > f64::NEG_INFINITY;
        self.stamp = (folder.map(Path::to_path_buf), read, now);
        if unchanged {
            return;
        }
        let (mut texts, mut unread) = (vec![], None);
        let (trusted, held): (Vec<_>, Vec<_>) = roots.into_iter().partition(|(root, _)| crate::trust::trusted(root));
        for (root, tag) in trusted {
            let path = launch_path(&root);
            match std::fs::read_to_string(&path) {
                Ok(text) => texts.push((root, tag, text, path)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => unread = Some((format!("{} could not be read: {e}", path.display()), path)),
            }
        }
        let shared = file.as_ref().and_then(|f| Workspace::open(f).ok()).unwrap_or_else(|| workspace.clone());
        if let (true, Some(launch), Some(first)) = (multi, shared.section("launch"), workspace.first().filter(|f| crate::trust::trusted(f))) {
            texts.push((first, "workspace".into(), launch.to_string(), file.unwrap_or_default()));
        }
        self.present = !texts.is_empty() || unread.is_some();
        self.untrusted = !self.present && held.iter().any(|(root, _)| launch_path(root).exists());
        (self.configs, self.compounds, self.error) = launch_configs(&texts);
        let broken = || texts.iter().find(|t| parse_launch(&t.2).is_err()).or(texts.first()).map(|t| t.3.clone());
        self.fallback = unread.as_ref().map(|u| u.1.clone()).or_else(broken);
        self.error = self.error.take().or(unread.map(|u| u.0));
        if self.error.is_none() && !self.configs.iter().any(|c| c.name == self.selected) && !self.compounds.iter().any(|c| c.name == self.selected) {
            self.selected = self.configs.first().map(|c| c.name.clone()).unwrap_or_default();
        }
    }

    fn start(&mut self, no_debug: bool, env: &mut Env) {
        if self.asking.is_some() {
            return;
        }
        let now = env.ctx.input(|i| i.time);
        self.picking = None;
        self.reload(env.workspace, env.folder, now, true);
        let Some(folder) = env.folder.filter(|_| self.present) else { return env.cmds.push(Command::RunFile) };
        if let Some(error) = self.error.as_ref().filter(|_| self.configs.is_empty()) {
            return ui::notify(error.clone());
        }
        let compound = self.compounds.iter().find(|c| c.name == self.selected && !self.configs.iter().any(|x| x.name == c.name)).cloned();
        let mut names = match &compound {
            Some(compound) => compound.configurations.clone(),
            None => match self.configs.iter().find(|c| c.name == self.selected).or(self.configs.first()) {
                Some(config) => vec![config.name.clone()],
                None => return ui::notify("launch.json has no configurations. Use Debug: Add Configuration... to add one."),
            },
        };
        let busy = |name: &String| self.live.iter().any(|l| l.stopping == 0 && l.config.name == *name) || self.pending.iter().any(|p| p.starts.iter().any(|s| s.config.name == *name));
        if !names.is_empty() && names.iter().all(busy) {
            return ui::notify(format!("{} is already running. Stop or restart it first.", names.join(", ")));
        }
        names.retain(|name| !busy(name));
        let missing: Vec<&str> = names.iter().filter(|n| !self.configs.iter().any(|c| c.name == **n)).map(String::as_str).collect();
        if let Some(compound) = compound.as_ref().filter(|_| !missing.is_empty()) {
            return ui::notify_error(format!("Compound \"{}\" names configurations that launch.json does not have: {}", compound.name, missing.join(", ")));
        }
        let group = compound.as_ref().filter(|c| c.stop_all).map(|c| c.name.clone());
        let job = |c: &Config| {
            let vars = Vars { workspace: c.folder.clone().unwrap_or_else(|| folder.to_path_buf()), file: env.file.clone(), all: env.workspace.clone() };
            inputs::Job { config: c.clone(), vars }
        };
        let jobs: Vec<inputs::Job> = names.iter().filter_map(|n| self.configs.iter().find(|c| c.name == *n)).map(job).collect();
        if let Some(job) = jobs.iter().find(|job| !crate::trust::trusted(&job.vars.workspace)) {
            return not_trusted(&job.vars.workspace);
        }
        let setting = |c: &Config, name: &str| crate::layers::lookup(c.folder.as_deref().or(Some(folder)), name);
        match inputs::Asking::new(jobs, no_debug, group, compound.and_then(|c| c.pre_launch_task), setting) {
            Ok(asking) if asking.done() => self.answered(asking, env),
            Ok(asking) => self.asking = Some(asking),
            Err(error) => ui::notify(error),
        }
    }

    fn answered(&mut self, asking: inputs::Asking, env: &mut Env) {
        let start = |job: &inputs::Job| {
            let config = job.config.resolve(&job.vars, &asking.answers(&job.config))?;
            Ok(Start { config, no_debug: asking.no_debug, group: asking.group.clone(), built: false })
        };
        let starts = match asking.jobs.iter().map(start).collect::<Result<Vec<_>, String>>() {
            Ok(starts) => starts,
            Err(error) => return ui::notify(error),
        };
        match asking.task {
            Some(task) => self.run_first(task, starts, env),
            None => self.launch(starts, env),
        }
    }

    pub fn masked(&self) -> bool {
        self.asking.as_ref().is_some_and(inputs::Asking::masked)
    }

    fn ask_inputs(&mut self, theme: &Theme, env: &mut Env) {
        let Some(mut asking) = self.asking.take() else { return };
        match asking.ui(env.ctx, theme) {
            true => {}
            false if asking.done() => self.answered(asking, env),
            false => self.asking = Some(asking),
        }
    }

    fn run_first(&mut self, task: String, starts: Vec<Start>, env: &mut Env) {
        if let Some(waiting) = self.pending.iter_mut().find(|p| p.task == task) {
            return waiting.starts.extend(starts);
        }
        match env.tasks.run_label(&task, env.workspace, env.file.clone(), env.settings, env.bottom, env.ctx) {
            Ok(done) => self.pending.push(Pending { task, starts, done }),
            Err(error) => ui::notify(format!("The task \"{task}\" did not start, so debugging did not start: {error}")),
        }
    }

    fn launch(&mut self, mut starts: Vec<Start>, env: &mut Env) {
        let rest = starts.split_off(starts.iter().position(|s| s.config.raw.values().any(procs::wants)).unwrap_or(starts.len()));
        if !rest.is_empty() {
            self.picking = Some((rest, Some(procs::list(env.ctx))));
        }
        for start in starts {
            if let Some(task) = start.config.pre_launch_task.clone().filter(|_| !start.built) {
                self.run_first(task, vec![Start { built: true, ..start }], env);
                continue;
            }
            let count = self.live.len();
            self.begin(start.config, start.no_debug, env);
            if let Some(live) = self.live.get_mut(count) {
                live.group = start.group;
            }
        }
    }

    pub(crate) fn begin(&mut self, config: Config, no_debug: bool, env: &mut Env) {
        if let Some(folder) = config.folder.as_deref().or(env.folder).filter(|f| !crate::trust::trusted(f)) {
            return not_trusted(folder);
        }
        let client = match config.raw.get("debugServer").and_then(Value::as_u64) {
            Some(port) => dap::Client::connect(port as u16, env.ctx),
            None => {
                let Some(command) = env.settings.debug_adapters.get(&config.kind) else {
                    let text = format!("No debug adapter is set for type \"{}\". Add one under \"debug_adapters\" in settings.json.", config.kind);
                    return ui::notify(text);
                };
                let command = adapter_command(command, |name| crate::lsp::find_program(name).is_some());
                match dap::Client::spawn(&command, config.folder.as_deref().or(env.folder), env.ctx) {
                    Ok(client) => {
                        crate::output::log("Debug", format!("Started debug adapter: {}", command.join(" ")));
                        client
                    }
                    Err(error) => {
                        crate::output::log("Debug", format!("[error] {error}"));
                        return ui::notify(error);
                    }
                }
            }
        };
        let mut live = Live {
            client,
            config,
            no_debug,
            caps: Value::Null,
            state: State::Starting,
            reason: String::new(),
            threads: vec![],
            thread: None,
            frames: vec![],
            frame: 0,
            more_frames: false,
            scopes: vec![],
            children: HashMap::new(),
            shown: HashMap::new(),
            asked: HashSet::new(),
            watch: HashMap::new(),
            wants: HashMap::new(),
            function_status: HashMap::new(),
            data: vec![],
            configured: false,
            stopping: 0,
            exited: false,
            restart: false,
            temporary: None,
            id: self.next,
            epoch: 0,
            group: None,
            place: None,
        };
        self.next += 1;
        let args = json!({
            "clientID": "halo",
            "clientName": "Halo",
            "adapterID": live.config.kind,
            "locale": "en",
            "pathFormat": "path",
            "linesStartAt1": true,
            "columnsStartAt1": true,
            "supportsVariableType": true,
            "supportsVariablePaging": true,
            "supportsRunInTerminalRequest": true,
            "supportsMemoryReferences": true,
        });
        live.ask("initialize", args, Want::Initialize);
        let name = live.config.name.clone();
        if self.live.is_empty() {
            env.bottom.console.begin(&name);
            env.marks.reset(true);
        } else {
            env.bottom.console.tagged(&name, "console", &format!("Starting {name}\n"));
        }
        env.bottom.show_debug();
        *env.panel = true;
        live.focus_marks(env.marks);
        self.live.push(live);
        self.focus = self.live.len() - 1;
    }

    fn end(&mut self, index: usize, env: &mut Env) {
        if index >= self.live.len() {
            return;
        }
        let tag = self.tag(index);
        let was_focused = self.focus == index;
        let mut live = self.live.remove(index);
        live.clear_temporary(env.marks);
        env.marks.leave(live.id);
        if live.stopping < 2 {
            live.client.request("disconnect", json!({"restart": false, "terminateDebuggee": live.config.request == "launch"}));
        }
        if self.focus > index {
            self.focus -= 1;
        }
        self.focus = self.focus.min(self.live.len().saturating_sub(1));
        if self.live.is_empty() {
            env.marks.reset(false);
            env.bottom.console.active = false;
        } else if was_focused {
            self.live[self.focus].focus_marks(env.marks);
        }
        env.bottom.console.tagged(&tag, "console", "Debugging ended.\n");
        let after = live.config.post_task().map(str::to_owned);
        if live.restart {
            let start = Start { config: live.config.clone(), no_debug: live.no_debug, group: live.group.clone(), built: false };
            drop(live);
            return match after {
                Some(task) => self.run_first(task, vec![start], env),
                None => self.launch(vec![start], env),
            };
        }
        if let Some(task) = after
            && let Err(error) = env.tasks.run_label(&task, env.workspace, env.file.clone(), env.settings, env.bottom, env.ctx)
        {
            ui::notify(format!("postDebugTask \"{task}\": {error}"));
        }
        let Some(group) = live.group else { return };
        for at in 0..self.live.len() {
            if self.live[at].group.as_ref() == Some(&group) && self.live[at].stopping == 0 {
                self.stop(at, env);
            }
        }
    }

    fn stop(&mut self, index: usize, env: &mut Env) {
        let Some(live) = self.live.get_mut(index) else { return };
        live.clear_temporary(env.marks);
        live.stopping += 1;
        match live.stopping {
            1 if live.can("supportsTerminateRequest") && live.config.request == "launch" => live.ask("terminate", json!({}), Want::Plain("terminate".into())),
            1 | 2 => {
                let args = json!({"restart": false, "terminateDebuggee": live.config.request == "launch"});
                live.stopping = 2;
                live.ask("disconnect", args, Want::Disconnect);
            }
            _ => self.end(index, env),
        }
    }

    fn step(&mut self, command: &str) {
        let Some(live) = self.live.get_mut(self.focus).filter(|l| l.state == State::Stopped) else { return };
        if live.moving() {
            return;
        }
        let thread = live.thread.or(live.threads.first().map(|t| t.0)).unwrap_or(0);
        let mut args = json!({"threadId": thread});
        if self.views.focused && command != "continue" && live.can("supportsSteppingGranularity") {
            args["granularity"] = json!("instruction");
        }
        live.ask(command, args, Want::Run);
    }

    pub fn exec(&mut self, cmd: &Command, env: &mut Env) -> bool {
        use Command::*;
        match cmd {
            StartDebugging if self.paused() => self.step("continue"),
            StartDebugging => self.start(false, env),
            StartDebuggingWith(name) => {
                self.selected = name.clone();
                self.start(false, env);
            }
            RunWithoutDebugging => self.start(true, env),
            StopDebugging => {
                self.pending.clear();
                (self.picking, self.asking) = (None, None);
                if let Some(live) = self.live.get_mut(self.focus) {
                    live.restart = false;
                }
                self.stop(self.focus, env);
            }
            RestartDebugging => match self.live.get_mut(self.focus) {
                None => self.start(false, env),
                Some(live) if live.can("supportsRestartRequest") && live.config.pre_launch_task.is_none() && live.config.post_task().is_none() => {
                    live.clear_temporary(env.marks);
                    let args = json!({"arguments": live.arguments()});
                    live.ask("restart", args, Want::Restart);
                }
                Some(live) => {
                    live.restart = true;
                    self.stop(self.focus, env);
                }
            },
            PauseDebugging => {
                if let Some(live) = self.live.get_mut(self.focus).filter(|l| l.state == State::Running) {
                    let thread = live.thread.or(live.threads.first().map(|t| t.0)).unwrap_or(0);
                    live.ask("pause", json!({"threadId": thread}), Want::Plain("pause".into()));
                }
            }
            RunToCursor | JumpToCursor => {
                if let (Some(live), Some(path), Some(line)) = (self.live.get_mut(self.focus), env.file.as_deref(), env.cursor_line) {
                    live.start_cursor_command(cmd, path, line, env.marks);
                }
            }
            StepOver => self.step("next"),
            StepInto => self.step("stepIn"),
            StepOut => self.step("stepOut"),
            AddConfiguration => match env.folder {
                Some(folder) => match add_configuration(folder, env.file.as_deref()) {
                    Ok(path) => {
                        self.stamp.2 = f64::NEG_INFINITY;
                        env.cmds.push(OpenPath(path));
                    }
                    Err(error) => ui::notify(error),
                },
                None => ui::notify("Open a folder to add a launch configuration."),
            },
            RemoveAllBreakpoints => self.confirm_clear = self.breakpoint_count(env.marks) > 0,
            AddFunctionBreakpoint | BreakOnValueChange => {
                if self.breakpoint_commands(env.folder.is_some()).allows(cmd) {
                    if *cmd == AddFunctionBreakpoint {
                        self.open[3] = true;
                        self.editing = Some(Editing::FunctionName(String::new()));
                    } else {
                        self.open[0] = true;
                        self.editing = Some(Editing::PickData(self.live[self.focus].id));
                    }
                }
            }
            AddWatch => {
                self.open[1] = true;
                self.editing = Some(Editing::Watch(None, String::new()));
            }
            OpenDisassembly => self.views.open_disassembly(self.live.get(self.focus)),
            OpenMemory => self.views.ask_memory(self.live.get(self.focus)),
            OpenArrayView => self.views.arrays.push(String::new()),
            AttachProcess(pid) => {
                if let Some((mut starts, _)) = self.picking.take() {
                    starts[0].config.raw.values_mut().for_each(|v| procs::fill(v, *pid));
                    self.launch(starts, env);
                }
            }
            _ => return false,
        }
        env.marks.cursor = self.live.get(self.focus).map(Live::cursor_commands).unwrap_or_default();
        true
    }

    pub fn poll(&mut self, env: &mut Env) {
        let mut at = 0;
        while at < self.pending.len() {
            let Ok(outcome) = self.pending[at].done.try_recv() else {
                at += 1;
                continue;
            };
            let Pending { task, starts, .. } = self.pending.remove(at);
            match outcome.ok {
                true => self.launch(starts, env),
                false => ui::notify(outcome.error.unwrap_or_else(|| format!("The task \"{task}\" failed, so debugging did not start."))),
            }
        }
        if let Some(picking) = self.picking.as_mut()
            && let Some(found) = picking.1.as_ref().and_then(|rx| rx.try_recv().ok())
        {
            picking.1 = None;
            match found.is_empty() {
                true => {
                    self.picking = None;
                    ui::notify_error("Could not list the running processes, so debugging did not start.");
                }
                false => self.choices = Some(procs::choices(found)),
            }
        }
        let now = env.ctx.input(|i| i.time);
        if std::mem::take(&mut env.marks.functions_changed) {
            for live in self.live.iter_mut().filter(|l| l.configured) {
                live.send_functions(&env.marks.functions);
            }
        }
        if self.live.is_empty() {
            env.bottom.console.submitted.clear();
            return;
        }
        if self.live.iter().any(|l| l.configured) {
            for path in std::mem::take(&mut env.marks.changed) {
                let list = env.marks.of(&path).to_vec();
                self.live.iter_mut().filter(|l| l.configured && !l.no_debug).for_each(|l| l.send_breakpoints(&path, &list));
            }
        }
        for id in self.live.iter().map(|l| l.id).collect::<Vec<_>>() {
            let Some(index) = self.live.iter().position(|l| l.id == id) else { continue };
            for message in self.live[index].client.poll() {
                let Some(index) = self.live.iter().position(|l| l.id == id) else { break };
                self.handle(index, message, env);
            }
        }
        env.marks.stopped = self.live.get(self.focus).and_then(|l| l.place.clone());
        env.marks.paused = self.live.iter().filter_map(|l| l.place.clone()).collect();
        let Some(live) = self.live.get_mut(self.focus) else { return };
        for expression in std::mem::take(&mut env.bottom.console.submitted) {
            live.evaluate(&expression, "repl", Want::Repl);
        }
        if let Some(hover) = env.marks.hover.as_mut().filter(|h| !h.asked && now - h.since >= 0.35 && live.state == State::Stopped) {
            hover.asked = true;
            let word = hover.word.clone();
            live.evaluate(&word, "hover", Want::Hover(word.clone()));
        }
        let path = env.marks.stopped.as_ref().map(|s| s.0.as_path());
        live.fetch(&self.expanded, path.is_some() && env.settings.of(path).inline_values);
        env.marks.cursor = live.cursor_commands();
        self.views.poll(live, env.marks);
    }

    fn handle(&mut self, index: usize, message: Incoming, env: &mut Env) {
        let tag = self.tag(index);
        let Some(live) = self.live.get_mut(index) else { return };
        match message {
            Incoming::Response { request, command, success, message, body } => {
                let want = live.wants.remove(&request).unwrap_or(Want::Plain(command.clone()));
                let message = live.config.hide(message);
                self.reply(index, want, success, message, body, env);
            }
            Incoming::Event(name, body) => self.event(index, &name, &body, env),
            Incoming::Request { seq, command, args } => {
                let result = match command.as_str() {
                    "runInTerminal" => run_in_terminal(&args, env),
                    _ => Err(format!("Halo does not support the {command} request.")),
                };
                if let Err(error) = &result {
                    env.bottom.console.tagged(&tag, "stderr", &format!("{error}\n"));
                }
                live.client.respond(seq, &command, result);
            }
            Incoming::Stderr(line) => {
                let line = live.config.hide(line);
                crate::output::log("Debug", format!("[{}] {line}", live.config.name));
                env.bottom.console.tagged(&tag, "console", &format!("{line}\n"))
            }
            Incoming::Closed(error) => {
                let error = error.map(|error| live.config.hide(error));
                crate::output::log("Debug", format!("The debug adapter for \"{}\" exited{}", live.config.name, error.as_ref().map_or(String::new(), |e| format!(": {e}"))));
                if let Some(error) = error {
                    ui::notify(error);
                } else if live.stopping == 0 && !live.exited {
                    let when = if live.state == State::Starting { "exited before the session started" } else { "stopped unexpectedly, so the session ended" };
                    let text = format!("The debug adapter for \"{}\" {when}.", live.config.name);
                    env.bottom.console.tagged(&tag, "stderr", &format!("{text}\n"));
                    ui::notify(format!("{text} See the Debug Console."));
                }
                live.stopping = 2;
                self.end(index, env);
            }
        }
    }

    fn reply(&mut self, index: usize, want: Want, success: bool, message: String, body: Value, env: &mut Env) {
        let tag = self.tag(index);
        let Some(live) = self.live.get_mut(index) else { return };
        match want {
            Want::Initialize if !success => {
                ui::notify(format!("The debug adapter could not be initialized: {message}"));
                self.end(index, env);
            }
            Want::Initialize => {
                live.caps = body;
                let args = live.arguments();
                let request = if live.config.request == "attach" { "attach" } else { "launch" };
                live.ask(request, args, Want::Launch);
                self.filters.clear();
                for filter in self.live.iter().flat_map(|l| l.caps["exceptionBreakpointFilters"].as_array().into_iter().flatten()) {
                    let id = filter["filter"].as_str().unwrap_or_default().to_owned();
                    if self.filters.iter().any(|f| f.0 == id) {
                        continue;
                    }
                    let on = self.chosen.get(&id).copied().unwrap_or(filter["default"] == true);
                    self.filters.push((id, filter["label"].as_str().unwrap_or_default().to_owned(), on));
                }
            }
            Want::Launch if !success => {
                let text = format!("{} \"{}\" failed: {message}", live.config.request, live.config.name);
                env.bottom.console.tagged(&tag, "stderr", &format!("{text}\n"));
                ui::notify(text);
                self.end(index, env);
            }
            Want::Launch => {
                if live.state == State::Starting {
                    live.state = State::Running;
                }
            }
            Want::Functions(names) => {
                live.function_status = breakpoints::verification(names, &body);
                if !success { ui::notify(message); }
            }
            Want::DataInfo(name) if success => match DataBreakpoint::from_info(name, &body) {
                Ok(point) => live.add_data(point),
                Err(description) => ui::notify(description),
            },
            Want::Data(ids) if success => {
                let mut status = breakpoints::verification(ids, &body);
                for point in &mut live.data {
                    point.status = status.remove(&point.id).unwrap_or_default();
                }
            }
            Want::DataInfo(_) | Want::Data(_) => ui::notify(message),
            Want::Breakpoints(path) if success => env.marks.verify(live.id, &path, &body),
            Want::Threads if success => {
                live.threads = body["threads"].as_array().into_iter().flatten().map(|t| (t["id"].as_i64().unwrap_or(0), t["name"].as_str().unwrap_or_default().to_owned())).collect();
                if live.state == State::Stopped && live.thread.is_none() && let Some(&(thread, _)) = live.threads.first() {
                    live.thread = Some(thread);
                    live.stack(thread);
                }
            }
            Want::Stack(start) if success => {
                let frame = |f: &Value| Frame {
                    id: f["id"].as_i64().unwrap_or(0),
                    name: f["name"].as_str().unwrap_or_default().to_owned(),
                    path: f["source"]["path"].as_str().map(PathBuf::from),
                    line: f["line"].as_u64().unwrap_or(0) as usize,
                    column: f["column"].as_u64().unwrap_or(0) as usize,
                    ip: f["instructionPointerReference"].as_str().map(str::to_owned),
                };
                let found: Vec<Frame> = body["stackFrames"].as_array().into_iter().flatten().map(frame).collect();
                let count = found.len();
                live.frames.truncate(start);
                live.frames.extend(found);
                live.more_frames = count > 0 && body["totalFrames"].as_u64().map_or(count == LEVELS, |total| live.frames.len() < total as usize);
                if live.state == State::Stopped && start == 0 {
                    self.focus = index;
                    let index = live.frames.iter().position(|f| f.path.as_deref().is_some_and(Path::is_file)).unwrap_or(0);
                    live.select(index, &self.watches, env.marks, env.cmds);
                    let at = live.frames.get(index).map(|f| format!("{}:{}", f.path.as_deref().and_then(Path::file_name).unwrap_or_default().to_string_lossy(), f.line));
                    crate::a11y::announce(format!("Paused on {} at {}", live.reason, at.unwrap_or_default()), true);
                }
            }
            Want::Scopes(frame) if success && live.frame_id() == Some(frame) => {
                live.scopes = vars(&body, "scopes");
                if !live.scopes.iter().any(|s| self.expanded.contains(&format!("/{}", s.name))) {
                    self.expanded.extend(live.scopes.iter().find(|s| !s.expensive).map(|s| format!("/{}", s.name)));
                }
            }
            Want::Variables(reference, start) => {
                let list = live.children.entry(reference).or_default();
                list.truncate(start);
                match success {
                    true => list.extend(vars(&body, "variables")),
                    false if start > 0 => env.bottom.console.tagged(&tag, "stderr", &format!("variables: {message}\n")),
                    false => {}
                }
                if index == self.focus && live.scopes.iter().any(|s| !s.expensive && s.reference == reference) {
                    live.refresh_inline(env.marks);
                }
            }
            Want::Watch(expression) => {
                live.watch.insert(expression, if success { Ok(body["result"].as_str().unwrap_or_default().to_owned()) } else { Err(message) });
            }
            Want::Repl => match success {
                true => {
                    live.values_changed(&self.watches);
                    env.bottom.console.tagged(&tag, "repl", &format!("{}\n", body["result"].as_str().unwrap_or_default()));
                }
                false => env.bottom.console.tagged(&tag, "stderr", &format!("{message}\n")),
            },
            Want::Hover(word) if success && index == self.focus => {
                if let Some(hover) = env.marks.hover.as_mut().filter(|h| h.word == word) {
                    hover.value = body["result"].as_str().map(str::to_owned);
                    hover.container = body["variablesReference"].as_i64().is_some_and(|r| r > 0);
                }
            }
            Want::SetVariable(reference, name) if success => {
                if let Some(var) = live.children.get_mut(&reference).into_iter().flatten().find(|v| v.name == name) {
                    var.value = body["value"].as_str().unwrap_or_default().to_owned();
                }
                if index == self.focus {
                    live.refresh_inline(env.marks);
                }
                live.values_changed(&self.watches);
            }
            Want::SetVariable(..) => ui::notify(format!("The value could not be set: {message}")),
            Want::RunTo(thread, index) => {
                let Some((path, _)) = &live.temporary else { return };
                if success {
                    env.marks.verify(live.id, path, &body);
                }
                if success && body["breakpoints"][index]["verified"] == true && live.stopping == 0 {
                    live.ask("continue", json!({"threadId": thread}), Want::Run);
                } else {
                    live.clear_temporary(env.marks);
                    let reason = body["breakpoints"][index]["message"].as_str().unwrap_or(&message);
                    ui::notify(format!("Run to Cursor could not set the breakpoint. {reason}"));
                }
            }
            Want::GotoTargets(thread) if success && live.stopping == 0 => {
                if let Some(target) = cursor::first_target(&body) {
                    live.ask("goto", json!({"threadId": thread, "targetId": target}), Want::Goto);
                } else {
                    ui::notify("The debug adapter found no jump target on this line.");
                }
            }
            Want::Goto | Want::GotoTargets(_) if !success => ui::notify(format!("Jump to Cursor failed: {message}")),
            Want::Goto | Want::Run if success => live.running((index == self.focus).then_some(env.marks)),
            Want::Disconnect => self.end(index, env),
            Want::Restart if !success && live.stopping > 0 => {}
            Want::Restart if !success => {
                live.restart = true;
                self.stop(index, env);
            }
            Want::Restart => {
                live.exited = false;
                live.running((index == self.focus).then_some(env.marks));
            }
            Want::Run => {
                live.clear_temporary(env.marks);
                env.bottom.console.tagged(&tag, "stderr", &format!("{message}\n"));
            }
            Want::Stack(_) => env.bottom.console.tagged(&tag, "stderr", &format!("stackTrace: {message}\n")),
            Want::Plain(command) if !success => env.bottom.console.tagged(&tag, "stderr", &format!("{command}: {message}\n")),
            Want::Disassemble(ip) if index == self.focus => self.views.disassembled(live, &ip, success, &message, &body, env.marks),
            Want::ReadMemory(reference) => self.views.memory_read(live.id, &reference, success, &message, &body),
            Want::MemoryAt(expression) => self.views.memory_found(live, &expression, success, &message, &body),
            Want::Array(view, ticket, ask) => self.views.replies.push(array::Reply { view, ticket, ask, result: if success { Ok(body) } else { Err(message) } }),
            _ => {}
        }
    }

    fn event(&mut self, index: usize, name: &str, body: &Value, env: &mut Env) {
        let tag = self.tag(index);
        let Some(live) = self.live.get_mut(index) else { return };
        match name {
            "initialized" => live.configure(env.marks, &self.filters),
            "stopped" => {
                live.clear_temporary(env.marks);
                live.running((index == self.focus).then_some(env.marks));
                live.state = State::Stopped;
                live.epoch += 1;
                live.reason = body["description"].as_str().or(body["reason"].as_str()).unwrap_or("paused").to_owned();
                live.thread = body["threadId"].as_i64();
                live.ask("threads", json!({}), Want::Threads);
                if let Some(thread) = live.thread {
                    live.stack(thread);
                }
            }
            "continued" => live.running((index == self.focus).then_some(env.marks)),
            "exited" => {
                live.exited = true;
                env.bottom.console.tagged(&tag, "console", &format!("Process exited with code {}.\n", body["exitCode"]));
            }
            "terminated" => self.end(index, env),
            "output" if body["category"] != "telemetry" => {
                let category = body["category"].as_str().unwrap_or("console");
                env.bottom.console.tagged(&tag, category, body["output"].as_str().unwrap_or_default());
            }
            "breakpoint" => {
                if !live.update_breakpoint(&body["breakpoint"]) {
                    env.marks.update(live.id, &body["breakpoint"]);
                }
            }
            "thread" => live.ask("threads", json!({}), Want::Threads),
            _ => {}
        }
    }

    pub fn status(&self) -> Option<(String, String)> {
        let live = self.live.get(self.focus)?;
        let tip = match self.live.len() {
            1 => format!("Debugging {} ({})", live.config.name, live.config.kind),
            count => format!("Debugging {} ({}), {count} sessions running", live.config.name, live.config.kind),
        };
        Some((format!("{} {} ({})", icons::BUG, live.config.name, live.shown_state()), tip))
    }
}

impl Halo {
    pub(crate) fn debug_env<'a>(&'a mut self, ctx: &'a egui::Context) -> (&'a mut Debug, Env<'a>) {
        let file = self.editors.active_path();
        let workspace = &self.session.workspace;
        let owner = file.as_deref().and_then(|f| workspace.owner(f)).unwrap_or(0);
        let env = Env {
            folder: workspace.folders.get(owner).map(|f| f.path.as_path()),
            workspace,
            file,
            cursor_line: None,
            settings: &self.settings,
            marks: &mut self.editors.marks,
            bottom: &mut self.bottom,
            tasks: &mut self.tasks,
            panel: &mut self.session.panel,
            cmds: &mut self.cmds,
            ctx,
        };
        (&mut self.debug, env)
    }

    pub(crate) fn debug_picks(&mut self, ctx: &egui::Context) -> Vec<crate::search::Choice> {
        let now = ctx.input(|i| i.time);
        let (debug, env) = self.debug_env(ctx);
        debug.reload(env.workspace, env.folder, now, true);
        let configs = debug.configs.iter().map(|c| (c.name.clone(), String::new()));
        let compounds = debug.compounds.iter().map(|c| (c.name.clone(), "compound".to_owned()));
        configs.chain(compounds).map(|(name, detail)| (name.clone(), detail, Command::StartDebuggingWith(name))).collect()
    }

    pub(crate) fn debug_exec(&mut self, cmd: &Command, ctx: &egui::Context) -> bool {
        let line = if matches!(cmd, Command::RunToCursor | Command::JumpToCursor) { self.editors.source_cursor().map(|(_, line)| line) } else { None };
        let (debug, mut env) = self.debug_env(ctx);
        env.cursor_line = line;
        debug.exec(cmd, &mut env)
    }

    pub(crate) fn debug_frame(&mut self, ctx: &egui::Context, top: f32) {
        let theme = self.theme.clone();
        let (debug, mut env) = self.debug_env(ctx);
        debug.poll(&mut env);
        debug.dialogs(ctx, &theme, &mut env);
        debug.toolbar(ctx, &theme, top, env.marks, env.cmds);
        self.debug_views();
        self.debug_arrays(ctx);
        if let Some(items) = self.debug.choices.take() {
            self.search.pick("Select the process to attach to", items);
        }
    }

    pub(crate) fn debug_view(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        let ctx = ui.ctx().clone();
        let (debug, mut env) = self.debug_env(&ctx);
        debug.ui(ui, &theme, &mut env);
    }
}
