use serde_json::{Map, Value, json};
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Code,
    Markdown,
    Raw,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Code => "code",
            Kind::Markdown => "markdown",
            Kind::Raw => "raw",
        }
    }
}

pub struct Cell {
    pub id: u64,
    pub kind: Kind,
    pub source: String,
    pub json: Value,
    chunk: String,
}

pub struct Book {
    pub cells: Vec<Cell>,
    root: Map<String, Value>,
}

static NEXT: AtomicU64 = AtomicU64::new(1);

pub fn fresh() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn is_notebook(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ipynb"))
}

pub fn joined(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

const LINES: usize = 10_000;
const LONGEST: usize = 1 << 20;
const OUTPUTS: usize = 1_000;
const NOTE: &str = "The rest of this output was not kept.\n";

pub fn lines(text: &str) -> Value {
    Value::Array(text.split_inclusive('\n').map(|l| Value::String(l.to_owned())).collect())
}

fn settle(line: &str) -> String {
    let body = line.trim_end_matches(['\r', '\n']);
    let end = if line.ends_with('\n') { "\n" } else if body.len() < line.len() { "\r" } else { "" };
    let mut row = String::new();
    for part in body.split('\r').filter(|p| !p.is_empty()) {
        let colored = part.contains('\u{1b}') || row.contains('\u{1b}');
        let kept: String = if colored { String::new() } else { row.chars().skip(part.chars().count()).collect() };
        row = part.to_owned() + &kept;
    }
    row + end
}

pub fn on_screen(text: String) -> String {
    if !text.contains('\r') {
        return text;
    }
    text.split_inclusive('\n').map(settle).collect::<String>().replace('\r', "")
}

fn append(value: &mut Value, text: &str) {
    if !value.is_array() {
        *value = lines(&joined(value));
    }
    let Some(items) = value.as_array_mut() else { return };
    let mut rest = text;
    if let Some(Value::String(last)) = items.last_mut()
        && !last.ends_with('\n')
    {
        let cut = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let moved = last.ends_with('\r') || rest[..cut].contains('\r');
        last.push_str(&rest[..cut]);
        if moved {
            *last = settle(last);
        }
        rest = &rest[cut..];
    }
    items.extend(rest.split_inclusive('\n').map(|l| Value::String(settle(l))));
}

fn pad(out: &mut String, depth: usize) {
    out.extend(std::iter::repeat_n(' ', depth));
}

fn float(f: f64) -> String {
    let Some(number) = serde_json::Number::from_f64(f) else { return "NaN".to_owned() };
    let scientific = format!("{f:e}");
    let Some((mantissa, exp)) = scientific.split_once('e') else { return number.to_string() };
    let exp: i32 = exp.parse().unwrap_or(0);
    match (-4..16).contains(&exp) {
        true => number.to_string(),
        false => format!("{mantissa}e{}{:02}", if exp < 0 { '-' } else { '+' }, exp.abs()),
    }
}

fn key(out: &mut String, key: &str) {
    out.push_str(&serde_json::to_string(key).unwrap_or_default());
    out.push_str(": ");
}

fn write(out: &mut String, value: &Value, depth: usize) {
    match value {
        Value::Array(items) if !items.is_empty() => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                out.push_str(if i == 0 { "\n" } else { ",\n" });
                pad(out, depth + 1);
                write(out, item, depth + 1);
            }
            out.push('\n');
            pad(out, depth);
            out.push(']');
        }
        Value::Object(map) if !map.is_empty() => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable();
            out.push('{');
            for (i, name) in keys.into_iter().enumerate() {
                out.push_str(if i == 0 { "\n" } else { ",\n" });
                pad(out, depth + 1);
                key(out, name);
                write(out, &map[name], depth + 1);
            }
            out.push('\n');
            pad(out, depth);
            out.push('}');
        }
        Value::Number(n) if n.is_f64() => out.push_str(&float(n.as_f64().unwrap_or_default())),
        other => out.push_str(&other.to_string()),
    }
}

fn children(text: &str, open: usize) -> Vec<(&str, Range<usize>)> {
    let bytes = text.as_bytes();
    let (mut out, mut key, mut start, mut depth, mut i) = (vec![], "", None, 0, open + 1);
    while i < bytes.len() {
        let begin = i;
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += 1 + usize::from(bytes[i] == b'\\');
                }
            }
            b'[' | b'{' => depth += 1,
            b']' | b'}' | b',' if depth == 0 => {
                out.extend(start.take().map(|from| (std::mem::take(&mut key), from..i)));
                if bytes[i] != b',' {
                    break;
                }
                i += 1;
                continue;
            }
            b']' | b'}' => depth -= 1,
            b':' if depth == 0 => {
                key = start.take().and_then(|from| text.get(from..i)).unwrap_or_default().trim().trim_matches('"');
                i += 1;
                continue;
            }
            c if c.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            _ => {}
        }
        start.get_or_insert(begin);
        i += 1;
    }
    out
}

