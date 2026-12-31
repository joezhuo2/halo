mod ai_inline;
pub mod asm;
pub mod bookmarks;
pub mod mark_style;
mod elastic;
pub mod layouts;
mod buffer;
mod chat;
mod clipboard;
mod decor;
pub mod diff;
mod diff_view;
mod disk_watch;
mod emmet;
mod folding;
mod grid;
mod guess;
mod highlight;
mod history_view;
pub mod hotkey_files;
mod hex_view;
mod image_hover;
mod gpu;
mod image_view;
mod intel;
mod jump;
mod layout;
mod learned;
mod prefs;
pub(crate) use prefs::{caret_alpha, caret_wait};
mod load;
mod http;
mod markdown;
mod markdown_edit;
mod markdown_html;
mod math;
mod md_insert;
mod path_complete;
mod md_links;
mod mermaid;
mod merge;
mod merge_view;
mod multi_diff;
mod notebook;
mod notebook_lsp;
mod notebook_view;
mod model_file;
mod model_view;
mod process_view;
pub mod profile;
mod remote_view;
mod open_tabs;
pub use open_tabs::OpenTab;
mod review;
mod rewrap;
mod search_editor;
mod search_edits;
mod share;
pub use share::Peer;
mod stream_view;
mod table_view;
mod snippet;
mod spell;
mod ssr;
mod syntax;
mod line_errors;
mod linked;
mod typography;
pub mod vim;
#[cfg(test)]
mod menu_keys_tests;

use crate::command::{self, Command, Scope};
use crate::git::{Git, LineChange};
use crate::lsp::{self, Lsp};
use crate::settings::{Backup, Settings};
use crate::terminal_links::{Link, Target};
use crate::theme::Theme;
use crate::ui::{self, icons};
use buffer::{After, Kind, Motion, Sel, Take, hidden, is_word, merge_sels};
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, Event, EventFilter, FontId, Id, Key, Layout, PointerButton,
    Pos2, Rect, RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, ViewportCommand, pos2,
    scroll_area::{ScrollBarVisibility, ScrollSource}, vec2,
};
use highlight::{Highlighter, Spans};
use intel::{Intel, Lang, Piece, Queued, Row, from_lsp};
use load::{Content, Place};
pub use table_view::{NULL, quote as quote_field};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub fn configure(settings: &Settings) {
    highlight::configure(&settings.grammars, &settings.associations);
}

pub use buffer::{Document, Encoding, Pattern};
pub use ssr::Structural;
pub use syntax::Grammar;
pub use snippet::{path as snippets_path, reload as reload_snippets, write_sample as write_sample_snippets};
pub use grid::saved_active;
pub use spell::{prepare_user_file as prepare_user_dictionary, reload as reload_user_dictionary, user_path as user_dictionary_path};
pub use highlight::{TODO_TAGS, languages, prime, warm};
pub(crate) use intel::list_popup;

const TAB_H: f32 = 34.0;
const MAX_COLS: usize = 5000;

pub struct EditorStatus {
    pub line: usize,
    pub column: usize,
    pub selected: usize,
    pub cursors: usize,
    pub language: String,
    pub encoding: &'static str,
    pub crlf: bool,
    pub indent: Option<(bool, usize)>,
}

fn indent_unit(buf: &Document, settings: &Settings) -> (bool, usize, String) {
    let settings = settings.of(buf.path.as_deref());
    let (spaces, size) = match buf.indent {
        Some((spaces, size)) => (spaces, if size == 0 { settings.tab_size } else { size }),
        None => (settings.insert_spaces, settings.tab_size),
    };
    (spaces, size, if spaces { " ".repeat(size) } else { "\t".to_owned() })
}

struct Doc {
    buf: Document,
    hl: Highlighter,
    max_cols: (u64, usize),
    conflicts: (u64, Vec<[usize; 4]>),
    lang: Lang,
    folds: Vec<(usize, usize)>,
    ranges: folding::Cache,
    depths: (u64, Vec<u32>),
    secret_lines: Option<(u64, Option<crate::secrets::Kind>, Vec<bool>)>,
    style_cache: mark_style::Cache,
    spell: spell::Cache,
    transient_marks: Vec<mark_style::Mark>,
    virtual_secret: Option<crate::secrets::Kind>,
    search_sources: search_editor::Sources,
    backed: u64,
    stale: bool,
    blame: crate::blame::Blame,
    content: Content,
    top: usize,
    guess: (u64, bool),
    syntax: syntax::Syntax,
    nb: notebook_view::Slot,
    cells: (u64, Vec<usize>),
    share: Option<share::Mark>,
    asm: Option<Box<asm::View>>,
}

impl Doc {
    fn refresh_cells(&mut self) {
        if self.cells.0 != self.buf.version {
            let lines = if crate::python::is_python(self.buf.path.as_deref()) && !self.buf.large { notebook::marker_lines(&self.buf.rope) } else { vec![] };
            self.cells = (self.buf.version, lines);
        }
    }

    fn dirty(&self) -> bool {
        self.buf.is_dirty() || matches!(&self.content, load::Content::Hex(hex) if hex.dirty)
    }
}

#[derive(Default)]
struct Tab {
    doc: u64,
    sels: Vec<Sel>,
    reveal: Option<usize>,
    set_scroll: Option<f32>,
    anchor: (u64, usize, u32, f32),
    lens_lines: Vec<usize>,
    drag_anchor: Option<usize>,
    drag_unit: Option<(u8, usize, usize)>,
    pinned: bool,
    rows: (u64, Vec<u32>),
    preview: bool,
    pair: ((u64, usize), Option<(usize, usize)>),
    stuck: usize,
    scopes: [(u64, usize, Vec<usize>); 2],
    box_anchor: Option<(usize, usize)>,
    col_box: Option<[usize; 4]>,
    carets: Vec<Option<typography::Caret>>,
    snippet: Option<snippet::Session>,
    link: linked::Link,
    grown: Vec<(Vec<Sel>, Vec<Sel>)>,
    trail: Vec<Vec<Sel>>,
    seen: (u64, Vec<Sel>),
    diff: Option<Box<diff_view::DiffTab>>,
    merge: Option<Box<merge_view::MergeTab>>,
    md: Option<Box<markdown::MdTab>>,
    table: Option<Box<table_view::TableView>>,
    zone: Option<usize>,
    drawn: intel::Rows,
}

#[derive(Default)]
struct Group {
    tabs: Vec<Tab>,
    active: usize,
    recent: Vec<u64>,
    used: bool,
    locked: bool,
    zoom: i32,
}

#[derive(Default)]
struct Find {
    open: bool,
    replace: bool,
    query: String,
    with: String,
    case: bool,
    word: bool,
    regex: bool,
    preserve: bool,
    scope: Option<(usize, usize)>,
    error: Option<String>,
    focus: bool,
    matches: Vec<(usize, usize)>,
    key: (u64, u64, String, [bool; 3], Option<(usize, usize)>),
    history: Vec<String>,
    at: Option<usize>,
}

enum TabAction {
    Activate(usize),
    Close(usize),
    Keep(usize),
    CloseOthers(usize),
    CloseAll,
    CloseRight(usize),
    CloseSaved,
    CopyPath(usize),
    CopyRelative(usize),
    Reveal(usize),
    Pin(usize),
    ReopenText(usize),
}

#[derive(Clone, Copy)]
enum DropAt {
    Tab(usize, usize),
    Split(usize, layout::Dir),
}

struct TabFace {
    name: std::sync::Arc<egui::Galley>,
    dirty: bool,
    pinned: bool,
    icon: &'static str,
    tint: Option<Color32>,
    close: u8,
    severity: Option<u8>,
}

impl TabFace {
    fn width(&self) -> f32 {
        self.name.size().x + 66.0 + if self.severity.is_some() { 12.0 } else { 0.0 }
    }

    fn close_rect(r: Rect) -> Rect {
        Rect::from_center_size(pos2(r.right() - 18.0, r.center().y), vec2(20.0, 20.0))
    }

    fn close_at(&self, r: Rect) -> Option<Rect> {
        match self.close {
            1 => Some(Rect::from_center_size(pos2(r.left() + 18.0, r.center().y), vec2(20.0, 20.0))),
            2 if !self.pinned => None,
            _ => Some(Self::close_rect(r)),
        }
    }

    fn paint(&self, p: &egui::Painter, r: Rect, theme: &Theme, active: f32, hover: f32, close_hover: Option<f32>) {
        let shift = if self.close == 1 { 22.0 } else { 0.0 };
        if [icons::TERMINAL_WINDOW, icons::EYE].contains(&self.icon) || !crate::icon_theme::paint(p, pos2(r.left() + 21.0 + shift, r.center().y), 14.0, self.name.text(), crate::icon_theme::Kind::File, 1.0) {
            p.text(pos2(r.left() + 14.0 + shift, r.center().y), Align2::LEFT_CENTER, self.icon, FontId::proportional(ui::LARGE),
                self.tint.unwrap_or(ui::mix(theme.text_dim, theme.accent, active * 0.8)));
        }
        let text_pos = pos2(r.left() + 34.0 + shift, r.center().y - self.name.size().y / 2.0);
        let color = self.severity.map_or(ui::mix(theme.text_dim, theme.text, active.max(hover)), |s| intel::severity_color(theme, s));
        p.galley(text_pos, self.name.clone(), color);
        if let Some(severity) = self.severity {
            p.circle_filled(pos2(text_pos.x + self.name.size().x + 8.0, r.center().y), 3.0, intel::severity_color(theme, severity));
        }
        let close = self.close_at(r).unwrap_or_else(|| Self::close_rect(r));
        if self.close == 2 && !self.pinned {
            if self.dirty {
                p.circle_filled(close.center(), 4.0, ui::mix(theme.text_dim, theme.text, active));
            }
        } else if self.dirty && close_hover.is_none() {
            p.circle_filled(close.center(), 4.0, ui::mix(theme.text_dim, theme.text, active));
        } else if self.pinned || hover.max(active) > 0.0 {
            let ch = close_hover.unwrap_or_default();
            p.rect_filled(close, CornerRadius::same(4), ui::mix(Color32::TRANSPARENT, theme.hover, ch));
            let shown = if self.pinned { 1.0 } else { hover.max(active) };
            let icon = if self.pinned { icons::PUSH_PIN } else { icons::X };
            p.text(close.center(), Align2::CENTER_CENTER, icon, FontId::proportional(ui::NOTE),
                ui::with_alpha(ui::mix(theme.text_dim, theme.text, ch), shown));
        }
    }
}

struct TabDrag {
    group: usize,
    doc: u64,
    grab: egui::Vec2,
    face: TabFace,
}

fn tab_slot(at: usize, pinned: bool, pinned_count: usize, len: usize) -> usize {
    if pinned { at.min(pinned_count) } else { at.clamp(pinned_count, len) }
}

fn tab_layout(tabs: &[(f32, bool)], hidden: Option<usize>, incoming: Option<(f32, bool, f32)>) -> (Option<usize>, Vec<f32>, f32) {
    let mut lefts = Vec::with_capacity(tabs.len());
    let (mut width, mut original_x) = (0.0, 0.0);
    let (mut at, mut pins) = (0, 0);
    for (i, &(w, pinned)) in tabs.iter().enumerate() {
        lefts.push(width);
        if Some(i) != hidden {
            width += w;
            pins += usize::from(pinned);
            if incoming.is_some_and(|(_, _, x)| x > original_x + w * 0.5) {
                at += 1;
            }
        }
        original_x += w;
    }
    let gap = incoming.map(|(w, pinned, _)| {
        let slot = tab_slot(at, pinned, pins, tabs.len() - usize::from(hidden.is_some()));
        for (_, left) in lefts.iter_mut().enumerate().filter(|(i, _)| Some(*i) != hidden).skip(slot) {
            *left += w;
        }
        width += w;
        slot
    });
    (gap, lefts, width)
}

fn tab_rows(tabs: &[(f32, bool)], lefts: &[f32], hidden: Option<usize>, wrap: f32) -> (Vec<(f32, usize)>, Vec<f32>) {
    let mut starts = vec![0.0];
    let spots = tabs.iter().zip(lefts).enumerate().map(|(i, (&(w, _), &left))| {
        let mut x = left - starts[starts.len() - 1];
        if Some(i) != hidden && x > 0.0 && x + w > wrap {
            starts.push(left);
            x = 0.0;
        }
        (x, starts.len() - 1)
    }).collect();
    (spots, starts)
}

pub struct Editors {
    docs: HashMap<u64, Doc>,
    asm: asm::Link,
    next_id: u64,
    untitled: usize,
    groups: Vec<Group>,
    active: usize,
    focused: bool,
    pub escaped: bool,
    want_focus: bool,
    find: Find,
    goto: Option<String>,
    goto_focus: bool,
    closing: Option<(usize, usize)>,
    banner: Option<(String, Option<Instant>)>,
    last_input: f64,
    pub unbacked: bool,
    words: markdown_edit::Words,
    drag: Option<TabDrag>,
    drop: Option<DropAt>,
    pub ai_open: bool,
    pub lsp: Lsp,
    pub marks: crate::debug::Marks,
    pub profile: profile::Shown,
    pub style_marks: mark_style::Files,
    http: crate::http_client::Client,
    pub bookmarks: bookmarks::Bookmarks,
    pub hotkey_files: hotkey_files::HotkeyFiles,
    pub layouts: layouts::Layouts,
    jump: Option<(u64, String, Vec<usize>)>,
    pub tests: crate::testing::Marks,
    root: Option<PathBuf>,
    intel: Intel,
    rewrap: rewrap::Channel,
    closed: Vec<PathBuf>,
    switcher: Option<(usize, usize)>,
    pub(crate) config: Settings,
    pub history: crate::history::Recorder,
    disk_jobs: Vec<(u64, bool)>,
    diffs: diff_view::Diffs,
    review: review::Review,
    merges: merge_view::Merges,
    large_bytes: u64,
    previews: Vec<(usize, u64, markdown::Out)>,
    pub terminals: HashMap<u64, crate::terminal::Terminal>,
    renaming: Option<(u64, String, bool)>,
    grid: grid::Grid,
    searches: Vec<(u64, search_edits::Results)>,
    result_saves: Vec<search_edits::Saving>,
    links: md_links::Links,
    disk_watch: disk_watch::DiskWatch,
    ai: ai_inline::Ai,
    chat: chat::Chat,
    pub vim: vim::Vim,
    pub sql_names: Vec<String>,
    pub remote: HashMap<PathBuf, String>,
    pub held: std::collections::HashSet<PathBuf>,
    pub python: Option<PathBuf>,
    pub python_label: Option<String>,
    pub peers: Vec<Peer>,
    share_saves: Vec<u64>,
}

pub fn clip_history() -> Vec<String> {
    clipboard::history()
}

fn comment_tokens(path: Option<&Path>) -> (&'static str, Option<&'static str>) {
    let ext = path.and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "py" | "sh" | "bash" | "zsh" | "rb" | "toml" | "yaml" | "yml" | "ps1" | "r" | "pl" | "conf" | "ini" | "cfg"
        | "mk" | "env" | "gitignore" => ("#", None),
        "lua" | "sql" | "hs" => ("--", None),
        "html" | "htm" | "xml" | "svg" | "md" | "vue" => ("<!--", Some("-->")),
        "css" => ("/*", Some("*/")),
        "bat" | "cmd" => ("REM", None),
        "tex" => ("%", None),
        "lisp" | "clj" | "el" | "asm" => (";", None),
        _ => ("//", None),
    }
}

fn block_tokens(path: Option<&Path>) -> Option<(&'static str, &'static str)> {
    let ext = path.and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match (ext.as_str(), comment_tokens(path)) {
        ("py", _) => Some(("\"\"\"", "\"\"\"")),
        ("lua", _) => Some(("--[[", "]]")),
        ("hs", _) => Some(("{-", "-}")),
        ("ps1", _) => Some(("<#", "#>")),
        ("sql", _) => Some(("/*", "*/")),
        (_, (open, Some(close))) => Some((open, close)),
        (_, ("//", None)) => Some(("/*", "*/")),
        _ => None,
    }
}

fn emmet_expand(buf: &mut Document, tab: &mut Tab, unit: &str, strict: bool) -> bool {
    let [s] = tab.sels[..] else { return false };
    let ext = buf.path.as_deref().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    // shortcut: Tab expands only in markup files and only known tags, so code is not hijacked, the command expands anywhere
    if !s.is_empty() || (strict && !matches!(ext.as_str(), "html" | "htm" | "vue" | "svelte" | "php")) {
        return false;
    }
    let before = buf.text_of(buf.line_start(buf.line_of(s.head)), s.head);
    let abbr = emmet::abbreviation(&before);
    let Some(body) = emmet::expand(abbr, matches!(ext.as_str(), "jsx" | "tsx"), strict) else { return false };
    tab.snippet = snippet::insert(buf, &mut tab.sels, s.head - abbr.chars().count(), s.head, &body, unit);
    true
}

fn links(text: &str) -> Vec<(usize, usize)> {
    let (mut out, mut from) = (vec![], 0);
    let (mut byte, mut column) = (0, 0);
    while let Some(at) = text[from..].find("http").map(|found| from + found) {
        let rest = &text[at..];
        let scheme = if rest.starts_with("https://") { 8 } else { 7 };
        let end = rest.find(|c: char| c.is_whitespace() || "\"'<>`()[]{}|\\^".contains(c)).unwrap_or(rest.len());
        let len = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']).len();
        if len > scheme && (scheme == 8 || rest.starts_with("http://")) {
            let start = column + text[byte..at].chars().count();
            (byte, column) = (at + len, start + text[at..at + len].chars().count());
            out.push((start, column));
        }
        from = at + len.max(4);
    }
    out
}

fn line_links(ctx: &egui::Context, id: Id, text: &str, dir: Option<&Path>) -> Vec<Link> {
    let (key, want) = (id.with("line_links"), (text.to_owned(), dir.map(Path::to_path_buf)));
    if let Some((_, found)) =ctx.data(|d| d.get_temp::<((String, Option<PathBuf>), Vec<Link>)>(key)).filter(|cached| cached.0 == want) {
        return found;
    }
    let found = crate::terminal_links::find(text, dir, None, Path::is_file);
    ctx.data_mut(|d| d.insert_temp(key, (want, found.clone())));
    found
}

fn notice(text: String) -> Option<(String, Option<Instant>)> {
    Some((text, Some(Instant::now())))
}

fn visible_text(buf: &Document, line: usize) -> String {
    if buf.line_len(line) <= MAX_COLS {
        return buf.line_text(line);
    }
    let start = buf.line_start(line);
    buf.text_of(start, start + MAX_COLS)
}

fn build_rows(buf: &Document, wrap: Option<usize>, folds: &[(usize, usize)], lens: &[(usize, usize)], pads: &[(usize, u32)]) -> Vec<u32> {
    let mut starts = Vec::with_capacity(buf.lines() + 1);
    let (mut at, mut f, mut l, mut hide_to) = (0u32, 0, 0, 0);
    let mut text = wrap.map(|cols| (cols, buf.rope.lines()));
    for line in 0..buf.lines() {
        let slice = text.as_mut().and_then(|(cols, lines)| Some((*cols, lines.next()?)));
        if let Ok(found) = pads.binary_search_by_key(&line, |p| p.0) {
            at += pads[found].1;
        }
        starts.push(at);
        while f < folds.len() && folds[f].0 < line {
            hide_to = hide_to.max(folds[f].1);
            f += 1;
        }
        while l < lens.len() && lens[l].0 < line {
            l += 1;
        }
        if line > 0 && line <= hide_to {
            continue;
        }
        at += (l < lens.len() && lens[l].0 == line) as u32 + 1;
        if let Some((cols, slice)) = slice.filter(|(cols, slice)| slice.len_bytes() * 4 > *cols) {
            buffer::wrap(slice.chars().filter(|c| *c != '\n').take(MAX_COLS), cols, |_| at += 1);
        }
    }
    starts.push(at + pads.iter().filter(|p| p.0 >= buf.lines()).map(|p| p.1).sum::<u32>());
    starts
}

const HTTP_LENS: usize = usize::MAX - 1;
const CELL_LENS: usize = usize::MAX - 2;

fn lens_row(starts: &[u32], lens: &[(usize, usize)], line: usize) -> Option<usize> {
    let found = lens.binary_search_by_key(&line, |row| row.0).ok().map(|at| lens[at].1);
    found.filter(|_| starts[line + 1] > starts[line])
}

fn locate_row(starts: &[u32], lens: &[(usize, usize)], row: usize) -> (usize, Option<usize>, usize) {
    let line = starts[..starts.len() - 1].partition_point(|start| *start as usize <= row).saturating_sub(1);
    match lens_row(starts, lens, line) {
        Some(found) if row == starts[line] as usize => (line, Some(found), 0),
        found => (line, None, row.saturating_sub(starts[line] as usize + found.is_some() as usize)),
    }
}

#[allow(clippy::too_many_arguments)]
fn job(
    text: &str,
    range: std::ops::Range<usize>,
    spans: Option<&Spans>,
    font: &FontId,
    color: Color32,
    over: &[(usize, usize, Color32)],
    inserts: &[(usize, &str, Option<&TextFormat>)],
    hint: &TextFormat,
) -> LayoutJob {
    let spans = spans.filter(|s| !s.is_empty());
    if spans.is_none() && over.is_empty() && inserts.is_empty() {
        return LayoutJob::simple_singleline(text[range].to_owned(), font.clone(), color);
    }
    let mut cuts = vec![range.start, range.end];
    let mut base: Vec<(usize, Color32)> = vec![];
    let mut at = 0;
    for (len, c) in spans.into_iter().flat_map(|s| s.iter()) {
        at = (at + len).min(text.len());
        base.push((at, *c));
        cuts.push(at);
    }
    cuts.extend(over.iter().flat_map(|o| [o.0, o.1]));
    cuts.extend(inserts.iter().map(|i| i.0));
    cuts.retain(|cut| range.contains(cut) || *cut == range.end);
    cuts.retain(|cut| text.is_char_boundary(*cut));
    cuts.sort_unstable();
    cuts.dedup();
    let mut job = LayoutJob::default();
    let swatch = TextFormat { color: Color32::TRANSPARENT, background: Color32::TRANSPARENT, ..hint.clone() };
    let format = |(_, label, own): (usize, &str, Option<&TextFormat>)| if label == decor::SWATCH { swatch.clone() } else { own.unwrap_or(hint).clone() };
    let (mut b, mut o, mut i) = (0, 0, 0);
    for pair in cuts.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        while i < inserts.len() && inserts[i].0 <= from {
            job.append(inserts[i].1, 0.0, format(inserts[i]));
            i += 1;
        }
        while b < base.len() && base[b].0 <= from {
            b += 1;
        }
        while o < over.len() && over[o].1 <= from {
            o += 1;
        }
        let shade = match over.get(o) {
            Some(found) if found.0 <= from => found.2,
            _ => base.get(b).map_or(color, |span| span.1),
        };
        let solid = Color32::from_rgb(shade.r(), shade.g(), shade.b());
        let look = match shade.a() {
            highlight::KEYWORD => TextFormat { background: ui::with_alpha(solid, 0.18), ..TextFormat::simple(font.clone(), solid) },
            highlight::STRUCK => TextFormat { strikethrough: Stroke::new(1.0, solid), ..TextFormat::simple(font.clone(), solid) },
            _ => TextFormat::simple(font.clone(), shade),
        };
        job.append(&text[from..to], 0.0, look);
    }
    for insert in &inserts[i..] {
        job.append(insert.1, 0.0, format(*insert));
    }
    job
}

fn evict(buf: &Document, folds: &[(usize, usize)], sels: &mut Vec<Sel>) {
    for s in sels.iter_mut() {
        if let Some(fold) = hidden(folds, buf.line_of(s.head.min(buf.len()))) {
            *s = Sel::caret(buf.line_end(folds[fold].0));
        }
    }
    merge_sels(sels);
}

fn grow(tab: &mut Tab, mut wider: Vec<Sel>) {
    if tab.grown.last().is_some_and(|step| !buffer::same(&step.1, &tab.sels)) {
        tab.grown.clear();
    }
    merge_sels(&mut wider);
    tab.grown.push((std::mem::replace(&mut tab.sels, wider.clone()), wider));
}

fn fold_command(doc: &mut Doc, tab: &mut Tab, cmd: &Command) {
    let Doc { buf, lang, folds, ranges, .. } = doc;
    let ranges = folding::cached(buf, lang, ranges);
    buf.clamp(&mut tab.sels);
    let lines: Vec<usize> = tab.sels.iter().map(|s| buf.line_of(s.head)).collect();
    let spans = || ranges.iter().map(|r| (r.0, r.1));
    match cmd {
        Command::Fold => {
            let found: Vec<_> = lines.iter().filter_map(|line| folding::innermost(spans().filter(|r| !folds.contains(r)), *line)).collect();
            folds.extend(found);
        }
        Command::Unfold => folds.retain(|f| !lines.iter().any(|line| f.0 <= *line && *line <= f.1)),
        Command::FoldAll => *folds = spans().collect(),
        Command::FoldLevel(level) => folds.extend(folding::at_level(ranges, *level as usize, &lines)),
        Command::FoldRecursively | Command::UnfoldRecursively => {
            for line in &lines {
                folding::recursive(ranges, folds, *line, *cmd == Command::FoldRecursively);
            }
        }
        Command::FoldAllBlockComments => folds.extend(ranges.iter().filter(|r| r.2 == lsp::FoldKind::Comment).map(|r| (r.0, r.1))),
        _ => folds.clear(),
    }
    folds.sort_unstable();
    folds.dedup();
    evict(buf, folds, &mut tab.sels);
    tab.reveal = tab.sels.first().map(|s| s.head);
}

#[allow(clippy::too_many_arguments)]
fn settle(
    buf: &mut Document,
    hl: &mut Highlighter,
    lang: &mut Lang,
    lsp: &mut Lsp,
    folds: &mut Vec<(usize, usize)>,
    ranges: &mut folding::Cache,
) -> Option<(usize, isize)> {
    let line = buf.dirty_from.take()?;
    hl.invalidate(line);
    let hints = lang.moved_hints(buf);
    let delta = lang.edited(line, buf.lines());
    if let Some(hints) = hints {
        (lang.hints, lang.hints_at) = (hints, buf.version);
    }
    if delta != 0 {
        ranges.0 = None;
    }
    let ranges = folding::cached(buf, lang, ranges);
    folds.retain_mut(|f| {
        let touched = f.0 <= line && line <= f.1;
        if f.0 > line {
            *f = ((f.0 as isize + delta).max(0) as usize, (f.1 as isize + delta).max(0) as usize);
        }
        !touched && ranges.binary_search_by_key(&f.0, |r| r.0).is_ok_and(|at| ranges[at].1 == f.1)
    });
    if let Some(path) = &buf.path {
        lsp.shift_diagnostics(path, line, delta);
    }
    Some((line, delta))
}

#[allow(clippy::too_many_arguments)]
fn handle_event(
    buf: &mut Document,
    tab: &mut Tab,
    event: &Event,
    settings: &Settings,
    page: usize,
    wrap: Option<usize>,
    folds: &[(usize, usize)],
) -> bool {
    let (spaces, size, unit) = indent_unit(buf, settings);
    let sels = &mut tab.sels;
    let typing = matches!(event, Event::Text(_) | Event::Paste(_) | Event::Key { key: Key::Tab | Key::Delete, pressed: true, .. });
    if typing {
        buf.fill_virtual(sels, (!spaces).then_some(size));
    }
    if let Event::Key { key: Key::Backspace, pressed: true, .. } = event
        && sels.iter().any(|s| s.virt > 0)
    {
        sels.iter_mut().for_each(|s| s.virt = s.virt.saturating_sub(1));
        return true;
    }
    match event {
        Event::Text(text) => {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => {
                    let pairs = if matches!(c, '"' | '\'' | '`') { settings.auto_close_quotes } else { settings.auto_close };
                    buf.type_char(sels, c, pairs, settings.auto_surround)
                }
                _ => buf.insert_text(sels, text),
            };
        }
        Event::Cut => { buf.cut(sels); }
        Event::Paste(text) => {
            buf.insert_text(sels, &text.replace("\r\n", "\n").replace('\r', "\n"));
        }
        Event::Key { key, pressed: true, modifiers, .. } => {
            let (extend, word) = (modifiers.shift, modifiers.command);
            let motion = match key {
                Key::ArrowLeft => Some(if word { Motion::WordLeft } else { Motion::Left }),
                Key::ArrowRight => Some(if word { Motion::WordRight } else { Motion::Right }),
                Key::ArrowUp => Some(Motion::Up),
                Key::ArrowDown => Some(Motion::Down),
                Key::Home => Some(if word { Motion::DocStart } else { Motion::Home }),
                Key::End => Some(if word { Motion::DocEnd } else { Motion::End }),
                Key::PageUp => Some(Motion::PageUp(page)),
                Key::PageDown => Some(Motion::PageDown(page)),
                _ => None,
            };
            if let Some(motion) = motion {
                match motion {
                    Motion::Up | Motion::Down | Motion::PageUp(_) | Motion::PageDown(_) if wrap.is_some() || !folds.is_empty() => {
                        let count = if matches!(motion, Motion::Up | Motion::Down) { 1 } else { page };
                        buf.move_rows(sels, matches!(motion, Motion::Down | Motion::PageDown(_)), count, extend, wrap, folds);
                    }
                    _ => buf.move_sels(sels, motion, extend),
                }
                return true;
            }
            match key {
                Key::Enter => buf.newline(sels, &unit, &settings.auto_indent),
                Key::Tab if modifiers.shift => buf.outdent(sels, size),
                Key::Tab => buf.tab(sels, size, spaces),
                Key::Backspace => buf.backspace(sels, word, settings.auto_close),
                Key::Delete => buf.delete(sels, word),
                Key::Escape => {
                    let first = sels[0];
                    *sels = vec![Sel::caret(first.head)];
                    true
                }
                _ => return false,
            };
        }
        _ => return false,
    }
    true
}

impl Editors {
    pub fn new() -> Self {
        Self {
            docs: HashMap::new(),
            asm: Default::default(),
            next_id: 1,
            untitled: 0,
            groups: vec![Group::default()],
            active: 0,
            focused: false,
            escaped: false,
            want_focus: false,
            find: Find::default(),
            goto: None,
            goto_focus: false,
            closing: None,
            banner: None,
            last_input: 0.0,
            unbacked: false,
            words: Default::default(),
            drag: None,
            drop: None,
            ai_open: false,
            lsp: Lsp::default(),
            marks: Default::default(),
            profile: Default::default(),
            style_marks: Default::default(),
            http: Default::default(),
            bookmarks: Default::default(),
            hotkey_files: Default::default(),
            layouts: Default::default(),
            jump: None,
            vim: vim::Vim::default(),
            sql_names: vec![],
            remote: HashMap::new(),
            held: Default::default(),
            python: None,
            python_label: None,
            peers: vec![],
            share_saves: vec![],
            tests: Default::default(),
            root: None,
            intel: Intel::default(),
            rewrap: std::sync::mpsc::channel(),
            closed: vec![],
            switcher: None,
            config: Settings::default(),
            history: Default::default(),
            disk_jobs: vec![],
            diffs: Default::default(),
            review: Default::default(),
            merges: Default::default(),
            large_bytes: 20 << 20,
            previews: vec![],
            terminals: HashMap::new(),
            renaming: None,
            grid: Default::default(),
            searches: vec![],
            result_saves: vec![],
            links: Default::default(),
            disk_watch: Default::default(),
            ai: Default::default(),
            chat: Default::default(),
        }
    }

    pub fn add_terminal(&mut self, terminal: crate::terminal::Terminal) {
        let id = self.next_id;
        self.next_id += 1;
        self.terminals.insert(id, terminal);
        self.add_tab(id, vec![]);
    }

    pub fn active_terminal(&mut self) -> Option<&mut crate::terminal::Terminal> {
        let (g, t) = self.active_tab()?;
        self.terminals.get_mut(&self.groups[g].tabs[t].doc)
    }

    pub fn take_terminal(&mut self) -> Option<crate::terminal::Terminal> {
        let (g, t) = self.active_tab()?;
        let terminal = self.terminals.remove(&self.groups[g].tabs[t].doc)?;
        self.close_tab(g, t);
        Some(terminal)
    }

    pub fn terminal_tabs(&self) -> Vec<(usize, usize, bool, &crate::terminal::Terminal)> {
        let tabs = self.groups.iter().enumerate().flat_map(|(g, group)| group.tabs.iter().enumerate().map(move |(t, tab)| (g, t, g == self.active && t == group.active, tab.doc)));
        tabs.filter_map(|(g, t, active, doc)| Some((g, t, active, self.terminals.get(&doc)?))).collect()
    }

    pub fn insert_terminal(&mut self, (g, t): (usize, usize), active: bool, terminal: crate::terminal::Terminal) {
        let (g, was, focus) = (g.min(self.groups.len().saturating_sub(1)), self.active, self.want_focus);
        let old = self.groups.get(g).map_or(0, |group| group.active);
        let locked = std::mem::take(&mut self.groups[g].locked);
        self.active = g;
        self.add_terminal(terminal);
        self.groups[g].locked = locked;
        let group = &mut self.groups[self.active];
        if let Some(tab) = group.tabs.pop() {
            let at = t.min(group.tabs.len());
            group.tabs.insert(at, tab);
            group.active = if active { at } else { old + usize::from(old >= at && group.tabs.len() > 1) };
        }
        if !active {
            (self.active, self.want_focus) = (was, focus);
        }
    }

    pub fn terminal_focused(&self) -> bool {
        self.focused && self.active_tab().is_some_and(|(g, t)| self.terminals.contains_key(&self.groups[g].tabs[t].doc))
    }

    fn active_tab(&self) -> Option<(usize, usize)> {
        let g = self.active.min(self.groups.len().checked_sub(1)?);
        let group = &self.groups[g];
        (!group.tabs.is_empty()).then(|| (g, group.active.min(group.tabs.len() - 1)))
    }

    pub fn undo_choices(&mut self) -> Vec<crate::search::Choice> {
        let states = self.with_active(|buf, _| buf.undo_states()).unwrap_or_default();
        let item = |s: buffer::UndoState| {
            let mark = if s.current { "● " } else { "" };
            let when = if s.id == 0 { String::new() } else { crate::history::age(s.time) };
            (format!("{}{mark}{}", "    ".repeat(s.depth), s.label), when, Command::UndoGoto(s.id))
        };
        if states.len() < 2 { vec![] } else { states.into_iter().map(item).collect() }
    }

    fn with_active<R>(&mut self, f: impl FnOnce(&mut Document, &mut Tab) -> R) -> Option<R> {
        let (g, t) = self.active_tab()?;
        let tab = &mut self.groups[g].tabs[t];
        let doc = self.docs.get_mut(&tab.doc).filter(|_| tab.md.is_none())?;
        doc.buf.clamp(&mut tab.sels);
        let result = f(&mut doc.buf, tab);
        tab.reveal = tab.sels.last().map(|s| s.head);
        Some(result)
    }

    fn insert_doc(&mut self, mut buf: Document) -> u64 {
        buf.large = buf.rope.len_bytes() as u64 > self.large_bytes;
        let id = self.next_id;
        self.next_id += 1;
        if let Some(note) = &buf.note {
            self.banner = Some((note.clone(), None));
        }
        let hl = Highlighter::new(buf.path.as_deref().filter(|_| !buf.large), &buf.rope);
        self.docs.insert(id, Doc { buf, hl, max_cols: (0, 0), conflicts: (0, vec![]), lang: Lang::default(), folds: vec![], ranges: (None, vec![]), depths: (0, vec![]), secret_lines: None, style_cache: Default::default(), spell: Default::default(), nb: Default::default(), cells: (u64::MAX, vec![]), share: None , transient_marks: vec![], virtual_secret: None, search_sources: Default::default(), backed: 0, stale: false, blame: Default::default(), content: Content::Text, top: 0, guess: (u64::MAX, false), syntax: Default::default(), asm: None });
        id
    }

    fn add_tab(&mut self, doc: u64, sels: Vec<Sel>) {
        self.active = self.active.min(self.groups.len() - 1);
        self.avoid_locked();
        let group = &mut self.groups[self.active];
        group.tabs.push(Tab { doc, sels, ..Default::default() });
        group.active = group.tabs.len() - 1;
        group.used = true;
        self.want_focus = true;
    }

    pub fn open(&mut self, path: &Path) {
        if let Some(id) = self.cells_doc(path) {
            self.intel.cell_jump = Some(id);
            return self.show_doc(id, false);
        }
        if self.active_path().as_deref() != Some(path) {
            self.remember();
        }
        self.open_as(path, true);
    }

    pub fn open_kept(&mut self, path: &Path) {
        self.open_as(path, false);
    }

    pub fn open_restored(&mut self, path: &Path) {
        if self.find_doc(path).is_some() {
            return self.open_kept(path);
        }
        self.active = self.active.min(self.groups.len() - 1);
        let id = self.insert_deferred(path);
        self.place(id, false);
    }

    fn open_as(&mut self, path: &Path, preview: bool) {
        self.active = self.active.min(self.groups.len() - 1);
        if let Some(id) = self.find_doc(path) {
            return self.show_doc(id, true);
        }
        let id = self.insert_pending(path);
        self.place(id, preview);
    }

