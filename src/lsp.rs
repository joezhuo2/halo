#[cfg(test)]
mod tests;

use crate::settings::Settings;
use crate::ui::icons;
use eframe::egui;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

pub type Pos = (usize, usize);

#[derive(Clone, Debug, PartialEq)]
pub struct Location {
    pub path: PathBuf,
    pub start: Pos,
    pub end: Pos,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub start: Pos,
    pub end: Pos,
    pub severity: u8,
    pub message: String,
    pub source: String,
    pub raw: Value,
}

pub struct FileProblems {
    pub path: PathBuf,
    server: String,
    pub items: Vec<Diagnostic>,
    own: [Vec<Diagnostic>; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub start: Pos,
    pub end: Pos,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FoldKind {
    Comment,
    Imports,
    Region,
    Other,
}

pub type FoldRange = (usize, usize, FoldKind);

#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub kind: u8,
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub depth: usize,
    pub container: String,
    pub path: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct Completion {
    pub label: String,
    pub detail: String,
    pub kind: u8,
    pub filter: String,
    pub sort: String,
    pub text: String,
    pub range: Option<(Pos, Pos)>,
    pub extra: Vec<Edit>,
    pub snippet: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Signature {
    pub label: String,
    pub param: Option<(usize, usize)>,
    pub doc: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    pub line: usize,
    pub col: usize,
    pub pos: usize,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodeLens {
    pub line: usize,
    pub title: String,
    pub command: String,
    pub args: Value,
    pub raw: Value,
}

pub fn key(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) { text.replace('/', "\\").to_lowercase() } else { text.into_owned() }
}

pub fn worst(severities: &BTreeMap<String, u8>, path: &Path) -> Option<u8> {
    let file = key(path);
    let sep = std::path::MAIN_SEPARATOR;
    let dir = if file.ends_with(sep) { file.clone() } else { format!("{file}{sep}") };
    let inside = severities.range(dir.clone()..).take_while(|(k, _)| k.starts_with(&dir)).map(|(_, s)| *s);
    severities.get(&file).copied().into_iter().chain(inside).min()
}

pub fn uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !text.starts_with('/') {
        out.push('/');
    }
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?.as_bytes();
    let mut bytes = Vec::with_capacity(rest.len());
    let mut i = 0;
    while i < rest.len() {
        let hex = (rest[i] == b'%').then(|| rest.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) => {
                bytes.push(byte);
                i += 3;
            }
            None => {
                bytes.push(rest[i]);
                i += 1;
            }
        }
    }
    let mut text = String::from_utf8(bytes).ok()?;
    if let [b'/', drive, b':', ..] = text.as_bytes()
        && drive.is_ascii_alphabetic()
    {
        text = format!("{}{}", text[1..2].to_uppercase(), &text[2..]);
    }
    Some(PathBuf::from(if cfg!(windows) { text.replace('/', "\\") } else { text }))
}

const CELLS: &str = "<cells>.py";

pub fn cells_path(notebook: &Path) -> PathBuf {
    let mut path = notebook.as_os_str().to_owned();
    path.push(CELLS);
    path.into()
}

pub fn notebook_of(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?.strip_suffix(CELLS)?;
    name.to_ascii_lowercase().ends_with(".ipynb").then(|| path.with_file_name(name))
}

pub fn language_id(path: &Path) -> String {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "rs" => "rust",
        "py" => "python",
        "ts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "h" | "hpp" | "hh" | "cc" | "cxx" => "cpp",
        "cu" | "cuh" => "cuda-cpp",
        "cs" => "csharp",
        "rb" => "ruby",
        "htm" => "html",
        "md" => "markdown",
        "sh" | "bash" => "shellscript",
        "yml" => "yaml",
        "txt" | "" => "plaintext",
        other => other,
    }
    .to_owned()
}

pub fn utf16_to_char(chars: impl Iterator<Item = char>, col: usize) -> usize {
    let (mut units, mut count) = (0, 0);
    for c in chars {
        if units >= col {
            break;
        }
        units += c.len_utf16();
        count += 1;
    }
    count
}

pub fn char_to_utf16(chars: impl Iterator<Item = char>, col: usize) -> usize {
    chars.take(col).map(char::len_utf16).sum()
}

pub fn utf16_to_byte(text: &str, units: usize) -> usize {
    let mut seen = 0;
    for (at, c) in text.char_indices() {
        if seen >= units {
            return at;
        }
        seen += c.len_utf16();
    }
    text.len()
}

pub fn shift(line: usize, edited: usize, delta: isize) -> Option<usize> {
    if line <= edited {
        return Some(line);
    }
    let moved = line as isize + delta;
    (moved > edited as isize).then_some(moved as usize)
}

pub fn at(path: &Path, pos: Pos) -> Value {
    json!({"textDocument": {"uri": uri(path)}, "position": {"line": pos.0, "character": pos.1}})
}

pub fn range_json(start: Pos, end: Pos) -> Value {
    json!({"start": {"line": start.0, "character": start.1}, "end": {"line": end.0, "character": end.1}})
}

pub fn symbol_icon(kind: u8) -> &'static str {
    match kind {
        1 => icons::FILE,
        2..=4 => icons::PACKAGE,
        5 | 23 => icons::CUBE,
        6 | 9 | 12 => icons::FUNCTION,
        7 | 8 | 20 => icons::WRENCH,
        10 | 22 => icons::LIST_BULLETS,
        11 => icons::PUZZLE_PIECE,
        14 => icons::HASH,
        26 => icons::TEXT_T,
        _ => icons::BRACKETS_CURLY,
    }
}

pub fn completion_icon(kind: u8) -> &'static str {
    match kind {
        2..=4 => icons::FUNCTION,
        5 | 10 => icons::WRENCH,
        7 | 22 => icons::CUBE,
        8 => icons::PUZZLE_PIECE,
        9 => icons::PACKAGE,
        13 | 20 => icons::LIST_BULLETS,
        14 => icons::KEY,
        17 => icons::FILE,
        18 => icons::HASH,
        19 => icons::FOLDER,
        21 => icons::HASH,
        25 => icons::TEXT_T,
        _ => icons::BRACKETS_CURLY,
    }
}

pub fn pos(value: &Value) -> Pos {
    (value["line"].as_u64().unwrap_or(0) as usize, value["character"].as_u64().unwrap_or(0) as usize)
}

fn range(value: &Value) -> (Pos, Pos) {
    (pos(&value["start"]), pos(&value["end"]))
}

fn list(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        Value::Object(_) => std::slice::from_ref(value),
        _ => &[],
    }
}

pub fn locations(value: &Value) -> Vec<Location> {
    list(value)
        .iter()
        .filter_map(|item| {
            let (target, span) = match item.get("targetUri") {
                Some(target) => (target, &item["targetSelectionRange"]),
                None => (&item["uri"], &item["range"]),
            };
            let (start, end) = range(span);
            Some(Location { path: path_of(target.as_str()?)?, start, end, label: String::new() })
        })
        .collect()
}

pub fn highlights(value: &Value) -> Vec<(Pos, Pos)> {
    list(value).iter().map(|item| range(&item["range"])).collect()
}

