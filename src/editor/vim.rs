use super::buffer::{After, Document, Kind, Sel, is_word};
use super::syntax::{self, Syntax, Target};
use crate::command::Command;
use eframe::egui::{Event, Key};
use std::collections::BTreeMap;
use std::path::PathBuf;

mod objects;
mod substitute;

const BLOCK: char = '\u{16}';

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Visual,
    VisualLine,
    VisualBlock,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "VISUAL LINE",
            Mode::VisualBlock => "VISUAL BLOCK",
        }
    }

    fn visual(self) -> bool {
        matches!(self, Mode::Visual | Mode::VisualLine | Mode::VisualBlock)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Shape {
    #[default]
    Chars,
    Lines,
    Block,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct Reg {
    text: String,
    shape: Shape,
}

impl Reg {
    fn append(&mut self, mut more: Self) {
        if self.text.is_empty() {
            *self = more;
        } else if self.shape == Shape::Lines || more.shape == Shape::Lines {
            for text in [&mut self.text, &mut more.text] {
                if !text.ends_with('\n') {
                    text.push('\n');
                }
            }
            self.text.push_str(&more.text);
            self.shape = Shape::Lines;
        } else {
            if self.shape == Shape::Block || more.shape == Shape::Block {
                self.text.push('\n');
                self.shape = Shape::Block;
            }
            self.text.push_str(&more.text);
        }
    }
}

struct Marks {
    version: u64,
    rope: ropey::Rope,
    at: BTreeMap<char, usize>,
}

#[derive(Clone)]
struct Extent {
    mode: Mode,
    lines: usize,
    cols: usize,
    to_end: bool,
}

#[derive(Clone)]
struct Again {
    keys: String,
    text: String,
    extent: Option<Extent>,
}

struct Block {
    first: usize,
    last: usize,
    left: usize,
    right: usize,
}

struct Confirm {
    doc: u64,
    version: u64,
    edits: Vec<(usize, usize, String)>,
    next: usize,
    delta: isize,
    mark: (usize, usize),
    shown: (usize, usize),
}

struct Repeat {
    doc: u64,
    times: usize,
    at: usize,
    lines: bool,
    rope: ropey::Rope,
}

#[derive(Default)]
pub struct Vim {
    pub mode: Mode,
    pub keys: String,
    pub line: Option<String>,
    doc: u64,
    ctrl: bool,
    reg: Reg,
    regs: BTreeMap<char, Reg>,
    clip: Reg,
    target: Option<char>,
    far: bool,
    waiting: Option<String>,
    ready: Option<Reg>,
    pasted: bool,
    marks: BTreeMap<u64, Marks>,
    files: BTreeMap<char, (PathBuf, usize, usize)>,
    anchor: usize,
    head: usize,
    goal: Option<usize>,
    wide: usize,
    to_end: bool,
    shown: Vec<(usize, usize)>,
    search: Option<Search>,
    pattern: Option<String>,
    sub: Option<substitute::Sub>,
    confirm: Option<Confirm>,
    find: Option<(char, char)>,
    last: Option<Again>,
    change: Option<(String, Option<Extent>)>,
    undo: Option<(u64, (usize, usize))>,
    repeat: Option<Repeat>,
    inserted: String,
}

#[derive(Default)]
pub struct Out {
    pub cmds: Vec<Command>,
    pub copy: Option<String>,
    pub paste: bool,
    pub moved: bool,
}

enum Step<T> {
    Wait,
    Bad,
    Got(T),
}

#[derive(Clone, Copy)]
struct Span {
    to: usize,
    lines: bool,
    incl: bool,
}

fn class(c: char, big: bool) -> u8 {
    match c {
        c if c.is_whitespace() => 0,
        _ if big => 1,
        c if is_word(c) => 1,
        _ => 2,
    }
}

const MAX_COUNT: usize = 1_000_000;
const MAX_PUT: usize = 64 << 20;

#[derive(Clone, Default)]
struct Search {
    text: String,
    back: bool,
    whole: bool,
}

fn steps(k: usize, from: usize, step: impl Fn(usize) -> usize) -> usize {
    let mut at = from;
    for _ in 0..k {
        let next = step(at);
        if next == at {
            break;
        }
        at = next;
    }
    at
}

fn put_fits(reg: &Reg, k: usize, rows: usize) -> bool {
    let size = match reg.shape {
        Shape::Block => (reg.text.split('\n').map(str::len).max().unwrap_or(0) + 1) * reg.text.split('\n').count(),
        _ => reg.text.len(),
    };
    let times = k.saturating_mul(rows);
    let fits = times <= 1 || size.saturating_mul(times) <= MAX_PUT;
    if !fits {
        crate::ui::notify("The text is too long to put that many times.");
    }
    fits
}

fn count(s: &str) -> (Option<usize>, &str) {
    let digits = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    match s.starts_with('0') || digits == 0 {
        true => (None, s),
        false => (Some(s[..digits].parse().map_or(MAX_COUNT, |n: usize| n.min(MAX_COUNT))), &s[digits..]),
    }
}

type Parsed<'a, T> = Result<(Option<T>, &'a str), String>;

struct Ctx<'a> {
    buf: &'a mut Document,
    syntax: &'a mut Syntax,
    sels: &'a mut Vec<Sel>,
    unit: &'a str,
    tab: usize,
}

impl Ctx<'_> {
    fn ch(&self, i: usize) -> char {
        self.buf.rope.char(i)
    }

    fn col(&self, pos: usize) -> usize {
        pos - self.buf.line_start(self.buf.line_of(pos))
    }

    fn last_line(&self) -> usize {
        let last = self.buf.lines() - 1;
        if last > 0 && self.buf.line_len(last) == 0 { last - 1 } else { last }
    }

    fn after_line(&self, line: usize) -> usize {
        if line + 1 >= self.buf.lines() { self.buf.len() } else { self.buf.line_start(line + 1) }
    }

    fn first_nonblank(&self, line: usize) -> usize {
        self.buf.line_start(line) + self.buf.indent_of(line).min(self.buf.line_len(line))
    }

    fn next_word(&self, mut i: usize, big: bool) -> usize {
        let len = self.buf.len();
        if i >= len {
            return len;
        }
        let first = class(self.ch(i), big);
        if first != 0 {
            while i < len && class(self.ch(i), big) == first {
                i += 1;
            }
        }
        while i < len && class(self.ch(i), big) == 0 {
            i += 1;
        }
        i
    }

    fn prev_word(&self, mut i: usize, big: bool) -> usize {
        while i > 0 && class(self.ch(i - 1), big) == 0 {
            i -= 1;
        }
        if i == 0 {
            return 0;
        }
        let c = class(self.ch(i - 1), big);
        while i > 0 && class(self.ch(i - 1), big) == c {
            i -= 1;
        }
        i
    }

    fn word_end(&self, i: usize, big: bool) -> usize {
        self.word_end_at(i + 1, big)
    }

    fn word_end_at(&self, mut i: usize, big: bool) -> usize {
        let len = self.buf.len();
        while i < len && class(self.ch(i), big) == 0 {
            i += 1;
        }
        if i >= len {
            return len.saturating_sub(1);
        }
        let c = class(self.ch(i), big);
        while i + 1 < len && class(self.ch(i + 1), big) == c {
            i += 1;
        }
        i
    }

    fn line_at(&self, line: usize, col_from: usize) -> usize {
        let col = col_from - self.buf.line_start(self.buf.line_of(col_from));
        let line = line.min(self.buf.lines() - 1);
        self.buf.line_start(line) + col.min(self.buf.line_len(line).saturating_sub(1))
    }

    fn paragraph(&self, head: usize, down: bool, n: usize) -> usize {
        let mut line = self.buf.line_of(head);
        let last = self.buf.lines() - 1;
        for _ in 0..n {
            loop {
                match down {
                    true if line < last => line += 1,
                    false if line > 0 => line -= 1,
                    _ => break,
                }
                if self.buf.line_len(line) == 0 {
                    break;
                }
            }
        }
        match (down, line == last) {
            (true, true) => self.buf.len(),
            _ => self.buf.line_start(line),
        }
    }

    fn find_char(&self, head: usize, kind: char, target: char, n: usize) -> Option<usize> {
        let line = self.buf.line_of(head);
        let (start, end) = (self.buf.line_start(line), self.buf.line_end(line));
        let mut at = head;
        for _ in 0..n {
            at = match kind {
                'f' | 't' => (at + 1..end).find(|&p| self.ch(p) == target)?,
                _ => (start..at).rev().find(|&p| self.ch(p) == target)?,
            };
        }
        Some(match kind {
            't' => at - 1,
            'T' => at + 1,
            _ => at,
        })
    }

    fn search(&self, head: usize, search: &Search, k: usize) -> Option<usize> {
        let text = search.text.as_str();
        if text.is_empty() {
            return None;
        }
        let hay = self.buf.rope.to_string();
        let fits = |i: &usize| !search.whole || !(hay[..*i].ends_with(is_word) || hay[i + text.len()..].starts_with(is_word));
        let next = |at: usize| match search.back {
            false => {
                let from = at + hay[at..].chars().next().map_or(0, char::len_utf8);
                hay[from..].match_indices(text).map(|m| m.0 + from).find(fits).or_else(|| hay.match_indices(text).map(|m| m.0).find(fits))
            }
            true => hay[..at].rmatch_indices(text).map(|m| m.0).find(fits).or_else(|| hay.rmatch_indices(text).map(|m| m.0).find(fits)),
        };
        let first = next(self.buf.rope.char_to_byte(head.min(self.buf.len())))?;
        let (mut at, mut left, mut done) = (first, k - 1, 0);
        while left > 0 {
            at = next(at)?;
            (left, done) = (left - 1, done + 1);
            if at == first {
                left %= done;
            }
        }
        Some(self.buf.rope.byte_to_char(at))
    }

    fn node(&mut self, head: usize, target: Target, forward: bool) -> Option<usize> {
        let (grammar, tree) = self.syntax.tree(self.buf)?;
        syntax::find(tree, grammar, self.buf, head, target, forward)
    }

    fn object(&mut self, head: usize, target: Target, inner: bool) -> Option<(usize, usize)> {
        let (grammar, tree) = self.syntax.tree(self.buf)?;
        syntax::object(tree, grammar, self.buf, head, target, inner).filter(|(a, b)| b > a)
    }

    fn set(&mut self, pos: usize) {
        *self.sels = vec![Sel::caret(pos.min(self.buf.len()))];
    }

    fn edit(&mut self, a: usize, b: usize, text: String) -> bool {
        self.edits(a, vec![(a, b, text)])
    }

    fn edits(&mut self, at: usize, list: Vec<(usize, usize, String)>) -> bool {
        *self.sels = vec![Sel::caret(at)];
        self.buf.apply(self.sels, list, Kind::Other, After::Carets)
    }
}

fn swap_case(text: &str) -> String {
    text.chars().map(|c| if c.is_uppercase() { c.to_lowercase().collect::<String>() } else { c.to_uppercase().collect() }).collect()
}

fn recased(c: char, with: Option<char>, text: &str) -> String {
    match (c, with) {
        ('u', _) => text.to_lowercase(),
        ('U', _) => text.to_uppercase(),
        ('r', Some(with)) => text.chars().map(|c| if c == '\n' { c } else { with }).collect(),
        _ => swap_case(text),
    }
}

fn edges(old: &ropey::Rope, new: &ropey::Rope) -> (usize, usize) {
    let head = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let (a, b) = (old.len_chars(), new.len_chars());
    let tail = old.chars_at(a).reversed().zip(new.chars_at(b).reversed()).take(a.min(b) - head).take_while(|(a, b)| a == b).count();
    (head, tail)
}