    fn place(&mut self, id: u64, preview: bool) {
        let preview = preview && self.config.enable_preview;
        self.avoid_locked();
        let group = &mut self.groups[self.active];
        let clean = |tab: &Tab| tab.preview && !self.docs.get(&tab.doc).is_some_and(Doc::dirty);
        let Some(at) = group.tabs.iter().position(clean).filter(|_| preview) else {
            self.add_tab(id, vec![Sel::caret(0)]);
            self.groups[self.active].tabs.last_mut().into_iter().for_each(|tab| tab.preview = preview);
            return;
        };
        let fresh = Tab { doc: id, sels: vec![Sel::caret(0)], preview: true, ..Default::default() };
        let old = std::mem::replace(&mut group.tabs[at], fresh).doc;
        group.active = at;
        self.want_focus = true;
        self.drop_doc(old);
    }

    fn drop_doc(&mut self, doc: u64) {
        if self.references(doc) == 0 {
            self.terminals.remove(&doc);
            self.vim.forget(doc);
        }
        if self.references(doc) == 0
            && let Some(path) = self.docs.remove(&doc).inspect(|d| if self.config.persistent_undo { d.buf.write_undo() }).and_then(|d| d.buf.path)
        {
            self.lsp.close(&path);
            self.closed.retain(|p| *p != path);
            self.closed.push(path);
            let extra = self.closed.len().saturating_sub(30);
            self.closed.drain(..extra);
        }
    }

    fn recent_order(&self, g: usize) -> Vec<u64> {
        let Some(group) = self.groups.get(g) else { return vec![] };
        let open = |doc: &u64| group.tabs.iter().any(|tab| tab.doc == *doc);
        let mut order: Vec<u64> = group.recent.iter().copied().filter(open).collect();
        let rest: Vec<u64> = group.tabs.iter().map(|tab| tab.doc).filter(|doc| !order.contains(doc)).collect();
        order.extend(rest);
        order
    }

    fn show_doc(&mut self, id: u64, preview: bool) {
        let group = &mut self.groups[self.active];
        match group.tabs.iter().position(|t| t.doc == id && t.diff.is_none() && t.md.is_none()) {
            Some(t) => {
                group.active = t;
                self.want_focus = true;
            }
            None => self.place(id, preview),
        }
    }

    pub fn replace_in(&mut self, path: &Path, mut edits: impl FnMut(&Document) -> Vec<(usize, usize, String)>) -> Result<usize, String> {
        let mut replace = |buf: &mut Document, sels: &mut Vec<Sel>| {
            let edits = edits(buf);
            let count = edits.len();
            buf.replace(sels, edits);
            count
        };
        let Some(id) = self.find_doc(path).inspect(|id| self.load_now(*id)) else {
            let mut buf = Document::load(path)?;
            if let Some(note) = &buf.note {
                return Err(format!("{} was left as it is. {note}", buf.title));
            }
            let count = replace(&mut buf, &mut vec![Sel::caret(0)]);
            if count > 0 {
                let bytes = buf.save()?;
                self.history.save(path, bytes, buf.encoding);
            }
            return Ok(count);
        };
        let Some(doc) = self.docs.get_mut(&id) else { return Ok(0) };
        if !doc.content.is_text() || doc.buf.read_only || doc.buf.note.is_some() {
            return Err(format!("{} was left as it is: Halo cannot edit it safely.", doc.buf.title));
        }
        let clean = !doc.buf.is_dirty();
        let count = match self.groups.iter_mut().flat_map(|group| &mut group.tabs).find(|tab| tab.doc == id) {
            Some(tab) => replace(&mut doc.buf, &mut tab.sels),
            None => replace(&mut doc.buf, &mut vec![Sel::caret(0)]),
        };
        if clean && count > 0 {
            self.save_doc(id, false);
        }
        Ok(count)
    }

    pub fn open_untitled(&mut self, text: &str) {
        self.untitled += 1;
        let id = self.insert_doc(Document::from_text(text, format!("Untitled-{}", self.untitled)));
        self.add_tab(id, vec![Sel::caret(0)]);
    }

    pub fn open_text(&mut self, title: &str, text: &str, syntax: Option<&Path>) {
        self.open_text_as(title, text, syntax, true);
    }

    fn open_text_as(&mut self, title: &str, text: &str, syntax: Option<&Path>, preview: bool) {
        self.active = self.active.min(self.groups.len() - 1);
        let text = if text.is_empty() { "No differences.\n".to_owned() } else { text.replace("\r\n", "\n") };
        let mut buf = Document::from_text(&text, title.to_owned());
        buf.read_only = true;
        let existing = self.docs.iter().find(|(_, d)| d.buf.read_only && d.buf.title == title).map(|(id, _)| *id);
        let id = existing.unwrap_or_else(|| self.insert_doc(Document::from_text("", String::new())));
        if let Some(doc) = self.docs.get_mut(&id) {
            doc.virtual_secret = syntax.and_then(crate::secrets::kind);
            doc.hl = Highlighter::new(syntax, &buf.rope);
            doc.max_cols = (0, 0);
            doc.buf = buf;
        }
        self.show_doc(id, preview);
    }

    pub fn open_table(&mut self, title: &str, text: &str) {
        let from = self.active.min(self.groups.len() - 1);
        let shown = self.text_doc(title).and_then(|id| self.groups.iter().position(|g| g.tabs.iter().any(|t| t.doc == id)));
        self.active = shown.unwrap_or_else(|| self.neighbor(from, layout::Dir::Down).unwrap_or_else(|| self.split_group(from, layout::Dir::Down)));
        self.open_text(title, text, None);
        if let Some((g, t)) = self.active_tab() {
            self.groups[g].tabs[t].table = Some(Box::default());
        }
        self.active = from;
    }

    pub fn sql_source(&self) -> Option<(Option<PathBuf>, String, String, usize, usize)> {
        let (g, t) = self.active_tab()?;
        let tab = &self.groups[g].tabs[t];
        let doc = self.docs.get(&tab.doc).filter(|d| d.content.is_text() && tab.table.is_none())?;
        let sql = doc.buf.path.as_deref().and_then(Path::extension).is_some_and(|e| e.eq_ignore_ascii_case("sql")) || doc.hl.language == "SQL";
        let sel = tab.sels.first().filter(|_| sql)?;
        let byte = |c: usize| doc.buf.rope.char_to_byte(c.min(doc.buf.len()));
        Some((doc.buf.path.clone(), doc.buf.title.clone(), doc.buf.rope.to_string(), byte(sel.start()), byte(sel.end())))
    }

    pub fn open_multi_diff(&mut self, title: &str, args: &[String], top: &Path, ctx: &egui::Context) {
        self.open_text(title, " ", None);
        let view = multi_diff::MultiDiff::load(title, top.to_path_buf(), args.to_vec(), ctx);
        if let Some(doc) = self.text_doc(title).and_then(|id| self.docs.get_mut(&id)) {
            doc.content = Content::Multi(Box::new(view));
        }
    }

    pub fn open_remote_repository(&mut self) {
        self.open_text("GitHub Repository", " ", None);
        if let Some(doc) = self.text_doc("GitHub Repository").and_then(|id| self.docs.get_mut(&id)) {
            doc.content = Content::Remote(Box::new(remote_view::RemoteView::new()));
        }
    }

    pub fn open_process_explorer(&mut self, ctx: &egui::Context) {
        self.open_text("Process Explorer", " ", None);
        if let Some(doc) = self.text_doc("Process Explorer").and_then(|id| self.docs.get_mut(&id)) {
            doc.content = Content::Procs(Box::new(process_view::ProcessView::open(ctx)));
        }
    }

    pub fn open_array(&mut self, view: crate::debug::ArrayView) {
        let title = view.title();
        if self.text_doc(&title).is_none() {
            self.open_text_as(&title, " ", None, false);
        }
        let Some(id) = self.text_doc(&title) else { return };
        if let Some(doc) = self.docs.get_mut(&id).filter(|d| !matches!(d.content, Content::Array(_))) {
            doc.content = Content::Array(Box::new(view));
        }
        self.show_doc(id, false);
    }

    pub fn arrays(&mut self) -> impl Iterator<Item = &mut crate::debug::ArrayView> {
        self.docs.values_mut().filter_map(|doc| match &mut doc.content {
            Content::Array(view) => Some(&mut **view),
            _ => None,
        })
    }

    fn text_doc(&self, title: &str) -> Option<u64> {
        self.docs.iter().find(|(_, d)| d.buf.read_only && d.buf.path.is_none() && d.buf.title == title).map(|(id, _)| *id)
    }

    pub fn text_view(&self, title: &str) -> Option<bool> {
        let id = self.text_doc(title)?;
        Some(self.focused && self.active_tab().is_some_and(|(g, t)| self.groups[g].tabs[t].doc == id))
    }

    pub fn show_text(&mut self, title: &str, text: &str, line: Option<usize>, focus: bool) {
        match self.text_doc(title) {
            _ if focus => self.open_text(title, text, None),
            Some(id) => {
                let doc = self.docs.get_mut(&id).unwrap();
                doc.buf = Document::from_text(text, title.to_owned());
                doc.buf.read_only = true;
                doc.hl = Highlighter::new(None, &doc.buf.rope);
                doc.max_cols = (0, 0);
            }
            None => return,
        }
        let Some(id) = self.text_doc(title) else { return };
        let doc = &self.docs[&id];
        for tab in self.groups.iter_mut().flat_map(|g| &mut g.tabs).filter(|t| t.doc == id) {
            match line {
                Some(line) => {
                    tab.sels = vec![Sel::caret(doc.buf.rope.line_to_char(line.min(doc.buf.rope.len_lines() - 1)))];
                    tab.reveal = Some(tab.sels[0].head);
                }
                None => doc.buf.clamp(&mut tab.sels),
            }
        }
    }

    fn references(&self, doc: u64) -> usize {
        self.groups.iter().flat_map(|g| &g.tabs).filter(|t| t.doc == doc).count()
    }

    fn close_tab(&mut self, g: usize, t: usize) {
        let Some(group) = self.groups.get_mut(g) else { return };
        if t >= group.tabs.len() {
            return;
        }
        let doc = group.tabs.remove(t).doc;
        if group.active >= t && group.active > 0 {
            group.active -= 1;
        }
        if self.references(doc) == 0
            && let Some(terminal) = self.terminals.get(&doc)
        {
            terminal.kill();
        }
        self.drop_doc(doc);
        self.want_focus = true;
    }

    fn place_tab(&mut self, (sg, st): (usize, usize), tg: usize, at: usize) {
        let tab = self.groups[sg].tabs.remove(st);
        let source = &mut self.groups[sg];
        if source.active >= st && source.active > 0 {
            source.active -= 1;
        }
        let group = &mut self.groups[tg];
        group.tabs.retain(|t| t.doc != tab.doc || t.diff.is_some() != tab.diff.is_some() || t.md.is_some() != tab.md.is_some());
        let pinned = group.tabs.iter().filter(|t| t.pinned).count();
        let at = tab_slot(at, tab.pinned, pinned, group.tabs.len());
        group.tabs.insert(at, tab);
        group.active = at;
        group.used = true;
        self.active = tg;
        self.want_focus = true;
    }

    fn drop_tab(&mut self, (sg, st): (usize, usize), at: DropAt) {
        if self.groups.get(sg).is_none_or(|group| st >= group.tabs.len()) {
            return;
        }
        match at {
            DropAt::Tab(g, index) => self.place_tab((sg, st), g, index),
            DropAt::Split(g, dir) => {
                let at = self.split_group(g, dir);
                self.place_tab((sg, st), at, 0);
            }
        }
    }

    fn request_close(&mut self, g: usize, t: usize) {
        let Some(doc) = self.groups.get(g).and_then(|group| group.tabs.get(t)).map(|tab| tab.doc) else { return };
        let dirty = self.docs.get(&doc).is_some_and(Doc::dirty);
        if dirty && self.references(doc) == 1 {
            self.closing = Some((g, t));
        } else {
            self.close_tab(g, t);
        }
    }

    fn close_right(&mut self, g: usize, t: usize) {
        for i in (t + 1..self.groups[g].tabs.len()).rev() {
            let tab = &self.groups[g].tabs[i];
            if !tab.pinned && (!self.docs.get(&tab.doc).is_some_and(Doc::dirty) || self.references(tab.doc) > 1) {
                self.close_tab(g, i);
            }
        }
        if self.closing.is_none() {
            self.closing = (t + 1..self.groups[g].tabs.len()).find(|i| !self.groups[g].tabs[*i].pinned).map(|i| (g, i));
        }
    }

    fn close_saved(&mut self, g: usize) {
        for i in (0..self.groups[g].tabs.len()).rev() {
            let tab = &self.groups[g].tabs[i];
            if !tab.pinned && !self.docs.get(&tab.doc).is_some_and(Doc::dirty) {
                self.close_tab(g, i);
            }
        }
    }

    fn copy_path(&self, g: usize, t: usize, relative: bool, ctx: &egui::Context) {
        let Some(path) = self.docs.get(&self.groups[g].tabs[t].doc).and_then(|doc| doc.buf.path.as_ref()) else { return };
        let workspace = crate::workspace::current();
        let inside = workspace.owner_path(path).and_then(|root| path.strip_prefix(&root).ok().map(|p| p.to_string_lossy().replace('\\', "/")));
        ctx.copy_text(inside.filter(|_| relative).unwrap_or_else(|| path.to_string_lossy().into_owned()));
    }

    fn save_doc(&mut self, id: u64, ask: bool) -> bool {
        if let Some(load::Content::Hex(hex)) = self.docs.get_mut(&id).map(|d| &mut d.content) {
            return match hex.save() {
                Ok(()) => true,
                Err(error) => {
                    self.banner = Some((error, None));
                    false
                }
            };
        }
        if !ask && let Some(saved) = self.save_results_now(id) {
            return saved;
        }
        let Some(doc) = self.docs.get_mut(&id).filter(|d| d.content.is_text()) else { return false };
        if doc.buf.path.is_none() || ask {
            let mut dialog = rfd::FileDialog::new().set_file_name(search_editor::file_name(&doc.buf).unwrap_or_else(|| doc.buf.title.clone()));
            if let Some(dir) = doc.buf.path.as_ref().and_then(|p| p.parent()) {
                dialog = dialog.set_directory(dir);
            }
            let Some(path) = dialog.save_file() else { return false };
            doc.hl = Highlighter::new(Some(&path), &doc.buf.rope);
            if !doc.transient_marks.is_empty() {
                self.style_marks.insert(path.clone(), std::mem::take(&mut doc.transient_marks));
            } else if let Some(list) = doc.buf.path.as_ref().and_then(|p| self.style_marks.get(p)).cloned() {
                self.style_marks.insert(path.clone(), list);
            }
            if let Some(old) = doc.buf.path.replace(path) {
                self.lsp.close(&old);
            }
            doc.lang = Lang::default();
        }
        if !ask && doc.buf.disk_changed() {
            doc.stale = true;
            return false;
        }
        doc.stale = false;
        let tidy = self.config.of(doc.buf.path.as_deref());
        let ec = &doc.buf.editorconfig;
        let (trim, newline, final_newlines) = (ec.trim.unwrap_or(tidy.trim_trailing_whitespace), ec.final_newline.unwrap_or(tidy.insert_final_newline), tidy.trim_final_newlines);
        let mut none = vec![];
        let sels = self.groups.iter_mut().flat_map(|group| &mut group.tabs).find(|tab| tab.doc == id).map_or(&mut none, |tab| &mut tab.sels);
        if tidy.markdown_toc_update_on_save && doc.hl.language == "Markdown" && !doc.buf.read_only {
            markdown_edit::update_toc(&mut doc.buf, sels, &tidy.markdown_toc_levels);
        }
        if !doc.buf.has_results() {
            doc.buf.tidy(sels, trim, newline, final_newlines);
        }
        if let Some((_, mark)) = self.intel.squash.filter(|s| s.0 == id) {
            doc.buf.squash(mark);
        }
        match doc.buf.save() {
            Ok(bytes) => {
                doc.blame.refresh();
                if self.config.persistent_undo {
                    doc.buf.write_undo();
                }
                if !doc.buf.large {
                    self.history.save(doc.buf.path.as_deref().unwrap(), bytes, doc.buf.encoding);
                }
                self.lsp.save(doc.buf.path.as_deref().unwrap_or(Path::new("")));
                self.intel.saved_files.extend(doc.buf.path.clone());
                let saved = doc.buf.path.clone();
                self.groups.iter_mut().flat_map(|group| &mut group.tabs).filter(|tab| tab.doc == id).for_each(|tab| tab.preview = false);
                if let Some(path) = saved {
                    self.assembly_saved(&path);
                }
                true
            }
            Err(error) => {
                self.banner = Some((error, None));
                false
            }
        }
    }

    fn dirty_saved(&self) -> Vec<u64> {
        self.docs.iter().filter(|(_, d)| d.dirty() && d.buf.path.is_some()).map(|(id, _)| *id).collect()
    }

    pub fn save_untitled(&mut self) {
        let ids: Vec<u64> = self.docs.iter().filter(|(_, d)| d.dirty() && d.buf.path.is_none() && !d.buf.read_only).map(|(id, _)| *id).collect();
        for id in ids {
            if !self.save_doc(id, false) {
                break;
            }
        }
    }

    pub fn auto_save(&mut self, settings: &Settings, ctx: &egui::Context) {
        let held = |doc: &Doc| doc.buf.has_results() || doc.buf.path.as_ref().is_some_and(|p| self.held.contains(p));
        let ids: Vec<u64> = self.dirty_saved().into_iter().filter(|id| !self.docs.get(id).is_some_and(held)).collect();
        for id in ids {
            if !self.save_participants(id, false, settings, ctx) {
                self.save_doc(id, false);
            }
        }
    }

    fn open_find(&mut self, replace: bool) {
        let selected = self
            .with_active(|buf, tab| {
                let s = tab.sels[0];
                (!s.is_empty() && buf.line_of(s.start()) == buf.line_of(s.end())).then(|| buf.text_of(s.start(), s.end()))
            })
            .flatten();
        if let Some(text) = selected {
            self.find.query = text;
        }
        self.find.replace = replace || (self.find.open && self.find.replace);
        self.find.open = true;
        self.find.focus = true;
    }