pub fn folding_ranges(value: &Value) -> Option<Vec<FoldRange>> {
    let kind = |item: &Value| match item["kind"].as_str() {
        Some("comment") => FoldKind::Comment,
        Some("imports") => FoldKind::Imports,
        Some("region") => FoldKind::Region,
        _ => FoldKind::Other,
    };
    let line = |item: &Value, key: &str| item[key].as_u64().map(|l| l as usize);
    Some(value.as_array()?.iter().filter_map(|item| Some((line(item, "startLine")?, line(item, "endLine")?, kind(item)))).collect())
}

pub fn selection_ranges(value: &Value) -> Vec<Vec<(Pos, Pos)>> {
    list(value)
        .iter()
        .map(|mut item| {
            let mut chain = vec![];
            while item.is_object() {
                chain.push(range(&item["range"]));
                item = &item["parent"];
            }
            chain
        })
        .collect()
}

pub fn hierarchy(value: &Value) -> Vec<Location> {
    list(value)
        .iter()
        .filter_map(|entry| {
            let item = [&entry["from"], &entry["to"]].into_iter().find(|v| v.is_object()).unwrap_or(entry);
            let (start, end) = range(&item["selectionRange"]);
            Some(Location { path: path_of(item["uri"].as_str()?)?, start, end, label: item["name"].as_str().unwrap_or_default().to_owned() })
        })
        .collect()
}

pub fn edits(value: &Value) -> Vec<Edit> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|edit| {
            let (start, end) = range(if edit.get("range").is_some() { &edit["range"] } else { &edit["insert"] });
            Edit { start, end, text: edit["newText"].as_str().unwrap_or_default().replace("\r\n", "\n") }
        })
        .filter(|edit| edit.start <= edit.end)
        .collect()
}

pub type Linked = (Vec<(Pos, Pos)>, Option<String>);

pub fn linked_ranges(value: &Value) -> Option<Linked> {
    let ranges: Vec<(Pos, Pos)> = value["ranges"].as_array()?.iter().map(range).collect();
    (ranges.len() > 1).then(|| (ranges, value["wordPattern"].as_str().map(str::to_owned)))
}

pub fn workspace_edit(value: &Value) -> Vec<(PathBuf, Vec<Edit>)> {
    let mut out = vec![];
    for (target, changes) in value["changes"].as_object().into_iter().flatten() {
        out.extend(path_of(target).map(|path| (path, edits(changes))));
    }
    for change in value["documentChanges"].as_array().into_iter().flatten() {
        out.extend(change["textDocument"]["uri"].as_str().and_then(path_of).map(|path| (path, edits(&change["edits"]))));
    }
    out
}

pub fn completions(value: &Value) -> (Vec<Completion>, bool) {
    let (items, incomplete) = match value {
        Value::Array(items) => (items.as_slice(), false),
        _ => (value["items"].as_array().map_or(&[] as &[Value], Vec::as_slice), value["isIncomplete"] == true),
    };
    let found = items
        .iter()
        .take(3000)
        .map(|item| {
            let label = item["label"].as_str().unwrap_or_default().to_owned();
            let edit = &item["textEdit"];
            let span = if edit.get("range").is_some() { &edit["range"] } else { &edit["insert"] };
            let text = [&edit["newText"], &item["insertText"]].into_iter().find_map(Value::as_str).unwrap_or(&label);
            let details = [&item["detail"], &item["labelDetails"]["detail"], &item["labelDetails"]["description"]];
            Completion {
                detail: details.into_iter().find_map(Value::as_str).unwrap_or_default().lines().next().unwrap_or_default().to_owned(),
                kind: item["kind"].as_u64().unwrap_or(1) as u8,
                filter: item["filterText"].as_str().unwrap_or(&label).to_owned(),
                sort: item["sortText"].as_str().unwrap_or(&label).to_owned(),
                text: text.replace("\r\n", "\n"),
                snippet: item["insertTextFormat"] == 2,
                range: edit.is_object().then(|| range(span)),
                extra: edits(&item["additionalTextEdits"]),
                label,
            }
        })
        .collect();
    (found, incomplete)
}

pub fn hover(value: &Value) -> String {
    fn part(value: &Value) -> String {
        let text = value["value"].as_str().unwrap_or_default();
        match (value, value["language"].as_str()) {
            (Value::String(text), _) => text.clone(),
            (_, Some(language)) => format!("```{language}\n{text}\n```"),
            _ => text.to_owned(),
        }
    }
    match &value["contents"] {
        Value::Array(items) => items.iter().map(part).collect::<Vec<_>>().join("\n\n"),
        other => part(other),
    }
}

pub fn signature(value: &Value) -> Option<Signature> {
    let all = value["signatures"].as_array()?;
    let sig = all.get(value["activeSignature"].as_u64().unwrap_or(0) as usize).or(all.first())?;
    let label = sig["label"].as_str()?.to_owned();
    let active = sig["activeParameter"].as_u64().or(value["activeParameter"].as_u64()).unwrap_or(0) as usize;
    let param = sig["parameters"].get(active).and_then(|p| match &p["label"] {
        Value::String(name) => label.find(name.as_str()).map(|at| (at, at + name.len())),
        Value::Array(pair) => {
            let offset = |i: usize| Some(utf16_to_byte(&label, pair.get(i)?.as_u64()? as usize));
            Some((offset(0)?, offset(1)?))
        }
        _ => None,
    });
    let doc = match &sig["documentation"] {
        Value::String(text) => text.clone(),
        other => other["value"].as_str().unwrap_or_default().to_owned(),
    };
    Some(Signature { label, param, doc })
}

pub fn symbols(value: &Value) -> Vec<Symbol> {
    fn walk(items: &[Value], depth: usize, container: &str, out: &mut Vec<Symbol>) {
        for item in items {
            let name = item["name"].as_str().unwrap_or_default().to_owned();
            let located = item.get("location");
            let (whole, picked) = match located {
                Some(location) => (&location["range"], &location["range"]),
                None => (&item["range"], &item["selectionRange"]),
            };
            let ((line, col), (end_line, _)) = (pos(&picked["start"]), pos(&whole["end"]));
            out.push(Symbol {
                name: name.clone(),
                kind: item["kind"].as_u64().unwrap_or(0) as u8,
                line,
                col,
                end_line: end_line.max(line),
                depth,
                container: item["containerName"].as_str().unwrap_or(container).to_owned(),
                path: located.and_then(|l| l["uri"].as_str()).and_then(path_of),
            });
            if let Some(children) = item["children"].as_array() {
                walk(children, depth + 1, &name, out);
            }
        }
    }
    let mut out = vec![];
    walk(value.as_array().map_or(&[], Vec::as_slice), 0, "", &mut out);
    out
}

pub fn tokens(value: &Value) -> Vec<(usize, usize, usize, usize)> {
    let data: Vec<usize> = value["data"].as_array().into_iter().flatten().map(|n| n.as_u64().unwrap_or(0) as usize).collect();
    let (mut line, mut col) = (0, 0);
    data.as_chunks::<5>()
        .0
        .iter()
        .map(|t| {
            col = if t[0] > 0 { t[1] } else { col + t[1] };
            line += t[0];
            (line, col, t[2], t[3])
        })
        .collect()
}

