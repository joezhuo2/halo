use super::search_edits::Found;
use ropey::{Rope, RopeSlice};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

type OldLines = Vec<(usize, String)>;

const MOST_LINES: usize = 64;
const LONG_LINE: usize = 10_000;

static NEXT_VERSION: AtomicU64 = AtomicU64::new(1);

fn next_version() -> u64 {
    NEXT_VERSION.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Sel {
    pub anchor: usize,
    pub head: usize,
    pub goal: Option<usize>,
    #[serde(default)]
    pub virt: usize,
}

impl Sel {
    pub fn caret(pos: usize) -> Self {
        Self { anchor: pos, head: pos, goal: None, virt: 0 }
    }

    pub fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head, goal: None, virt: 0 }
    }

    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

pub fn same(a: &[Sel], b: &[Sel]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.anchor == y.anchor && x.head == y.head && x.virt == y.virt)
}

pub fn merge_sels(sels: &mut Vec<Sel>) {
    sels.sort_by_key(|s| (s.start(), s.end()));
    let mut out: Vec<Sel> = Vec::with_capacity(sels.len());
    for s in sels.drain(..) {
        if let Some(last) = out.last_mut()
            && (s.start() < last.end() || (s.start() == last.end() && (s.is_empty() || last.is_empty())))
        {
            let (start, end) = (last.start(), last.end().max(s.end()));
            *last = if last.head < last.anchor { Sel::new(end, start) } else { Sel::new(start, end) };
            continue;
        }
        out.push(s);
    }
    *sels = out;
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Type,
    Delete,
    Other,
}

#[derive(Clone, Copy)]
pub enum Take {
    Current,
    Incoming,
    Both,
}

pub enum After {
    Carets,
    Map,
}