    pub fn exec(&mut self, cmd: &Command, settings: &Settings, ctx: &egui::Context) -> bool {
        use Command::*;
        ctx.request_repaint();
        if self.notebook_exec(cmd, settings, ctx) {
            return true;
        }
        match cmd {
            NewFile => {
                self.untitled += 1;
                let mut buf = Document::from_text("", format!("Untitled-{}", self.untitled));
                buf.crlf = match settings.eol.as_str() {
                    "\r\n" => true,
                    "\n" => false,
                    _ => buf.crlf,
                };
                let id = self.insert_doc(buf);
                self.add_tab(id, vec![Sel::caret(0)]);
                return true;
            }
            ReopenClosed => {
                while let Some(path) = self.closed.pop() {
                    if path.is_file() && self.find_doc(&path).is_none() {
                        self.open_kept(&path);
                        break;
                    }
                }
                return true;
            }
            SaveAll => {
                for id in self.dirty_saved() {
                    self.save_doc(id, false);
                }
                return true;
            }
            ShowColorPicker => {
                self.intel.pick_caret = true;
                return true;
            }
            NextBookmark | PrevBookmark => {
                let (path, line) = self.with_active(|buf, tab| (buf.path.clone(), buf.line_of(tab.sels[0].head))).unwrap_or((None, 0));
                match self.bookmarks.next(path.as_deref(), line, *cmd == NextBookmark) {
                    Some((path, line)) => return self.exec(&GoToBookmark(path, line), settings, ctx),
                    None => ui::notify_info("There are no bookmarks yet."),
                }
                return true;
            }
            GoToBookmark(path, line) => {
                self.open(path);
                return self.exec(&GoTo(line + 1, 1), settings, ctx);
            }
            ClearBookmarks => {
                self.bookmarks.files.clear();
                return true;
            }
            _ if self.hotkey_exec(cmd, ctx) || self.grid_exec(cmd) || self.layout_exec(cmd) || self.search_exec(cmd, settings, ctx) || self.spell_exec(cmd, settings) => return true,
            _ if self.ai_exec(cmd, ctx) => return true,
            _ => {}
        }
        if let Some((g, t)) = self.active_tab()
            && matches!(cmd, CloseEditorsToTheRight | CloseSavedEditors | CopyActivePath | CopyActiveRelativePath)
        {
            match cmd {
                CloseEditorsToTheRight => self.close_right(g, t),
                CloseSavedEditors => self.close_saved(g),
                _ => self.copy_path(g, t, *cmd == CopyActiveRelativePath, ctx),
            }
            return true;
        }
        if let Some((g, t)) = self.active_tab().filter(|_| !matches!(cmd, CloseEditor | NextEditor | PrevEditor | KeepEditor))
            && let Some(terminal) = self.terminals.get_mut(&self.groups[g].tabs[t].doc)
        {
            match cmd {
                KillTerminal => self.close_tab(g, t),
                RenameTerminal => self.renaming = Some((self.groups[g].tabs[t].doc, terminal.title(), true)),
                _ => {
                    terminal.exec(cmd, ctx);
                }
            }
            return true;
        }
        if self.merge_exec(cmd, ctx) || self.diff_exec(cmd, ctx) || self.review_exec(cmd) {
            self.last_input = ctx.input(|i| i.time);
            return true;
        }
        if self.chat_exec(cmd) || self.syntax_exec(cmd) {
            return true;
        }
        if self.intel_exec(cmd, settings, ctx) {
            self.last_input = ctx.input(|i| i.time);
            self.want_focus |= *cmd != RenameSymbol;
            return true;
        }
        if let GoTo(line, column) = cmd
            && let Some(id) = self.intel.cell_jump.take()
            && self.active_tab().is_some_and(|(g, t)| self.groups[g].tabs[t].doc == id)
            && self.goto_cell(id, (line.max(&1) - 1, column.max(&1) - 1))
        {
            return true;
        }
        if let GoTo(line, column) = cmd
            && self.pend_place(Place::Goto(line.max(&1) - 1, column.max(&1) - 1))
        {
            return true;
        }
        let Some((g, t)) = self.active_tab() else { return false };
        let doc_id = self.groups[g].tabs[t].doc;
        let mut refocus = true;
        match cmd {
            RewrapComment => self.start_rewrap(g, t, settings, ctx),
            Save if !self.docs.get(&doc_id).is_some_and(|d| d.content.is_text()) => {}
            Save | SaveAs if self.share_guest(doc_id) => self.share_save(doc_id, *cmd == SaveAs),
            Save => {
                self.groups[g].tabs[t].preview = false;
                if !self.save_results(doc_id, ctx) && !self.save_participants(doc_id, true, settings, ctx) {
                    self.save_doc(doc_id, false);
                }
            }
            SaveAs => {
                self.save_doc(doc_id, true);
            }
            CloseEditor if self.groups[g].tabs[t].pinned => {}
            CloseEditor => self.request_close(g, t),
            ShowAssembly => self.open_assembly(),
            MarkdownPreview | MarkdownPreviewSide => self.open_preview(*cmd == MarkdownPreviewSide),
            _ if markdown_edit::COMMANDS.contains(cmd) => {
                if let Some(doc) = self.docs.get_mut(&doc_id).filter(|d| d.content.is_text() && !d.buf.read_only && d.hl.language == "Markdown") {
                    let tab = &mut self.groups[g].tabs[t];
                    markdown_edit::exec(cmd, &mut doc.buf, &mut tab.sels, &settings.markdown_toc_levels);
                    tab.reveal = tab.sels.last().map(|s| s.head);
                }
            }
            NextEditor | PrevEditor => {
                let count = self.recent_order(g).len().max(1);
                let at = self.switcher.filter(|open| open.0 == g).map_or(0, |open| open.1);
                self.switcher = Some((g, if *cmd == NextEditor { (at + 1) % count } else { (at + count - 1) % count }));
                refocus = false;
            }
            KeepEditor => self.groups[g].tabs[t].preview = false,
            Find | Replace => {
                self.open_find(*cmd == Replace);
                refocus = false;
            }
            GoToLine => {
                self.goto = Some(String::new());
                self.goto_focus = true;
                refocus = false;
            }
            Copy => ctx.send_viewport_cmd(ViewportCommand::RequestCopy),
            Cut => ctx.send_viewport_cmd(ViewportCommand::RequestCut),
            Paste => ctx.send_viewport_cmd(ViewportCommand::RequestPaste),
            Fold | Unfold | FoldAll | UnfoldAll | FoldLevel(_) | FoldRecursively | UnfoldRecursively | FoldAllBlockComments => {
                if let Some(doc) = self.docs.get_mut(&doc_id) {
                    fold_command(doc, &mut self.groups[g].tabs[t], cmd);
                }
            }
            ToggleBreakpoint => {
                if let Some((Some(path), line)) = self.with_active(|buf, tab| (buf.path.clone(), buf.line_of(tab.sels[0].head))) {
                    self.marks.toggle(&path, line);
                }
            }
            RestRequest => {
                let doc = &self.docs[&doc_id];
                let line = doc.buf.line_of(self.groups[g].tabs[t].sels[0].head);
                let dir = doc.buf.path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
                match crate::http_client::parse(&doc.buf.rope.to_string(), line, dir.as_deref()) {
                    Ok(req) => self.send_http(req, ctx),
                    Err(e) => self.banner = Some((e, None)),
                }
            }
            RestRerun => match self.http.last.clone() {
                Some(req) => self.send_http(req, ctx),
                None => self.banner = Some(("No request has been sent yet.".into(), None)),
            },
            RestCancel => self.http.cancel(),
            MarkStyle(_) | UnmarkStyle(_) | UnmarkAll | UnmarkAtCursor => {
                if let Some(doc) = self.docs.get_mut(&doc_id).filter(|d| d.content.is_text()) {
                    let path = doc.buf.path.as_ref();
                    let list = match path {
                        Some(p) => self.style_marks.entry(p.clone()).or_default(),
                        None => &mut doc.transient_marks,
                    };
                    let sel = self.groups[g].tabs[t].sels[0];
                    mark_style::apply(list, cmd, &doc.buf, sel, &settings.of(path.map(PathBuf::as_path)).word_separators);
                    if list.is_empty() && let Some(p) = path { self.style_marks.remove(p); }
                }
            }
            ToggleBookmark | LabelBookmark => match self.with_active(|buf, tab| (buf.path.clone(), buf.line_of(tab.sels[0].head))) {
                Some((Some(path), line)) if *cmd == ToggleBookmark => self.bookmarks.toggle(&path, line),
                Some((Some(path), line)) => {
                    let label = self.bookmarks.label_of(&path, line);
                    self.bookmarks.asking = Some((path, line, label));
                    refocus = false;
                }
                _ => ui::notify_info("Save the file to bookmark a line in it."),
            },
            PasteText(text) => {
                self.with_active(|buf, tab| {
                    if !buf.read_only {
                        buf.insert_text(&mut tab.sels, text);
                        tab.reveal = tab.sels.last().map(|s| s.head);
                    }
                });
            }
            JumpToVisible => self.jump = Some((doc_id, String::new(), vec![])),
            EditBreakpoint => {
                if let Some((Some(path), line)) = self.with_active(|buf, tab| (buf.path.clone(), buf.line_of(tab.sels[0].head))) {
                    self.marks.apply(&path, crate::debug::Gutter::Ask(line, crate::debug::Ask::Condition));
                }
            }
            GoToLastEditLocation => {
                let last = self.docs.iter().filter_map(|(id, d)| Some((d.buf.edited?, *id))).max_by_key(|(edit, _)| edit.0);
                if let Some(((_, pos), id)) = last {
                    self.remember();
                    self.show_doc(id, true);
                    self.with_active(|_, tab| tab.sels = vec![Sel::caret(pos)]);
                }
            }
            UndoGoto(id) => {
                let id = *id;
                self.with_active(|buf, tab| buf.undo_goto(id, &mut tab.sels));
            }
            GoTo(line, column) => {
                if self.groups[g].tabs[t].sels.first().is_some_and(|s| s.head > 0) {
                    self.remember();
                }
                let (line, column) = (*line, *column);
                self.with_active(|buf, tab| {
                    let line = line.clamp(1, buf.lines()) - 1;
                    let pos = buf.line_start(line) + (column.max(1) - 1).min(buf.line_len(line));
                    tab.sels = vec![Sel::caret(pos)];
                });
            }
            CursorWordPartLeft | CursorWordPartRight | CursorWordPartLeftSelect | CursorWordPartRightSelect | DeleteWordPartLeft | DeleteWordPartRight
            | Undo | Redo | ToggleComment | SelectAll | AddCursorAbove | AddCursorBelow | AddCursorsToLineEnds | SelectNextOccurrence | MoveSelectionToNextFindMatch | MoveLineUp
            | EmmetExpand | SelectAllOccurrences | ExpandSelection | ShrinkSelection | GoToBracket | SelectToBracket | CursorUndo | CursorColumnSelectLeft | CursorColumnSelectRight | CursorColumnSelectUp | CursorColumnSelectDown | ToggleBlockComment | MoveLineDown | CopyLineUp | CopyLineDown | DeleteLine | JoinLines | InsertLineAbove | InsertLineBelow
            | SortLinesAscending | SortLinesDescending | RemoveDuplicateLines | ReverseLines | TransformToUppercase | TransformToLowercase
            | TransformToTitlecase | TransformToSnakecase | TransformToCamelcase | TransformToKebabcase => {
                let cmd = cmd.clone();
                self.with_active(|buf, tab| {
                    if cmd == EmmetExpand {
                        emmet_expand(buf, tab, &indent_unit(buf, settings).2, false);
                    }
                    let sels = &mut tab.sels;
                    match cmd {
                        EmmetExpand => {}
                        Undo => {
                            buf.undo(sels);
                        }
                        Redo => {
                            buf.redo(sels);
                        }
                        ToggleComment => {
                            let (open, close) = comment_tokens(buf.path.as_deref());
                            buf.toggle_comment(sels, open, close);
                        }
                        SelectAll => *sels = vec![Sel::new(0, buf.len())],
                        AddCursorAbove => {
                            buf.add_cursor(sels, false);
                        }
                        AddCursorBelow => {
                            buf.add_cursor(sels, true);
                        }
                        AddCursorsToLineEnds => buf.cursors_to_line_ends(sels),
                        SelectAllOccurrences => buf.select_all_occurrences(sels),
                        CursorWordPartLeft | CursorWordPartRight | CursorWordPartLeftSelect | CursorWordPartRightSelect => {
                            let left = matches!(cmd, CursorWordPartLeft | CursorWordPartLeftSelect);
                            let extend = matches!(cmd, CursorWordPartLeftSelect | CursorWordPartRightSelect);
                            buf.move_sels(sels, if left { Motion::WordPartLeft } else { Motion::WordPartRight }, extend);
                        }
                        DeleteWordPartLeft | DeleteWordPartRight => {
                            buf.delete_word_part(sels, cmd == DeleteWordPartRight);
                        }
                        ExpandSelection => {
                            let wider = sels.iter().map(|s| buf.grow(*s)).collect();
                            grow(tab, wider);
                        }
                        ShrinkSelection => match tab.grown.pop() {
                            Some((before, after)) if buffer::same(&after, sels) => *sels = before,
                            _ => tab.grown.clear(),
                        },
                        GoToBracket | SelectToBracket => buf.to_bracket(sels, cmd == SelectToBracket),
                        CursorColumnSelectLeft | CursorColumnSelectRight | CursorColumnSelectUp | CursorColumnSelectDown => {
                            let motion = match cmd {
                                CursorColumnSelectLeft => Motion::Left,
                                CursorColumnSelectRight => Motion::Right,
                                CursorColumnSelectUp => Motion::Up,
                                _ => Motion::Down,
                            };
                            buf.column_select(sels, &mut tab.col_box, motion);
                        }
                        CursorUndo => {
                            if let Some(before) = tab.trail.pop() {
                                tab.seen.1 = before.clone();
                                *sels = before;
                            }
                        }
                        ToggleBlockComment => {
                            let line = comment_tokens(buf.path.as_deref());
                            match block_tokens(buf.path.as_deref()) {
                                Some((open, close)) => buf.toggle_block_comment(sels, open, close),
                                None => buf.toggle_comment(sels, line.0, line.1),
                            };
                        }
                        MoveLineUp | MoveLineDown => drop(buf.move_lines(sels, cmd == MoveLineDown)),
                        CopyLineUp | CopyLineDown => drop(buf.copy_lines(sels, cmd == CopyLineDown)),
                        DeleteLine => drop(buf.delete_lines(sels)),
                        JoinLines => drop(buf.join_lines(sels)),
                        InsertLineAbove | InsertLineBelow => drop(buf.insert_line(sels, cmd == InsertLineAbove)),
                        SortLinesAscending | SortLinesDescending => drop(buf.sort_lines(sels, cmd == SortLinesDescending)),
                        RemoveDuplicateLines => drop(buf.delete_duplicate_lines(sels)),
                        ReverseLines => drop(buf.reverse_lines(sels)),
                        TransformToUppercase => drop(buf.transform_case(sels, |t| t.to_uppercase())),
                        TransformToLowercase => drop(buf.transform_case(sels, |t| t.to_lowercase())),
                        TransformToTitlecase => drop(buf.transform_case(sels, buffer::title_case)),
                        TransformToSnakecase => drop(buf.transform_case(sels, buffer::snake_case)),
                        TransformToCamelcase => drop(buf.transform_case(sels, buffer::camel_case)),
                        TransformToKebabcase => drop(buf.transform_case(sels, buffer::kebab_case)),
                        _ => {
                            buf.select_next_occurrence(sels, cmd == MoveSelectionToNextFindMatch);
                        }
                    }
                });
                if matches!(cmd, SelectAll | AddCursorAbove | CursorColumnSelectUp)
                    && let Some((g, t)) = self.active_tab()
                {
                    let tab = &mut self.groups[g].tabs[t];
                    tab.reveal = if cmd == SelectAll { None } else { tab.sels.first().map(|s| s.head) };
                }
            }
            _ => return false,
        }
        self.last_input = ctx.input(|i| i.time);
        if refocus {
            self.want_focus = true;
        }
        true
    }

    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(|g| g.tabs.is_empty())
    }

    // diffs and merges add their tab only when loaded, so poll them even while the welcome page shows
    pub fn poll_background(&mut self, ctx: &egui::Context) {
        self.poll_rewrap();
        self.poll_loads(ctx);
        self.profile.poll();
        self.poll_diffs(ctx);
        self.poll_merges();
    }

    #[cfg(test)]
    pub fn active_diff_hunks(&self) -> Option<usize> {
        let (g, t) = self.active_tab()?;
        self.groups[g].tabs[t].diff.as_ref().map(|d| d.hunk_count())
    }

    pub fn columns(&self) -> usize {
        self.grid.wins.first().map_or(1, |win| win.node.leaves().len())
    }

    pub fn has_open(&self, matches: impl Fn(&Path) -> bool) -> bool {
        self.docs.values().any(|d| d.buf.path.as_deref().is_some_and(&matches))
    }

    pub fn open_paths(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = vec![];
        for tab in self.groups.iter().flat_map(|g| &g.tabs).filter(|t| !t.preview) {
            if let Some(path) = self.docs.get(&tab.doc).and_then(|d| d.buf.path.clone())
                && !out.contains(&path)
            {
                out.push(path);
            }
        }
        out
    }

    pub fn pinned_paths(&self) -> Vec<(usize, PathBuf)> {
        let mut out = vec![];
        for (g, group) in self.groups.iter().enumerate() {
            for tab in group.tabs.iter().filter(|t| t.pinned && t.diff.is_none() && t.md.is_none()) {
                out.extend(self.docs.get(&tab.doc).and_then(|d| d.buf.path.clone()).map(|path| (g, path)));
            }
        }
        out
    }

    pub fn restore_pins(&mut self, pins: &[(usize, PathBuf)]) {
        for (g, path) in pins {
            while self.groups.len() <= *g {
                self.split_group(self.groups.len() - 1, layout::Dir::Right);
            }
            let id = self.find_doc(path).unwrap_or_else(|| self.insert_deferred(path));
            self.active = *g;
            self.add_tab(id, vec![Sel::caret(0)]);
            self.groups[*g].tabs.last_mut().into_iter().for_each(|tab| tab.pinned = true);
        }
        self.active = 0;
    }

    pub fn selected_lines(&self) -> Option<(PathBuf, usize, usize)> {
        let (g, t) = self.active_tab()?;
        let tab = &self.groups[g].tabs[t];
        let doc = self.docs.get(&tab.doc).filter(|d| d.content.is_text())?;
        let sel = tab.sels.first()?;
        let last = if sel.end() > sel.start() && doc.buf.line_start(doc.buf.line_of(sel.end())) == sel.end() { sel.end() - 1 } else { sel.end() };
        Some((doc.buf.path.clone()?, doc.buf.line_of(sel.start()) + 1, doc.buf.line_of(last) + 1))
    }

    pub fn active_path(&self) -> Option<PathBuf> {
        let (g, t) = self.active_tab()?;
        self.docs.get(&self.groups[g].tabs[t].doc)?.buf.path.clone()
    }

    pub fn buffer(&mut self) -> Option<(PathBuf, ropey::Rope, Encoding, u64)> {
        let (doc, _) = self.active_doc()?;
        Some((doc.buf.path.clone()?, doc.buf.rope.clone(), doc.buf.encoding, doc.buf.version))
    }

    pub fn restore_snapshot(&mut self, path: &Path, version: u64, text: String) {
        if let Some((doc, tab)) = self.active_doc()
            && doc.buf.path.as_deref() == Some(path) && doc.buf.version == version
        {
            doc.buf.apply(&mut tab.sels, vec![(0, doc.buf.len(), text)], Kind::Other, After::Map);
            tab.preview = false;
        } else {
            ui::notify("The editor changed before the saved version could be restored.");
        }
    }

    pub fn refresh_blame(&mut self) {
        self.docs.values_mut().for_each(|doc| doc.blame.refresh());
    }

    pub fn blame_item(&mut self, ctx: &egui::Context) -> Option<(String, String, Option<Command>)> {
        let (doc, tab) = self.active_doc()?;
        let buf = &doc.buf;
        let path = buf.path.as_deref().filter(|_| !buf.large)?;
        doc.blame.update(path, &buf.rope, buf.version, buf.is_dirty(), ctx);
        match doc.blame.line(buf.line_of(tab.sels.first()?.head.min(buf.len()))) {
            Some(Some(c)) => Some((c.label(), c.tip(), Some(c.diff(path)))),
            Some(None) => Some(("Not committed yet".into(), "This line has no commit.".into(), None)),
            _ => None,
        }
    }

    pub fn blame_card(&mut self, ui: &mut Ui, theme: &Theme, cmds: &mut Vec<Command>) {
        let Some((doc, tab)) = self.active_doc() else { return };
        let line = doc.buf.line_of(tab.sels.first().map_or(0, |s| s.head).min(doc.buf.len()));
        doc.blame.card(ui, theme, line, cmds);
    }

    pub fn open_line_commit_on_remote(&mut self) -> bool {
        let Some((doc, tab)) = self.active_doc() else { return false };
        let line = doc.buf.line_of(tab.sels.first().map_or(0, |s| s.head).min(doc.buf.len()));
        let (Some(path), Some(Some(commit))) = (doc.buf.path.as_deref(), doc.blame.line(line)) else { return false };
        commit.open_remote(path);
        true
    }

    pub fn blame_loading(&mut self) -> bool {
        self.active_doc().is_some_and(|(doc, _)| doc.blame.loading())
    }

    pub fn source_cursor(&self) -> Option<(&Path, usize)> {
        let (g, t) = self.active_tab()?;
        let tab = &self.groups[g].tabs[t];
        let doc = self.docs.get(&tab.doc)?;
        if !doc.content.is_text() || tab.diff.is_some() || tab.merge.is_some() || tab.md.is_some() {
            return None;
        }
        Some((doc.buf.path.as_deref()?, doc.buf.line_of(tab.sels.first()?.head.min(doc.buf.len())) + 1))
    }

    pub fn status(&self) -> Option<EditorStatus> {
        let (g, t) = self.active_tab()?;
        let tab = &self.groups[g].tabs[t];
        let doc = self.docs.get(&tab.doc).filter(|d| d.content.is_text())?;
        let head = tab.sels.first()?.head.min(doc.buf.len());
        let line = doc.buf.line_of(head);
        Some(EditorStatus {
            line: line + 1,
            column: head - doc.buf.line_start(line) + 1,
            selected: tab.sels.iter().map(|s| s.end() - s.start()).sum(),
            cursors: tab.sels.len(),
            language: doc.hl.language.clone(),
            encoding: doc.buf.encoding.label(),
            crlf: doc.buf.crlf,
            indent: doc.buf.indent,
        })
    }

    pub fn word_count(&mut self, ctx: &egui::Context) -> Option<markdown_edit::Count> {
        let (g, t) = self.active_tab()?;
        let tab = &self.groups[g].tabs[t];
        let doc = self.docs.get(&tab.doc).filter(|d| d.content.is_text() && matches!(d.hl.language.as_str(), "Markdown" | "Plain Text"))?;
        self.words.update(tab.doc, &doc.buf, &tab.sels, ctx.input(|i| i.time), ctx)
    }

    pub fn when_keys(&self, keys: &mut serde_json::Map<String, serde_json::Value>) {
        let Some((g, t)) = self.active_tab() else { return };
        let tab = &self.groups[g].tabs[t];
        let Some(doc) = self.docs.get(&tab.doc) else { return };
        let path = doc.buf.path.as_deref();
        let name = path.and_then(Path::file_name).map_or(doc.buf.title.clone(), |n| n.to_string_lossy().into_owned());
        let ext = path.and_then(Path::extension).map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let entries = [
            ("editorHasSelection", tab.sels.iter().any(|s| !s.is_empty()).into()),
            ("editorHasMultipleSelections", (tab.sels.len() > 1).into()),
            ("editorReadonly", doc.buf.read_only.into()),
            ("editorLangId", path.map_or("plaintext".to_owned(), lsp::language_id).into()),
            ("resourceFilename", name.into()),
            ("resourceExtname", ext.into()),
            ("findWidgetVisible", (self.find.open && self.focused).into()),
            ("suggestWidgetVisible", self.intel.suggesting().into()),
            ("inDiffEditor", (tab.diff.is_some() || tab.merge.is_some() || (doc.buf.read_only && doc.hl.language == "Diff")).into()),
            ("inSearchEditor", search_editor::is(&doc.buf).into()),
            ("notebookEditorFocus", matches!(&doc.nb, notebook_view::Slot::On(view) if view.interactive.is_none()).into()),
            ("jupyter.hascodecells", (doc.cells.0 == doc.buf.version && !doc.cells.1.is_empty()).into()),
        ];
        keys.extend(entries.map(|(k, v): (&str, serde_json::Value)| (k.to_owned(), v)));
    }

    fn active_doc(&mut self) -> Option<(&mut Doc, &mut Tab)> {
        let (g, t) = self.active_tab()?;
        let tab = &mut self.groups[g].tabs[t];
        Some((self.docs.get_mut(&tab.doc).filter(|doc| !doc.buf.read_only && tab.md.is_none())?, tab))
    }

    pub fn set_eol(&mut self, crlf: bool) {
        if let Some((doc, _)) = self.active_doc().filter(|(doc, _)| doc.buf.crlf != crlf) {
            doc.buf.crlf = crlf;
            doc.buf.mark_dirty();
        }
    }

    pub fn set_language(&mut self, name: &str) {
        if let Some((doc, _)) = self.active_doc() {
            doc.hl = Highlighter::named(name, &doc.buf.rope);
        }
    }

    pub fn set_language_of(&mut self, title: &str, name: &str) {
        if let Some(doc) = self.docs.values_mut().find(|d| d.buf.path.is_none() && !d.buf.read_only && d.buf.title == title) {
            doc.hl = Highlighter::named(name, &doc.buf.rope);
        }
    }

    // an untitled file still in Plain Text gets one offer, once its text looks like a language
    fn guess_language(&mut self) {
        let Some((g, t)) = self.active_tab().filter(|_| self.config.language_detection) else { return };
        let Some(doc) = self.docs.get_mut(&self.groups[g].tabs[t].doc) else { return };
        let untitled = doc.buf.path.is_none() && !doc.buf.read_only && doc.content.is_text() && doc.hl.language == "Plain Text";
        if !untitled || doc.guess.1 || doc.guess.0 == doc.buf.version {
            return;
        }
        doc.guess.0 = doc.buf.version;
        let head: String = doc.buf.rope.chars().take(8000).collect();
        if let Some(name) = guess::language(&head) {
            doc.guess.1 = true;
            let action = (format!("Switch to {name}"), Command::SetLanguage(doc.buf.title.clone(), name.to_owned()));
            ui::notify_with(ui::Severity::Info, format!("{} looks like {name}.", doc.buf.title), vec![action]);
        }
    }

    pub fn set_indent(&mut self, indent: Option<(bool, usize)>) {
        if let Some((doc, _)) = self.active_doc() {
            doc.buf.indent = indent.or_else(|| doc.buf.detect_indent());
        }
    }

    pub fn convert_indent(&mut self, spaces: bool, settings: &Settings) {
        if let Some((doc, tab)) = self.active_doc() {
            let size = indent_unit(&doc.buf, settings).1;
            doc.buf.convert_indent(&mut tab.sels, spaces, size);
        }
    }

    pub fn set_encoding(&mut self, encoding: Encoding, reopen: bool) {
        let Some((doc, tab)) = self.active_doc() else { return };
        let banner = match (reopen, doc.buf.path.clone()) {
            (false, _) if doc.buf.encoding == encoding => None,
            (false, _) => {
                doc.buf.encoding = encoding;
                doc.buf.mark_dirty();
                None
            }
            (true, None) => None,
            (true, Some(_)) if doc.buf.is_dirty() => Some("Save the file before reopening it with another encoding.".to_owned()),
            (true, Some(path)) => match Document::load_as(&path, Some(encoding)) {
                Ok(buf) => {
                    doc.hl = Highlighter::new(Some(&path), &buf.rope);
                    doc.max_cols = (0, 0);
                    doc.folds.clear();
                    tab.sels = vec![Sel::caret(0)];
                    doc.buf = buf;
                    doc.buf.note.clone()
                }
                Err(error) => Some(error),
            },
        };
        self.banner = banner.map(|text| (text, None)).or(self.banner.take());
    }

    pub fn has_focus(&self) -> bool {
        self.focused
    }

    pub fn focus(&mut self) {
        self.want_focus = true;
    }

    pub fn symbols(&self) -> Vec<(usize, String)> {
        let Some(doc) = self.active_tab().and_then(|(g, t)| self.docs.get(&self.groups[g].tabs[t].doc)) else { return vec![] };
        if doc.lang.symbols.is_empty() {
            return highlight::symbols(doc.buf.path.as_deref(), &doc.buf.rope);
        }
        doc.lang.symbols.iter().map(|s| (s.line, format!("{}{}", "  ".repeat(s.depth), s.name))).collect()
    }

    pub fn auto_save_due(&mut self, now: f64, delay: f64) -> bool {
        let due = now - self.last_input > delay && self.auto_save_waits();
        if due {
            self.last_input = now;
        }
        due
    }

    pub fn auto_save_waits(&self) -> bool {
        self.docs.values().any(|d| d.buf.is_dirty() && !d.stale && !d.buf.has_results() && d.buf.path.as_ref().is_some_and(|p| !self.held.contains(p)))
    }

    pub fn not_backed_up(&self, kept: usize) -> (u64, usize) {
        use std::hash::{Hash, Hasher};
        let mut docs: Vec<_> = self.docs.iter().filter(|(_, d)| d.buf.is_dirty() && !d.buf.read_only).map(|(id, d)| (*id, d.buf.version, d.backed != d.buf.version, d.buf.len())).collect();
        docs.sort_unstable();
        if docs.len() == kept && docs.iter().all(|d| !d.2) {
            return (0, 0);
        }
        let mut hash = std::hash::DefaultHasher::new();
        docs.hash(&mut hash);
        (hash.finish().max(1), docs.iter().filter(|d| d.2).map(|d| d.3).sum())
    }

    pub fn backup(&mut self, dir: &Path) -> Vec<Backup> {
        let _ = std::fs::create_dir_all(dir);
        let mut ids: Vec<u64> = self.groups.iter().flat_map(|group| &group.tabs).map(|tab| tab.doc).collect();
        ids.dedup();
        let mut out: Vec<Backup> = vec![];
        let mut failed = None;
        for id in ids {
            let Some(doc) = self.docs.get_mut(&id).filter(|doc| doc.buf.is_dirty() && !doc.buf.read_only) else { continue };
            let file = dir.join(format!("{id}.bak"));
            if out.iter().any(|kept| kept.file == file) {
                continue;
            }
            if doc.backed != doc.buf.version {
                match crate::settings::replace(&file, &doc.buf.rope.to_string()) {
                    Ok(()) => doc.backed = doc.buf.version,
                    Err(error) => failed = Some(format!("The unsaved changes in {} could not be backed up: {error}", doc.buf.title)),
                }
            }
            if doc.backed == 0 {
                continue;
            }
            out.push(Backup { path: doc.buf.path.clone(), title: doc.buf.title.clone(), file, disk: doc.buf.disk_hash });
        }
        for stale in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()) {
            if !out.iter().any(|kept| kept.file == stale) {
                let _ = std::fs::remove_file(stale);
            }
        }
        let known = std::mem::replace(&mut self.unbacked, failed.is_some());
        if let Some(error) = failed.filter(|_| !known) {
            ui::notify(error);
        }
        out
    }

    pub fn restore(&mut self, backups: &[Backup]) {
        let texts: Vec<(&Backup, String)> = backups.iter().filter_map(|backup| Some((backup, std::fs::read_to_string(&backup.file).ok()?))).collect();
        for (backup, text) in texts {
            let on_disk = backup.path.as_deref().filter(|path| path.is_file());
            let id = on_disk.and_then(|path| {
                self.open_kept(path);
                let id = self.find_doc(path)?;
                self.load_now(id);
                self.docs.get(&id).is_some_and(|d| d.content.is_text() && !d.buf.read_only).then_some(id)
            });
            match id.and_then(|id| self.docs.get_mut(&id)) {
                Some(doc) if doc.buf.rope == text.as_str() => {}
                Some(doc) => {
                    doc.buf.apply(&mut vec![Sel::caret(0)], vec![(0, doc.buf.len(), text)], Kind::Other, After::Carets);
                    if backup.disk.is_some() && backup.disk != doc.buf.disk_hash {
                        (doc.buf.disk, doc.buf.disk_hash, doc.stale) = (Some(std::time::UNIX_EPOCH), backup.disk, true);
                    }
                }
                None => {
                    let mut buf = Document::from_text(&text, backup.title.clone());
                    buf.path = backup.path.clone();
                    buf.mark_dirty();
                    let number = backup.title.strip_prefix("Untitled-").and_then(|n| n.parse().ok()).unwrap_or(0);
                    self.untitled = self.untitled.max(number);
                    let id = self.insert_doc(buf);
                    self.add_tab(id, vec![Sel::caret(0)]);
                }
            }
        }
    }

    // shortcut: the comparison is git's unified diff of the file and the buffer, so it needs git on PATH
    fn disk_diff(&mut self, id: u64) {
        let Some(doc) = self.docs.get(&id) else { return };
        let Some(path) = doc.buf.path.clone() else { return };
        let dir = std::env::temp_dir();
        let mine = dir.join(format!("halo-{}-{}", std::process::id(), doc.buf.title));
        let text = doc.buf.rope.to_string();
        let title = format!("{} (disk and editor)", doc.buf.title);
        if std::fs::write(&mine, if doc.buf.crlf { text.replace('\n', "\r\n") } else { text }).is_err() {
            return;
        }
        let (Ok(out) | Err(out)) = crate::history::no_index(&crate::history::diff_args(&path, &mine));
        let _ = std::fs::remove_file(&mine);
        self.open_text(&title, &out, Some(Path::new("changes.diff")));
    }

    pub fn any_dirty(&self) -> bool {
        self.docs.values().any(Doc::dirty)
    }

    pub fn hold(&mut self, path: &Path) -> Option<u64> {
        self.held.insert(path.to_path_buf());
        let doc = self.docs.values_mut().find(|d| d.buf.path.as_deref() == Some(path))?;
        doc.buf.mark_dirty();
        Some(doc.buf.version)
    }

    pub fn release(&mut self, path: &Path, version: Option<u64>) {
        self.held.remove(path);
        if let Some(doc) = self.docs.values_mut().find(|d| d.buf.path.as_deref() == Some(path) && Some(d.buf.version) == version) {
            doc.buf.mark_clean();
        }
    }

    pub fn dirty_count(&self) -> usize {
        self.docs.values().filter(|d| d.dirty()).count()
    }

    pub fn unsaved_paths(&self) -> Vec<PathBuf> {
        self.docs.values().filter(|d| d.dirty()).filter_map(|d| d.buf.path.clone()).collect()
    }

    pub fn hex_dirty(&self) -> bool {
        self.docs.values().any(|d| d.dirty() && !d.buf.is_dirty())
    }

    pub fn discard_all(&mut self) {
        for doc in self.docs.values_mut() {
            doc.buf.mark_clean();
            if let load::Content::Hex(hex) = &mut doc.content {
                hex.dirty = false;
            }
        }
    }

    pub fn reload_clean(&mut self) {
        self.reload(true);
    }

    pub fn watch_disk(&mut self, ctx: &egui::Context) -> bool {
        let open = self.docs.values().filter_map(|d| Some((d.buf.path.as_ref()?, d.buf.disk)));
        self.disk_watch.poll(ctx, open) && self.reload(false)
    }

    fn reload(&mut self, all: bool) -> bool {
        let mut reloaded = false;
        self.links.stale();
        for doc in self.docs.values_mut().filter(|d| !d.buf.is_dirty() && d.content.is_text() && !d.buf.large) {
            let Some(path) = doc.buf.path.clone() else { continue };
            if !all && buffer::disk_time(&path) == doc.buf.disk {
                continue;
            }
            match doc.buf.load_again(&path) {
                Ok(buf) if buf.rope != doc.buf.rope => {
                    doc.hl = Highlighter::new(Some(&path), &buf.rope);
                    doc.max_cols = (0, 0);
                    doc.folds.clear();
                    doc.buf = buf;
                    reloaded = true;
                }
                Ok(buf) => (doc.buf.disk, doc.buf.disk_hash) = (buf.disk, buf.disk_hash),
                Err(_) => {}
            }
        }
        for doc in self.docs.values_mut().filter(|d| d.buf.is_dirty() && d.buf.disk.is_some()) {
            doc.stale = doc.buf.disk_changed();
        }
        reloaded
    }

    pub fn path_changed(&mut self, old: &Path, new: Option<&Path>) {
        self.links.stale();
        for path in self.style_marks.keys().filter(|p| p.starts_with(old)).cloned().collect::<Vec<_>>() {
            let list = self.style_marks.remove(&path).unwrap_or_default();
            if let Some(new) = new {
                let rest = path.strip_prefix(old).unwrap();
                self.style_marks.insert(if rest.as_os_str().is_empty() { new.to_owned() } else { new.join(rest) }, list);
            }
        }
        self.bookmarks.path_changed(old, new);
        self.hotkey_files.path_changed(old, new);
        if let Some(new) = new {
            for id in self.lsp.will_rename(old, new) {
                self.intel.wants.push((id, intel::Want::FileRename { old: old.to_path_buf(), new: new.to_path_buf() }));
            }
            self.lsp.did_rename(old, new);
        }
        let affected: Vec<u64> = self
            .docs
            .iter()
            .filter(|(_, d)| d.buf.path.as_ref().is_some_and(|p| p.starts_with(old)))
            .map(|(id, _)| *id)
            .collect();
        for id in affected {
            let Some(doc) = self.docs.get_mut(&id) else { continue };
            let Some(path) = doc.buf.path.clone() else { continue };
            self.lsp.close(&path);
            doc.lang = Lang::default();
            match new {
                Some(new) => {
                    let rest = path.strip_prefix(old).unwrap_or(Path::new(""));
                    let target = if rest.as_os_str().is_empty() { new.to_path_buf() } else { new.join(rest) };
                    doc.buf.title = target.file_name().unwrap_or(target.as_os_str()).to_string_lossy().into_owned();
                    doc.hl = Highlighter::new(Some(&target), &doc.buf.rope);
                    doc.buf.path = Some(target);
                }
                None if doc.buf.is_dirty() => {
                    doc.buf.path = None;
                    doc.buf.mark_dirty();
                }
                None => {
                    for group in &mut self.groups {
                        group.tabs.retain(|t| t.doc != id);
                        group.active = group.active.min(group.tabs.len().saturating_sub(1));
                    }
                    self.docs.remove(&id);
                }
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, settings: &Settings, git: &Git, cmds: &mut Vec<Command>) {
        self.focused = false;
        self.active = self.active.min(self.groups.len().saturating_sub(1));
        let ended: Vec<u64> = self.terminals.iter().filter(|(_, t)| !t.is_alive()).map(|(id, _)| *id).collect();
        for id in ended {
            self.terminals.remove(&id);
            for group in &mut self.groups {
                group.tabs.retain(|t| t.doc != id);
                group.active = group.active.min(group.tabs.len().saturating_sub(1));
            }
        }
        if self.config != *settings {
            buffer::set_word_separators(&settings.word_separators);
            self.config = settings.clone();
        }
        self.history.context = settings.local_history.then(|| ui.ctx().clone());
        self.large_bytes = settings.large_mb << 20;
        self.poll_loads(ui.ctx());
        self.poll_diffs(ui.ctx());
        self.poll_merges();
        self.poll_notebooks(settings, ui.ctx());
        self.poll_searches();
        if self.poll_result_saves() {
            cmds.push(Command::RefreshExplorer);
        }
        self.guess_language();
        self.process(settings, ui.ctx());
        self.ai_poll(settings, ui.ctx());
        let mut pending = vec![];
        self.area_ui(ui, 0, theme, settings, git, &mut pending);
        self.after_previews();
        self.after_http();
        self.run_pending(pending, settings, ui.ctx(), cmds);
        self.after_views();
        if self.take_git_refresh() | self.take_merge_refresh() {
            cmds.push(Command::RefreshExplorer);
        }
        for (id, compare) in std::mem::take(&mut self.disk_jobs) {
            match compare {
                true => self.disk_diff(id),
                false => drop(self.save_doc(id, false)),
            }
        }
        self.merge_dialog(ui.ctx());
        self.bookmark_dialog(ui);
        self.hotkey_dialog(ui, theme);
        self.layout_dialog(ui);
        self.close_empty_groups();
    }

    fn bookmark_dialog(&mut self, ui: &Ui) {
        let Some((path, line, mut label)) = self.bookmarks.asking.take() else { return };
        let note = format!("Line {} of {}", line + 1, crate::history::name(&path));
        match crate::scm::prompt(ui, "Label bookmark", &note, &mut [("Label", &mut label, 1)], "Save") {
            Some(done) => {
                if done {
                    self.bookmarks.label(&path, line, label.trim().to_owned());
                }
                self.want_focus = true;
            }
            None => self.bookmarks.asking = Some((path, line, label)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn group_ui(&mut self, ui: &mut Ui, g: usize, rect: Rect, theme: &Theme, settings: &Settings, git: &Git, pending: &mut Vec<Command>) {
        let strip = match settings.show_tabs.as_str() {
            "none" => Rect::from_min_size(rect.min, vec2(rect.width(), 0.0)),
            _ => self.tab_strip(ui, g, Rect::from_min_size(rect.min, vec2(rect.width(), TAB_H)), theme, pending),
        };
        let mut body = Rect::from_min_max(pos2(rect.left(), strip.bottom()), rect.max);
        let terminal = self.groups[g].tabs.get(self.groups[g].active).is_some_and(|tab| self.terminals.contains_key(&tab.doc));
        if settings.breadcrumbs && !self.groups[g].tabs.is_empty() && !terminal {
            let bar = Rect::from_min_size(body.min, vec2(body.width(), 22.0));
            self.breadcrumbs(ui, bar, theme, g);
            body.min.y = bar.bottom();
        }
        if self.groups[g].tabs.is_empty() {
            ui.painter().rect_filled(body, CornerRadius::ZERO, theme.bg);
        } else {
            let t = self.groups[g].active.min(self.groups[g].tabs.len() - 1);
            self.groups[g].active = t;
            let mut tab = std::mem::take(&mut self.groups[g].tabs[t]);
            let doc_id = tab.doc;
            let recent = &mut self.groups[g].recent;
            if self.switcher.is_none() && recent.first() != Some(&doc_id) {
                recent.retain(|doc| *doc != doc_id);
                recent.insert(0, doc_id);
            }
            if let Some(mut doc) = self.docs.remove(&doc_id) {
                let mut body = body;
                if let Content::Multi(view) = &mut doc.content {
                    view.ui(ui, theme, body, settings, pending);
                } else if let Content::History(view) = &mut doc.content {
                    let focus = g == self.active && std::mem::take(&mut self.want_focus);
                    view.ui(ui, theme, body, settings, Id::new(("file_history", g, doc_id)), focus, pending);
                } else if let Content::Remote(view) = &mut doc.content {
                    view.ui(ui, theme, body, settings.font_size, pending);
                } else if !(tab.md.is_none() && tab.table.is_none() && self.notebook_ui(ui, g, body, theme, settings, doc_id, &mut doc, pending)) && !self.special(ui, g, &mut body, theme, settings, &mut doc, &mut tab) {
                    let area = self.diff_frame(ui, body, theme, &doc, &mut tab, pending);
                    let area = self.merge_frame(ui, area, theme, &doc, &mut tab, pending);
                    self.view(ui, g, area, theme, settings, git, pending, &mut doc, &mut tab);
                    self.search_badge(ui, area, theme, doc_id);
                    let settings = settings.of(doc.buf.path.as_deref());
                    self.diff_after(ui, body, theme, settings, &mut tab, pending);
                    self.merge_after(ui, body, theme, settings, &mut doc, &mut tab);
                }
                self.docs.insert(doc_id, doc);
            } else if let Some(terminal) = self.terminals.get_mut(&doc_id) {
                if g == self.active && std::mem::take(&mut self.want_focus) {
                    terminal.focus();
                }
                ui.painter().rect_filled(body, CornerRadius::ZERO, theme.panel);
                ui.scope_builder(UiBuilder::new().max_rect(body).id_salt(("editor_terminal", doc_id)), |ui| {
                    terminal.ui(ui, theme, settings.font_size, pending);
                });
                if terminal.has_focus() && self.grid.os_focus {
                    (self.focused, self.active) = (true, g);
                }
            }
            self.groups[g].tabs[t] = tab;
        }
        if let Some(pos) = self.drag.as_ref().and_then(|_| ui.ctx().pointer_latest_pos()).filter(|pos| body.contains(*pos)) {
            let dir = layout::zone(body, pos);
            self.drop = Some(dir.map_or(DropAt::Tab(g, self.groups[g].tabs.len()), |dir| DropAt::Split(g, dir)));
            ui.painter().rect_filled(layout::half(body, dir), CornerRadius::ZERO, ui::with_alpha(theme.accent, 0.12));
        }
    }

    fn tab_strip(&mut self, ui: &mut Ui, g: usize, strip: Rect, theme: &Theme, pending: &mut Vec<Command>) -> Rect {
        let severities = self.severities();
        let group = &self.groups[g];
        let active = group.active;
        let active_group = g == self.active;
        let mut action = None;
        let last = self.grid.corner == Some(g);
        let floating = self.win_of(g) != 0;
        let locked = group.locked;
        let md = group.tabs.get(active).is_some_and(|t| t.md.is_none() && self.docs.get(&t.doc).is_some_and(|d| d.buf.path.as_deref().is_some_and(markdown::is_markdown)));
        let tools: Vec<Command> = crate::menus::resolve("editor.toolbar", &self.config.menus).into_iter().filter_map(|e| match e {
            crate::menus::Entry::Cmd(Command::MarkdownPreview) if !md => None,
            crate::menus::Entry::Cmd(Command::ToggleAi) if !last => None,
            crate::menus::Entry::Cmd(cmd) => Some(cmd),
            _ => None,
        }).collect();
        let right = strip.right() - 8.0 - 26.0 * tools.len() as f32 - if locked { 26.0 } else { 0.0 };
        let faces: Vec<_> = group.tabs.iter().map(|tab| {
            let terminal = self.terminals.get(&tab.doc);
            let (title, dirty) = match (terminal, self.docs.get(&tab.doc)) {
                (Some(terminal), _) => (terminal.title(), false),
                (_, Some(doc)) => {
                    let title = match (&tab.diff, &tab.merge) {
                        (Some(d), _) => d.title.clone(),
                        (_, Some(m)) => m.title.clone(),
                        _ if tab.md.is_some() => format!("Preview {}", doc.buf.title),
                        _ => doc.buf.path.as_ref().and_then(|p| self.remote.get(p)).cloned().unwrap_or_else(|| doc.buf.title.clone()),
                    };
                    (title, doc.dirty() && tab.md.is_none())
                }
                _ => (String::new(), false),
            };
            let mut name = LayoutJob::simple_singleline(title, FontId::proportional(ui::BODY), Color32::PLACEHOLDER);
            name.sections[0].format.italics = tab.preview && !dirty;
            let (icon, tint) = match terminal {
                Some(terminal) => (icons::TERMINAL_WINDOW, Some(terminal.tint(theme)).filter(|c| *c != theme.text_dim)),
                None => {
                    let (icon, color) = crate::explorer::file_icon(self.docs.get(&tab.doc).map_or("", |d| d.buf.title.as_str()), theme);
                    (if tab.md.is_some() { icons::EYE } else { icon }, Some(color).filter(|c| *c != theme.text_dim))
                }
            };
            let close = match self.config.tab_close_button.as_str() {
                "left" => 1,
                "off" => 2,
                _ => 0,
            };
            let severity = self.docs.get(&tab.doc).and_then(|d| d.buf.path.as_deref()).and_then(|p| lsp::worst(&severities, p));
            TabFace { name: ui.painter().layout_job(name), dirty, pinned: tab.pinned, icon, tint, close, severity }
        }).collect();
        let widths: Vec<_> = faces.iter().map(|f| (f.width(), f.pinned)).collect();
        let wrap = if self.config.wrap_tabs { right - strip.left() } else { f32::INFINITY };
        let rows = tab_rows(&widths, &tab_layout(&widths, None, None).1, None, wrap).1.len();
        let area = Rect::from_min_size(strip.min, vec2(strip.width(), rows as f32 * TAB_H));
        ui.painter().rect_filled(area, CornerRadius::ZERO, theme.panel);
        ui.painter().hline(area.x_range(), area.bottom() - 0.5, Stroke::new(1.0, theme.border));
        let tabs_rect = Rect::from_min_max(area.min, pos2(right, area.bottom()));
        let maximize = ui.interact(tabs_rect, Id::new(("editor_strip", g)), Sense::click()).double_clicked();
        ui.scope_builder(UiBuilder::new().max_rect(tabs_rect), |ui| {
            let tabs = |ui: &mut Ui| {
                let pos = ui.ctx().pointer_latest_pos().filter(|p| area.contains(*p));
                let hidden = self.drag.as_ref().filter(|d| g == d.group || pos.is_some())
                    .and_then(|d| group.tabs.iter().position(|t| t.doc == d.doc));
                let (_, starts) = tab_rows(&widths, &tab_layout(&widths, hidden, None).1, hidden, wrap);
                let incoming = self.drag.as_ref().zip(pos).map(|(d, p)| {
                    let row = (((p.y - area.top()) / TAB_H).max(0.0) as usize).min(starts.len() - 1);
                    let end = starts.get(row + 1).copied().unwrap_or(f32::INFINITY);
                    let x = if p.x < tabs_rect.right() { (starts[row] + p.x - ui.cursor().left()).min(end) } else { end };
                    (d.face.width(), d.face.pinned, x)
                });
                let (gap, lefts, width) = tab_layout(&widths, hidden, incoming);
                let (spots, _) = tab_rows(&widths, &lefts, hidden, wrap);
                if let Some(slot) = gap {
                    self.drop = Some(DropAt::Tab(g, slot));
                }
                let height = spots.iter().map(|s| s.1 + 1).max().unwrap_or(1) as f32 * TAB_H;
                let (_, row) = ui.allocate_space(vec2(width.min(wrap), height));
                for (t, (face, (left, line))) in faces.into_iter().zip(spots).enumerate() {
                    if Some(t) == hidden {
                        continue;
                    }
                    let tab = &group.tabs[t];
                    let id = Id::new(("editor_tab", g, tab.doc));
                    // a diff, merge or preview tab shares its file's document, so it needs its own id
                    let id = match (&tab.diff, &tab.merge, &tab.md) {
                        (Some(diff), ..) => id.with(&diff.title),
                        (_, Some(_), _) => id.with("merge"),
                        (.., Some(_)) => id.with("markdown"),
                        _ => id,
                    };
                    let duration = if self.drag.is_some() && !crate::a11y::reduced() { ui::ANIM } else { 0.0 };
                    let x = ui.ctx().animate_value_with_time(id.with("left"), left, duration);
                    let r = Rect::from_min_size(row.min + vec2(x, line as f32 * TAB_H), vec2(face.width(), TAB_H));
                    let resp = ui.interact(r, id, Sense::click_and_drag());
                    let problems = match face.severity {
                        Some(1) => ", contains errors",
                        Some(_) => ", contains warnings",
                        None => "",
                    };
                    ui::item(ui, &resp, ui::Role::Tab, &format!("{}{}{problems}", face.name.text(), if face.dirty { ", modified" } else { "" }), t == active);
                    if resp.drag_started_by(PointerButton::Primary)
                        && let Some(press) = ui.input(|i| i.pointer.press_origin())
                    {
                        self.drag = Some(TabDrag { group: g, doc: tab.doc, grab: press - r.min, face });
                        ui.ctx().request_discard("tab drag started");
                        continue;
                    }
                    let pinned = face.pinned;
                    let a = ui::anim(ui, id.with("active"), t == active);
                    let h = ui::anim(ui, id.with("hover"), resp.hovered());
                    let over_close = resp.hovered() && face.close_at(r).is_some_and(|c| ui.rect_contains_pointer(c));
                    let ch = ui::anim(ui, id.with("close"), over_close);
                    let p = ui.painter();
                    p.rect_filled(r, CornerRadius::ZERO, ui::mix(ui::mix(theme.panel, theme.hover, h * 0.5), theme.bg, a));
                    p.vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, theme.border));
                    ui::focus_ring(ui, theme, r, id);
                    if a > 0.0 {
                        let line = Rect::from_min_max(r.min, pos2(r.right() - 1.0, r.top() + 2.0));
                        let color = if active_group { theme.accent } else { theme.text_dim };
                        p.rect_filled(line, CornerRadius::ZERO, ui::with_alpha(color, a));
                    }
                    match self.renaming.as_mut().filter(|rename| rename.0 == tab.doc) {
                        Some((_, text, focus)) => {
                            let field = ui.put(r.shrink2(vec2(6.0, 5.0)), TextEdit::singleline(text).margin(ui::FIELD));
                            if std::mem::take(focus) {
                                field.request_focus();
                            }
                            if field.lost_focus() {
                                if let Some(terminal) = self.terminals.get_mut(&tab.doc).filter(|_| !ui.input(|i| i.key_pressed(Key::Escape))) {
                                    terminal.label = Some(text.trim().to_owned()).filter(|t| !t.is_empty());
                                }
                                self.renaming = None;
                                self.want_focus = true;
                            }
                        }
                        None => face.paint(p, r, theme, a, h, over_close.then_some(ch)),
                    }
                    if resp.clicked() {
                        action = Some(match (over_close, pinned) {
                            (true, true) => TabAction::Pin(t),
                            (true, false) => TabAction::Close(t),
                            _ => TabAction::Activate(t),
                        });
                    }
                    if resp.double_clicked() && !over_close {
                        action = Some(TabAction::Keep(t));
                    }
                    if resp.middle_clicked() && !pinned {
                        action = Some(TabAction::Close(t));
                    }
                    let svg = self.docs.get(&tab.doc).is_some_and(|d| {
                        matches!(d.content, Content::Image(_)) && d.buf.path.as_deref().and_then(Path::extension).is_some_and(|e| e.eq_ignore_ascii_case("svg"))
                    });
                    let swap = self.docs.get(&tab.doc).and_then(|d| notebook_view::swap_label(d, svg));
                    let workspace = crate::workspace::current();
                    let shown = |p: &PathBuf| workspace.relative(p).filter(|_| workspace.folders.len() > 1).unwrap_or_else(|| p.to_string_lossy().into_owned());
                    let tip = match (self.terminals.get(&tab.doc), self.docs.get(&tab.doc)) {
                        (Some(terminal), _) => terminal.cwd().map_or_else(|| terminal.title(), |dir| dir.display().to_string()),
                        (_, Some(doc)) => doc.buf.path.as_ref().map(|p| self.remote.get(p).cloned().unwrap_or_else(|| shown(p))).unwrap_or_else(|| doc.buf.title.clone()),
                        _ => String::new(),
                    };
                    let (preview, has_path) = (tab.preview, self.docs.get(&tab.doc).is_some_and(|d| d.buf.path.is_some()));
                    resp.on_hover_text(tip).context_menu(|ui| {
                        ui.set_min_width(160.0);
                        ui::menu_pad(ui);
                        let mut items = vec![
                            (if pinned { "Unpin" } else { "Pin" }, TabAction::Pin(t)),
                            ("Close", TabAction::Close(t)),
                            ("Close Others", TabAction::CloseOthers(t)),
                            ("Close to the Right", TabAction::CloseRight(t)),
                            ("Close Saved", TabAction::CloseSaved),
                            ("Close All", TabAction::CloseAll),
                        ];
                        if preview {
                            items.push(("Keep Open", TabAction::Keep(t)));
                        }
                        if has_path {
                            items.extend([("Copy Path", TabAction::CopyPath(t)), ("Copy Relative Path", TabAction::CopyRelative(t)), ("Reveal in Explorer", TabAction::Reveal(t))]);
                        }
                        for (label, choice) in items {
                            if ui::menu_item(ui, label).clicked() {
                                action = Some(choice);
                                ui.close();
                            }
                        }
                        if let Some(label) = swap
                            && ui::menu_item(ui, label).clicked()
                        {
                            action = Some(TabAction::ReopenText(t));
                            ui.close();
                        }
                        if let Some(at) = self.docs.get(&tab.doc).and_then(|d| d.buf.path.clone()) {
                            ui.separator();
                            for cmd in [Command::CopyPermalink(Some(at.clone())), Command::CopyFileLink(Some(at.clone())), Command::OpenFileOnGitHub(Some(at))] {
                                if ui::menu_item(ui, cmd.label()).clicked() {
                                    pending.push(cmd);
                                    ui.close();
                                }
                            }
                        }
                        ui.separator();
                        let moves = [Command::MoveEditorToNewWindow, Command::CopyEditorToNewWindow, Command::MoveEditorToMainWindow];
                        for cmd in moves.into_iter().take(if floating { 3 } else { 2 }) {
                            if ui::menu_item(ui, cmd.label()).clicked() {
                                action = Some(TabAction::Activate(t));
                                pending.push(cmd);
                                ui.close();
                            }
                        }
                        if ui::menu_item(ui, if locked { "Unlock Group" } else { "Lock Group" }).clicked() {
                            action = Some(TabAction::Activate(t));
                            pending.push(Command::ToggleEditorGroupLock);
                            ui.close();
                        }
                        if self.docs.get(&tab.doc).is_some_and(|d| d.content.is_text()) && ui::menu_item(ui, "Add File to Chat").clicked() {
                            action = Some(TabAction::Activate(t));
                            pending.push(Command::AiAddFileToChat);
                            ui.close();
                        }
                        if let Some(terminal) = self.terminals.get_mut(&tab.doc) {
                            ui.separator();
                            if ui::menu_item(ui, "Rename...").clicked() {
                                self.renaming = Some((tab.doc, terminal.title(), true));
                            }
                            ui.menu_button("Change Color", |ui| {
                                for (color, name) in crate::terminal::color_names() {
                                    if ui::menu_item(ui, name).clicked() {
                                        terminal.color = color;
                                    }
                                }
                            });
                            if ui::menu_item(ui, "Move Terminal into Panel").clicked() {
                                action = Some(TabAction::Activate(t));
                                pending.push(Command::MoveTerminalToPanel);
                            }
                        }
                    });
                }
            };
            match wrap.is_finite() {
                true => tabs(ui),
                false => {
                    ScrollArea::horizontal().id_salt(("editor_tabs", g)).scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden).show(ui, tabs);
                }
            }
        });
        for (i, cmd) in tools.iter().enumerate() {
            let at = Rect::from_center_size(pos2(strip.right() - 17.0 - 26.0 * (tools.len() - 1 - i) as f32, strip.center().y), vec2(24.0, 24.0));
            let (icon, on, tip) = match cmd {
                Command::ToggleAi => (icons::ROBOT, self.ai_open, "Toggle AI Panel".to_owned()),
                Command::MarkdownPreview => (icons::EYE, false, "Open Markdown Preview".to_owned()),
                Command::SplitEditor => (icons::SQUARE_SPLIT_HORIZONTAL, false, "Split Editor Right, Alt+click to split down".to_owned()),
                Command::SplitEditorDown => (icons::SQUARE_SPLIT_VERTICAL, false, cmd.label().to_string()),
                Command::ToggleMinimap => (icons::MAP_TRIFOLD, false, cmd.label().to_string()),
                Command::CloseAllEditors | Command::CloseEditor => (icons::X, false, cmd.label().to_string()),
                Command::SaveAll | Command::Save => (icons::FLOPPY_DISK, false, cmd.label().to_string()),
                _ => (icons::LIGHTNING, false, cmd.label().to_string()),
            };
            let keys = command::shortcut_text(ui.ctx(), cmd).map(|k| format!(" ({k})")).unwrap_or_default();
            ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
                if ui::icon_button(ui, theme, icon, 24.0, on, &format!("{tip}{keys}")).clicked() {
                    self.active = g;
                    let split_down = *cmd == Command::SplitEditor && ui.input(|i| i.modifiers.alt);
                    pending.push(if split_down { Command::SplitEditorDown } else { cmd.clone() });
                }
            });
        }
        if locked {
            let lock = Rect::from_center_size(pos2(right + 17.0, strip.center().y), vec2(24.0, 24.0));
            ui.scope_builder(UiBuilder::new().max_rect(lock), |ui| {
                if ui::icon_button(ui, theme, icons::LOCK, 24.0, true, "Unlock Group").clicked() {
                    self.active = g;
                    pending.push(Command::ToggleEditorGroupLock);
                }
            });
        }
        if maximize {
            self.active = g;
            pending.push(Command::ToggleMaximizeGroup);
        }
        match action {
            Some(TabAction::Activate(t)) => {
                self.groups[g].active = t;
                self.active = g;
                self.want_focus = true;
            }
            Some(TabAction::Close(t)) => self.request_close(g, t),
            Some(TabAction::Keep(t)) => {
                self.groups[g].tabs[t].preview = false;
                self.groups[g].active = t;
                self.active = g;
                self.want_focus = true;
            }
            Some(TabAction::CloseOthers(keep)) => {
                for t in (0..self.groups[g].tabs.len()).rev().filter(|t| *t != keep) {
                    if self.groups[g].tabs[t].pinned {
                        continue;
                    }
                    let doc = self.groups[g].tabs[t].doc;
                    if !self.docs.get(&doc).is_some_and(Doc::dirty) || self.references(doc) > 1 {
                        self.close_tab(g, t);
                    }
                }
            }
            Some(TabAction::CloseAll) => {
                for t in (0..self.groups[g].tabs.len()).rev() {
                    if self.groups[g].tabs[t].pinned {
                        continue;
                    }
                    let doc = self.groups[g].tabs[t].doc;
                    if !self.docs.get(&doc).is_some_and(Doc::dirty) || self.references(doc) > 1 {
                        self.close_tab(g, t);
                    }
                }
            }
            Some(TabAction::Pin(t)) => {
                let tab = &mut self.groups[g].tabs[t];
                tab.preview = false;
                tab.pinned ^= true;
                let at = if tab.pinned { usize::MAX } else { 0 };
                self.place_tab((g, t), g, at);
            }
            Some(TabAction::CloseRight(t)) => self.close_right(g, t),
            Some(TabAction::CloseSaved) => self.close_saved(g),
            Some(TabAction::ReopenText(t)) => self.reopen_text(self.groups[g].tabs[t].doc),
            Some(TabAction::CopyPath(t)) => self.copy_path(g, t, false, ui.ctx()),
            Some(TabAction::CopyRelative(t)) => self.copy_path(g, t, true, ui.ctx()),
            Some(TabAction::Reveal(t)) => {
                (self.groups[g].active, self.active) = (t, g);
                pending.push(Command::RevealActiveFile);
            }
            None => {}
        }
        area
    }

    fn refresh_matches(&mut self, doc_id: u64, buf: &Document, tab: &mut Tab) {
        let f = &mut self.find;
        let (key, flags) = (&f.key, [f.case, f.word, f.regex]);
        f.scope = f.scope.map(|(from, to)| (from.min(buf.len()), to.min(buf.len())));
        if key.0 == doc_id && key.1 == buf.version && key.2 == f.query && key.3 == flags && key.4 == f.scope {
            return;
        }
        let typed = key.2 != f.query || key.3 != flags;
        (f.matches, f.error) = match Pattern::new(&f.query, f.case, f.word, f.regex) {
            Ok(pattern) => (buf.find_all(&pattern, f.scope), None),
            Err(error) => (vec![], Some(error)),
        };
        f.key = (doc_id, buf.version, f.query.clone(), flags, f.scope);
        if typed && let Some(first) = tab.sels.first() {
            let from = first.start();
            if let Some(m) = f.matches.iter().find(|m| m.0 >= from).or(f.matches.first()) {
                tab.sels = vec![Sel::new(m.0, m.1)];
                tab.reveal = Some(m.0);
            }
        }
    }

    fn step_match(&mut self, tab: &mut Tab, forward: bool) {
        let matches = &self.find.matches;
        let Some(current) = tab.sels.first().copied() else { return };
        let on_match = matches.iter().any(|m| m.0 == current.start() && m.1 == current.end());
        let found = if forward {
            matches.iter().find(|m| if on_match { m.0 > current.start() } else { m.0 >= current.start() }).or(matches.first())
        } else {
            matches.iter().rev().find(|m| m.0 < current.start()).or(matches.last())
        };
        if let Some(m) = found {
            tab.sels = vec![Sel::new(m.0, m.1)];
            tab.reveal = Some(m.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn view(
        &mut self,
        ui: &mut Ui,
        g: usize,
        body: Rect,
        theme: &Theme,
        settings: &Settings,
        git: &Git,
        pending: &mut Vec<Command>,
        doc: &mut Doc,
        tab: &mut Tab,
    ) {
        let zoomed;
        let mut settings = settings.of(doc.buf.path.as_deref());
        let zoom = self.groups[g].zoom;
        if zoom != 0 {
            zoomed = Settings { font_size: settings.font_size * 1.1f32.powi(zoom), ..settings.clone() };
            settings = &zoomed;
        }
        let ctx = ui.ctx().clone();
        let now = ui.input(|i| i.time);
        let doc_id = tab.doc;
        let id = Id::new(("editor_view", g, doc_id));
        let is_active = g == self.active;
        let font = FontId::monospace(settings.font_size);
        let (glyph_w, row_h) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
        let style = typography::FontStyle::new(settings, glyph_w);
        let char_w = glyph_w + style.spacing;
        let line_h = prefs::line_height(settings.line_height, row_h, settings.font_size);
        doc.refresh_cells();
        let peers = doc.share.map(|m| self.peers.iter().filter(|p| p.doc == m.doc).map(|p| (theme.mark_styles[p.color % theme.mark_styles.len()], p.name.clone(), p.sels.clone())).collect::<Vec<_>>()).unwrap_or_default();
        let Doc { buf, hl, max_cols, conflicts, lang, folds, ranges, depths, secret_lines, search_sources, stale, syntax, cells, .. } = doc;
        syntax.forget_stale(buf.version);
        if !settings.smooth_scrolling {
            ui.style_mut().scroll_animation = egui::style::ScrollAnimation::none();
        }
        if settings.mouse_wheel_zoom && ui.rect_contains_pointer(body) {
            let zoom = ui.input(|i| i.zoom_delta());
            if zoom != 1.0 {
                ctx.set_zoom_factor((ctx.zoom_factor() * zoom).clamp(0.5, 3.0));
            }
        }
        if let (Some((line, delta)), Some(path)) = (settle(buf, hl, lang, &mut self.lsp, folds, ranges), &buf.path) {
            self.marks.shift(path, line, delta);
            self.profile.shift(path, line, delta, buf.version);
            self.bookmarks.shift(path, line, delta);
            self.tests.edited(path, line, delta);
        }
        buf.clamp(&mut tab.sels);
        let mut shown = tab.diff.take();
        let mut merging = tab.merge.take();
        let diffed = shown.is_some() || merging.is_some();

        ui.painter().rect_filled(body, CornerRadius::ZERO, theme.bg);
        let minimap_w = if shown.is_some() { diff_view::RULER } else if settings.minimap && !crate::a11y::optimized() && !diffed && !buf.large && body.width() > 420.0 { 78.0 } else { 0.0 };
        let left_map = settings.minimap_side == "left" && shown.is_none() && !diffed;
        let text_rect = match left_map {
            true => Rect::from_min_max(pos2(body.left() + minimap_w, body.top()), body.max),
            false => Rect::from_min_max(body.min, pos2(body.right() - minimap_w, body.bottom())),
        };
        let gutter_of = |lines: usize| (lines.to_string().len().max(3) as f32 + 5.0) * glyph_w + 6.0;
        let fits = (((text_rect.width() - gutter_of(buf.lines()) - 16.0) / char_w) as usize).max(20);
        let wrap_cols = prefs::wrap_columns(if crate::a11y::optimized() { "off" } else { &settings.word_wrap }, settings.word_wrap_column, fits).filter(|_| !diffed && !buf.large);
        buf.virtual_space = settings.virtual_space && wrap_cols.is_none() && !diffed;

        if self.want_focus && is_active && self.goto.is_none() {
            ui.memory_mut(|m| m.request_focus(id));
            self.want_focus = false;
        }
        let has_focus = ui.memory(|m| m.has_focus(id)) && self.grid.os_focus;
        let (mut typed_move, mut composing) = (false, String::new());
        if has_focus {
            self.focused = true;
            self.active = g;
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(id, EventFilter { tab: !crate::a11y::tab_moves_focus(), horizontal_arrows: true, vertical_arrows: true, escape: true });
            });
            let keys = command::context();
            for binding in command::bindings().iter().filter(|b| b.scope == Scope::Editor && b.chord.is_none() && b.active(&keys)) {
                if ui.input_mut(|i| command::consume(i, &binding.shortcut)) {
                    pending.push(binding.command.clone());
                }
            }
            let page = ((text_rect.height() / line_h) as usize).saturating_sub(2).max(1);
            let mut events = ui.input(|i| i.events.clone());
            composing = ui::compose(&ctx, id, &mut events);
            events.retain(|e| !crate::a11y::tab_moves_focus() || !matches!(e, Event::Key { key: Key::Tab, .. }));
            if let Some(jump) = self.jump.as_mut().filter(|j| j.0 == doc_id) {
                let cancel = events.iter().any(|e| matches!(e, Event::Key { key: Key::Escape, pressed: true, .. }));
                jump.1.extend(events.iter().filter_map(|e| if let Event::Text(t) = e { Some(t.to_lowercase()) } else { None }));
                match jump::pick(&jump.1, &jump.2) {
                    jump::Pick::Wait if !cancel => {}
                    jump::Pick::Go(pos) => {
                        tab.sels = vec![Sel::caret(pos)];
                        self.jump = None;
                    }
                    _ => self.jump = None,
                }
                events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_) | Event::Paste(_)));
            }
            let unit = indent_unit(buf, settings).2;
            self.intel.unit = unit.clone();
            self.popup_keys(&mut events, doc_id, buf, tab);
            self.ai_keys(&mut events, doc_id, buf, tab);
            self.peek_escape(&mut events, doc_id);
            if settings.vim && !diffed {
                self.vim.place(doc_id, ui.input(|i| i.modifiers.ctrl && !i.modifiers.shift && !i.modifiers.alt));
                let out = self.vim.keys(&mut events, buf, syntax, &mut tab.sels, &unit, settings.tab_size);
                pending.extend(out.cmds);
                if let Some(text) = out.copy {
                    ctx.copy_text(text);
                }
                if out.paste {
                    ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
                }
                if out.moved {
                    self.last_input = now;
                    tab.reveal = self.vim.reveal(&tab.sels);
                }
            }
            let release = |e: &Event| matches!(e, Event::Key { key: Key::V, pressed: false, modifiers, .. } if modifiers.matches_exact(egui::Modifiers::COMMAND));
            if hl.language == "Markdown" && !diffed && !buf.read_only && events.iter().any(release) {
                md_insert::paste_image(buf, &mut tab.sels);
                tab.reveal = tab.sels.last().map(|s| s.head);
            }
            let (mut typed, mut pasted, mut entered) = (None, None, false);
            self.escaped |= (!settings.vim || diffed) && !self.find.open && self.intel.picker.is_none() && tab.snippet.is_none() && tab.sels.len() == 1 && tab.sels[0].is_empty()
                && events.iter().any(|e| matches!(e, Event::Key { key: Key::Escape, pressed: true, modifiers, .. } if modifiers.is_none()));
            for event in &events {
                if search_editor::enter_reruns(buf, &tab.sels, event) {
                    pending.push(Command::RerunSearchEditorSearch);
                    continue;
                }
                let from = tab.sels.first().map_or(0, |s| s.start());
                if matches!(event, Event::Copy | Event::Cut) {
                    clipboard::copy(&ctx, buf, &tab.sels, hl, lang, theme, settings);
                    if matches!(event, Event::Copy) { continue; }
                }
                let md = hl.language == "Markdown" && !diffed && !buf.read_only;
                let stepped = match event {
                    Event::Key { key: Key::Tab, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.alt => {
                        snippet::step(&mut tab.snippet, &mut tab.sels, !modifiers.shift) || (!modifiers.shift && emmet_expand(buf, tab, &unit, true))
                            || (md && markdown_edit::tab(buf, &mut tab.sels, modifiers.shift, &unit, settings.markdown_list_continuation))
                    }
                    Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if md && modifiers.is_none() && settings.markdown_list_continuation => markdown_edit::enter(buf, &mut tab.sels),
                    Event::Key { key: Key::Escape, pressed: true, .. } => tab.snippet.take().is_some() && false,
                    _ => false,
                };
                let spread =tab.link.spread(buf, &tab.sels, event).filter(|_| settings.linked_editing && !diffed);
                let before = buf.len();
                if let Some((sels, _)) = &spread {
                    tab.sels = sels.clone();
                }
                let handled = stepped || handle_event(buf, tab, event, settings, page, wrap_cols, if diffed { &[] } else { &folds[..] });
                if let Some((_, at)) = spread {
                    tab.link.follow(buf, &mut tab.sels, at, before);
                }
                if handled {
                    typed_move = matches!(event, Event::Text(_) | Event::Paste(_));
                    snippet::track(&mut tab.snippet, buf.len(), &tab.sels);
                    self.last_input = now;
                    tab.reveal = tab.sels.last().map(|s| s.head);
                    match event {
                        Event::Text(text) if tab.sels.len() == 1 => typed = text.chars().next().filter(|_| text.chars().count() == 1),
                        Event::Paste(_) if tab.sels.len() == 1 => pasted = Some((from, tab.sels[0].head)),
                        Event::Key { key: Key::Enter, .. } => entered = tab.sels.len() == 1,
                        _ => {}
                    }
                }
            }
            if let (Some((line, delta)), Some(path)) = (settle(buf, hl, lang, &mut self.lsp, folds, ranges), &buf.path) {
                self.marks.shift(path, line, delta);
                self.profile.shift(path, line, delta, buf.version);
                self.bookmarks.shift(path, line, delta);
            self.tests.edited(path, line, delta);
            }
            intel::sync(&mut self.lsp, buf, lang, &ctx);
            if let Some(c) = typed {
                let prose = matches!(hl.language.as_str(), "Plain Text" | "Markdown");
                self.typed(c, doc_id, buf, lang, tab, prose, &ctx);
            }
            if let Some(c) = typed.or(entered.then_some('\n')).filter(|_| settings.format_on_type) {
                self.format_on_type(c, doc_id, buf, lang, tab.sels[0].head, settings, &ctx);
            }
            if let Some(head) = tab.link.stale(buf, &tab.sels).filter(|_| settings.linked_editing && !diffed) {
                self.ask_linked(doc_id, buf, lang, tab, head, &ctx);
            }
            if let Some((from, to)) = pasted.filter(|_| settings.format_on_paste) {
                self.format_range(doc_id, buf, lang, from, to, settings, &ctx);
            }
        }
        let vim_block = settings.vim && !diffed && self.vim.mode != vim::Mode::Insert;
        let find_open = self.find.open && is_active;
        if find_open {
            self.refresh_matches(doc_id, buf, tab);
        }
        folds.retain(|f| !tab.sels.iter().any(|s| (f.0 + 1..=f.1).contains(&buf.line_of(s.head))));
        tab.preview &= !buf.is_dirty();

        let total = buf.lines();
        if max_cols.0 != buf.version {
            *max_cols = (buf.version, buf.widest(max_cols.0, max_cols.1).min(MAX_COLS));
        }
        let search = search_editor::Marks::of(buf);
        if settings.hide_secrets && search.is_some() { search_sources.update(buf); }
        // shortcut: nesting counts brackets in strings and comments too, upgrade to syntax scopes if the colors drift
        let colored = settings.bracket_colors && buf.rope.len_bytes() < 1_000_000 && search.is_none();
        if colored && depths.0 != buf.version {
            buf.nest(depths.0, &mut depths.1);
            depths.0 = buf.version;
        }
        let depths: &[u32] = if colored { &depths.1 } else { &[] };
        let hex = |rgb: u32| Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        let brackets = if theme.dark { [0xFFD700, 0xDA70D6, 0x179FFF] } else { [0x0431FA, 0x319331, 0x7B3814] }.map(hex);
        let lead_cols = |buf: &Document, line: usize| {
            let lead = buf.rope.line(line).chars().take_while(|c| *c == ' ' || *c == '\t');
            lead.fold(0, |width, c| width + if c == '\t' { 4 } else { 1 })
        };
        let head = tab.sels[0].head;
        if tab.pair.0 != (buf.version, head) {
            tab.pair = ((buf.version, head), buf.enclosing(head, head));
        }
        let pair_lines = tab.pair.1.map(|(open, close)| (buf.line_of(open), buf.line_of(close))).filter(|(open, close)| close > open);
        let active_guide = pair_lines.map(|(open, close)| (open, close, lead_cols(buf, open)));
        let guide_step = match indent_unit(buf, settings) {
            (true, size, _) => size.max(1),
            _ => 4,
        };
        let stuck = tab.stuck;
        let mut lens_rows: Vec<(usize, usize)> = match settings.code_lens && !crate::a11y::optimized() && lang.attached && !diffed {
            true => {
                let own = lang.lens.iter().enumerate().map(|(index, lens)| (lens.symbol.line.min(total - 1), index));
                own.chain(lang.code_lens.iter().map(|lens| (lens.0.line.min(total - 1), usize::MAX))).collect()
            }
            false => vec![],
        };
        if !diffed && buf.path.as_deref().is_some_and(crate::http_client::is_http) {
            lens_rows.extend(crate::http_client::request_lines(&buf.rope.to_string()).into_iter().filter(|l| *l < total).map(|l| (l, HTTP_LENS)));
        }
        if !diffed && cells.0 == buf.version {
            lens_rows.extend(cells.1.iter().filter(|l| **l < total).map(|l| (*l, CELL_LENS)));
        }
        lens_rows.sort_unstable();
        lens_rows.dedup_by_key(|row| row.0);
        let mut pads = match (&shown, merging.as_mut()) {
            (Some(d), _) => d.pads(),
            (None, Some(m)) => {
                m.sync(buf);
                m.pads.clone()
            }
            _ => vec![],
        };
        let diff_folds = shown.as_ref().map_or(vec![], |d| d.hidden(total));
        let row_folds: &[(usize, usize)] = if shown.is_some() { &diff_folds } else if diffed { &[] } else { folds };
        let fixed = ((text_rect.height() * 0.4 / line_h) as u32).clamp(4, 18);
        let peek_line = self.peek_line(g, doc_id, buf);
        let change = if diffed || peek_line.is_some() { None } else { self.change_anchor(doc_id, buf, g) };
        let zone = match (peek_line, change) {
            (Some(line), _) => Some((line, fixed, usize::MAX)),
            (None, Some((line, lines, index))) => Some((line, (lines as u32 + 3).min(fixed), index)),
            _ => None,
        };
        let zone = zone.filter(|z| z.0 < total && hidden(row_folds, z.0).is_none());
        if let Some((line, size, _)) = zone {
            match pads.binary_search_by_key(&(line + 1), |p| p.0) {
                Ok(at) => pads[at].1 += size,
                Err(at) => pads.insert(at, (line + 1, size)),
            }
        }
        let ai = if is_active && !diffed { self.ai.shown(doc_id, buf, &tab.sels) } else { None };
        ai_inline::pad(&mut pads, ai.as_ref());
        if !diffed {
            self.chat_pads(doc_id, buf, &mut pads);
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (wrap_cols.map(|cols| (cols, buf.version)), total, row_folds, &lens_rows, &pads).hash(&mut hasher);
        if tab.rows.0 != hasher.finish() || tab.rows.1.len() != total + 1 {
            tab.rows = (hasher.finish(), build_rows(buf, wrap_cols, row_folds, &lens_rows, &pads));
        }
        let starts = std::mem::take(&mut tab.rows.1);
        let rows = starts[total] as usize;
        let lens_at = |line: usize| lens_row(&starts, &lens_rows, line);
        let top_of = |line: usize| starts[line] as usize + lens_at(line).is_some() as usize;
        let locate = |row: usize| locate_row(&starts, &lens_rows, row);
        let gutter_w = gutter_of(total) + shown.as_ref().map_or(0.0, |d| diff_view::old_gutter(d, total, glyph_w));
        let spare = if lang.hints.is_empty() { 10.0 } else { 40.0 };
        let wide = if wrap_cols.is_some() { 0.0 } else { gutter_w + (max_cols.1 as f32 + spare) * char_w };
        let beyond = if settings.scroll_beyond_last_line { (text_rect.height() * 0.5).max(line_h) } else { line_h };
        let content = vec2(wide, rows as f32 * line_h + beyond);
        let idle = now - self.last_input;
        let blinking = if ctx.input(|i| i.focused) { crate::a11y::blinking(&settings.cursor_blinking) } else { "solid" };
        let caret_alpha = if has_focus { prefs::caret_alpha(blinking, idle) } else { 0.35 };
        if has_focus && let Some(wait) = prefs::caret_wait(blinking, idle) {
            ctx.request_repaint_after(wait);
        }

        let matches: &[(usize, usize)] = if find_open { &self.find.matches } else { &[] };
        let scope = self.find.scope.filter(|_| find_open);
        let path = buf.path.clone();
        let problems = match &path {
            Some(path) if settings.diagnostics => self.lsp.diagnostics(path),
            _ => &[],
        };
        let hover_word = self.intel.hover.as_ref().filter(|h| h.doc == doc_id && h.group == g).map(|h| h.word);
        let marks = path.as_deref().map(|p| (self.marks.of(p).to_vec(), self.marks.stopped_lines(p), self.marks.live));
        let list = match &path {
            Some(p) => self.style_marks.get(p).map(Vec::as_slice).unwrap_or_default(),
            None => &doc.transient_marks,
        };
        let styled = doc.style_cache.get(buf, list, &settings.word_separators, &ctx);
        let bookmarked = path.as_deref().map(|p| self.bookmarks.lines(p)).unwrap_or_default();
        let stopped = path.as_deref().and_then(|p| self.marks.stopped_line(p));
        let heat = self.profile.lines(path.as_deref(), buf).to_vec();
        let band = self.marks.band.as_ref().filter(|b| path.is_none() && buf.read_only && b.0 == buf.title).map(|b| b.1);
        let (linking, paired, mut linked_over) = (self.asm.on, std::mem::take(&mut self.asm.now), None);
        let (mut bp_action, bp_w) = (None, glyph_w * 2.2 + 2.0);
        let (test_marks, mut test_click) = (path.as_deref().and_then(|p| self.tests.of(p)).cloned(), None);
        let test_at = |line: usize| test_marks.as_ref()?.tests.iter().find(|t| t.0 == line && !marks.as_ref().is_some_and(|m| m.0.iter().any(|b| b.line == line)));
        let hint_format = TextFormat {
            font_id: FontId::monospace((settings.font_size * 0.9).round()),
            color: theme.text_dim,
            background: ui::mix(theme.bg, theme.hover, 0.6),
            valign: Align::Center,
            ..Default::default()
        };
        let ghost_format = ai_inline::ghost_format(&font, theme);
        let lens_font = FontId::proportional((settings.font_size * 0.88).round());
        let (builtin, swatch_s) = (decor::builtin(path.as_deref()), (settings.font_size * 0.7).round());
        let unicode = (settings.unicode_invisible, settings.unicode_ambiguous && !decor::prose(path.as_deref()));
        let pick_caret = is_active && std::mem::take(&mut self.intel.pick_caret);
        let mut picked = None;
        let offered = path.as_deref().filter(|_| !lang.code_lens.is_empty()).map_or(serde_json::Value::Null, |p| self.lsp.provider(p, "executeCommandProvider"));
        let cursor_at = (buf.version, buf.line_of(tab.sels[0].head));
        let bulb_line = lang.bulb.as_ref().filter(|_| settings.lightbulb && is_active && lang.bulb_at == Some(cursor_at)).map(|bulb| (cursor_at.1, bulb.0));
        let mut bulb_click = false;
        let (mut activated, mut touched, mut pressed_text) = (false, false, false);
        let (mut caret_at, mut hover_at, mut zone_y, mut over_word, mut lens_open) = (None, None, None, None, None);
        let (mut over_problem, mut ctrl_span, mut over_spell) = (None, None, None);
        let spelling = settings.spell_check && !buf.large && !diffed;
        let spell_plain = spell::plain(&hl.language, buf.path.as_deref());
        let mut toggle_fold = None;
        let folded: &[(usize, usize)] = if shown.is_some() { &diff_folds } else if diffed { &[] } else { folds };
        if has_focus {
            let at = (doc_id, buf.line_of(tab.sels.first().map_or(0, |s| s.head)), buf.version);
            crate::sound::cursor(settings, at, problems, marks.as_ref().map_or(&[], |m| &m.0), folded);
        }
        let ranges: &[lsp::FoldRange] = if diffed { &[] } else { folding::cached(buf, lang, ranges) };
        let opens = |line: usize| ranges.binary_search_by_key(&line, |r| r.0).ok();
        let changes = path.as_deref().filter(|_| !diffed && !buf.large).and_then(|p| git.line_changes(p, &buf.rope));
        let mut change_click = None;
        let mut visible = (0, 0);
        let jumping = self.jump.as_ref().filter(|j| j.0 == doc_id && is_active).map(|j| j.1.clone());
        let mut jump_targets = vec![];
        let mut area = ScrollArea::both().id_salt(id.with("scroll")).auto_shrink(false);
        let (version, anchor, row, offset) = tab.anchor;
        if let Some(pos) = buf.mapped(version, anchor).filter(|_| version != buf.version && offset > 0.0 && tab.set_scroll.is_none())
            && starts[buf.line_of(pos)] != row
        {
            tab.set_scroll = Some(offset + (starts[buf.line_of(pos)] as f32 - row as f32) * line_h);
        }
        let lens_lines: Vec<usize> = lens_rows.iter().map(|row| row.0).collect();
        if version == buf.version && tab.lens_lines != lens_lines && (offset > 0.0 || buf.edited.is_some()) && tab.set_scroll.is_none() {
            let caret = buf.line_of(head);
            let seen = (offset..offset + text_rect.height()).contains(&(top_of(caret) as f32 * line_h));
            let line = if seen { caret } else { buf.line_of(anchor) };
            let above = |lines: &[usize]| lines.iter().filter(|l| **l <= line && starts.get(**l + 1) > starts.get(**l)).count() as f32;
            tab.set_scroll = Some(offset + (above(&lens_lines) - above(&tab.lens_lines)) * line_h);
        }
        tab.lens_lines = lens_lines;
        if let Some(y) = tab.set_scroll.take() {
            area = area.vertical_scroll_offset(y.max(0.0));
        }
        if let Some((line, size, _)) = zone
            && let Some(pos) = ui.input(|i| i.pointer.hover_pos())
        {
            let top = text_rect.top() - tab.anchor.3 + (starts[line + 1] - size) as f32 * line_h;
            if text_rect.contains(pos) && (top..top + size as f32 * line_h).contains(&pos.y) {
                area = area.scroll_source(ScrollSource { mouse_wheel: false, ..Default::default() });
            }
        }
        let dropping = hl.language == "Markdown" && !diffed && !buf.read_only && ctx.input(|i| !i.raw.dropped_files.is_empty());
        let drop_pos = dropping.then(|| md_insert::drop_pos(&ctx)).flatten().filter(|p| text_rect.contains(*p));
        let mut drop_at = None;
        let secret = settings.hide_secrets.then(|| path.as_deref().and_then(crate::secrets::kind).or(doc.virtual_secret).or_else(|| shown.as_ref()?.secret())).flatten();
        if crate::secrets::contextual(secret) && secret_lines.as_ref().is_none_or(|p| (p.0, p.1) != (buf.version, secret)) {
            *secret_lines = Some((buf.version, secret, crate::secrets::line_states(secret, buf.rope.lines().map(|line| line.to_string()))));
        }
        let protected = |buf: &Document, line: usize, sels: &[Sel]| {
            let (start, end) = (buf.line_start(line), buf.line_end(line));
            !sels.iter().any(|s| s.start() <= end && s.end() >= start)
        };
        let masked = |buf: &Document, line: usize, sels: &[Sel]| -> Option<String> {
            if !settings.hide_secrets || (secret.is_none() && search.is_none()) || !protected(buf, line, sels) { return None }
            if let Some(search) = &search { return search.masked(buf, line, search_sources) }
            let kind = secret?;
            let text = buf.line_text(line);
            let inside = secret_lines.as_ref().and_then(|p| p.2.get(line)).copied().unwrap_or(false);
            match crate::secrets::mask(Some(kind), &text, inside) {
                std::borrow::Cow::Owned(mask) => Some(mask),
                _ => None,
            }
        };
        let buf_ref: &Document = buf;
        let lang_ref: &Lang = lang;
        let mut drawn = std::mem::take(&mut tab.drawn);
        drawn.begin(ctx.fonts_mut(|f| f.layout_no_wrap("m".into(), font.clone(), theme.text)));
        let drawn = std::cell::RefCell::new(drawn);
        let look = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (&font, theme.text, theme.text_dim, hint_format.background, brackets, theme.semantic).hash(&mut hasher);
            (theme.syntax.string, theme.syntax.comment, theme.syntax.type_name, theme.syntax.function, theme.syntax.constant).hash(&mut hasher);
            (settings.font_ligatures, style.spacing.to_bits(), wrap_cols, settings.semantic_highlighting, settings.color_decorators, builtin, unicode).hash(&mut hasher);
            (settings.inlay_hints && !crate::a11y::optimized()).hash(&mut hasher);
            hasher.finish()
        };
        let out = ui
            .scope_builder(UiBuilder::new().max_rect(text_rect), |ui| {
                area.show_viewport(ui, |ui, viewport| {
                    let (content_rect, _) = ui.allocate_exact_size(vec2(content.x.max(viewport.width()), content.y), Sense::hover());
                    let origin = content_rect.min;
                    let clip = ui.clip_rect();
                    let resp = ui.interact(clip, id, Sense::click_and_drag());
                    let caret = tab.sels.last().map_or((0, 0), |s| (s.anchor, s.head));
                    let said = shown.as_ref().map(|d| diff_view::caret_prefix(d, buf_ref.line_of(caret.1))).or_else(|| merging.as_ref().map(|m| merge_view::caret_prefix(m, buf_ref.line_of(caret.1))));
                    crate::a11y::text_node(ui, id, &buf_ref.title, &buf_ref.rope, caret, said.unwrap_or_default());
                    let text_x = origin.x + gutter_w;
                    let row_at = |y: f32| locate((((y - origin.y) / line_h).floor().max(0.0) as usize).min(rows - 1));
                    let first = row_at(origin.y + viewport.min.y).0;
                    let last = (row_at(origin.y + viewport.max.y + line_h).0 + 1).min(total);
                    visible = (first, last);
                    if jumping.is_some() {
                        let shown = (first..last).filter(|line| starts[line + 1] > starts[*line]);
                        let words = shown.flat_map(|line| jump::words(&buf_ref.line_text(line)).into_iter().map(move |c| (line, c)));
                        jump_targets = words.map(|(line, c)| buf_ref.line_start(line) + c).take(jump::MAX).collect();
                    }
                    hl.set_spell(spelling);
                    if !hl.ensure(&buf_ref.rope, first..last, theme, Duration::from_millis(8)) {
                        ui.ctx().request_repaint();
                    }
                    let hl: &Highlighter = hl;
                    if spelling {
                        doc.spell.ensure(buf_ref, hl, first..last, spell_plain);
                    }
                    let elastic = (settings.elastic_tabstops && wrap_cols.is_none()).then(|| {
                        let measure = |s: &str| ui.painter().layout_job(style.apply(LayoutJob::simple_singleline(s.into(), font.clone(), theme.text))).size().x;
                        let has = |l: usize| !elastic::cells(&visible_text(buf_ref, l)).1.is_empty();
                        let (mut a, mut b) = (first, last);
                        // shortcut: blocks are scanned at most 200 lines past the view, so a longer block may align differently while scrolling.
                        while a > 0 && first - a < 200 && has(a - 1) { a -= 1; }
                        while b < total && b - last < 200 && has(b) { b += 1; }
                        let lines: Vec<(usize, Vec<f32>)> = (a..b).map(|l| {
                            let text = visible_text(buf_ref, l);
                            let (indent, cells) = elastic::cells(&text);
                            (indent, cells.into_iter().map(measure).collect())
                        }).collect();
                        (a, elastic::pads(&lines, measure("	")))
                    });
                    let initial_sels = if secret.is_some() || search.is_some() { tab.sels.clone() } else { vec![] };
                    let row_key = |line: usize| -> Option<u64> {
                        if secret.is_some() || search.is_some() || elastic.is_some() || ai.as_ref().is_some_and(|s| s.line == line) {
                            return None;
                        }
                        let from = lang_ref.hints.partition_point(|h| h.line < line);
                        let hints: Vec<_> = lang_ref.hints[from..].iter().take_while(|h| h.line == line).map(|h| (h.col, &h.label)).collect();
                        let (text, spans, tokens) = (buf_ref.rope.line(line), hl.get(line), lang_ref.tokens.get(&line));
                        Some(egui::epaint::util::hash((look, line == 0, text, depths.get(line), spans, tokens, hints, decor::stamp(line, lang_ref))))
                    };
                    let make = |painter: &egui::Painter, line: usize, sels: &[Sel]| -> Row {
                        let text = visible_text(buf_ref, line);
                        let links = if buf_ref.line_len(line) >= 10 { links(&text) } else { vec![] };
                        if let Some(mask) = masked(buf_ref, line, sels) {
                            let len = text.chars().count();
                            let mut cuts = vec![0];
                            if let Some(cols) = wrap_cols { buffer::wrap(text.chars(), cols, |at| cuts.push(at)); }
                            let mut chars = mask.chars();
                            let pieces = cuts.iter().enumerate().map(|(i, &start)| {
                                let end = cuts.get(i + 1).copied().unwrap_or(len);
                                let shown = chars.by_ref().take(end - start).collect();
                                let galley = painter.layout_job(style.apply(LayoutJob::simple_singleline(shown, font.clone(), theme.text)));
                                Piece { start, galley, hints: vec![] }
                            }).collect();
                            return Row { len, pieces, swatches: vec![], odd: vec![], links };
                        }
                        let mut over = lang_ref.tokens.get(&line).filter(|_| settings.semantic_highlighting)
                            .map(|tokens| intel::semantic_colors(&text, tokens, theme)).unwrap_or_default();
                        if let Some(mut depth) = depths.get(line).copied() {
                            let spans = hl.get(line).map(|spans| spans.as_slice()).unwrap_or_default();
                            let (mut index, mut end) = (0, 0);
                            for (at, c) in text.char_indices().filter(|c| "([{)]}".contains(c.1)) {
                                let open = "([{".contains(c);
                                depth = if open { depth } else { depth.saturating_sub(1) };
                                let shade = brackets[depth as usize % 3];
                                depth += open as u32;
                                while index < spans.len() && end + spans[index].0 <= at {
                                    end += spans[index].0;
                                    index += 1;
                                }
                                let syntax = spans.get(index).map(|span| span.1);
                                if syntax != Some(theme.syntax.string) && syntax != Some(theme.syntax.comment) {
                                    over.push((at, at + 1, shade));
                                }
                            }
                            over.sort_unstable_by_key(|o| o.0);
                            over.dedup_by(|next, kept| next.0 < kept.1);
                        }
                        over.extend(search.as_ref().and_then(|s| s.color(&text, line, theme)));
                        let (mut inserts, mut hints) = (vec![], vec![]);
                        let swatches = if settings.color_decorators { decor::swatches(&text, line, lang_ref, builtin) } else { vec![] };
                        for s in &swatches {
                            inserts.push((text.char_indices().nth(s.0).map_or(text.len(), |c| c.0), decor::SWATCH, None));
                            hints.push((s.0, decor::SWATCH.len()));
                        }
                        let ghost = ai.as_ref().filter(|s| s.line == line && !s.first.is_empty());
                        if let Some(s) = ghost {
                            inserts.push((text.char_indices().nth(s.col).map_or(text.len(), |c| c.0), s.first.as_str(), Some(&ghost_format)));
                            hints.push((s.col, s.first.chars().count()));
                        }
                        let from = lang_ref.hints.partition_point(|h| h.line < line);
                        for hint in lang_ref.hints[from..].iter().take_while(|h| h.line == line && settings.inlay_hints && !crate::a11y::optimized()) {
                            let col = lsp::utf16_to_char(text.chars(), hint.col);
                            inserts.push((text.char_indices().nth(col).map_or(text.len(), |c| c.0), hint.label.as_str(), None));
                            hints.push((col, hint.label.chars().count()));
                        }
                        inserts.sort_by_key(|i| i.0);
                        hints.sort_by_key(|h| h.0);
                        let odd = if unicode.0 || unicode.1 { decor::flags(&text, unicode.0, unicode.1, line == 0) } else { vec![] };
                        let len = text.chars().count();
                        let mut cuts = vec![0];
                        if let Some(cols) = wrap_cols {
                            buffer::wrap(text.chars(), cols, |at| cuts.push(at));
                        }
                        let byte = |col: usize| if col >= len { text.len() } else { text.char_indices().nth(col).map_or(text.len(), |c| c.0) };
                        let pieces = (0..cuts.len())
                            .map(|i| {
                                let (start, end, last) = (cuts[i], cuts.get(i + 1).copied().unwrap_or(len), i + 1 == cuts.len());
                                let span = byte(start)..byte(end);
                                let within: Vec<(usize, &str, Option<&TextFormat>)> = inserts.iter().filter(|x| x.0 >= span.start && (x.0 < span.end || last)).copied().collect();
                                let hints = hints.iter().filter(|h| h.0 >= start && (h.0 < end || last)).map(|h| (h.0 - start, h.1)).collect();
                                let mut laid = style.apply(job(&text, span, hl.get(line), &font, theme.text, &over, &within, &hint_format));
                                if let Some(pads) = elastic.as_ref().and_then(|(a, pads)| pads.get(line.checked_sub(*a)?)).filter(|p| !p.is_empty()) {
                                    laid = elastic::apply(laid, pads);
                                }
                                let galley = painter.layout_job(laid);
                                Piece { start, galley, hints }
                            })
                            .collect();
                        Row { len, pieces, swatches, odd, links }
                    };
                    let layout = |painter: &egui::Painter, line: usize, sels: &[Sel]| -> Arc<Row> {
                        let Some(key) = row_key(line) else { return Arc::new(make(painter, line, sels)) };
                        if let Some(row) = drawn.borrow_mut().get(key) {
                            return row;
                        }
                        let row = Arc::new(make(painter, line, sels));
                        drawn.borrow_mut().keep(key, &row);
                        row
                    };
                    let hit = |painter: &egui::Painter, pos: Pos2| -> usize {
                        let (line, lens, piece) = row_at(pos.y);
                        if lens.is_some() {
                            return buf_ref.line_start(line);
                        }
                        buf_ref.line_start(line) + layout(painter, line, &initial_sels).hit(piece, pos.x - text_x)
                    };
                    let vhit = |painter: &egui::Painter, pos: Pos2| -> (usize, usize) {
                        let p = hit(painter, pos);
                        let (line, lens, _) = row_at(pos.y);
                        if !buf_ref.virtual_space || lens.is_some() || p != buf_ref.line_end(line) {
                            return (p, 0);
                        }
                        let end = text_x + layout(painter, line, &initial_sels).x(0, buf_ref.line_len(line));
                        (p, ((pos.x - end) / char_w).round().max(0.0) as usize)
                    };
                    let swatch_box = |x: f32, y: f32| Rect::from_min_size(pos2(x + 2.0, y + ((line_h - swatch_s) / 2.0).round()), vec2(swatch_s, swatch_s));
                    let swatch_at = |painter: &egui::Painter, pos: Pos2| {
                        let (line, lens, piece) = row_at(pos.y);
                        let row = layout(painter, line, &initial_sels);
                        let start = buf_ref.line_start(line);
                        row.swatches.iter().filter(|_| lens.is_none()).find_map(|s| {
                            let at = row.piece(s.0);
                            let r = swatch_box(text_x + row.x(at, s.0), origin.y + (top_of(line) + at) as f32 * line_h);
                            (at == piece && r.expand(2.0).contains(pos)).then_some((start + s.0, start + s.1, s.2, r))
                        })
                    };

                    let painter = ui.painter().clone();
                    zone_y = zone.map(|(line, size, _)| origin.y + (starts[line + 1] - size) as f32 * line_h);
                    let over_zone = |pos: &Pos2| zone_y.zip(zone).is_some_and(|(top, (_, size, _))| {
                        text_rect.contains(*pos) && (top..top + size as f32 * line_h).contains(&pos.y)
                    });
                    drop_at = drop_pos.filter(|p| !over_zone(p)).map(|pos| hit(&painter, pos));
                    let pointer = ui.input(|i| i.pointer.interact_pos()).filter(|p| !over_zone(p));
                    let (pressed, mods, down) = ui.input(|i| (i.pointer.primary_pressed(), i.modifiers, i.pointer.any_down()));
                    let on_lens = pointer.is_some_and(|pos| row_at(pos.y).1.is_some());
                    let ctrl_adds = settings.multi_cursor_modifier == "ctrlCmd";
                    let (adds_cursor, follows_link) = if ctrl_adds { (mods.command, mods.alt) } else { (mods.alt, mods.command) };
                    let fold_x = clip.left() + gutter_w - 12.0 - glyph_w;
                    let over_gutter = resp.hovered() && pointer.is_some_and(|pos| pos.x < clip.left() + gutter_w);
                    let can_fold = |line: usize| folded.iter().any(|f| f.0 == line) || opens(line).is_some();
                    let mut lens_press = false;
                    let line_span = |p: usize| (buf_ref.line_start(buf_ref.line_of(p)), buf_ref.line_start(buf_ref.line_of(p) + 1).min(buf_ref.len()));
                    if let Some(pos) = pointer {
                        if pressed && resp.is_pointer_button_down_on() {
                            resp.request_focus();
                            activated = true;
                            touched = true;
                            pressed_text = true;
                            let (p, v) = vhit(&painter, pos);
                            let boxed = (mods.alt && mods.shift && !on_lens).then(|| tab.sels.last().map_or((p, v), |s| (s.anchor, 0)));
                            tab.box_anchor = boxed;
                            tab.drag_unit = None;
                            if let Some(anchor) = boxed {
                                tab.sels = buf_ref.box_sels(anchor, (p, v));
                                tab.drag_anchor = None;
                            } else if on_lens {
                                lens_press = true;
                                tab.drag_anchor = None;
                            } else if let Some(found) = swatch_at(&painter, pos) {
                                picked = Some(found);
                                tab.drag_anchor = None;
                            } else if let Some(test) = test_at(row_at(pos.y).0).filter(|_| pos.x < clip.left() + bp_w) {
                                test_click = Some((test.2, test.3.clone(), mods.command));
                                tab.drag_anchor = None;
                            } else if marks.is_some() && pos.x < clip.left() + bp_w {
                                bp_action = Some(crate::debug::Gutter::Toggle(row_at(pos.y).0));
                                tab.drag_anchor = None;
                            } else if (clip.left() + gutter_w - 11.0..clip.left() + gutter_w - 2.0).contains(&pos.x)
                                && changes.as_ref().is_some_and(|c| c.iter().any(|change| change.0 == buf_ref.line_of(p)))
                            {
                                change_click = Some(buf_ref.line_of(p));
                                tab.drag_anchor = None;
                            } else if pos.x >= fold_x && pos.x < clip.left() + gutter_w && can_fold(buf_ref.line_of(p)) {
                                toggle_fold = Some(buf_ref.line_of(p));
                                tab.drag_anchor = None;
                            } else if adds_cursor {
                                tab.sels.push(Sel::caret(p));
                                merge_sels(&mut tab.sels);
                                tab.drag_anchor = Some(p);
                            } else if settings.column_selection && !follows_link {
                                let anchor = if mods.shift { tab.sels.last().map_or((p, v), |s| (s.anchor, 0)) } else { (p, v) };
                                tab.box_anchor = Some(anchor);
                                tab.sels = buf_ref.box_sels(anchor, (p, v));
                                tab.drag_anchor = None;
                            } else if mods.shift && let Some(s) = tab.sels.last_mut() {
                                s.head = p;
                                s.goal = None;
                                s.virt = v;
                                tab.drag_anchor = Some(s.anchor);
                            } else {
                                tab.sels = vec![Sel { virt: v, ..Sel::caret(p) }];
                                tab.drag_anchor = Some(p);
                                let count = ui::press_count(ui, id, pos);
                                if !follows_link && count > 1 {
                                    let (a, b) = if count == 2 { buf_ref.word_at(p) } else { line_span(p) };
                                    tab.sels = vec![Sel::new(a, b)];
                                    tab.drag_unit = Some((count, a, b));
                                }
                                if follows_link {
                                    let line = buf_ref.line_of(p);
                                    let (column, dir) = (p - buf_ref.line_start(line), buf_ref.path.as_deref().and_then(Path::parent));
                                    match line_links(ui.ctx(), id, &buf_ref.line_text(line), dir).into_iter().find(|l| l.start <= column && column < l.end).map(|l| l.target) {
                                        Some(Target::Url(url)) => ui::open_url(&url),
                                        Some(Target::File(path, place)) => {
                                            pending.push(Command::OpenPath(path));
                                            pending.extend(place.map(|(line, col)| Command::GoTo(line, col)));
                                        }
                                        None => pending.push(Command::GoToDefinition),
                                    }
                                }
                            }
                        } else if resp.dragged_by(PointerButton::Primary) {
                            let (p, v) = vhit(&painter, pos);
                            if let Some(anchor) = tab.box_anchor {
                                tab.sels = buf_ref.box_sels(anchor, (p, v));
                            } else if let Some((count, a, b)) = tab.drag_unit {
                                let (c, d) = if count == 2 { buf_ref.word_at(p) } else { line_span(p) };
                                tab.sels = vec![if c < a { Sel::new(b, c) } else { Sel::new(a, d.max(b)) }];
                            } else if let Some(anchor) = tab.drag_anchor
                                && let Some(s) = tab.sels.iter_mut().find(|s| s.anchor == anchor)
                            {
                                s.head = p;
                                s.goal = None;
                                s.virt = v;
                            }
                            touched = true;
                            ui::drag_scroll(ui, clip, pos);
                        }
                        if resp.double_clicked() && !on_lens {
                            let (a, b) = buf_ref.word_at(hit(&painter, pos));
                            tab.sels = vec![Sel::new(a, b)];
                            if search.is_some() && search_editor::target(buf_ref, buf_ref.line_of(a)).is_some() {
                                pending.push(Command::GoToDefinition);
                            }
                        }
                        if resp.triple_clicked() && !on_lens {
                            let (a, b) = line_span(hit(&painter, pos));
                            tab.sels = vec![Sel::new(a, b)];
                        }
                        if resp.secondary_clicked() && !on_lens {
                            let line = (marks.is_some() && pos.x < clip.left() + bp_w).then(|| row_at(pos.y).0);
                            let p = hit(&painter, pos);
                            ui.data_mut(|d| {
                                d.insert_temp(id.with("bp_menu"), line);
                                d.insert_temp(id.with("cursor_menu"), p);
                            });
                            if !tab.sels.iter().any(|s| s.start() <= p && p <= s.end()) {
                                tab.sels = vec![Sel::caret(p)];
                            }
                        }
                        if resp.hovered() && pos.x > clip.left() + gutter_w && !on_lens {
                            ui.ctx().set_cursor_icon(CursorIcon::Text);
                        }
                        if resp.hovered() && !down && !on_lens && pos.x > text_x && pos.y < origin.y + rows as f32 * line_h {
                            let p = hit(&painter, pos);
                            let (a, b) = buf_ref.word_at(p);
                            let (line, _, piece) = row_at(pos.y);
                            linked_over = Some(line);
                            let row = layout(&painter, line, &tab.sels);
                            let inside = row.pieces.get(piece).is_some_and(|part| pos.x - text_x <= part.galley.size().x);
                            if inside && a < b && buf_ref.rope.get_char(a).is_some_and(is_word) {
                                over_word = Some((a, b));
                            }
                            let start = buf_ref.line_start(line);
                            let column = p - start;
                            let under = if inside && column > 0 && row.x(piece, column) > pos.x - text_x { p - 1 } else { p };
                            if inside && intel::problem_at(problems, intel::to_lsp(buf_ref, under)) {
                                over_problem = Some((under, under + 1));
                            }
                            if inside && spelling {
                                over_spell = doc.spell.hover(buf_ref, under);
                            }
                            if follows_link && inside {
                                let dir = buf_ref.path.as_deref().and_then(Path::parent);
                                ctrl_span = match line_links(ui.ctx(), id, &buf_ref.line_text(line), dir).into_iter().find(|l| l.start <= column && column < l.end) {
                                    Some(link) => Some((start + link.start, start + link.end)),
                                    None => over_word.filter(|_| lang_ref.attached),
                                };
                            }
                            if ctrl_span.is_some() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                        }
                    }
                    if resp.drag_stopped() {
                        merge_sels(&mut tab.sels);
                    }
                    resp.context_menu(|ui| {
                        use Command::*;
                        if let (Some(line), Some((list, ..))) = (ui.data(|d| d.get_temp::<Option<usize>>(id.with("bp_menu"))).flatten(), &marks) {
                            bp_action = crate::debug::gutter_menu(ui, list, line).or(bp_action);
                            return;
                        }
                        ui.set_min_width(230.0);
                        ui::menu_pad(ui);
                        if path.is_some() && !diffed && self.marks.cursor.allows(&RunToCursor) {
                            for cmd in [RunToCursor, JumpToCursor] {
                                if self.marks.cursor.allows(&cmd) && ui::menu_item(ui, cmd.label()).clicked() {
                                    if let Some(p) = ui.data(|d| d.get_temp::<usize>(id.with("cursor_menu"))) {
                                        tab.sels = vec![Sel::caret(p.min(buf_ref.len()))];
                                    }
                                    activated = true;
                                    resp.request_focus();
                                    pending.push(cmd);
                                    ui.close();
                                }
                            }
                            ui.separator();
                        }
                        if let Some(file) = path.as_ref().filter(|p| crate::live_server::is_html(p))
                            && ui::menu_item(ui, "Open with Live Server").clicked()
                        {
                            pending.push(OpenWithLiveServerAt(file.clone()));
                            ui.close();
                        }
                        let word = tab.sels.first().filter(|_| spelling).and_then(|sel| spell::menu_entry(buf_ref, &doc.spell, sel));
                        if let Some((cmd, label)) = word {
                            if ui::menu_item(ui, &label).clicked() {
                                pending.push(cmd);
                                ui.close();
                            }
                            ui.separator();
                        }
                        let lines = diff_view::line_commands(shown.as_deref(), changes.as_ref(), buf_ref, &tab.sels);
                        for cmd in &lines {
                            let keys = command::shortcut_text(ui.ctx(), cmd).unwrap_or_default();
                            if ui::menu_item_with(ui, cmd.label(), cmd.label(), true, &keys).clicked() {
                                pending.push(cmd.clone());
                                ui.close();
                            }
                        }
                        if !lines.is_empty() {
                            ui.separator();
                        }
                        for item in crate::menus::resolve("editor.context", &settings.menus) {
                            let cmd = match item {
                                crate::menus::Entry::Cmd(cmd) => cmd,
                                crate::menus::Entry::Special(crate::menus::MARK_STYLE) => {
                                    if let Some(cmd) = mark_style::menu(ui, theme) {
                                        activated = true;
                                        resp.request_focus();
                                        pending.push(cmd);
                                        ui.close();
                                    }
                                    continue;
                                }
                                crate::menus::Entry::Special(_) => continue,
                                crate::menus::Entry::Sep => {
                                    ui.separator();
                                    continue;
                                }
                            };
                            let keys = command::shortcut_text(ui.ctx(), &cmd).unwrap_or_default();
                            if ui::menu_item_with(ui, cmd.label(), cmd.label(), true, &keys).clicked() {
                                pending.push(cmd);
                                ui.close();
                            }
                        }
                        if hl.language == "Markdown" && !diffed && !buf_ref.read_only {
                            ui.separator();
                            for cmd in [MarkdownToggleBold, MarkdownToggleItalic, MarkdownFormatTable, MarkdownCreateToc, MarkdownUpdateToc] {
                                let keys = command::shortcut_text(ui.ctx(), &cmd).unwrap_or_default();
                                if ui::menu_item_with(ui, cmd.label(), cmd.label(), true, &keys).clicked() {
                                    pending.push(cmd);
                                    ui.close();
                                }
                            }
                        }
                    });

                    let single = tab.sels.len() == 1 && tab.sels[0].is_empty();
                    let current_line = single.then(|| buf_ref.line_of(tab.sels[0].head));
                    let bracket = if single && settings.match_brackets != "never" { buf_ref.matching_bracket(tab.sels[0].head) } else { None };
                    let cursor_line = buf_ref.line_of(tab.sels[0].head);
                    let same = tab.sels.first().filter(|s| settings.selection_highlight && tab.sels.len() == 1 && !s.is_empty() && s.end() - s.start() <= 200);
                    let same = same.map(|s| (s.start(), buf_ref.rope.slice(s.start()..s.end()).to_string())).filter(|(_, t)| !t.contains('\n') && !t.trim().is_empty());
                    let linked = tab.link.shown(buf_ref, &tab.sels);
                    let uses: &[(usize, usize)] = if single && lang_ref.marked == Some((buf_ref.version, tab.sels[0].head)) { &lang_ref.marks } else { &[] };

                    if tab.carets.len() != tab.sels.len() { tab.carets.clear(); }
                    tab.carets.resize(tab.sels.len(), None);
                    let mut targets = vec![None; tab.sels.len()];
                    for column in &settings.rulers {
                        painter.vline(text_x + *column as f32 * char_w, clip.y_range(), Stroke::new(1.0, ui::with_alpha(theme.border, 0.8)));
                    }
                    for line in (first..last).filter(|line| starts[line + 1] > starts[*line]) {
                        let y = origin.y + top_of(line) as f32 * line_h;
                        let start = buf_ref.line_start(line);
                        let row = layout(&painter, line, &tab.sels);
                        let len = row.len;
                        if wrap_cols.is_none() {
                            ui.expand_to_include_x(text_x + row.x(0, len) + spare * char_w);
                        }
                        let bottom = y + row.pieces.len() as f32 * line_h;
                        let at = |column: usize| {
                            let piece = row.piece(column.min(len));
                            pos2(text_x + row.x(piece, column.min(len)), y + piece as f32 * line_h)
                        };
                        let spans = |from: usize, to: usize| -> Vec<(f32, f32, f32)> {
                            let part = |piece: usize| {
                                let (a, b) = (from.max(row.pieces[piece].start), to.min(row.end(piece)));
                                (a < b).then(|| (text_x + row.x(piece, a), text_x + row.x(piece, b), y + piece as f32 * line_h))
                            };
                            (0..row.pieces.len()).filter_map(part).collect()
                        };
                        let indent = buf_ref.rope.line(line).chars().take_while(|c| *c == ' ' || *c == '\t').count();
                        if let Some(index) = lens_at(line) {
                            let lens = lang_ref.lens.get(index);
                            let server: Vec<(usize, &lsp::CodeLens)> =
                                lang_ref.code_lens.iter().enumerate().filter(|(_, l)| l.0.line.min(total - 1) == line).map(|(at, l)| (at, &l.0)).collect();
                            let interface = lens.is_some_and(|lens| lens.symbol.kind == 11);
                            let mut items: Vec<(String, bool, Option<intel::LensClick>, bool)> = vec![];
                            for (found, noun, impls) in lens.into_iter().flat_map(|lens| [(&lens.refs, "reference", false), (&lens.impls, "implementation", true)]) {
                                if (impls && !interface) || server.iter().any(|(_, l)| l.title.contains(noun)) {
                                    continue;
                                }
                                let text = match found.as_ref().map(Vec::len) {
                                    Some(1) => format!("1 {noun}"),
                                    Some(count) => format!("{count} {noun}s"),
                                    None => format!("... {noun}s"),
                                };
                                items.push((text, found.is_some(), found.is_some().then_some(intel::LensClick::Own(index, impls)), true));
                            }
                            for (at, l) in &server {
                                let ready = !l.title.is_empty();
                                let click = (ready && intel::runs_lens(&l.command, &offered)).then_some(intel::LensClick::Server(*at));
                                items.push((if ready { l.title.clone() } else { "...".into() }, ready, click, l.raw["command"].is_null()));
                            }
                            if index == HTTP_LENS {
                                let busy = self.http.running();
                                items.push((if busy { "Sending... (Ctrl+Alt+R to resend)".into() } else { "Send Request".into() }, true, Some(intel::LensClick::Http(line)), false));
                            }
                            if index == CELL_LENS {
                                items.extend([("Run Cell", 0u8), ("Run Above", 1), ("Run Below", 2)].map(|(text, which)| (text.to_owned(), true, Some(intel::LensClick::Cell(line, which)), false)));
                            }
                            let mut x = at(indent).x;
                            for (n, (text, ready, click, counts)) in items.into_iter().enumerate() {
                                if n > 0 {
                                    x = painter.text(pos2(x, y - line_h / 2.0 + 1.0), Align2::LEFT_CENTER, " | ", lens_font.clone(), ui::with_alpha(theme.text_dim, 0.5)).right();
                                }
                                let galley = painter.layout_no_wrap(text, lens_font.clone(), Color32::PLACEHOLDER);
                                let r = Rect::from_min_size(pos2(x, y - line_h + (line_h - galley.size().y) / 2.0 + 1.0), galley.size());
                                let over = click.is_some() && on_lens && resp.hovered() && pointer.is_some_and(|p| r.expand(3.0).contains(p));
                                if over {
                                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    if lens_press {
                                        lens_open = click;
                                    }
                                }
                                x = r.right();
                                if !ready {
                                    ui::shimmer_text(&painter, theme, r.min, galley);
                                    continue;
                                }
                                let color = if over { theme.accent } else { ui::with_alpha(theme.text_dim, 0.85) };
                                let phase = (now - lang_ref.swept) / intel::SWEEP;
                                if counts && !over && (0.0..1.0).contains(&phase) {
                                    ui::sweep_text(&painter, theme, r.min, galley, color, phase as f32);
                                    continue;
                                }
                                painter.galley(r.min, galley, color);
                            }
                        }
                        if current_line == Some(line) && matches!(settings.render_line_highlight.as_str(), "line" | "all") {
                            let band = Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom));
                            painter.rect_filled(band, CornerRadius::ZERO, ui::mix(theme.bg, theme.hover, 0.4));
                            ui::contrast_border(&painter, theme, band, theme.border);
                        }
                        if marks.as_ref().is_some_and(|m| m.1.contains(&line)) || band == Some(line) {
                            let band = Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom));
                            painter.rect_filled(band, CornerRadius::ZERO, ui::with_alpha(theme.warning, 0.14));
                        }
                        if paired.binary_search(&line).is_ok() {
                            let band = Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom));
                            painter.rect_filled(band, CornerRadius::ZERO, ui::with_alpha(theme.accent, 0.16));
                        }
                        if let Some(d) = &shown {
                            diff_view::tint(&painter, theme, d, line, Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom)), &|column| at(column).x);
                        }
                        if let Some(m) = &merging {
                            merge_view::tint(&painter, theme, m, line, Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom)));
                        }
                        if settings.guides {
                            let blank = |l: &usize| buf_ref.indent_of(*l) >= buf_ref.line_len(*l);
                            let model = if blank(&line) { (line + 1..(line + 40).min(total)).find(|l| !blank(l)) } else { Some(line) };
                            for column in (0..model.map_or(0, |l| lead_cols(buf_ref, l))).step_by(guide_step) {
                                let lit = active_guide.is_some_and(|(open, close, at)| line > open && line < close && at == column);
                                let color = if lit { ui::with_alpha(theme.accent, 0.7) } else { ui::with_alpha(theme.border, 0.7) };
                                painter.vline(text_x + column as f32 * char_w, y..=bottom, Stroke::new(1.0, color));
                            }
                        }
                        for (x0, x1, y) in scope.into_iter().flat_map(|(a, b)| spans(a.saturating_sub(start), b.saturating_sub(start))) {
                            painter.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), CornerRadius::ZERO, ui::with_alpha(theme.accent, 0.09));
                        }
                        if let Some(marked) = styled.lines.get(&line) {
                            for &(a, b, style) in marked {
                                let color = ui::mix(theme.bg, theme.mark_styles[style as usize], if theme.contrast { 0.30 } else { 0.38 });
                                for (x0, x1, y) in spans(a, b) {
                                    painter.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), CornerRadius::same(2), color);
                                }
                                if b > len {
                                    painter.rect_filled(Rect::from_min_size(at(len), vec2(char_w * 0.6, line_h)), CornerRadius::same(2), color);
                                }
                            }
                        }
                        let from = matches.partition_point(|m| m.1 <= start);
                        let found = search.as_ref().map(|s| s.found(&buf_ref.line_text(line), line)).unwrap_or_default();
                        let found = found.into_iter().map(|(a, b)| (start + a, start + b));
                        for m in matches[from..].iter().take_while(|m| m.0 <= start + len).copied().chain(found) {
                            for (x0, x1, y) in spans(m.0.saturating_sub(start), m.1 - start) {
                                let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h));
                                painter.rect_filled(r, CornerRadius::same(2), ui::with_alpha(theme.accent, 0.25));
                            }
                        }
                        for s in tab.sels.iter().filter(|s| !s.is_empty() && s.end() >= start && s.start() <= start + len) {
                            for (x0, x1, y) in spans(s.start().saturating_sub(start), s.end() - start) {
                                painter.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), CornerRadius::same(2), theme.selection);
                                ui::contrast_border(&painter, theme, Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), theme.accent);
                            }
                            if s.end() > start + len {
                                painter.rect_filled(Rect::from_min_size(at(len), vec2(char_w * 0.6, line_h)), CornerRadius::same(2), theme.selection);
                            } else if s.virt > 0 && s.head == start + len {
                                painter.rect_filled(Rect::from_min_size(at(len), vec2(char_w * s.virt as f32, line_h)), CornerRadius::same(2), theme.selection);
                            }
                        }
                        if let Some((at_sel, needle)) = &same {
                            let text = visible_text(buf_ref, line);
                            let (mut byte, mut column) = (0, 0);
                            for (at, _) in text.match_indices(needle.as_str()) {
                                column += text[byte..at].chars().count();
                                byte = at;
                                if start + column == *at_sel {
                                    continue;
                                }
                                for (x0, x1, y) in spans(column, column + needle.chars().count()) {
                                    let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h));
                                    painter.rect_filled(r, CornerRadius::same(2), ui::with_alpha(theme.selection, 0.5));
                                }
                            }
                        }
                        for (a, b) in uses.iter().filter(|(a, b)| *b > start && *a <= start + len) {
                            for (x0, x1, y) in spans(a.saturating_sub(start), b - start) {
                                painter.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), CornerRadius::same(2), ui::with_alpha(theme.selection, 0.5));
                            }
                        }
                        for (a, b) in linked.iter().filter(|(a, b)| *b > start && *a <= start + len) {
                            for (x0, x1, y) in spans(a.saturating_sub(start), b - start) {
                                let r = Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h));
                                painter.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.0, ui::with_alpha(theme.accent, 0.6)), StrokeKind::Inside);
                            }
                        }
                        if let Some((a, b)) = bracket {
                            for p in [a, b].into_iter().filter(|p| *p >= start && *p < start + len) {
                                for (x0, x1, y) in spans(p - start, p - start + 1) {
                                    let r = Rect::from_min_max(pos2(x0, y + 1.0), pos2(x1, y + line_h - 1.0));
                                    painter.rect(r, CornerRadius::same(2), ui::with_alpha(theme.accent, 0.12), Stroke::new(1.0, ui::with_alpha(theme.accent, 0.7)), StrokeKind::Inside);
                                }
                            }
                        }
                        if let Some(s) = &ai {
                            ai_inline::paint_line(ui, theme, s, line, (start, len, bottom), (first, last, line_h), &at, &spans, (&font, style));
                        }
                        for (index, piece) in row.pieces.iter().enumerate() {
                            let top = y + index as f32 * line_h + (line_h - piece.galley.size().y) / 2.0;
                            painter.galley(pos2(text_x, top), piece.galley.clone(), theme.text);
                        }
                        if let Some(typed) = &jumping {
                            let from = jump_targets.partition_point(|p| *p < start);
                            for (index, pos) in jump_targets.iter().enumerate().skip(from).take_while(|(_, p)| **p <= start + len) {
                                jump::paint(&painter, theme, at(pos - start), &jump::label(index), typed, &font, line_h);
                            }
                        }
                        let over = |r: Rect| resp.hovered() && pointer.is_some_and(|p| r.expand(2.0).contains(p));
                        for s in &row.swatches {
                            let piece = row.piece(s.0);
                            let r = swatch_box(text_x + row.x(piece, s.0), y + piece as f32 * line_h);
                            decor::paint_swatch(&painter, theme, r, s.2);
                            if over(r) {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            if pick_caret && (start + s.0..=start + s.1).contains(&tab.sels[0].head) {
                                picked = Some((start + s.0, start + s.1, s.2, r));
                            }
                        }
                        for (column, c, ascii) in &row.odd {
                            let piece = row.piece(*column);
                            let (x0, x1) = (text_x + row.x(piece, *column), text_x + row.x(piece, column + 1));
                            let half = ((x1 - x0) / 2.0).max(2.0);
                            let top = y + piece as f32 * line_h;
                            let r = Rect::from_min_max(pos2((x0 + x1) / 2.0 - half, top + 1.0), pos2((x0 + x1) / 2.0 + half, top + line_h - 1.0));
                            painter.rect_stroke(r, CornerRadius::same(2), Stroke::new(1.0, theme.warning), StrokeKind::Inside);
                            if over(r) {
                                resp.clone().on_hover_text_at_pointer(decor::describe(*c, *ascii));
                            }
                        }
                        let last = row.pieces.last().unwrap();
                        let mut after = pos2(text_x + last.galley.size().x + char_w * 3.0, bottom - line_h / 2.0);
                        if secret.is_none() && !diffed && settings.inline_values && stopped.is_some_and(|stop| (stop.saturating_sub(50)..=stop).contains(&line)) {
                            let label = self.marks.inline_label(&buf_ref.line_text(line));
                            if !label.is_empty() {
                                after.x = painter.text(after, Align2::LEFT_CENTER, label, font.clone(), theme.text_dim).right() + char_w * 3.0;
                                if wrap_cols.is_none() {
                                    ui.expand_to_include_x(after.x);
                                }
                            }
                        }
                        if settings.inline_diagnostics && !diffed && secret.is_none() && ai.as_ref().is_none_or(|s| !s.points_from(line))
                            && let Some((severity, message)) = line_errors::worst(problems, line)
                        {
                            if folded.iter().any(|f| f.0 == line) {
                                after.x += char_w;
                            }
                            let room = clip.right() - after.x - char_w;
                            if room > char_w * 6.0 {
                                let drawn = ui::fit(ui, after, Align2::LEFT_CENTER, &message, FontId::proportional(settings.font_size), intel::severity_color(theme, severity), room);
                                after.x = drawn.right() + char_w * 3.0;
                            }
                        }
                        if is_active && settings.inline_blame && !buf_ref.large && buf_ref.line_of(tab.sels[0].head) == line
                            && let Some(label) = doc.blame.inline(line)
                        {
                            let room = clip.right() - after.x - char_w;
                            if room > char_w * 6.0 {
                                let color = ui::with_alpha(theme.text_dim, 0.75);
                                let galley = ui::elide(ui, &label, FontId::proportional(settings.font_size), color, room);
                                let drawn = Align2::LEFT_CENTER.anchor_size(after, galley.size());
                                after.x = drawn.right() + char_w * 3.0;
                                if matches!(doc.blame.line(line), Some(Some(_))) {
                                    ui.interact(drawn, id.with("blame_card"), Sense::hover()).on_hover_ui(|ui| doc.blame.card(ui, theme, line, pending));
                                } else {
                                    ui::elided_tip(ui, drawn, &galley, &label);
                                }
                                painter.galley(drawn.min, galley, color);
                            }
                        }
                        if let Some((_, message)) = test_marks.as_ref().and_then(|m| m.failures.iter().find(|f| f.0 == line)) {
                            painter.rect_filled(Rect::from_min_max(pos2(clip.left(), y), pos2(clip.right(), bottom)), CornerRadius::ZERO, ui::with_alpha(theme.error, 0.08));
                            painter.text(after, Align2::LEFT_CENTER, message, FontId::proportional(settings.font_size), theme.error);
                        }
                        for (x0, x1, y) in row.links.iter().flat_map(|link| spans(link.0, link.1)) {
                            painter.hline(x0..=x1, y + line_h - 2.0, Stroke::new(1.0, ui::with_alpha(theme.accent, 0.7)));
                        }
                        if let Some((from, to)) = ctrl_span.filter(|span| span.0 >= start && span.1 <= start + len) {
                            for (x0, x1, y) in spans(from - start, to - start) {
                                painter.hline(x0..=x1, y + line_h - 2.0, Stroke::new(1.0, theme.accent));
                            }
                        }
                        if settings.render_whitespace != "none" && masked(buf_ref, line, &tab.sels).is_none() {
                            let dim = Stroke::new(1.0, ui::with_alpha(theme.text_dim, 0.5));
                            let chars: Vec<char> = buf_ref.rope.line(line).chars().take(len).collect();
                            let selected = |column: usize| tab.sels.iter().any(|s| s.start() <= start + column && start + column < s.end());
                            let shown = |column: usize| prefs::show_whitespace(&settings.render_whitespace, &chars, column, selected(column));
                            for (column, c) in chars.iter().copied().enumerate().filter(|c| (c.1 == ' ' || c.1 == '\t') && shown(c.0)) {
                                let piece = row.piece(column);
                                let (x0, x1) = (text_x + row.x(piece, column), text_x + row.x(piece, column + 1));
                                let mid = y + piece as f32 * line_h + line_h / 2.0;
                                if c == ' ' {
                                    painter.circle_filled(pos2((x0 + x1) / 2.0, mid), 1.0, dim.color);
                                } else {
                                    painter.hline(x0 + 2.0..=x1 - 2.0, mid, dim);
                                    painter.line_segment([pos2(x1 - 5.0, mid - 3.0), pos2(x1 - 2.0, mid)], dim);
                                    painter.line_segment([pos2(x1 - 5.0, mid + 3.0), pos2(x1 - 2.0, mid)], dim);
                                }
                            }
                        }
                        if folded.iter().any(|f| f.0 == line) {
                            let end = at(len);
                            let mark = Rect::from_min_size(pos2(end.x + char_w * 0.5, end.y + 3.0), vec2(char_w * 2.5, line_h - 6.0));
                            painter.rect_filled(mark, CornerRadius::same(3), ui::mix(theme.bg, theme.hover, 0.9));
                            painter.text(mark.center(), Align2::CENTER_CENTER, icons::DOTS_THREE, FontId::proportional(settings.font_size), theme.text_dim);
                        }
                        if spelling {
                            for &(from, to) in doc.spell.get(line) {
                                for (x0, x1, y) in spans(from, to) {
                                    painter.extend(egui::Shape::dotted_line(&[pos2(x0, y + line_h - 2.0), pos2(x1, y + line_h - 2.0)], theme.spell, 3.0, 0.8));
                                }
                            }
                        }
                        for (color, name, sels) in &peers {
                            for (i, &(anchor, head)) in sels.iter().enumerate() {
                                let (from, to) = (anchor.min(head), anchor.max(head));
                                if from < start + len && to > start {
                                    for (x0, x1, y) in spans(from.max(start) - start, to.min(start + len) - start) {
                                        painter.rect_filled(Rect::from_min_max(pos2(x0, y), pos2(x1, y + line_h)), CornerRadius::ZERO, ui::with_alpha(*color, 0.25));
                                    }
                                }
                                if head >= start && head <= start + len {
                                    let p = at(head - start);
                                    painter.vline(p.x, p.y..=p.y + line_h, Stroke::new(2.0, *color));
                                    if i == 0 {
                                        let label = ui::elide(ui, name, FontId::proportional(ui::SMALL), theme.bg, 160.0);
                                        let r = Rect::from_min_size(pos2(p.x, p.y - label.size().y), label.size() + vec2(6.0, 0.0));
                                        painter.rect_filled(r, CornerRadius::same(2), *color);
                                        painter.galley(pos2(r.left() + 3.0, r.top()), label, theme.bg);
                                    }
                                }
                            }
                        }
                        let upto = problems.partition_point(|d| d.start.0 <= line);
                        for problem in problems[..upto].iter().filter(|d| d.end.0 >= line) {
                            let column = |at: lsp::Pos| lsp::utf16_to_char(buf_ref.rope.line(line).chars(), at.1).min(len);
                            let from = if problem.start.0 == line { column(problem.start) } else { indent.min(len) };
                            let to = if problem.end.0 == line { column(problem.end) } else { len };
                            let first = at(from);
                            let color = intel::severity_color(theme, problem.severity);
                            match problem.severity {
                                4.. if problem.start.0 == line => intel::squiggle(&painter, first.x, first.x + 5.0, first.y + line_h - 2.5, color),
                                4.. => {}
                                _ if to <= from => intel::squiggle(&painter, first.x, first.x + char_w, first.y + line_h - 2.5, color),
                                _ => spans(from, to).into_iter().for_each(|(x0, x1, y)| intel::squiggle(&painter, x0, x1, y + line_h - 2.5, color)),
                            }
                        }
                        for (i, s) in tab.sels.iter().enumerate().filter(|(_, s)| s.head >= start && s.head <= start + len) {
                            targets[i] = Some(at(s.head - start) + vec2(s.virt as f32 * char_w, 0.0));
                        }
                        let within = |pos: usize| pos >= start && pos <= start + len;
                        if let Some(head) = tab.sels.first().map(|s| s.head).filter(|head| within(*head)) {
                            caret_at = Some(at(head - start));
                        }
                        if let Some((word, _)) = hover_word.filter(|word| within(word.0)) {
                            hover_at = Some(at(word - start));
                        }
                    }

                    for ((slot, sel), target) in tab.carets.iter_mut().zip(&tab.sels).zip(targets) {
                        let Some(target) = target else { *slot = None; continue };
                        let mode = settings.cursor_smooth_caret_animation.as_str();
                        let mode = if mode == "explicit" && typed_move && !pressed_text { "off" } else { mode };
                        let p = origin + typography::Caret::position_for(slot, &ctx, target - origin, sel.head, buf_ref.version, mode, now);
                        let color = ui::with_alpha(theme.accent, caret_alpha);
                        match prefs::caret_rect(if vim_block { "block" } else { &settings.cursor_style }, p.x, p.y, line_h, char_w) {
                            (caret, true) if caret.width() > 2.0 && caret.height() > 3.0 => painter.rect_filled(caret, CornerRadius::ZERO, ui::with_alpha(color, 0.6)),
                            (caret, true) => painter.rect_filled(caret, CornerRadius::ZERO, color),
                            (caret, false) => painter.rect_stroke(caret, CornerRadius::ZERO, Stroke::new(1.0, color), StrokeKind::Inside),
                        };
                    }
                    let gutter = Rect::from_min_max(clip.min, pos2(clip.left() + gutter_w - 4.0, clip.bottom()));
                    painter.rect_filled(gutter, CornerRadius::ZERO, theme.bg);
                    if let Some(line) = current_line.filter(|l| (first..last).contains(l) && matches!(settings.render_line_highlight.as_str(), "gutter" | "all")) {
                        let y = origin.y + top_of(line) as f32 * line_h;
                        let band = Rect::from_min_max(pos2(gutter.left(), y), pos2(gutter.right(), y + line_h));
                        painter.rect_filled(band, CornerRadius::ZERO, ui::mix(theme.bg, theme.hover, 0.4));
                    }
                    let number_font = FontId::monospace(settings.font_size - 1.0);
                    let bp_hover = pointer.filter(|pos| resp.hovered() && pos.x < clip.left() + bp_w).map(|pos| row_at(pos.y).0);
                    let inline_x = (gutter.right() - 10.0 - glyph_w - (total.to_string().len().max(3) + 1) as f32 * glyph_w, fold_x + glyph_w / 2.0);
                    for line in (first..last).filter(|line| starts[line + 1] > starts[*line]) {
                        let y = origin.y + top_of(line) as f32 * line_h + line_h / 2.0;
                        if let Some(hits) = test_marks.as_ref().and_then(|m| m.coverage.as_ref()?.get(&line)) {
                            let tint = Rect::from_min_max(pos2(clip.left() + bp_w, y - line_h / 2.0), pos2(gutter.right() - 8.0, y + line_h / 2.0));
                            painter.rect_filled(tint, CornerRadius::ZERO, ui::with_alpha(if *hits > 0 { theme.added } else { theme.deleted }, 0.22));
                        }
                        if let Ok(at) = heat.binary_search_by_key(&line, |h| h.line) {
                            let tint = Rect::from_min_max(pos2(clip.left() + bp_w, y - line_h / 2.0), pos2(gutter.right() - 8.0, y + line_h / 2.0));
                            painter.rect_filled(tint, CornerRadius::ZERO, heat[at].color(theme));
                        }
                        let test = test_at(line);
                        let bulb = bulb_line.filter(|b| b.0 == line && test.is_none() && !marks.as_ref().is_some_and(|m| m.0.iter().any(|bp| bp.line == line)));
                        if bookmarked.contains(&line) {
                            let at = pos2(clip.left() + bp_w / 2.0 + 1.0, y);
                            painter.text(at, Align2::CENTER_CENTER, icons::BOOKMARK_SIMPLE, FontId::proportional(settings.font_size - 1.0), theme.accent);
                        }
                        if let Some((list, stopped, live)) = &marks {
                            let center = pos2(clip.left() + bp_w / 2.0 + 1.0, y);
                            crate::debug::paint_gutter(&painter, theme, list, *live, stopped.contains(&line), line, center, (line_h * 0.26).min(glyph_w * 0.8), bp_hover == Some(line) && test.is_none() && bulb.is_none());
                        }
                        if let Some((_, quick)) = bulb {
                            let size = line_h.min(bp_w);
                            let mut slot = ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(pos2(clip.left() + bp_w / 2.0 + 1.0, y), vec2(size, size))));
                            let tip = command::shortcut_text(ui.ctx(), &Command::QuickFix).map_or("Show Code Actions".into(), |keys| format!("Show Code Actions ({keys})"));
                            bulb_click |= ui::icon_button(&mut slot, theme, icons::LIGHTBULB, size, quick, &tip).clicked();
                        }
                        if let Some(test) = test {
                            crate::testing::paint_glyph(&painter, theme, test.1, pos2(clip.left() + bp_w / 2.0 + 1.0, y), (line_h * 0.62).min(glyph_w * 1.6));
                        }
                        let color = if current_line == Some(line) { theme.text } else { ui::with_alpha(theme.text_dim, 0.75) };
                        if let Some(number) = prefs::line_label(&settings.line_numbers, line, cursor_line) {
                            painter.text(pos2(gutter.right() - 10.0 - glyph_w, y), Align2::RIGHT_CENTER, number, number_font.clone(), color);
                        }
                        if let Some(d) = shown.as_ref().filter(|d| d.inline) {
                            diff_view::inline_number(&painter, theme, d, line, (inline_x.0, inline_x.1, y), &number_font, color);
                        }
                        let closed = folded.iter().any(|f| f.0 == line);
                        if closed || (over_gutter && opens(line).is_some()) {
                            let icon = if closed { icons::CARET_RIGHT } else { icons::CARET_DOWN };
                            painter.text(pos2(fold_x + glyph_w / 2.0, y), Align2::CENTER_CENTER, icon, FontId::proportional(settings.font_size - 2.0), theme.text_dim);
                        }
                    }
                    let hot = pointer.filter(|_| over_gutter).map(|pos| row_at(pos.y).0).and_then(|line| heat.iter().find(|h| h.line == line));
                    if let Some(hot) = hot {
                        resp.clone().on_hover_text_at_pointer(hot.tip());
                    }
                    if let Some(line) = ai.as_ref().and_then(|s| s.arrow).filter(|l| (first..last).contains(l)) {
                        let y = origin.y + top_of(line) as f32 * line_h + line_h / 2.0;
                        painter.text(pos2(clip.left() + bp_w / 2.0 + 1.0, y), Align2::CENTER_CENTER, icons::ARROW_RIGHT, FontId::proportional(settings.font_size), theme.accent);
                    }
                    if let Some(d) = shown.as_mut() {
                        let pad_top = |line: usize| {
                            let size = pads.iter().find(|p| p.0 == line).map_or(0, |p| p.1);
                            origin.y + (starts[line.min(total)] as f32 - size as f32) * line_h
                        };
                        let numbers = (text_x, inline_x.0, inline_x.1);
                        diff_view::paint_pads(&painter, theme, d, &pads, &pad_top, (first, last), clip, numbers, &font, style, line_h, settings.hide_secrets);
                    }
                    if merging.is_some() {
                        merge_view::paint_pads(&painter, theme, &pads, &starts, (first, last), origin.y, clip, line_h);
                    }
                    if let Some(changes) = &changes {
                        let from = changes.partition_point(|c| c.0 < first);
                        for (line, kind, staged) in changes[from..].iter().take_while(|c| c.0 <= last) {
                            let (top, end) = if *line < total { (top_of(*line), starts[line + 1] as usize) } else { (rows, rows) };
                            let (y, below) = (origin.y + top as f32 * line_h, origin.y + end as f32 * line_h);
                            let x = gutter.right() - 6.0;
                            if end <= top && *line < total {
                                continue;
                            }
                            let (r, color) = match kind {
                                LineChange::Added => (Rect::from_min_max(pos2(x, y), pos2(x + 3.0, below)), theme.added),
                                LineChange::Modified => (Rect::from_min_max(pos2(x, y), pos2(x + 3.0, below)), theme.modified),
                                LineChange::Deleted => (Rect::from_min_max(pos2(x, y - 2.0), pos2(x + 6.0, y + 2.0)), theme.deleted),
                            };
                            painter.rect_filled(r, CornerRadius::ZERO, if *staged { ui::with_alpha(color, 0.4) } else { color });
                        }
                    }

                    if let Some(pos) = tab.reveal.take() {
                        let line = buf_ref.line_of(pos);
                        let column = pos - buf_ref.line_start(line);
                        let row = layout(&painter, line, &tab.sels);
                        let piece = row.piece(column);
                        let x = text_x + row.x(piece, column);
                        let top = origin.y + (top_of(line) + piece) as f32 * line_h;
                        let around = settings.cursor_surrounding_lines as f32;
                        let spare = if tab.anchor.0 != 0 && tab.anchor.0 != buf_ref.version { around } else { around + 1.0 };
                        let above = top - line_h * (stuck as f32 + spare);
                        let target = Rect::from_min_max(pos2(x - gutter_w - char_w * 3.0, above), pos2(x + char_w * 4.0, top + line_h * (1.0 + spare)));
                        ui.scroll_to_rect(target, None);
                    }
                    if let (Some(y), Some((_, size, key))) = (zone_y, zone)
                        && tab.zone != Some(key)
                    {
                        ui.scroll_to_rect(Rect::from_min_max(pos2(clip.left(), y - line_h), pos2(clip.left() + 1.0, y + size as f32 * line_h)), None);
                    }
                })
            })
            .inner;
        tab.drawn = drawn.into_inner();
        tab.zone = zone.map(|z| z.2);
        if let Some(jump) = self.jump.as_mut().filter(|j| j.0 == doc_id && jumping.is_some()) {
            jump.2 = jump_targets;
        }
        let scroll_y = out.state.offset.y;
        doc.top = visible.0;
        tab.anchor = (buf.version, buf.line_start(visible.0), starts[visible.0], scroll_y);
        if let Some(d) = shown.as_mut() {
            (d.scroll, d.text_top, d.line_h) = (scroll_y, text_rect.top(), line_h);
        }
        if let Some(m) = merging.as_mut() {
            (m.scroll, m.text_top, m.line_h) = (scroll_y, text_rect.top(), line_h);
        }
        // shortcut: sticky scopes follow indentation, upgrade to document symbols if a language indents oddly
        tab.stuck = 0;
        if settings.sticky_scroll && scroll_y > 0.0 && !diffed {
            let lead = |line: &str| line.trim_end_matches('\n').find(|c| c != ' ' && c != '\t');
            let mut scopes = |at: usize, from: usize| {
                let known = &mut tab.scopes[at];
                if known.1 != from || !buf.unchanged(known.0, lead) {
                    known.2 = buf.scopes(from);
                }
                (known.0, known.1) = (buf.version, from);
                known.2.clone()
            };
            let top_row = (scroll_y / line_h) as usize;
            let covered = scopes(0, visible.0).len();
            let chain = scopes(1, locate((top_row + covered).min(rows - 1)).0);
            let number_font = FontId::monospace(settings.font_size - 1.0);
            for (index, line) in chain.iter().enumerate() {
                let r = Rect::from_min_size(pos2(text_rect.left(), text_rect.top() + index as f32 * line_h), vec2(text_rect.width() - 14.0, line_h));
                let resp = ui.interact(r, id.with(("sticky", index)), Sense::click());
                hl.ensure(&buf.rope, *line..line + 1, theme, Duration::from_millis(2));
                let p = ui.painter().with_clip_rect(r);
                p.rect_filled(r, CornerRadius::ZERO, ui::mix(theme.bg, theme.hover, if resp.hovered() { 0.8 } else { 0.3 }));
                let text = masked(buf, *line, &tab.sels).map(|s| s.chars().take(MAX_COLS).collect()).unwrap_or_else(|| visible_text(buf, *line));
                let galley = p.layout_job(style.apply(job(&text, 0..text.len(), hl.get(*line), &font, theme.text, &[], &[], &hint_format)));
                let left = r.left() + gutter_w;
                p.with_clip_rect(r.with_min_x(left - 4.0)).galley(pos2(left - out.state.offset.x, r.center().y - galley.size().y / 2.0), galley, theme.text);
                p.text(pos2(left - 14.0 - glyph_w, r.center().y), Align2::RIGHT_CENTER, line + 1, number_font.clone(), ui::with_alpha(theme.text_dim, 0.75));
                if resp.clicked() {
                    tab.sels = vec![Sel::caret(buf.line_start(*line))];
                    tab.set_scroll = Some(top_of(*line).saturating_sub(index) as f32 * line_h);
                    self.want_focus = true;
                }
            }
            if !chain.is_empty() {
                let y = text_rect.top() + chain.len() as f32 * line_h;
                ui.painter().hline(text_rect.left()..=text_rect.right() - 14.0, y, Stroke::new(1.0, theme.border));
            }
            tab.stuck = chain.len();
        }
        if activated {
            self.active = g;
        }
        if touched {
            self.last_input = now;
        }

        for (index, runs) in styled.runs.iter().enumerate() {
            let x = text_rect.right() - 8.0 + index as f32;
            let scale = text_rect.height() / content.y.max(text_rect.height());
            for &(first, end) in runs {
                let y = text_rect.top() + top_of(first) as f32 * line_h * scale;
                let bottom = text_rect.top() + (top_of(end - 1) + 1) as f32 * line_h * scale;
                ui.painter().rect_filled(Rect::from_min_max(pos2(x, y), pos2(x + 2.0, bottom.max(y + 2.0))), CornerRadius::ZERO, theme.mark_styles[index]);
            }
        }
        if minimap_w > 0.0 && !diffed {
            let mm = match left_map {
                true => Rect::from_min_max(body.min, pos2(text_rect.left(), body.bottom())),
                false => Rect::from_min_max(pos2(text_rect.right(), body.top()), body.max),
            };
            let resp = ui.interact(mm, id.with("minimap"), Sense::click_and_drag());
            let p = ui.painter().with_clip_rect(mm);
            p.vline(mm.left(), mm.y_range(), Stroke::new(1.0, ui::with_alpha(theme.border, 0.6)));
            let scale = (mm.height() / total as f32).min(2.0);
            let (count, step) = if scale >= 1.0 { (total, scale) } else { (mm.height() as usize, 1.0) };
            let color = ui::with_alpha(theme.text_dim, 0.4);
            let column_w = 0.75 * char_w / glyph_w;
            let map = Id::new(("minimap_bars", g));
            let key = (secret.is_none() && styled.lines.is_empty()).then(|| {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                (buf.version, color, [mm.min.x, mm.min.y, mm.max.x, mm.max.y, column_w, ctx.pixels_per_point()].map(f32::to_bits)).hash(&mut hasher);
                hasher.finish()
            });
            let known = ctx.data(|d| d.get_temp::<(Option<u64>, Arc<egui::Mesh>)>(map)).filter(|(at, _)| key.is_some() && *at == key);
            let mut bars = vec![];
            for i in 0..if known.is_some() { 0 } else { count } {
                let line = if scale >= 1.0 { i } else { (i as f32 / scale) as usize };
                if line >= total {
                    break;
                }
                let (mut indent, mut len) = (0, 0);
                let slice = buf.rope.line(line);
                let display = secret.and_then(|_| masked(buf, line, &tab.sels));
                let marked = styled.lines.get(&line);
                let mut columns = [0; 91];
                let mut shown_chars = 0;
                let mut raw = slice.chars();
                let mut bullets = display.as_deref().map(str::chars);
                for c in std::iter::from_fn(|| match &mut bullets { Some(chars) => chars.next(), None => raw.next() }).take_while(|c| *c != '\n').take(90) {
                    let width = buffer::column_width(c);
                    if indent == len && c.is_whitespace() { indent += width; }
                    len += width;
                    if marked.is_some() {
                        shown_chars += 1;
                        columns[shown_chars] = len;
                    }
                }
                if let Some(marked) = marked {
                    let x = mm.left() + 6.0;
                    let y = mm.top() + i as f32 * step;
                    for &(a, b, style) in marked {
                        let (a, b) = (columns[a.min(shown_chars)], columns[b.min(shown_chars)]);
                        if a == b { continue }
                        let r = Rect::from_min_max(pos2(x + a as f32 * column_w, y), pos2(x + b as f32 * column_w, y + step.max(1.0)));
                        bars.push(Shape::rect_filled(r, CornerRadius::ZERO, theme.mark_styles[style as usize]));
                    }
                }
                if indent >= len {
                    continue;
                }
                let y = mm.top() + i as f32 * step;
                let bar = Rect::from_min_max(pos2(mm.left() + 6.0 + indent as f32 * column_w, y), pos2(mm.left() + 6.0 + len as f32 * column_w, y + (step - 0.5).max(1.0)));
                bars.push(Shape::rect_filled(bar, CornerRadius::ZERO, color));
            }
            match (known, key) {
                (Some((_, mesh)), _) => drop(p.add(mesh)),
                (None, None) => p.extend(bars),
                (None, Some(_)) => {
                    let mut mesh = egui::Mesh::default();
                    let mut tessellator = egui::epaint::Tessellator::new(ctx.pixels_per_point(), ctx.tessellation_options(|o| *o), [0, 0], vec![]);
                    bars.into_iter().for_each(|bar| tessellator.tessellate_shape(bar, &mut mesh));
                    mesh.vertices.shrink_to_fit();
                    mesh.indices.shrink_to_fit();
                    let mesh = Arc::new(mesh);
                    ctx.data_mut(|d| d.insert_temp(map, (key, mesh.clone())));
                    p.add(mesh);
                }
            }
            for (line, kind, staged) in changes.iter().flat_map(|c| c.iter()) {
                let color = match kind {
                    LineChange::Added => theme.added,
                    LineChange::Modified => theme.modified,
                    LineChange::Deleted => theme.deleted,
                };
                let color = if *staged { ui::with_alpha(color, 0.4) } else { color };
                let y = mm.top() + *line as f32 * scale;
                let (top, bottom) = if *kind == LineChange::Deleted { (y - 1.0, y + 1.0) } else { (y, y + scale.max(2.0)) };
                p.rect_filled(Rect::from_min_max(pos2(mm.left() + 1.0, top), pos2(mm.left() + 4.0, bottom)), CornerRadius::ZERO, color);
                p.rect_filled(Rect::from_min_max(pos2(mm.right() - 10.0, top), pos2(mm.right() - 6.0, bottom)), CornerRadius::ZERO, color);
            }
            for problem in problems.iter().filter(|d| d.severity <= 2) {
                let y = mm.top() + problem.start.0 as f32 * scale;
                let mark = Rect::from_min_max(pos2(mm.right() - 5.0, y), pos2(mm.right() - 1.0, y + 2.0));
                p.rect_filled(mark, CornerRadius::ZERO, intel::severity_color(theme, problem.severity));
            }
            for (index, runs) in styled.runs.iter().enumerate() {
                let x = mm.right() - 16.0 + index as f32;
                for &(first, end) in runs {
                    let y = mm.top() + first as f32 * scale;
                    let bottom = mm.top() + end as f32 * scale;
                    p.rect_filled(Rect::from_min_max(pos2(x, y), pos2(x + 2.0, bottom.max(y + 2.0))), CornerRadius::ZERO, theme.mark_styles[index]);
                }
            }
            let visible_lines = text_rect.height() / line_h;
            let top_row = scroll_y / line_h;
            let top = mm.top() + (locate((top_row as usize).min(rows - 1)).0 as f32 + top_row.fract()) * scale;
            let slider = Rect::from_min_max(pos2(mm.left() + 1.0, top), pos2(mm.right(), top + (visible_lines * scale).max(12.0)));
            let h = ui::anim(ui, id.with("minimap_hover"), resp.hovered() || resp.dragged());
            p.rect_filled(slider, CornerRadius::ZERO, ui::with_alpha(theme.text, 0.06 + 0.08 * h));
            if (resp.clicked() || resp.dragged())
                && let Some(pos) = resp.interact_pointer_pos()
            {
                let line = (((pos.y - mm.top()) / scale - visible_lines / 2.0).max(0.0) as usize).min(total - 1);
                tab.set_scroll = Some(top_of(line) as f32 * line_h);
            }
        }
        tab.rows.1 = starts;
        if tab.seen.0 != buf.version {
            tab.trail.clear();
            tab.seen = (buf.version, tab.sels.clone());
        } else if !ctx.input(|i| i.pointer.any_down()) && !buffer::same(&tab.seen.1, &tab.sels) {
            let before = std::mem::replace(&mut tab.seen.1, tab.sels.clone());
            tab.trail.push(before);
            let extra = tab.trail.len().saturating_sub(100);
            tab.trail.drain(..extra);
        }
        if let (Some(action), Some(path)) = (bp_action, &path) {
            self.marks.apply(path, action);
        }
        self.tests.clicked = test_click.or(self.tests.clicked.take());
        if let (Some(line), Some(d)) = (toggle_fold, shown.as_mut()) {
            d.opened.push(line);
        } else if let Some(line) = toggle_fold {
            match folds.iter().position(|f| f.0 == line) {
                Some(at) => drop(folds.remove(at)),
                None => folds.extend(opens(line).map(|at| (line, ranges[at].1))),
            }
            folds.sort_unstable();
            evict(buf, folds, &mut tab.sels);
        }

        lang.visible = visible;
        if pressed_text {
            self.intel.dismiss();
        }
        if let Some(path) = &buf.path {
            self.watch_changes(doc_id, path, changes.as_ref().map(|c| c.is_empty()), git.line_base(path), &ctx);
        }
        if let Some(line) = change_click {
            self.open_change_peek(doc_id, buf, tab, line, &ctx);
        }
        if let Some(at) = drop_at {
            let files: Vec<PathBuf> = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files)).iter().map(|f| f.path().to_path_buf()).collect();
            tab.sels = vec![Sel::caret(at)];
            buf.insert_text(&mut tab.sels, &md_insert::links(buf.path.as_deref().and_then(Path::parent), &files));
            tab.reveal = tab.sels.last().map(|s| s.head);
        }
        if let Some(intel::LensClick::Server(index)) = lens_open
            && let Some((lens, _)) = lang.code_lens.get(index)
        {
            self.intel.queued.push(Queued::Lens(doc_id, lens.clone()));
        }
        if let Some(intel::LensClick::Cell(line, which)) = lens_open {
            tab.sels = vec![Sel::caret(buf.line_start(line))];
            pending.push(match which {
                0 => Command::InteractiveRunCell,
                1 => Command::InteractiveRunAbove,
                _ => Command::InteractiveRunBelow,
            });
        }
        if let Some(intel::LensClick::Http(line)) = lens_open {
            tab.sels = vec![Sel::caret(buf.line_start(line))];
            pending.push(Command::RestRequest);
        }
        if bulb_click && let Some((_, actions)) = &lang.bulb {
            self.intel.show_actions(doc_id, actions.clone());
            self.want_focus = true;
        }
        if let Some(intel::LensClick::Own(index, impls)) = lens_open
            && let Some(lens) = lang.lens.get(index)
            && let Some(found) = if impls { &lens.impls } else { &lens.refs }
        {
            let title = if impls { "Implementations" } else { "References" };
            self.intel.queued.push(Queued::Peek(doc_id, from_lsp(buf, (lens.symbol.line, lens.symbol.col)), title, found.clone()));
        }
        if linking {
            self.asm.over(doc_id, linked_over, &ctx);
        }
        self.track_hover(over_spell.or(over_word).or(over_problem), over_spell, g, doc_id, buf, lang, now, &ctx);
        let debug_word = over_word.filter(|(a, _)| masked(buf, buf.line_of(*a), &tab.sels).is_none()).map(|(a, b)| buf.text_of(a, b));
        crate::debug::hover_ui(&ctx, theme, &mut self.marks, (g, doc_id), debug_word, now);
        let hover_line = self.intel.hover.as_ref().filter(|h| h.doc == doc_id).and_then(|h| masked(buf, buf.line_of(h.word.0.min(buf.len())), &tab.sels));
        self.hover_ui(&ctx, theme, &font, g, doc_id, hover_at, line_h, hover_line.as_deref());
        if pick_caret && picked.is_none() {
            self.banner = notice("There is no color value at the cursor.".into());
        }
        self.picker_ui(&ctx, theme, (g, doc_id), buf, tab, picked, lang.colors.is_some());
        if is_active {
            self.popups(ui, theme, doc_id, buf, tab, caret_at, line_h, &font);
        }
        if let Some(at) = caret_at.filter(|_| has_focus && !vim_block) {
            ui::ime(ui, Rect::from_min_size(at, vec2(char_w, line_h)), &composing, &font, theme);
        }
        self.chat_ui(ui, theme, (doc_id, is_active), buf, tab, text_rect, (out.state.offset, gutter_w, line_h), (&font, style));
        if let (Some(top), Some((_, size, _))) = (zone_y, zone) {
            let rect = Rect::from_min_size(pos2(text_rect.left(), top), vec2(text_rect.width(), size as f32 * line_h));
            ui.scope_builder(UiBuilder::new().max_rect(text_rect), |ui| {
                ui.set_clip_rect(text_rect.intersect(ui.clip_rect()));
                match peek_line {
                    Some(_) => self.peek_ui(ui, theme, (&font, style), rect, doc_id),
                    None => self.change_peek_ui(ui, theme, &font, style, rect, doc_id, buf, pending),
                }
            });
        }

        let find_t = ui::anim(ui, Id::new(("editor_find", g)), find_open);
        if find_t > 0.0 && is_active {
            self.find_ui(ui, text_rect, find_t, theme, buf, tab);
        }

        if is_active && let Some(mut text) = self.goto.take() {
            let rect = Rect::from_min_size(pos2(text_rect.center().x - 160.0, body.top() + 8.0), vec2(320.0, 34.0));
            ui.painter().rect(rect, CornerRadius::same(6), theme.raised, Stroke::new(1.0, theme.accent), StrokeKind::Inside);
            let hint = format!("Go to line (1 - {total}), optional :column");
            let resp = ui.put(rect.shrink(6.0), TextEdit::singleline(&mut text).hint_text(hint).frame(egui::Frame::NONE).desired_width(f32::INFINITY));
            if self.goto_focus {
                resp.request_focus();
                self.goto_focus = false;
            }
            if resp.has_focus() {
                self.focused = true;
            }
            if resp.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    let mut parts = text.split(':').map(|p| p.trim().parse::<usize>().ok());
                    if let Some(Some(line)) = parts.next() {
                        let line = line.clamp(1, total) - 1;
                        let column = parts.next().flatten().unwrap_or(1).max(1) - 1;
                        let pos = buf.line_start(line) + column.min(buf.line_len(line));
                        tab.sels = vec![Sel::caret(pos)];
                        tab.reveal = Some(pos);
                    }
                }
                self.want_focus = true;
            } else {
                self.goto = Some(text);
            }
        }

        if conflicts.0 != buf.version {
            if !buf.unchanged(conflicts.0, Document::conflict_mark) {
                conflicts.1 = buf.conflicts();
            }
            conflicts.0 = buf.version;
        }
        if !conflicts.1.is_empty() {
            let line = buf.line_of(tab.sels.first().map_or(0, |s| s.head.min(buf.len())));
            let index = conflicts.1.iter().position(|c| c[3] >= line).unwrap_or(0);
            let bottom = body.bottom() - if is_active && self.banner.is_some() { 30.0 } else { 0.0 };
            let rect = Rect::from_min_max(pos2(body.left(), bottom - 30.0), pos2(text_rect.right(), bottom));
            ui.painter().rect_filled(rect, CornerRadius::ZERO, ui::mix(theme.raised, theme.accent, 0.15));
            let (mut take, mut next) = (None, false);
            ui.scope_builder(UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 3.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
                ui.label(RichText::new(format!("Conflict {} of {}", index + 1, conflicts.1.len())).color(theme.text));
                for (label, choice) in [("Accept Current", Take::Current), ("Accept Incoming", Take::Incoming), ("Accept Both", Take::Both)] {
                    if ui.button(label).clicked() {
                        take = Some(choice);
                    }
                }
                next = ui.button("Next").clicked();
                if ui.button("Resolve in Merge Editor").clicked() {
                    pending.push(Command::MergeOpen);
                }
            });
            if let Some(take) = take {
                buf.resolve(&mut tab.sels, conflicts.1[index], take);
                tab.reveal = tab.sels.last().map(|s| s.head);
                self.want_focus = true;
            } else if next {
                let pos = buf.line_start(conflicts.1[(index + 1) % conflicts.1.len()][0]);
                tab.sels = vec![Sel::caret(pos)];
                tab.reveal = Some(pos);
                self.want_focus = true;
            }
        }

        if *stale {
            let lower = usize::from(is_active && self.banner.is_some()) + usize::from(!conflicts.1.is_empty());
            let bottom = body.bottom() - 30.0 * lower as f32;
            let rect = Rect::from_min_max(pos2(body.left(), bottom - 30.0), pos2(text_rect.right(), bottom));
            ui.painter().rect_filled(rect, CornerRadius::ZERO, ui::mix(theme.raised, theme.warning, 0.25));
            let mut choice = None;
            ui.scope_builder(UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 3.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
                ui.label(RichText::new("This file changed on disk.").color(theme.text));
                for (index, label) in ["Compare", "Use Disk Version", "Overwrite"].into_iter().enumerate() {
                    if ui.button(label).clicked() {
                        choice = Some(index);
                    }
                }
            });
            match (choice, buf.path.clone()) {
                (Some(0), _) => self.disk_jobs.push((doc_id, true)),
                (Some(1), Some(path)) => match buf.load_again(&path) {
                    Ok(fresh) => {
                        *hl = Highlighter::new(Some(&path), &fresh.rope);
                        *max_cols = (0, 0);
                        folds.clear();
                        *buf = fresh;
                        tab.sels = vec![Sel::caret(0)];
                        *stale = false;
                    }
                    Err(error) => self.banner = Some((error, None)),
                },
                (Some(2), Some(path)) => {
                    buf.disk = buffer::disk_time(&path);
                    *stale = false;
                    self.disk_jobs.push((doc_id, false));
                }
                _ => {}
            }
        }

        if is_active && let Some((message, since)) = self.banner.clone() {
            let left = since.map_or(f32::INFINITY, |since| 4.0 - since.elapsed().as_secs_f32());
            let t = ui::anim(ui, Id::new("editor_banner"), left > 0.0);
            if left.is_finite() && left > 0.0 {
                ctx.request_repaint_after(Duration::from_secs_f32(left));
            } else if left <= 0.0 && t == 0.0 {
                self.banner = None;
            }
            let rect = Rect::from_min_max(pos2(body.left(), body.bottom() - 30.0), pos2(text_rect.right(), body.bottom()));
            ui.painter().rect_filled(rect, CornerRadius::ZERO, ui::with_alpha(ui::mix(theme.raised, theme.warning, 0.2), t));
            ui.scope_builder(UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 3.0))).layout(Layout::right_to_left(Align::Center)), |ui| {
                ui.set_opacity(t);
                if ui::icon_button(ui, theme, icons::X, 22.0, false, "Dismiss").clicked() {
                    self.banner = None;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&message).color(theme.text)).truncate());
                });
            });
        }
        tab.diff = shown;
        tab.merge = merging;
    }

    fn find_ui(&mut self, ui: &mut Ui, area: Rect, t: f32, theme: &Theme, buf: &mut Document, tab: &mut Tab) {
        let rows = if self.find.replace { 2.0 } else { 1.0 };
        let size = vec2(500.0f32.min(area.width() - 30.0), 10.0 + rows * 31.0);
        let rect = Rect::from_min_size(pos2(area.right() - size.x - 22.0, area.top() - (1.0 - t) * size.y), size);
        let corners = CornerRadius { nw: 0, ne: 0, sw: 6, se: 6 };
        ui.painter().with_clip_rect(area).rect(rect, corners, theme.raised, Stroke::new(1.0, theme.border), StrokeKind::Inside);
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let shift = ui.input(|i| i.modifiers.shift);
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        let tab_key = ui.input(|i| i.key_pressed(Key::Tab));
        let (query_id, with_id, mut to_replace) = (Id::new("editor_find_query"), Id::new("editor_find_with"), false);
        let (mut step, mut close, mut replace_one, mut replace_all) = (0, false, false, false);
        let current = tab.sels.first().and_then(|s| self.find.matches.iter().position(|m| m.0 == s.start() && m.1 == s.end()));
        ui.scope_builder(UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 5.0))), |ui| {
            ui.set_clip_rect(area);
            ui.set_opacity(t);
            ui.spacing_mut().item_spacing = vec2(2.0, 4.0);
            ui.horizontal(|ui| {
                let caret = if self.find.replace { icons::CARET_DOWN } else { icons::CARET_RIGHT };
                if ui::icon_button(ui, theme, caret, 22.0, false, "Toggle Replace").clicked() {
                    self.find.replace ^= true;
                }
                ui::recall(ui, query_id, &self.find.history, &mut self.find.at, &mut self.find.query);
                let field = ui.add(TextEdit::singleline(&mut self.find.query).id(query_id).margin(ui::FIELD).desired_width(170.0).hint_text("Find"));
                if self.find.focus {
                    field.request_focus();
                    self.find.focus = false;
                }
                if field.has_focus() {
                    self.focused = true;
                }
                if field.lost_focus() {
                    if enter {
                        step = if shift { -1 } else { 1 };
                        field.request_focus();
                    } else if escape {
                        close = true;
                    } else if tab_key && !shift && self.find.replace {
                        to_replace = true;
                    }
                }
                ui.add_space(4.0);
                let (label, color) = match (self.find.query.is_empty(), self.find.matches.len(), current) {
                    (true, ..) => (String::new(), theme.text_dim),
                    _ if self.find.error.is_some() => ("Bad pattern".to_owned(), theme.error),
                    (_, 0, _) => ("No results".to_owned(), theme.error),
                    (_, n, Some(i)) => (format!("{} of {n}", i + 1), theme.text_dim),
                    (_, n, None) => (format!("{n} found"), theme.text_dim),
                };
                crate::a11y::watch("find", &label);
                ui.label(RichText::new(label).size(ui::NOTE).color(color)).on_hover_text(self.find.error.clone().unwrap_or_default());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui::icon_button(ui, theme, icons::X, 22.0, false, "Close (Escape)").clicked() {
                        close = true;
                    }
                    if ui::icon_button(ui, theme, icons::ARROW_DOWN, 22.0, false, "Next Match (Enter)").clicked() {
                        step = 1;
                    }
                    if ui::icon_button(ui, theme, icons::ARROW_UP, 22.0, false, "Previous Match (Shift+Enter)").clicked() {
                        step = -1;
                    }
                    if ui::icon_button(ui, theme, icons::SELECTION, 22.0, self.find.scope.is_some(), "Find in Selection").clicked() {
                        let selected = tab.sels.first().filter(|s| !s.is_empty()).map(|s| (s.start(), s.end()));
                        self.find.scope = if self.find.scope.is_some() { None } else { selected };
                    }
                    if ui::icon_button(ui, theme, icons::ASTERISK, 22.0, self.find.regex, "Use Regular Expression").clicked() {
                        self.find.regex ^= true;
                    }
                    if ui::icon_button(ui, theme, icons::TEXT_UNDERLINE, 22.0, self.find.word, "Match Whole Word").clicked() {
                        self.find.word ^= true;
                    }
                    if ui::icon_button(ui, theme, icons::TEXT_AA, 22.0, self.find.case, "Match Case").clicked() {
                        self.find.case ^= true;
                    }
                });
            });
            if self.find.replace {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    let field = ui.add(TextEdit::singleline(&mut self.find.with).id(with_id).margin(ui::FIELD).desired_width(170.0).hint_text("Replace"));
                    if field.has_focus() {
                        self.focused = true;
                    }
                    if field.lost_focus() && enter {
                        replace_one = true;
                        field.request_focus();
                    } else if field.lost_focus() && escape {
                        close = true;
                    }
                    ui.add_space(4.0);
                    if ui::icon_button(ui, theme, icons::SWAP, 22.0, false, "Replace (Enter)").clicked() {
                        replace_one = true;
                    }
                    if ui::icon_button(ui, theme, icons::ARROWS_CLOCKWISE, 22.0, false, "Replace All").clicked() {
                        replace_all = true;
                    }
                    if ui::icon_button(ui, theme, icons::TEXT_T, 22.0, self.find.preserve, "Preserve Case").clicked() {
                        self.find.preserve ^= true;
                    }
                });
            }
        });
        if to_replace {
            ui.memory_mut(|m| m.request_focus(with_id));
        }
        let f = &mut self.find;
        if (step != 0 || close || replace_one || replace_all) && !f.query.is_empty() {
            f.history.retain(|h| *h != f.query);
            f.history.push(f.query.clone());
            f.at = None;
        }
        let within = match (replace_all, replace_one, current) {
            (true, ..) if !f.matches.is_empty() => Some(f.scope),
            (false, true, Some(index)) => Some(Some(f.matches[index])),
            _ => None,
        };
        if let Some((within, pattern)) = within.zip(Pattern::new(&f.query, f.case, f.word, f.regex).ok()) {
            let before = buf.len();
            let edits = buf.replacements(&pattern, &f.with, f.preserve, within);
            match replace_all {
                true => buf.replace(&mut tab.sels, edits),
                false => buf.apply(&mut tab.sels, edits, Kind::Other, After::Carets),
            };
            tab.sels.truncate(1);
            f.scope = f.scope.map(|(from, to)| (from, (to + buf.len()).saturating_sub(before)));
            f.matches = buf.find_all(&pattern, f.scope);
            f.key.1 = buf.version;
            f.key.4 = f.scope;
        }
        if replace_one {
            self.step_match(tab, true);
        } else if step != 0 {
            self.step_match(tab, step > 0);
        }
        if close {
            self.find.open = false;
            self.find.scope = None;
            self.want_focus = true;
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some((g, t)) = self.closing else { return };
        let Some(doc_id) = self.groups.get(g).and_then(|group| group.tabs.get(t)).map(|tab| tab.doc) else {
            self.closing = None;
            return;
        };
        let title = self.docs.get(&doc_id).map(|d| d.buf.title.clone()).unwrap_or_default();
        let mut choice = None;
        let modal = ui::modal(ctx, "editor_close", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(340.0);
            ui.heading("Unsaved changes");
            ui.label(format!("Save changes to {title} before closing?"));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                for (i, label) in ["Save", "Don't Save", "Cancel"].into_iter().enumerate() {
                    if keys.choice(ui, label, i == 0) {
                        choice = Some(i);
                    }
                }
            });
        });
        if modal.should_close() {
            choice = Some(2);
        }
        match choice {
            Some(0) => {
                self.closing = None;
                if self.save_doc(doc_id, false) {
                    self.close_tab(g, t);
                }
            }
            Some(1) => {
                self.closing = None;
                self.close_tab(g, t);
            }
            Some(_) => self.closing = None,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn frame(ctx: &egui::Context, editors: &mut Editors, events: Vec<Event>) {
        frame_with(ctx, editors, events, &Settings::default());
    }

    fn key(key: Key, modifiers: egui::Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    #[test]
    fn text_from_an_input_method_is_inserted_once_at_the_caret() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![key(Key::Q, Default::default()), Event::Text("@".into())]);
        frame(&ctx, &mut editors, vec![Event::Ime(egui::ImeEvent::Preedit { text: "に".into(), active_range_chars: None })]);
        frame(&ctx, &mut editors, vec![Event::Ime(egui::ImeEvent::Preedit { text: String::new(), active_range_chars: None }), Event::Ime(egui::ImeEvent::Commit("日本".into()))]);
        ctx.enable_accesskit();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), &settings, &Git::new(), &mut vec![]));
        assert!(out.platform_output.ime.is_some_and(|ime| ime.rect.is_positive() && ime.rect.left() > 0.0));
        let nodes = crate::a11y::tree(&mut out);
        assert_eq!(crate::a11y::node(&nodes, crate::ui::Role::MultilineTextInput, "Untitled-1").value(), Some("@日本"));
    }

    #[test]
    fn screen_readers_get_selected_tabs_and_the_caret_line() {
        use crate::ui::Role;
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("first line\n  second".into())]);
        ctx.enable_accesskit();
        let mut tree = |events: Vec<Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), &settings, &Git::new(), &mut vec![]));
            crate::a11y::tree(&mut out)
        };
        let nodes = tree(vec![]);
        assert_eq!(crate::a11y::node(&nodes, Role::Tab, "Untitled-2, modified").is_selected(), Some(true));
        assert_eq!(crate::a11y::node(&nodes, Role::Tab, "Untitled-1").is_selected(), Some(false));
        let text = crate::a11y::node(&nodes, Role::MultilineTextInput, "Untitled-2");
        assert_eq!((text.value(), text.description()), (Some("  second"), Some("Line 2, Column 9")));
        let nodes = tree(vec![key(Key::ArrowUp, Default::default())]);
        let text = crate::a11y::node(&nodes, Role::MultilineTextInput, "Untitled-2");
        assert_eq!((text.value(), text.description()), (Some("first line"), Some("Line 1, Column 9")));
        assert!(nodes.iter().any(|n| n.role() == Role::TextRun && n.value() == Some("first line")));
    }

    #[test]
    fn caret_stops_blinking_while_the_window_is_unfocused() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        let mut delay = |focused: bool, time: f64| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), time: Some(time), focused, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), &settings, &Git::new(), &mut vec![]));
            out.textures_delta.clear();
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        for t in 0..20 {
            delay(true, t as f64 * 0.05);
        }
        assert!(delay(true, 1.5) <= Duration::from_millis(50));
        delay(false, 1.6);
        assert_eq!(delay(false, 1.7), Duration::MAX);
    }

    fn frame_with(ctx: &egui::Context, editors: &mut Editors, events: Vec<Event>, settings: &Settings) {
        let theme = Theme::dark();
        let git = Git::new();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))),
            events,
            focused: true,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let mut cmds = vec![];
            editors.ui(ui, &theme, settings, &git, &mut cmds);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn wraps_long_lines_and_moves_through_visual_rows() {
        let ctx = egui::Context::default();
        let settings = Settings { word_wrap: "on".into(), ..Settings::default() };
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![Event::Paste(format!("{}
end", "word ".repeat(100)))], &settings);
        frame_with(&ctx, &mut editors, vec![key(Key::Home, egui::Modifiers::COMMAND)], &settings);
        frame_with(&ctx, &mut editors, vec![key(Key::ArrowDown, Default::default())], &settings);
        let tab = &editors.groups[0].tabs[0];
        let rows = tab.rows.1.clone();
        assert!(rows.len() == 3 && rows[1] > 1 && rows[2] == rows[1] + 1, "{rows:?}");
        assert!(tab.sels[0].head > 0 && tab.sels[0].head < 500);
        frame_with(&ctx, &mut editors, vec![key(Key::ArrowDown, Default::default()); rows[1] as usize], &settings);
        assert_eq!(editors.status().unwrap().line, 2);
    }

    #[test]
    fn pinned_tabs_restore_in_order_and_group() {
        let dir = std::env::temp_dir().join(format!("halo-pins-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = ["a.txt", "b.txt", "c.txt"].iter().map(|n| dir.join(n)).collect();
        files.iter().for_each(|f| std::fs::write(f, "x").unwrap());
        let mut editors = Editors::new();
        editors.restore_pins(&[(0, files[1].clone()), (1, files[2].clone()), (0, files[0].clone())]);
        assert_eq!(editors.groups.len(), 2);
        assert_eq!(editors.grid.wins[0].node, layout::line(true, [layout::Node::Leaf(0), layout::Node::Leaf(1)]));
        assert_eq!(editors.pinned_paths(), vec![(0, files[1].clone()), (0, files[0].clone()), (1, files[2].clone())]);
        assert!(editors.groups.iter().flat_map(|g| &g.tabs).all(|t| t.pinned && !t.preview));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn moves_a_terminal_into_the_editor_area_and_back() {
        let ctx = egui::Context::default();
        let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
        let profile = crate::settings::ShellProfile { name: "test".into(), program: shell.into(), args: vec![] };
        let settings = Settings { terminals: vec![profile], default_terminal: "test".into(), ..Settings::default() };
        let mut panel = crate::terminal::BottomPanel::new();
        panel.exec(&Command::NewTerminal, &settings, None, &ctx);
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        editors.add_terminal(panel.take_active().unwrap());
        assert!(panel.take_active().is_none());
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        assert!(editors.terminal_focused() && editors.has_focus());
        assert!(editors.exec(&Command::Save, &settings, &ctx) && editors.exec(&Command::GoToLine, &settings, &ctx));
        assert!(editors.goto.is_none() && !editors.find.open && editors.active_path().is_none());
        editors.exec(&Command::SetTerminalColor(Some(4)), &settings, &ctx);
        assert_eq!(editors.active_terminal().map(|t| t.color), Some(Some(4)));
        editors.drop_tab((0, 1), DropAt::Split(0, layout::Dir::Right));
        frame_with(&ctx, &mut editors, vec![], &settings);
        assert_eq!((editors.groups.len(), editors.groups[1].tabs.len(), editors.active), (2, 1, 1));
        let terminal = editors.take_terminal().unwrap();
        frame_with(&ctx, &mut editors, vec![], &settings);
        assert!(editors.terminals.is_empty() && editors.groups.len() == 1);
        panel.adopt(terminal);
        let terminal = panel.take_active().unwrap();
        editors.add_terminal(terminal);
        assert_eq!(editors.terminals.len(), 1);
        editors.exec(&Command::CloseEditor, &settings, &ctx);
        assert!(editors.terminals.is_empty());
    }

    #[test]
    fn banner_expires_on_its_own() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &Settings::default(), &ctx);
        editors.banner = notice("fresh".into());
        (0..3).for_each(|_| frame(&ctx, &mut editors, vec![]));
        assert!(editors.banner.is_some());
        editors.banner = Some(("old".into(), Instant::now().checked_sub(Duration::from_secs(5))));
        (0..30).for_each(|_| frame(&ctx, &mut editors, vec![]));
        assert!(editors.banner.is_none());
        editors.banner = Some(("error".into(), None));
        (0..30).for_each(|_| frame(&ctx, &mut editors, vec![]));
        assert!(editors.banner.is_some());
    }

    #[test]
    fn finds_links_in_a_line() {
        let text = "see (https://example.com/a?b=1#c). and http://x.io, not httpx or http://";
        let found: Vec<String> = links(text).into_iter().map(|(from, to)| text.chars().skip(from).take(to - from).collect()).collect();
        assert_eq!(found, vec!["https://example.com/a?b=1#c", "http://x.io"]);
        assert!(links("no links here").is_empty());
    }

    #[test]
    fn ctrl_click_targets_existing_files_and_urls() {
        let dir = std::env::temp_dir().join(format!("halo-line-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b.h"), "").unwrap();
        let text = "#include \"b.h\" // https://x.io, missing.h";
        let found: Vec<(usize, usize, Target)> = line_links(&egui::Context::default(), Id::new("t"), text, Some(&dir)).into_iter().map(|l| (l.start, l.end, l.target)).collect();
        assert_eq!(found, vec![(9, 14, Target::File(dir.join("b.h"), None)), (18, 30, Target::Url("https://x.io".into()))]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn flags_a_dirty_file_that_changed_on_disk_and_overwrites_on_request() {
        let ctx = egui::Context::default();
        let settings = Settings { lsp: false, ..Settings::default() };
        let path = std::env::temp_dir().join(format!("halo-stale-test-{}.txt", std::process::id()));
        std::fs::write(&path, "one\n").unwrap();
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![Event::Text("mine ".into())], &settings);
        let touched = std::time::SystemTime::now() + Duration::from_secs(45);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(touched).unwrap();
        editors.reload_clean();
        assert!(!editors.docs.values().next().unwrap().stale);
        std::fs::write(&path, "theirs\n").unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(90);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
        editors.reload_clean();
        let doc = |e: &Editors| e.docs.values().next().map(|d| (d.stale, d.buf.is_dirty(), d.buf.rope.to_string())).unwrap();
        assert_eq!(doc(&editors), (true, true, "mine one\n".to_owned()));
        editors.exec(&Command::Save, &settings, &ctx);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs\n");

        let click = |editors: &mut Editors, x: f32| {
            let pos = pos2(x, 585.0);
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            frame_with(&ctx, editors, vec![Event::PointerMoved(pos)], &settings);
            frame_with(&ctx, editors, vec![button(true)], &settings);
            frame_with(&ctx, editors, vec![button(false)], &settings);
        };
        let saved = (60..700).rev().step_by(10).any(|x| {
            click(&mut editors, x as f32);
            !doc(&editors).0
        });
        assert!(saved, "a button in the changed-on-disk bar");
        assert_eq!((std::fs::read_to_string(&path).unwrap().as_str(), doc(&editors).1), ("mine one\n", false));
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(touched).unwrap();
        assert!(!editors.docs.get_mut(&1).unwrap().buf.disk_changed());
        std::fs::write(&path, "same len\n").unwrap();
        file.set_modified(later).unwrap();
        assert!(editors.docs.get_mut(&1).unwrap().buf.disk_changed());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn backs_up_unsaved_files_and_restores_them() {
        let ctx = egui::Context::default();
        let settings = Settings { lsp: false, ..Settings::default() };
        let dir = std::env::temp_dir().join(format!("halo-backup-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "disk\n").unwrap();
        std::fs::write(dir.join("clean.txt"), "same\n").unwrap();
        let mut editors = Editors::new();
        editors.open_kept(&dir.join("clean.txt"));
        editors.finish_loads();
        editors.open_kept(&dir.join("a.txt"));
        editors.finish_loads();
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![Event::Text("mine ".into())], &settings);
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![Event::Text("draft".into())], &settings);
        let backups = editors.backup(&dir.join("backups"));
        assert_eq!(backups.iter().map(|b| b.title.as_str()).collect::<Vec<_>>(), vec!["a.txt", "Untitled-1"]);
        assert_eq!(editors.backup(&dir.join("backups")), backups);

        let mut again = Editors::new();
        again.open_kept(&dir.join("clean.txt"));
        again.finish_loads();
        again.restore(&backups);
        let texts = |e: &Editors| {
            let mut all: Vec<(String, String, bool)> = e.docs.values().map(|d| (d.buf.title.clone(), d.buf.rope.to_string(), d.buf.is_dirty())).collect();
            all.sort();
            all
        };
        let expect = [("Untitled-1", "draft", true), ("a.txt", "mine disk\n", true), ("clean.txt", "same\n", false)];
        assert_eq!(texts(&again), expect.map(|(title, text, dirty)| (title.to_owned(), text.to_owned(), dirty)));
        assert!(again.docs.values().all(|d| !d.stale));
        std::fs::write(dir.join("a.txt"), "theirs\n").unwrap();
        let mut late = Editors::new();
        late.restore(&backups);
        let id = late.find_doc(&dir.join("a.txt")).unwrap();
        assert!(!late.save_doc(id, false) && late.docs[&id].stale, "a file changed while Halo was closed is not overwritten");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "theirs\n");
        assert_eq!(late.backup(&dir.join("late"))[0].disk, backups[0].disk);
        std::fs::write(dir.join("a.txt"), "disk\n").unwrap();
        again.exec(&Command::NewFile, &settings, &ctx);
        assert!(again.docs.values().any(|d| d.buf.title == "Untitled-2"));
        again.discard_all();
        assert!(again.backup(&dir.join("backups")).is_empty());
        assert_eq!(std::fs::read_dir(dir.join("backups")).unwrap().count(), 0);

        assert!(!editors.unbacked);
        std::fs::write(dir.join("blocked"), "").unwrap();
        frame_with(&ctx, &mut editors, vec![Event::Text(" more".into())], &settings);
        editors.backup(&dir.join("blocked"));
        assert!(editors.unbacked, "a backup that fails is known before the window closes");
        assert_eq!(editors.backup(&dir.join("backups")).len(), 2);
        assert!(!editors.unbacked);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kept_rows_look_the_same_as_new_ones_after_every_kind_of_change() {
        fn jobs(shape: &egui::Shape, out: &mut Vec<LayoutJob>) {
            match shape {
                egui::Shape::Text(text) => out.push((*text.galley.job).clone()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| jobs(s, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let mut settings = Settings { lsp: false, inline_blame: false, ..Settings::default() };
        let mut editors = Editors::new();
        let mut buf = Document::from_text("fn a(x: u8) {\n    let s = \"one\"; // http://halo.dev/a\n}\n\nfn b() {}\nlet c = [1, (2)];\n", "a.rs".into());
        buf.path = Some(PathBuf::from("a.rs"));
        let id = editors.insert_doc(buf);
        editors.place(id, false);
        let mut theme = Theme::dark();
        for step in 0..12 {
            let mut events = vec![];
            let lang = &mut editors.docs.get_mut(&id).unwrap().lang;
            match step {
                2 => events.push(Event::Text("(".into())),
                3 => lang.hints = vec![lsp::Hint { line: 1, col: 9, pos: 0, label: ": &str".into() }],
                4 => lang.hints[0].label = ": String".into(),
                5 => drop(lang.tokens.insert(4, vec![(3, 1, 1)])),
                6 => drop(lang.tokens.insert(4, vec![(3, 1, 2)])),
                7 => lang.colors = Some(vec![lsp::ColorInfo { start: (5, 9), end: (5, 10), rgba: [1.0, 0.0, 0.0, 1.0] }]),
                8 => theme = Theme::light(),
                9 => settings.word_wrap = "on".into(),
                10 => settings.font_size += 3.0,
                11 => settings.inlay_hints = false,
                _ => {}
            }
            editors.groups[0].tabs[0].sels = vec![Sel::caret(0)];
            let draw = |events: Vec<Event>, editors: &mut Editors| {
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), events, focused: true, ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &theme, &settings, &Git::new(), &mut vec![]));
                out.textures_delta.clear();
                let mut found = vec![];
                out.shapes.iter().for_each(|s| jobs(&s.shape, &mut found));
                found
            };
            draw(events, &mut editors);
            let kept = draw(vec![], &mut editors);
            editors.groups[0].tabs[0].drawn = Default::default();
            assert!(kept == draw(vec![], &mut editors), "step {step}");
        }
    }

    #[test]
    fn hides_values_in_painted_rows_and_reveals_all_selection_lines() {
        fn labels(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| labels(s, out)),
                _ => {}
            }
        }
        let ctx = egui::Context::default();
        let settings = Settings { lsp: false, ..Settings::default() };
        let mut editors = Editors::new();
        let raw = "A=first\nB=second\nC=third\nD=fourth";
        let mut buf = Document::from_text(raw, ".env".into());
        buf.path = Some(PathBuf::from(".env"));
        let sels = vec![Sel::new(buf.line_start(1), 0), Sel::caret(buf.line_start(3))];
        let id = editors.insert_doc(buf);
        editors.place(id, false);
        editors.groups[0].tabs[0].sels = sels;
        let mut draw = |settings: &Settings| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), settings, &Git::new(), &mut vec![]));
            out.textures_delta.clear();
            let mut text = vec![];
            out.shapes.iter().for_each(|s| labels(&s.shape, &mut text));
            text
        };
        let _ = draw(&settings);
        let text = draw(&settings);
        for line in ["A=first", "B=second", "D=fourth"] { assert!(text.iter().any(|s| s == line)); }
        assert!(text.contains(&format!("C={}", "\u{2022}".repeat(5))));
        assert!(!text.iter().any(|s| s.contains("third")));
        let text = draw(&Settings { hide_secrets: false, ..settings });
        assert!(text.iter().any(|s| s == "C=third"));
        assert_eq!(editors.docs[&id].buf.rope.to_string(), raw);
    }

    #[test]
    fn draws_whitespace_rulers_guides_and_sticky_scopes() {
        let ctx = egui::Context::default();
        let settings = Settings { render_whitespace: "all".into(), rulers: vec![20, 40], ..Settings::default() };
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        let body: String = (0..200).map(|i| format!("        call({i}, [a, \"(\"]);\n")).collect();
        frame_with(&ctx, &mut editors, vec![Event::Paste(format!("mod m {{\n    fn f() {{\n\t{body}    }}\n}}\n"))], &settings);
        editors.exec(&Command::GoTo(100, 5), &settings, &ctx);
        for _ in 0..4 {
            frame_with(&ctx, &mut editors, vec![], &settings);
        }
        let tab = &editors.groups[0].tabs[0];
        assert_eq!(tab.stuck, 2);
        assert!(tab.pair.1.is_some());
        let click = Event::PointerButton { pos: pos2(200.0, TAB_H + 22.0 + 6.0), button: PointerButton::Primary, pressed: true, modifiers: Default::default() };
        frame_with(&ctx, &mut editors, vec![Event::PointerMoved(pos2(200.0, TAB_H + 22.0 + 6.0))], &settings);
        frame_with(&ctx, &mut editors, vec![click.clone()], &settings);
        let Event::PointerButton { pos, button, modifiers, .. } = click else { unreachable!() };
        frame_with(&ctx, &mut editors, vec![Event::PointerButton { pos, button, pressed: false, modifiers }], &settings);
        assert_eq!(editors.status().unwrap().line, 1);
    }

    #[test]
    fn right_click_in_text_opens_the_menu() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &Settings::default(), &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("hello world\nsecond".into())]);
        for pos in [pos2(200.0, TAB_H + 30.0), pos2(400.0, 400.0)] {
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Default::default() };
            frame(&ctx, &mut editors, vec![Event::PointerMoved(pos)]);
            frame(&ctx, &mut editors, vec![button(true)]);
            frame(&ctx, &mut editors, vec![button(false)]);
            frame(&ctx, &mut editors, vec![]);
        }
    }

    #[test]
    fn close_to_the_right_and_close_saved_keep_pinned_and_dirty_tabs() {
        let ctx = egui::Context::default();
        let settings = Settings { lsp: false, ..Settings::default() };
        let dir = std::env::temp_dir().join(format!("halo-close-right-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut editors = Editors::new();
        for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"] {
            std::fs::write(dir.join(name), "text\n").unwrap();
            editors.open_kept(&dir.join(name));
        }
        editors.finish_loads();
        let titles = |e: &Editors| e.groups[0].tabs.iter().map(|t| e.docs[&t.doc].buf.title.clone()).collect::<Vec<_>>();
        editors.groups[0].tabs[3].pinned = true;
        editors.show_tab(0, 4);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![Event::Text("x".into())], &settings);
        editors.show_tab(0, 2);
        editors.exec(&Command::CloseEditorsToTheRight, &settings, &ctx);
        assert_eq!(titles(&editors), ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]);
        assert_eq!(editors.closing, Some((0, 4)));
        editors.closing = None;
        editors.exec(&Command::CloseSavedEditors, &settings, &ctx);
        assert_eq!(titles(&editors), ["d.txt", "e.txt"]);
        std::fs::write(dir.join("g.txt"), "text\n").unwrap();
        editors.open(&dir.join("g.txt"));
        editors.finish_loads();
        assert!(editors.groups[0].tabs.last().unwrap().preview);
        editors.exec(&Command::KeepEditor, &settings, &ctx);
        assert!(!editors.groups[0].tabs.last().unwrap().preview);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn previews_replace_each_other_and_history_moves_both_ways() {
        let ctx = egui::Context::default();
        let settings = Settings { lsp: false, ..Settings::default() };
        let dir = std::env::temp_dir().join(format!("halo-preview-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str| dir.join(name);
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(file(name), format!("{name}\nsecond\n")).unwrap();
        }
        let mut editors = Editors::new();
        let titles = |e: &Editors| e.groups[0].tabs.iter().map(|t| (e.docs[&t.doc].buf.title.clone(), t.preview)).collect::<Vec<_>>();
        editors.open(&file("a.txt"));
        editors.finish_loads();
        frame_with(&ctx, &mut editors, vec![], &settings);
        editors.open(&file("b.txt"));
        editors.finish_loads();
        assert_eq!(titles(&editors), vec![("b.txt".to_owned(), true)]);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![Event::Text("x".into())], &settings);
        editors.open(&file("c.txt"));
        editors.finish_loads();
        assert_eq!(titles(&editors), vec![("b.txt".to_owned(), false), ("c.txt".to_owned(), true)]);
        editors.exec(&Command::KeepEditor, &settings, &ctx);
        editors.open(&file("a.txt"));
        editors.finish_loads();
        assert_eq!(titles(&editors).len(), 3);

        editors.exec(&Command::GoBack, &settings, &ctx);
        assert_eq!(editors.active_path(), Some(file("c.txt")));
        editors.exec(&Command::GoBack, &settings, &ctx);
        assert_eq!(editors.active_path(), Some(file("b.txt")));
        editors.exec(&Command::GoForward, &settings, &ctx);
        assert_eq!(editors.active_path(), Some(file("c.txt")));

        frame_with(&ctx, &mut editors, vec![], &settings);
        editors.exec(&Command::NextEditor, &settings, &ctx);
        frame_with(&ctx, &mut editors, vec![], &settings);
        assert_eq!(editors.active_path(), Some(file("b.txt")));
        editors.exec(&Command::CloseEditor, &settings, &ctx);
        frame_with(&ctx, &mut editors, vec![], &settings);
        editors.closing = None;
        editors.exec(&Command::NextEditor, &settings, &ctx);
        frame_with(&ctx, &mut editors, vec![], &settings);
        let before = editors.active_path().unwrap();
        editors.exec(&Command::CloseEditor, &settings, &ctx);
        assert_eq!(titles(&editors).len(), 2);
        editors.exec(&Command::ReopenClosed, &settings, &ctx);
        assert_eq!((titles(&editors).len(), editors.active_path()), (3, Some(before)));

        editors.open(&file("a.txt"));
        editors.finish_loads();
        editors.exec(&Command::GoToLastEditLocation, &settings, &ctx);
        assert_eq!(editors.active_path(), Some(file("b.txt")));
        assert_eq!(editors.with_active(|_, tab| tab.sels[0].head), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_keeps_a_preview_tab() {
        let ctx = egui::Context::default();
        let settings = Settings { lsp: false, ..Settings::default() };
        let dir = std::env::temp_dir().join(format!("halo-save-preview-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(dir.join(name), "text\n").unwrap();
        }
        let mut editors = Editors::new();
        let previews = |e: &Editors| e.groups[0].tabs.iter().map(|t| t.preview).collect::<Vec<_>>();
        editors.open(&dir.join("a.txt"));
        editors.finish_loads();
        editors.exec(&Command::Save, &settings, &ctx);
        editors.open(&dir.join("b.txt"));
        editors.finish_loads();
        assert_eq!(previews(&editors), vec![false, true]);
        editors.active_doc().unwrap().0.buf.mark_dirty();
        editors.exec(&Command::SaveAll, &settings, &ctx);
        editors.open(&dir.join("c.txt"));
        editors.finish_loads();
        assert_eq!(previews(&editors), vec![false, false, true]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn markdown_lists_continue_and_commands_edit_markdown_files() {
        let ctx = egui::Context::default();
        let settings = Settings { lsp: false, ..Settings::default() };
        let dir = std::env::temp_dir().join(format!("halo-mdedit-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
        std::fs::write(dir.join("a.md"), "").unwrap();
        let mut editors = Editors::new();
        editors.open(&dir.join("a.md"));
        editors.finish_loads();
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![Event::Text("1. one".into())], &settings);
        frame_with(&ctx, &mut editors, vec![key(Key::Enter, Default::default())], &settings);
        frame_with(&ctx, &mut editors, vec![Event::Text("two".into())], &settings);
        assert_eq!(text(&editors), "1. one\n2. two");
        editors.exec(&Command::MarkdownToggleBold, &settings, &ctx);
        assert_eq!(text(&editors), "1. one\n2. **two**");
        editors.exec(&Command::SelectAll, &settings, &ctx);
        frame_with(&ctx, &mut editors, vec![Event::Paste("|a|b|\n|-|-|\n|1|2|".into())], &settings);
        editors.exec(&Command::FormatDocument, &settings, &ctx);
        assert_eq!(text(&editors), "| a   | b   |\n| --- | --- |\n| 1   | 2   |");
        for _ in 0..50 {
            if editors.word_count(&ctx).is_some_and(|c| c.words == 15) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(editors.word_count(&ctx).map(|c| c.words), Some(15));
        let off = Settings { markdown_list_continuation: false, ..settings.clone() };
        editors.exec(&Command::SelectAll, &off, &ctx);
        frame_with(&ctx, &mut editors, vec![Event::Paste("- a".into())], &off);
        frame_with(&ctx, &mut editors, vec![key(Key::Enter, Default::default())], &off);
        assert_eq!(text(&editors), "- a\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn completes_snippets_and_expands_emmet_with_tab_stops() {
        let ctx = egui::Context::default();
        let settings = Settings { lsp: false, ..Settings::default() };
        let dir = std::env::temp_dir().join(format!("halo-snippet-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
        let plain = |k: Key| key(k, Default::default());
        let typing = |text: &str| text.chars().map(|c| Event::Text(c.to_string())).collect::<Vec<_>>();

        std::fs::write(dir.join("a.sh"), "").unwrap();
        let mut editors = Editors::new();
        editors.open(&dir.join("a.sh"));
        editors.finish_loads();
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        for event in typing("tod") {
            frame_with(&ctx, &mut editors, vec![event], &settings);
        }
        frame_with(&ctx, &mut editors, vec![plain(Key::Enter)], &settings);
        assert_eq!(text(&editors), "TODO: ");

        std::fs::write(dir.join("b.html"), "").unwrap();
        let mut editors = Editors::new();
        editors.open(&dir.join("b.html"));
        editors.finish_loads();
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![Event::Text("a.x+p".into())], &settings);
        frame_with(&ctx, &mut editors, vec![plain(Key::Tab)], &settings);
        assert_eq!(text(&editors), "<a class=\"x\" href=\"\"></a>\n<p></p>");
        frame_with(&ctx, &mut editors, typing("u"), &settings);
        frame_with(&ctx, &mut editors, vec![plain(Key::Tab)], &settings);
        frame_with(&ctx, &mut editors, typing("t"), &settings);
        frame_with(&ctx, &mut editors, vec![plain(Key::Tab), plain(Key::Tab)], &settings);
        frame_with(&ctx, &mut editors, typing("!"), &settings);
        assert_eq!(text(&editors), "<a class=\"x\" href=\"u\">t</a>\n<p></p>!");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn renaming_a_tag_renames_its_partner_in_one_undo_step() {
        let ctx = egui::Context::default();
        let dir = std::env::temp_dir().join(format!("halo-linked-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.html"), "<div>\n  <br><div>x</div>\n</div>").unwrap();
        let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
        let typing = |text: &str| text.chars().map(|c| Event::Text(c.to_string())).collect::<Vec<_>>();
        for linked in [true, false] {
            let settings = Settings { lsp: false, linked_editing: linked, ..Settings::default() };
            let mut editors = Editors::new();
            editors.open(&dir.join("a.html"));
            editors.finish_loads();
            frame_with(&ctx, &mut editors, vec![], &settings);
            frame_with(&ctx, &mut editors, vec![], &settings);
            editors.groups[0].tabs[0].sels = vec![Sel::new(1, 4)];
            frame_with(&ctx, &mut editors, vec![], &settings);
            for event in typing("span") {
                frame_with(&ctx, &mut editors, vec![event], &settings);
            }
            let renamed = if linked { "<span>\n  <br><div>x</div>\n</span>" } else { "<span>\n  <br><div>x</div>\n</div>" };
            assert_eq!(text(&editors), renamed);
            assert_eq!(editors.groups[0].tabs[0].sels.len(), 1);
            editors.exec(&Command::Undo, &settings, &ctx);
            assert_eq!(text(&editors), "<div>\n  <br><div>x</div>\n</div>");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_by_pattern_inside_a_selection_and_replaces_with_groups() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("a1 b2\nc3 d4\ne5".into())]);
        editors.exec(&Command::Replace, &settings, &ctx);
        editors.find = Find { query: r"([a-z])(\d)".into(), with: "$2$1".into(), regex: true, scope: Some((3, 11)), ..std::mem::take(&mut editors.find) };
        frame(&ctx, &mut editors, vec![]);
        assert_eq!(editors.find.matches, vec![(3, 5), (6, 8), (9, 11)]);
        let click = |editors: &mut Editors, x: f32, y: f32| {
            let pos = pos2(x, y);
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(&ctx, editors, vec![Event::PointerMoved(pos)]);
            frame(&ctx, editors, vec![button(true)]);
            frame(&ctx, editors, vec![button(false)]);
        };
        let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
        let replaced = (500..880).step_by(8).any(|x| {
            click(&mut editors, x as f32, TAB_H + 22.0 + 51.0);
            text(&editors) != "a1 b2\nc3 d4\ne5"
        });
        assert!(replaced, "a replace button in the find bar");
        assert!(["a1 2b\nc3 d4\ne5", "a1 2b\n3c 4d\ne5"].contains(&text(&editors).as_str()), "{}", text(&editors));
    }

    #[test]
    fn find_input_recalls_earlier_searches_with_arrows() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        editors.exec(&Command::Find, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        for word in ["alpha", "beta", "alpha"] {
            editors.find.query = word.into();
            frame(&ctx, &mut editors, vec![key(Key::Enter, Default::default())]);
            frame(&ctx, &mut editors, vec![]);
        }
        assert_eq!(editors.find.history, ["beta", "alpha"]);
        let mut recalled = vec![];
        for arrow in [Key::ArrowUp, Key::ArrowUp, Key::ArrowDown, Key::ArrowDown] {
            frame(&ctx, &mut editors, vec![key(arrow, Default::default())]);
            recalled.push(editors.find.query.clone());
        }
        assert_eq!(recalled, ["beta", "beta", "alpha", ""]);
    }

    #[test]
    fn tab_moves_from_the_find_field_to_the_replace_field() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("one foo".into())]);
        editors.exec(&Command::Replace, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        for events in [vec![Event::Text("foo".into())], vec![key(Key::Tab, Default::default())], vec![], vec![Event::Text("bar".into())]] {
            frame(&ctx, &mut editors, events);
        }
        assert_eq!((editors.find.query.as_str(), editors.find.with.as_str()), ("foo", "bar"));
    }

    #[test]
    fn folds_hide_lines_and_carets_step_over_them() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("fn a() {\n    one();\n    two();\n}\nlast".into())]);
        frame(&ctx, &mut editors, vec![key(Key::Home, egui::Modifiers::COMMAND), key(Key::ArrowDown, Default::default())]);
        editors.exec(&Command::Fold, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        let folds = |e: &Editors| e.docs.values().next().unwrap().folds.clone();
        assert_eq!((folds(&editors), editors.status().unwrap().line, editors.groups[0].tabs[0].rows.1.clone()), (vec![(0, 2)], 1, vec![0, 1, 1, 1, 2, 3]));
        frame(&ctx, &mut editors, vec![key(Key::ArrowDown, Default::default())]);
        assert_eq!(editors.status().unwrap().line, 4);
        frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
        assert_eq!(folds(&editors), vec![(0, 2)]);
        editors.exec(&Command::GoTo(2, 1), &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        assert!(folds(&editors).is_empty());
    }

    #[test]
    fn folds_by_level_and_recursively_keeping_nested_state() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("fn a() {\n    if x {\n        one();\n    }\n    if y {\n        two();\n    }\n}\nlast".into())]);
        let folds = |e: &Editors| e.docs.values().next().unwrap().folds.clone();
        let run = |editors: &mut Editors, cmd: Command| {
            editors.exec(&cmd, &settings, &ctx);
            frame(&ctx, editors, vec![]);
            (folds(editors), editors.status().unwrap().line)
        };
        assert_eq!(run(&mut editors, Command::FoldLevel(2)), (vec![(1, 2), (4, 5)], 9));
        assert_eq!(run(&mut editors, Command::GoTo(3, 1)), (vec![(4, 5)], 3));
        assert_eq!(run(&mut editors, Command::FoldRecursively), (vec![(1, 2), (4, 5)], 2));
        assert_eq!(run(&mut editors, Command::GoTo(1, 1)), (vec![(1, 2), (4, 5)], 1));
        assert_eq!(run(&mut editors, Command::FoldRecursively), (vec![(0, 6), (1, 2), (4, 5)], 1));
        assert_eq!(editors.groups[0].tabs[0].rows.1, vec![0, 1, 1, 1, 1, 1, 1, 1, 2, 3]);
        assert_eq!(run(&mut editors, Command::Unfold), (vec![(1, 2), (4, 5)], 1));
        assert_eq!(run(&mut editors, Command::UnfoldRecursively), (vec![], 1));
    }

    #[test]
    fn types_into_a_view_and_survives_split_and_close() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        assert!(editors.has_focus());
        frame(&ctx, &mut editors, vec![Event::Text("fn main() {".into())]);
        let enter = Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        frame(&ctx, &mut editors, vec![enter, Event::Text("x".into())]);
        let text = editors.docs.values().next().unwrap().buf.rope.to_string();
        assert_eq!(text, "fn main() {\n    x");
        let status = editors.status().unwrap();
        assert_eq!((status.line, status.column), (2, 6));
        assert!(editors.any_dirty());

        editors.exec(&Command::SplitEditor, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        assert_eq!(editors.groups.len(), 2);
        editors.exec(&Command::Undo, &settings, &ctx);
        editors.exec(&Command::Undo, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        editors.exec(&Command::CloseEditor, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        assert_eq!(editors.groups.len(), 1);
        assert_eq!(editors.docs.len(), 1);
    }

    #[test]
    fn tab_gaps_use_the_dragged_width_and_respect_the_pin_boundary() {
        let tabs = [(40.0, true), (85.0, false), (60.0, false)];
        let layout = |hidden, incoming| tab_layout(&tabs, hidden, incoming);
        assert_eq!(layout(Some(1), None), (None, vec![0.0, 40.0, 40.0], 100.0));
        assert_eq!(layout(Some(1), Some((85.0, false, 200.0))), (Some(2), vec![0.0, 40.0, 40.0], 185.0));
        assert_eq!(layout(Some(2), Some((60.0, false, 0.0))), (Some(1), vec![0.0, 100.0, 125.0], 185.0));
        assert_eq!(layout(None, Some((50.0, true, 200.0))), (Some(1), vec![0.0, 90.0, 175.0], 235.0));
        assert_eq!(layout(None, Some((50.0, false, 90.0))), (Some(2), vec![0.0, 40.0, 175.0], 235.0));
        assert_eq!(layout(Some(0), Some((40.0, false, 90.0))), (Some(1), vec![0.0, 0.0, 125.0], 185.0));
        assert_eq!(tab_layout(&[], None, Some((50.0, true, 10.0))), (Some(0), vec![], 50.0));
    }

    #[test]
    fn wrapped_tabs_start_a_new_row_when_the_next_one_does_not_fit() {
        let tabs = [(100.0, false), (100.0, false), (100.0, false)];
        let lefts = [0.0, 100.0, 200.0];
        assert_eq!(tab_rows(&tabs, &lefts, None, 250.0), (vec![(0.0, 0), (100.0, 0), (0.0, 1)], vec![0.0, 200.0]));
        assert_eq!(tab_rows(&tabs, &lefts, None, f32::INFINITY).1.len(), 1);
        assert_eq!(tab_rows(&tabs, &[0.0, 0.0, 100.0], Some(0), 200.0).0, vec![(0.0, 0), (0.0, 0), (100.0, 0)]);
        assert_eq!(tab_rows(&[(300.0, false)], &[0.0], None, 250.0).0, vec![(0.0, 0)]);
    }

    #[test]
    fn wrap_tabs_grows_the_strip_to_more_rows() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        let mut settings = Settings::default();
        for _ in 0..12 {
            editors.exec(&Command::NewFile, &settings, &ctx);
        }
        let strip = |ctx: &egui::Context| ctx.read_response(Id::new(("editor_strip", 0usize))).unwrap().rect.height();
        frame_with(&ctx, &mut editors, vec![], &settings);
        assert_eq!(strip(&ctx), TAB_H);
        settings.wrap_tabs = true;
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        assert!(strip(&ctx) >= 2.0 * TAB_H, "{}", strip(&ctx));
    }

    fn tab_button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton { pos, button, pressed, modifiers: Default::default() }
    }

    #[test]
    fn drags_tabs_between_strips_and_cancels_over_the_body() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        let settings = Settings::default();
        for _ in 0..3 {
            editors.exec(&Command::NewFile, &settings, &ctx);
        }
        editors.exec(&Command::SplitEditor, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        let tab_rect = |g: usize, doc: u64| ctx.read_response(Id::new(("editor_tab", g, doc))).unwrap().rect;
        let start = tab_rect(0, 1).center();
        let target = tab_rect(1, 3);
        let end = target.left_center() + vec2(5.0, 0.0);
        let primary = |pos, pressed| tab_button(pos, PointerButton::Primary, pressed);
        frame(&ctx, &mut editors, vec![Event::PointerMoved(start), primary(start, true)]);
        frame(&ctx, &mut editors, vec![Event::PointerMoved(end)]);
        frame(&ctx, &mut editors, vec![]);
        assert!(editors.drag.is_some());
        assert!(matches!(editors.drop, Some(DropAt::Tab(1, 0))));
        let sliding = tab_rect(1, 3).left();
        for _ in 0..12 {
            frame(&ctx, &mut editors, vec![]);
        }
        assert!(tab_rect(1, 3).left() > sliding);
        assert!((tab_rect(1, 3).left() - target.left() - editors.drag.as_ref().unwrap().face.width()).abs() < 1.0);
        let body = pos2(end.x, 250.0);
        frame(&ctx, &mut editors, vec![Event::PointerMoved(body)]);
        assert!(matches!(editors.drop, Some(DropAt::Split(1, layout::Dir::Left))));
        frame(&ctx, &mut editors, vec![key(Key::Escape, Default::default())]);
        frame(&ctx, &mut editors, vec![primary(body, false)]);
        assert!(editors.drag.is_none());
        assert_eq!(editors.groups.len(), 2);
        assert_eq!(editors.groups[0].tabs[0].doc, 1);

        frame(&ctx, &mut editors, vec![Event::PointerMoved(start), primary(start, true)]);
        frame(&ctx, &mut editors, vec![Event::PointerMoved(end)]);
        frame(&ctx, &mut editors, vec![primary(end, false)]);
        assert!(editors.drag.is_none());
        assert_eq!(editors.groups[1].tabs.iter().map(|t| t.doc).collect::<Vec<_>>(), [1, 3]);
        assert_eq!((editors.active, editors.groups[1].active), (1, 0));
    }

    #[test]
    fn tab_clicks_select_and_close_without_dragging() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        for _ in 0..3 {
            editors.exec(&Command::NewFile, &Settings::default(), &ctx);
        }
        frame(&ctx, &mut editors, vec![]);
        let rect = |doc: u64| ctx.read_response(Id::new(("editor_tab", 0usize, doc))).unwrap().rect;
        let click = |editors: &mut Editors, pos, button| {
            frame(&ctx, editors, vec![Event::PointerMoved(pos), tab_button(pos, button, true)]);
            frame(&ctx, editors, vec![tab_button(pos, button, false)]);
            frame(&ctx, editors, vec![]);
        };
        click(&mut editors, rect(1).center(), PointerButton::Primary);
        assert_eq!(editors.groups[0].active, 0);
        assert!(editors.drag.is_none());
        click(&mut editors, rect(2).center(), PointerButton::Middle);
        assert_eq!(editors.groups[0].tabs.len(), 2);
        click(&mut editors, TabFace::close_rect(rect(1).translate(vec2(rect(1).width(), 0.0))).center(), PointerButton::Primary);
        assert_eq!(editors.groups[0].tabs.len(), 1);
        assert_eq!(editors.groups[0].tabs[0].doc, 1);
    }

    #[test]
    fn moves_pins_and_splits_tabs() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        for _ in 0..3 {
            editors.exec(&Command::NewFile, &settings, &ctx);
        }
        let docs = |e: &Editors, g: usize| e.groups[g].tabs.iter().map(|t| t.doc).collect::<Vec<_>>();
        editors.drop_tab((0, 0), DropAt::Tab(0, 3));
        assert_eq!((docs(&editors, 0), editors.groups[0].active), (vec![2, 3, 1], 2));

        editors.groups[0].tabs[2].pinned = true;
        editors.place_tab((0, 2), 0, usize::MAX);
        assert_eq!(docs(&editors, 0), vec![1, 2, 3]);
        editors.drop_tab((0, 0), DropAt::Tab(0, 3));
        editors.drop_tab((0, 2), DropAt::Tab(0, 0));
        assert_eq!(docs(&editors, 0), vec![1, 3, 2]);
        editors.groups[0].active = 0;
        editors.exec(&Command::CloseEditor, &settings, &ctx);
        assert_eq!(docs(&editors, 0).len(), 3);

        editors.drop_tab((0, 2), DropAt::Split(0, layout::Dir::Left));
        assert_eq!((docs(&editors, 1), docs(&editors, 0), editors.active), (vec![2], vec![1, 3], 1));
        assert_eq!(editors.grid.wins[0].node.leaves(), vec![1, 0]);
        editors.drop_tab((1, 0), DropAt::Tab(0, 1));
        frame(&ctx, &mut editors, vec![]);
        assert_eq!((editors.groups.len(), docs(&editors, 0)), (1, vec![1, 2, 3]));
    }

    #[test]
    fn opens_read_only_diff_tabs_and_reuses_them() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        let diff = Some(Path::new("changes.diff"));
        editors.open_text("a.txt (changes)", "@@ -1 +1 @@\r\n-one\r\n+two\r\n", diff);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
        editors.open_text("a.txt (changes)", "", diff);
        frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
        assert_eq!(editors.docs.len(), 1);
        assert_eq!(editors.groups[0].tabs.len(), 1);
        assert_eq!(editors.docs.values().next().unwrap().buf.rope.to_string(), "No differences.\n");
        assert_eq!(editors.status().unwrap().language, "Diff");
        assert!(!editors.any_dirty());
    }

    #[test]
    fn shows_debug_text_views_and_refreshes_them_in_place() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        editors.show_text("Disassembly", "a\n", Some(0), false);
        assert!(editors.docs.is_empty() && editors.text_view("Disassembly").is_none());
        editors.show_text("Disassembly", "Loading\n", None, true);
        frame(&ctx, &mut editors, vec![]);
        assert_eq!(editors.text_view("Disassembly"), Some(true));
        editors.open_untitled("other");
        editors.show_text("Disassembly", "  0x1  nop\n  0x2  ret\n  0x3  int3\n", Some(1), false);
        assert_eq!((editors.groups[0].tabs.len(), editors.text_view("Disassembly")), (2, Some(false)));
        let id = editors.text_doc("Disassembly").unwrap();
        let tab = editors.groups[0].tabs.iter().find(|t| t.doc == id).unwrap();
        assert_eq!((tab.sels[0].head, tab.reveal), (11, Some(11)));
        assert!(editors.docs[&id].buf.read_only && editors.docs[&id].buf.rope.to_string().ends_with("int3\n"));
        editors.marks.band = Some(("Disassembly".into(), 1));
        editors.show_text("Disassembly", "x\n", None, true);
        frame(&ctx, &mut editors, vec![Event::Text("y".into())]);
        assert_eq!(editors.docs[&id].buf.rope.to_string(), "x\n");
        assert!(editors.groups[0].tabs.iter().find(|t| t.doc == id).unwrap().sels[0].head <= 2);
    }

    #[test]
    fn accepts_a_conflict_side_from_the_bar() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &Settings::default(), &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other\nend\n".into())]);
        frame(&ctx, &mut editors, vec![]);
        let click = |editors: &mut Editors, x: f32| {
            let pos = pos2(x, 585.0);
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(&ctx, editors, vec![Event::PointerMoved(pos)]);
            frame(&ctx, editors, vec![button(true)]);
            frame(&ctx, editors, vec![button(false)]);
        };
        let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
        let resolved = (60..500).step_by(10).any(|x| {
            click(&mut editors, x as f32);
            !text(&editors).contains("<<<<<<<")
        });
        assert!(resolved, "an accept button in the conflict bar");
        assert_eq!(text(&editors), "ours\nend\n");
    }

    #[test]
    fn draws_lens_rows_and_inlay_hints_and_maps_clicks_through_them() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("fn a() {}
fn b() {}
".into())]);
        let symbol = |name: &str, line| lsp::Symbol { name: name.into(), kind: 12, line, col: 3, end_line: line, depth: 0, container: String::new(), path: None };
        let place = lsp::Location { path: "x.rs".into(), start: (0, 0), end: (0, 1), label: String::new() };
        let lang = &mut editors.docs.values_mut().next().unwrap().lang;
        lang.attached = true;
        lang.symbols = vec![symbol("a", 0), symbol("b", 1)];
        lang.lens = (0..2).map(|at| intel::Lens { id: at as u64, symbol: lang.symbols[at].clone(), refs: Some(vec![place.clone()]), impls: None, asked: true, held: false }).collect();
        lang.hints = vec![lsp::Hint { line: 1, col: 2, pos: 0, label: ": T".into() }];
        lang.tokens.insert(1, vec![(3, 1, 2)]);
        frame(&ctx, &mut editors, vec![]);

        let font = FontId::monospace(settings.font_size);
        let small = FontId::monospace((settings.font_size * 0.9).round());
        let (char_w, hint_w, row_h) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.glyph_width(&small, 'm'), f.row_height(&font)));
        let line_h = (row_h * 1.25).round();
        let top = TAB_H + 22.0;
        let text_x = 8.0 * char_w + 6.0;
        let click = |editors: &mut Editors, pos: Pos2| {
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(&ctx, editors, vec![Event::PointerMoved(pos)]);
            frame(&ctx, editors, vec![button(true)]);
            frame(&ctx, editors, vec![button(false)]);
        };
        click(&mut editors, pos2(text_x + 3.0 * char_w + 3.0 * hint_w + 1.0, top + 3.5 * line_h));
        frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
        let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
        assert_eq!(text(&editors), "fn a() {}
fn xb() {}
");
        assert_eq!(editors.docs.values().next().unwrap().lang.hints.len(), 0);

        click(&mut editors, pos2(text_x + 4.0, top + 2.5 * line_h));
        frame(&ctx, &mut editors, vec![]);
        let peek = editors.intel.peek.as_ref().expect("a click on the lens opens the peek list");
        assert_eq!((peek.doc, peek.pos), (1, 13));
        assert_eq!(text(&editors), "fn a() {}
fn xb() {}
");
        let escape = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        frame(&ctx, &mut editors, vec![escape]);
        assert!(editors.intel.peek.is_none());
    }

    #[test]
    fn inlay_hints_stay_beside_their_code_while_typing_and_wait_for_the_caret_to_leave() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("let a = f(1);\nlet b = 2;".into())]);
        let hint = |line, col, label: &str| lsp::Hint { line, col, pos: 0, label: label.into() };
        let reply = |editors: &mut Editors, hints: Vec<lsp::Hint>| {
            let typing = editors.typing_at(1);
            let doc = editors.docs.get_mut(&1).unwrap();
            doc.lang.take_hints(&doc.buf, hints, typing);
        };
        let shown = |editors: &Editors| editors.docs[&1].lang.hints.iter().map(|h| (h.line, h.col, h.label.clone())).collect::<Vec<_>>();
        let at = |line, col, label: &str| (line, col, label.to_owned());
        editors.docs.get_mut(&1).unwrap().buf.edited = None;
        reply(&mut editors, vec![hint(0, 5, ": i32"), hint(0, 10, "x: "), hint(1, 5, ": i32")]);

        editors.groups[0].tabs[0].sels = vec![Sel::caret(10)];
        frame(&ctx, &mut editors, vec![Event::Text("9".into())]);
        assert_eq!(shown(&editors), [at(0, 5, ": i32"), at(0, 10, "x: "), at(1, 5, ": i32")]);
        editors.groups[0].tabs[0].sels = vec![Sel::caret(5)];
        frame(&ctx, &mut editors, vec![Event::Text("b".into())]);
        assert_eq!(shown(&editors), [at(0, 6, ": i32"), at(0, 11, "x: "), at(1, 5, ": i32")]);
        frame(&ctx, &mut editors, vec![key(Key::Enter, Default::default())]);
        assert_eq!(shown(&editors), [at(0, 6, ": i32"), at(1, 5, "x: "), at(2, 5, ": i32")]);

        reply(&mut editors, vec![hint(2, 5, ": u8")]);
        editors.exec(&Command::GoTo(3, 11), &settings, &ctx);
        frame(&ctx, &mut editors, vec![Event::Text("0".into())]);
        reply(&mut editors, vec![hint(0, 6, ": T"), hint(2, 3, "new")]);
        assert_eq!(shown(&editors), [at(0, 6, ": T"), at(2, 5, ": u8")], "the line being typed keeps its hints");
        assert_eq!(editors.docs[&1].lang.hints_held, Some(2));
        editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        assert_eq!(editors.docs[&1].lang.hints_held, None);
        reply(&mut editors, vec![hint(2, 3, "new")]);
        assert_eq!(shown(&editors), [at(2, 3, "new")]);
    }

    #[test]
    fn typing_and_late_lens_rows_leave_the_caret_line_where_it_is() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste((0..200).map(|n| format!("line {n}\n")).collect())]);
        editors.exec(&Command::GoTo(101, 1), &settings, &ctx);
        let rest = |editors: &mut Editors| (0..40).for_each(|_| frame(&ctx, editors, vec![]));
        rest(&mut editors);
        let row_h = ctx.fonts_mut(|f| f.row_height(&FontId::monospace(settings.font_size)));
        let line_h = (row_h * 1.25).round();
        let offset = |editors: &Editors| editors.groups[0].tabs[0].anchor.3;
        let last = |editors: &Editors| ((offset(editors) + 600.0 - TAB_H - 22.0) / line_h) as usize - 1;

        for line in [last(&editors), (offset(&editors) / line_h).ceil() as usize + editors.groups[0].tabs[0].stuck] {
            let before = offset(&editors);
            let start = editors.docs[&1].buf.line_start(line);
            editors.groups[0].tabs[0].sels = vec![Sel::caret(start)];
            frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
            rest(&mut editors);
            assert_eq!(offset(&editors), before, "typing in visible line {line} does not scroll");
        }

        let before = offset(&editors);
        let caret = editors.docs[&1].buf.line_of(editors.groups[0].tabs[0].sels[0].head);
        let lens = |line| (lsp::CodeLens { line, title: "Run".into(), command: String::new(), args: serde_json::Value::Null, raw: serde_json::Value::Null }, true);
        let lang = &mut editors.docs.get_mut(&1).unwrap().lang;
        (lang.attached, lang.code_lens) = (true, vec![lens(3), lens(caret), lens(caret + 1)]);
        rest(&mut editors);
        assert_eq!(offset(&editors), before + 2.0 * line_h);
        editors.docs.get_mut(&1).unwrap().lang.code_lens.clear();
        rest(&mut editors);
        assert_eq!(offset(&editors), before);
    }

    #[test]
    fn multi_press_drags_extend_by_word_and_by_line() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("alpha beta gamma\nsecond line here\nthird\n".into())]);
        frame(&ctx, &mut editors, vec![]);
        let font = FontId::monospace(settings.font_size);
        let (char_w, row_h) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
        let line_h = (row_h * 1.25).round();
        let at = |col: f32, line: f32| pos2(8.0 * char_w + 6.0 + col * char_w, TAB_H + 22.0 + (line + 0.5) * line_h);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let sel = |e: &Editors| (e.groups[0].tabs[0].sels.len(), e.groups[0].tabs[0].sels[0].anchor, e.groups[0].tabs[0].sels[0].head);
        let presses = |editors: &mut Editors, from: Pos2, count: usize, to: Option<Pos2>| {
            frame(&ctx, editors, vec![Event::PointerMoved(from)]);
            for i in 0..count {
                frame(&ctx, editors, vec![button(from, true)]);
                if i + 1 < count {
                    frame(&ctx, editors, vec![button(from, false)]);
                }
            }
            let mid = sel(editors);
            if let Some(to) = to {
                frame(&ctx, editors, vec![Event::PointerMoved(to)]);
                frame(&ctx, editors, vec![]);
            }
            frame(&ctx, editors, vec![button(to.unwrap_or(from), false)]);
            for _ in 0..30 {
                frame(&ctx, editors, vec![]);
            }
            mid
        };
        assert_eq!(presses(&mut editors, at(8.5, 0.0), 2, Some(at(13.5, 0.0))), (1, 6, 10));
        assert_eq!(sel(&editors), (1, 6, 16));
        presses(&mut editors, at(13.5, 0.0), 2, Some(at(2.5, 0.0)));
        assert_eq!(sel(&editors), (1, 16, 0));
        presses(&mut editors, at(8.5, 0.0), 2, None);
        assert_eq!(sel(&editors), (1, 6, 10));
        assert_eq!(presses(&mut editors, at(3.5, 1.0), 3, Some(at(1.5, 0.0))), (1, 17, 34));
        assert_eq!(sel(&editors), (1, 34, 0));
        presses(&mut editors, at(3.5, 1.0), 3, None);
        assert_eq!(sel(&editors), (1, 17, 34));
    }

    #[test]
    fn the_wheel_scrolls_during_a_selection_drag_and_extends_it() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste((0..200).map(|n| format!("line {n}\n")).collect())]);
        editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
        for _ in 0..4 {
            frame(&ctx, &mut editors, vec![]);
        }
        let font = FontId::monospace(settings.font_size);
        let (char_w, row_h) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
        let line_h = (row_h * 1.25).round();
        let at = |col: f32, line: f32| pos2(8.0 * char_w + 6.0 + col * char_w, TAB_H + 22.0 + (line + 0.5) * line_h);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let (from, to) = (at(0.0, 1.0), at(3.0, 4.0));
        frame(&ctx, &mut editors, vec![Event::PointerMoved(from), button(from, true)]);
        let start = editors.groups[0].tabs[0].sels[0].anchor;
        frame(&ctx, &mut editors, vec![Event::PointerMoved(to)]);
        let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -150.0), phase: egui::TouchPhase::Move, modifiers: Default::default() };
        for _ in 0..8 {
            frame(&ctx, &mut editors, vec![wheel.clone()]);
        }
        for _ in 0..30 {
            frame(&ctx, &mut editors, vec![]);
        }
        frame(&ctx, &mut editors, vec![button(to, false)]);
        let (anchor, head) = editors.with_active(|buf, tab| (tab.sels[0].anchor, buf.line_of(tab.sels[0].head) - buf.line_of(start))).unwrap();
        assert_eq!(anchor, start);
        assert!(head > 10, "{head}");
    }

    #[test]
    fn gutter_clicks_toggle_breakpoints_that_follow_edits() {
        let path = std::env::temp_dir().join(format!("halo-breakpoint-test-{}.txt", std::process::id()));
        std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        let row_h = ctx.fonts_mut(|f| f.row_height(&FontId::monospace(settings.font_size)));
        let pos = pos2(5.0, TAB_H + 22.0 + 1.5 * (row_h * 1.25).round());
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&ctx, &mut editors, vec![Event::PointerMoved(pos)]);
        frame(&ctx, &mut editors, vec![button(true)]);
        frame(&ctx, &mut editors, vec![button(false)]);
        let lines = |e: &Editors| e.marks.of(&path).iter().map(|b| b.line).collect::<Vec<_>>();
        assert_eq!(lines(&editors), [1]);
        assert_eq!(editors.docs.values().next().unwrap().buf.rope.to_string(), "one\ntwo\nthree\n");
        editors.exec(&Command::GoTo(3, 1), &settings, &ctx);
        editors.exec(&Command::ToggleBreakpoint, &settings, &ctx);
        assert_eq!(lines(&editors), [1, 2]);
        editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
        frame(&ctx, &mut editors, vec![key(Key::Enter, Default::default())]);
        frame(&ctx, &mut editors, vec![]);
        assert_eq!(lines(&editors), [2, 3]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn bookmarks_follow_edits_and_jump_labels_move_the_caret() {
        let path = std::env::temp_dir().join(format!("halo-bookmark-test-{}.txt", std::process::id()));
        std::fs::write(&path, "one two\nthree four\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        editors.exec(&Command::GoTo(2, 1), &settings, &ctx);
        editors.exec(&Command::ToggleBookmark, &settings, &ctx);
        editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
        frame(&ctx, &mut editors, vec![key(Key::Enter, Default::default())]);
        frame(&ctx, &mut editors, vec![]);
        assert_eq!(editors.bookmarks.lines(&path), [2]);
        editors.exec(&Command::NextBookmark, &settings, &ctx);
        let head = |e: &Editors| e.groups[0].tabs[0].sels[0].head;
        assert_eq!(head(&editors), 9);
        editors.exec(&Command::JumpToVisible, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Text("a".into())]);
        frame(&ctx, &mut editors, vec![Event::Text("f".into())]);
        assert_eq!((head(&editors), editors.jump.is_none()), (15, true));
        assert_eq!(editors.docs.values().next().unwrap().buf.rope.to_string(), "\none two\nthree four\n");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn gutter_test_glyphs_run_tests_and_coverage_drops_on_edit() {
        use crate::test_parse::{Kind, State};
        let path = std::env::temp_dir().join(format!("halo-test-glyph-{}.txt", std::process::id()));
        std::fs::write(&path, "one
two
three
").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        let marks = crate::testing::FileMarks { tests: vec![(1, State::Passed, Kind::Rust, "t".into())], failures: vec![(2, "boom".into())], coverage: Some([(0, 1)].into()) };
        editors.tests.put(&path, marks);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        let row_h = ctx.fonts_mut(|f| f.row_height(&FontId::monospace(settings.font_size)));
        let pos = pos2(5.0, TAB_H + 22.0 + 1.5 * (row_h * 1.25).round());
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&ctx, &mut editors, vec![Event::PointerMoved(pos)]);
        frame(&ctx, &mut editors, vec![button(true)]);
        frame(&ctx, &mut editors, vec![button(false)]);
        assert_eq!(editors.tests.clicked.take(), Some((Kind::Rust, "t".into(), false)));
        assert!(editors.marks.of(&path).is_empty());
        frame(&ctx, &mut editors, vec![key(Key::Enter, Default::default())]);
        frame(&ctx, &mut editors, vec![]);
        let file = editors.tests.of(&path).unwrap();
        assert_eq!((file.tests[0].0, file.failures.len(), file.coverage.is_none()), (2, 0, true));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn watching_reloads_only_files_whose_disk_time_changed() {
        let path = std::env::temp_dir().join(format!("halo-watch-test-{}.txt", std::process::id()));
        std::fs::write(&path, "one
").unwrap();
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        assert!(!editors.reload(false));
        std::fs::write(&path, "two
").unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(60);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
        assert!(editors.reload(false));
        assert_eq!(editors.docs.values().next().unwrap().buf.rope.to_string(), "two
");
        assert!(!editors.reload(false));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn reloads_clean_documents_changed_on_disk() {
        let path = std::env::temp_dir().join(format!("halo-reload-test-{}.txt", std::process::id()));
        std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        let end = Event::Key { key: Key::End, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![end]);
        std::fs::write(&path, "1\n").unwrap();
        editors.reload_clean();
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
        let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
        assert_eq!(text(&editors), "1\nx");

        std::fs::write(&path, "other\n").unwrap();
        editors.reload_clean();
        assert_eq!(text(&editors), "1\nx");
        editors.docs.values_mut().for_each(|d| {
            d.buf.mark_clean();
            d.folds = vec![(0, 40)];
        });
        editors.reload_clean();
        assert_eq!((text(&editors).as_str(), editors.docs.values().all(|d| d.folds.is_empty())), ("other\n", true));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn auto_save_waits_for_the_delay_and_editing_settings_apply() {
        let path = std::env::temp_dir().join(format!("halo-autosave-test-{}.txt", std::process::id()));
        std::fs::write(&path, "a").unwrap();
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        assert!(!editors.auto_save_due(100.0, 1.0));
        editors.docs.values_mut().for_each(|d| d.buf.mark_dirty());
        editors.last_input = 10.0;
        assert!(!editors.auto_save_due(10.5, 1.0) && !editors.auto_save_due(12.5, 3.0));
        assert!(editors.auto_save_due(13.5, 3.0));
        assert!(!editors.auto_save_due(14.0, 3.0));
        let _ = std::fs::remove_file(&path);
        let indented = std::env::temp_dir().join(format!("halo-indent-test-{}.rs", std::process::id()));
        std::fs::write(&indented, "a\n  b\n    c\n").unwrap();
        for detect in [true, false] {
            let mut editors = Editors::new();
            editors.config.detect_indentation = detect;
            editors.open(&indented);
            editors.finish_loads();
            assert_eq!(editors.docs.values().next().unwrap().buf.indent.is_some(), detect);
        }
        let _ = std::fs::remove_file(&indented);

        let settings = Settings { auto_close: false, auto_close_quotes: true, eol: "\n".into(), ..Settings::default() };
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![Event::Text("(".into()), Event::Text("\"".into())], &settings);
        let doc = editors.docs.values().next().unwrap();
        assert_eq!((doc.buf.rope.to_string().as_str(), doc.buf.crlf), ("(\"\"", false));
    }

    #[test]
    fn maps_rows_through_a_peek_zone_lens_rows_and_folds() {
        let buf = Document::from_text("a\nb\nc\nd\ne\nf\n", "t".into());
        let (folds, lens, zone) = ([(3, 4)], [(2, 0), (5, 1)], [(2, 3)]);
        let starts = build_rows(&buf, None, &folds, &lens, &zone);
        assert_eq!(starts, vec![0, 1, 5, 7, 8, 8, 10, 11]);
        for line in (0..7).filter(|l| *l != 4) {
            let top = starts[line] as usize + lens_row(&starts, &lens, line).is_some() as usize;
            assert_eq!(locate_row(&starts, &lens, top), (line, None, 0), "line {line}");
        }
        assert_eq!((locate_row(&starts, &lens, 5), locate_row(&starts, &lens, 8)), ((2, Some(0), 0), (5, Some(1), 0)));
        assert_eq!((2..5).map(|row| locate_row(&starts, &lens, row)).collect::<Vec<_>>(), vec![(1, None, 1), (1, None, 2), (1, None, 3)]);
        assert!((0..11).all(|row| locate_row(&starts, &lens, row).0 != 4));
        assert_eq!(lens_row(&starts, &lens, 4), None);
    }

    #[test]
    fn a_peek_pushes_the_lines_below_it_down_and_escape_brings_them_back() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("alpha\nbeta\ngamma\ndelta\n".into())]);
        let drawn = |editors: &mut Editors, events: Vec<Event>| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), &settings, &Git::new(), &mut vec![]));
            out.textures_delta.clear();
            fn find(shape: &egui::Shape) -> Option<f32> {
                match shape {
                    egui::Shape::Text(text) if text.galley.text() == "gamma" => Some(text.pos.y),
                    egui::Shape::Vec(list) => list.iter().find_map(find),
                    _ => None,
                }
            }
            out.shapes.iter().find_map(|clipped| find(&clipped.shape)).expect("the line after the peek is drawn")
        };
        let before = drawn(&mut editors, vec![]);
        let place = lsp::Location { path: "x.rs".into(), start: (0, 0), end: (0, 1), label: String::new() };
        editors.intel.queued.push(Queued::Peek(1, 7, "References", vec![place]));
        drawn(&mut editors, vec![]);
        let row_h = ctx.fonts_mut(|f| f.row_height(&FontId::monospace(settings.font_size)));
        let pushed = drawn(&mut editors, vec![]);
        assert!(pushed >= before + 4.0 * (row_h * 1.25).round(), "{before} -> {pushed}");
        assert_eq!(drawn(&mut editors, vec![key(Key::ArrowDown, Default::default())]), pushed);
        assert_eq!(editors.with_active(|_, tab| tab.sels.iter().map(|s| (s.anchor, s.head)).collect::<Vec<_>>()).unwrap(), vec![(23, 23)]);
        drawn(&mut editors, vec![key(Key::Escape, Default::default())]);
        assert!(editors.intel.peek.is_none());
        assert_eq!(drawn(&mut editors, vec![]), before);
    }

    #[test]
    fn pointer_and_wheel_in_a_references_peek_select_and_open_results() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        let path = std::env::temp_dir().join(format!("halo-peek-{}.txt", std::process::id()));
        std::fs::write(&path, (0..80).map(|n| format!("reference {n}\n")).collect::<String>()).unwrap();
        editors.open(&path);
        editors.finish_loads();
        frame(&ctx, &mut editors, vec![]);
        let places = (0..80).map(|n| lsp::Location { path: path.clone(), start: (n, 0), end: (n, 1), label: String::new() }).collect();
        let over_list = pos2(650.0, 140.0);
        frame(&ctx, &mut editors, vec![Event::PointerMoved(over_list)]);
        editors.intel.queued.push(Queued::Peek(1, 3, "References", places));
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        let peek = ctx.read_response(Id::new(("peek", 1u64))).unwrap().rect;
        let preview = ctx.read_response(Id::new(("peek_preview", 1u64))).unwrap().rect;
        let row = pos2(peek.right() - 38.0, preview.top() + 33.0);
        let wheel = || Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -64.0), phase: egui::TouchPhase::Move, modifiers: Default::default() };
        frame(&ctx, &mut editors, vec![Event::PointerMoved(preview.center()), wheel()]);
        frame(&ctx, &mut editors, vec![Event::PointerMoved(row), wheel()]);
        let button = |pressed| Event::PointerButton { pos: row, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&ctx, &mut editors, vec![button(true)]);
        frame(&ctx, &mut editors, vec![button(false)]);
        assert!(editors.intel.peek.is_some());
        frame(&ctx, &mut editors, vec![button(true)]);
        frame(&ctx, &mut editors, vec![button(false)]);
        frame(&ctx, &mut editors, vec![]);
        assert!(editors.intel.peek.is_none());
        assert!(editors.with_active(|buf, tab| buf.line_of(tab.sels[0].head)).unwrap() > 0);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_peek_zone_follows_edits_above_it_and_closes_when_its_line_is_deleted() {
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![Event::Paste("zero\none\ntwo\nthree\n".into())]);
        let place = lsp::Location { path: "x.rs".into(), start: (0, 0), end: (0, 1), label: String::new() };
        editors.intel.queued.push(Queued::Peek(1, 5, "References", vec![place]));
        frame(&ctx, &mut editors, vec![]);
        frame(&ctx, &mut editors, vec![]);
        let zone_after = |e: &mut Editors| e.with_active(|_, tab| tab.rows.1.windows(2).position(|w| w[1] - w[0] > 1)).flatten();
        assert_eq!(zone_after(&mut editors), Some(1));

        editors.with_active(|buf, tab| buf.apply(&mut tab.sels, vec![(0, 0, "new\n".into())], Kind::Other, After::Map));
        frame(&ctx, &mut editors, vec![]);
        assert_eq!((zone_after(&mut editors), editors.intel.peek.as_ref().map(|p| p.pos)), (Some(2), Some(9)));
        editors.with_active(|buf, tab| buf.apply(&mut tab.sels, vec![(13, 13, "x".into())], Kind::Other, After::Map));
        frame(&ctx, &mut editors, vec![]);
        assert_eq!(zone_after(&mut editors), Some(2));

        editors.with_active(|buf, tab| buf.apply(&mut tab.sels, vec![(9, 13, String::new())], Kind::Other, After::Map));
        frame(&ctx, &mut editors, vec![]);
        assert!(editors.intel.peek.is_none());
        assert_eq!(zone_after(&mut editors), None);
    }
}