pub fn hints(value: &Value) -> Vec<Hint> {
    let mut out: Vec<Hint> = value
        .as_array()
        .into_iter()
        .flatten()
        .map(|hint| {
            let (line, col) = pos(&hint["position"]);
            let mut label = match &hint["label"] {
                Value::String(text) => text.clone(),
                Value::Array(parts) => parts.iter().filter_map(|p| p["value"].as_str()).collect(),
                _ => String::new(),
            };
            if hint["paddingLeft"] == true {
                label.insert(0, ' ');
            }
            if hint["paddingRight"] == true {
                label.push(' ');
            }
            Hint { line, col, pos: 0, label: label.replace('\n', " ") }
        })
        .filter(|hint| !hint.label.trim().is_empty())
        .collect();
    out.sort_by_key(|h| (h.line, h.col));
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct ColorInfo {
    pub start: Pos,
    pub end: Pos,
    pub rgba: [f32; 4],
}

pub fn colors(value: &Value) -> Vec<ColorInfo> {
    let mut out: Vec<ColorInfo> = list(value)
        .iter()
        .map(|item| {
            let (start, end) = range(&item["range"]);
            let channel = |key: &str| item["color"][key].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32;
            ColorInfo { start, end, rgba: [channel("red"), channel("green"), channel("blue"), channel("alpha")] }
        })
        .collect();
    out.sort_by_key(|c| c.start);
    out
}

pub fn presentations(value: &Value) -> Vec<String> {
    list(value).iter().filter_map(|item| item["textEdit"]["newText"].as_str().or(item["label"].as_str()).map(str::to_owned)).collect()
}

pub fn actions(value: &Value) -> Vec<(String, Value)> {
    let titled = |item: &Value| Some((item["title"].as_str()?.to_owned(), item.clone()));
    value.as_array().into_iter().flatten().filter_map(titled).collect()
}

pub fn quick_fix(actions: &[(String, Value)]) -> bool {
    actions.iter().any(|(_, action)| action["isPreferred"] == true || action["kind"].as_str().is_some_and(|kind| kind.starts_with("quickfix")))
}

pub fn code_lens(item: &Value) -> CodeLens {
    let (command, text) = (&item["command"], |value: &Value| value.as_str().unwrap_or_default().to_owned());
    CodeLens { line: pos(&item["range"]["start"]).0, title: text(&command["title"]), command: text(&command["command"]), args: command["arguments"].clone(), raw: item.clone() }
}

pub fn code_lenses(value: &Value) -> Vec<CodeLens> {
    let mut out: Vec<CodeLens> = list(value).iter().map(code_lens).collect();
    out.sort_by_key(|lens| lens.line);
    out
}

pub fn runnable(value: &Value) -> Option<(String, Option<PathBuf>, Option<String>)> {
    let args = &value["args"];
    let words = |key: &str| -> Vec<String> { args[key].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect() };
    let (cargo, run) = ([words("cargoArgs"), words("cargoExtraArgs")].concat(), words("executableArgs"));
    if value["kind"] != "cargo" || cargo.is_empty() {
        return None;
    }
    let mut line = vec![args["overrideCargo"].as_str().unwrap_or("cargo").to_owned()];
    line.extend(cargo.iter().cloned());
    if !run.is_empty() {
        line.push("--".into());
        line.extend(run.iter().cloned());
    }
    let line: Vec<String> = line.iter().map(|word| crate::tasks::quote(word)).collect();
    let cwd = args["cwd"].as_str().or(args["workspaceRoot"].as_str()).map(PathBuf::from);
    let exact = cargo[0] == "test" && run.iter().any(|word| word == "--exact");
    Some((line.join(" "), cwd, run.first().filter(|name| exact && !name.starts_with('-')).cloned()))
}

fn diagnostic(value: &Value) -> Diagnostic {
    let (start, end) = range(&value["range"]);
    let code = match &value["code"] {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    };
    let source = match (value["source"].as_str().unwrap_or_default(), code.as_str()) {
        ("", code) => code.to_owned(),
        (source, "") => source.to_owned(),
        (source, code) => format!("{source}({code})"),
    };
    Diagnostic {
        start,
        end,
        severity: value["severity"].as_u64().unwrap_or(1) as u8,
        message: value["message"].as_str().unwrap_or_default().to_owned(),
        source,
        raw: value.clone(),
    }
}

fn map_strings(value: &mut Value, f: &dyn Fn(&str) -> Option<String>) {
    match value {
        Value::String(text) => {
            if let Some(mapped) = f(text) {
                *text = mapped;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| map_strings(v, f)),
        Value::Object(map) => {
            *map = std::mem::take(map)
                .into_iter()
                .map(|(key, mut v)| {
                    map_strings(&mut v, f);
                    (f(&key).unwrap_or(key), v)
                })
                .collect();
        }
        _ => {}
    }
}

fn to_wsl(distro: &str, text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let distro = distro.to_ascii_lowercase();
    for host in ["wsl.localhost", "wsl%24"] {
        let prefix = format!("file:////{host}/{distro}/");
        if lower.starts_with(&prefix) {
            return Some(format!("file:///{}", &text[prefix.len()..]));
        }
    }
    crate::wsl::parse(Path::new(text)).filter(|(d, _)| d.eq_ignore_ascii_case(&distro)).map(|(_, linux)| linux)
}

fn from_wsl(distro: &str, text: &str) -> Option<String> {
    let rest = text.strip_prefix("file:///").filter(|rest| !rest.starts_with('/'))?;
    Some(format!("file:////wsl.localhost/{distro}/{rest}"))
}

pub(crate) fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim().to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("content-length:") {
            length = value.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(serde_json::from_slice(&body).unwrap_or(Value::Null))
}

pub(crate) fn frame(message: &Value) -> String {
    let body = message.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len())
}

pub(crate) fn find_program(name: &str) -> Option<PathBuf> {
    let direct = Path::new(name);
    if direct.components().count() > 1 {
        return direct.is_file().then(|| direct.to_path_buf());
    }
    find_in(&crate::login_path::get()?, name)
}

pub(crate) fn find_in(paths: &std::ffi::OsStr, name: &str) -> Option<PathBuf> {
    let extensions: &[&str] = if cfg!(windows) && Path::new(name).extension().is_none() { &[".exe", ".cmd", ".bat"] } else { &[""] };
    std::env::split_paths(paths).filter(|dir| dir.is_absolute()).find_map(|dir| extensions.iter().map(|e| dir.join(format!("{name}{e}"))).find(|p| p.is_file()))
}

fn python_section(section: &str, python: Option<&str>) -> Value {
    match (section, python) {
        ("python", Some(path)) => json!({"pythonPath": path, "defaultInterpreterPath": path}),
        ("pylsp", Some(path)) => json!({"plugins": {"jedi": {"environment": path}}}),
        _ => Value::Null,
    }
}

fn workspace_folders(folders: &[(PathBuf, String)]) -> Value {
    Value::Array(folders.iter().map(|(path, name)| json!({"uri": uri(path), "name": name})).collect())
}

fn trusted_folders(folders: &[(PathBuf, String)]) -> Vec<(PathBuf, String)> {
    folders.iter().filter(|(folder, _)| crate::trust::trusted(folder)).cloned().collect()
}

fn folders_changed(old: &[(PathBuf, String)], new: &[(PathBuf, String)]) -> Option<Value> {
    let added: Vec<(PathBuf, String)> = new.iter().filter(|f| !old.iter().any(|o| o.0 == f.0)).cloned().collect();
    let removed: Vec<(PathBuf, String)> = old.iter().filter(|f| !new.iter().any(|n| n.0 == f.0)).cloned().collect();
    let event = json!({"added": workspace_folders(&added), "removed": workspace_folders(&removed)});
    (!added.is_empty() || !removed.is_empty()).then(|| json!({"event": event}))
}

fn initialize(id: u64, root: &Path, folders: &[(PathBuf, String)]) -> Value {
    let name = root.file_name().unwrap_or(root.as_os_str()).to_string_lossy();
    let link = json!({"linkSupport": true});
    let completion = json!({
        "contextSupport": true,
        "completionItem": {"snippetSupport": true, "documentationFormat": ["plaintext", "markdown"], "labelDetailsSupport": true},
    });
    let signature = json!({
        "documentationFormat": ["plaintext", "markdown"],
        "parameterInformation": {"labelOffsetSupport": true},
        "activeParameterSupport": true,
    });
    let kinds = json!(["", "quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source", "source.organizeImports", "source.fixAll"]);
    let types = json!([
        "namespace", "type", "class", "enum", "interface", "struct", "typeParameter", "parameter", "variable", "property",
        "enumMember", "event", "function", "method", "macro", "keyword", "modifier", "comment", "string", "number", "regexp",
        "operator", "decorator",
    ]);
    let tokens = json!({"requests": {"full": true}, "formats": ["relative"], "tokenModifiers": [], "tokenTypes": types});
    let document = json!({
        "synchronization": {"didSave": true},
        "publishDiagnostics": {},
        "completion": completion,
        "hover": {"contentFormat": ["markdown", "plaintext"]},
        "signatureHelp": {"signatureInformation": signature},
        "definition": link,
        "declaration": link,
        "typeDefinition": link,
        "implementation": link,
        "references": {},
        "documentHighlight": {},
        "documentSymbol": {"hierarchicalDocumentSymbolSupport": true},
        "codeAction": {"codeActionLiteralSupport": {"codeActionKind": {"valueSet": kinds}}},
        "rename": {},
        "formatting": {},
        "rangeFormatting": {},
        "onTypeFormatting": {},
        "linkedEditingRange": {},
        "semanticTokens": tokens,
        "inlayHint": {},
        "colorProvider": {},
        "callHierarchy": {},
        "typeHierarchy": {},
        "codeLens": {},
        "foldingRange": {"lineFoldingOnly": true, "foldingRangeKind": {"valueSet": ["comment", "imports", "region"]}},
        "selectionRange": {},
    });
    let workspace = json!({
        "applyEdit": true,
        "configuration": true,
        "workspaceFolders": true,
        "workspaceEdit": {"documentChanges": false},
        "fileOperations": {"willRename": true, "didRename": true},
        "symbol": {},
        "executeCommand": {},
    });
    let capabilities = json!({
        "general": {"positionEncodings": ["utf-16"]},
        "window": {"workDoneProgress": true},
        "workspace": workspace,
        "textDocument": document,
    });
    let params = json!({
        "processId": std::process::id(),
        "clientInfo": {"name": "Halo", "version": env!("CARGO_PKG_VERSION")},
        "rootPath": root.to_string_lossy(),
        "rootUri": uri(root),
        "workspaceFolders": if folders.is_empty() { json!([{"uri": uri(root), "name": name}]) } else { workspace_folders(folders) },
        "capabilities": capabilities,
    });
    json!({"jsonrpc": "2.0", "id": id, "method": "initialize", "params": params})
}

fn capability(method: &str) -> Option<&'static str> {
    Some(match method {
        "textDocument/completion" => "completionProvider",
        "textDocument/hover" => "hoverProvider",
        "textDocument/signatureHelp" => "signatureHelpProvider",
        "textDocument/definition" => "definitionProvider",
        "textDocument/declaration" => "declarationProvider",
        "textDocument/typeDefinition" => "typeDefinitionProvider",
        "textDocument/implementation" => "implementationProvider",
        "textDocument/references" => "referencesProvider",
        "textDocument/documentHighlight" => "documentHighlightProvider",
        "textDocument/documentSymbol" => "documentSymbolProvider",
        "textDocument/codeAction" => "codeActionProvider",
        "textDocument/rename" => "renameProvider",
        "textDocument/formatting" => "documentFormattingProvider",
        "textDocument/rangeFormatting" => "documentRangeFormattingProvider",
        "textDocument/onTypeFormatting" => "documentOnTypeFormattingProvider",
        "textDocument/linkedEditingRange" => "linkedEditingRangeProvider",
        "textDocument/semanticTokens/full" => "semanticTokensProvider",
        "textDocument/inlayHint" => "inlayHintProvider",
        "textDocument/documentColor" | "textDocument/colorPresentation" => "colorProvider",
        "textDocument/codeLens" => "codeLensProvider",
        "textDocument/prepareCallHierarchy" => "callHierarchyProvider",
        "textDocument/prepareTypeHierarchy" => "typeHierarchyProvider",
        "textDocument/foldingRange" => "foldingRangeProvider",
        "textDocument/selectionRange" => "selectionRangeProvider",
        "workspace/symbol" => "workspaceSymbolProvider",
        _ => return None,
    })
}