impl Repeat {
    fn finish(&self, cx: &mut Ctx) {
        let Some(grown) = cx.buf.len().checked_sub(self.rope.len_chars()) else { return };
        let (at, end, now) = (self.at, self.at + grown, &cx.buf.rope);
        let inside = matches!(cx.sels[..], [s] if s.is_empty() && (at..=end).contains(&s.head));
        if !inside || now.slice(..at) != self.rope.slice(..at) || now.slice(end..) != self.rope.slice(at..) {
            return;
        }
        let mut text = cx.buf.text_of(at, end);
        if self.lines {
            text = format!("\n{}{text}", cx.buf.text_of(cx.buf.line_start(cx.buf.line_of(at)), at));
        }
        let reg = Reg { text, shape: Shape::Chars };
        if !reg.text.is_empty() && put_fits(&reg, self.times - 1, 1) {
            cx.set(end);
            cx.buf.apply(cx.sels, vec![(end, end, reg.text.repeat(self.times - 1))], Kind::Type, After::Carets);
        }
    }
}

impl Vim {
    pub fn reset(&mut self) {
        let old = std::mem::take(self);
        *self = Vim { last: old.last, reg: old.reg, regs: old.regs, clip: old.clip, marks: old.marks, files: old.files, sub: old.sub, ..Default::default() };
    }

    pub fn place(&mut self, doc: u64, ctrl: bool) {
        (self.doc, self.ctrl) = (doc, ctrl);
    }

    pub fn forget(&mut self, doc: u64) {
        self.marks.remove(&doc);
    }

    pub fn asking(&self) -> bool {
        self.line.is_some() || self.confirm.is_some()
    }

    pub fn reveal(&self, sels: &[Sel]) -> Option<usize> {
        if self.mode == Mode::VisualBlock { Some(self.head) } else { sels.last().map(|s| s.head) }
    }

    pub fn status(&self) -> String {
        if let Some((_, _, with)) = self.confirm.as_ref().and_then(|c| c.edits.get(c.next)) {
            let short: String = with.chars().take(24).map(|c| if c == '\n' { '\u{21b5}' } else { c }).collect();
            return format!("Replace with \"{short}{}\"? y/n/a/l/q", if with.chars().count() > 24 { "..." } else { "" });
        }
        match &self.line {
            Some(line) => line.clone(),
            None if self.keys.is_empty() => format!("-- {} --", self.mode.label()),
            None => format!("-- {} --  {}", self.mode.label(), self.keys),
        }
    }

    pub fn keys(&mut self, events: &mut Vec<Event>, buf: &mut Document, syntax: &mut Syntax, sels: &mut Vec<Sel>, unit: &str, tab: usize) -> Out {
        let mut out = Out::default();
        let mut cx = Ctx { buf, syntax, sels, unit, tab };
        self.follow(cx.buf);
        let now: Vec<(usize, usize)> = if self.mode.visual() || self.confirm.is_some() { cx.sels.iter().map(|s| (s.anchor, s.head)).collect() } else { vec![] };
        if self.confirm.as_ref().is_some_and(|c| c.doc != self.doc || c.version != cx.buf.version || now != [c.shown]) {
            self.confirm = None;
        }
        if self.mode.visual() && self.shown != now {
            self.mode = Mode::Normal;
        }
        if self.mode == Mode::Normal && self.confirm.is_none() && cx.sels.len() == 1 && !cx.sels[0].is_empty() {
            let s = cx.sels[0];
            self.start_visual(Mode::Visual, s.anchor, if s.head > s.anchor { s.head - 1 } else { s.head }, &mut cx);
        }
        let mut keep = vec![];
        for event in std::mem::take(events) {
            let block = match &event {
                Event::Paste(_) if self.ctrl => Some(!std::mem::replace(&mut self.pasted, true)),
                Event::Key { key: Key::V, pressed: true, modifiers, .. } if modifiers.ctrl && !modifiers.command && !modifiers.shift && !modifiers.alt => Some(!std::mem::replace(&mut self.pasted, true)),
                Event::Key { key: Key::V, pressed: false, modifiers, .. } => {
                    let fresh = !std::mem::take(&mut self.pasted);
                    Some(fresh && modifiers.ctrl && !modifiers.shift && !modifiers.alt)
                }
                _ => None,
            };
            if self.mode == Mode::Insert {
                match &event {
                    Event::Key { key: Key::Escape, pressed: true, .. } => self.leave_insert(&mut cx),
                    Event::Text(t) => self.inserted.push_str(t),
                    _ => {}
                }
                keep.push(event);
                continue;
            }
            if self.confirm.is_some() {
                match &event {
                    _ if block.is_some() => {}
                    Event::Text(t) => t.chars().for_each(|c| self.answer(c, &mut cx, &mut out)),
                    Event::Key { key: Key::Escape, pressed: true, .. } => self.answer('q', &mut cx, &mut out),
                    Event::Key { modifiers, .. } if !modifiers.ctrl && !modifiers.command && !modifiers.alt => {}
                    Event::Paste(_) => {}
                    _ => keep.push(event),
                }
                continue;
            }
            if self.line.is_some() {
                self.line_event(&event, &mut cx, &mut out);
                continue;
            }
            if let Some(toggle) = block {
                if toggle {
                    self.feed(BLOCK, &mut cx, &mut out);
                }
                continue;
            }
            if let Event::Paste(text) = &event {
                if let Some(keys) = self.waiting.take() {
                    let text = text.replace("\r\n", "\n");
                    let shape = if text == self.clip.text { self.clip.shape } else if text.ends_with('\n') { Shape::Lines } else { Shape::Chars };
                    self.ready = Some(Reg { text, shape });
                    self.keys.clear();
                    keys.chars().for_each(|c| self.feed(c, &mut cx, &mut out));
                    self.ready = None;
                }
                continue;
            }
            if matches!(&event, Event::Text(_) | Event::Key { pressed: true, .. }) {
                self.waiting = None;
            }
            match &event {
                Event::Text(t) => t.chars().for_each(|c| self.feed(c, &mut cx, &mut out)),
                Event::Key { key, pressed: true, modifiers, .. } => {
                    let plain = !modifiers.ctrl && !modifiers.command && !modifiers.alt;
                    let mapped = match key {
                        Key::ArrowLeft if plain && !modifiers.shift => Some('h'),
                        Key::ArrowRight if plain && !modifiers.shift => Some('l'),
                        Key::ArrowUp if plain && !modifiers.shift => Some('k'),
                        Key::ArrowDown if plain && !modifiers.shift => Some('j'),
                        Key::Enter | Key::Backspace | Key::Delete if plain => Some(match key {
                            Key::Enter => 'j',
                            Key::Backspace => 'h',
                            _ => 'x',
                        }),
                        _ => None,
                    };
                    match (key, mapped) {
                        (Key::Enter, Some(_)) if self.keys.ends_with('r') => self.feed('\n', &mut cx, &mut out),
                        (_, Some(_)) if self.keys.ends_with(['r', 'f', 't', 'F', 'T', 'm', '\'', '`', '"']) => self.keys.clear(),
                        (_, Some(c)) => self.feed(c, &mut cx, &mut out),
                        (Key::Escape, _) => {
                            self.keys.clear();
                            if self.mode != Mode::Normal {
                                self.leave_visual(&mut cx);
                                cx.set(self.head);
                            }
                            keep.push(event);
                        }
                        (Key::Home | Key::End | Key::PageUp | Key::PageDown, _) => keep.push(event),
                        (Key::R, _) if modifiers.command && !modifiers.shift => {
                            cx.buf.redo(cx.sels);
                            self.follow(cx.buf);
                            out.moved = true;
                        }
                        _ if plain => {}
                        _ => keep.push(event),
                    }
                }
                _ => keep.push(event),
            }
        }
        *events = keep;
        if self.mode == Mode::Normal && self.confirm.is_none() && cx.sels.len() == 1 && cx.sels[0].is_empty() {
            let head = cx.sels[0].head;
            let line = cx.buf.line_of(head);
            if head == cx.buf.line_end(line) && cx.buf.line_len(line) > 0 {
                cx.set(head - 1);
            }
        }
        out
    }

    fn follow(&mut self, buf: &Document) {
        let Some(marks) = self.marks.get_mut(&self.doc).filter(|m| m.version != buf.version) else { return };
        let mut same = None;
        for (name, pos) in &mut marks.at {
            *pos = buf.mapped(marks.version, *pos).unwrap_or_else(|| {
                let (head, tail) = *same.get_or_insert_with(|| edges(&marks.rope, &buf.rope));
                let (old, new) = (marks.rope.len_chars(), buf.len());
                if *pos >= old - tail { *pos + new - old } else { (*pos).min(head) }
            });
            if name.is_ascii_uppercase()
                && let Some(file) = self.files.get_mut(name).filter(|f| Some(&f.0) == buf.path.as_ref())
            {
                let line = buf.line_of(*pos);
                (file.1, file.2) = (line, *pos - buf.line_start(line));
            }
        }
        (marks.version, marks.rope) = (buf.version, buf.rope.clone());
    }

    fn mark(&mut self, name: char, pos: usize, buf: &Document) {
        self.follow(buf);
        let marks = self.marks.entry(self.doc).or_insert_with(|| Marks { version: buf.version, rope: buf.rope.clone(), at: BTreeMap::new() });
        marks.at.insert(name, pos);
    }

    fn set_mark(&mut self, name: char, pos: usize, buf: &Document) -> bool {
        let name = if name == '`' { '\'' } else { name };
        if !name.is_ascii_alphabetic() && !matches!(name, '\'' | '<' | '>') {
            return false;
        }
        if name.is_ascii_uppercase() {
            let Some(path) = &buf.path else {
                crate::ui::notify(format!("Save the file first: mark {name} works across files."));
                return false;
            };
            let line = buf.line_of(pos);
            self.files.insert(name, (path.clone(), line, pos - buf.line_start(line)));
        }
        self.mark(name, pos, buf);
        true
    }

    fn find_mark(&self, name: char, buf: &Document) -> Option<usize> {
        let at = match name {
            '.' => buf.edited.map(|(version, pos)| buf.mapped(version, pos).unwrap_or(pos)),
            'A'..='Z' => {
                let (_, line, col) = self.files.get(&name).filter(|f| Some(&f.0) == buf.path.as_ref())?;
                let line = (*line).min(buf.lines() - 1);
                Some(buf.line_start(line) + (*col).min(buf.line_len(line)))
            }
            _ => self.marks.get(&self.doc)?.at.get(&if name == '`' { '\'' } else { name }).copied(),
        };
        at.map(|at| at.min(buf.len()))
    }

    fn start_visual(&mut self, mode: Mode, anchor: usize, head: usize, cx: &mut Ctx) {
        (self.mode, self.anchor, self.head) = (mode, anchor, head);
        (self.goal, self.wide, self.to_end) = (None, 0, false);
        self.show(cx);
    }

    fn leave_visual(&mut self, cx: &mut Ctx) {
        self.mark('<', self.anchor.min(self.head), cx.buf);
        self.mark('>', self.anchor.max(self.head), cx.buf);
        self.mode = Mode::Normal;
    }

    fn block(&self, cx: &Ctx) -> Block {
        let (a, h) = (cx.buf.line_of(self.anchor), cx.buf.line_of(self.head));
        let (from, to) = (cx.col(self.anchor), cx.col(self.head));
        let (left, right) = match (self.to_end, self.wide) {
            (true, _) => (from, usize::MAX),
            (_, 0) => (from.min(to), from.max(to) + 1),
            (_, wide) => (from, wide),
        };
        Block { first: a.min(h), last: a.max(h), left, right }
    }

    fn extent(&self, cx: &Ctx) -> Extent {
        let lines = cx.buf.line_of(self.anchor).abs_diff(cx.buf.line_of(self.head));
        let cols = match self.mode {
            Mode::VisualBlock => {
                let b = self.block(cx);
                b.right - b.left - 1
            }
            _ if lines == 0 => self.anchor.abs_diff(self.head),
            _ => cx.col(self.anchor.max(self.head)),
        };
        Extent { mode: self.mode, lines, cols, to_end: self.to_end }
    }