fn decoded_to(text: &str, string: Range<usize>, pos: usize) -> usize {
    let count = |end: usize| serde_json::from_str::<String>(&format!("{}\"", text.get(string.start..end)?)).ok().map(|s| s.chars().count());
    let last = pos.clamp(string.start + 1, (string.end - 1).max(string.start + 1));
    (string.start + 1..=last).rev().take(12).find_map(count).unwrap_or(0)
}

pub fn locate(text: &str, pos: usize) -> Option<(usize, Option<usize>)> {
    let root = text.find('{')?;
    let member = |open: usize, name: &str| children(text, open).into_iter().find(|c| c.0 == name).map(|c| c.1);
    let cells = member(root, "cells").filter(|c| c.contains(&pos))?;
    let (at, (_, cell)) = children(text, cells.start).into_iter().enumerate().find(|(_, c)| pos < c.1.end)?;
    let Some(source) = member(cell.start, "source").filter(|s| s.contains(&pos)) else { return Some((at, None)) };
    let strings = match text.as_bytes()[source.start] {
        b'[' => children(text, source.start).into_iter().map(|c| c.1).collect(),
        _ => vec![source],
    };
    Some((at, Some(strings.into_iter().take_while(|s| s.start <= pos).map(|s| decoded_to(text, s, pos)).sum())))
}

fn kind_of(value: &Value) -> Kind {
    match value["cell_type"].as_str() {
        Some("code") => Kind::Code,
        Some("markdown") => Kind::Markdown,
        _ => Kind::Raw,
    }
}

impl Cell {
    fn new(json: Value) -> Self {
        Self { id: fresh(), kind: kind_of(&json), source: joined(&json["source"]), json, chunk: String::new() }
    }

    pub fn outputs(&self) -> &[Value] {
        self.json["outputs"].as_array().map_or(&[], Vec::as_slice)
    }

    pub fn count(&self) -> Option<u64> {
        self.json["execution_count"].as_u64()
    }

    fn outputs_mut(&mut self) -> &mut Vec<Value> {
        self.chunk.clear();
        if !self.json["outputs"].is_array() {
            self.json["outputs"] = json!([]);
        }
        self.json["outputs"].as_array_mut().expect("outputs is an array")
    }
}

impl Book {
    pub fn empty() -> Self {
        let root = json!({
            "metadata": {"kernelspec": {"display_name": "Python 3", "language": "python", "name": "python3"}, "language_info": {"name": "python"}},
            "nbformat": 4,
            "nbformat_minor": 5
        });
        Self { cells: vec![], root: root.as_object().cloned().unwrap_or_default() }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        if text.trim().is_empty() {
            return Ok(Self::empty());
        }
        let value: Value = serde_json::from_str(text).map_err(|e| format!("This notebook is not valid JSON ({e}), so it opened as text."))?;
        let Value::Object(mut root) = value else { return Err("This notebook is not a JSON object, so it opened as text.".into()) };
        match root.get("nbformat").and_then(Value::as_u64) {
            Some(4) => {}
            Some(n) => return Err(format!("This notebook uses nbformat {n}. Only nbformat 4 opens as a notebook, so it opened as text.")),
            None => return Err("This notebook has no nbformat version, so it opened as text.".into()),
        }
        let Some(Value::Array(cells)) = root.remove("cells") else { return Err("This notebook has no cell list, so it opened as text.".into()) };
        if cells.iter().any(|c| !c.is_object() || !c["cell_type"].is_string()) {
            return Err("This notebook has a damaged cell, so it opened as text.".into());
        }
        Ok(Self { cells: cells.into_iter().map(Cell::new).collect(), root })
    }