const NOT_FOUND: &str = "was not found on PATH";

type Newest = Arc<Mutex<HashMap<String, Value>>>;

const NEWEST: &str = "$/newestDiagnostics";

struct Server {
    newest: Newest,
    command: String,
    name: String,
    wsl: Option<String>,
    child: Option<Child>,
    tx: Sender<String>,
    rx: Receiver<Value>,
    init: u64,
    ready: bool,
    dead: bool,
    missing: bool,
    queued: Vec<Value>,
    caps: Value,
    open: HashMap<String, (String, i64)>,
    progress: BTreeMap<String, (String, String)>,
}

impl Server {
    fn write(&self, message: &Value) {
        let Some(distro) = &self.wsl else { return drop(self.tx.send(frame(message))) };
        let mut message = message.clone();
        map_strings(&mut message, &|text| to_wsl(distro, text));
        let _ = self.tx.send(frame(&message));
    }

    fn send(&mut self, message: Value) {
        if self.ready {
            self.write(&message);
        } else {
            self.queued.push(message);
        }
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn can(&self, method: &str) -> bool {
        let Some(name) = capability(method) else { return true };
        !self.ready || !matches!(self.caps[name], Value::Null | Value::Bool(false))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.write(&json!({"jsonrpc": "2.0", "id": 0, "method": "shutdown"}));
        self.write(&json!({"jsonrpc": "2.0", "method": "exit"}));
        if let Some(mut child) = self.child.take() {
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(1));
                let _ = child.kill();
                let _ = child.wait();
            });
        }
    }
}