    fn select(&mut self, e: &Extent, cx: &mut Ctx) {
        let head = cx.sels.first().map_or(0, |s| s.head);
        let last = (cx.buf.line_of(head) + e.lines).min(cx.buf.lines() - 1);
        let (start, end) = (cx.buf.line_start(last), cx.buf.line_end(last));
        let to = match e.mode {
            Mode::VisualBlock => start + cx.col(head),
            Mode::Visual if e.lines == 0 => head + e.cols,
            _ => start + e.cols,
        };
        (self.mode, self.anchor, self.head) = (e.mode, head, to.min(end.saturating_sub(1).max(start)));
        (self.goal, self.to_end) = (None, e.to_end);
        self.wide = if e.mode == Mode::VisualBlock && !e.to_end { cx.col(head) + e.cols + 1 } else { 0 };
        self.show(cx);
    }

    fn store(&mut self, op: char, reg: Reg, out: &mut Out) {
        let name = self.target.take();
        if reg.text.is_empty() || name == Some('_') {
            return;
        }
        match name {
            Some(c) if c.is_ascii_uppercase() => {
                let slot = self.regs.entry(c.to_ascii_lowercase()).or_default();
                slot.append(reg);
                self.reg = slot.clone();
                return;
            }
            Some('+' | '*' | '"') | None => {
                self.clip = reg.clone();
                out.copy = Some(reg.text.clone());
                let kept = !matches!(name, Some('+' | '*'));
                if kept && op == 'y' {
                    self.regs.insert('0', reg.clone());
                } else if kept && (self.far || reg.text.contains('\n')) {
                    for slot in ('1'..='8').rev() {
                        if let Some(old) = self.regs.remove(&slot) {
                            self.regs.insert((slot as u8 + 1) as char, old);
                        }
                    }
                    self.regs.insert('1', reg.clone());
                } else if kept {
                    self.regs.insert('-', reg.clone());
                }
            }
            Some(c) => drop(self.regs.insert(c, reg.clone())),
        }
        self.reg = reg;
    }

    fn fetch(&mut self, keys: &str, out: &mut Out) -> Option<Reg> {
        let name = self.target.take();
        let reg = match name {
            None | Some('"') => return Some(self.reg.clone()).filter(|r| !r.text.is_empty()),
            Some('+' | '*') => match self.ready.take() {
                Some(reg) => Some(reg),
                None => {
                    (self.waiting, out.paste) = (Some(keys.to_owned()), true);
                    return None;
                }
            },
            Some(c) => self.regs.get(&c.to_ascii_lowercase()).cloned(),
        };
        let reg = reg.filter(|r| !r.text.is_empty());
        if reg.is_none() {
            crate::ui::notify(format!("Register {} is empty.", name.unwrap_or('"')));
        }
        reg
    }

    fn line_event(&mut self, event: &Event, cx: &mut Ctx, out: &mut Out) {
        let Some(line) = self.line.as_mut() else { return };
        match event {
            Event::Text(t) => line.push_str(t),
            Event::Key { key: Key::Backspace, pressed: true, .. } => {
                line.pop();
                if line.is_empty() {
                    self.line = None;
                }
            }
            Event::Key { key: Key::Escape, pressed: true, .. } => self.line = None,
            Event::Key { key: Key::Enter, pressed: true, .. } => {
                let line = self.line.take().unwrap_or_default();
                self.run_line(&line, cx, out);
            }
            _ => {}
        }
    }

    fn run_line(&mut self, line: &str, cx: &mut Ctx, out: &mut Out) {
        let (kind, body) = line.split_at(1);
        self.follow(cx.buf);
        if kind != ":" {
            match &mut self.search {
                Some(search) if body.is_empty() => search.back = kind == "?",
                None if body.is_empty() => {
                    crate::ui::notify("There is no earlier search to repeat.");
                    return;
                }
                _ => {
                    self.pattern = Some(substitute::literal(body));
                    self.search = Some(Search { text: body.to_owned(), back: kind == "?", whole: false });
                }
            }
            self.feed('n', cx, out);
            return;
        }
        match body.trim() {
            "w" => out.cmds.push(Command::Save),
            "q" | "q!" | "close" => out.cmds.push(Command::CloseEditor),
            "wq" | "x" => out.cmds.extend([Command::Save, Command::CloseEditor]),
            "wa" => out.cmds.push(Command::SaveAll),
            "" | "noh" | "nohlsearch" => {}
            _ => {
                if let Err(message) = self.ex(body, cx, out) {
                    crate::ui::notify(message);
                }
            }
        }
    }