    pub fn adopt(&mut self, old: &Self) {
        let named: HashMap<&str, usize> = old.cells.iter().enumerate().rev().filter_map(|(i, c)| Some((c.json["id"].as_str()?, i))).collect();
        let (mut pairs, mut used, mut left) = (vec![], vec![false; old.cells.len()], VecDeque::new());
        for (i, cell) in self.cells.iter().enumerate() {
            match cell.json["id"].as_str().and_then(|id| named.get(id)).filter(|j| !used[**j]) {
                Some(&j) => {
                    used[j] = true;
                    pairs.push((i, j));
                }
                None => left.push_back(i),
            }
        }
        let mut rest: VecDeque<usize> = (0..used.len()).filter(|j| !used[*j]).collect();
        let same = |i: usize, j: usize| self.cells[i].kind == old.cells[j].kind && self.cells[i].source == old.cells[j].source;
        while let (Some(&i), Some(&j)) = (left.front(), rest.front())
            && same(i, j)
        {
            pairs.extend(left.pop_front().zip(rest.pop_front()));
        }
        while let (Some(&i), Some(&j)) = (left.back(), rest.back())
            && same(i, j)
        {
            pairs.extend(left.pop_back().zip(rest.pop_back()));
        }
        if left.len() == rest.len() {
            pairs.extend(left.into_iter().zip(rest));
        } else {
            for i in left {
                if let Some(at) = rest.iter().position(|j| same(i, *j)) {
                    pairs.extend(rest.remove(at).map(|j| (i, j)));
                }
            }
        }
        for (i, j) in pairs {
            self.cells[i].id = old.cells[j].id;
        }
    }

    pub fn carry(&mut self, old: &Self, ids: &std::collections::HashSet<u64>) {
        for cell in self.cells.iter_mut().filter(|c| c.kind == Kind::Code && ids.contains(&c.id)) {
            if let Some(from) = old.cells.iter().find(|c| c.id == cell.id && c.kind == Kind::Code) {
                for key in ["outputs", "execution_count"] {
                    cell.json[key] = from.json[key].clone();
                }
                cell.chunk.clear();
            }
        }
    }

    pub fn text(&mut self) -> String {
        for cell in self.cells.iter_mut().filter(|c| c.chunk.is_empty()) {
            write(&mut cell.chunk, &cell.json, 2);
        }
        let mut names: Vec<&str> = self.root.keys().map(String::as_str).chain(["cells"]).collect();
        names.sort_unstable();
        let mut out = String::with_capacity(self.cells.iter().map(|c| c.chunk.len() + 4).sum::<usize>() + 512);
        out.push('{');
        for (i, name) in names.into_iter().enumerate() {
            out.push_str(if i == 0 { "\n " } else { ",\n " });
            key(&mut out, name);
            match name {
                "cells" if self.cells.is_empty() => out.push_str("[]"),
                "cells" => {
                    out.push('[');
                    for (n, cell) in self.cells.iter().enumerate() {
                        out.push_str(if n == 0 { "\n  " } else { ",\n  " });
                        out.push_str(&cell.chunk);
                    }
                    out.push_str("\n ]");
                }
                _ => write(&mut out, &self.root[name], 1),
            }
        }
        out.push_str("\n}\n");
        out
    }

    pub fn language(&self) -> String {
        let meta = self.root.get("metadata").unwrap_or(&Value::Null);
        let found = meta["kernelspec"]["language"].as_str().or(meta["language_info"]["name"].as_str());
        found.unwrap_or("python").to_owned()
    }

    fn new_id(&self) -> String {
        use std::hash::{Hash, Hasher};
        loop {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (std::time::SystemTime::now(), fresh()).hash(&mut hasher);
            let id = format!("{:08x}", (hasher.finish() >> 32) as u32);
            if !self.cells.iter().any(|c| c.json["id"].as_str() == Some(&id)) {
                return id;
            }
        }
    }

    pub fn insert(&mut self, at: usize, kind: Kind, source: &str) -> usize {
        let mut cell = json!({"cell_type": kind.name(), "metadata": {}, "source": lines(source)});
        if kind == Kind::Code {
            cell["execution_count"] = Value::Null;
            cell["outputs"] = json!([]);
        }
        if self.root.get("nbformat_minor").and_then(Value::as_u64).unwrap_or(0) >= 5 {
            cell["id"] = Value::String(self.new_id());
        }
        let at = at.min(self.cells.len());
        self.cells.insert(at, Cell::new(cell));
        at
    }

    pub fn set_source(&mut self, at: usize) {
        let Some(cell) = self.cells.get_mut(at) else { return };
        cell.json["source"] = match cell.json["source"].is_string() {
            true => Value::String(cell.source.clone()),
            false => lines(&cell.source),
        };
        cell.chunk.clear();
    }

    pub fn set_kind(&mut self, at: usize, kind: Kind) {
        let Some(cell) = self.cells.get_mut(at).filter(|c| c.kind != kind) else { return };
        let Some(obj) = cell.json.as_object_mut() else { return };
        obj.insert("cell_type".into(), kind.name().into());
        match kind {
            Kind::Code => {
                obj.remove("attachments");
                obj.insert("execution_count".into(), Value::Null);
                obj.insert("outputs".into(), json!([]));
            }
            _ => {
                obj.remove("execution_count");
                obj.remove("outputs");
            }
        }
        (cell.kind, cell.chunk) = (kind, String::new());
    }