fn connect(mut stdin: impl Write + Send + 'static, stdout: impl Read + Send + 'static, ctx: &egui::Context, distro: Option<String>, newest: Newest, errors: Receiver<()>) -> (Sender<String>, Receiver<Value>, Sender<Value>) {
    let (tx, out_rx) = channel::<String>();
    let (in_tx, rx) = channel::<Value>();
    std::thread::spawn(move || {
        for text in out_rx {
            if stdin.write_all(text.as_bytes()).and_then(|_| stdin.flush()).is_err() {
                break;
            }
        }
    });
    let (messages, repaint) = (in_tx.clone(), ctx.clone());
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        while let Some(mut message) = read_message(&mut reader) {
            if let Some(distro) = &distro {
                map_strings(&mut message, &|text| from_wsl(distro, text));
            }
            if message["method"] == "textDocument/publishDiagnostics"
                && let Some(file) = message["params"]["uri"].as_str().map(str::to_owned)
            {
                let next = json!({"method": NEWEST, "params": file});
                let unread = newest.lock().unwrap().insert(file, message);
                if unread.is_some() {
                    continue;
                }
                message = next;
            }
            let quiet = matches!(message["method"].as_str(), Some("$/progress" | "window/logMessage"));
            if messages.send(message).is_err() {
                return;
            }
            repaint.request_repaint_after(std::time::Duration::from_millis(if quiet { 100 } else { 0 }));
        }
        let _ = errors.recv_timeout(std::time::Duration::from_millis(500));
        let _ = messages.send(json!({"method": "$/exit"}));
        repaint.request_repaint();
    });
    (tx, rx, in_tx)
}

pub(crate) const LINUX_PATH_ONLY: &str =
    r#"PATH=$PATH:$HOME/.local/bin:$HOME/.cargo/bin:$HOME/go/bin:$HOME/.dotnet/tools; p=$(command -v "$0") || { printf 'Content-Length: 22\r\n\r\n{"method":"$/missing"}'; exit 127; }; k=; IFS=:; for d in $PATH; do case $d in /mnt/*) ;; *) k=${k:+$k:}$d ;; esac; done; unset IFS; export PATH="$k"; exec "$p" "$@""#;

fn program_name(command: &str) -> String {
    let name = split_command(command).into_iter().next().unwrap_or_default();
    Path::new(&name).file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn lacks_component(line: &str) -> bool {
    line.contains("'rust-analyzer") && (line.contains("Unknown binary") || line.contains("is not installed for the"))
}

pub(crate) fn split_command(command: &str) -> Vec<String> {
    let command = command.trim();
    let ends = command.match_indices(char::is_whitespace).map(|(i, _)| i).chain([command.len()]);
    let program = ends.map(|i| &command[..i]).find(|p| Path::new(p).is_absolute() && Path::new(p).is_file());
    let mut out: Vec<String> = program.map(str::to_owned).into_iter().collect();
    let (mut word, mut quoted) = (None::<String>, false);
    for c in command[program.map_or(0, str::len)..].chars() {
        match c {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            c if c.is_whitespace() && !quoted => out.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    out.extend(word);
    out
}

fn spawn(command: &str, root: &Path, ctx: &egui::Context) -> Result<Server, String> {
    let parts = split_command(command);
    let (name, parts) = parts.split_first().ok_or("the command is empty")?;
    let wsl = crate::wsl::parse(root).map(|(distro, _)| distro);
    let mut process = match &wsl {
        // a login shell so servers installed under ~/.local/bin or by version managers are on PATH
        Some(_) => {
            let args: Vec<String> = ["-lc", LINUX_PATH_ONLY, name.as_str()].into_iter().chain(parts.iter().map(String::as_str)).map(str::to_owned).collect();
            let (program, args) = crate::wsl::wrap(Some(root), "sh", &args);
            let mut process = crate::terminal::hidden_command(&program);
            process.args(args);
            process
        }
        None => {
            let program = crate::lsp_install::locate(name).ok_or_else(|| format!("{name} {NOT_FOUND}"))?;
            let mut process = crate::terminal::hidden_command(&program.to_string_lossy());
            process.args(parts).current_dir(root);
            process
        }
    };
    let mut child = process
        .env(crate::trust::NO_PLANTED.0, crate::trust::NO_PLANTED.1)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let (stdin, stdout, stderr) = match (child.stdin.take(), child.stdout.take(), child.stderr.take()) {
        (Some(stdin), Some(stdout), Some(stderr)) => (stdin, stdout, stderr),
        _ => return Err("its pipes could not be opened".into()),
    };
    let newest = Newest::default();
    let (alive, errors) = channel();
    let (tx, rx, in_tx) = connect(stdin, stdout, ctx, wsl.clone(), newest.clone(), errors);
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if in_tx.send(json!({"method": "$/stderr", "params": line})).is_err() {
                break;
            }
        }
        drop(alive);
    });
    Ok(Server {
        newest,
        command: command.to_owned(),
        name: Path::new(name).file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        wsl,
        child: Some(child),
        tx,
        rx,
        init: 0,
        ready: false,
        dead: false,
        missing: false,
        queued: vec![],
        caps: Value::Null,
        open: HashMap::new(),
        progress: BTreeMap::new(),
    })
}

#[derive(Default)]
pub struct Lsp {
    root: Option<PathBuf>,
    folders: Vec<(PathBuf, String)>,
    config: (bool, BTreeMap<String, String>),
    trust: u64,
    login_path: bool,
    servers: Vec<Server>,
    failed: HashSet<String>,
    loose: HashMap<PathBuf, bool>,
    next_id: u64,
    replies: HashMap<u64, Option<Value>>,
    pulls: HashMap<u64, PathBuf>,
    problems: BTreeMap<String, FileProblems>,
    pub checked: Vec<PathBuf>,
    pub edits: Vec<Value>,
    python: Option<String>,
    pub log: Vec<String>,
    pub epoch: u64,
    pub settled: u64,
    pub missing: Vec<(String, Option<PathBuf>)>,
    asked: HashSet<String>,
    pub offered: Option<u64>,
    pub installing: Vec<(u64, String)>,
    installed: HashSet<String>,
}

impl Lsp {
    fn is_missing(&mut self, program: String, folder: Option<PathBuf>) {
        if self.installed.remove(&program) {
            crate::ui::notify_warning(format!("{program} was installed, but Halo does not find it on PATH yet. Restart Halo to use it."));
        } else if self.asked.insert(program.clone()) {
            self.missing.push((program, folder));
        }
    }

    pub fn program_for(&self, path: &Path) -> Option<String> {
        self.config.1.get(&path.extension()?.to_string_lossy().to_lowercase()).map(|command| program_name(command))
    }

    pub fn installed(&mut self, program: &str) {
        self.installed.insert(program.to_owned());
        self.failed.clear();
        self.epoch += 1;
    }

    pub fn retain(&mut self, path: &Path, keep: impl Fn(&Diagnostic) -> bool) {
        let at = key(path);
        let Some(entry) = self.problems.get_mut(&at) else { return };
        entry.items.retain(&keep);
        entry.own.iter_mut().for_each(|own| own.retain(&keep));
        if entry.items.is_empty() {
            self.problems.remove(&at);
        }
    }