    fn ex(&mut self, body: &str, cx: &mut Ctx, out: &mut Out) -> Result<(), String> {
        let (range, rest) = self.lines(body, cx)?;
        let rest = rest.trim_start();
        if let (Some((_, line)), true) = (range, rest.is_empty()) {
            self.mark('\'', cx.sels[0].head, cx.buf);
            cx.set(cx.first_nonblank(line));
            out.moved = true;
            return Ok(());
        }
        let args = rest.strip_prefix("substitute").or_else(|| rest.strip_prefix('s'));
        let args = args.map(str::trim_start).filter(|a| !a.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '"' | '\\' | '|')));
        let Some(args) = args else { return Err(format!("Not an editor command: {}", body.trim())) };
        let here = cx.buf.line_of(cx.sels[0].head);
        self.substitute(range.unwrap_or((here, here)), args, cx, out)
    }

    fn lines<'a>(&self, body: &'a str, cx: &Ctx) -> Parsed<'a, (usize, usize)> {
        if let Some(rest) = body.trim_start().strip_prefix('%') {
            return Ok((Some((0, cx.last_line())), rest));
        }
        let here = cx.buf.line_of(cx.sels[0].head);
        let (from, rest) = self.address(body, here, cx)?;
        let Some(rest) = rest.trim_start().strip_prefix(',') else { return Ok((from.map(|l| (l, l)), rest)) };
        let (to, rest) = self.address(rest, here, cx)?;
        let (from, to) = (from.unwrap_or(here), to.unwrap_or(here));
        Ok((Some((from.min(to), from.max(to))), rest))
    }

    fn address<'a>(&self, text: &'a str, here: usize, cx: &Ctx) -> Parsed<'a, usize> {
        let number = |text: &'a str| {
            let digits = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
            (text[..digits].parse::<usize>().unwrap_or(if digits == 0 { 1 } else { MAX_COUNT }).min(MAX_COUNT), &text[digits..])
        };
        let text = text.trim_start();
        let (mut line, mut rest) = match text.chars().next() {
            Some('.') => (Some(here), &text[1..]),
            Some('$') => (Some(cx.last_line()), &text[1..]),
            Some('\'') => {
                let name = text[1..].chars().next().ok_or("A mark name is missing after '.")?;
                let at = self.find_mark(name, cx.buf).ok_or_else(|| format!("Mark {name} is not set in this file."))?;
                (Some(cx.buf.line_of(at)), &text[1 + name.len_utf8()..])
            }
            Some('/' | '?' | '\\') => return Err("A search pattern as a line range is not supported. Use line numbers, ., $, % or marks.".into()),
            Some(c) if c.is_ascii_digit() => {
                let (n, rest) = number(text);
                (Some(n.max(1) - 1), rest)
            }
            _ => (None, text),
        };
        while let Some(sign @ ('+' | '-')) = rest.trim_start().chars().next() {
            let (n, tail) = number(&rest.trim_start()[1..]);
            let from = line.unwrap_or(here);
            (line, rest) = (Some(if sign == '+' { from + n } else { from.saturating_sub(n) }), tail);
        }
        Ok((line.map(|l| l.min(cx.last_line())), rest))
    }

    fn substitute(&mut self, lines: (usize, usize), args: &str, cx: &mut Ctx, out: &mut Out) -> Result<(), String> {
        let sub = substitute::Sub::parse(args, self.sub.as_ref(), self.pattern.as_deref())?;
        let edits = sub.edits(cx.buf, lines)?;
        self.pattern = Some(sub.pattern.clone());
        self.sub = Some(sub.clone());
        let (Some(first), Some(last)) = (edits.first(), edits.last()) else {
            return if sub.quiet { Ok(()) } else { Err(format!("Pattern not found: {}", sub.pattern)) };
        };
        let mut touched: Vec<usize> = edits.iter().map(|e| cx.buf.line_of(e.0)).collect();
        touched.dedup();
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let on = plural(touched.len(), "line", "lines");
        if sub.count {
            crate::ui::notify_info(format!("{} on {on}.", plural(edits.len(), "match", "matches")));
            return Ok(());
        }
        if cx.buf.read_only {
            return Err("This file is read-only.".into());
        }
        self.mark('\'', cx.sels[0].head, cx.buf);
        out.moved = true;
        if sub.confirm {
            self.confirm = Some(Confirm { doc: self.doc, version: 0, edits, next: 0, delta: 0, mark: cx.buf.undo_mark(), shown: (0, 0) });
            self.ask(cx);
            return Ok(());
        }
        let grown: isize = edits[..edits.len() - 1].iter().map(|e| e.2.chars().count() as isize - (e.1 - e.0) as isize).sum();
        let (at, landing, count) = (first.0, last.0 as isize + grown, edits.len());
        cx.set(at);
        cx.buf.replace(cx.sels, edits);
        self.follow(cx.buf);
        cx.set(cx.first_nonblank(cx.buf.line_of(landing as usize)));
        if count > 2 {
            crate::ui::notify_info(format!("{} on {on}.", plural(count, "replacement", "replacements")));
        }
        Ok(())
    }

    fn ask(&mut self, cx: &mut Ctx) {
        let Some(c) = &mut self.confirm else { return };
        match c.edits.get(c.next) {
            Some((a, b, _)) => {
                let shown = (a.saturating_add_signed(c.delta), b.saturating_add_signed(c.delta));
                *cx.sels = vec![Sel::new(shown.0, shown.1)];
                (c.shown, c.version) = (shown, cx.buf.version);
            }
            None => {
                cx.buf.squash(c.mark);
                cx.set(cx.first_nonblank(cx.buf.line_of(c.shown.0)));
                self.confirm = None;
            }
        }
    }

    fn answer(&mut self, key: char, cx: &mut Ctx, out: &mut Out) {
        let Some(c) = &mut self.confirm else { return self.feed(key, cx, out) };
        match key {
            'y' | 'l' => {
                let text = std::mem::take(&mut c.edits[c.next].2);
                let (a, b) = c.shown;
                c.delta += text.chars().count() as isize - (b - a) as isize;
                cx.edit(a, b, text);
                c.next = if key == 'l' { c.edits.len() } else { c.next + 1 };
            }
            'a' => {
                let moved = |at: usize| at.saturating_add_signed(c.delta);
                let rest = c.edits[c.next..].iter().map(|e| (moved(e.0), moved(e.1), e.2.clone())).collect();
                cx.buf.replace(cx.sels, rest);
                c.next = c.edits.len();
            }
            'n' => c.next += 1,
            'q' => c.next = c.edits.len(),
            _ => return,
        }
        out.moved = true;
        self.follow(cx.buf);
        self.ask(cx);
    }

    fn leave_insert(&mut self, cx: &mut Ctx) {
        self.mode = Mode::Normal;
        if let Some((keys, extent)) = self.change.take() {
            self.last = Some(Again { keys, text: std::mem::take(&mut self.inserted), extent });
        }
        if let Some(repeat) = self.repeat.take().filter(|r| r.doc == self.doc) {
            repeat.finish(cx);
        }
        if let Some((_, mark)) = self.undo.take().filter(|u| u.0 == self.doc) {
            cx.buf.squash(mark);
        }
        if let Some(s) = cx.sels.first().copied() {
            let start = cx.buf.line_start(cx.buf.line_of(s.head));
            cx.set(if s.head > start { s.head - 1 } else { s.head });
        }
    }

    fn feed(&mut self, c: char, cx: &mut Ctx, out: &mut Out) {
        self.keys.push(c);
        let keys = self.keys.clone();
        match self.run(&keys, cx, out) {
            Step::Wait => {}
            Step::Bad => self.keys.clear(),
            Step::Got(repeat) => {
                self.keys.clear();
                out.moved = true;
                if repeat && let Some(again) = self.last.clone() {
                    if let Some(extent) = &again.extent {
                        self.select(extent, cx);
                    }
                    again.keys.chars().for_each(|c| self.feed(c, cx, out));
                    if self.mode == Mode::Insert {
                        cx.buf.insert_text(cx.sels, &again.text);
                        self.inserted = again.text;
                        self.leave_insert(cx);
                    }
                }
            }
        }
    }

    fn motion(&mut self, s: &str, n: Option<usize>, cx: &mut Ctx, head: usize) -> Step<Span> {
        let mut chars = s.chars();
        let Some(m) = chars.next() else { return Step::Wait };
        let arg = chars.next();
        let k = n.unwrap_or(1);
        let line = cx.buf.line_of(head);
        let span = |to, lines, incl| Step::Got(Span { to, lines, incl });
        match m {
            'h' => span(head.saturating_sub(k).max(cx.buf.line_start(line)), false, false),
            'l' | ' ' => span((head + k).min(cx.buf.line_end(line)), false, false),
            'j' | 'k' => {
                let target = if m == 'j' { line + k } else { line.saturating_sub(k) };
                span(cx.line_at(target, head), true, false)
            }
            'w' | 'W' => span(steps(k, head, |p| cx.next_word(p, m == 'W')), false, false),
            'b' | 'B' => span(steps(k, head, |p| cx.prev_word(p, m == 'B')), false, false),
            'e' | 'E' => span(steps(k, head, |p| cx.word_end(p, m == 'E')), false, true),
            '0' => span(cx.buf.line_start(line), false, false),
            '^' => span(cx.first_nonblank(line), false, false),
            '$' => span(cx.buf.line_end((line + k - 1).min(cx.buf.lines() - 1)), false, false),
            'G' => span(cx.first_nonblank(n.map_or(cx.buf.lines() - 1, |n| n.max(1) - 1).min(cx.buf.lines() - 1)), true, false),
            'g' => match arg {
                None => Step::Wait,
                Some('g') => span(cx.first_nonblank(n.map_or(0, |n| n.max(1) - 1).min(cx.buf.lines() - 1)), true, false),
                _ => Step::Bad,
            },
            '{' | '}' => span(cx.paragraph(head, m == '}', k), false, false),
            ']' | '[' => match arg.map(syntax::target_of) {
                None => Step::Wait,
                Some(Some(target)) => (0..k).try_fold(head, |at, _| cx.node(at, target, m == ']')).map_or(Step::Bad, |to| span(to, false, false)),
                Some(None) => Step::Bad,
            },
            '\'' | '`' => {
                let Some(name) = arg else { return Step::Wait };
                match self.find_mark(name, cx.buf) {
                    Some(at) if m == '\'' => span(cx.first_nonblank(cx.buf.line_of(at)), true, false),
                    Some(at) => span(at, false, false),
                    None => {
                        crate::ui::notify(format!("Mark {name} is not set in this file."));
                        Step::Bad
                    }
                }
            }
            '%' => match cx.buf.matching_bracket(head) {
                Some((open, close)) => span(if head == open { close } else { open }, false, true),
                None => Step::Bad,
            },
            'f' | 't' | 'F' | 'T' => match arg {
                None => Step::Wait,
                Some(target) => {
                    self.find = Some((m, target));
                    cx.find_char(head, m, target, k).map_or(Step::Bad, |to| span(to, false, matches!(m, 'f' | 't')))
                }
            },
            ';' | ',' => {
                let Some((kind, target)) = self.find else { return Step::Bad };
                let kind = match (m, kind) {
                    (';', kind) => kind,
                    (_, 'f') => 'F',
                    (_, 'F') => 'f',
                    (_, 't') => 'T',
                    _ => 't',
                };
                cx.find_char(head, kind, target, k).map_or(Step::Bad, |to| span(to, false, matches!(kind, 'f' | 't')))
            }
            'n' | 'N' | '*' | '#' => {
                let mut from = head;
                if matches!(m, '*' | '#') {
                    let ahead = |min: u8| (head..cx.buf.line_end(line)).find(|&p| class(cx.ch(p), false) == min);
                    let Some(at) = ahead(1).or_else(|| ahead(2)) else {
                        crate::ui::notify("No word under the cursor.");
                        return Step::Bad;
                    };
                    let (a, b) = cx.buf.word_at(at);
                    let (text, whole) = (cx.buf.text_of(a, b), class(cx.ch(at), false) == 1);
                    self.pattern = Some(if whole { format!("\\V\\<{text}\\>") } else { substitute::literal(&text) });
                    self.search = Some(Search { text, back: m == '#', whole });
                    from = a;
                }
                let Some(mut search) = self.search.clone() else { return Step::Bad };
                search.back ^= m == 'N';
                match cx.search(from, &search, k) {
                    Some(at) => span(at, false, false),
                    None => {
                        crate::ui::notify(format!("Pattern not found: {}", search.text));
                        Step::Bad
                    }
                }
            }
            _ => Step::Bad,
        }
    }

    fn range(&self, cx: &Ctx, head: usize, span: Span) -> (usize, usize, bool) {
        let len = cx.buf.len();
        match span.lines {
            true => {
                let (a, b) = (cx.buf.line_of(head.min(span.to)), cx.buf.line_of(head.max(span.to)));
                (cx.buf.line_start(a), if b + 1 >= cx.buf.lines() { len } else { cx.buf.line_start(b + 1) }, true)
            }
            false => {
                let (a, b) = (head.min(span.to), head.max(span.to));
                (a, (b + span.incl as usize).min(len), false)
            }
        }
    }

    fn operate(&mut self, op: char, (a, b, lines): (usize, usize, bool), cx: &mut Ctx, out: &mut Out) {
        let mut text = cx.buf.text_of(a, b);
        if lines && !text.ends_with('\n') {
            text.push('\n');
        }
        if matches!(op, 'd' | 'c' | 'y') {
            self.store(op, Reg { text, shape: if lines { Shape::Lines } else { Shape::Chars } }, out);
        }
        match op {
            'y' => cx.set(if lines { cx.sels[0].head.max(a).min(b.saturating_sub(1)) } else { a }),
            'd' if lines => {
                let start = if b == cx.buf.len() && a > 0 && !cx.buf.text_of(a, b).ends_with('\n') { a - 1 } else { a };
                cx.edit(start, b, String::new());
                let line = cx.buf.line_of(start.min(cx.buf.len()));
                let line = if start < a { line + 1 } else { line }.min(cx.buf.lines() - 1);
                cx.set(cx.first_nonblank(line));
            }
            'd' => {
                cx.edit(a, b, String::new());
            }
            'c' => {
                let (a, b) = match lines {
                    true => (cx.first_nonblank(cx.buf.line_of(a)), cx.buf.line_end(cx.buf.line_of(b.saturating_sub(1).max(a)))),
                    false => (a, b),
                };
                self.undo = Some((self.doc, cx.buf.undo_mark()));
                cx.edit(a, b, String::new());
                self.mode = Mode::Insert;
            }
            '>' | '<' => {
                *cx.sels = vec![Sel::new(a, b.saturating_sub(1).max(a))];
                match op {
                    '>' => cx.buf.indent(cx.sels, cx.unit),
                    _ => cx.buf.outdent(cx.sels, cx.tab),
                };
                cx.set(cx.first_nonblank(cx.buf.line_of(a)));
            }
            _ => {}
        }
    }

    fn insert(&mut self, keys: &str, at: usize, times: usize, mark: (usize, usize), cx: &mut Ctx) -> Step<bool> {
        cx.set(at);
        self.undo = Some((self.doc, mark));
        self.repeat = (times > 1).then(|| Repeat { doc: self.doc, times, at, lines: keys.ends_with(['o', 'O']), rope: cx.buf.rope.clone() });
        self.mode = Mode::Insert;
        self.change = Some((keys.to_owned(), None));
        self.inserted.clear();
        Step::Got(false)
    }

    fn show(&mut self, cx: &mut Ctx) {
        let (a, h) = (self.anchor, self.head);
        *cx.sels = match self.mode {
            Mode::VisualBlock => {
                let (b, back) = (self.block(cx), !self.to_end && cx.col(h) < cx.col(a));
                self.rows(&b, cx).into_iter().map(|(from, to)| if back { Sel::new(to, from) } else { Sel::new(from, to) }).collect()
            }
            Mode::VisualLine => {
                let (la, lh) = (cx.buf.line_of(a), cx.buf.line_of(h));
                vec![match lh >= la {
                    true => Sel::new(cx.buf.line_start(la), cx.buf.line_end(lh)),
                    false => Sel::new(cx.buf.line_end(la), cx.buf.line_start(lh)),
                }]
            }
            _ if h >= a => vec![Sel::new(a, (h + 1).min(cx.buf.len()))],
            _ => vec![Sel::new((a + 1).min(cx.buf.len()), h)],
        };
        self.shown = cx.sels.iter().map(|s| (s.anchor, s.head)).collect();
    }

    fn rows(&self, b: &Block, cx: &Ctx) -> Vec<(usize, usize)> {
        let row = |line| {
            let (start, len) = (cx.buf.line_start(line), cx.buf.line_len(line));
            (start + b.left.min(len), start + b.right.min(len))
        };
        (b.first..=b.last).map(row).collect()
    }

    fn visual_range(&self, cx: &Ctx) -> (usize, usize, bool) {
        let span = Span { to: self.head, lines: self.mode != Mode::Visual, incl: true };
        self.range(cx, self.anchor, span)
    }

    fn insert_block(&mut self, keys: &str, extent: Extent, mark: (usize, usize), carets: Vec<usize>, cx: &mut Ctx) {
        if !carets.is_empty() {
            *cx.sels = carets.into_iter().map(Sel::caret).collect();
        }
        self.mode = Mode::Insert;
        self.change = Some((keys.to_owned(), Some(extent)));
        self.undo = Some((self.doc, mark));
        self.inserted.clear();
    }

    fn block_key(&mut self, c: char, arg: Option<char>, keys: &str, cx: &mut Ctx, out: &mut Out) -> Option<Step<bool>> {
        let (b, extent) = (self.block(cx), self.extent(cx));
        let mut rows = self.rows(&b, cx);
        let corner = rows[0].0;
        let reached: Vec<usize> = (b.first..=b.last).filter(|l| cx.buf.line_len(*l) > b.left).collect();
        let mark = cx.buf.undo_mark();
        match c {
            'y' | 'Y' | 'd' | 'x' | 'D' | 'c' | 's' | 'C' => {
                if matches!(c, 'D' | 'C') {
                    rows.iter_mut().zip(b.first..).for_each(|(row, line)| row.1 = cx.buf.line_end(line));
                }
                let op = match c {
                    'y' | 'Y' => 'y',
                    'd' | 'x' | 'D' => 'd',
                    _ => 'c',
                };
                let text = rows.iter().map(|r| cx.buf.text_of(r.0, r.1)).collect::<Vec<_>>().join("\n");
                self.leave_visual(cx);
                self.store(op, Reg { text, shape: Shape::Block }, out);
                if op != 'y' {
                    cx.edits(corner, rows.iter().map(|r| (r.0, r.1, String::new())).collect());
                }
                cx.set(corner);
                match op {
                    'c' => {
                        let carets = reached.iter().map(|l| cx.buf.line_start(*l) + b.left).collect();
                        self.insert_block(keys, extent, mark, carets, cx);
                    }
                    'd' => self.last = Some(Again { keys: keys.to_owned(), text: String::new(), extent: Some(extent) }),
                    _ => {}
                }
            }
            'I' | 'A' => {
                self.leave_visual(cx);
                cx.set(corner);
                let carets = match (c, self.to_end) {
                    ('I', _) => reached.iter().map(|l| cx.buf.line_start(*l) + b.left).collect(),
                    (_, true) => (b.first..=b.last).map(|l| cx.buf.line_end(l)).collect(),
                    _ => {
                        let short = (b.first..=b.last).filter(|l| cx.buf.line_len(*l) < b.right);
                        let pads = short.map(|l| (cx.buf.line_end(l), cx.buf.line_end(l), " ".repeat(b.right - cx.buf.line_len(l)))).collect();
                        cx.edits(corner, pads);
                        (b.first..=b.last).map(|l| (cx.buf.line_start(l) + b.right).min(cx.buf.line_end(l))).collect()
                    }
                };
                self.insert_block(keys, extent, mark, carets, cx);
            }
            'r' | '~' | 'u' | 'U' => {
                if c == 'r' && arg.is_none() {
                    return Some(Step::Wait);
                }
                let list = rows.iter().map(|r| (r.0, r.1, recased(c, arg, &cx.buf.text_of(r.0, r.1)))).collect();
                self.leave_visual(cx);
                cx.edits(corner, list);
                cx.set(corner);
                self.last = Some(Again { keys: keys.to_owned(), text: String::new(), extent: Some(extent) });
            }
            'O' => {
                let (a, h) = (cx.buf.line_of(self.anchor), cx.buf.line_of(self.head));
                let (from, to) = (cx.col(self.anchor), cx.col(self.head));
                self.anchor = cx.buf.line_start(a) + to.min(cx.buf.line_len(a));
                self.head = cx.buf.line_start(h) + from.min(cx.buf.line_len(h));
                self.goal = None;
                self.show(cx);
            }
            _ => return None,
        }
        Some(Step::Got(false))
    }

    fn put_visual(&mut self, reg: Reg, k: usize, cx: &mut Ctx) {
        let mark = cx.buf.undo_mark();
        let (a, b, lines) = self.visual_range(cx);
        let mode = self.mode;
        let block = self.block(cx);
        let rows = self.rows(&block, cx);
        if !put_fits(&reg, k, if mode == Mode::VisualBlock && reg.shape == Shape::Chars { rows.len() } else { 1 }) {
            return;
        }
        self.leave_visual(cx);
        match (mode, reg.shape) {
            (Mode::VisualBlock, Shape::Chars) if !reg.text.contains('\n') => {
                let text = reg.text.repeat(k);
                cx.edits(rows[0].0, rows.iter().map(|r| (r.0, r.1, text.clone())).collect());
                cx.set(rows[0].0);
            }
            (Mode::VisualBlock, shape) => {
                cx.edits(rows[0].0, rows.iter().map(|r| (r.0, r.1, String::new())).collect());
                cx.set(if shape == Shape::Lines { cx.buf.line_start(block.last) } else { rows[0].0 });
                self.put(if shape == Shape::Lines { 'p' } else { 'P' }, reg, k, cx);
            }
            (_, Shape::Block) if !lines => {
                cx.edit(a, b, String::new());
                cx.set(a);
                self.put('P', reg, k, cx);
            }
            _ if lines => {
                let mut text = reg.text.trim_end_matches('\n').to_owned() + "\n";
                text = text.repeat(k);
                if !cx.buf.text_of(a, b).ends_with('\n') {
                    text.pop();
                }
                cx.edit(a, b, text);
                cx.set(cx.first_nonblank(cx.buf.line_of(a)));
            }
            (_, shape) => {
                let text = reg.text.repeat(k);
                let count = text.chars().count();
                cx.edit(a, b, if shape == Shape::Lines { format!("\n{text}") } else { text });
                cx.set(if shape == Shape::Lines { a + 1 } else { a + count - 1 });
            }
        }
        cx.buf.squash(mark);
    }

    fn put(&mut self, c: char, reg: Reg, k: usize, cx: &mut Ctx) {
        if !put_fits(&reg, k, 1) {
            return;
        }
        let head = cx.sels.first().map_or(0, |s| s.head);
        let line = cx.buf.line_of(head);
        let after = if c == 'p' { (head + 1).min(cx.buf.line_end(line)) } else { head };
        match reg.shape {
            Shape::Lines => {
                let text = reg.text.repeat(k);
                let target = if c == 'p' { line + 1 } else { line };
                if target >= cx.buf.lines() {
                    let len = cx.buf.len();
                    cx.edit(len, len, format!("\n{}", text.trim_end_matches('\n')));
                } else {
                    let at = cx.buf.line_start(target);
                    cx.edit(at, at, text);
                }
                cx.set(cx.first_nonblank(target.min(cx.buf.lines() - 1)));
            }
            Shape::Chars => {
                let text = reg.text.repeat(k);
                let count = text.chars().count();
                cx.edit(after, after, text);
                cx.set(after + count - 1);
            }
            Shape::Block => {
                let col = cx.col(after);
                let width = reg.text.split('\n').map(|l| l.chars().count()).max().unwrap_or(0);
                let (mut list, mut below, len) = (vec![], String::new(), cx.buf.len());
                for (i, piece) in reg.text.split('\n').enumerate() {
                    let full = format!("{piece}{}", " ".repeat(width - piece.chars().count()));
                    let mut text = full.repeat(k - 1);
                    if line + i >= cx.buf.lines() {
                        below.push_str(&format!("\n{}{text}{piece}", " ".repeat(col)));
                        continue;
                    }
                    let (start, size) = (cx.buf.line_start(line + i), cx.buf.line_len(line + i));
                    text.push_str(if size > col { &full } else { piece });
                    let at = start + col.min(size);
                    list.push((at, at, " ".repeat(col.saturating_sub(size)) + &text));
                }
                list.push((len, len, below));
                cx.edits(after, list);
                cx.set(after);
            }
        }
    }

    fn run(&mut self, keys: &str, cx: &mut Ctx, out: &mut Out) -> Step<bool> {
        self.follow(cx.buf);
        (self.target, self.far) = (None, false);
        let (mut n, mut rest) = count(keys);
        while let Some(tail) = rest.strip_prefix('"') {
            let Some(name) = tail.chars().next() else { return Step::Wait };
            if !name.is_ascii_alphanumeric() && !matches!(name, '"' | '-' | '+' | '*' | '_') {
                return Step::Bad;
            }
            self.target = Some(name);
            let (more, tail) = count(&tail[1..]);
            n = match (n, more) {
                (None, None) => None,
                (a, b) => Some((a.unwrap_or(1) * b.unwrap_or(1)).min(MAX_COUNT)),
            };
            rest = tail;
        }
        let Some(c) = rest.chars().next() else { return Step::Wait };
        let arg = rest.chars().nth(1);
        let k = n.unwrap_or(1);
        let visual = self.mode.visual();
        let head = if visual { self.head } else { cx.sels.first().map_or(0, |s| s.head) };
        let line = cx.buf.line_of(head);
        let jumps = matches!(c, 'G' | 'g' | 'n' | 'N' | '*' | '#' | '%' | '{' | '}' | '\'' | '`');
        if c == 'm' {
            let Some(name) = arg else { return Step::Wait };
            return if self.set_mark(name, head, cx.buf) { Step::Got(false) } else { Step::Bad };
        }
        if let ('\'' | '`', Some(name @ 'A'..='Z')) = (c, arg)
            && let Some((path, line, col)) = self.files.get(&name).filter(|f| Some(&f.0) != cx.buf.path.as_ref()).cloned()
        {
            out.cmds.push(Command::GoToBookmark(path, line));
            if c == '`' {
                out.cmds.push(Command::GoTo(line + 1, col + 1));
            }
            return Step::Bad;
        }
        if visual {
            if self.mode == Mode::VisualBlock && let Some(step) = self.block_key(c, arg, keys, cx, out) {
                return step;
            }
            let extent = self.extent(cx);
            let again = Again { keys: keys.to_owned(), text: String::new(), extent: Some(extent.clone()) };
            let op = match c {
                'x' | 'd' | 'X' | 'D' => Some('d'),
                's' | 'c' | 'S' | 'C' | 'R' => Some('c'),
                'y' | 'Y' => Some('y'),
                '>' | '<' => Some(c),
                _ => None,
            };
            if let Some(op) = op {
                let mut range = self.visual_range(cx);
                if matches!(c, 'X' | 'D' | 'S' | 'C' | 'R' | 'Y') {
                    let (a, b) = (cx.buf.line_of(range.0), cx.buf.line_of(range.1.saturating_sub(1).max(range.0)));
                    range = (cx.buf.line_start(a), cx.after_line(b), true);
                }
                self.leave_visual(cx);
                self.operate(op, range, cx, out);
                match op {
                    'c' => {
                        self.change = Some((keys.to_owned(), Some(extent)));
                        self.inserted.clear();
                    }
                    'y' => {}
                    _ => self.last = Some(again),
                }
                return Step::Got(false);
            }
            match c {
                'v' | 'V' | BLOCK => {
                    let mode = match c {
                        'v' => Mode::Visual,
                        'V' => Mode::VisualLine,
                        _ => Mode::VisualBlock,
                    };
                    match self.mode == mode {
                        true => {
                            self.leave_visual(cx);
                            cx.set(self.head);
                        }
                        false => self.start_visual(mode, self.anchor, self.head, cx),
                    }
                    return Step::Got(false);
                }
                ':' => {
                    self.leave_visual(cx);
                    cx.set(self.head);
                    self.line = Some(":'<,'>".into());
                    return Step::Got(false);
                }
                'o' => {
                    std::mem::swap(&mut self.anchor, &mut self.head);
                    self.goal = None;
                    self.show(cx);
                    return Step::Got(false);
                }
                'J' | '~' | 'u' | 'U' | 'r' => {
                    if c == 'r' && arg.is_none() {
                        return Step::Wait;
                    }
                    let (a, b, _) = self.visual_range(cx);
                    self.leave_visual(cx);
                    match c {
                        'J' => {
                            *cx.sels = vec![Sel::new(a, b.saturating_sub(1).max(a))];
                            cx.buf.join_lines(cx.sels);
                        }
                        _ => {
                            let text = recased(c, arg, &cx.buf.text_of(a, b));
                            cx.edit(a, b, text);
                        }
                    }
                    cx.set(a);
                    self.last = Some(again);
                    return Step::Got(false);
                }
                'p' | 'P' => {
                    let Some(reg) = self.fetch(keys, out) else { return Step::Bad };
                    self.put_visual(reg, k, cx);
                    self.last = Some(again);
                    return Step::Got(false);
                }
                'a' | 'i' => {
                    let Some(kind) = arg else { return Step::Wait };
                    let (a, b, _) = self.visual_range(cx);
                    let grown = self.anchor < head;
                    let found = match kind {
                        'w' | 'W' | 'p' if grown => {
                            let next = if kind == 'p' { cx.after_line(line) } else { head + 1 };
                            if next >= cx.buf.len() {
                                return Step::Bad;
                            }
                            cx.text_object(next, kind, c == 'i', k).map(|r| (self.anchor, r.1))
                        }
                        _ if objects::NESTED.contains(kind) => (k..k + 64)
                            .map_while(|n| cx.text_object(head, kind, c == 'i', n))
                            .map(|r| (r.0, r.1))
                            .find(|r| !grown || (r.0 <= a && r.1 >= b && *r != (a, b))),
                        _ => cx.text_object(head, kind, c == 'i', k).map(|r| (r.0, r.1)),
                    };
                    let Some((a, b)) = found.filter(|r| r.0 < r.1) else { return Step::Bad };
                    let mode = if kind == 'p' { Mode::VisualLine } else { Mode::Visual };
                    self.start_visual(mode, a, b - 1, cx);
                    return Step::Got(false);
                }
                _ => {}
            }
            return match self.motion(rest, n, cx, head) {
                Step::Got(span) => {
                    let (block, down) = (self.mode == Mode::VisualBlock, matches!(c, 'j' | 'k'));
                    let goal = self.goal.filter(|_| down).unwrap_or(cx.col(head));
                    if jumps {
                        self.mark('\'', head, cx.buf);
                    }
                    self.head = match span.lines {
                        true if block && down => {
                            let to = cx.buf.line_of(span.to);
                            cx.buf.line_start(to) + goal.min(cx.buf.line_len(to).saturating_sub(1))
                        }
                        true => span.to,
                        false => span.to.min(cx.buf.len().saturating_sub(1)),
                    };
                    self.goal = (block && down).then_some(goal);
                    self.to_end = block && (c == '$' || (self.to_end && down));
                    self.wide = 0;
                    self.show(cx);
                    Step::Got(false)
                }
                Step::Wait => Step::Wait,
                Step::Bad => Step::Bad,
            };
        }
        let record = |me: &mut Self| me.last = Some(Again { keys: keys.to_owned(), text: String::new(), extent: None });
        let mark = cx.buf.undo_mark();
        match c {
            'i' => return self.insert(keys, head, k, mark, cx),
            'a' => return self.insert(keys, (head + 1).min(cx.buf.line_end(line)), k, mark, cx),
            'I' => return self.insert(keys, cx.first_nonblank(line), k, mark, cx),
            'A' => return self.insert(keys, cx.buf.line_end(line), k, mark, cx),
            'o' | 'O' => {
                cx.set(head);
                cx.buf.insert_line(cx.sels, c == 'O');
                let at = cx.sels[0].head;
                return self.insert(keys, at, k, mark, cx);
            }
            'v' | 'V' | BLOCK => {
                let mode = match c {
                    'v' => Mode::Visual,
                    'V' => Mode::VisualLine,
                    _ => Mode::VisualBlock,
                };
                self.start_visual(mode, head, head, cx);
                return Step::Got(false);
            }
            'u' => {
                for _ in 0..k {
                    if !cx.buf.undo(cx.sels) {
                        break;
                    }
                    self.follow(cx.buf);
                }
                if let Some(s) = cx.sels.first().copied() {
                    cx.set(s.start());
                }
                return Step::Got(false);
            }
            '.' => return Step::Got(true),
            ':' | '/' | '?' => {
                self.line = Some(c.to_string());
                return Step::Got(false);
            }
            'J' => {
                *cx.sels = vec![Sel::new(head, cx.buf.line_start((line + k.max(2) - 1).min(cx.buf.lines() - 1)))];
                cx.buf.join_lines(cx.sels);
                record(self);
                return Step::Got(false);
            }
            '~' => {
                let end = (head + k).min(cx.buf.line_end(line));
                let text = swap_case(&cx.buf.text_of(head, end));
                cx.edit(head, end, text);
                cx.set(end);
                record(self);
                return Step::Got(false);
            }
            'r' => {
                let Some(with) = arg else { return Step::Wait };
                let end = head + k;
                if end > cx.buf.line_end(line) {
                    return Step::Bad;
                }
                match with {
                    '\n' => cx.edit(head, end, with.to_string()),
                    _ => cx.edit(head, end, with.to_string().repeat(k)),
                };
                cx.set(if with == '\n' { head + 1 } else { end - 1 });
                record(self);
                return Step::Got(false);
            }
            'p' | 'P' => {
                let Some(reg) = self.fetch(keys, out) else { return Step::Bad };
                self.put(c, reg, k, cx);
                record(self);
                return Step::Got(false);
            }
            _ => {}
        }
        let alias = match c {
            'x' => Some("dl"),
            'X' => Some("dh"),
            'D' => Some("d$"),
            'C' => Some("c$"),
            's' => Some("cl"),
            'S' => Some("cc"),
            'Y' => Some("yy"),
            _ => None,
        };
        let (op, motion) = match alias {
            Some(alias) => (alias.chars().next().unwrap(), alias[1..].to_owned()),
            None if matches!(c, 'd' | 'c' | 'y' | '>' | '<') => (c, rest[1..].to_owned()),
            None => {
                return match self.motion(rest, n, cx, head) {
                    Step::Got(span) => {
                        if jumps {
                            self.mark('\'', head, cx.buf);
                        }
                        cx.set(span.to);
                        Step::Got(false)
                    }
                    Step::Wait => Step::Wait,
                    Step::Bad => Step::Bad,
                };
            }
        };
        let (n2, motion) = count(&motion);
        let n = match (n, n2) {
            (None, None) => None,
            (a, b) => Some((a.unwrap_or(1) * b.unwrap_or(1)).min(MAX_COUNT)),
        };
        let k = n.unwrap_or(1);
        let range = match motion.chars().next() {
            None => return Step::Wait,
            Some(m @ ('a' | 'i')) => {
                let Some(kind) = motion.chars().nth(1) else { return Step::Wait };
                match cx.text_object(head, kind, m == 'i', k).filter(|r| r.0 < r.1 || op == 'c') {
                    Some(range) => range,
                    None => return Step::Bad,
                }
            }
            Some(m) if m == op || (op == 'c' && c == 'S') || (op == 'y' && c == 'Y') => {
                let last = (line + k - 1).min(cx.buf.lines() - 1);
                (cx.buf.line_start(line), cx.after_line(last), true)
            }
            Some(_) => {
                let big = motion.starts_with('W');
                let change = op == 'c' && motion.starts_with(['w', 'W']) && cx.buf.len() > head && class(cx.ch(head), big) != 0;
                let mut span = match self.motion(motion, n, cx, head) {
                    _ if change => Span { to: steps(k - 1, cx.word_end_at(head, big), |p| cx.word_end(p, big)), lines: false, incl: true },
                    Step::Got(span) => span,
                    Step::Wait => return Step::Wait,
                    Step::Bad => return Step::Bad,
                };
                if !change && motion.starts_with(['w', 'W']) {
                    let last = steps(k - 1, head, |p| cx.next_word(p, big));
                    let end = cx.buf.line_end(cx.buf.line_of(last));
                    if last < end && end < span.to {
                        span.to = end;
                    }
                }
                self.far = motion.starts_with(['%', '`', 'n', 'N', '{', '}']);
                self.range(cx, head, span)
            }
        };
        self.operate(op, range, cx, out);
        match self.mode {
            Mode::Insert => {
                self.change = Some((keys.to_owned(), None));
                self.inserted.clear();
            }
            _ if op != 'y' => record(self),
            _ => {}
        }
        Step::Got(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, at: usize, keys: &str) -> (String, usize, Vim) {
        let mut buf = Document::from_text(text, "t".into());
        buf.path = Some("t.rs".into());
        let mut syntax = Syntax::default();
        let mut sels = vec![Sel::caret(at)];
        let mut vim = Vim::default();
        let mut events: Vec<Event> = keys
            .split('|')
            .flat_map(|part| match part {
                "<esc>" => vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }],
                "<c-v>" => [true, false].map(|pressed| Event::Key { key: Key::V, physical_key: None, pressed, repeat: false, modifiers: eframe::egui::Modifiers::CTRL }).to_vec(),
                "<cr>" => vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }],
                text => vec![Event::Text(text.into())],
            })
            .collect();
        let mut chunks = vec![];
        while !events.is_empty() {
            chunks.push(vec![events.remove(0)]);
        }
        for mut chunk in chunks {
            vim.keys(&mut chunk, &mut buf, &mut syntax, &mut sels, "    ", 4);
            for e in chunk {
                if let (Mode::Insert, Event::Text(t)) = (vim.mode, &e) {
                    buf.insert_text(&mut sels, t);
                }
            }
        }
        (buf.rope.to_string(), sels[0].head, vim)
    }

    #[test]
    fn motions_and_operators() {
        assert_eq!(run("one two three", 0, "w").1, 4);
        assert_eq!(run("one two three", 0, "2w").1, 8);
        assert_eq!(run("one two three", 0, "e").1, 2);
        assert_eq!(run("one two three", 8, "b").1, 4);
        assert_eq!(run("one two three", 0, "$").1, 12);
        assert_eq!(run("one two three", 0, "dw").0, "two three");
        assert_eq!(run("one two three", 0, "d2w").0, "three");
        assert_eq!(run("one two three", 0, "cw|ONE|<esc>").0, "ONE two three");
        assert_eq!(run("a b c", 0, "cw|X|<esc>").0, "X b c");
        assert_eq!(run("one two three", 2, "cw|X|<esc>").0, "onX two three");
        assert_eq!(run("a b c", 0, "2cW|X|<esc>").0, "X c");
        assert_eq!(run("one two three", 4, "D").0, "one ");
        assert_eq!(run("abc", 0, "x").0, "bc");
        assert_eq!(run("abc", 0, "3x").0, "");
        assert_eq!(run("a,b,c", 0, "dt,").0, ",b,c");
        assert_eq!(run("a,b,c", 0, "df,").0, "b,c");
        assert_eq!(run("a,b,c", 0, "f,;").1, 3);
        assert_eq!(run("abc", 1, "rx").0, "axc");
        let (text, at, _) = run("ab cd", 2, "r|<cr>");
        assert_eq!((text.as_str(), at), ("ab\ncd", 3));
        assert_eq!(run("ajb\nc", 0, "f|<cr>|x").0, "jb\nc");
        assert_eq!(run("abc", 0, "~~").0, "ABc");
        assert_eq!(run("one\ntwo\n", 0, "dw").0, "\ntwo\n");
    }

    #[test]
    fn lines_yank_paste_and_undo() {
        assert_eq!(run("a\nb\nc", 0, "dd").0, "b\nc");
        assert_eq!(run("a\nb\nc", 2, "dj").0, "a");
        assert_eq!(run("a\nb\nc", 4, "dd").0, "a\nb");
        assert_eq!(run("a\nb\nc", 0, "yyp").0, "a\na\nb\nc");
        assert_eq!(run("a\nb\nc", 4, "yyp").0, "a\nb\nc\nc");
        assert_eq!(run("a\nb\nc", 0, "ddp").0, "b\na\nc");
        assert_eq!(run("ab", 0, "xp").0, "ba");
        assert_eq!(run("a\nb\nc", 0, "2dd").0, "c");
        assert_eq!(run("a\nb", 0, "ddu").0, "a\nb");
        assert_eq!(run("a\nb\nc", 0, "G").1, 4);
        assert_eq!(run("a\nb\nc", 4, "gg").1, 0);
        assert_eq!(run("a\nb\nc", 0, "2G").1, 2);
        assert_eq!(run("a\nb", 0, ">>").0, "    a\nb");
        assert_eq!(run("a\nb", 0, "J").0, "a b");
    }

    #[test]
    fn inserts_visual_search_and_repeat() {
        assert_eq!(run("ab", 0, "a|X|<esc>").0, "aXb");
        assert_eq!(run("ab", 0, "A|!|<esc>").0, "ab!");
        assert_eq!(run("  ab", 3, "I|-|<esc>").0, "  -ab");
        assert_eq!(run("a", 0, "o|b|<esc>").0, "a\nb");
        assert_eq!(run("a", 0, "O|b|<esc>").0, "b\na");
        assert_eq!(run("a b c", 0, "dw.").0, "c");
        assert_eq!(run("a b", 0, "i|x|<esc>|w|.").0, "xa xb");
        assert_eq!(run("one two", 0, "vey").2.reg.text, "one");
        assert_eq!(run("one two", 0, "vex").0, " two");
        assert_eq!(run("a\nb\nc", 0, "Vjd").0, "c");
        assert_eq!(run("a\nb\nc", 0, "vjd").0, "\nc");
        assert_eq!(run("foo bar foo", 1, "/|foo|<cr>").1, 8);
        assert_eq!(run("foo bar foo", 0, "*").1, 8);
        assert_eq!(run("foo bar foo", 8, "N").1, 8);
        let (_, at, vim) = run("a\nb\nc", 0, ":|3|<cr>");
        assert_eq!((at, vim.line), (4, None));
    }

    #[test]
    fn one_undo_takes_back_a_whole_insert() {
        assert_eq!(run("one", 0, "o|foo|<esc>|u").0, "one");
        assert_eq!(run("one", 0, "O|foo|<esc>|u").0, "one");
        assert_eq!(run("one", 0, "o|foo|<esc>|.u").0, "one\nfoo");
        assert_eq!(run("one", 0, "i|a|\n|b|<esc>|u").0, "one");
        assert_eq!(run("one", 0, "A|foo|<esc>|A|bar|<esc>|u").0, "onefoo");
    }

    #[test]
    fn a_count_repeats_the_inserted_text() {
        let (text, at, _) = run("ab", 0, "2i|x|<esc>");
        assert_eq!((text.as_str(), at), ("xxab", 1));
        assert_eq!(run("ab", 0, "3a|x|y|<esc>").0, "axyxyxyb");
        assert_eq!(run("ab", 0, "2A|!|<esc>").0, "ab!!");
        assert_eq!(run("  ab", 3, "2I|-|<esc>").0, "  --ab");
        assert_eq!(run("  a\nb", 2, "2o|x|<esc>").0, "  a\n  x\n  x\nb");
        assert_eq!(run("  a", 2, "2O|x|<esc>").0, "  x\n  x\n  a");
        assert_eq!(run("ab", 0, "2i|x|<esc>|u").0, "ab");
        assert_eq!(run("ab", 0, "2o|x|<esc>|u").0, "ab");
        assert_eq!(run("ab", 0, "2i|x|<esc>|.").0, "xxxxab");
        assert_eq!(run("ab", 0, "2i|<esc>").0, "ab");
    }

    #[test]
    fn an_empty_search_repeats_the_last_one() {
        assert_eq!(run("a foo foo", 0, "/|foo|<cr>|/|<cr>").1, 6);
        assert_eq!(run("foo a foo", 4, "/|foo|<cr>|?|<cr>").1, 0);
        assert_eq!(run("xz", 0, "/|x|<cr>|/|<cr>|:|%s//y/g|<cr>").0, "yz");
        assert_eq!(run("xz", 0, "/|<cr>|:|%s//x/g|<cr>").0, "xz");
    }

    #[test]
    fn syntax_text_objects_and_motions() {
        let text = "struct S;\nimpl S {\n    fn f(a: u8, b: u8) {\n        g(a);\n    }\n}\nfn h() {}\n";
        let at = |s: &str| text.find(s).unwrap();
        assert_eq!(run(text, at("g(a)"), "dif").0, text.replace("g(a);", ""));
        assert_eq!(run(text, at("g(a)"), "daf").0, text.replace("fn f(a: u8, b: u8) {\n        g(a);\n    }", ""));
        assert_eq!(run(text, at("b: u8"), "daa").0, text.replace(", b: u8", ""));
        assert_eq!(run(text, at("a: u8"), "cia|x: i8|<esc>").0, text.replace("a: u8", "x: i8"));
        assert_eq!(run(text, at("g(a)"), "vac|y").2.reg.text, text[at("impl")..at("\nfn h")].to_owned());
        assert_eq!(run(text, at("g(a)"), "vic|d").0, text.replace("    fn f(a: u8, b: u8) {\n        g(a);\n    }", "    "));
        assert_eq!(run(text, 0, "]f").1, at("fn f"));
        assert_eq!(run(text, 0, "2]f").1, at("fn h"));
        assert_eq!(run(text, at("fn h"), "[c").1, at("impl"));
        assert_eq!(run(text, at("fn f"), "]a").1, at("a: u8"));
        assert_eq!(run(text, at("fn h"), "d[f").0, text.replace("fn f(a: u8, b: u8) {\n        g(a);\n    }\n}\n", ""));
        assert_eq!(run(text, 0, "dif").0, text);
        assert_eq!(run("plain words", 0, "]f").1, 0);
    }

    #[test]
    fn word_quote_bracket_tag_and_paragraph_objects() {
        assert_eq!(run("one two three", 5, "diw").0, "one  three");
        assert_eq!(run("one two three", 5, "daw").0, "one three");
        assert_eq!(run("one two", 5, "daw").0, "one");
        assert_eq!(run("  two", 3, "daw").0, "  ");
        assert_eq!(run("one two three", 0, "2daw").0, "three");
        assert_eq!(run("one two three", 0, "d3iw").0, " three");
        assert_eq!(run("a foo.bar b", 3, "diW").0, "a  b");
        assert_eq!(run("one two one", 0, "ciw|x|<esc>|w|.").0, "x x one");
        assert_eq!(run("a\n\nb", 2, "ciw|x|<esc>").0, "a\nx\nb");
        assert_eq!(run(r#"f("a \" b", 'c')"#, 5, "di\"").0, r#"f("", 'c')"#);
        assert_eq!(run(r#"f("ab", "c")"#, 0, "ci\"|x|<esc>").0, r#"f("x", "c")"#);
        assert_eq!(run(r#"x = "ab" ;"#, 5, "da\"").0, "x = ;");
        assert_eq!(run("x = '' ;", 4, "ci'|a|<esc>").0, "x = 'a' ;");
        assert_eq!(run("f(a, (b), c)", 6, "di(").0, "f(a, (), c)");
        assert_eq!(run("f(a, (b), c)", 6, "d2i(").0, "f()");
        assert_eq!(run("f(a, (b), c)", 11, "dab").0, "f");
        assert_eq!(run("a[1] <b>", 2, "ci[|2|<esc>").0, "a[2] <b>");
        assert_eq!(run("a[1] <b>", 6, "da<").0, "a[1] ");
        assert_eq!(run("f {\n    a;\n    b;\n}", 8, "di{").0, "f {\n}");
        assert_eq!(run("f {\n    a;\n    b;\n}", 8, "ci{|x|<esc>").0, "f {\n    x\n}");
        assert_eq!(run("f {}", 2, "ci{|x|<esc>").0, "f {x}");
        assert_eq!(run("no brackets", 3, "di(").0, "no brackets");
        assert_eq!(run("<a><b c='>'>x</b><br/></a>", 13, "dit").0, "<a><b c='>'></b><br/></a>");
        assert_eq!(run("<a><b>x</b></a>", 6, "dat").0, "<a></a>");
        assert_eq!(run("<a><b>x</b></a>", 6, "d2it").0, "<a></a>");
        assert_eq!(run("a\nb\n\nc\n", 0, "dip").0, "\nc\n");
        assert_eq!(run("a\nb\n\nc\n", 0, "dap").0, "c\n");
        assert_eq!(run("a\n\nb\n", 3, "dap").0, "a\n");
        assert_eq!(run("a\n\nb\n\nc", 0, "yap").2.reg, Reg { text: "a\n\n".into(), shape: Shape::Lines });
    }

    #[test]
    fn visual_objects_grow_when_repeated() {
        assert_eq!(run("f(a, (b, d), c)", 6, "vi(y").2.reg.text, "b, d");
        assert_eq!(run("f(a, (b, d), c)", 6, "vi(i(y").2.reg.text, "a, (b, d), c");
        assert_eq!(run("one two three four", 0, "viwiwiwy").2.reg.text, "one two");
        assert_eq!(run("a\nb\n\nc", 0, "vipd").0, "\nc");
        assert_eq!(run("one two", 0, "viwc|x|<esc>").0, "x two");
    }

    #[test]
    fn registers_keep_append_shift_and_discard() {
        assert_eq!(run("one two", 0, "\"ayiww\"byiw\"ap").0, "one tonewo");
        assert_eq!(run("a\nb\nc", 0, "\"ayyj\"Ayyj\"ap").0, "a\nb\nc\na\nb");
        assert_eq!(run("one two", 0, "yiwwdiw\"0p").0, "one one");
        assert_eq!(run("a\nb\nc\nd", 0, "dddd\"2p").0, "c\na\nd");
        assert_eq!(run("a\nb\nc\nd", 0, "2dd\"1p").0, "c\na\nb\nd");
        assert_eq!(run("ab\nc", 0, "xjdd\"-p").0, "ba");
        assert_eq!(run("one two", 0, "yiww\"_diwp").0, "one one");
        assert_eq!(run("one two", 0, "yiww\"_diw").2.reg.text, "one");
        assert_eq!(run("one two", 0, "viw\"zyw\"zP").0, "one onetwo");
        assert_eq!(run("a\nb", 0, "\"qp").0, "a\nb");
        assert_eq!(run("a b c d", 0, "\"adw\"_dw.\"aP").0, "a d");
        let mut vim = run("one two", 0, "\"+yiw").2;
        assert_eq!((vim.clip.text.as_str(), vim.regs.len()), ("one", 0));
        vim.reset();
        assert_eq!(vim.reg.text, "one");
    }

    fn press(vim: &mut Vim, buf: &mut Document, sels: &mut Vec<Sel>, events: Vec<Event>) -> Out {
        let mut events = events;
        vim.keys(&mut events, buf, &mut Syntax::default(), sels, "    ", 4)
    }

    #[test]
    fn the_clipboard_registers_wait_for_the_paste_event() {
        let (mut vim, mut buf, mut sels) = (Vim::default(), Document::from_text("ab", "t".into()), vec![Sel::caret(0)]);
        let text = |t: &str| vec![Event::Text(t.into())];
        assert_eq!(press(&mut vim, &mut buf, &mut sels, text("yl")).copy.as_deref(), Some("a"));
        assert!(press(&mut vim, &mut buf, &mut sels, text("\"ayl")).copy.is_none());
        assert!(press(&mut vim, &mut buf, &mut sels, text("\"+p")).paste);
        assert_eq!(buf.rope.to_string(), "ab");
        press(&mut vim, &mut buf, &mut sels, vec![Event::Paste("x\r\n".into())]);
        assert_eq!(buf.rope.to_string(), "ab\nx");
        press(&mut vim, &mut buf, &mut sels, vec![Event::Paste("stray".into())]);
        assert_eq!(buf.rope.to_string(), "ab\nx");
        assert!(press(&mut vim, &mut buf, &mut sels, text("gg.")).paste);
        press(&mut vim, &mut buf, &mut sels, vec![Event::Paste("y".into())]);
        assert_eq!(buf.rope.to_string(), "ayb\nx");
        vim.place(0, true);
        press(&mut vim, &mut buf, &mut sels, vec![Event::Paste("held".into()), Event::Paste("held".into())]);
        assert_eq!((vim.mode, buf.rope.to_string().as_str()), (Mode::VisualBlock, "ayb\nx"));
    }

    #[test]
    fn marks_jump_take_operators_and_follow_edits() {
        assert_eq!(run("a b\n  c d\ne", 8, "maG'a").1, 6);
        assert_eq!(run("a b\n  c d\ne", 8, "maG`a").1, 8);
        assert_eq!(run("a\nb\nc\nd", 2, "majd'a").0, "a\nd");
        assert_eq!(run("one two", 4, "ma0d`a").0, "two");
        assert_eq!(run("a\nb\nc", 4, "magg|O|x|<esc>|gg'a").1, 6);
        assert_eq!(run("a\nb\nc", 4, "maggddugg'a").1, 4);
        assert_eq!(run("a\nb\nc", 2, "G''").1, 2);
        assert_eq!(run("a\nb\nc", 2, "G``G``").1, 2);
        assert_eq!(run("one two", 0, "wviw|<esc>|0`>").1, 6);
        assert_eq!(run("a\nb", 0, "'x").1, 0);
        assert_eq!(run("a\nb\nc", 2, "mAgg'A").1, 2);
        let (mut vim, mut buf, mut sels) = (run("a\nbc", 3, "mB").2, Document::from_text("other", "u".into()), vec![Sel::caret(0)]);
        vim.place(9, false);
        let out = press(&mut vim, &mut buf, &mut sels, vec![Event::Text("`B".into())]);
        assert_eq!(out.cmds, [Command::GoToBookmark("t.rs".into(), 1), Command::GoTo(2, 2)]);
    }

    #[test]
    fn visual_block_inserts_changes_yanks_and_repeats() {
        let text = "abcd\nefgh\nijkl";
        assert_eq!(run(text, 1, "<c-v>|jjI|-|<esc>").0, "a-bcd\ne-fgh\ni-jkl");
        assert_eq!(run(text, 1, "<c-v>|jjlA|-|<esc>").0, "abc-d\nefg-h\nijk-l");
        assert_eq!(run(text, 1, "<c-v>|jjI|-+|<esc>|u").0, text);
        assert_eq!(run(text, 1, "<c-v>|jlc|X|<esc>").0, "aXd\neXh\nijkl");
        assert_eq!(run(text, 1, "<c-v>|jlc|X|<esc>|u").0, text);
        assert_eq!(run(text, 2, "<c-v>|jhd").0, "ad\neh\nijkl");
        assert_eq!(run(text, 1, "<c-v>|jd|.").0, "ad\neh\nijkl");
        assert_eq!(run(text, 0, "<c-v>|jI|-|<esc>|jj0|.").0, "-abcd\n-efgh\n-ijkl");
        assert_eq!(run(text, 0, "<c-v>|jly").2.reg, Reg { text: "ab\nef".into(), shape: Shape::Block });
        assert_eq!(run(text, 0, "<c-v>|jly$p").0, "abcdab\nefghef\nijkl");
        assert_eq!(run(text, 0, "<c-v>|jyGP").0, "abcd\nefgh\naijkl\ne");
        assert_eq!(run("ab\ncdef\ngh", 0, "<c-v>|jyG$p").0, "ab\ncdef\ngha\n  c");
        assert_eq!(run("abc\nd\nefg", 1, "<c-v>|jjI|-|<esc>").0, "a-bc\nd\ne-fg");
        assert_eq!(run("abc\nd\nefg", 1, "<c-v>|jjA|-|<esc>").0, "ab-c\nd -\nef-g");
        assert_eq!(run("abc\nd\nefg", 0, "<c-v>|jj$A|;|<esc>").0, "abc;\nd;\nefg;");
        assert_eq!(run("abc\nd\nefg", 1, "<c-v>|jjD").0, "a\nd\ne");
        assert_eq!(run(text, 1, "<c-v>|jlrx").0, "axxd\nexxh\nijkl");
        assert_eq!(run(text, 1, "<c-v>|jlU").0, "aBCd\neFGh\nijkl");
        assert_eq!(run(text, 0, "yl|<c-v>|<esc>").0, text);
        assert_eq!(run(text, 0, "yl|<c-v>|jlp").0, "acd\nagh\nijkl");
        assert_eq!(run(text, 0, "<c-v>|jlolo|d").0, "acd\negh\nijkl");
        assert_eq!(run(text, 0, "<c-v>|j|<c-v>").2.mode, Mode::Normal);
        assert_eq!(run(text, 0, "<c-v>|jVd").0, "ijkl");
        assert_eq!(run(text, 0, "<c-v>|j>").0, "    abcd\n    efgh\nijkl");
    }

    #[test]
    fn visual_changes_put_and_repeat_on_the_same_amount() {
        assert_eq!(run("abcdef", 0, "vld.").0, "ef");
        assert_eq!(run("a\nb\nc\nd\ne", 0, "Vjd.").0, "e");
        assert_eq!(run("abcdef", 0, "vlc|x|<esc>|l|.").0, "xxef");
        assert_eq!(run("one two", 0, "yiwwviwp").0, "one one");
        assert_eq!(run("a\nb\nc", 0, "yyjVp").0, "a\na\nc");
        assert_eq!(run("a\nb", 0, "yyjVp").0, "a\na");
        assert_eq!(run("a\nxyz", 0, "yyjlvp").0, "a\nx\na\nz");
        assert_eq!(run("abc", 0, "vlrx").0, "xxc");
        assert_eq!(run("one two", 0, "ciw|x|<esc>|u").0, "one two");
    }

    #[test]
    fn star_takes_whole_words_and_keeps_the_pattern_without_one() {
        assert_eq!(run("id width id", 0, "*").1, 9);
        assert_eq!(run("id width id", 0, "*|:|%s//key/g|<cr>").0, "key width key");
        assert_eq!(run("id x id", 6, "#").1, 0);
        assert_eq!(run("id width id", 0, "*n").1, 0);
        assert_eq!(run("  id, id", 0, "*").1, 6);
        assert_eq!(run("ab\n\nab", 0, "/|ab|<cr>|gg|j*|:|%s//x/|<cr>").0, "x\n\nx");
        assert_eq!(run("a b a b a", 0, "*999998n").1, 0);
    }

    #[test]
    fn a_missing_last_slash_keeps_spaces() {
        assert_eq!(run("a,b", 0, ":|s/,/, |<cr>").0, "a, b");
        assert_eq!(run("a,b", 0, ":|s/,/;/g |<cr>").0, "a;b");
        assert_eq!(run("a b", 0, ":|s/ |<cr>").0, "ab");
        assert_eq!(run("a\nb\nc", 0, ":| 2 |<cr>").1, 2);
    }

    #[test]
    fn huge_counts_end_at_once() {
        let start = std::time::Instant::now();
        assert_eq!(run("a b c", 0, "999999d999999w").0, "");
        assert_eq!(run("a b c", 4, "999999d999999b").0, "c");
        assert_eq!(run("a b c", 0, "999999d999999e").0, "");
        let text = format!("{}\n", "x".repeat(200));
        for keys in ["yy999999p", "yy999999P", "yiw999999p", "yyV999999p", "yiwv999999p", "<c-v>|y999999999p"] {
            let (out, _, _) = run(&text, 0, keys);
            assert!(out.len() <= MAX_PUT + text.len(), "{keys}");
        }
        assert_eq!(run(&text, 0, "yy999999p").0, text);
        assert_eq!(run("ab", 0, "yl3p").0, "aaaab");
        assert!(start.elapsed().as_secs() < 20);
    }

    #[test]
    fn dw_stops_at_the_line_end_only_for_its_last_word() {
        assert_eq!(run("a b\nc d", 0, "d3w").0, "d");
        assert_eq!(run("a b\nc d", 0, "d2w").0, "\nc d");
        assert_eq!(run("a b\nc d", 2, "dw").0, "a \nc d");
        assert_eq!(run("a b\nc d\ne", 0, "2d2w").0, "\ne");
    }

    #[test]
    fn whole_word_patterns_work_in_large_files() {
        let text = format!("{}word", "some other words\n".repeat(150_000));
        let out = run(&text, 0, ":|%s/\\<word\\>/x/|<cr>").0;
        assert!(out.ends_with("words\nx"));
    }

    #[test]
    fn substitutes_with_ranges_flags_and_repeat() {
        let text = "aa ab\naa\nba a\n";
        assert_eq!(run(text, 0, ":|s/a/x/|<cr>").0, "xa ab\naa\nba a\n");
        assert_eq!(run(text, 0, ":|s/a/x/g|<cr>").0, "xx xb\naa\nba a\n");
        assert_eq!(run(text, 0, ":|%s/a/x|<cr>").0, "xa ab\nxa\nbx a\n");
        assert_eq!(run(text, 0, ":|%s/a/x/g|<cr>|u").0, text);
        assert_eq!(run(text, 0, ":|2,3s/a/x/g|<cr>").0, "aa ab\nxx\nbx x\n");
        assert_eq!(run(text, 6, ":|.,$s/a/x/g|<cr>").0, "aa ab\nxx\nbx x\n");
        assert_eq!(run(text, 0, ":|.,+1s#a#/#|<cr>").0, "/a ab\n/a\nba a\n");
        assert_eq!(run(text, 0, "ma2G|:|'a,.s/a/x/|<cr>").0, "xa ab\nxa\nba a\n");
        assert_eq!(run(text, 0, "Vj:|s/a/x/g|<cr>").0, "xx xb\nxx\nba a\n");
        assert_eq!(run(text, 0, ":|%s/A/x/gi|<cr>").0, "xx xb\nxx\nbx x\n");
        assert_eq!(run(text, 0, ":|%s/zz/x/|<cr>").0, text);
        assert_eq!(run(text, 0, ":|%s/a/x/gp|<cr>").0, text);
        assert_eq!(run(text, 0, ":|%s/a/x/gn|<cr>").0, text);
        assert_eq!(run(text, 0, ":|s/a/x/|<cr>|j|:|s|<cr>").0, "xa ab\nxa\nba a\n");
        assert_eq!(run(text, 0, "/|ab|<cr>|:|%s//z/|<cr>").0, "aa z\naa\nba a\n");
        assert_eq!(run(text, 0, ":|%s/$/;/|<cr>").0, "aa ab;\naa;\nba a;\n");
        assert_eq!(run(text, 0, ":|%s/\\n/,/|<cr>").0, "aa ab,aa,ba a\n");
        assert_eq!(run(text, 0, ":|%s/^/- /|<cr>").1, 13);
        assert_eq!(run("a b", 0, ":|s/ /\\r/|<cr>").0, "a\nb");
        assert_eq!(run("axb\n\nc", 0, ":|%s/x*/-/g|<cr>").0, "-a-b\n-\n-c");
        assert_eq!(run("a/b", 0, ":|s/\\//./|<cr>").0, "a.b");
        assert_eq!(run("", 0, ":|%s/^/x/|<cr>").0, "x");
        assert_eq!(run("a\nb\nc", 0, ":|999|<cr>").1, 4);
    }

    #[test]
    fn substitute_asks_before_each_change_with_the_c_flag() {
        let text = "a a\na a";
        assert_eq!(run(text, 0, ":|%s/a/xx/gc|<cr>|ynyn").0, "xx a\nxx a");
        assert_eq!(run(text, 0, ":|%s/a/xx/gc|<cr>|na").0, "a xx\nxx xx");
        assert_eq!(run(text, 0, ":|%s/a/xx/gc|<cr>|nl").0, "a xx\na a");
        assert_eq!(run(text, 0, ":|%s/a/xx/gc|<cr>|y|<esc>|x").0, "x a\na a");
        assert_eq!(run(text, 0, ":|%s/a/xx/gc|<cr>|yyyy|u").0, text);
        let (_, _, vim) = run(text, 0, ":|%s/a/xx/gc|<cr>|n");
        assert!(vim.asking() && vim.status().starts_with("Replace with \"xx\"?"));
    }

    #[test]
    fn vim_patterns_become_regular_expressions() {
        let out = |p: &str| substitute::translate(p).map(|r| r.0);
        for (vim, regex) in [
            (r"\(a\|b\)\+", "(a|b)+"), (r"a+(b)", r"a\+\(b\)"), (r"\v(a|b)+", "(a|b)+"), (r"\va\+", r"a\+"),
            (r"\<x\>", r"\b(?=\w)x\b(?<=\w)"), (r"a\{2,}b\{-1,3}", "a{2,}b{1,3}?"), (r".\{-}", ".*?"), ("*a*", r"\*a*"),
            (r"^a$b^$", r"^a\$b\^$"), (r"[^a]x", r"[^a\n]x"), ("[]a]", r"[\]a]"), ("a[", r"a\["), (r"\V.*", r"\.\*"), (r"\%(a\)", "(?:a)"),
            (r"\s\S", r"[ \t][^ \t\n]"), (r"a\=b\?", "a?b?"), (r"\(a\)\1", r"(a)(?:\1)"),
        ] {
            assert_eq!(out(vim).as_deref(), Ok(regex), "{vim}");
        }
        for bad in [r"a\zsb", r"a\@=", "~", "a\\", r"a\{2"] {
            assert!(out(bad).is_err(), "{bad}");
        }
        assert_eq!(substitute::translate(r"\cab").unwrap().1, Some(true));
        assert_eq!(run("foo bar", 0, r":|s/\(\w*\) \(\w*\)/\u\2 \U\1\E&/|<cr>").0, "Bar FOOfoo bar");
        assert_eq!(run("a1 b2", 0, r":|s/[a-z]\d/<&>\&/g|<cr>").0, "<a1>& <b2>&");
        assert_eq!(run("abc", 0, r":|s/x*/-/g|<cr>").0, "-a-b-c");
    }
}