    pub fn split(&mut self, at: usize, pos: usize) -> Option<usize> {
        let cell = self.cells.get(at)?;
        let byte = cell.source.char_indices().nth(pos).map_or(cell.source.len(), |(b, _)| b);
        let (head, tail) = cell.source.split_at(byte);
        let (head, tail, kind) = (head.trim_end_matches('\n').to_owned(), tail.trim_start_matches('\n').to_owned(), cell.kind);
        self.cells[at].source = head;
        self.set_source(at);
        let attached = self.cells[at].json.get("attachments").filter(|_| tail.contains("attachment:")).cloned();
        let new = self.insert(at + 1, kind, &tail);
        if let Some(attached) = attached {
            self.cells[new].json["attachments"] = attached;
        }
        Some(new)
    }

    pub fn merge(&mut self, at: usize) -> bool {
        if at + 1 >= self.cells.len() {
            return false;
        }
        let mut next = self.cells.remove(at + 1);
        let cell = &mut self.cells[at];
        if cell.kind != Kind::Code
            && let Some(Value::Object(found)) = next.json.get("attachments").cloned()
        {
            if !cell.json["attachments"].is_object() {
                cell.json["attachments"] = json!({});
            }
            let mine = &mut cell.json["attachments"];
            for (name, data) in found {
                let (mut to, mut n) = (name.clone(), 1);
                while mine.get(&to).is_some_and(|d| *d != data) {
                    n += 1;
                    to = format!("{n}-{name}");
                }
                if to != name {
                    for space in [" ", "%20"] {
                        let link = |name: &str| format!("attachment:{}", name.replace(' ', space));
                        next.source = next.source.replace(&link(&name), &link(&to));
                    }
                }
                mine[to] = data;
            }
        }
        if !cell.source.is_empty() && !next.source.is_empty() {
            cell.source.push('\n');
        }
        cell.source.push_str(&next.source);
        self.set_source(at);
        self.clear_outputs(at);
        true
    }

    pub fn clear_outputs(&mut self, at: usize) -> bool {
        let Some(cell) = self.cells.get_mut(at).filter(|c| c.kind == Kind::Code) else { return false };
        let changed = !cell.outputs().is_empty() || !cell.json["execution_count"].is_null();
        if changed {
            cell.outputs_mut().clear();
            cell.json["execution_count"] = Value::Null;
        }
        changed
    }

    pub fn stream(&mut self, at: usize, name: &str, text: &str) {
        let Some(cell) = self.cells.get_mut(at) else { return };
        let outputs = cell.outputs_mut();
        if outputs.last().is_some_and(|o| o["text"][0] == NOTE) {
            return;
        }
        let last = outputs.last().filter(|o| o["output_type"] == "stream" && o["name"] == name).map(|o| o["text"].as_array().map_or(&[] as &[Value], Vec::as_slice));
        let (rows, bytes) = last.map_or((0, 0), |l| (l.len(), l.iter().filter_map(Value::as_str).map(str::len).sum()));
        let room = if last.is_some() || outputs.len() < OUTPUTS { LONGEST.saturating_sub(bytes) } else { 0 };
        let mut cut = text.split_inclusive('\n').take(LINES.saturating_sub(rows)).map(str::len).sum::<usize>().min(room);
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        let (kept, open) = (&text[..cut], last.is_some());
        match outputs.last_mut().filter(|_| open) {
            _ if kept.is_empty() => {}
            Some(last) => append(&mut last["text"], kept),
            None => {
                let mut text = json!([]);
                append(&mut text, kept);
                outputs.push(json!({"name": name, "output_type": "stream", "text": text}));
            }
        }
        if cut < text.len() {
            outputs.push(json!({"name": "stderr", "output_type": "stream", "text": [NOTE]}));
        }
    }

    pub fn add_output(&mut self, at: usize, output: Value) {
        let Some(cell) = self.cells.get_mut(at) else { return };
        let outputs = cell.outputs_mut();
        if output["output_type"] != "display_data" || outputs.len() < OUTPUTS {
            outputs.push(output);
        } else if outputs.last().is_none_or(|o| o["text"][0] != NOTE) {
            outputs.push(json!({"name": "stderr", "output_type": "stream", "text": [NOTE]}));
        }
    }

