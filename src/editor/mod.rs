mod ai_inline;
pub mod asm;
mod bars;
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
pub(crate) mod process_view;
pub mod profile;
mod remote_view;
mod open_tabs;
pub(crate) use decor::from_hsl;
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
mod tabs;
mod find_bar;
mod saving;
mod view;
#[cfg(test)]
mod tests;

use crate::command::{self, Command, Scope};
use crate::git::{Git, LineChange};
use crate::lsp::{self, Lsp};
use crate::settings::{Backup, Settings};
use crate::terminal_links::{Link, Target};
use crate::theme::Theme;
use crate::ui::{self, icons};
pub(crate) use buffer::Sel;
use buffer::{After, Kind, Motion, Take, hidden, is_word, merge_sels};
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
use tabs::{DropAt, TabDrag};
use find_bar::Find;
use view::{evict, grow, job, links};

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
    let settings = settings.of(buf.kind_path());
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
    guest_edits: bool,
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
    renaming: Option<(u64, String, bool, String)>,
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
    pub held: HashMap<PathBuf, Option<u64>>,
    pub python: Option<PathBuf>,
    pub python_label: Option<String>,
    pub peers: Vec<Peer>,
    share_saves: Vec<u64>,
    share_waits: Vec<(u64, u64)>,
    share_saved: Vec<(u64, Result<(), String>)>,
    quiet: bool,
}

pub fn clip_history() -> Vec<String> {
    clipboard::history()
}

fn sels_of<'a>(groups: &'a mut [Group], doc: u64, none: &'a mut Vec<Sel>) -> &'a mut Vec<Sel> {
    groups.iter_mut().flat_map(|group| &mut group.tabs).find(|tab| tab.doc == doc).map_or(none, |tab| &mut tab.sels)
}

fn peek_frame(ui: &Ui, theme: &Theme, zone: Rect, id: Id) -> (egui::Painter, Rect, Rect) {
    let rect = Rect::from_min_max(zone.min + vec2(6.0, 2.0), zone.max - vec2(8.0, 2.0));
    ui.interact(rect, id, Sense::click());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect(rect, CornerRadius::same(3), theme.panel, Stroke::new(1.0, theme.accent), StrokeKind::Inside);
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), 26.0)).shrink(1.0);
    painter.rect_filled(header, CornerRadius::ZERO, ui::mix(theme.panel, theme.accent, 0.14));
    (painter, rect, header)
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
    let ext = buf.kind_path().and_then(|p| p.extension()).map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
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

fn notice(text: String) -> Option<(String, Option<Instant>)> {
    Some((text, Some(Instant::now())))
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
            share_waits: vec![],
            share_saved: vec![],
            quiet: false,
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

    fn active_view(&self) -> Option<(&Tab, &Doc)> {
        let (g, t) = self.active_tab()?;
        let tab = &self.groups[g].tabs[t];
        Some((tab, self.docs.get(&tab.doc)?))
    }

    fn active_text(&self) -> Option<(&Tab, &Doc)> {
        self.active_view().filter(|(_, doc)| doc.content.is_text())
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
        self.docs.insert(id, Doc { buf, hl, max_cols: (0, 0), conflicts: (0, vec![]), lang: Lang::default(), folds: vec![], ranges: (None, vec![]), depths: (0, vec![]), secret_lines: None, style_cache: Default::default(), spell: Default::default(), nb: Default::default(), cells: (u64::MAX, vec![]), share: None, guest_edits: false, transient_marks: vec![], virtual_secret: None, search_sources: Default::default(), backed: 0, stale: false, blame: Default::default(), content: Content::Text, top: 0, guess: (u64::MAX, false), syntax: Default::default(), asm: None });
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

    pub fn pop_closed(&mut self, elsewhere: impl Fn(&Path) -> bool) -> Option<PathBuf> {
        while let Some(path) = self.closed.last() {
            match self.find_doc(path) {
                None if path.is_file() => return None,
                None if elsewhere(path) => return self.closed.pop(),
                _ => drop(self.closed.pop()),
            }
        }
        None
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
            && let Some(path) = self.docs.remove(&doc).inspect(|d| {
                self.marks.discard(doc, &d.buf);
                if self.config.persistent_undo { d.buf.write_undo() }
            }).and_then(|d| d.buf.path)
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
        let count = replace(&mut doc.buf, sels_of(&mut self.groups, id, &mut vec![Sel::caret(0)]));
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
        let (tab, doc) = self.active_text().filter(|(tab, _)| tab.table.is_none())?;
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
                self.share_save_all();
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
                RenameTerminal => self.renaming = Some(terminal.rename(self.groups[g].tabs[t].doc)),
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
        if let GoTo(line, column) | GoToUtf16(line, column) = cmd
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
        if let GoToUtf16(line, column) = cmd
            && self.pend_place(Place::Lsp((line.max(&1) - 1, column.max(&1) - 1)))
        {
            return true;
        }
        let Some((g, t)) = self.active_tab() else { return false };
        let doc_id = self.groups[g].tabs[t].doc;
        let mut refocus = true;
        match cmd {
            RewrapComment => self.start_rewrap(g, t, settings, ctx),
            Save if !self.docs.get(&doc_id).is_some_and(|d| d.content.is_text() || d.dirty()) => {}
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
            GoToUtf16(line, column) => {
                if self.groups[g].tabs[t].sels.first().is_some_and(|s| s.head > 0) {
                    self.remember();
                }
                let at = (line.max(&1) - 1, column.max(&1) - 1);
                self.with_active(|buf, tab| tab.sels = vec![Sel::caret(from_lsp(buf, at))]);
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
                            let (open, close) = comment_tokens(buf.kind_path());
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
                            let line = comment_tokens(buf.kind_path());
                            match block_tokens(buf.kind_path()) {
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
        let (tab, doc) = self.active_text()?;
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
        let (tab, doc) = self.active_view()?;
        if !doc.content.is_text() || tab.diff.is_some() || tab.merge.is_some() || tab.md.is_some() {
            return None;
        }
        Some((doc.buf.path.as_deref()?, doc.buf.line_of(tab.sels.first()?.head.min(doc.buf.len())) + 1))
    }

    pub fn status(&self) -> Option<EditorStatus> {
        let (tab, doc) = self.active_text()?;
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
        let Some((tab, doc)) = self.active_view() else { return };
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

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, settings: &Settings, git: &Git, cmds: &mut Vec<Command>) {
        self.focused = false;
        self.active = self.active.min(self.groups.len().saturating_sub(1));
        let ended: Vec<u64> = self.terminals.iter_mut().filter_map(|(id, t)| (!t.settle()).then_some(*id)).collect();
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
        self.docs.iter().filter(|(_, d)| d.content.is_text()).for_each(|(id, d)| self.marks.follow(*id, &d.buf));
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
        let note = format!("Line {} of {}", line + 1, crate::util::file_name(&path));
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