    pub fn configure(&mut self, settings: &Settings, root: Option<&Path>) {
        if !self.login_path && crate::login_path::found() {
            self.login_path = true;
            if !self.failed.is_empty() {
                self.restart();
            }
        }
        let trust = crate::trust::generation();
        if self.config.0 == settings.lsp && self.config.1 == settings.servers && self.root.as_deref() == root && self.trust == trust {
            return;
        }
        self.trust = trust;
        self.config = (settings.lsp, settings.servers.clone());
        self.root = root.map(Path::to_path_buf);
        self.restart();
    }

    pub fn set_folders(&mut self, folders: Vec<(PathBuf, String)>) {
        if let Some(change) = folders_changed(&trusted_folders(&self.folders), &trusted_folders(&folders)) {
            self.servers.iter_mut().for_each(|s| s.notify("workspace/didChangeWorkspaceFolders", change.clone()));
        }
        self.folders = folders;
    }

    pub fn restart(&mut self) {
        for server in &self.servers {
            crate::output::log("Language Servers", format!("[{}] stopped", server.name));
        }
        self.servers.clear();
        self.loose.clear();
        self.failed.clear();
        self.problems.clear();
        self.replies.clear();
        self.pulls.clear();
        self.epoch += 1;
    }

    fn note(&mut self, text: String) {
        crate::output::log("Language Servers", &text);
        self.log.push(text);
        if self.log.len() > 1200 {
            self.log.drain(..200);
        }
    }

    fn index_of(&self, path: &Path) -> Option<usize> {
        let key = key(path);
        self.servers.iter().position(|s| s.open.contains_key(&key))
    }

    fn owner(&self, path: &Path) -> Option<PathBuf> {
        let side = |f: &Path| crate::wsl::parse(f).map(|(d, _)| d);
        let owner = self.folders.iter().map(|(f, _)| f).filter(|f| path.starts_with(f)).max_by_key(|f| f.components().count());
        owner.cloned().or_else(|| self.root.clone().filter(|root| side(root) == side(path)))
    }

    fn allowed(&mut self, path: &Path, trusted: impl Fn(&Path) -> bool) -> bool {
        match self.owner(path).filter(|_| !path.starts_with(crate::remote::cache_dir())) {
            Some(folder) => trusted(&folder),
            None => {
                let Some(dir) = path.parent() else { return true };
                *self.loose.entry(dir.to_path_buf()).or_insert_with(|| crate::trust::project(dir).is_none_or(|project| trusted(&project)))
            }
        }
    }

    pub fn open(&mut self, path: &Path, text: impl FnOnce() -> String, ctx: &egui::Context) -> bool {
        let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let Some(program) = self.config.1.get(&ext).filter(|c| self.config.0 && !c.trim().is_empty()).cloned() else { return false };
        let distro = crate::wsl::parse(path).map(|(distro, _)| distro);
        if distro.is_none() && path.to_string_lossy().starts_with(r"\\") {
            return false;
        }
        if !self.allowed(path, crate::trust::trusted) {
            self.note(format!("{program} was not started for {}: its folder is not trusted. Open the folder and trust it to use a language server", path.display()));
            return false;
        }
        if self.index_of(path).is_some() {
            self.change(path, text());
            return true;
        }
        let command = match &distro {
            Some(distro) => format!("{program} [WSL: {distro}]"),
            None => program.clone(),
        };
        let index = match self.servers.iter().position(|s| s.command == command) {
            Some(index) => index,
            None if self.failed.contains(&command) => return false,
            None => {
                let root = self.owner(path).or_else(|| path.parent().map(Path::to_path_buf)).unwrap_or_default();
                match spawn(&program, &root, ctx) {
                    Ok(mut server) => {
                        self.next_id += 1;
                        server.init = self.next_id;
                        server.command = command.clone();
                        server.write(&initialize(server.init, &root, &trusted_folders(&self.folders)));
                        self.note(format!("Started {command} in {}", root.display()));
                        self.servers.push(server);
                        self.servers.len() - 1
                    }
                    Err(error) => {
                        self.note(format!("{command} did not start: {error}"));
                        self.failed.insert(command);
                        if error.ends_with(NOT_FOUND) {
                            self.is_missing(program_name(&program), None);
                        }
                        return false;
                    }
                }
            }
        };
        let target = uri(path);
        let server = &mut self.servers[index];
        server.open.insert(key(path), (target.clone(), 1));
        let document = json!({"uri": target, "languageId": language_id(path), "version": 1, "text": text()});
        server.notify("textDocument/didOpen", json!({"textDocument": document}));
        self.pull(index, path);
        true
    }

    pub fn takes_lines(&self, path: &Path) -> bool {
        let Some(server) = self.index_of(path).map(|index| &self.servers[index]).filter(|s| s.ready) else { return false };
        let sync = &server.caps["textDocumentSync"];
        sync.as_u64().or_else(|| sync["change"].as_u64()) == Some(2)
    }

    pub fn change(&mut self, path: &Path, text: String) {
        self.change_parts(path, json!([{"text": text}]));
    }

    pub fn change_lines(&mut self, path: &Path, lines: Vec<(usize, usize, String)>) {
        let part = |(line, end, text): (usize, usize, String)| json!({"range": range_json((line, 0), (line, end)), "text": text});
        self.change_parts(path, lines.into_iter().map(part).collect());
    }

    fn change_parts(&mut self, path: &Path, parts: Value) {
        let Some(index) = self.index_of(path) else { return };
        let server = &mut self.servers[index];
        let Some(entry) = server.open.get_mut(&key(path)) else { return };
        entry.1 += 1;
        let document = json!({"uri": entry.0, "version": entry.1});
        server.notify("textDocument/didChange", json!({"textDocument": document, "contentChanges": parts}));
        self.pull(index, path);
    }

    fn pull(&mut self, index: usize, path: &Path) {
        let server = &mut self.servers[index];
        if !server.ready || matches!(server.caps["diagnosticProvider"], Value::Null | Value::Bool(false)) {
            return;
        }
        let Some((target, _)) = server.open.get(&key(path)) else { return };
        self.next_id += 1;
        server.write(&json!({"jsonrpc": "2.0", "id": self.next_id, "method": "textDocument/diagnostic", "params": {"textDocument": {"uri": target}}}));
        self.pulls.insert(self.next_id, path.to_path_buf());
    }

    fn pull_all(&mut self, index: usize) {
        let open: Vec<PathBuf> = self.servers[index].open.values().filter_map(|(target, _)| path_of(target)).collect();
        for path in open {
            self.pull(index, &path);
        }
    }

    fn store(&mut self, path: PathBuf, server: &str, pulled: bool, items: Vec<Diagnostic>) {
        self.checked.push(path.clone());
        let at = key(&path);
        if self.problems.get(&at).is_none_or(|p| p.server != server) {
            if items.is_empty() {
                return;
            }
            self.problems.insert(at.clone(), FileProblems { path, server: server.to_owned(), items: vec![], own: Default::default() });
        }
        let Some(entry) = self.problems.get_mut(&at) else { return };
        entry.own[pulled as usize] = items;
        entry.items = entry.own.concat();
        entry.items.sort_by(|a, b| (a.start, a.end, &a.message).cmp(&(b.start, b.end, &b.message)));
        entry.items.dedup_by(|a, b| (a.start, a.end, &a.message) == (b.start, b.end, &b.message));
        if entry.items.is_empty() {
            self.problems.remove(&at);
        }
    }