    pub fn set_count(&mut self, at: usize, count: Option<u64>) {
        if let Some(cell) = self.cells.get_mut(at).filter(|c| c.kind == Kind::Code) {
            cell.json["execution_count"] = count.map_or(Value::Null, Value::from);
            cell.chunk.clear();
        }
    }
}

pub fn data_output(count: Option<u64>, data: Map<String, Value>) -> Value {
    let data: Map<String, Value> = data
        .into_iter()
        .map(|(mime, value)| match value {
            Value::String(text) if !mime.starts_with("image/") => (mime, lines(&text)),
            other => (mime, other),
        })
        .collect();
    match count {
        Some(n) => json!({"data": data, "execution_count": n, "metadata": {}, "output_type": "execute_result"}),
        None => json!({"data": data, "metadata": {}, "output_type": "display_data"}),
    }
}

pub fn error_output(ename: &str, evalue: &str, traceback: Vec<String>) -> Value {
    json!({"ename": ename, "evalue": evalue, "output_type": "error", "traceback": traceback})
}

pub fn marker(line: &str) -> Option<bool> {
    let rest = line.strip_prefix('#')?.trim_start_matches([' ', '\t']).strip_prefix("%%")?;
    Some(rest.contains("[markdown]") || rest.contains("[md]"))
}

pub fn marker_lines(rope: &ropey::Rope) -> Vec<usize> {
    let mut out = vec![];
    for (n, line) in rope.lines().enumerate() {
        if line.len_bytes() >= 3 && line.byte(0) == b'#' {
            let head: String = line.chars().take(64).collect();
            if marker(&head).is_some() {
                out.push(n);
            }
        }
    }
    out
}

