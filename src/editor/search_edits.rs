use super::buffer::{After, Document, Encoding, Kind, Sel};
use super::search_editor::{MAX_LINE, header_lines, is, numbered, plural};
use super::{Editors, diff};
use crate::ui;
use eframe::egui;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::JoinHandle;

pub(super) const GAP: &str = "  ...";

#[derive(Clone, Debug, PartialEq)]
struct Shown {
    text: String,
    matched: bool,
}

impl Shown {
    fn cut(&self) -> String {
        self.text.chars().take(MAX_LINE).map(|c| if c == '\r' { ' ' } else { c }).collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Run {
    first: usize,
    lines: Vec<Shown>,
}

impl Run {
    fn range(&self) -> Range<usize> {
        self.first..self.first + self.lines.len()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Found {
    path: PathBuf,
    name: String,
    hash: u64,
    runs: Vec<Run>,
    old_breaks: bool,
    taken: Arc<OnceLock<()>>,
}

pub(super) type Results = Receiver<(String, Vec<Found>)>;

#[derive(Clone, Debug, PartialEq)]
struct Splice {
    at: usize,
    count: usize,
    lines: Vec<String>,
}

fn hash_of(text: &str) -> u64 {
    let mut hash = DefaultHasher::new();
    text.hash(&mut hash);
    hash.finish()
}

fn number_of(text: &str) -> Option<(usize, &str)> {
    let digits = text.strip_prefix("  ")?.trim_start_matches(' ');
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    Some((digits[..end].parse().ok()?, &digits[end..]))
}

fn labels(text: &str) -> Vec<usize> {
    let (mut out, mut rest, mut first) = (vec![], text.trim_start(), true);
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let end = rest[at..].find(|c: char| !c.is_ascii_digit()).map_or(rest.len(), |end| at + end);
        if (first && at == 0) || rest[end..].is_empty() || rest[end..].starts_with([':', ' ']) {
            out.extend(rest[at..end].parse::<usize>().ok());
        }
        first = false;
        rest = &rest[end..];
    }
    out
}

pub(super) fn lead(buf: &Document, line: usize) -> usize {
    if !buf.has_results() || line >= buf.lines() {
        return 0;
    }
    let text = buf.line_text(line);
    numbered(&text).map_or(0, |(_, _, prefix)| text[..prefix].chars().count())
}

impl Found {
    pub(super) fn new(path: &Path, name: String, text: &str, hits: &[usize], context: usize) -> Self {
        let source: Vec<&str> = text.lines().collect();
        let mut shown = BTreeMap::new();
        for &line in hits {
            for at in line.saturating_sub(context).max(1)..=(line + context).min(source.len()) {
                *shown.entry(at).or_insert(false) |= at == line;
            }
        }
        let mut runs: Vec<Run> = vec![];
        for (at, matched) in shown {
            let line = Shown { text: source[at - 1].to_owned(), matched };
            match runs.last_mut().filter(|run| run.range().end == at) {
                Some(run) => run.lines.push(line),
                None => runs.push(Run { first: at, lines: vec![line] }),
            }
        }
        Self { path: path.to_path_buf(), name, hash: hash_of(text), runs, old_breaks: text.contains('\r'), taken: Arc::default() }
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    fn width(&self) -> usize {
        self.runs.last().map_or(1, |run| (run.range().end - 1).to_string().len())
    }

    fn body(&self) -> String {
        let run = |run: &Run| {
            let line = |(at, line): (usize, &Shown)| format!("{}{}", self.prefix(at, line.matched), line.cut());
            (run.first..).zip(&run.lines).map(line).collect::<Vec<_>>().join("\n")
        };
        self.runs.iter().map(run).collect::<Vec<_>>().join(&format!("\n{GAP}\n"))
    }

    pub(super) fn block(&self) -> String {
        format!("\n{}:\n{}\n", self.name, self.body())
    }

    fn line(&self, number: usize) -> Option<&Shown> {
        self.runs.iter().find(|run| run.range().contains(&number)).map(|run| &run.lines[number - run.first])
    }

    fn prefix(&self, number: usize, matched: bool) -> String {
        format!("  {number:>0$}{1} ", self.width(), if matched { ':' } else { ' ' })
    }

    fn strip<'a>(&self, text: &'a str, number: usize) -> Option<&'a str> {
        let prefix = self.prefix(number, self.line(number)?.matched);
        text.strip_prefix(&prefix).or_else(|| (text.trim_end() == prefix.trim_end()).then_some(""))
    }

    fn unclear(&self, parts: &[Vec<(Option<usize>, String)>]) -> Option<usize> {
        let whole = parts.len() == self.runs.len();
        let lines: Vec<(usize, usize, bool)> = parts
            .iter()
            .enumerate()
            .flat_map(|(part, lines)| lines.iter().map(move |line| (part, line)))
            .filter_map(|(part, (number, text))| Some((part, (*number)?, text)))
            .map(|(part, number, text)| (part, number, self.line(number).is_some_and(|line| line.cut() == *text)))
            .collect();
        let mut least = vec![usize::MAX; lines.len() + 1];
        for (at, line) in lines.iter().enumerate().rev() {
            least[at] = least[at + 1].min(line.1);
        }
        let mut most = 0;
        for (at, &(part, number, same)) in lines.iter().enumerate() {
            let inside = !whole || self.runs[part].range().contains(&number);
            if !same && (number <= most || number >= least[at + 1] || !inside) {
                return Some(number);
            }
            most = most.max(number);
        }
        None
    }

    fn cut_off(&self, parts: &[Vec<(Option<usize>, String)>], missing: &[usize]) -> Option<usize> {
        let lines: Vec<&(Option<usize>, String)> = parts.iter().flatten().collect();
        let edited = |line: &&(Option<usize>, String)| line.0.and_then(|number| self.line(number)).is_none_or(|source| source.cut() != line.1);
        missing.iter().copied().filter(|number| self.line(*number).is_some_and(|line| line.text.chars().count() > MAX_LINE)).find(|number| {
            let from = lines.iter().rposition(|line| line.0.is_some_and(|other| other < *number)).unwrap_or(0);
            let to = lines.iter().position(|line| line.0.is_some_and(|other| other > *number)).unwrap_or(lines.len());
            lines.iter().skip(from.min(to)).take(from.abs_diff(to) + 1).copied().any(|line| edited(&line))
        })
    }

    fn read(&self, lines: &[String]) -> Result<Vec<Vec<Shown>>, String> {
        let name = &self.name;
        let mut parts: Vec<Vec<(Option<usize>, String)>> = vec![vec![]];
        for text in lines {
            if text == GAP {
                parts.push(vec![]);
                continue;
            }
            let number = number_of(text);
            let known = number.and_then(|(number, _)| Some((Some(number), self.strip(text, number).filter(|_| self.line(number).is_some())?.to_owned())));
            if known.is_none() && number.is_some_and(|(number, rest)| self.line(number).is_none() && (rest.starts_with(": ") || rest.starts_with("  "))) {
                return Err(format!("{name}: the line \"{}\" has the number of a line that these results do not show there.", text.trim()));
            }
            parts.last_mut().unwrap().push(known.unwrap_or_else(|| (None, text.clone())));
        }
        if parts.len() > self.runs.len() {
            return Err(format!("{name}: there is a new \"...\" line between its results, so it is not clear where its lines belong. Remove it, then save again."));
        }
        if let Some(number) = self.unclear(&parts) {
            return Err(format!("{name}: an edited line has the number {number}, but it is there twice or not in its place. Remove that number or undo the change, then save again."));
        }
        let used: BTreeSet<usize> = parts.iter().flatten().filter_map(|line| line.0).collect();
        let mut missing: Vec<usize> = self.runs.iter().flat_map(Run::range).filter(|number| !used.contains(number)).collect();
        let long = |number: usize| format!("{name}: line {number} is longer than {MAX_LINE} characters. Edit it in the file.");
        if let Some(number) = self.cut_off(&parts, &missing) {
            return Err(long(number));
        }
        for (number, text) in parts.iter_mut().flatten() {
            if missing.is_empty() {
                break;
            }
            if number.and_then(|number| self.line(number)).is_some_and(|line| line.cut() == *text) {
                continue;
            }
            missing.retain(|number| {
                let Some(line) = self.line(*number) else { return true };
                let prefix = self.prefix(*number, line.matched);
                let Some(at) = text.find(&format!("{prefix}{}", line.cut())) else { return true };
                text.replace_range(at..at + prefix.len(), "");
                false
            });
            if let Some(number) = labels(text).into_iter().find(|number| missing.contains(number)) {
                return Err(format!("{name}: the number in front of line {number} was changed. Undo that, then save again."));
            }
        }
        let keep = |(number, text): (Option<usize>, String)| {
            let source = number.and_then(|number| self.line(number));
            if let Some(source) = source.filter(|source| source.text.chars().count() > MAX_LINE) {
                if source.cut() == text {
                    return Ok(source.clone());
                }
                return Err(long(number.unwrap_or_default()));
            }
            Ok(Shown { text, matched: source.is_some_and(|source| source.matched) })
        };
        if parts.len() == self.runs.len() {
            return parts.into_iter().map(|part| part.into_iter().map(keep).collect()).collect();
        }
        let numbers: Option<Vec<usize>> = parts.iter().flatten().map(|line| line.0).collect();
        if numbers.is_none_or(|numbers| !numbers.is_sorted_by(|a, b| a < b)) {
            return Err(format!("{name}: the \"...\" lines between its results changed, so it is not clear where the new lines belong. Undo that, then save again."));
        }
        let mut lines = parts.into_iter().flatten().peekable();
        self.runs.iter().map(|run| std::iter::from_fn(|| lines.next_if(|line| line.0.is_some_and(|number| run.range().contains(&number)))).map(keep).collect()).collect()
    }

    fn splices(&self, runs: &[Vec<Shown>]) -> Vec<Splice> {
        let mut out = vec![];
        for (old, new) in self.runs.iter().zip(runs) {
            let same = |(a, b): &(&Shown, &Shown)| a.text == b.text;
            let head = old.lines.iter().zip(new).take_while(same).count();
            let tail = old.lines[head..].iter().rev().zip(new[head..].iter().rev()).take_while(same).count();
            let (count, lines) = (old.lines.len() - head - tail, &new[head..new.len() - tail]);
            if count > 0 || !lines.is_empty() {
                out.push(Splice { at: old.first - 1 + head, count, lines: lines.iter().map(|line| line.text.clone()).collect() });
            }
        }
        out
    }

    fn renewed(&self, runs: &[Vec<Shown>], firsts: &[Option<usize>], text: &str) -> Self {
        let source: Vec<&str> = text.lines().collect();
        let (mut out, mut shift) = (vec![], 0isize);
        for ((old, new), first) in self.runs.iter().zip(runs).zip(firsts) {
            if let Some(first) = first.and_then(|first| first.checked_add_signed(shift)) {
                let line = |(at, line): (usize, &Shown)| Some(Shown { text: (*source.get(at - 1)?).to_owned(), matched: line.matched });
                out.push(Run { first, lines: (first..).zip(new).filter_map(line).collect() });
            }
            shift += new.len() as isize - old.lines.len() as isize;
        }
        out.retain(|run| !run.lines.is_empty());
        Self { path: self.path.clone(), name: self.name.clone(), hash: hash_of(text), runs: out, old_breaks: false, taken: Arc::default() }
    }
}

struct Section {
    file: usize,
    lines: Range<usize>,
}

fn sections(lines: &[String], found: &[Found]) -> Result<Vec<Section>, String> {
    let names: HashMap<&str, usize> = found.iter().enumerate().map(|(at, file)| (file.name.as_str(), at)).collect();
    let mut out: Vec<Section> = vec![];
    for (at, text) in lines.iter().enumerate() {
        let Some(&file) = text.strip_suffix(':').and_then(|name| names.get(name)) else { continue };
        if let Some(last) = out.last_mut() {
            if last.file >= file {
                return Err(format!("Nothing was saved: the file name line \"{text}\" is in the results twice or was moved. Undo that, then save again."));
            }
            last.lines.end = if at > last.lines.start && lines[at - 1].is_empty() { at - 1 } else { at };
        }
        out.push(Section { file, lines: at + 1..lines.len() });
    }
    if let Some(last) = out.last_mut()
        && !last.lines.is_empty()
        && lines[last.lines.end - 1].is_empty()
    {
        last.lines.end -= 1;
    }
    Ok(out)
}

struct Edit {
    file: usize,
    runs: Vec<Vec<Shown>>,
    shown: Vec<String>,
}

#[derive(Default)]
struct Plan {
    edits: Vec<Edit>,
    failed: Vec<String>,
}

fn body_lines(buf: &Document) -> Vec<String> {
    (header_lines(buf)..buf.lines()).map(|line| buf.line_text(line)).collect()
}

fn plan(lines: &[String], found: &[Found]) -> Plan {
    let mut plan = Plan::default();
    let sections = match sections(lines, found) {
        Ok(sections) => sections,
        Err(error) => return Plan { failed: vec![error], ..plan },
    };
    let gone = |file: usize| format!("The file name line of {} is gone, so its lines cannot be saved. Undo that, then save again.", found[file].name);
    let top = sections.first().map_or(lines.len(), |section| section.lines.start - 1);
    if sections.first().is_none_or(|section| section.file > 0) && lines[..top].iter().any(|text| numbered(text).is_some()) {
        plan.failed.push(gone(0));
    }
    for (at, section) in sections.iter().enumerate() {
        let file = &found[section.file];
        let shown = &lines[section.lines.clone()];
        let whole = file.body();
        if shown.iter().map(String::as_str).eq(whole.lines()) {
            continue;
        }
        let next = sections.get(at + 1).map_or(found.len(), |next| next.file);
        let last = whole.lines().last();
        let mixed = || shown.last().map(String::as_str) != last || found[section.file + 1..next].iter().any(|lost| lost.body().lines().any(|line| Some(line) == last));
        if next > section.file + 1 && mixed() {
            plan.failed.push(gone(section.file + 1));
            continue;
        }
        if file.old_breaks {
            plan.failed.push(old_breaks(&file.name));
            continue;
        }
        match file.read(shown) {
            Ok(runs) if file.splices(&runs).is_empty() => {}
            Ok(runs) => plan.edits.push(Edit { file: section.file, runs, shown: shown.to_vec() }),
            Err(error) => plan.failed.push(error),
        }
    }
    plan
}

fn plan_of(buf: &Document) -> Option<(Arc<Vec<Found>>, Plan)> {
    let found = buf.results().filter(|found| !found.is_empty() && is(buf))?;
    let plan = plan(&body_lines(buf), found);
    (!plan.edits.is_empty() || !plan.failed.is_empty()).then(|| (found.clone(), plan))
}

pub(super) fn pending(buf: &Document) -> bool {
    plan_of(buf).is_some()
}

fn splice(raw: &str, splices: &[Splice]) -> String {
    let lines: Vec<(&str, &str)> = raw
        .split_inclusive('\n')
        .map(|line| {
            let text = line.strip_suffix("\r\n").or_else(|| line.strip_suffix('\n')).unwrap_or(line);
            (text, &line[text.len()..])
        })
        .collect();
    let last = lines.last().map_or("", |line| line.1);
    let (mut out, mut next): (Vec<(&str, &str)>, usize) = (vec![], 0);
    for splice in splices {
        out.extend(&lines[next..splice.at]);
        next = splice.at + splice.count;
        let near = lines[..next].iter().rev().chain(&lines[next..]).map(|line| line.1).find(|end| !end.is_empty()).unwrap_or("\n");
        let old = &lines[splice.at..next];
        out.extend(splice.lines.iter().enumerate().map(|(at, text)| (text.as_str(), old.get(at).map(|line| line.1).filter(|end| !end.is_empty()).unwrap_or(near))));
        if let Some(line) = out.last_mut().filter(|line| line.1.is_empty()) {
            line.1 = near;
        }
    }
    out.extend(&lines[next..]);
    let count = out.len();
    let mut text = String::with_capacity(raw.len());
    for (at, (line, end)) in out.iter().enumerate() {
        text.push_str(line);
        let near = || out.iter().map(|line| line.1).find(|end| !end.is_empty()).unwrap_or("\n");
        text.push_str(match (at + 1 == count, last.is_empty(), end.is_empty()) {
            (true, true, _) => "",
            (_, _, true) => near(),
            _ => end,
        });
    }
    text
}

struct Job {
    path: PathBuf,
    name: String,
    hash: u64,
    splices: Vec<Splice>,
    open: bool,
}

pub(super) enum Wrote {
    Disk { bytes: Vec<u8>, encoding: Encoding, text: String },
    Open { disk: String },
}

const CHANGED: &str = " changed after the search, so it was left as it is. Your edits are still in the results.";

fn changed(name: &str) -> String {
    format!("{name}{CHANGED}")
}

fn grouped(failed: Vec<String>) -> Vec<String> {
    let (skipped, mut out): (Vec<String>, Vec<String>) = failed.into_iter().partition(|text| text.ends_with(CHANGED));
    if skipped.len() < 2 {
        out.extend(skipped);
        return out;
    }
    let mut text = format!("{} files changed after the search, so they were left as they are. Your edits are still in the results.", skipped.len());
    for name in skipped.iter().take(6) {
        text += &format!("\n{}", name.trim_end_matches(CHANGED));
    }
    if skipped.len() > 6 {
        text += &format!("\n... and {} more.", skipped.len() - 6);
    }
    out.push(text);
    out
}

fn old_breaks(name: &str) -> String {
    format!("{name} has lone CR line breaks, so it was left as it is. Edit it in its own tab.")
}

impl Job {
    fn run(&self) -> Result<Wrote, String> {
        let name = &self.name;
        let bytes = std::fs::read(&self.path).map_err(|error| format!("{name} could not be read: {error}"))?;
        let (raw, mut encoding, lossy) = crate::find::decode(&self.path, &bytes);
        let text = raw.replace("\r\n", "\n");
        if self.open {
            return Ok(Wrote::Open { disk: text });
        }
        if hash_of(&text) != self.hash {
            return Err(changed(name));
        }
        if lossy || encoding.encode(&raw) != bytes {
            return Err(format!("{name} is not valid {}, so it was left as it is.", encoding.label()));
        }
        if text.contains('\r') {
            return Err(old_breaks(name));
        }
        if encoding == Encoding::Utf8 && crate::editorconfig::lookup(&self.path).charset == Some(Encoding::Latin1) {
            encoding = Encoding::Latin1;
        }
        let fresh = splice(&raw, &self.splices);
        if encoding == Encoding::Latin1
            && let Some(c) = fresh.chars().find(|c| *c as u32 > 0xFF)
        {
            return Err(format!("{name} was not saved: {} cannot hold \"{c}\".", encoding.label()));
        }
        let bytes = encoding.encode(&fresh);
        crate::wsl::write_file(&self.path, &bytes).map_err(|error| format!("{name} could not be saved: {error}"))?;
        Ok(Wrote::Disk { bytes, encoding, text: fresh.replace("\r\n", "\n") })
    }
}

pub(super) struct Saving {
    pub(super) doc: u64,
    found: Arc<Vec<Found>>,
    plan: Plan,
    rx: Receiver<Vec<Result<Wrote, String>>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Saving {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn moved(hunks: &[diff::Hunk], lines: Range<usize>) -> Option<usize> {
    let mut delta = 0isize;
    for hunk in hunks {
        if hunk.left.end <= lines.start {
            delta += hunk.right.len() as isize - hunk.left.len() as isize;
        } else if hunk.left.start < lines.end {
            return None;
        }
    }
    lines.start.checked_add_signed(delta)
}

fn edits_for(buf: &Document, splices: &[Splice]) -> Vec<(usize, usize, String)> {
    let count = if buf.line_len(buf.lines() - 1) == 0 { buf.lines() - 1 } else { buf.lines() };
    let edit = |splice: &Splice| {
        let (from, to) = (splice.at, splice.at + splice.count);
        let text = splice.lines.join("\n");
        match (splice.count, splice.lines.is_empty()) {
            (0, _) if from < buf.lines() => (buf.line_start(from), buf.line_start(from), text + "\n"),
            (0, _) => (buf.len(), buf.len(), format!("\n{text}")),
            (_, false) => (buf.line_start(from), buf.line_end(to - 1), text),
            _ if to >= count && count == buf.lines() && from > 0 => (buf.line_end(from - 1), buf.len(), text),
            _ => (buf.line_start(from), if to < buf.lines() { buf.line_start(to) } else { buf.len() }, text),
        }
    };
    splices.iter().map(edit).collect()
}

struct Saved {
    text: String,
    firsts: Vec<Option<usize>>,
    waits: bool,
}

impl Editors {
    pub(super) fn save_results(&mut self, id: u64, ctx: &egui::Context) -> bool {
        self.start_results(id, Some(ctx.clone())).is_some()
    }

    pub(super) fn save_results_now(&mut self, id: u64) -> Option<bool> {
        let mut ran = None;
        for _ in 0..2 {
            if ran == Some(false) {
                break;
            }
            match self.start_results(id, None) {
                Some(true) => {}
                Some(false) => return Some(false),
                None => break,
            }
            let at = self.result_saves.iter().position(|saving| saving.doc == id)?;
            let saving = self.result_saves.remove(at);
            let wrote = saving.rx.recv().unwrap_or_default();
            ran = Some(self.finish_results(&saving, wrote));
        }
        ran
    }

    fn start_results(&mut self, id: u64, ctx: Option<egui::Context>) -> Option<bool> {
        if self.result_saves.iter().any(|saving| saving.doc == id) {
            return Some(true);
        }
        let (found, mut plan) = plan_of(&self.docs.get(&id).filter(|doc| doc.content.is_text())?.buf)?;
        if plan.edits.is_empty() {
            report(0, 0, std::mem::take(&mut plan.failed));
            return Some(false);
        }
        let jobs: Vec<Job> = plan
            .edits
            .iter()
            .map(|edit| {
                let file = &found[edit.file];
                Job { path: file.path.clone(), name: file.name.clone(), hash: file.hash, splices: file.splices(&edit.runs), open: self.find_doc(&file.path).is_some() }
            })
            .collect();
        let (tx, rx) = channel();
        let worker = std::thread::spawn(move || {
            let _ = tx.send(jobs.iter().map(Job::run).collect());
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
        self.result_saves.push(Saving { doc: id, found, plan, rx, worker: Some(worker) });
        Some(true)
    }

    pub(super) fn poll_result_saves(&mut self) -> bool {
        let mut any = false;
        loop {
            let ready = self.result_saves.iter().enumerate().find_map(|(at, saving)| match saving.rx.try_recv() {
                Ok(wrote) => Some((at, wrote)),
                Err(TryRecvError::Disconnected) => Some((at, vec![])),
                Err(TryRecvError::Empty) => None,
            });
            let Some((at, wrote)) = ready else { return any };
            let saving = self.result_saves.remove(at);
            self.finish_results(&saving, wrote);
            any = true;
        }
    }

    fn edit_open(&mut self, file: &Found, runs: &[Vec<Shown>], disk: &str) -> Result<Saved, String> {
        let name = &file.name;
        let Some(id) = self.find_doc(&file.path).inspect(|id| self.load_now(*id)) else { return Err(format!("{name} was closed during the save. Save again.")) };
        let Some(doc) = self.docs.get_mut(&id).filter(|doc| doc.content.is_text() && !doc.buf.read_only && doc.buf.note.is_none()) else {
            return Err(format!("{name} was left as it is: Halo cannot edit it safely."));
        };
        let text = doc.buf.rope.to_string();
        if text.contains('\r') {
            return Err(old_breaks(name));
        }
        let hunks = match hash_of(&text) == file.hash {
            true => vec![],
            false if hash_of(disk) == file.hash => diff::lines(disk, &text),
            false => return Err(changed(name)),
        };
        if !hunks.is_empty() && file.taken.get().is_some() {
            return Err(format!("{name} already took edits from these results. Use Redo, or undo the edits here and search again."));
        }
        let firsts: Vec<Option<usize>> = file.runs.iter().map(|run| moved(&hunks, run.first - 1..run.range().end - 1).map(|at| at + 1)).collect();
        let mut splices = vec![];
        for ((run, new), first) in file.runs.iter().zip(runs).zip(&firsts) {
            let one = Found { runs: vec![Run { first: first.unwrap_or(run.first), lines: run.lines.clone() }], ..file.clone() };
            let fresh = one.splices(std::slice::from_ref(new));
            if !fresh.is_empty() && first.is_none() {
                return Err(format!("{name} has unsaved changes in the same lines, so it was left as it is. Your edits are still in the results."));
            }
            splices.extend(fresh);
        }
        let clean = !doc.buf.is_dirty();
        let edits = edits_for(&doc.buf, &splices);
        let mut none = vec![Sel::caret(0)];
        let sels = self.groups.iter_mut().flat_map(|group| &mut group.tabs).find(|tab| tab.doc == id).map_or(&mut none, |tab| &mut tab.sels);
        doc.buf.apply(sels, edits, Kind::Other, After::Map);
        let _ = file.taken.set(());
        let waits = !clean || !self.save_doc(id, false);
        let text = self.docs.get(&id).map(|doc| doc.buf.rope.to_string()).unwrap_or_default();
        Ok(Saved { text, firsts, waits })
    }

    fn finish_results(&mut self, saving: &Saving, wrote: Vec<Result<Wrote, String>>) -> bool {
        let (id, found) = (saving.doc, &saving.found);
        let mut failed = saving.plan.failed.clone();
        let mut wrote = wrote.into_iter();
        let (mut renewed, mut waiting) = (HashMap::new(), 0);
        for edit in &saving.plan.edits {
            let file = &found[edit.file];
            let done = match wrote.next() {
                Some(Ok(Wrote::Disk { bytes, encoding, text })) => {
                    self.history.save(&file.path, bytes, encoding);
                    self.intel.saved_files.push(file.path.clone());
                    Ok(Saved { text, firsts: file.runs.iter().map(|run| Some(run.first)).collect(), waits: false })
                }
                Some(Ok(Wrote::Open { disk })) => self.edit_open(file, &edit.runs, &disk),
                Some(Err(error)) => Err(error),
                None => Err(format!("{} could not be saved.", file.name)),
            };
            match done {
                Ok(saved) => {
                    waiting += usize::from(saved.waits);
                    renewed.insert(edit.file, (file.renewed(&edit.runs, &saved.firsts, &saved.text), &edit.shown));
                }
                Err(error) => failed.push(error),
            }
        }
        let count = renewed.len();
        self.renew_results(id, found, renewed, &mut failed);
        let good = failed.is_empty();
        report(count, waiting, failed);
        if !good {
            return false;
        }
        match self.docs.get_mut(&id) {
            Some(doc) if pending(&doc.buf) => false,
            Some(doc) if doc.buf.path.is_none() => {
                doc.buf.mark_clean();
                true
            }
            Some(_) => self.save_doc(id, false),
            None => true,
        }
    }

    fn renew_results(&mut self, id: u64, found: &Arc<Vec<Found>>, mut renewed: HashMap<usize, (Found, &Vec<String>)>, failed: &mut Vec<String>) {
        if renewed.is_empty() {
            return;
        }
        let Some(doc) = self.docs.get_mut(&id).filter(|doc| doc.buf.results().is_some_and(|now| Arc::ptr_eq(now, found))) else { return };
        let buf = &mut doc.buf;
        let (top, lines) = (header_lines(buf), body_lines(buf));
        let Ok(sections) = sections(&lines, found) else { return };
        let (mut edits, mut fresh) = (vec![], vec![]);
        for section in sections {
            let new = renewed.remove(&section.file);
            match new {
                Some((new, shown)) if lines[section.lines.clone()] == **shown => {
                    let from = top + section.lines.start;
                    let end = if section.lines.is_empty() { buf.line_start(from) } else { buf.line_end(top + section.lines.end - 1) };
                    edits.push((buf.line_start(from), end, new.body()));
                    fresh.push(new);
                }
                Some((new, _)) => {
                    failed.push(format!("{} was saved, but its lines were edited again during the save. Copy the new edits and search again.", new.name));
                    fresh.push(found[section.file].clone());
                }
                None => fresh.push(found[section.file].clone()),
            }
        }
        let mut none = vec![Sel::caret(0)];
        let sels = self.groups.iter_mut().flat_map(|group| &mut group.tabs).find(|tab| tab.doc == id).map_or(&mut none, |tab| &mut tab.sels);
        let place = |pos: usize| (buf.line_of(pos), buf.line_end(buf.line_of(pos)) - pos);
        let places: Vec<_> = sels.iter().map(|sel| (place(sel.anchor), place(sel.head))).collect();
        if buf.apply(sels, edits, Kind::Other, After::Map) {
            buf.set_results(Arc::new(fresh));
        }
        let back = |(line, left): (usize, usize)| buf.line_end(line.min(buf.lines() - 1)) - left.min(buf.line_len(line));
        *sels = places.into_iter().map(|(anchor, head)| Sel::new(back(anchor), back(head))).collect();
    }
}

fn report(count: usize, waiting: usize, failed: Vec<String>) {
    let mut failed = grouped(failed);
    if count > 0 {
        let waits = match waiting {
            0 => String::new(),
            1 => " One of them has other unsaved changes, so save its tab too.".to_owned(),
            n => format!(" {n} of them have other unsaved changes, so save their tabs too."),
        };
        ui::notify_info(format!("Saved the edits of {}.{waits}", plural(count, "file")));
    }
    if !failed.is_empty() {
        let more = failed.len().saturating_sub(8);
        failed.truncate(8);
        if more > 0 {
            failed.push(format!("... and {more} more."));
        }
        ui::notify_warning(failed.join("\n"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::find::Query;
    use crate::settings::Settings;

    const TEXT: &str = "one\ntwo foo\nthree\nfour\nfive\nsix foo\nseven\n";

    fn found() -> Found {
        Found::new(Path::new("a.txt"), "a.txt".into(), TEXT, &[2, 6], 1)
    }

    fn after(body: &str) -> Result<String, String> {
        let found = found();
        let lines: Vec<String> = body.lines().map(str::to_owned).collect();
        found.read(&lines).map(|runs| splice(TEXT, &found.splices(&runs)))
    }

    #[test]
    fn maps_edited_added_removed_and_moved_lines_to_the_source() {
        let body = found().body();
        assert_eq!(body, "  1  one\n  2: two foo\n  3  three\n  ...\n  5  five\n  6: six foo\n  7  seven");
        assert_eq!(after(&body).unwrap(), TEXT);
        assert_eq!(after(&body.replace("two foo", "2 bar")).unwrap(), TEXT.replace("two foo", "2 bar"));
        assert_eq!(after(&body.replace("two foo\n", "two foo\n    new\n\n")).unwrap(), TEXT.replace("two foo\n", "two foo\n    new\n\n"));
        assert_eq!(after(&body.replace("  2: two foo\n", "")).unwrap(), TEXT.replace("two foo\n", ""));
        assert_eq!(after(&body.replace("  ...\n", "x\n  ...\ny\n")).unwrap(), "one\ntwo foo\nthree\nx\nfour\ny\nfive\nsix foo\nseven\n");
        assert_eq!(after(&body.replace("  1  one\n  2: two foo\n", "  2: two foo\n  1  one\n")).unwrap(), TEXT.replace("one\ntwo foo\n", "two foo\none\n"));
        assert_eq!(after(&body.replace("  6: six foo\n", "  6: six foo\n  6: six foo\n")).unwrap(), TEXT.replace("six foo\n", "six foo\nsix foo\n"));
        assert_eq!(after(&body.replace("two foo\n", "two foo")).unwrap(), TEXT.replace("two foo\n", "two foo"));
        assert_eq!(after("  1  one\n  2: two foo\n  3  three").unwrap(), "one\ntwo foo\nthree\nfour\n");
        assert_eq!(after(&body.replace("  2: two foo", "  2:")).unwrap(), TEXT.replace("two foo", ""));
    }

    #[test]
    fn refuses_edits_whose_place_is_not_clear() {
        let body = found().body();
        for (from, to, why) in [
            ("  2: two", "  2:two", "line 2"),
            ("  2: two", " 2: two", "line 2"),
            ("  2: two", "  // 2: two", "line 2"),
            ("  2: two", "  2two", "line 2"),
            ("  3  three", "  9  nine", "do not show"),
            ("  ...\n", "new\n", "\"...\""),
            ("two foo\n  3  three", "two foo 3  three", "line 3"),
            ("two foo\n  3  three", "two foo 3 three", "line 3"),
            ("  1  one", "  // 1  one", "line 1"),
            ("  1  one", "  1 one", "line 1"),
            ("  2: two foo", "  2: b\n  2: two foo", "number 2"),
            ("  2: two foo", "  2: two foo\n  2: b", "number 2"),
            ("  2: two foo\n  3  three", "  3  three\n  2: b", "number 2"),
            ("  3  three\n  ...\n", "  ...\n  3  b\n", "number 3"),
            ("  2: two foo", "  2: two foo\n  ...", "new \"...\""),
        ] {
            let error = after(&body.replace(from, to)).unwrap_err();
            assert!(error.contains(why), "{to}: {error}");
        }
        let long = format!("{} foo\n", "x".repeat(MAX_LINE + 5));
        let file = Found::new(Path::new("l"), "l".into(), &long, &[1], 0);
        let shown = vec![file.body()];
        assert!(file.splices(&file.read(&shown).unwrap()).is_empty());
        assert!(file.read(&[shown[0].replacen('x', "y", 1)]).unwrap_err().contains("longer"));
        let text = format!("a foo\n{long}b foo\n");
        let file = Found::new(Path::new("l"), "l".into(), &text, &[1, 2, 3], 0);
        let read = |body: String| file.read(&body.lines().map(str::to_owned).collect::<Vec<_>>());
        for (from, to) in [("  2: ", ""), ("  2: ", "  2 "), ("a foo\n  2: ", "a foo"), ("a foo\n", "a foo")] {
            assert!(read(file.body().replace(from, to)).unwrap_err().contains("line 2 is longer"), "{from:?} {to:?}");
        }
        let gone: String = file.body().lines().filter(|line| !line.starts_with("  2: ")).map(|line| format!("{line}\n")).collect();
        assert_eq!(splice(&text, &file.splices(&read(gone).unwrap())), "a foo\nb foo\n");
    }

    #[test]
    fn a_line_that_only_looks_like_a_result_is_saved_as_it_was_typed() {
        let body = found().body();
        assert_eq!(after(&body.replace("two foo\n", "two foo\n  3: b\n  2two\n")).unwrap(), TEXT.replace("two foo\n", "two foo\n  3: b\n  2two\n"));
        assert_eq!(after(&body.replace("  2: two foo\n  3  three", "  2: two foo  3  three")).unwrap(), TEXT.replace("two foo\nthree", "two foothree"));
    }

    #[test]
    fn a_missing_or_doubled_file_name_line_never_moves_lines_to_another_file() {
        let files = [found(), Found { name: "b.txt".into(), ..found() }];
        let whole = files.iter().map(Found::block).collect::<String>();
        let run = |text: &str| plan(&text.split('\n').map(str::to_owned).collect::<Vec<_>>(), &files);
        assert!(run(&whole).edits.is_empty() && run(&whole).failed.is_empty());
        let both = run(&whole.replace("foo", "bar"));
        assert_eq!((both.edits.len(), both.failed.len()), (2, 0));
        let lost = run(&whole.replace("\nb.txt:\n", ""));
        assert!(lost.edits.is_empty() && lost.failed[0].contains("b.txt"), "{:?}", lost.failed);
        let first = run(&whole.replace("\na.txt:\n", ""));
        assert!(first.edits.is_empty() && first.failed[0].contains("a.txt"));
        let twice = run(&whole.replace("\nb.txt:", "\na.txt:\nb.txt:"));
        assert!(twice.edits.is_empty() && twice.failed[0].starts_with("Nothing was saved"));
        let one = files[0].block().replace("two foo", "two bar");
        assert!(run(&one).edits.is_empty(), "a line that both files hold does not show whose lines are left");
        let files = [found(), Found::new(Path::new("b.txt"), "b.txt".into(), "other foo\n", &[1], 0)];
        let run = |text: &str| plan(&text.split('\n').map(str::to_owned).collect::<Vec<_>>(), &files);
        let dropped = run(&one);
        assert_eq!((dropped.edits.len(), dropped.failed.len()), (1, 0), "removing a whole block only takes that file out of the results");
    }

    #[test]
    fn files_that_changed_share_one_message() {
        assert_eq!(grouped(vec![changed("a"), "b is gone.".into()]), ["b is gone.".to_owned(), changed("a")]);
        let many = grouped((0..8).map(|n| changed(&format!("f{n}.txt"))).chain(["b is gone.".to_owned()]).collect());
        assert_eq!(many[0], "b is gone.");
        assert!(many.len() == 2 && many[1].starts_with("8 files changed") && many[1].ends_with("\nf4.txt\nf5.txt\n... and 2 more."), "{many:?}");
    }

    #[test]
    fn keeps_each_line_ending_and_the_final_newline() {
        let one = |at, count, lines: &[&str]| [Splice { at, count, lines: lines.iter().map(|line| line.to_string()).collect() }];
        assert_eq!(splice("a\r\nb\nc", &one(0, 1, &["x", "y"])), "x\r\ny\r\nb\nc");
        assert_eq!(splice("a\r\nb\nc", &one(2, 1, &["x", "y"])), "a\r\nb\nx\ny");
        assert_eq!(splice("a\nb\n", &one(1, 1, &[])), "a\n");
        assert_eq!(splice("a\nb", &one(1, 1, &[])), "a");
        assert_eq!(splice("a\nb", &one(2, 0, &["c"])), "a\nb\nc");
        assert_eq!(splice("a", &one(0, 1, &[])), "");
        assert_eq!(splice("a\r\n", &one(1, 0, &["b"])), "a\r\nb\r\n");
    }

    #[test]
    fn edits_of_an_open_file_match_edits_of_the_file_on_disk() {
        for text in ["a\nb\nc\n", "a\nb\nc", "a", "a\n"] {
            let count = text.lines().count();
            for at in 0..=count {
                for gone in 0..=count - at {
                    for lines in [vec![], vec!["x".to_owned()], vec!["x".to_owned(), "y".to_owned()]] {
                        if gone == 0 && lines.is_empty() {
                            continue;
                        }
                        let splices = [Splice { at, count: gone, lines }];
                        let mut buf = Document::from_text(text, "t".into());
                        let edits = edits_for(&buf, &splices);
                        buf.apply(&mut vec![Sel::caret(0)], edits, Kind::Other, After::Map);
                        assert_eq!(buf.rope.to_string(), splice(text, &splices), "{text:?} {splices:?}");
                    }
                }
            }
        }
    }

    struct Bench {
        editors: Editors,
        ctx: egui::Context,
        dir: PathBuf,
        id: u64,
    }

    impl Bench {
        fn new(name: &str, files: &[(&str, &[u8])]) -> Self {
            let dir = std::env::temp_dir().join(format!("halo-search-edits-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            files.iter().for_each(|(name, bytes)| std::fs::write(dir.join(name), bytes).unwrap());
            let mut editors = Editors::new();
            editors.root = Some(dir.clone());
            let ctx = egui::Context::default();
            editors.open_search(Query { text: "foo".into(), ..Default::default() }, false, &ctx);
            let id = *editors.docs.keys().next().unwrap();
            let mut bench = Self { editors, ctx, dir, id };
            bench.wait();
            bench
        }

        fn wait(&mut self) {
            for _ in 0..1000 {
                self.editors.poll_searches();
                self.editors.poll_result_saves();
                if self.editors.searches.is_empty() && self.editors.result_saves.is_empty() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("the work did not finish");
        }

        fn text(&self) -> String {
            self.editors.docs[&self.id].buf.rope.to_string()
        }

        fn change(&mut self, from: &str, to: &str) {
            let text = self.text();
            assert!(text.contains(from), "{text}");
            let buf = &mut self.editors.docs.get_mut(&self.id).unwrap().buf;
            let len = buf.len();
            buf.apply(&mut vec![Sel::caret(0)], vec![(0, len, text.replace(from, to))], Kind::Other, After::Map);
        }

        fn save(&mut self) {
            assert!(self.editors.save_results(self.id, &self.ctx));
            assert!(self.editors.save_results(self.id, &self.ctx), "a second save while the first runs does nothing");
            self.wait();
        }

        fn dirty(&self) -> bool {
            self.editors.docs[&self.id].buf.is_dirty()
        }

        fn read(&self, name: &str) -> Vec<u8> {
            std::fs::read(self.dir.join(name)).unwrap()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn saves_every_file_with_its_own_encoding_and_line_endings() {
        let wide = "\u{feff}foo é\r\nlast";
        let latin = b"caf\xe9 foo\nend\n";
        let mut bench = Bench::new("encodings", &[("a.txt", b"x\r\nfoo\nfoo"), ("b.txt", wide.as_bytes()), ("sub.txt", b"foo\n"), ("z.txt", latin)]);
        assert!(!pending(&bench.editors.docs[&bench.id].buf) && !bench.dirty());
        bench.change("foo", "bar\nadded");
        bench.save();
        assert_eq!(bench.read("a.txt"), b"x\r\nbar\nadded\nbar\nadded");
        assert_eq!(bench.read("b.txt"), "\u{feff}bar\r\nadded é\r\nlast".as_bytes());
        assert_eq!(bench.read("sub.txt"), b"bar\nadded\n");
        assert_eq!(bench.read("z.txt"), latin, "a file that is not valid UTF-8 is left alone");
        assert!(bench.dirty(), "the edit that was not saved stays");
        assert!(bench.text().contains("a.txt:\n  2: bar\n  3  added\n  4: bar\n  5  added\n"), "{}", bench.text());
        assert!(bench.text().contains("bar\nadded\n"), "{}", bench.text());
    }

    #[test]
    fn latin1_files_named_by_an_editorconfig_keep_their_encoding() {
        let mut bench = Bench::new("latin", &[(".editorconfig", b"root = true\n[*]\ncharset = latin1\n"), ("a.txt", b"caf\xe9 foo\n"), ("b.txt", b"foo\n")]);
        bench.change("foo", "\u{e8}");
        bench.save();
        assert_eq!((bench.read("a.txt"), bench.read("b.txt")), (b"caf\xe9 \xe8\n".to_vec(), b"\xe8\n".to_vec()));
        assert!(!bench.dirty());
        bench.change("\u{e8}", "\u{20ac}");
        bench.save();
        assert_eq!(bench.read("b.txt"), b"\xe8\n");
        assert!(bench.dirty() && bench.text().contains('\u{20ac}'));
    }

    #[test]
    fn a_file_that_changed_since_the_search_is_skipped_and_its_edits_stay() {
        let mut bench = Bench::new("changed", &[("a.txt", b"foo a\n"), ("b.txt", b"foo b\n"), ("c.txt", b"foo c\n")]);
        std::fs::write(bench.dir.join("b.txt"), "new\nfoo b\n").unwrap();
        std::fs::remove_file(bench.dir.join("c.txt")).unwrap();
        bench.change("foo", "bar");
        bench.save();
        assert_eq!((bench.read("a.txt"), bench.read("b.txt")), (b"bar a\n".to_vec(), b"new\nfoo b\n".to_vec()));
        assert!(!bench.dir.join("c.txt").exists());
        assert!(bench.dirty() && bench.text().contains("bar b") && bench.text().contains("bar c"));
        bench.editors.exec(&crate::command::Command::RerunSearchEditorSearch, &Settings::default(), &bench.ctx);
        assert!(bench.editors.searches.is_empty(), "a new search waits until the edits are saved or undone");
        assert_eq!(bench.editors.save_results_now(bench.id), Some(false));
        assert_eq!(bench.read("a.txt"), b"bar a\n");
    }

    #[test]
    fn saves_again_after_lines_moved_and_not_after_an_undo_past_the_save() {
        let mut bench = Bench::new("again", &[("a.txt", b"foo 1\nx\nx\nfoo 2\n")]);
        assert!(bench.text().ends_with("  1: foo 1\n  ...\n  4: foo 2\n"), "{}", bench.text());
        bench.change("foo 1", "foo 1\nmore");
        bench.save();
        assert!(!bench.dirty() && bench.text().ends_with("  1: foo 1\n  2  more\n  ...\n  5: foo 2\n"), "{}", bench.text());
        bench.change("  5: foo 2", "  5: foo 3");
        assert_eq!(bench.editors.save_results_now(bench.id), Some(true));
        assert_eq!(bench.read("a.txt"), b"foo 1\nmore\nx\nx\nfoo 3\n");
        let settings = Settings::default();
        for _ in 0..4 {
            bench.editors.exec(&crate::command::Command::Undo, &settings, &bench.ctx);
        }
        assert!(bench.text().ends_with("  1: foo 1\n  ...\n  4: foo 2\n"));
        assert_eq!(bench.editors.save_results_now(bench.id), None);
        bench.change("foo 2", "foo 9");
        assert_eq!(bench.editors.save_results_now(bench.id), Some(false));
        assert_eq!(bench.read("a.txt"), b"foo 1\nmore\nx\nx\nfoo 3\n");
    }

    #[test]
    fn an_open_file_takes_the_edits_through_its_tab() {
        let mut bench = Bench::new("open", &[("a.txt", b"one\r\nfoo\r\nend\r\n"), ("b.txt", b"one\nfoo\nend\n"), ("c.txt", b"foo\n")]);
        let edit = |bench: &mut Bench, name: &str, edits: Vec<(usize, usize, String)>| {
            bench.editors.open_kept(&bench.dir.join(name));
            let id = bench.editors.find_doc(&bench.dir.join(name)).unwrap();
            bench.editors.load_now(id);
            if !edits.is_empty() {
                bench.editors.docs.get_mut(&id).unwrap().buf.apply(&mut vec![Sel::caret(0)], edits, Kind::Other, After::Map);
            }
            id
        };
        let clean = edit(&mut bench, "a.txt", vec![]);
        let moved = edit(&mut bench, "b.txt", vec![(0, 0, "zero\n".into())]);
        let clash = edit(&mut bench, "c.txt", vec![(0, 3, "mine".into())]);
        bench.change("foo", "bar");
        bench.save();
        assert_eq!(bench.read("a.txt"), b"one\r\nbar\r\nend\r\n");
        assert!(!bench.editors.docs[&clean].buf.is_dirty());
        assert_eq!(bench.editors.docs[&moved].buf.rope.to_string(), "zero\none\nbar\nend\n");
        assert!(bench.editors.docs[&moved].buf.is_dirty());
        assert_eq!(bench.read("b.txt"), b"one\nfoo\nend\n", "a tab with other unsaved changes is not saved");
        assert_eq!((bench.editors.docs[&clash].buf.rope.to_string().as_str(), bench.read("c.txt")), ("mine\n", b"foo\n".to_vec()));
        assert!(bench.dirty() && bench.text().contains("b.txt:\n  3: bar\n") && bench.text().contains("c.txt:\n  1: bar\n"), "{}", bench.text());
    }

    #[test]
    fn a_tab_never_takes_the_same_edits_twice() {
        let mut bench = Bench::new("twice", &[("a.txt", b"one\nfoo\nend\nlast\n")]);
        let path = bench.dir.join("a.txt");
        bench.editors.open_kept(&path);
        let tab = bench.editors.find_doc(&path).unwrap();
        bench.editors.load_now(tab);
        bench.editors.docs.get_mut(&tab).unwrap().buf.apply(&mut vec![Sel::caret(0)], vec![(0, 0, "zero\n".into())], Kind::Other, After::Map);
        bench.change("foo", "foo\nnew");
        bench.save();
        let once = "zero\none\nfoo\nnew\nend\nlast\n";
        assert_eq!(bench.editors.docs[&tab].buf.rope.to_string(), once);
        let results = bench.id;
        bench.editors.docs.get_mut(&results).unwrap().buf.undo(&mut vec![Sel::caret(0)]);
        assert!(pending(&bench.editors.docs[&results].buf));
        assert_eq!(bench.editors.save_results_now(results), Some(false));
        assert_eq!(bench.editors.docs[&tab].buf.rope.to_string(), once);
        assert!(pending(&bench.editors.docs[&results].buf), "the edits stay in the results");
    }

    #[test]
    fn a_file_with_lone_cr_breaks_is_shown_but_not_edited() {
        let mut bench = Bench::new("cr", &[("a.txt", b"a\rb foo\n"), ("b.txt", b"foo\n")]);
        assert!(bench.text().contains("a.txt:\n  1: a b foo\n"), "{}", bench.text());
        assert!(!pending(&bench.editors.docs[&bench.id].buf));
        bench.change("foo", "bar");
        bench.save();
        assert_eq!((bench.read("a.txt"), bench.read("b.txt")), (b"a\rb foo\n".to_vec(), b"bar\n".to_vec()));
        assert!(bench.dirty());
    }

    #[test]
    fn a_typed_line_does_not_show_the_secrets_below_it() {
        let mut bench = Bench::new("masked", &[(".env", b"A_foo=hunter2hunter2\nB_foo=hunter3hunter3\n"), ("b.txt", b"foo\n")]);
        let hidden = |buf: &Document, text: &str| {
            let mut sources = super::super::search_editor::Sources::default();
            sources.update(buf);
            let line = (0..buf.lines()).find(|line| buf.line_text(*line).contains(text)).unwrap();
            super::super::search_editor::Marks::of(buf).unwrap().masked(buf, line, &sources).is_some()
        };
        let masked = |bench: &Bench, text: &str| hidden(&bench.editors.docs[&bench.id].buf, text);
        assert!(masked(&bench, "B_foo") && !masked(&bench, "  1: foo"));
        for typed in ["X=1", "X:", "note"] {
            bench.change("  2: B_foo", &format!("{typed}\n  2: B_foo"));
            assert!(masked(&bench, "B_foo") && !masked(&bench, "  1: foo"), "{typed}");
        }
        let restored = Document::from_text(&bench.text().replace(".env:\n", ".env:\nX=1\n"), "Search: foo".into());
        assert!(restored.results().is_none() && restored.line_text(0).starts_with("# Query"));
        assert!(hidden(&restored, "A_foo") && hidden(&restored, "B_foo") && !hidden(&restored, "  1: foo"));
    }

    #[test]
    fn enter_on_a_result_keeps_the_indent_of_the_source_line() {
        let mut bench = Bench::new("enter", &[("a.txt", b"    foo\n")]);
        let buf = &mut bench.editors.docs.get_mut(&bench.id).unwrap().buf;
        let line = (0..buf.lines()).find(|line| buf.line_text(*line) == "  1:     foo").unwrap();
        let mut sels = vec![Sel::caret(buf.line_end(line))];
        buf.newline(&mut sels, "    ", "full");
        buf.insert_text(&mut sels, "next");
        assert_eq!(buf.line_text(line + 1), "    next");
        bench.save();
        assert_eq!(bench.read("a.txt"), b"    foo\n    next\n");
    }
}