    pub fn save(&mut self, path: &Path) {
        let own = self.index_of(path);
        for (index, server) in self.servers.iter_mut().enumerate() {
            if own == Some(index) || server.command.contains("clangd") {
                server.notify("textDocument/didSave", json!({"textDocument": {"uri": uri(path)}}));
            }
        }
    }

    pub fn close(&mut self, path: &Path) {
        self.problems.remove(&key(path));
        let Some(index) = self.index_of(path) else { return };
        let server = &mut self.servers[index];
        if let Some((target, _)) = server.open.remove(&key(path)) {
            server.notify("textDocument/didClose", json!({"textDocument": {"uri": target}}));
        }
    }

    pub fn publish(&mut self, path: PathBuf, server: &str, items: Vec<Diagnostic>) {
        self.store(path, server, false, items);
    }

    pub fn request(&mut self, path: &Path, method: &str, params: Value) -> Option<u64> {
        let index = self.index_of(path).filter(|index| self.servers[*index].can(method))?;
        self.next_id += 1;
        self.servers[index].send(json!({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params}));
        Some(self.next_id)
    }

    pub fn cancel(&mut self, path: &Path, id: u64) {
        if let Some(index) = self.index_of(path) {
            self.servers[index].notify("$/cancelRequest", json!({"id": id}));
        }
    }

    pub fn workspace_symbols(&mut self, query: &str) -> Vec<u64> {
        let mut ids = vec![];
        for server in self.servers.iter_mut().filter(|s| s.can("workspace/symbol")) {
            self.next_id += 1;
            server.send(json!({"jsonrpc": "2.0", "id": self.next_id, "method": "workspace/symbol", "params": {"query": query}}));
            ids.push(self.next_id);
        }
        ids
    }

    pub fn will_rename(&mut self, old: &Path, new: &Path) -> Vec<u64> {
        let files = json!({"files": [{"oldUri": uri(old), "newUri": uri(new)}]});
        let mut ids = vec![];
        for server in self.servers.iter_mut().filter(|s| s.ready && !s.caps["workspace"]["fileOperations"]["willRename"].is_null()) {
            self.next_id += 1;
            server.send(json!({"jsonrpc": "2.0", "id": self.next_id, "method": "workspace/willRenameFiles", "params": files}));
            ids.push(self.next_id);
        }
        ids
    }

    pub fn did_rename(&mut self, old: &Path, new: &Path) {
        let files = json!({"files": [{"oldUri": uri(old), "newUri": uri(new)}]});
        for server in self.servers.iter_mut().filter(|s| s.ready && !s.caps["workspace"]["fileOperations"]["didRename"].is_null()) {
            server.notify("workspace/didRenameFiles", files.clone());
        }
    }

    pub fn set_python(&mut self, python: Option<String>) {
        if self.python == python {
            return;
        }
        self.python = python;
        let settings = json!({"python": python_section("python", self.python.as_deref()), "pylsp": python_section("pylsp", self.python.as_deref())});
        self.servers.iter_mut().for_each(|s| s.notify("workspace/didChangeConfiguration", json!({"settings": settings})));
    }

    #[cfg(test)]
    pub fn fake(&mut self, path: &Path, caps: Value) -> (Receiver<String>, Sender<Value>) {
        let ((tx, out), (back, rx)) = (channel(), channel());
        let open = HashMap::from([(key(path), (uri(path), 1))]);
        let (command, name) = ("fake".to_owned(), "fake".to_owned());
        self.servers.push(Server { newest: Newest::default(), command, name, wsl: None, child: None, tx, rx, init: 0, ready: true, dead: false, missing: false, queued: vec![], caps, open, progress: BTreeMap::new() });
        (out, back)
    }

    pub fn take(&mut self, id: u64) -> Option<Option<Value>> {
        self.replies.remove(&id)
    }

    pub fn triggers(&self, path: &Path, provider: &str) -> Vec<char> {
        let Some(index) = self.index_of(path) else { return vec![] };
        let caps = &self.servers[index].caps[provider];
        let lists = ["triggerCharacters", "moreTriggerCharacter"].into_iter().flat_map(|key| caps[key].as_array().into_iter().flatten());
        std::iter::once(&caps["firstTriggerCharacter"]).chain(lists).filter_map(|c| c.as_str()?.chars().next()).collect()
    }

    pub fn provider(&self, path: &Path, name: &str) -> Value {
        self.index_of(path).map_or(Value::Null, |index| self.servers[index].caps[name].clone())
    }

    pub fn token_types(&self, path: &Path) -> Vec<String> {
        let Some(index) = self.index_of(path) else { return vec![] };
        let list = self.servers[index].caps["semanticTokensProvider"]["legend"]["tokenTypes"].as_array();
        list.into_iter().flatten().map(|t| t.as_str().unwrap_or_default().to_owned()).collect()
    }

    pub fn status(&self) -> Option<(String, String)> {
        let names: Vec<&str> = self.servers.iter().map(|s| s.name.as_str()).collect();
        let busy = self.servers.iter().find_map(|s| s.progress.values().next().map(|(title, detail)| format!("{}: {title} {detail}", s.name)));
        let starting = self.servers.iter().find(|s| !s.ready).map(|s| format!("{}: starting", s.name));
        (!names.is_empty()).then(|| (busy.or(starting).unwrap_or_else(|| names.join(", ")), format!("Language servers: {}", names.join(", "))))
    }

    pub fn diagnostics(&self, path: &Path) -> &[Diagnostic] {
        self.problems.get(&key(path)).map_or(&[], |p| p.items.as_slice())
    }

    pub fn problems(&self) -> impl Iterator<Item = &FileProblems> {
        self.problems.values()
    }

    pub fn severities(&self) -> BTreeMap<String, u8> {
        let worst = |p: &FileProblems| p.items.iter().map(|d| d.severity).filter(|s| *s <= 2).min();
        self.problems.values().filter_map(|p| Some((key(&notebook_of(&p.path).unwrap_or_else(|| p.path.clone())), worst(p)?))).collect()
    }

    pub fn counts(&self) -> (usize, usize) {
        let count = |severity| self.problems.values().flat_map(|p| &p.items).filter(|d| d.severity == severity).count();
        (count(1), count(2))
    }

    pub fn shift_diagnostics(&mut self, path: &Path, edited: usize, delta: isize) {
        if delta == 0 {
            return;
        }
        for item in self.problems.get_mut(&key(path)).into_iter().flat_map(|p| p.items.iter_mut().chain(p.own.iter_mut().flatten())) {
            item.start.0 = shift(item.start.0, edited, delta).unwrap_or(edited);
            item.end.0 = shift(item.end.0, edited, delta).unwrap_or(edited).max(item.start.0);
        }
    }