pub struct PyCell {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

pub fn py_cells(text: &str) -> Vec<PyCell> {
    let all: Vec<&str> = text.split('\n').collect();
    let marks: Vec<(usize, bool)> = all.iter().enumerate().filter_map(|(n, l)| Some((n, marker(l)?))).collect();
    marks
        .iter()
        .enumerate()
        .map(|(i, &(start, md))| PyCell { start, end: marks.get(i + 1).map_or(all.len(), |m| m.0), kind: if md { Kind::Markdown } else { Kind::Code } })
        .collect()
}

pub fn py_source(text: &str, from: usize, to: usize, kind: Kind) -> String {
    let body: Vec<&str> = text.split('\n').skip(from).take(to.saturating_sub(from)).map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let raw = body.join("\n");
    let quoted = raw.trim().strip_prefix("\"\"\"").and_then(|t| t.strip_suffix("\"\"\"")).filter(|_| kind == Kind::Markdown);
    let joined = match (quoted, kind) {
        (Some(inner), _) => inner.to_owned(),
        (None, Kind::Markdown) => body.iter().map(|l| l.strip_prefix("# ").or(l.strip_prefix('#')).unwrap_or(l)).collect::<Vec<_>>().join("\n"),
        _ => raw.clone(),
    };
    joined.trim_matches('\n').trim_end().to_owned()
}

impl Book {
    pub fn from_py(text: &str) -> Self {
        let mut book = Self::empty();
        let cells = py_cells(text);
        let first = cells.first().map_or(text.split('\n').count(), |c| c.start);
        let preamble = py_source(text, 0, first, Kind::Code);
        if !preamble.trim().is_empty() {
            book.insert(usize::MAX, Kind::Code, &preamble);
        }
        for cell in cells {
            book.insert(usize::MAX, cell.kind, &py_source(text, cell.start + 1, cell.end, cell.kind));
        }
        book
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_that_never_stops_printing_keeps_a_limited_output() {
        let book = |send: &dyn Fn(&mut Book)| {
            let mut book = Book::parse(r#"{"nbformat": 4, "cells": []}"#).unwrap();
            book.insert(0, Kind::Code, "x");
            send(&mut book);
            let outputs = book.cells[0].outputs().to_vec();
            assert_eq!(outputs.last().unwrap()["text"], json!([NOTE]));
            assert_eq!(outputs.iter().filter(|o| o["text"][0] == NOTE).count(), 1);
            outputs
        };
        let rows = book(&|b: &mut Book| (0..=LINES / 100).for_each(|_| b.stream(0, "stdout", &"y\n".repeat(100))));
        assert_eq!((rows.len(), rows[0]["text"].as_array().unwrap().len()), (2, LINES));
        let long = book(&|b: &mut Book| (0..3).for_each(|_| b.stream(0, "stdout", &"é".repeat(LONGEST / 3))));
        assert!((LONGEST - 1..=LONGEST).contains(&long[0]["text"][0].as_str().unwrap().len()));
        let mixed = book(&|b: &mut Book| (0..OUTPUTS + 50).for_each(|i| b.stream(0, if i % 2 == 0 { "stdout" } else { "stderr" }, "z\n")));
        assert_eq!(mixed.len(), OUTPUTS + 1);
    }

    #[test]
    fn carriage_returns_overwrite_the_line() {
        let mut book = Book::parse("").unwrap();
        assert_eq!(book.language(), "python");
        book.insert(0, Kind::Code, "x");
        for text in ["start\n 10%", "\r 50%", "\r100%\r", "\n", "done\r\n", "abc\rX", "\n"] {
            book.stream(0, "stderr", text);
        }
        assert_eq!(book.cells[0].outputs()[0]["text"], json!(["start\n", "100%\n", "done\n", "Xbc\n"]));
        assert_eq!(on_screen("1%\r2%\r\u{1b}[31m3%\r".into()), "\u{1b}[31m3%");
        for _ in 0..OUTPUTS + 5 {
            book.add_output(0, json!({"output_type": "display_data", "data": {}, "metadata": {}}));
        }
        assert_eq!(book.cells[0].outputs().len(), OUTPUTS + 1);
        book.add_output(0, error_output("E", "v", vec![]));
        assert_eq!(book.cells[0].outputs().last().unwrap()["ename"], "E");
    }

    #[test]
    fn a_changed_text_keeps_the_cells_it_still_has() {
        for bare in [false, true] {
            let make = |sources: &[&str]| {
                let mut book = Book::empty();
                for (n, source) in sources.iter().enumerate() {
                    book.insert(usize::MAX, Kind::Code, source);
                    match bare {
                        true => drop(book.cells[n].json.as_object_mut().unwrap().remove("id")),
                        false => book.cells[n].json["id"] = json!(source.trim_end_matches('!')),
                    }
                }
                book
            };
            let ids = |book: &Book| book.cells.iter().map(|c| c.id).collect::<Vec<_>>();
            let old = make(&["a", "b", "c"]);
            let mut typed = make(&["a", "b!", "c"]);
            typed.adopt(&old);
            assert_eq!(ids(&typed), ids(&old));
            let mut fewer = make(&["a", "c"]);
            fewer.adopt(&old);
            assert_eq!(ids(&fewer), [old.cells[0].id, old.cells[2].id]);
            let mut more = make(&["a", "new", "b", "c"]);
            more.adopt(&old);
            assert_eq!(ids(&more)[2..], ids(&old)[1..]);
            assert!(!ids(&old).contains(&more.cells[1].id));
        }
    }

    #[test]
    fn a_place_in_the_file_is_found_in_its_cell() {
        let at = |needle: &str| locate(JUPYTER, JUPYTER.find(needle).unwrap());
        assert_eq!(at("Title"), Some((0, Some(2))));
        assert_eq!(at("text* with"), Some((0, Some(15))));
        assert_eq!(at("x + 1"), Some((1, Some(22))));
        assert_eq!(at("print(single)"), Some((2, Some(25))));
        assert_eq!(at("quoted"), Some((1, None)));
        assert_eq!(at("ipykernel"), None);
        assert_eq!(locate("[1, 2", 3), None);
        assert_eq!(locate("{\"cells\": [{\"source\": [\"a", 24), None);
    }

    #[test]
    fn merged_and_split_markdown_keeps_its_images() {
        let mut book = Book::empty();
        for (n, text) in ["![a](attachment:image.png)", "![b](attachment:image.png) ![c](attachment:own.png)"].iter().enumerate() {
            book.insert(usize::MAX, Kind::Markdown, text);
            book.cells[n].json["attachments"] = json!({"image.png": {"image/png": n.to_string()}});
        }
        book.cells[1].json["attachments"]["own.png"] = json!({"image/png": "own"});
        assert!(book.merge(0));
        assert_eq!(book.cells[0].source, "![a](attachment:image.png)\n![b](attachment:2-image.png) ![c](attachment:own.png)");
        let all = &book.cells[0].json["attachments"];
        assert_eq!((&all["image.png"]["image/png"], &all["2-image.png"]["image/png"], &all["own.png"]["image/png"]), (&json!("0"), &json!("1"), &json!("own")));
        let new = book.split(0, 27).unwrap();
        assert_eq!(book.cells[new].json["attachments"]["2-image.png"]["image/png"], "1");
    }

    const JUPYTER: &str = r##"{
 "cells": [
  {
   "attachments": {
    "image.png": {
     "image/png": "iVBORw0KGgo="
    }
   },
   "cell_type": "markdown",
   "id": "a1b2c3d4",
   "metadata": {
    "tags": [
     "intro"
    ]
   },
   "source": [
    "# Title\n",
    "\n",
    "Some *text* with ünïcödé and a tab\t.\n",
    "![image](attachment:image.png)"
   ]
  },
  {
   "cell_type": "code",
   "execution_count": 3,
   "id": "e5f6a7b8",
   "metadata": {
    "collapsed": false,
    "scrolled": true,
    "x-unknown": {
     "big": 1e+16,
     "ratio": 0.5,
     "small": 1e-05
    }
   },
   "outputs": [
    {
     "name": "stdout",
     "output_type": "stream",
     "text": [
      "hello\n",
      "world \"quoted\" \\ slash\n"
     ]
    },
    {
     "data": {
      "image/png": "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGD4DwABBAEAwS2OUAAAAABJRU5ErkJggg==\n",
      "text/plain": [
       "<Figure size 640x480>"
      ]
     },
     "metadata": {
      "needs_background": "light"
     },
     "output_type": "display_data"
    },
    {
     "data": {
      "text/plain": [
       "42"
      ]
     },
     "execution_count": 3,
     "metadata": {},
     "output_type": "execute_result"
    },
    {
     "output_type": "widget_future_type",
     "payload": [
      1,
      2.5,
      null,
      true
     ]
    }
   ],
   "source": [
    "print('hello')\n",
    "x = 41\n",
    "x + 1"
   ]
  },
  {
   "cell_type": "code",
   "execution_count": null,
   "id": "c0ffee00",
   "metadata": {},
   "outputs": [],
   "source": "single = 'string source'\nprint(single)"
  },
  {
   "cell_type": "raw",
   "id": "0000aaaa",
   "metadata": {},
   "source": []
  }
 ],
 "metadata": {
  "kernelspec": {
   "display_name": "Python 3 (ipykernel)",
   "language": "python",
   "name": "python3"
  },
  "language_info": {
   "codemirror_mode": {
    "name": "ipython",
    "version": 3
   },
   "name": "python",
   "version": "3.12.1"
  },
  "x-custom": "\u001b[31mred\u001b[0m"
 },
 "nbformat": 4,
 "nbformat_minor": 5
}
"##;

    const OLD: &str = "{\n \"cells\": [],\n \"metadata\": {},\n \"nbformat\": 4,\n \"nbformat_minor\": 2\n}\n";

    #[test]
    fn real_world_notebooks_round_trip_byte_for_byte() {
        for text in [JUPYTER, OLD] {
            let mut book = Book::parse(text).unwrap();
            assert_eq!(book.text(), text);
        }
        let book = Book::parse(JUPYTER).unwrap();
        assert_eq!(book.cells.len(), 4);
        assert_eq!(book.cells[1].source, "print('hello')\nx = 41\nx + 1");
        assert_eq!(book.cells[2].source, "single = 'string source'\nprint(single)");
        assert_eq!((book.cells[0].kind, book.cells[1].kind, book.cells[3].kind), (Kind::Markdown, Kind::Code, Kind::Raw));
        assert_eq!(book.cells[1].outputs().len(), 4);
        assert_eq!(book.cells[1].count(), Some(3));
        assert_eq!(book.language(), "python");
        assert_eq!(float(1e-5), "1e-05");
        assert_eq!(float(1.5e300), "1.5e+300");
        assert_eq!(float(0.25), "0.25");
        assert_eq!(float(1e15), "1000000000000000.0");
        assert_eq!(float(1e16), "1e+16");
        assert_eq!(float(-2.5e-7), "-2.5e-07");
        assert_eq!(float(0.0001), "0.0001");
        assert_eq!(float(100.0), "100.0");
    }

    #[test]
    fn edits_change_only_what_they_should() {
        let mut book = Book::parse(JUPYTER).unwrap();
        book.cells[2].source = "single = 'changed'".into();
        book.set_source(2);
        let after = book.text();
        let (old, new): (Vec<&str>, Vec<&str>) = (JUPYTER.lines().collect(), after.lines().collect());
        assert_eq!(old.len(), new.len());
        let changed: Vec<usize> = (0..old.len()).filter(|i| old[*i] != new[*i]).collect();
        assert_eq!(changed.len(), 1);
        assert_eq!(new[changed[0]], "   \"source\": \"single = 'changed'\"");
        book.cells[1].source.push_str("\ny = 2");
        book.set_source(1);
        let text = book.text();
        assert!(text.contains("    \"x + 1\\n\",\n    \"y = 2\"\n"), "{text}");
        assert!(text.contains("\"x-unknown\"") && text.contains("\"widget_future_type\"") && text.contains("\"attachments\""));
        assert!(text.contains("\"small\": 1e-05") && text.contains("\"big\": 1e+16"));
    }

    #[test]
    fn cell_operations() {
        let mut book = Book::parse(OLD).unwrap();
        assert_eq!(book.insert(0, Kind::Code, "a = 1\nb = 2"), 0);
        assert!(book.cells[0].json.get("id").is_none());
        assert_eq!(book.insert(9, Kind::Markdown, "# hi"), 1);
        assert_eq!(book.split(0, 6), Some(1));
        assert_eq!(book.cells.iter().map(|c| c.source.as_str()).collect::<Vec<_>>(), ["a = 1", "b = 2", "# hi"]);
        book.cells.swap(1, 2);
        assert_eq!(book.cells[1].kind, Kind::Markdown);
        book.set_kind(1, Kind::Code);
        assert!(book.cells[1].json["outputs"].is_array() && book.cells[1].json["execution_count"].is_null());
        book.set_kind(2, Kind::Markdown);
        assert!(book.cells[2].json.get("outputs").is_none() && book.cells[2].json["cell_type"] == "markdown");
        let mut bare = Book::parse(r#"{"nbformat": 4, "cells": []}"#).unwrap();
        assert_eq!(bare.language(), "python");
        bare.insert(0, Kind::Code, "x");
        assert_eq!(Book::parse(&bare.text()).unwrap().cells.len(), 1);
        book.stream(0, "stdout", "par");
        book.stream(0, "stdout", "tial\nnext\n");
        book.stream(0, "stderr", "oops\n");
        book.set_count(0, Some(7));
        assert_eq!(book.cells[0].outputs()[0]["text"], json!(["partial\n", "next\n"]));
        assert_eq!(book.cells[0].outputs().len(), 2);
        assert!(book.merge(0));
        assert_eq!(book.cells[0].source, "a = 1\n# hi");
        assert!(book.cells[0].outputs().is_empty() && book.cells[0].count().is_none());
        let removed = book.cells.remove(1);
        assert_eq!(removed.source, "b = 2");
        let mut fresh = Book::empty();
        fresh.insert(0, Kind::Code, "x");
        let id = fresh.cells[0].json["id"].as_str().unwrap().to_owned();
        assert_eq!(id.len(), 8);
        let text = fresh.text();
        let mut again = Book::parse(&text).unwrap();
        assert_eq!(again.text(), text);
        assert!(Book::parse("{\"nbformat\": 3, \"worksheets\": []}").err().unwrap().contains("nbformat 3"));
        assert!(Book::parse("{ not json").is_err());
        assert!(Book::parse("{\"nbformat\": 4, \"cells\": [1]}").is_err());
    }

    #[test]
    fn outputs_use_jupyter_shapes() {
        let mut data = Map::new();
        data.insert("text/plain".into(), "a\nb".into());
        data.insert("image/png".into(), "AAAA".into());
        let out = data_output(Some(2), data);
        assert_eq!(out["data"]["text/plain"], json!(["a\n", "b"]));
        assert_eq!(out["data"]["image/png"], "AAAA");
        assert_eq!(out["output_type"], "execute_result");
        assert_eq!(error_output("E", "v", vec!["t".into()])["traceback"], json!(["t"]));
    }

    #[test]
    fn percent_markers_split_python_files() {
        let text = "import os\n\n# %%\nx = 1\n\n#%% [markdown]\n# # Title\n# body\n# %% second\nprint(x)\n";
        let cells = py_cells(text);
        assert_eq!(cells.iter().map(|c| (c.start, c.end, c.kind)).collect::<Vec<_>>(), [(2, 5, Kind::Code), (5, 8, Kind::Markdown), (8, 11, Kind::Code)]);
        assert_eq!(py_source(text, 3, 5, Kind::Code), "x = 1");
        assert_eq!(py_source(text, 6, 8, Kind::Markdown), "# Title\nbody");
        assert_eq!(marker("# %% [md]"), Some(true));
        assert_eq!(marker("x = 1 # %%"), None);
        assert_eq!(marker_lines(&ropey::Rope::from_str(text)), [2, 5, 8]);
        let book = Book::from_py(text);
        let summary: Vec<(Kind, &str)> = book.cells.iter().map(|c| (c.kind, c.source.as_str())).collect();
        assert_eq!(summary, [(Kind::Code, "import os"), (Kind::Code, "x = 1"), (Kind::Markdown, "# Title\nbody"), (Kind::Code, "print(x)")]);
        assert_eq!(py_source("# %% [markdown]\n\"\"\"\n# Head\n\"\"\"\n", 1, 4, Kind::Markdown), "# Head");
    }
}