#[derive(Clone, Copy)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    WordRight,
    WordPartLeft,
    WordPartRight,
    Home,
    End,
    DocStart,
    DocEnd,
    PageUp(usize),
    PageDown(usize),
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Change {
    pos: usize,
    removed: String,
    inserted: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Transaction {
    changes: Vec<Change>,
    before: Vec<Sel>,
    after: Vec<Sel>,
    kind: Kind,
    from: u64,
    to: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Node {
    t: Transaction,
    parent: usize,
    next: Option<usize>,
    time: u64,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Undofile {
    hash: u64,
    version: u64,
    cur: usize,
    nodes: Vec<Node>,
}

pub struct UndoState {
    pub id: usize,
    pub depth: usize,
    pub current: bool,
    pub time: u64,
    pub label: String,
}

fn root_node() -> Node {
    Node { t: Transaction { changes: vec![], before: vec![], after: vec![], kind: Kind::Other, from: 0, to: 0 }, parent: 0, next: None, time: 0 }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

fn replay(rope: &mut Rope, changes: &[Change], forward: bool) -> usize {
    let mut line = usize::MAX;
    let mut step = |c: &Change| {
        let (gone, put) = if forward { (&c.removed, &c.inserted) } else { (&c.inserted, &c.removed) };
        let count = gone.chars().count();
        if count > 0 {
            rope.remove(c.pos..c.pos + count);
        }
        if !put.is_empty() {
            rope.insert(c.pos, put);
        }
        line = line.min(rope.char_to_line(c.pos.min(rope.len_chars())));
    };
    match forward {
        true => changes.iter().for_each(&mut step),
        false => changes.iter().rev().for_each(&mut step),
    }
    line
}

pub fn undo_dir() -> PathBuf {
    crate::settings::dir().join("undo")
}

type EditList = Vec<(usize, usize, String)>;

pub struct Document {
    pub rope: Rope,
    pub path: Option<PathBuf>,
    pub title: String,
    pub crlf: bool,
    pub encoding: Encoding,
    pub indent: Option<(bool, usize)>,
    pub disk: Option<std::time::SystemTime>,
    pub(super) disk_hash: Option<(usize, u64)>,
    pub version: u64,
    saved: u64,
    nodes: Vec<Node>,
    cur: usize,
    moves: Vec<(u64, u64, EditList, Option<OldLines>)>,
    pub edited: Option<(u64, usize)>,
    pub dirty_from: Option<usize>,
    pub note: Option<String>,
    pub read_only: bool,
    pub large: bool,
    pub editorconfig: crate::editorconfig::Props,
    pub virtual_space: bool,
    results: Vec<(usize, Arc<Vec<Found>>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    Latin1,
}

impl Encoding {
    pub const ALL: [Self; 5] = [Self::Utf8, Self::Utf8Bom, Self::Utf16Le, Self::Utf16Be, Self::Latin1];

    pub fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 with BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Latin1 => "Western (ISO 8859-1)",
        }
    }

    pub(crate) fn detect(bytes: &[u8]) -> Self {
        match bytes {
            [0xEF, 0xBB, 0xBF, ..] => Self::Utf8Bom,
            [0xFF, 0xFE, ..] => Self::Utf16Le,
            [0xFE, 0xFF, ..] => Self::Utf16Be,
            _ => Self::Utf8,
        }
    }

    pub(crate) fn decode(self, bytes: &[u8]) -> (String, bool) {
        let little = self == Self::Utf16Le;
        match self {
            Self::Utf8 | Self::Utf8Bom => {
                let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
                match std::str::from_utf8(bytes) {
                    Ok(text) => (text.to_owned(), false),
                    Err(_) => (String::from_utf8_lossy(bytes).into_owned(), true),
                }
            }
            Self::Utf16Le | Self::Utf16Be => {
                let bytes = bytes.strip_prefix(if little { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] }).unwrap_or(bytes);
                let unit = |pair: &[u8; 2]| if little { u16::from_le_bytes(*pair) } else { u16::from_be_bytes(*pair) };
                let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(unit).collect();
                match String::from_utf16(&units) {
                    Ok(text) => (text, bytes.len() % 2 == 1),
                    Err(_) => (String::from_utf16_lossy(&units), true),
                }
            }
            Self::Latin1 => (bytes.iter().map(|b| *b as char).collect(), false),
        }
    }

    pub(super) fn encode(self, text: &str) -> Vec<u8> {
        match self {
            Self::Utf8 => text.as_bytes().to_vec(),
            Self::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat(),
            Self::Utf16Le => [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
            Self::Utf16Be => [0xFE, 0xFF].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect(),
            Self::Latin1 => text.chars().map(|c| u8::try_from(c as u32).unwrap_or(b'?')).collect(),
        }
    }
}

pub struct Pattern {
    re: fancy_regex::Regex,
    regex: bool,
}

impl Pattern {
    pub fn new(text: &str, case: bool, word: bool, regex: bool) -> Result<Self, String> {
        let mut source = if regex { text.to_owned() } else { fancy_regex::escape(text).into_owned() };
        if word {
            source = format!(r"\b(?:{source})\b");
        }
        let flags = if case { "(?m)" } else { "(?mi)" };
        fancy_regex::Regex::new(&format!("{flags}{source}")).map(|re| Self { re, regex }).map_err(|e| e.to_string())
    }

    fn matches(&self, hay: &str) -> impl Iterator<Item = (usize, usize)> {
        self.re.find_iter(hay).map_while(Result::ok).filter(|m| m.end() > m.start()).map(|m| (m.start(), m.end()))
    }

    pub fn find(&self, hay: &str) -> Vec<(usize, usize)> {
        self.matches(hay).take(20_000).collect()
    }

    fn replacement(&self, hay: &str, (from, to): (usize, usize), with: &str, preserve: bool) -> String {
        let (found, mut text) = (&hay[from..to], with.to_owned());
        if self.regex
            && let Ok(Some(groups)) = self.re.captures_from_pos(hay, from)
        {
            text.clear();
            groups.expand(with, &mut text);
        }
        let letters = || found.chars().filter(|c| c.is_alphabetic());
        match letters().next() {
            Some(_) if !preserve => text,
            Some(_) if letters().all(char::is_uppercase) => text.to_uppercase(),
            Some(_) if letters().all(char::is_lowercase) => text.to_lowercase(),
            Some(first) if first.is_uppercase() => {
                let mut chars = text.chars();
                chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
            }
            _ => text,
        }
    }
}

fn braced(with: &str) -> String {
    let (mut out, mut rest) = (String::with_capacity(with.len()), with);
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let digits = tail[1..].bytes().take_while(u8::is_ascii_digit).count();
        let used = if tail.starts_with("$$") { 2 } else { 1 + digits };
        match digits {
            0 => out.push_str(&tail[..used]),
            _ => out.push_str(&format!("${{{}}}", &tail[1..used])),
        }
        rest = &tail[used..];
    }
    out + rest
}

const PAIRS: [(char, char); 6] = [('(', ')'), ('[', ']'), ('{', '}'), ('"', '"'), ('\'', '\''), ('`', '`')];

static SEPARATORS: [std::sync::atomic::AtomicU64; 2] = [std::sync::atomic::AtomicU64::new(0xfc00_fffe_0000_0000), std::sync::atomic::AtomicU64::new(0x7800_0001_7800_0001)];

pub fn separator_mask(separators: &str) -> [u64; 2] {
    let mut mask = [0u64; 2];
    for c in separators.chars().filter(char::is_ascii) {
        mask[c as usize / 64] |= 1 << (c as usize % 64);
    }
    mask
}

pub fn set_word_separators(separators: &str) {
    for (slot, bits) in SEPARATORS.iter().zip(separator_mask(separators)) {
        slot.store(bits, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(super) fn is_word_in(c: char, mask: [u64; 2]) -> bool {
    match c.is_ascii() {
        true => !c.is_ascii_whitespace() && !c.is_ascii_control() && mask[c as usize / 64] & (1 << (c as usize % 64)) == 0,
        false => c.is_alphanumeric(),
    }
}

pub fn is_word(c: char) -> bool {
    is_word_in(c, word_separators())
}

pub(super) fn word_separators() -> [u64; 2] {
    SEPARATORS.each_ref().map(|s| s.load(std::sync::atomic::Ordering::Relaxed))
}

fn map_pos(edits: &[(usize, usize, String)], pos: usize) -> usize {
    let mut delta = 0isize;
    for (start, end, text) in edits {
        let inserted = text.chars().count();
        if pos >= *end {
            delta += inserted as isize - (end - start) as isize;
        } else if pos > *start {
            return (*start as isize + delta) as usize + inserted;
        } else {
            break;
        }
    }
    (pos as isize + delta) as usize
}

pub fn title_case(text: &str) -> String {
    let chars: Vec<char> = text.to_lowercase().chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        let start = match i.checked_sub(1).map(|j| chars[j]) {
            None => true,
            Some('\'') => i < 2 || !chars[i - 2].is_alphabetic(),
            Some(p) => !p.is_alphanumeric(),
        };
        match start && c.is_alphabetic() {
            true => out.extend(c.to_uppercase()),
            false => out.push(c),
        }
    }
    out
}

fn split_humps(text: &str, sep: char) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
        if let Some(p) = i.checked_sub(1).map(|j| chars[j])
            && c.is_uppercase()
            && (p.is_lowercase() || ((p.is_uppercase() || p.is_numeric()) && next_lower))
        {
            out.push(sep);
        }
        out.push(c);
    }
    out.to_lowercase()
}

pub fn snake_case(text: &str) -> String {
    split_humps(text, '_')
}

pub fn kebab_case(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let inner = |i: usize| i > 0 && !chars[i - 1].is_whitespace() && chars.get(i + 1).is_some_and(|n| !n.is_whitespace());
    let dashed: String = chars.iter().enumerate().map(|(i, &c)| if c == '_' && inner(i) { '-' } else { c }).collect();
    split_humps(&dashed, '-')
}

pub fn camel_case(text: &str) -> String {
    let multi = text.contains('\n');
    let mut words = text.split(|c: char| c == '_' || c == '-' || (!multi && c.is_whitespace()));
    let first = words.next().unwrap_or_default();
    let mut rest = first.chars();
    let mut out: String = match (rest.next(), rest.clone().next()) {
        (Some(a), Some(b)) if a.is_uppercase() && !b.is_uppercase() => a.to_lowercase().chain(rest).collect(),
        _ => first.to_owned(),
    };
    for word in words {
        let mut chars = word.chars();
        if let Some(head) = chars.next() {
            out.extend(head.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

pub fn column_width(c: char) -> usize {
    match c {
        '\t' => 4,
        c if c as u32 >= 0x1100 => 2,
        _ => 1,
    }
}

pub fn wrap(text: impl Iterator<Item = char>, cols: usize, mut cut: impl FnMut(usize)) {
    let (mut width, mut soft) = (0, None::<(usize, usize)>);
    for (i, c) in text.enumerate() {
        // shortcut: widths are guessed (tab 4, CJK 2), upgrade to measured glyphs if rows overflow
        let w = column_width(c);
        if width + w > cols && width > 0 {
            match soft.take() {
                Some((at, upto)) if at <= i => {
                    cut(at);
                    width -= upto;
                }
                _ => {
                    cut(i);
                    width = 0;
                }
            }
        }
        width += w;
        if c == ' ' || c == '\t' {
            soft = Some((i + 1, width));
        }
    }
}

pub fn hidden(folds: &[(usize, usize)], line: usize) -> Option<usize> {
    folds.iter().position(|f| f.0 < line && line <= f.1)
}

pub fn disk_time(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

fn fingerprint(bytes: &[u8]) -> (usize, u64) {
    use std::hash::{DefaultHasher, Hasher};
    let mut hash = DefaultHasher::new();
    hash.write(bytes);
    (bytes.len(), hash.finish())
}

pub const HUGE: u64 = 256 * 1024 * 1024;

pub fn looks_binary(bytes: &[u8], text: &str, lossy: bool, encoding: Encoding) -> bool {
    let wide = matches!(encoding, Encoding::Utf16Le | Encoding::Utf16Be);
    if !wide && bytes.iter().take(8192).any(|b| *b == 0) {
        return true;
    }
    let bad = text.chars().take(8192).filter(|c| *c == '\u{fffd}').count();
    lossy && bad > 16 && bad * 10 > text.chars().take(8192).count()
}

fn title_of(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

impl Document {
    pub fn from_text(text: &str, title: String) -> Self {
        let version = next_version();
        Self {
            rope: Rope::from_str(text),
            path: None,
            title,
            crlf: cfg!(windows),
            encoding: Encoding::Utf8,
            indent: None,
            disk: None,
            disk_hash: None,
            version,
            saved: version,
            nodes: vec![root_node()],
            cur: 0,
            moves: vec![],
            edited: None,
            dirty_from: None,
            note: None,
            read_only: false,
            large: false,
            editorconfig: Default::default(),
            virtual_space: false,
            results: vec![],
        }
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        Self::load_as(path, None)
    }

    pub fn load_as(path: &Path, encoding: Option<Encoding>) -> Result<Self, String> {
        let name = title_of(path);
        let size = std::fs::metadata(path).map_err(|e| format!("Cannot open {name}: {e}"))?.len();
        if size > HUGE {
            return Err(format!("{name} is larger than 256 MB and was not opened."));
        }
        let bytes = std::fs::read(path).map_err(|e| format!("Cannot open {name}: {e}"))?;
        Self::from_bytes(path, &bytes, encoding, false).ok_or_else(|| format!("{name} looks like a binary file and was not opened."))
    }

    pub fn load_again(&self, path: &Path) -> Result<Self, String> {
        let fresh = Self::load(path)?;
        let unsure = fresh.note.is_some() || (self.encoding == Encoding::Latin1 && fresh.rope.len_bytes() == fresh.rope.len_chars());
        if unsure && fresh.encoding != self.encoding { Self::load_as(path, Some(self.encoding)) } else { Ok(fresh) }
    }

    pub fn from_bytes(path: &Path, bytes: &[u8], encoding: Option<Encoding>, force: bool) -> Option<Self> {
        let name = title_of(path);
        let editorconfig = crate::editorconfig::lookup(path);
        let detected = Encoding::detect(bytes);
        let encoding = encoding.or(editorconfig.charset.filter(|_| detected == Encoding::Utf8)).unwrap_or(detected);
        let (mut text, lossy) = encoding.decode(bytes);
        if !force && looks_binary(bytes, &text, lossy, encoding) {
            return None;
        }
        let pairs = text.matches("\r\n").count();
        let crlf = pairs * 2 > text.matches('\n').count();
        if pairs > 0 {
            text = text.replace("\r\n", "\n");
        }
        let mut doc = Self::from_text(&text, name);
        doc.path = Some(path.to_path_buf());
        doc.crlf = editorconfig.crlf.unwrap_or(crlf);
        doc.encoding = if encoding == Encoding::Utf8Bom && editorconfig.charset == Some(Encoding::Utf8) { Encoding::Utf8 } else { encoding };
        doc.disk = disk_time(path);
        doc.disk_hash = Some(fingerprint(bytes));
        doc.indent = editorconfig.indent(doc.detect_indent());
        doc.editorconfig = editorconfig;
        if lossy {
            doc.note = Some(format!("This file is not valid {}; invalid bytes were replaced.", encoding.label()));
        }
        Some(doc)
    }

    pub fn disk_changed(&mut self) -> bool {
        let Some(path) = self.path.as_deref() else { return false };
        let Some(stamp) = disk_time(path) else { return false };
        if self.disk.is_none() || self.disk == Some(stamp) { return false; }
        if let Some((len, hash)) = self.disk_hash
            && std::fs::metadata(path).is_ok_and(|m| m.len() == len as u64)
            && std::fs::read(path).is_ok_and(|bytes| fingerprint(&bytes) == (len, hash))
        {
            self.disk = Some(stamp);
            return false;
        }
        true
    }

    pub fn save(&mut self) -> Result<Vec<u8>, String> {
        let Some(path) = self.path.clone() else { return Err("No file name.".into()) };
        let mut text = self.rope.to_string();
        if self.crlf {
            text = text.replace('\n', "\r\n");
        }
        if self.encoding == Encoding::Latin1
            && let Some(c) = text.chars().find(|c| *c as u32 > 0xFF)
        {
            return Err(format!("Cannot save {}: {} cannot hold \"{c}\". Pick UTF-8 in the status bar and save again.", title_of(&path), self.encoding.label()));
        }
        let bytes = self.encoding.encode(&text);
        crate::wsl::write_file(&path, &bytes).map_err(|e| format!("Cannot save {}: {e}", title_of(&path)))?;
        self.saved = self.version;
        self.disk = disk_time(&path);
        self.disk_hash = Some(fingerprint(&bytes));
        self.title = title_of(&path);
        Ok(bytes)
    }

    pub fn is_dirty(&self) -> bool {
        self.version != self.saved
    }

    pub fn mark_clean(&mut self) {
        self.saved = self.version;
    }

    pub fn mark_dirty(&mut self) {
        self.saved = 0;
    }

    pub fn len(&self) -> usize {
        self.rope.len_chars()
    }

    pub fn lines(&self) -> usize {
        self.rope.len_lines()
    }

    pub fn line_of(&self, pos: usize) -> usize {
        self.rope.char_to_line(pos.min(self.len()))
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.rope.line_to_char(line.min(self.lines()))
    }

    pub fn line_len(&self, line: usize) -> usize {
        if line >= self.lines() {
            return 0;
        }
        let slice = self.rope.line(line);
        let len = slice.len_chars();
        if len > 0 && slice.char(len - 1) == '\n' { len - 1 } else { len }
    }

    pub fn line_end(&self, line: usize) -> usize {
        self.line_start(line) + self.line_len(line)
    }

    pub fn line_text(&self, line: usize) -> String {
        if line >= self.lines() {
            return String::new();
        }
        let mut text: String = self.rope.line(line).into();
        if text.ends_with('\n') {
            text.pop();
        }
        text
    }

    pub fn detect_indent(&self) -> Option<(bool, usize)> {
        let (mut tabs, mut spaced, mut last, mut steps) = (0, 0, 0, [0usize; 9]);
        for line in self.rope.lines().take(2000) {
            let lead = line.chars().take_while(|c| *c == ' ').count();
            match line.get_char(lead) {
                None | Some('\n' | '\r') => continue,
                Some('\t') => {
                    tabs += usize::from(lead == 0);
                    continue;
                }
                _ => spaced += usize::from(lead > 1),
            }
            if let Some(count) = steps.get_mut(lead.abs_diff(last)) {
                *count += 1;
            }
            last = lead;
        }
        match (2..9).max_by_key(|width| steps[*width]).filter(|width| steps[*width] > 0) {
            _ if tabs > spaced => Some((false, 0)),
            Some(width) => Some((true, width)),
            None => None,
        }
    }

    pub fn convert_indent(&mut self, sels: &mut Vec<Sel>, spaces: bool, size: usize) -> bool {
        let size = size.max(1);
        let mut edits: EditList = vec![];
        for line in 0..self.lines() {
            let lead: String = self.rope.line(line).chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            let width = lead.chars().fold(0, |width, c| if c == '\t' { (width / size + 1) * size } else { width + 1 });
            let fresh = if spaces { " ".repeat(width) } else { "\t".repeat(width / size) + &" ".repeat(width % size) };
            if fresh != lead {
                let start = self.line_start(line);
                edits.push((start, start + lead.chars().count(), fresh));
            }
        }
        self.indent = Some((spaces, size));
        self.apply(sels, edits, Kind::Other, After::Map)
    }

    pub fn indent_of(&self, line: usize) -> usize {
        if line >= self.lines() {
            return 0;
        }
        self.rope.line(line).chars().take_while(|c| *c == ' ' || *c == '\t').count()
    }

    fn touch(&mut self, line: usize) {
        self.dirty_from = Some(self.dirty_from.map_or(line, |l| l.min(line)));
    }

    pub fn clamp(&self, sels: &mut Vec<Sel>) {
        let len = self.len();
        if sels.is_empty() {
            sels.push(Sel::caret(0));
        }
        for s in sels.iter_mut() {
            s.anchor = s.anchor.min(len);
            s.head = s.head.min(len);
        }
    }

    pub fn apply(&mut self, sels: &mut Vec<Sel>, mut edits: EditList, kind: Kind, after: After) -> bool {
        let still: Vec<usize> = edits.extract_if(.., |(s, e, t)| s == e && t.is_empty()).map(|e| e.0).collect();
        if edits.is_empty() || self.read_only {
            return false;
        }
        for (start, end, _) in &mut edits {
            if start > end {
                std::mem::swap(start, end);
            }
        }
        edits.sort_by_key(|e| (e.0, e.1));
        let mut merged: EditList = Vec::with_capacity(edits.len());
        for edit in edits {
            if let Some(last) = merged.last_mut()
                && edit.0 < last.1
            {
                last.1 = last.1.max(edit.1);
                last.2.push_str(&edit.2);
                continue;
            }
            merged.push(edit);
        }
        let before = sels.clone();
        let first_line = self.line_of(merged[0].0);
        let mut delta = 0isize;
        let mut changes = Vec::with_capacity(merged.len());
        let mut ends = Vec::with_capacity(merged.len());
        let count = self.lines();
        let mut was: Option<OldLines> = Some(vec![]);
        for (start, end, text) in &merged {
            let at = (*start as isize + delta) as usize;
            let until = at + (end - start);
            let line = self.line_of(at);
            was = was.filter(|w| w.len() < MOST_LINES && self.line_of(until) == line && !text.contains(['\r', '\n']) && self.rope.line(line).len_bytes() < LONG_LINE);
            if let Some(was) = &mut was
                && was.last().is_none_or(|w| w.0 != line)
            {
                was.push((line, self.rope.line(line).to_string()));
            }
            let removed = self.rope.slice(at..until).to_string();
            if until > at {
                self.rope.remove(at..until);
            }
            if !text.is_empty() {
                self.rope.insert(at, text);
            }
            let inserted = text.chars().count();
            ends.push(at + inserted);
            delta += inserted as isize - (end - start) as isize;
            was = was.filter(|_| self.lines() == count);
            changes.push(Change { pos: at, removed, inserted: text.clone() });
        }
        *sels = match after {
            After::Carets => ends.into_iter().chain(still.iter().map(|at| map_pos(&merged, *at))).map(Sel::caret).collect(),
            After::Map => before.iter().map(|s| Sel::new(map_pos(&merged, s.anchor), map_pos(&merged, s.head))).collect(),
        };
        merge_sels(sels);
        self.touch(first_line);
        let from = self.version;
        self.record(changes, before, sels.clone(), kind);
        self.edited = sels.first().map(|s| (self.version, s.head));
        self.moves.retain(|m| m.0 != from);
        if self.moves.len() >= 8 {
            self.moves.remove(0);
        }
        self.moves.push((from, self.version, merged, was));
        true
    }

    pub fn edits_since(&self, since: u64) -> Option<&[(usize, usize, String)]> {
        self.moves.iter().find(|m| (m.0, m.1) == (since, self.version)).map(|m| m.2.as_slice())
    }

    pub fn touched(&self, since: u64) -> Option<Vec<(usize, &str)>> {
        let (mut version, mut lines) = (since, Vec::<(usize, &str)>::new());
        for (from, to, _, was) in &self.moves {
            if *from == version {
                for (line, text) in was.as_ref()? {
                    if lines.iter().all(|l| l.0 != *line) {
                        lines.push((*line, text));
                    }
                }
                version = *to;
            }
        }
        (version == self.version).then_some(lines)
    }

    pub fn unchanged<T: PartialEq>(&self, since: u64, of: impl Fn(&str) -> T) -> bool {
        self.touched(since).is_some_and(|lines| lines.iter().all(|(line, was)| of(was) == of(&Cow::from(self.rope.line(*line)))))
    }

    pub fn widest(&self, since: u64, widest: usize) -> usize {
        let len = |line: RopeSlice| line.len_chars() - usize::from(line.len_chars() > 0 && line.char(line.len_chars() - 1) == '\n');
        let known = self.touched(since).and_then(|lines| {
            lines.iter().try_fold(widest, |most, (line, was)| {
                let now = len(self.rope.line(*line));
                (now >= widest || was.trim_end_matches('\n').chars().count() < widest).then_some(most.max(now))
            })
        });
        known.unwrap_or_else(|| self.rope.lines().map(len).max().unwrap_or(0))
    }

    pub fn nest(&self, since: u64, depths: &mut Vec<u32>) {
        let after = |line: RopeSlice, depth: u32| {
            line.chunks().flat_map(str::bytes).fold(depth, |depth, c| match c {
                b'(' | b'[' | b'{' => depth + 1,
                b')' | b']' | b'}' => depth.saturating_sub(1),
                _ => depth,
            })
        };
        let Some(lines) = self.touched(since).filter(|_| depths.len() == self.lines()) else {
            let mut depth = 0;
            let before = |line| {
                let next = after(line, depth);
                std::mem::replace(&mut depth, next)
            };
            *depths = self.rope.lines().map(before).collect();
            return;
        };
        let lines = lines.iter().map(|l| l.0);
        let Some((first, last)) = lines.clone().min().zip(lines.max()) else { return };
        let mut depth = depths[first];
        for (line, text) in (first..).zip(self.rope.lines_at(first)) {
            if line > last && depths[line] == depth {
                break;
            }
            depths[line] = depth;
            depth = after(text, depth);
        }
    }

    pub fn scopes(&self, from: usize) -> Vec<usize> {
        let blank = |l: usize| self.indent_of(l) >= self.line_len(l);
        let mut indent = (from..self.lines().min(from + 40)).find(|l| !blank(*l)).map_or(0, |l| self.indent_of(l));
        let (mut chain, mut lines) = (vec![], self.rope.lines_at(from.min(self.lines())));
        for line in (0..from).rev().take(5000) {
            if indent == 0 {
                break;
            }
            let Some(text) = lines.prev() else { break };
            let lead = text.chars().take(indent).position(|c| c != ' ' && c != '\t');
            if let Some(at) = lead.filter(|at| text.char(*at) != '\n') {
                indent = at;
                chain.push(line);
            }
        }
        chain.reverse();
        chain.truncate(5);
        chain
    }

    pub fn mapped(&self, version: u64, pos: usize) -> Option<usize> {
        self.mapped_unless(version, pos, |_| false)
    }

    pub fn mapped_unless(&self, mut version: u64, mut pos: usize, stays: impl Fn(&str) -> bool) -> Option<usize> {
        for (from, to, edits, _) in &self.moves {
            if *from == version {
                if edits.iter().any(|e| e.0 < pos && pos < e.1) {
                    return None;
                }
                let stay = edits.iter().any(|e| (e.0, e.1) == (pos, pos) && stays(&e.2));
                let before = if stay { edits.partition_point(|e| e.0 < pos) } else { edits.len() };
                (pos, version) = (map_pos(&edits[..before], pos), *to);
            }
        }
        (version == self.version).then_some(pos)
    }

    fn record(&mut self, changes: Vec<Change>, before: Vec<Sel>, after: Vec<Sel>, kind: Kind) {
        let from = self.version;
        self.version = next_version();
        let last = &mut self.nodes[self.cur];
        if kind != Kind::Other && self.cur != 0 && last.next.is_none() && last.t.kind == kind && last.t.to == from && same(&last.t.after, &before) {
            last.t.changes.extend(changes);
            last.t.after = after;
            last.t.to = self.version;
            return;
        }
        let t = Transaction { changes, before, after, kind, from, to: self.version };
        self.nodes.push(Node { t, parent: self.cur, next: None, time: unix_now() });
        self.nodes[self.cur].next = Some(self.nodes.len() - 1);
        self.cur = self.nodes.len() - 1;
    }

    pub(super) fn set_results(&mut self, found: Arc<Vec<Found>>) {
        self.results.push((self.cur, found));
    }

    pub(super) fn has_results(&self) -> bool {
        !self.results.is_empty()
    }

    pub(super) fn results(&self) -> Option<&Arc<Vec<Found>>> {
        let mut at = self.cur;
        loop {
            if let Some((_, found)) = self.results.iter().rev().find(|r| r.0 == at) {
                return Some(found);
            }
            if at == 0 {
                return None;
            }
            at = self.nodes[at].parent;
        }
    }

    pub fn undo_mark(&self) -> (usize, usize) {
        (self.cur, self.nodes.len())
    }

    pub fn squash(&mut self, (base, len): (usize, usize)) {
        if self.cur != base && self.cur != 0 {
            self.nodes[self.cur].t.kind = Kind::Other;
        }
        let chain = self.cur + 1 == self.nodes.len() && self.nodes.len() > len + 1 && self.nodes[len].parent == base && (len + 1..self.nodes.len()).all(|i| self.nodes[i].parent == i - 1);
        if !chain {
            return;
        }
        for node in self.nodes.drain(len + 1..).collect::<Vec<_>>() {
            let first = &mut self.nodes[len].t;
            first.changes.extend(node.t.changes);
            (first.after, first.to) = (node.t.after, node.t.to);
        }
        (self.nodes[len].next, self.cur) = (None, len);
    }

    pub fn fix_after(&mut self, sels: &[Sel]) {
        if self.cur != 0 {
            self.nodes[self.cur].t.after = sels.to_vec();
        }
    }

    pub fn undo(&mut self, sels: &mut Vec<Sel>) -> bool {
        if self.cur == 0 {
            return false;
        }
        let (i, node) = (self.cur, &self.nodes[self.cur]);
        let line = replay(&mut self.rope, &node.t.changes, false);
        *sels = node.t.before.clone();
        self.version = node.t.from;
        self.cur = node.parent;
        self.nodes[self.cur].next = Some(i);
        self.touch(line);
        true
    }

    pub fn redo(&mut self, sels: &mut Vec<Sel>) -> bool {
        let Some(i) = self.nodes[self.cur].next else { return false };
        let node = &self.nodes[i];
        let line = replay(&mut self.rope, &node.t.changes, true);
        *sels = node.t.after.clone();
        self.version = node.t.to;
        self.cur = i;
        self.touch(line);
        true
    }

    pub fn undo_goto(&mut self, target: usize, sels: &mut Vec<Sel>) -> bool {
        if target >= self.nodes.len() || target == self.cur {
            return false;
        }
        let mut path = vec![target];
        while let Some(&n) = path.last().filter(|n| **n != 0) {
            path.push(self.nodes[n].parent);
        }
        while !path.contains(&self.cur) {
            self.undo(sels);
        }
        let fork = path.iter().position(|n| *n == self.cur).unwrap_or(0);
        for &n in path[..fork].iter().rev() {
            self.nodes[self.cur].next = Some(n);
            self.redo(sels);
        }
        true
    }

    pub fn undo_states(&self) -> Vec<UndoState> {
        let mut kids = vec![vec![]; self.nodes.len()];
        for (i, n) in self.nodes.iter().enumerate().skip(1) {
            kids[n.parent].push(i);
        }
        let mut out = vec![];
        let mut stack = vec![(0, 0)];
        while let Some((i, depth)) = stack.pop() {
            let label = match self.nodes[i].t.changes.first() {
                None => "Original".to_owned(),
                Some(c) => {
                    let more = if self.nodes[i].t.changes.len() > 1 { format!(" (+{} more)", self.nodes[i].t.changes.len() - 1) } else { String::new() };
                    let snip = |s: &str| s.chars().take(40).collect::<String>().replace('\n', "\u{21b5}").replace('\t', " ");
                    match (c.removed.is_empty(), c.inserted.is_empty()) {
                        (true, _) => format!("Typed \"{}\"{more}", snip(&c.inserted)),
                        (false, true) => format!("Deleted \"{}\"{more}", snip(&c.removed)),
                        _ => format!("Replaced \"{}\" with \"{}\"{more}", snip(&c.removed), snip(&c.inserted)),
                    }
                }
            };
            out.push(UndoState { id: i, depth, current: i == self.cur, time: self.nodes[i].time, label });
            let branch = usize::from(kids[i].len() > 1);
            stack.extend(kids[i].iter().map(|k| (*k, depth + branch)));
        }
        out
    }

    pub fn undo_file(path: &Path) -> PathBuf {
        undo_dir().join(format!("{:016x}.json", fnv(path.to_string_lossy().to_lowercase().bytes())))
    }

    pub fn write_undo(&self) {
        let Some(path) = &self.path else { return };
        if self.nodes.len() < 2 || self.is_dirty() {
            return;
        }
        let text = self.undo_json();
        // shortcut: histories over 16 MB are not kept, upgrade to trimming the oldest branches if users hit it
        if text.len() < 16 << 20 && std::fs::create_dir_all(undo_dir()).is_ok() {
            let _ = std::fs::write(Self::undo_file(path), text);
        }
    }

    fn undo_json(&self) -> String {
        serde_json::json!({"hash": fnv(self.rope.bytes()), "version": self.version, "cur": self.cur, "nodes": &self.nodes}).to_string()
    }

    pub fn read_undo(&mut self) -> bool {
        let Some(path) = &self.path else { return false };
        std::fs::read_to_string(Self::undo_file(path)).is_ok_and(|text| self.restore_undo(&text))
    }

    fn restore_undo(&mut self, text: &str) -> bool {
        let Ok(mut file) = serde_json::from_str::<Undofile>(text) else { return false };
        if file.hash != fnv(self.rope.bytes()) || file.cur >= file.nodes.len() || file.nodes.iter().any(|n| n.parent >= file.nodes.len()) || self.nodes.len() > 1 {
            return false;
        }
        let mut fresh = std::collections::HashMap::from([(file.version, self.version)]);
        let mut map = |v: u64| *fresh.entry(v).or_insert_with(next_version);
        for n in file.nodes.iter_mut().skip(1) {
            (n.t.from, n.t.to) = (map(n.t.from), map(n.t.to));
        }
        (self.nodes, self.cur) = (file.nodes, file.cur);
        true
    }

    pub fn insert_text(&mut self, sels: &mut Vec<Sel>, text: &str) -> bool {
        let lines: Vec<&str> = text.split('\n').collect();
        let distribute = sels.len() > 1 && lines.len() == sels.len();
        let edits = sels
            .iter()
            .enumerate()
            .map(|(i, s)| (s.start(), s.end(), if distribute { lines[i].to_owned() } else { text.to_owned() }))
            .collect();
        let typed = text.chars().count() == 1 && text != "\n";
        self.apply(sels, edits, if typed { Kind::Type } else { Kind::Other }, After::Carets)
    }

    pub fn type_char(&mut self, sels: &mut Vec<Sel>, c: char, pairs: bool, surround: bool) -> bool {
        let at = |pos: usize| self.rope.get_char(pos);
        // shortcut: any matching closer is typed over, upgrade to tracking the inserted ones if that swallows wanted input
        if pairs && PAIRS.iter().any(|p| p.1 == c) && sels.iter().all(|s| s.is_empty() && at(s.head) == Some(c)) {
            sels.iter_mut().for_each(|s| *s = Sel::caret(s.head + 1));
            return true;
        }
        let Some(close) = PAIRS.iter().find(|p| p.0 == c).map(|p| p.1) else { return self.insert_text(sels, &c.to_string()) };
        let selected = sels.iter().all(|s| !s.is_empty());
        if (selected && !surround) || (!selected && !pairs) {
            return self.insert_text(sels, &c.to_string());
        }
        if selected {
            let edits = sels.iter().flat_map(|s| [(s.start(), s.start(), c.to_string()), (s.end(), s.end(), close.to_string())]).collect();
            let changed = self.apply(sels, edits, Kind::Other, After::Map);
            for s in sels.iter_mut().filter(|_| changed) {
                match s.head > s.anchor {
                    true => s.head -= 1,
                    false => s.anchor -= 1,
                }
            }
            self.fix_after(sels);
            return changed;
        }
        let mut back = vec![];
        let edits: EditList = sels
            .iter()
            .map(|s| {
                let (prev, next) = (s.start().checked_sub(1).and_then(at), at(s.end()));
                let room = next.is_none_or(|n| n.is_whitespace() || ")]},;".contains(n));
                let pair = s.is_empty() && room && !(c == close && prev.is_some_and(|p| is_word(p) || p == c));
                back.push(pair as usize);
                (s.start(), s.end(), if pair { format!("{c}{close}") } else { c.to_string() })
            })
            .collect();
        let changed = self.apply(sels, edits, Kind::Type, After::Carets);
        if changed && sels.len() == back.len() {
            for (s, b) in sels.iter_mut().zip(&back) {
                *s = Sel::caret(s.head - b);
            }
            self.fix_after(sels);
        }
        changed
    }

    pub fn newline(&mut self, sels: &mut Vec<Sel>, unit: &str, auto: &str) -> bool {
        let (keep, smart) = (auto != "none", !matches!(auto, "none" | "keep"));
        let mut back = vec![];
        let edits: EditList = sels
            .iter()
            .map(|s| {
                let (start, end) = (s.start(), s.end());
                let line = self.line_of(start);
                let column = start - self.line_start(line);
                let indent: String = self.rope.line(line).chars().take(column * keep as usize).skip(super::search_edits::lead(self, line)).take_while(|c| *c == ' ' || *c == '\t').collect();
                let prev = (start > 0).then(|| self.rope.char(start - 1));
                let next = (end < self.len()).then(|| self.rope.char(end));
                let opens = smart && matches!(prev, Some('{' | '(' | '[' | ':'));
                let closes = smart && matches!((prev, next), (Some('{'), Some('}')) | (Some('('), Some(')')) | (Some('['), Some(']')));
                let mut text = format!("\n{indent}");
                if opens {
                    text.push_str(unit);
                }
                if closes {
                    text.push_str(&format!("\n{indent}"));
                    back.push(1 + indent.chars().count());
                } else {
                    back.push(0);
                }
                (start, end, text)
            })
            .collect();
        let changed = self.apply(sels, edits, Kind::Other, After::Carets);
        if changed && sels.len() == back.len() {
            for (s, b) in sels.iter_mut().zip(&back) {
                *s = Sel::caret(s.head - b);
            }
            self.fix_after(sels);
        }
        changed
    }

    pub fn backspace(&mut self, sels: &mut Vec<Sel>, word: bool, pairs: bool) -> bool {
        let edits = sels
            .iter()
            .map(|s| {
                if !s.is_empty() {
                    (s.start(), s.end(), String::new())
                } else if word {
                    (self.word_left(s.head), s.head, String::new())
                } else {
                    let (before, after) = (s.head.checked_sub(1).and_then(|at| self.rope.get_char(at)), self.rope.get_char(s.head));
                    let pair = pairs && PAIRS.iter().any(|p| Some(p.0) == before && Some(p.1) == after);
                    (s.head.saturating_sub(1), s.head + pair as usize, String::new())
                }
            })
            .collect();
        self.apply(sels, edits, Kind::Delete, After::Carets)
    }

    pub fn delete(&mut self, sels: &mut Vec<Sel>, word: bool) -> bool {
        let len = self.len();
        let edits = sels
            .iter()
            .map(|s| {
                if !s.is_empty() {
                    (s.start(), s.end(), String::new())
                } else if word {
                    (s.head, self.word_right(s.head), String::new())
                } else {
                    (s.head, (s.head + 1).min(len), String::new())
                }
            })
            .collect();
        self.apply(sels, edits, Kind::Delete, After::Carets)
    }

    fn touched_lines(&self, sels: &[Sel]) -> Vec<usize> {
        let mut lines = vec![];
        for s in sels {
            let first = self.line_of(s.start());
            let mut last = self.line_of(s.end());
            if last > first && s.end() == self.line_start(last) {
                last -= 1;
            }
            lines.extend(first..=last);
        }
        lines.sort_unstable();
        lines.dedup();
        lines
    }

    fn blocks(&self, sels: &[Sel]) -> Vec<(usize, usize)> {
        let mut out: Vec<(usize, usize)> = vec![];
        for line in self.touched_lines(sels) {
            match out.last_mut() {
                Some(last) if last.1 + 1 == line => last.1 = line,
                _ => out.push((line, line)),
            }
        }
        out
    }

    pub fn move_lines(&mut self, sels: &mut Vec<Sel>, down: bool) -> bool {
        let mut edits: EditList = vec![];
        let mut moved = sels.clone();
        for (a, b) in self.blocks(sels) {
            let (first, last) = if down { (a, b + 1) } else { (a.saturating_sub(1), b) };
            if (!down && a == 0) || last >= self.lines() {
                continue;
            }
            let mut lines: Vec<String> = (first..=last).map(|l| self.line_text(l)).collect();
            let other = if down { lines.pop() } else { Some(lines.remove(0)) }.unwrap_or_default();
            let shift = (other.chars().count() as isize + 1) * if down { 1 } else { -1 };
            lines.insert(if down { 0 } else { lines.len() }, other);
            edits.push((self.line_start(first), self.line_end(last), lines.join("\n")));
            let (from, to) = (self.line_start(a), self.line_end(b));
            for s in moved.iter_mut().filter(|s| s.start() >= from && s.start() <= to) {
                (s.anchor, s.head) = ((s.anchor as isize + shift) as usize, (s.head as isize + shift) as usize);
            }
        }
        let changed = self.apply(sels, edits, Kind::Other, After::Map);
        if changed {
            *sels = moved;
            self.fix_after(sels);
        }
        changed
    }

    pub fn copy_lines(&mut self, sels: &mut Vec<Sel>, down: bool) -> bool {
        let blocks = self.blocks(sels);
        let texts: Vec<String> = blocks.iter().map(|(a, b)| self.text_of(self.line_start(*a), self.line_end(*b)) + "\n").collect();
        let own: Vec<usize> = sels
            .iter()
            .map(|s| {
                let line = self.line_of(s.start());
                blocks.iter().position(|b| b.0 <= line && line <= b.1).map_or(0, |at| texts[at].chars().count())
            })
            .collect();
        let edits = blocks.iter().zip(texts).map(|(block, text)| (self.line_start(block.0), self.line_start(block.0), text)).collect();
        let changed = self.apply(sels, edits, Kind::Other, After::Map);
        if changed && !down && sels.len() == own.len() {
            for (s, back) in sels.iter_mut().zip(own) {
                (s.anchor, s.head) = (s.anchor - back, s.head - back);
            }
            self.fix_after(sels);
        }
        changed
    }

    pub fn delete_lines(&mut self, sels: &mut Vec<Sel>) -> bool {
        let edits = self
            .blocks(sels)
            .into_iter()
            .map(|(a, b)| match b + 1 < self.lines() {
                true => (self.line_start(a), self.line_start(b + 1), String::new()),
                false => (self.line_end(a.saturating_sub(1)).min(self.line_start(a)), self.len(), String::new()),
            })
            .collect();
        self.apply(sels, edits, Kind::Other, After::Carets)
    }

    pub fn join_lines(&mut self, sels: &mut Vec<Sel>) -> bool {
        let mut edits: EditList = vec![];
        for (a, b) in self.blocks(sels) {
            let mut empty = true;
            for line in (a..b.max(a + 1)).filter(|line| line + 1 < self.lines()) {
                let from = self.line_start(line) + self.line_text(line).trim_end().chars().count();
                let to = self.line_start(line + 1) + self.indent_of(line + 1);
                empty &= from == self.line_start(line);
                let bare = empty || to == self.line_end(line + 1);
                edits.push((from, to, if bare { String::new() } else { " ".to_owned() }));
            }
        }
        self.apply(sels, edits, Kind::Other, After::Map)
    }

    pub fn insert_line(&mut self, sels: &mut Vec<Sel>, above: bool) -> bool {
        let mut lines: Vec<usize> = sels.iter().map(|s| self.line_of(s.head)).collect();
        lines.dedup();
        let edits: EditList = lines
            .into_iter()
            .map(|line| {
                let indent: String = self.rope.line(line).chars().skip(super::search_edits::lead(self, line)).take_while(|c| *c == ' ' || *c == '\t').collect();
                match above {
                    true => (self.line_start(line), self.line_start(line), format!("{indent}\n")),
                    false => (self.line_end(line), self.line_end(line), format!("\n{indent}")),
                }
            })
            .collect();
        let changed = self.apply(sels, edits, Kind::Other, After::Carets);
        if changed && above {
            sels.iter_mut().for_each(|s| *s = Sel::caret(s.head - 1));
            self.fix_after(sels);
        }
        changed
    }

    pub fn sort_lines(&mut self, sels: &mut Vec<Sel>, descending: bool) -> bool {
        self.rewrite_lines(sels, |lines| {
            lines.sort_by_cached_key(|l| (l.to_lowercase(), std::cmp::Reverse(l.clone())));
            if descending {
                lines.reverse();
            }
        })
    }

    pub fn delete_duplicate_lines(&mut self, sels: &mut Vec<Sel>) -> bool {
        let mut seen = std::collections::HashSet::new();
        self.rewrite_lines(sels, |lines| lines.retain(|l| seen.insert(l.clone())))
    }

    pub fn reverse_lines(&mut self, sels: &mut Vec<Sel>) -> bool {
        self.rewrite_lines(sels, |lines| lines.reverse())
    }

    fn rewrite_lines(&mut self, sels: &mut Vec<Sel>, mut rewrite: impl FnMut(&mut Vec<String>)) -> bool {
        let whole = sels.len() == 1 && self.line_of(sels[0].start()) == self.line_of(sels[0].end());
        let ranges = if whole { vec![Sel::new(0, self.len())] } else { sels.clone() };
        let mut spans: Vec<(usize, usize)> = ranges
            .iter()
            .map(|s| {
                let (first, last) = (self.line_of(s.start()), self.line_of(s.end()));
                (first, if last > first && s.end() == self.line_start(last) { last - 1 } else { last })
            })
            .collect();
        spans.sort_unstable();
        spans.dedup_by(|next, prev| {
            let overlap = next.0 <= prev.1;
            if overlap {
                prev.1 = prev.1.max(next.1);
            }
            overlap
        });
        let edits: EditList = spans
            .into_iter()
            .filter(|(a, b)| a < b)
            .filter_map(|(a, b)| {
                let mut lines: Vec<String> = (a..=b).map(|l| self.line_text(l)).collect();
                let old = lines.join("\n");
                rewrite(&mut lines);
                let new = lines.join("\n");
                (new != old).then(|| (self.line_start(a), self.line_end(b), new))
            })
            .collect();
        let before = sels.clone();
        let changed = self.apply(sels, edits.clone(), Kind::Other, After::Map);
        if changed {
            let len = self.len();
            *sels = before
                .iter()
                .map(|s| match edits.iter().find(|e| !whole && e.0 <= s.start() && s.start() <= e.1) {
                    Some(e) => {
                        let start = map_pos(&edits, e.0);
                        Sel::new(start, start + e.2.chars().count())
                    }
                    None if whole => Sel::new(s.anchor.min(len), s.head.min(len)),
                    None => Sel::new(map_pos(&edits, s.anchor), map_pos(&edits, s.head)),
                })
                .collect();
            merge_sels(sels);
            self.fix_after(sels);
        }
        changed
    }

    pub fn transform_case(&mut self, sels: &mut Vec<Sel>, case: impl Fn(&str) -> String) -> bool {
        let mut edits: EditList = sels
            .iter()
            .filter_map(|s| {
                let (a, b) = if s.is_empty() { self.word_at(s.head) } else { (s.start(), s.end()) };
                (!s.is_empty() || self.rope.get_char(a).is_some_and(is_word)).then_some((a, b))
            })
            .filter_map(|(a, b)| {
                let old = self.text_of(a, b);
                let new = case(&old);
                (new != old).then_some((a, b, new))
            })
            .collect();
        edits.sort_by_key(|e| (e.0, e.1));
        edits.dedup_by(|next, prev| next.0 < prev.1);
        let before = sels.clone();
        let changed = self.apply(sels, edits.clone(), Kind::Other, After::Map);
        if changed {
            *sels = before
                .iter()
                .map(|s| match edits.iter().find(|e| s.is_empty() && e.0 <= s.head && s.head <= e.1) {
                    Some(e) => Sel::caret(map_pos(&edits, e.0) + (s.head - e.0).min(e.2.chars().count())),
                    None => Sel::new(map_pos(&edits, s.anchor), map_pos(&edits, s.head)),
                })
                .collect();
            merge_sels(sels);
            self.fix_after(sels);
        }
        changed
    }

    pub fn indent(&mut self, sels: &mut Vec<Sel>, unit: &str) -> bool {
        let edits = self
            .touched_lines(sels)
            .into_iter()
            .filter(|l| self.line_len(*l) > 0)
            .map(|l| (self.line_start(l), self.line_start(l), unit.to_owned()))
            .collect();
        self.apply(sels, edits, Kind::Other, After::Map)
    }

    pub fn outdent(&mut self, sels: &mut Vec<Sel>, tab_size: usize) -> bool {
        let edits = self
            .touched_lines(sels)
            .into_iter()
            .map(|l| {
                let start = self.line_start(l);
                let mut chars = self.rope.line(l).chars();
                let count = match chars.next() {
                    Some('\t') => 1,
                    Some(' ') => 1 + chars.take(tab_size.saturating_sub(1)).take_while(|c| *c == ' ').count(),
                    _ => 0,
                };
                (start, start + count, String::new())
            })
            .collect();
        self.apply(sels, edits, Kind::Other, After::Map)
    }

    pub fn tab(&mut self, sels: &mut Vec<Sel>, tab_size: usize, spaces: bool) -> bool {
        let unit = if spaces { " ".repeat(tab_size) } else { "\t".to_owned() };
        if sels.iter().any(|s| self.line_of(s.start()) != self.line_of(s.end())) {
            return self.indent(sels, &unit);
        }
        let edits = sels
            .iter()
            .map(|s| {
                let column = s.start() - self.line_start(self.line_of(s.start()));
                let text = if spaces { " ".repeat(tab_size - column % tab_size.max(1)) } else { "\t".to_owned() };
                (s.start(), s.end(), text)
            })
            .collect();
        self.apply(sels, edits, Kind::Other, After::Carets)
    }

    pub fn toggle_comment(&mut self, sels: &mut Vec<Sel>, open: &str, close: Option<&str>) -> bool {
        let lines: Vec<usize> = self.touched_lines(sels).into_iter().filter(|l| self.indent_of(*l) < self.line_len(*l)).collect();
        if lines.is_empty() {
            return false;
        }
        let commented = lines.iter().all(|l| self.line_text(*l).trim_start().starts_with(open));
        let min_indent = lines.iter().map(|l| self.indent_of(*l)).min().unwrap_or(0);
        let mut edits: EditList = vec![];
        for line in lines {
            let start = self.line_start(line);
            let text = self.line_text(line);
            if commented {
                let at = start + self.indent_of(line);
                let rest = text.trim_start()[open.len()..].chars().next();
                let extra = usize::from(rest == Some(' '));
                edits.push((at, at + open.chars().count() + extra, String::new()));
                if let Some(close) = close
                    && let Some(body) = text.trim_end().strip_suffix(close)
                {
                    let body_len = body.trim_end().chars().count();
                    edits.push((start + body_len, start + text.trim_end().chars().count(), String::new()));
                }
            } else {
                edits.push((start + min_indent, start + min_indent, format!("{open} ")));
                if let Some(close) = close {
                    let end = start + text.chars().count();
                    edits.push((end, end, format!(" {close}")));
                }
            }
        }
        self.apply(sels, edits, Kind::Other, After::Map)
    }

    pub fn toggle_block_comment(&mut self, sels: &mut Vec<Sel>, open: &str, close: &str) -> bool {
        let (o, c) = (open.chars().count(), close.chars().count());
        let mut edits: EditList = vec![];
        let mut widen = vec![];
        for s in sels.iter() {
            let (mut from, mut to) = (s.start(), s.end());
            if s.is_empty() {
                let line = self.line_of(from);
                (from, to) = (self.line_start(line) + self.indent_of(line), self.line_end(line));
            }
            let text = self.text_of(from, to);
            let body = text.trim();
            let start = from + text.chars().count() - text.trim_start().chars().count();
            let end = start + body.chars().count();
            widen.push(0);
            if body.len() >= open.len() + close.len() && body.starts_with(open) && body.ends_with(close) {
                let inner = &body[open.len()..body.len() - close.len()];
                edits.push((start, start + o + usize::from(inner.starts_with(' ')), String::new()));
                edits.push((end - c - usize::from(inner.len() > 1 && inner.ends_with(' ')), end, String::new()));
            } else if from < to {
                edits.push((from, from, format!("{open} ")));
                edits.push((to, to, format!(" {close}")));
                widen.pop();
                widen.push(if s.is_empty() { 0 } else { o + 1 });
            }
        }
        let changed = self.apply(sels, edits, Kind::Other, After::Map);
        if changed && sels.len() == widen.len() {
            for (s, by) in sels.iter_mut().zip(widen) {
                match s.head > s.anchor {
                    true => s.anchor -= by,
                    false => s.head -= by,
                }
            }
            self.fix_after(sels);
        }
        changed
    }

    // shortcut: whitespace right before a caret is kept so auto save does not eat what is being typed
    pub fn tidy(&mut self, sels: &mut Vec<Sel>, trim: bool, newline: bool, final_newlines: bool) -> bool {
        let mut edits: EditList = vec![];
        for line in (0..self.lines()).filter(|_| trim) {
            let end = self.line_end(line);
            let mut before = self.rope.chars_at(end);
            let blanks = std::iter::from_fn(|| before.prev()).take_while(|c| *c == ' ' || *c == '\t').count();
            if blanks > 0 && !sels.iter().any(|s| s.head == end) {
                edits.push((end - blanks, end, String::new()));
            }
        }
        let open = newline && self.len() > 0 && self.rope.char(self.len() - 1) != '\n';
        if open {
            edits.push((self.len(), self.len(), "\n".to_owned()));
        }
        let len = self.len();
        let extra = (0..len).rev().take_while(|&i| self.rope.char(i) == '\n').count().saturating_sub(1);
        if final_newlines && extra > 0 && !sels.iter().any(|s| s.head > len - extra) {
            edits.push((len - extra, len, String::new()));
        }
        let changed = self.apply(sels, edits, Kind::Other, After::Map);
        let len = self.len();
        for s in sels.iter_mut().filter(|_| open && changed) {
            *s = Sel::new(s.anchor - usize::from(s.anchor == len), s.head - usize::from(s.head == len));
        }
        changed
    }

    pub fn word_left(&self, pos: usize) -> usize {
        let mut i = pos.min(self.len());
        while i > 0 && self.rope.char(i - 1).is_whitespace() && self.rope.char(i - 1) != '\n' {
            i -= 1;
        }
        if i == 0 {
            return 0;
        }
        let first = self.rope.char(i - 1);
        if first == '\n' {
            return if i == pos { i - 1 } else { i };
        }
        let word = is_word(first);
        while i > 0 {
            let c = self.rope.char(i - 1);
            if c.is_whitespace() || is_word(c) != word {
                break;
            }
            i -= 1;
        }
        i
    }

    pub fn word_right(&self, pos: usize) -> usize {
        let len = self.len();
        let mut i = pos.min(len);
        if i < len && self.rope.char(i) == '\n' {
            return i + 1;
        }
        while i < len && self.rope.char(i).is_whitespace() && self.rope.char(i) != '\n' {
            i += 1;
        }
        if i >= len || self.rope.char(i) == '\n' {
            return i;
        }
        let word = is_word(self.rope.char(i));
        while i < len {
            let c = self.rope.char(i);
            if c.is_whitespace() || is_word(c) != word {
                break;
            }
            i += 1;
        }
        i
    }

    fn word_part(&self, pos: usize, right: bool) -> usize {
        fn boundary(a: char, b: char, after: Option<char>) -> bool {
            let class = |c: char| match c {
                '_' | '-' => 0,
                c if c.is_alphabetic() => 1,
                c if c.is_numeric() => 2,
                c if c.is_whitespace() => 3,
                _ => 4,
            };
            a == '\n' || b == '\n' || class(a) != class(b) || (matches!(a, '_' | '-') && a != b)
                || (b.is_uppercase() && (a.is_lowercase() || (a.is_uppercase() && after.is_some_and(char::is_lowercase))))
        }
        let pos = pos.min(self.len());
        let mut chars = self.rope.chars_at(pos);
        if right {
            let Some(mut a) = chars.next() else { return pos };
            let mut ahead = chars.peekable();
            let mut at = pos + 1;
            while let Some(b) = ahead.next() {
                if boundary(a, b, ahead.peek().copied()) { break; }
                at += 1;
                a = b;
            }
            at
        } else {
            let Some(mut b) = chars.prev() else { return 0 };
            let mut after = self.rope.get_char(pos);
            let mut at = pos - 1;
            while let Some(a) = chars.prev() {
                if boundary(a, b, after) { break; }
                at -= 1;
                after = Some(b);
                b = a;
            }
            at
        }
    }

    pub fn delete_word_part(&mut self, sels: &mut Vec<Sel>, right: bool) -> bool {
        let edits = sels.iter().map(|s| {
            let to = if s.is_empty() { self.word_part(s.head, right) } else { s.anchor };
            (to.min(s.head), to.max(s.head), String::new())
        }).collect();
        self.apply(sels, edits, Kind::Other, After::Map)
    }

    pub fn word_at(&self, pos: usize) -> (usize, usize) {
        self.word_at_with(pos, is_word)
    }

    pub(super) fn word_at_with(&self, pos: usize, word: impl Fn(char) -> bool) -> (usize, usize) {
        let len = self.len();
        let (mut start, mut end) = (pos.min(len), pos.min(len));
        while start > 0 && word(self.rope.char(start - 1)) {
            start -= 1;
        }
        while end < len && word(self.rope.char(end)) {
            end += 1;
        }
        if start == end && end < len && self.rope.char(end) != '\n' {
            end += 1;
        }
        (start, end)
    }

    pub fn move_sels(&self, sels: &mut Vec<Sel>, motion: Motion, extend: bool) {
        let len = self.len();
        let last_line = self.lines().saturating_sub(1);
        for s in sels.iter_mut() {
            let line = self.line_of(s.head);
            let at_end = self.virtual_space && s.head == self.line_end(line) && (extend || s.is_empty());
            let virt = s.virt;
            match motion {
                Motion::Right if at_end => s.virt += 1,
                Motion::Left if at_end && s.virt > 0 => s.virt -= 1,
                _ => s.virt = usize::MAX,
            }
            if s.virt != usize::MAX {
                s.goal = None;
                continue;
            }
            s.virt = 0;
            let (head, goal) = match motion {
                Motion::Left if !extend && !s.is_empty() => (s.start(), None),
                Motion::Right if !extend && !s.is_empty() => (s.end(), None),
                Motion::Left => (s.head.saturating_sub(1), None),
                Motion::Right => ((s.head + 1).min(len), None),
                Motion::WordLeft => (self.word_left(s.head), None),
                Motion::WordRight => (self.word_right(s.head), None),
                Motion::WordPartLeft | Motion::WordPartRight => (self.word_part(s.head, matches!(motion, Motion::WordPartRight)), None),
                Motion::Home => {
                    let start = self.line_start(line);
                    let first = start + self.indent_of(line);
                    (if s.head == first { start } else { first }, None)
                }
                Motion::End => (self.line_end(line), None),
                Motion::DocStart => (0, None),
                Motion::DocEnd => (len, None),
                Motion::Up | Motion::Down | Motion::PageUp(_) | Motion::PageDown(_) => {
                    let column = s.goal.unwrap_or(s.head - self.line_start(line) + virt);
                    let target = match motion {
                        Motion::Up => line as isize - 1,
                        Motion::Down => line as isize + 1,
                        Motion::PageUp(n) => line as isize - n as isize,
                        Motion::PageDown(n) => line as isize + n as isize,
                        _ => line as isize,
                    };
                    if target < 0 {
                        (0, Some(column))
                    } else if target as usize > last_line {
                        (len, Some(column))
                    } else {
                        let target = target as usize;
                        if self.virtual_space {
                            s.virt = column.saturating_sub(self.line_len(target));
                        }
                        (self.line_start(target) + column.min(self.line_len(target)), Some(column))
                    }
                }
            };
            s.head = head;
            s.goal = goal;
            if !extend {
                s.anchor = head;
            }
        }
        merge_sels(sels);
    }

    pub fn cuts(&self, line: usize, cols: Option<usize>) -> Vec<usize> {
        let mut cuts = vec![0];
        if let Some(cols) = cols.filter(|_| line < self.lines()) {
            wrap(self.rope.line(line).chars().filter(|c| *c != '\n'), cols, |at| cuts.push(at));
        }
        cuts
    }

    pub fn move_rows(&self, sels: &mut Vec<Sel>, down: bool, count: usize, extend: bool, cols: Option<usize>, folds: &[(usize, usize)]) {
        for s in sels.iter_mut() {
            let mut line = self.line_of(s.head);
            let mut cuts = self.cuts(line, cols);
            let column = s.head - self.line_start(line);
            let mut piece = cuts.partition_point(|c| *c <= column) - 1;
            let goal = s.goal.unwrap_or(column - cuts[piece]);
            let mut edge = None;
            for _ in 0..count {
                if down && piece + 1 < cuts.len() {
                    piece += 1;
                } else if !down && piece > 0 {
                    piece -= 1;
                } else {
                    let next = if down {
                        (line + 1..self.lines()).find(|l| hidden(folds, *l).is_none())
                    } else {
                        (0..line).rev().find(|l| hidden(folds, *l).is_none())
                    };
                    let Some(next) = next else {
                        edge = Some(if down { self.len() } else { 0 });
                        break;
                    };
                    line = next;
                    cuts = self.cuts(line, cols);
                    piece = if down { 0 } else { cuts.len() - 1 };
                }
            }
            let last = cuts.get(piece + 1).map_or(self.line_len(line), |next| next - 1);
            s.head = edge.unwrap_or(self.line_start(line) + (cuts[piece] + goal).min(last));
            s.virt = 0;
            s.goal = Some(goal);
            if !extend {
                s.anchor = s.head;
            }
        }
        merge_sels(sels);
    }

    pub fn add_cursor(&self, sels: &mut Vec<Sel>, down: bool) -> Option<usize> {
        let reference = if down { *sels.last()? } else { *sels.first()? };
        let line = self.line_of(reference.head);
        let column = reference.goal.unwrap_or(reference.head - self.line_start(line));
        let target = if down { line + 1 } else { line.checked_sub(1)? };
        if target >= self.lines() {
            return None;
        }
        let pos = self.line_start(target) + column.min(self.line_len(target));
        sels.push(Sel { goal: Some(column), ..Sel::caret(pos) });
        merge_sels(sels);
        Some(pos)
    }

    pub fn cursors_to_line_ends(&self, sels: &mut Vec<Sel>) {
        let mut out = vec![];
        for s in sels.iter().filter(|s| !s.is_empty()) {
            let (first, last) = (self.line_of(s.start()), self.line_of(s.end()));
            out.extend((first..last).map(|line| Sel::caret(self.line_end(line))));
            if s.end() > self.line_start(last) {
                out.push(Sel::caret(s.end()));
            }
        }
        if !out.is_empty() {
            merge_sels(&mut out);
            *sels = out;
        }
    }

    pub fn text_of(&self, start: usize, end: usize) -> String {
        self.rope.slice(start.min(self.len())..end.min(self.len())).to_string()
    }

    pub fn copy_ranges(&self, sels: &[Sel]) -> Vec<std::ops::Range<usize>> {
        if sels.iter().all(Sel::is_empty) {
            let mut lines: Vec<usize> = sels.iter().map(|s| self.line_of(s.head)).collect();
            lines.dedup();
            return lines.into_iter().map(|l| self.line_start(l)..self.line_end(l)).chain(std::iter::once(0..0)).collect();
        }
        sels.iter().filter(|s| !s.is_empty()).map(|s| s.start()..s.end()).collect()
    }

    pub fn cut(&mut self, sels: &mut Vec<Sel>) -> bool {
        let edits = if sels.iter().all(Sel::is_empty) {
            sels.iter()
                .map(|s| {
                    let line = self.line_of(s.head);
                    (self.line_start(line), self.line_start(line + 1).min(self.len()), String::new())
                })
                .collect()
        } else {
            sels.iter().map(|s| (s.start(), s.end(), String::new())).collect()
        };
        self.apply(sels, edits, Kind::Other, After::Carets)
    }

    pub fn find_all(&self, pattern: &Pattern, within: Option<(usize, usize)>) -> Vec<(usize, usize)> {
        let hay = self.rope.to_string();
        let mut out = vec![];
        let (mut byte, mut chars) = (0, 0);
        for (from, to) in pattern.find(&hay) {
            chars += hay[byte..from].chars().count();
            byte = from;
            let end = chars + hay[from..to].chars().count();
            if within.is_none_or(|(a, b)| chars >= a && end <= b) {
                out.push((chars, end));
            }
        }
        out
    }

    pub fn replacements(&self, pattern: &Pattern, with: &str, preserve: bool, within: Option<(usize, usize)>) -> EditList {
        let hay = self.rope.to_string();
        let with = if pattern.regex { braced(with) } else { with.to_owned() };
        let mut out = vec![];
        let (mut byte, mut chars) = (0, 0);
        for (from, to) in pattern.matches(&hay) {
            chars += hay[byte..from].chars().count();
            byte = from;
            let end = chars + hay[from..to].chars().count();
            if within.is_some_and(|w| end > w.1) {
                break;
            }
            if within.is_none_or(|w| chars >= w.0) {
                out.push((chars, end, pattern.replacement(&hay, (from, to), &with, preserve)));
            }
        }
        out
    }

    pub fn replace(&mut self, sels: &mut Vec<Sel>, edits: EditList) -> bool {
        let (Some(first), Some(last)) = (edits.first(), edits.last()) else { return false };
        if edits.len() <= 1000 {
            return self.apply(sels, edits, Kind::Other, After::Map);
        }
        let (from, to) = (first.0, last.1);
        let (mut text, mut at) = (String::new(), from);
        for (start, end, with) in &edits {
            text.extend(self.rope.slice(at..*start).chunks());
            text.push_str(with);
            at = *end;
        }
        let mut moved: Vec<Sel> = sels.iter().map(|s| Sel::new(map_pos(&edits, s.anchor), map_pos(&edits, s.head))).collect();
        let changed = self.apply(sels, vec![(from, to, text)], Kind::Other, After::Map);
        if changed {
            merge_sels(&mut moved);
            *sels = moved;
            self.fix_after(sels);
        }
        changed
    }

    pub fn select_next_occurrence(&self, sels: &mut Vec<Sel>, skip: bool) -> Option<usize> {
        if sels.iter().any(Sel::is_empty) {
            for s in sels.iter_mut().filter(|s| s.is_empty()) {
                let (start, end) = self.word_at(s.head);
                *s = Sel::new(start, end);
            }
            merge_sels(sels);
            return sels.last().map(|s| s.head);
        }
        let last = *sels.last()?;
        let needle = self.text_of(last.start(), last.end());
        let matches = self.find_all(&Pattern::new(&needle, true, false, false).ok()?, None);
        if skip {
            sels.pop();
        }
        let taken = |m: &(usize, usize)| sels.iter().any(|s| s.start() == m.0 && s.end() == m.1);
        let next = matches.iter().find(|m| m.0 >= last.end() && !taken(m)).or_else(|| matches.iter().find(|m| !taken(m)))?;
        sels.push(Sel::new(next.0, next.1));
        merge_sels(sels);
        Some(next.1)
    }

    // shortcut: box columns count characters, upgrade to visual columns if tabs or wide glyphs skew the box
    pub fn box_sels(&self, (anchor, extra): (usize, usize), (head, virt): (usize, usize)) -> Vec<Sel> {
        let (first, last) = (self.line_of(anchor), self.line_of(head));
        self.box_cols([first, anchor - self.line_start(first) + extra, last, head - self.line_start(last) + virt])
    }

    fn box_cols(&self, [first, from, last, to]: [usize; 4]) -> Vec<Sel> {
        let on = |line: usize| {
            let (start, len) = (self.line_start(line), self.line_len(line));
            let virt = if self.virtual_space { to.saturating_sub(len) } else { 0 };
            Sel { virt, ..Sel::new(start + from.min(len), start + to.min(len)) }
        };
        (first.min(last)..=first.max(last)).map(on).collect()
    }

    pub fn fill_virtual(&mut self, sels: &mut Vec<Sel>, tabs: Option<usize>) -> bool {
        if sels.iter().all(|s| s.virt == 0) {
            return false;
        }
        let mut edits: EditList = vec![];
        for s in sels.iter().filter(|s| s.virt > 0 && s.is_empty()) {
            let column = s.head - self.line_start(self.line_of(s.head));
            let goal = column + s.virt;
            let mut pad = String::new();
            let mut at = column;
            while let Some(size) = tabs.filter(|size| *size > 0 && (at / size + 1) * size <= goal) {
                pad.push('\t');
                at = (at / size + 1) * size;
            }
            pad.push_str(&" ".repeat(goal - at));
            edits.push((s.head, s.head, pad));
        }
        sels.iter_mut().for_each(|s| s.virt = 0);
        self.apply(sels, edits, Kind::Type, After::Map)
    }

    pub fn column_select(&self, sels: &mut Vec<Sel>, held: &mut Option<[usize; 4]>, motion: Motion) {
        let (Some(first), Some(last)) = (sels.first(), sels.last()) else { return };
        let at = |pos: usize| (self.line_of(pos), pos - self.line_start(self.line_of(pos)));
        let [l0, c0, mut l1, mut c1] = match *held {
            Some(b) if same(sels, &self.box_cols(b)) => b,
            _ => {
                let ((l0, c0), (l1, c1)) = (at(first.anchor), at(last.head));
                [l0, c0, l1, c1 + last.virt]
            }
        };
        match motion {
            Motion::Left => c1 = c1.saturating_sub(1),
            Motion::Right if self.virtual_space || (l0.min(l1)..=l0.max(l1)).any(|line| self.line_len(line) > c1) => c1 += 1,
            Motion::Up => l1 = l1.saturating_sub(1),
            Motion::Down => l1 = (l1 + 1).min(self.lines() - 1),
            _ => {}
        }
        *held = Some([l0, c0, l1, c1]);
        *sels = self.box_cols([l0, c0, l1, c1]);
    }

    pub fn select_all_occurrences(&self, sels: &mut Vec<Sel>) {
        let Some(first) = sels.first().copied() else { return };
        let (from, to) = if first.is_empty() { self.word_at(first.head) } else { (first.start(), first.end()) };
        let text = self.text_of(from, to);
        let word = first.is_empty() && text.chars().all(is_word);
        let found = Pattern::new(&text, true, word, false).map(|pattern| self.find_all(&pattern, None)).unwrap_or_default();
        if !found.is_empty() {
            *sels = found.into_iter().map(|m| Sel::new(m.0, m.1)).collect();
        }
    }

    pub fn enclosing(&self, from: usize, to: usize) -> Option<(usize, usize)> {
        let (mut at, mut depth) = (from.min(self.len()), 0);
        while at > 0 && from - at < 20_000 {
            at -= 1;
            match self.rope.char(at) {
                ')' | ']' | '}' => depth += 1,
                '(' | '[' | '{' if depth > 0 => depth -= 1,
                '(' | '[' | '{' => {
                    if let Some(pair) = self.matching_bracket(at).filter(|pair| pair.0 == at && pair.1 >= to) {
                        return Some(pair);
                    }
                }
                _ => {}
            }
        }
        None
    }

    pub fn grow(&self, s: Sel) -> Sel {
        let (from, to) = (s.start(), s.end());
        let (first, last) = (self.line_of(from), self.line_of(to));
        let mut options = vec![
            (self.line_start(first) + self.indent_of(first), self.line_end(last)),
            (self.line_start(first), self.line_start(last + 1)),
            (0, self.len()),
        ];
        let word = self.word_at(s.head);
        if self.rope.get_char(word.0).is_some_and(is_word) {
            options.push(word);
        }
        if let Some((open, close)) = self.enclosing(from, to) {
            options.extend([(open + 1, close), (open, close + 1)]);
        }
        let wider = options.into_iter().filter(|o| o.0 <= from && o.1 >= to && o.1 - o.0 > to - from);
        wider.min_by_key(|o| o.1 - o.0).map_or(s, |o| Sel::new(o.0, o.1))
    }

    pub fn to_bracket(&self, sels: &mut Vec<Sel>, select: bool) {
        for s in sels.iter_mut() {
            let Some((open, close)) = self.matching_bracket(s.head).or_else(|| self.enclosing(s.head, s.head)) else { continue };
            *s = match select {
                true => Sel::new(open, close + 1),
                false => Sel::caret(if s.head == close || s.head == close + 1 { open } else { close }),
            };
        }
        merge_sels(sels);
    }

    pub fn conflict_mark(line: &str) -> Option<usize> {
        ["<<<<<<<", "|||||||", "=======", ">>>>>>>"].iter().position(|mark| line.starts_with(mark))
    }

    pub fn conflicts(&self) -> Vec<[usize; 4]> {
        let mut out = vec![];
        let mut open: Option<[usize; 3]> = None;
        for (i, line) in self.rope.lines().enumerate() {
            if !matches!(line.get_char(0), Some('<' | '|' | '=' | '>')) {
                continue;
            }
            let marker: String = line.chars().take(7).collect();
            match (marker.as_str(), &mut open) {
                ("<<<<<<<", _) => open = Some([i, usize::MAX, usize::MAX]),
                ("|||||||", Some(o)) if o[2] == usize::MAX => o[1] = i,
                ("=======", Some(o)) if o[2] == usize::MAX => o[2] = i,
                (">>>>>>>", Some(o)) if o[2] != usize::MAX => {
                    out.push([o[0], o[1].min(o[2]), o[2], i]);
                    open = None;
                }
                _ => {}
            }
        }
        out
    }

    pub fn resolve(&mut self, sels: &mut Vec<Sel>, [start, base, mid, end]: [usize; 4], take: Take) -> bool {
        let lines = |a: usize, b: usize| self.text_of(self.line_start(a), self.line_start(b));
        let text = match take {
            Take::Current => lines(start + 1, base),
            Take::Incoming => lines(mid + 1, end),
            Take::Both => lines(start + 1, base) + &lines(mid + 1, end),
        };
        let from = self.line_start(start);
        let to = if end + 1 < self.lines() { self.line_start(end + 1) } else { self.len() };
        self.apply(sels, vec![(from, to, text)], Kind::Other, After::Carets)
    }

    pub fn matching_bracket(&self, pos: usize) -> Option<(usize, usize)> {
        const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
        let len = self.len();
        for at in [pos, pos.wrapping_sub(1)] {
            if at >= len {
                continue;
            }
            let c = self.rope.char(at);
            if let Some((open, close)) = PAIRS.iter().find(|p| p.0 == c) {
                let mut depth = 0;
                for (i, ch) in self.rope.chars_at(at).enumerate().take(20_000) {
                    if ch == *open {
                        depth += 1;
                    } else if ch == *close {
                        depth -= 1;
                        if depth == 0 {
                            return Some((at, at + i));
                        }
                    }
                }
                return None;
            }
            if let Some((open, close)) = PAIRS.iter().find(|p| p.1 == c) {
                let mut depth = 0;
                let mut i = at + 1;
                while i > 0 && at + 1 - i < 20_000 {
                    i -= 1;
                    let ch = self.rope.char(i);
                    if ch == *close {
                        depth += 1;
                    } else if ch == *open {
                        depth -= 1;
                        if depth == 0 {
                            return Some((i, at));
                        }
                    }
                }
                return None;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reversed_edit_replaces_the_same_text() {
        let mut buf = Document::from_text("one two", String::new());
        assert!(buf.apply(&mut vec![Sel::caret(0)], vec![(3, 0, "1".into()), (7, 4, "2".into())], Kind::Other, After::Map));
        assert_eq!(buf.rope.to_string(), "1 2");
    }

    #[test]
    fn what_an_edit_leaves_known_matches_a_full_scan() {
        let mut seed = 9u64;
        let mut next = |limit: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % limit
        };
        let naive = |buf: &Document, from: usize| {
            let blank = |l: usize| buf.indent_of(l) >= buf.line_len(l);
            let mut indent = (from..buf.lines().min(from + 40)).find(|l| !blank(*l)).map_or(0, |l| buf.indent_of(l));
            let mut chain = vec![];
            for l in (0..from).rev().filter(|l| !blank(*l)) {
                if buf.indent_of(l) < indent {
                    indent = buf.indent_of(l);
                    chain.push(l);
                }
            }
            chain.reverse();
            chain.truncate(5);
            chain
        };
        let body = "fn a() {\n    if (b) {\n\tc[1]();\n        // d\n    }\n\n}\n<<<<<<< x\n=======\n    e\n>>>>>>> y";
        let (mut kept, mut edits) = (0, 0);
        for _ in 0..40 {
            let mut buf = Document::from_text(&body.repeat(3), String::new());
            let mut sels = vec![Sel::caret(0)];
            let (mut seen, mut depths, mut widest, mut marks) = (0, vec![], 0, vec![]);
            for step in 0..40 {
                widest = buf.widest(seen, widest);
                buf.nest(seen, &mut depths);
                if !buf.unchanged(seen, Document::conflict_mark) {
                    marks = buf.conflicts();
                }
                kept += usize::from(buf.touched(seen).is_some());
                seen = buf.version;
                let text = buf.rope.to_string();
                assert_eq!(widest, text.split('\n').map(|l| l.chars().count()).max().unwrap(), "step {step}\n{text}");
                let (mut fresh, from) = (vec![], next(buf.lines()));
                buf.nest(u64::MAX, &mut fresh);
                assert_eq!(depths, fresh, "step {step}\n{text}");
                assert_eq!(marks, buf.conflicts(), "step {step}\n{text}");
                assert_eq!(buf.scopes(from), naive(&buf, from), "line {from}\n{text}");
                for _ in 0..next(3) {
                    let count = 1 + next(2);
                    let list = (0..count).map(|_| {
                        let at = next(buf.len());
                        let to = (at + [0, 0, 1, 9][next(4)]).min(buf.len());
                        (at, to, ["x", "(", "}", "=", "\n", "", " ", "long text", "()"][next(9)].to_owned())
                    });
                    let list = list.collect();
                    edits += 1;
                    match next(8) {
                        0 => drop(buf.undo(&mut sels)),
                        _ => drop(buf.apply(&mut sels, list, Kind::Other, After::Carets)),
                    }
                }
            }
        }
        assert!(kept > 600 && edits > 1000, "{kept} of 1600 after {edits} edits");
    }

    fn doc(text: &str) -> Document {
        Document::from_text(text, "t".into())
    }

    #[test]
    fn maps_a_position_across_later_edits() {
        let mut d = doc("ab\ncd\nef\n");
        let start = d.version;
        d.apply(&mut vec![], vec![(0, 0, "x\n".into()), (7, 7, "!".into())], Kind::Other, After::Map);
        d.apply(&mut vec![], vec![(2, 4, "".into())], Kind::Other, After::Map);
        assert_eq!(d.mapped(start, 3), Some(3));
        assert_eq!(d.mapped(start, 1), None);
        let mid = d.version;
        d.apply(&mut vec![], vec![(0, d.len(), "new".into())], Kind::Other, After::Map);
        assert_eq!(d.mapped(mid, 3), None);
        d.undo(&mut vec![]);
        assert_eq!(d.mapped(mid, 3), None);
    }

    #[test]
    fn multi_cursor_typing_and_undo_redo() {
        let mut d = doc("ab\ncd\nef");
        let mut sels = vec![Sel::caret(0), Sel::caret(3), Sel::caret(6)];
        d.insert_text(&mut sels, "x");
        d.insert_text(&mut sels, "y");
        assert_eq!(d.rope.to_string(), "xyab\nxycd\nxyef");
        assert_eq!(sels.iter().map(|s| s.head).collect::<Vec<_>>(), [2, 7, 12]);
        assert!(d.is_dirty());
        d.undo(&mut sels);
        assert_eq!(d.rope.to_string(), "ab\ncd\nef");
        assert!(!d.is_dirty());
        assert_eq!(sels.len(), 3);
        d.redo(&mut sels);
        assert_eq!(d.rope.to_string(), "xyab\nxycd\nxyef");
        d.backspace(&mut sels, false, true);
        assert_eq!(d.rope.to_string(), "xab\nxcd\nxef");
    }

    #[test]
    fn virtual_space_moves_past_line_ends_and_pads_when_typing() {
        let mut d = doc("abcdef
ab
");
        d.virtual_space = true;
        let mut sels = vec![Sel::caret(6)];
        d.move_sels(&mut sels, Motion::Right, false);
        d.move_sels(&mut sels, Motion::Right, false);
        assert_eq!((sels[0].head, sels[0].virt), (6, 2));
        d.move_sels(&mut sels, Motion::Down, false);
        assert_eq!((sels[0].head, sels[0].virt), (9, 6));
        d.move_sels(&mut sels, Motion::Left, false);
        d.insert_text(&mut sels, "x");
        assert_eq!(d.rope.to_string(), "abcdef
abx
");
        d.undo(&mut sels);
        sels = vec![Sel { virt: 5, ..Sel::caret(9) }];
        assert!(d.fill_virtual(&mut sels, Some(4)));
        d.insert_text(&mut sels, "x");
        assert_eq!(d.rope.to_string(), "abcdef
ab	   x
");
        d.undo(&mut sels);
        assert_eq!(d.rope.to_string(), "abcdef
ab
");
        let mut both = d.box_sels((5, 0), (9, 3));
        assert!(d.fill_virtual(&mut both, None));
        d.insert_text(&mut both, "x");
        assert_eq!(d.rope.to_string(), "abcdexf\r\nab   x\r\n".replace('\r', ""));
        d.undo(&mut both);
        let col = d.box_sels((3, 0), (9, 3));
        assert_eq!(col.iter().map(|s| (s.anchor, s.head, s.virt)).collect::<Vec<_>>(), [(3, 5, 0), (9, 9, 3)]);
        d.virtual_space = false;
        sels = vec![Sel::caret(6)];
        d.move_sels(&mut sels, Motion::Right, false);
        assert_eq!((sels[0].head, sels[0].virt), (7, 0));
    }

    #[test]
    fn undo_tree_keeps_branches_and_survives_a_round_trip() {
        let mut d = doc("a");
        let mut sels = vec![Sel::caret(1)];
        d.insert_text(&mut sels, "\nb");
        d.insert_text(&mut sels, "\nc");
        d.undo(&mut sels);
        d.insert_text(&mut sels, "\nd");
        assert_eq!(d.rope.to_string(), "a\nb\nd");
        let states = d.undo_states();
        assert_eq!(states.len(), 4);
        let lost = states.iter().find(|s| s.label.contains('c')).unwrap().id;
        assert!(d.undo_goto(lost, &mut sels));
        assert_eq!(d.rope.to_string(), "a\nb\nc");
        d.redo(&mut sels);
        assert_eq!(d.rope.to_string(), "a\nb\nc");
        d.undo(&mut sels);
        d.redo(&mut sels);
        assert_eq!(d.rope.to_string(), "a\nb\nc");
        d.mark_clean();
        let saved = d.undo_json();
        let mut fresh = doc("a\nb\nc");
        assert!(fresh.restore_undo(&saved));
        assert!(!fresh.is_dirty());
        fresh.undo(&mut sels);
        fresh.undo(&mut sels);
        assert_eq!(fresh.rope.to_string(), "a");
        assert!(fresh.is_dirty());
        fresh.redo(&mut sels);
        fresh.redo(&mut sels);
        assert!(!fresh.is_dirty());
        assert!(!doc("changed").restore_undo(&saved));
    }

    #[test]
    fn word_parts_move_in_both_directions() {
        let parts = ["foo", "Bar", "Baz", " ", "Pascal", "Case", " ", "HTTP", "Server", "_", "one", "-", "two", "42", "λ", "::", "\n", "\n", "X"];
        let d = doc(&parts.concat());
        let mut start = 0;
        for part in parts {
            let end = start + part.chars().count();
            for at in start..end { assert_eq!(d.word_part(at, true), end); }
            for at in start + 1..=end { assert_eq!(d.word_part(at, false), start); }
            start = end;
        }
        assert_eq!(d.word_part(0, false), 0);
        assert_eq!(d.word_part(start, true), start);
    }

    #[test]
    fn deletes_word_parts_as_one_undo_step() {
        let mut d = doc("oneTwo threeFour");
        let initial = vec![Sel::caret(0), Sel::caret(6), Sel::caret(16)];
        let mut sels = initial.clone();
        d.delete_word_part(&mut sels, false);
        assert_eq!(d.rope.to_string(), "one three");
        assert_eq!(sels.iter().map(|s| s.head).collect::<Vec<_>>(), [0, 3, 9]);
        d.undo(&mut sels);
        assert!(same(&sels, &initial));
        d.move_sels(&mut sels, Motion::WordPartLeft, true);
        d.delete_word_part(&mut sels, true);
        assert_eq!(d.rope.to_string(), " three");
    }

    #[test]
    fn word_backspace_deletes_left_of_caret() {
        let mut d = doc("one two three");
        let mut sels = vec![Sel::caret(7)];
        d.backspace(&mut sels, true, true);
        assert_eq!(d.rope.to_string(), "one  three");
        assert_eq!(sels[0].head, 4);
    }

    #[test]
    fn selections_merge_and_replace() {
        let mut sels = vec![Sel::new(0, 4), Sel::new(2, 6), Sel::caret(6), Sel::caret(9)];
        merge_sels(&mut sels);
        assert_eq!(sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>(), [(0, 6), (9, 9)]);
        let mut d = doc("hello world");
        let mut sels = vec![Sel::new(0, 5)];
        d.insert_text(&mut sels, "bye");
        assert_eq!(d.rope.to_string(), "bye world");
        assert_eq!(sels[0].head, 3);
    }

    #[test]
    fn indent_outdent_comment_and_newline() {
        let mut d = doc("fn a() {\n    b();\n}\n");
        let mut sels = vec![Sel::new(0, 19)];
        d.indent(&mut sels, "    ");
        assert_eq!(d.rope.to_string(), "    fn a() {\n        b();\n    }\n");
        d.outdent(&mut sels, 4);
        assert_eq!(d.rope.to_string(), "fn a() {\n    b();\n}\n");
        d.toggle_comment(&mut sels, "//", None);
        assert_eq!(d.rope.to_string(), "// fn a() {\n//     b();\n// }\n");
        d.toggle_comment(&mut sels, "//", None);
        assert_eq!(d.rope.to_string(), "fn a() {\n    b();\n}\n");

        let mut h = doc("<p>");
        let mut sels = vec![Sel::caret(1)];
        h.toggle_comment(&mut sels, "<!--", Some("-->"));
        assert_eq!(h.rope.to_string(), "<!-- <p> -->");
        h.toggle_comment(&mut sels, "<!--", Some("-->"));
        assert_eq!(h.rope.to_string(), "<p>");

        let mut n = doc("    if x {}");
        let mut sels = vec![Sel::caret(10)];
        n.newline(&mut sels, "    ", "full");
        assert_eq!(n.rope.to_string(), "    if x {\n        \n    }");
        assert_eq!(sels[0].head, 19);
        let mut k = doc("    if x {}");
        let mut sels = vec![Sel::caret(10)];
        k.newline(&mut sels, "    ", "keep");
        assert_eq!(k.rope.to_string(), "    if x {\n    }");
        let mut sels = vec![Sel::caret(10)];
        let mut none = doc("    if x {}");
        none.newline(&mut sels, "    ", "none");
        assert_eq!((none.rope.to_string().as_str(), sels[0].head), ("    if x {\n}", 11));
    }

    #[test]
    fn motions_words_find_and_brackets() {
        let d = doc("let foo_bar = (baz + 1);\nnext");
        assert_eq!(d.word_right(0), 3);
        assert_eq!(d.word_right(3), 11);
        assert_eq!(d.word_left(11), 4);
        assert_eq!(d.word_at(6), (4, 11));
        assert_eq!(d.matching_bracket(14), Some((14, 22)));
        assert_eq!(d.matching_bracket(23), Some((14, 22)));
        let mut sels = vec![Sel::caret(20)];
        d.move_sels(&mut sels, Motion::Down, false);
        assert_eq!(sels[0].head, 29);
        d.move_sels(&mut sels, Motion::Up, false);
        assert_eq!(sels[0].head, 20);
        d.move_sels(&mut sels, Motion::Home, true);
        assert_eq!((sels[0].anchor, sels[0].head), (20, 0));

        let f = doc("Foo foo food\nfoo");
        let find = |text: &str, case, word, regex, within| f.find_all(&Pattern::new(text, case, word, regex).unwrap(), within);
        assert_eq!(find("foo", false, false, false, None).len(), 4);
        assert_eq!(find("foo", true, true, false, None), vec![(4, 7), (13, 16)]);
        assert_eq!(find("fo+d?$", true, false, true, None), vec![(8, 12), (13, 16)]);
        assert_eq!(find("foo", false, false, false, Some((3, 12))), vec![(4, 7), (8, 11)]);
        assert_eq!(find("o.o", true, false, false, None), vec![]);
        assert!(Pattern::new("(", true, false, true).is_err());
        let swap = Pattern::new(r"(\w+)=(\w+)", true, false, true).unwrap();
        let replaced = |pattern: &Pattern, text: &str, with: &str, preserve| doc(text).replacements(pattern, with, preserve, None).remove(0).2;
        assert_eq!(replaced(&swap, "a=b", "$2=$1", false), "b=a");
        assert_eq!(replaced(&swap, "a=b", "$2Id $1_x ${1}é $$1", false), "bId a_x aé $1");
        let around = Pattern::new(r"(?<=é)(foo)(?=bar)", true, false, true).unwrap();
        let d = doc("éfoobar foo éfoobar");
        assert_eq!(d.replacements(&around, "${1}X", false, None), [(1, 4, "fooX".to_owned()), (13, 16, "fooX".to_owned())]);
        assert_eq!(d.replacements(&around, "$1X", false, Some((13, 16))), [(13, 16, "fooX".to_owned())]);
        let plain = Pattern::new("foo", false, false, false).unwrap();
        assert_eq!(["foo", "Foo", "FOO"].map(|found| replaced(&plain, found, "bar", true)), ["bar", "Bar", "BAR"]);
        assert_eq!(replaced(&plain, "Foo", "$1", false), "$1");
        let mut sels = vec![Sel::caret(5)];
        f.select_next_occurrence(&mut sels, false);
        f.select_next_occurrence(&mut sels, false);
        f.select_next_occurrence(&mut sels, false);
        assert_eq!(sels.iter().map(|s| s.start()).collect::<Vec<_>>(), [4, 8, 13]);
        let mut sels = vec![Sel::new(4, 7), Sel::new(8, 11)];
        f.select_next_occurrence(&mut sels, true);
        assert_eq!(sels.iter().map(|s| s.start()).collect::<Vec<_>>(), [4, 13]);
        let mut sels = vec![Sel::new(13, 16)];
        f.select_next_occurrence(&mut sels, true);
        assert_eq!(sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>(), [(4, 7)]);
    }

    #[test]
    fn replaces_every_match_past_the_highlight_limit_as_one_edit() {
        let mut d = doc(&"é a\n".repeat(30_000));
        let pattern = Pattern::new("a", true, false, false).unwrap();
        assert_eq!(d.find_all(&pattern, None).len(), 20_000);
        let edits = d.replacements(&pattern, "bcd", false, None);
        assert_eq!(edits.len(), 30_000);
        let mut sels = vec![Sel::caret(4 * 25_000 + 1)];
        assert!(d.replace(&mut sels, edits));
        assert_eq!(d.rope.to_string(), "é bcd\n".repeat(30_000));
        assert_eq!((sels.len(), sels[0].head), (1, 6 * 25_000 + 1));
        assert_eq!(d.nodes[d.cur].t.changes.len(), 1);
        d.undo(&mut sels);
        assert_eq!((d.rope.to_string(), sels[0].head), ("é a\n".repeat(30_000), 4 * 25_000 + 1));
    }

    #[test]
    fn keeps_carets_whose_edit_changes_nothing() {
        let mut d = doc("ab\ncd\nef");
        let mut sels = vec![Sel::caret(0), Sel::caret(4)];
        d.backspace(&mut sels, false, false);
        assert_eq!((d.rope.to_string().as_str(), sels.iter().map(|s| s.head).collect::<Vec<_>>()), ("ab\nd\nef", vec![0, 3]));
        let mut sels = vec![Sel::caret(0), Sel::caret(3), Sel::caret(5)];
        d.insert_text(&mut sels, "x\n\ny");
        assert_eq!((d.rope.to_string().as_str(), sels.iter().map(|s| s.head).collect::<Vec<_>>()), ("xab\nd\nyef", vec![1, 4, 7]));
    }

    #[test]
    fn joins_words_across_blank_lines_with_one_space() {
        let joined = |text: &str| {
            let mut d = doc(text);
            let mut sels = vec![Sel::new(0, d.len())];
            d.join_lines(&mut sels);
            d.rope.to_string()
        };
        assert_eq!(["a\n\nb", "a\n  \n\n  b", "\n\nb", "a\n\n"].map(joined), ["a b", "a b", "b", "a\n"]);
    }

    #[test]
    fn wraps_at_words_and_moves_by_visual_rows() {
        let d = doc("alpha beta gamma\nabcdefghijklmno\nz");
        assert_eq!(d.cuts(0, Some(10)), [0, 6]);
        assert_eq!(d.cuts(1, Some(10)), [0, 10]);
        assert_eq!(d.cuts(0, None), [0]);
        let mut sels = vec![Sel::caret(2)];
        let heads = |d: &Document, sels: &mut Vec<Sel>, down| {
            d.move_rows(sels, down, 1, false, Some(10), &[]);
            sels[0].head
        };
        assert_eq!([true, true, true, true, true].map(|down| heads(&d, &mut sels, down)), [8, 19, 29, 34, 34]);
        assert_eq!([false, false].map(|down| heads(&d, &mut sels, down)), [29, 19]);
        let mut sels = vec![Sel::caret(2)];
        d.move_rows(&mut sels, true, 1, false, None, &[(0, 1)]);
        assert_eq!(sels[0].head, 34);
        assert_eq!((hidden(&[(0, 1)], 1), hidden(&[(0, 1)], 0), hidden(&[(0, 1)], 2)), (Some(0), None, None));
    }

    #[test]
    fn word_separators_decide_what_a_word_is() {
        let default = separator_mask(crate::settings::WORD_SEPARATORS);
        assert_eq!(default, SEPARATORS.each_ref().map(|s| s.load(std::sync::atomic::Ordering::Relaxed)));
        for c in (0..128u8).map(char::from).chain(['\u{e9}', '\u{b7}', '\u{4e2d}']) {
            assert_eq!(is_word_in(c, default), c.is_alphanumeric() || c == '_', "{c:?}");
        }
        let dashes = separator_mask("()");
        assert!(is_word_in('-', dashes) && is_word_in('$', dashes) && !is_word_in('(', dashes) && !is_word_in(' ', dashes));
    }

    #[test]
    fn closes_surrounds_and_types_over_pairs() {
        let mut d = doc("");
        let mut sels = vec![Sel::caret(0)];
        for c in "f(\"a".chars() {
            d.type_char(&mut sels, c, true, true);
        }
        assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("f(\"a\")", 4));
        d.type_char(&mut sels, '"', true, true);
        d.type_char(&mut sels, ')', true, true);
        assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("f(\"a\")", 6));
        d.undo(&mut sels);
        assert_eq!(d.rope.to_string(), "");

        let mut d = doc("don word x()");
        let mut sels = vec![Sel::caret(3)];
        d.type_char(&mut sels, '\'', true, true);
        assert_eq!(d.rope.to_string(), "don' word x()");
        let mut sels = vec![Sel::new(5, 9)];
        d.type_char(&mut sels, '[', true, true);
        assert_eq!((d.rope.to_string().as_str(), sels[0].start(), sels[0].end()), ("don' [word] x()", 6, 10));
        let mut plain = doc("ab");
        let mut sels = vec![Sel::caret(1)];
        plain.type_char(&mut sels, '(', false, true);
        assert_eq!(plain.rope.to_string(), "a(b");
        let mut sels = vec![Sel::new(0, 1)];
        plain.type_char(&mut sels, '"', true, false);
        assert_eq!(plain.rope.to_string(), "\"(b");
        let mut sels = vec![Sel::new(2, 3)];
        plain.type_char(&mut sels, '[', false, true);
        assert_eq!(plain.rope.to_string(), "\"([b]");
        let mut sels = vec![Sel::caret(14)];
        d.backspace(&mut sels, false, true);
        assert_eq!(d.rope.to_string(), "don' [word] x");
    }

    #[test]
    fn moves_copies_deletes_joins_and_inserts_lines() {
        let mut d = doc("a\nbb\nccc\nd");
        let mut sels = vec![Sel::new(3, 6)];
        d.move_lines(&mut sels, true);
        assert_eq!((d.rope.to_string().as_str(), sels[0].start(), sels[0].end()), ("a\nd\nbb\nccc", 5, 8));
        d.move_lines(&mut sels, true);
        d.move_lines(&mut sels, false);
        d.move_lines(&mut sels, false);
        assert_eq!((d.rope.to_string().as_str(), sels[0].start()), ("bb\nccc\na\nd", 1));
        d.undo(&mut sels);
        assert_eq!((d.rope.to_string().as_str(), sels[0].start()), ("a\nbb\nccc\nd", 3));

        let mut sels = vec![Sel::caret(3)];
        d.copy_lines(&mut sels, true);
        assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("a\nbb\nbb\nccc\nd", 6));
        d.copy_lines(&mut sels, false);
        assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("a\nbb\nbb\nbb\nccc\nd", 6));
        let mut sels = vec![Sel::new(2, 9)];
        d.delete_lines(&mut sels);
        assert_eq!(d.rope.to_string(), "a\nccc\nd");
        let mut sels = vec![Sel::caret(7)];
        d.delete_lines(&mut sels);
        assert_eq!(d.rope.to_string(), "a\nccc");

        let mut d = doc("let x =  \n    1;\n\nend");
        let mut sels = vec![Sel::caret(0)];
        d.join_lines(&mut sels);
        assert_eq!(d.rope.to_string(), "let x = 1;\n\nend");
        let mut d = doc("  one\n  two");
        let mut sels = vec![Sel::caret(9)];
        d.insert_line(&mut sels, true);
        assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("  one\n  \n  two", 8));
        d.insert_line(&mut sels, false);
        assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("  one\n  \n  \n  two", 11));
    }

    #[test]
    fn sorts_dedups_and_reverses_lines() {
        let mut d = doc("b\nA\na\nc\nb\n");
        let mut sels = vec![Sel::caret(1)];
        d.sort_lines(&mut sels, false);
        assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("a\nA\nb\nb\nc\n", 1));
        d.sort_lines(&mut sels, true);
        assert_eq!(d.rope.to_string(), "c\nb\nb\nA\na\n");
        d.undo(&mut sels);
        assert_eq!(d.rope.to_string(), "a\nA\nb\nb\nc\n");
        d.delete_duplicate_lines(&mut sels);
        assert_eq!(d.rope.to_string(), "a\nA\nb\nc\n");

        let mut d = doc("3\n2\n1\nz\ny\nx");
        let mut sels = vec![Sel::new(0, 4), Sel::new(6, 9)];
        d.reverse_lines(&mut sels);
        assert_eq!(d.rope.to_string(), "2\n3\n1\ny\nz\nx");
        assert_eq!(sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>(), [(0, 3), (6, 9)]);
        let mut sels = vec![Sel::caret(0), Sel::caret(2)];
        assert!(!d.reverse_lines(&mut sels));
    }

    #[test]
    fn transforms_case() {
        assert_eq!(title_case("hello WORLD, it's o'neil 2nd"), "Hello World, It's O'neil 2nd");
        assert_eq!(snake_case("fooBar XMLHttpRequest v2Beta"), "foo_bar xml_http_request v2_beta");
        assert_eq!(kebab_case("fooBar foo_bar HTTPServer"), "foo-bar foo-bar http-server");
        assert_eq!(camel_case("Foo_bar-baz qux"), "fooBarBazQux");
        assert_eq!(camel_case("HTML_parser"), "HTMLParser");

        let mut d = doc("one two\nthree");
        let mut sels = vec![Sel::caret(1), Sel::caret(2), Sel::new(8, 13)];
        d.transform_case(&mut sels, snake_case);
        assert!(!d.transform_case(&mut sels, snake_case));
        d.transform_case(&mut sels, |t| t.to_uppercase());
        assert_eq!(d.rope.to_string(), "ONE two\nTHREE");
        assert_eq!(sels.iter().map(|s| (s.anchor, s.head)).collect::<Vec<_>>(), [(1, 1), (2, 2), (8, 13)]);
        d.undo(&mut sels);
        assert_eq!(d.rope.to_string(), "one two\nthree");
    }

    #[test]
    fn toggles_block_comments() {
        let mut d = doc("a = b + c;\n  next();");
        let mut sels = vec![Sel::new(4, 9), Sel::caret(15)];
        d.toggle_block_comment(&mut sels, "/*", "*/");
        assert_eq!(d.rope.to_string(), "a = /* b + c */;\n  /* next(); */");
        assert_eq!((sels[0].start(), sels[0].end()), (4, 15));
        d.toggle_block_comment(&mut sels, "/*", "*/");
        assert_eq!(d.rope.to_string(), "a = b + c;\n  next();");
        assert_eq!((sels[0].start(), sels[0].end()), (4, 9));
    }

    #[test]
    fn selects_boxes_occurrences_and_growing_ranges() {
        let d = doc("let a = f(x, [yy, z]);\nlet yy = 1;\nyyy");
        let spans = |sels: &[Sel]| sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>();
        assert_eq!(spans(&d.box_sels((4, 0), (37, 0))), vec![(2, 4), (25, 27), (37, 38)]);
        let mut sels = vec![Sel::caret(15)];
        d.select_all_occurrences(&mut sels);
        assert_eq!(spans(&sels), vec![(14, 16), (27, 29)]);
        let mut sels = vec![Sel::new(14, 16)];
        d.select_all_occurrences(&mut sels);
        assert_eq!(sels.len(), 3);

        assert_eq!(d.enclosing(15, 15), Some((13, 19)));
        let mut s = Sel::caret(15);
        let mut seen = vec![];
        for _ in 0..8 {
            s = d.grow(s);
            seen.push((s.start(), s.end()));
        }
        assert_eq!(seen, vec![(14, 16), (14, 19), (13, 20), (10, 20), (9, 21), (0, 22), (0, 23), (0, 34)]);

        let jump = |at: usize, select: bool| {
            let mut sels = vec![Sel::caret(at)];
            d.to_bracket(&mut sels, select);
            (sels[0].anchor, sels[0].head)
        };
        assert_eq!([jump(9, false), jump(20, false), jump(21, false), jump(15, false), jump(0, false)], [(20, 20), (9, 9), (9, 9), (19, 19), (0, 0)]);
        assert_eq!([jump(15, true), jump(9, true)], [(13, 20), (9, 21)]);
    }

    #[test]
    fn keyboard_box_selection_keeps_its_column_past_short_lines() {
        let d = doc("abcd\nab\nabcdef");
        let pairs = |sels: &[Sel]| sels.iter().map(|s| (s.anchor, s.head)).collect::<Vec<_>>();
        let (mut sels, mut held) = (vec![Sel::caret(1)], None);
        for motion in [Motion::Down, Motion::Right, Motion::Right, Motion::Down] {
            d.column_select(&mut sels, &mut held, motion);
        }
        assert_eq!(pairs(&sels), vec![(1, 3), (6, 7), (9, 11)]);
        for _ in 0..5 {
            d.column_select(&mut sels, &mut held, Motion::Right);
        }
        assert_eq!(held, Some([0, 1, 2, 6]));
        let (mut sels, mut held) = (vec![Sel::new(1, 3), Sel::new(6, 7), Sel::new(9, 11)], None);
        d.column_select(&mut sels, &mut held, Motion::Up);
        assert_eq!(pairs(&sels), vec![(1, 3), (6, 7)]);
        d.column_select(&mut sels, &mut held, Motion::Left);
        assert_eq!(pairs(&sels), vec![(1, 2), (6, 7)]);
    }

    #[test]
    fn puts_a_cursor_at_the_end_of_each_selected_line() {
        let d = doc("ab\ncde\nf\ng");
        let heads = |sels: &[Sel]| sels.iter().map(|s| (s.anchor, s.head)).collect::<Vec<_>>();
        let mut sels = vec![Sel::new(1, 8)];
        d.cursors_to_line_ends(&mut sels);
        assert_eq!(heads(&sels), vec![(2, 2), (6, 6), (8, 8)]);
        let mut sels = vec![Sel::new(0, 7), Sel::caret(9)];
        d.cursors_to_line_ends(&mut sels);
        assert_eq!(heads(&sels), vec![(2, 2), (6, 6)]);
        let mut sels = vec![Sel::caret(4)];
        d.cursors_to_line_ends(&mut sels);
        assert_eq!(heads(&sels), vec![(4, 4)]);
    }

    #[test]
    fn tidies_trailing_whitespace_and_the_final_newline() {
        let mut d = doc("a  \n\tb \t\n  \nc ");
        let mut sels = vec![Sel::caret(14)];
        assert!(d.tidy(&mut sels, true, true, false));
        assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("a\n\tb\n\nc \n", 8));
        assert!(!d.tidy(&mut sels, true, true, false));
        let mut sels = vec![Sel::caret(0)];
        assert!(d.tidy(&mut sels, true, false, false));
        assert_eq!(d.rope.to_string(), "a\n\tb\n\nc\n");
        let mut f = doc("a\n\n\n");
        let mut sels = vec![Sel::caret(4)];
        assert!(!f.tidy(&mut sels, false, true, true));
        let mut sels = vec![Sel::caret(0)];
        assert!(f.tidy(&mut sels, false, true, true));
        assert_eq!(f.rope.to_string(), "a\n");
        assert!(!f.tidy(&mut sels, false, false, true));
    }

    #[test]
    fn detects_and_converts_indentation_and_round_trips_encodings() {
        assert_eq!(doc("a\n  b\n    c\n").detect_indent(), Some((true, 2)));
        assert_eq!(doc("a\n\tb\n\t\tc\n    d").detect_indent(), Some((false, 0)));
        assert_eq!(doc("a\nb").detect_indent(), None);
        assert_eq!(doc("a\n    b(\n      c)\n    d\ne\n").detect_indent(), Some((true, 4)));
        assert_eq!(doc("a\n  b\n    c\n  \ne\n  f\n").detect_indent(), Some((true, 2)));
        assert_eq!(doc("/*\n * a\n */\n").detect_indent(), None);
        let mut d = doc("a\n\tb\n\t  c\n");
        let mut sels = vec![Sel::caret(3)];
        d.convert_indent(&mut sels, true, 4);
        assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("a\n    b\n      c\n", 6));
        d.convert_indent(&mut sels, false, 4);
        assert_eq!(d.rope.to_string(), "a\n\tb\n\t  c\n");

        let path = std::env::temp_dir().join(format!("halo-encoding-test-{}.txt", std::process::id()));
        std::fs::write(&path, [0xFF, 0xFE, b'h', 0, 0xE9, 0, b'\r', 0, b'\n', 0]).unwrap();
        let mut d = Document::load(&path).unwrap();
        assert_eq!((d.rope.to_string().as_str(), d.encoding, d.crlf), ("h\u{e9}\n", Encoding::Utf16Le, true));
        d.encoding = Encoding::Latin1;
        d.crlf = false;
        d.save().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), [b'h', 0xE9, b'\n']);
        assert!(Document::load(&path).unwrap().note.is_some());
        assert_eq!(Document::load_as(&path, Some(Encoding::Latin1)).unwrap().rope.to_string(), "h\u{e9}\n");
        assert_eq!(d.load_again(&path).unwrap().rope.to_string(), "h\u{e9}\n");
        d.apply(&mut vec![Sel::caret(0)], vec![(0, 0, "\u{2019}".into())], Kind::Other, After::Map);
        assert!(d.save().unwrap_err().contains('\u{2019}') && d.is_dirty());
        assert_eq!(std::fs::read(&path).unwrap(), [b'h', 0xE9, b'\n']);
        for encoding in Encoding::ALL {
            assert_eq!(encoding.decode(&encoding.encode("a\u{e9}")), ("a\u{e9}".to_owned(), false));
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn tells_binary_files_from_text_in_every_encoding() {
        let path = Path::new("x.txt");
        let load = |bytes: &[u8]| Document::from_bytes(path, bytes, None, false);
        for encoding in Encoding::ALL {
            let bytes = encoding.encode("caf\u{e9} text\n");
            assert!(Document::from_bytes(path, &bytes, Some(encoding), false).is_some(), "{encoding:?}");
        }
        assert!(load(b"").is_some_and(|d| d.len() == 0));
        assert!(load(b"MZ\0\x01\x02").is_none());
        assert!(load(&[0x80; 200]).is_none());
        assert!(load(b"h\xe9llo").is_some());
        assert!(Document::from_bytes(path, b"MZ\0\x01\x02", None, true).is_some());
        assert!(load(&[0xFF, 0xFE, b'h', 0, b'i', 0]).is_some());
    }

    #[test]
    fn finds_and_resolves_conflicts() {
        let text = "a\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch\nb\n<<<<<<< HEAD\nx\n||||||| base\no\n=======\ny\n>>>>>>> branch";
        let mut d = doc(text);
        let mut sels = vec![Sel::caret(0)];
        assert_eq!(d.conflicts(), [[1, 3, 3, 5], [7, 9, 11, 13]]);
        d.resolve(&mut sels, [7, 9, 11, 13], Take::Both);
        d.resolve(&mut sels, [1, 3, 3, 5], Take::Incoming);
        assert_eq!(d.rope.to_string(), "a\ntheirs\nb\nx\ny\n");
        assert!(d.conflicts().is_empty());
        d.undo(&mut sels);
        assert_eq!(d.conflicts(), [[1, 3, 3, 5]]);
        d.resolve(&mut sels, [1, 3, 3, 5], Take::Current);
        assert_eq!(d.rope.to_string(), "a\nours\nb\nx\ny\n");
    }

    #[test]
    fn mixed_line_endings_follow_the_majority() {
        let crlf = |text: &str| Document::from_bytes(Path::new("a.txt"), text.as_bytes(), None, false).map(|d| (d.crlf, d.rope.to_string())).unwrap();
        assert_eq!(crlf("a\r\nb\nc\n"), (false, "a\nb\nc\n".to_owned()));
        assert_eq!(crlf("a\r\nb\r\nc\n"), (true, "a\nb\nc\n".to_owned()));
    }

    #[test]
    fn crlf_and_bom_round_trip() {
        let path = std::env::temp_dir().join(format!("halo-buffer-test-{}.txt", std::process::id()));
        std::fs::write(&path, "\u{feff}a\r\nb\r\n").unwrap();
        let mut d = Document::load(&path).unwrap();
        assert_eq!(d.rope.to_string(), "a\nb\n");
        let mut sels = vec![Sel::caret(1)];
        d.insert_text(&mut sels, "!");
        d.save().unwrap();
        assert!(!d.is_dirty());
        assert_eq!(std::fs::read(&path).unwrap(), "\u{feff}a!\r\nb\r\n".as_bytes());
        std::fs::remove_file(&path).unwrap();
    }
}