    pub fn poll(&mut self) {
        for index in 0..self.servers.len() {
            let messages: Vec<Value> = self.servers[index].rx.try_iter().collect();
            for mut message in messages {
                if message["method"] == NEWEST {
                    let file = message["params"].as_str().unwrap_or_default();
                    let Some(newest) = self.servers[index].newest.lock().unwrap().remove(file) else { continue };
                    message = newest;
                }
                self.handle(index, message);
            }
        }
        if self.servers.iter().any(|s| s.dead) {
            let place = |s: &Server| {
                let mut folders = s.open.values().filter(|_| s.name == "rust-analyzer").filter_map(|o| Some(path_of(&o.0)?.parent()?.to_path_buf()));
                folders.find(|f| crate::wsl::parse(f).map(|w| w.0) == s.wsl).or_else(|| Some(crate::wsl::to_windows(s.wsl.as_deref()?, "/")))
            };
            let absent: Vec<(String, Option<PathBuf>)> = self.servers.iter().filter(|s| s.dead && s.missing).map(|s| (s.name.clone(), place(s))).collect();
            for server in self.servers.iter().filter(|s| s.dead) {
                self.failed.insert(server.command.clone());
                self.problems.retain(|_, p| p.server != server.command);
                if !server.missing {
                    crate::ui::notify(format!("The language server {} stopped. Its messages are in the Output panel.", server.name));
                }
            }
            for (program, folder) in absent {
                self.is_missing(program, folder);
            }
            self.servers.retain(|s| !s.dead);
            self.epoch += 1;
        }
        if self.replies.len() > 256 {
            let oldest = self.next_id.saturating_sub(128);
            self.replies.retain(|id, _| *id > oldest);
        }
    }

    #[cfg(test)]
    pub(crate) fn fake_server(&mut self, command: &str, pull: bool, ctx: &egui::Context) -> (Receiver<(std::time::Instant, Value)>, Sender<()>) {
        let (client_reads, mut server_writes) = std::io::pipe().unwrap();
        let (server_reads, client_writes) = std::io::pipe().unwrap();
        let newest = Newest::default();
        let (tx, rx, _) = connect(client_writes, client_reads, ctx, None, newest.clone(), channel().1);
        let ((seen_tx, seen), (go, go_rx)) = (channel(), channel::<()>());
        std::thread::spawn(move || {
            let mut reader = BufReader::new(server_reads);
            let mut text = String::new();
            while let Some(message) = read_message(&mut reader) {
                let (method, id, uri) = (message["method"].clone(), message["id"].clone(), message["params"]["textDocument"]["uri"].clone());
                if let Some(changed) = message["params"]["contentChanges"][0]["text"].as_str() {
                    text = changed.to_owned();
                }
                let bad = text.contains("bad");
                let push = !pull && bad && method == "textDocument/didChange";
                if seen_tx.send((std::time::Instant::now(), message)).is_err() || (push && go_rx.recv().is_err()) {
                    break;
                }
                let items: Vec<Value> = bad.then(|| json!({"range": range_json((0, 0), (0, 3)), "severity": 1, "message": "bad"})).into_iter().collect();
                let reply = match method.as_str() {
                    Some("textDocument/diagnostic") => json!({"jsonrpc": "2.0", "id": id, "result": {"kind": "full", "items": items}}),
                    _ if push => json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri, "diagnostics": items}}),
                    _ => continue,
                };
                let _ = server_writes.write_all(frame(&reply).as_bytes());
            }
        });
        let (name, open, progress) = (command.to_owned(), HashMap::new(), BTreeMap::new());
        let caps = if pull { json!({"diagnosticProvider": {"interFileDependencies": false, "workspaceDiagnostics": false}}) } else { json!({}) };
        self.servers.push(Server { newest, command: name.clone(), name, wsl: None, child: None, tx, rx, init: 0, ready: true, dead: false, missing: false, queued: vec![], caps, open, progress });
        (seen, go)
    }

    fn handle(&mut self, index: usize, message: Value) {
        let method = message["method"].as_str().unwrap_or_default().to_owned();
        let params = &message["params"];
        let name = self.servers[index].name.clone();
        match (method.as_str(), message.get("id")) {
            ("", Some(id)) => {
                let id = id.as_u64().unwrap_or(0);
                let server = &mut self.servers[index];
                if id == server.init {
                    server.caps = message["result"]["capabilities"].clone();
                    server.ready = true;
                    server.write(&json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}));
                    for queued in std::mem::take(&mut server.queued) {
                        server.write(&queued);
                    }
                    self.pull_all(index);
                } else if let Some(path) = self.pulls.remove(&id) {
                    let result = &message["result"];
                    if message["error"]["data"]["retriggerRequest"] == true {
                        self.pull(index, &path);
                    } else if result["kind"] == "full" {
                        let items = result["items"].as_array().into_iter().flatten().map(diagnostic).collect();
                        let server = self.servers[index].command.clone();
                        self.store(path, &server, true, items);
                    }
                } else if id > 0 {
                    self.replies.insert(id, message.get("error").is_none().then(|| message["result"].clone()));
                }
            }
            (_, Some(id)) => {
                let result = match method.as_str() {
                    "workspace/configuration" => params["items"].as_array().into_iter().flatten().map(|item| python_section(item["section"].as_str().unwrap_or_default(), self.python.as_deref())).collect(),
                    "workspace/workspaceFolders" => workspace_folders(&trusted_folders(&self.folders)),
                    "workspace/applyEdit" => {
                        self.edits.push(params["edit"].clone());
                        json!({"applied": true})
                    }
                    "workspace/diagnostic/refresh" => {
                        self.pull_all(index);
                        Value::Null
                    }
                    _ => Value::Null,
                };
                self.servers[index].write(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
            }
            ("textDocument/publishDiagnostics", None) => {
                let Some(path) = params["uri"].as_str().and_then(path_of) else { return };
                let items = params["diagnostics"].as_array().into_iter().flatten().map(diagnostic).collect();
                let server = self.servers[index].command.clone();
                self.store(path, &server, false, items);
            }
            ("window/logMessage" | "window/showMessage", None) => {
                self.note(format!("[{name}] {}", params["message"].as_str().unwrap_or_default()));
            }
            ("$/stderr", None) => {
                let line = params.as_str().unwrap_or_default();
                self.servers[index].missing |= lacks_component(line);
                self.note(format!("[{name}] {line}"));
            }
            ("$/progress", None) => {
                let (token, value) = (params["token"].to_string(), &params["value"]);
                let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
                let progress = &mut self.servers[index].progress;
                match value["kind"].as_str() {
                    Some("begin") => {
                        progress.insert(token, (text("title"), text("message")));
                    }
                    Some("report") => {
                        if let Some(entry) = progress.get_mut(&token) {
                            entry.1 = match value["percentage"].as_u64() {
                                Some(percent) => format!("{} {percent}%", text("message")),
                                None => text("message"),
                            };
                        }
                    }
                    Some("end") => {
                        progress.remove(&token);
                        self.settled += 1;
                    }
                    _ => {}
                }
            }
            ("$/missing", None) => self.servers[index].missing = true,
            ("$/exit", None) => {
                self.servers[index].dead = true;
                self.note(match self.servers[index].missing {
                    true => format!("[{name}] is not installed"),
                    false => format!("[{name}] the server exited"),
                });
            }
            _ => {}
        }
    }
}
