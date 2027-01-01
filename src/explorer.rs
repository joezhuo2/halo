use crate::command::Command;
use crate::editor::OpenTab;
use crate::explorer_ops::{self as ops, Done, Job, Selection};
use crate::git::{FileState, Git};
use crate::settings::Settings;
use crate::theme::Theme;
use crate::ui::{self, icons};
use crate::util::{background, file_name, toggle};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Id, Key, Layout, Modifiers, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui,
    UiBuilder, pos2, text::CCursor, vec2,
};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};

mod finder;
pub mod links;
mod nesting;
mod panels;
mod view;
#[cfg(test)]
mod tests;

const ROW: f32 = 22.0;
const INDENT: f32 = 12.0;
const FOLDER_TIME: f64 = (ui::ANIM * 1.4) as f64;
const OPEN_ROWS: f32 = 8.0;
const HOVER_EXPAND: f64 = 0.7;

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    away: bool,
}

type Stamp = Option<std::time::SystemTime>;

enum Found {
    Same,
    Gone,
    Failed(String),
    Read(Stamp, Vec<Entry>),
}

struct Lister {
    roots: Vec<PathBuf>,
    exclude: Vec<String>,
    sort: String,
    seen: links::Seen,
}

impl Lister {
    fn first(&self, dir: &Path, limit: usize, compact: bool) -> Scan {
        let mut peeked = HashMap::new();
        if limit == PEEK {
            self.chain(dir, &mut peeked);
            return (vec![], peeked);
        }
        let found = self.list(dir);
        if let Found::Read(_, entries) = &found {
            let folders = || entries.iter().filter(|e| e.is_dir);
            if compact && folders().count() <= PEEKS {
                folders().for_each(|e| self.chain(&e.path, &mut peeked));
            }
        }
        (vec![(dir.to_path_buf(), found)], peeked)
    }

    fn chain(&self, dir: &Path, peeked: &mut HashMap<PathBuf, Vec<Entry>>) {
        let mut next = Some(dir.to_path_buf());
        while let Some(dir) = next {
            let entries = self.read_dir(&dir, PEEK).unwrap_or_default();
            next = match entries.as_slice() {
                [only] if only.is_dir => Some(only.path.clone()),
                _ => None,
            };
            peeked.insert(dir, entries);
        }
    }

    fn root<'a>(&'a self, dir: &'a Path) -> &'a Path {
        self.roots.iter().filter(|r| dir.starts_with(r)).max_by_key(|r| r.components().count()).map_or(dir, |r| r.as_path())
    }

    fn away(&self, dir: &Path) -> Option<PathBuf> {
        links::away(dir, self.root(dir), &self.seen)
    }

    fn list(&self, dir: &Path) -> Found {
        if let Some(target) = self.away(dir) {
            return Found::Failed(format!("\"{}\" links to another computer ({}), so it was not read. Open it as a folder of its own to see it.", file_name(dir), target.display()));
        }
        let modified = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
        match self.read_dir(dir, usize::MAX) {
            Ok(entries) => Found::Read(modified, entries),
            Err(error) => Found::Failed(format!("Could not read the folder \"{}\": {error}", file_name(dir))),
        }
    }

    fn read_dir(&self, dir: &Path, limit: usize) -> std::io::Result<Vec<Entry>> {
        if self.away(dir).is_some() {
            return Ok(vec![]);
        }
        let reader = std::fs::read_dir(dir)?;
        let root = self.root(dir);
        let mut entries: Vec<Entry> = reader
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let kind = e.file_type().ok()?;
                let path = e.path();
                let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
                if crate::glob::excluded(&self.exclude, &relative) {
                    return None;
                }
                let away = kind.is_symlink() && links::away(&path, root, &self.seen).is_some();
                let is_dir = if kind.is_symlink() { links::is_dir(&path, root, &self.seen) } else { kind.is_dir() };
                Some(Entry { path, name, is_dir, away })
            })
            .take(limit)
            .collect();
        sort_entries(&mut entries, &self.sort);
        Ok(entries)
    }

    fn look(&self, dir: &Path, known: Stamp) -> Found {
        if self.away(dir).is_some() {
            return Found::Same;
        }
        match std::fs::metadata(dir) {
            Ok(meta) if meta.is_dir() => {
                let modified = meta.modified().ok();
                match self.sort != "modified" && modified.is_some() && known == modified {
                    true => Found::Same,
                    false => self.list(dir),
                }
            }
            _ => Found::Gone,
        }
    }
}

const PEEK: usize = 2;
const PEEKS: usize = 64;

type Scan = (Vec<(PathBuf, Found)>, HashMap<PathBuf, Vec<Entry>>);

#[derive(Clone, Default)]
struct Row {
    path: PathBuf,
    name: String,
    depth: usize,
    is_dir: bool,
    editing: bool,
    chain: Vec<PathBuf>,
    hits: Vec<usize>,
    kids: Vec<PathBuf>,
}

impl Row {
    fn holds(&self, path: &Path) -> bool {
        self.path == path || self.chain.iter().any(|p| p == path)
    }
}

struct FolderAnimation {
    dir: Option<PathBuf>,
    start: f64,
    outgoing: Vec<Row>,
    spans: Vec<(Range<usize>, bool)>,
}

impl FolderAnimation {
    fn progress(&self, now: f64) -> f32 {
        let t = ((now - self.start) / FOLDER_TIME).clamp(0.0, 1.0) as f32;
        if self.outgoing.is_empty() { t } else { 1.0 - t }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum EditKind {
    NewFile,
    NewFolder,
    Rename,
}

struct Edit {
    kind: EditKind,
    target: PathBuf,
    text: String,
    focus: bool,
}

struct Filter {
    open: bool,
    text: String,
    hide: bool,
    focus: bool,
    matches: usize,
}

impl Filter {
    fn active(&self) -> bool {
        self.open && !self.text.trim().is_empty()
    }
}

enum Action {
    Toggle(PathBuf),
    Expand(PathBuf),
    Open(PathBuf),
    Select(PathBuf),
    Pick(PathBuf),
    Extend(PathBuf),
    SelectAll,
    New(EditKind, PathBuf),
    Rename(PathBuf),
    Delete(Vec<PathBuf>),
    Clip(bool),
    Paste(PathBuf),
    Drop(Vec<PathBuf>, PathBuf),
    Import(Vec<PathBuf>, PathBuf),
    Match(bool),
    CloseFilter,
    Copy(String),
    Reveal(PathBuf),
    Compare(Command),
    Refresh,
    CollapseAll,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct TreeState {
    expanded: Vec<PathBuf>,
    flipped: Vec<PathBuf>,
    cursor: Option<PathBuf>,
    collapsed: bool,
    open_editors: bool,
}

pub struct Explorer {
    root: Option<PathBuf>,
    roots: Vec<(PathBuf, String)>,
    title: Option<String>,
    children: HashMap<PathBuf, Vec<Entry>>,
    stamps: HashMap<PathBuf, std::time::SystemTime>,
    peeked: HashMap<PathBuf, Vec<Entry>>,
    scan: Option<Receiver<Scan>>,
    rescan: bool,
    pub background: bool,
    loading: HashSet<PathBuf>,
    peeking: HashSet<PathBuf>,
    wanted: Vec<(PathBuf, usize)>,
    fetches: Vec<Receiver<Scan>>,
    opened: Option<PathBuf>,
    failed: HashSet<PathBuf>,
    revealing: Option<PathBuf>,
    expanded: HashSet<PathBuf>,
    rows: Vec<Row>,
    dirty: bool,
    sel: Selection,
    pub compare: Option<PathBuf>,
    pub problems: std::collections::BTreeMap<String, u8>,
    last_active: Option<PathBuf>,
    scroll_to: Option<PathBuf>,
    edit: Option<Edit>,
    confirm_delete: Vec<PathBuf>,
    confirm_permanent: std::collections::VecDeque<Vec<PathBuf>>,
    confirm_drop: Option<(Vec<PathBuf>, PathBuf)>,
    clash: Option<Vec<Job>>,
    clipboard: Option<(Vec<PathBuf>, bool)>,
    work: Vec<Receiver<Done>>,
    drag: Option<Vec<PathBuf>>,
    hover_dir: Option<(PathBuf, f64)>,
    dropped: Option<(Vec<PathBuf>, Pos2)>,
    drop_area: Option<(egui::ViewportId, u64, Rect)>,
    filter: Filter,
    finder: finder::Finder,
    focus_tree: bool,
    open_editors: bool,
    open_focus: bool,
    open_cursor: usize,
    focus_open: bool,
    compact: bool,
    exclude: Vec<String>,
    nest: bool,
    nest_expand: bool,
    patterns: std::collections::BTreeMap<String, String>,
    flipped: HashSet<PathBuf>,
    confirm_drag: bool,
    confirm: bool,
    sort: String,
    error: Option<String>,
    focused: bool,
    collapsed: bool,
    animation: Option<FolderAnimation>,
}

fn sort_entries(entries: &mut [Entry], order: &str) {
    let modified = |e: &Entry| std::cmp::Reverse((if e.away { std::fs::symlink_metadata(&e.path) } else { std::fs::metadata(&e.path) }).and_then(|m| m.modified()).ok());
    let ext = |e: &Entry| Path::new(&e.name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
    match order {
        "mixed" => entries.sort_by_cached_key(|e| e.name.to_lowercase()),
        "filesFirst" => entries.sort_by_cached_key(|e| (e.is_dir, e.name.to_lowercase())),
        "type" => entries.sort_by_cached_key(|e| (!e.is_dir, ext(e), e.name.to_lowercase())),
        "modified" => entries.sort_by_cached_key(|e| (!e.is_dir, modified(e), e.name.to_lowercase())),
        _ => entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase())),
    }
}

fn validate(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("A name is required.".into());
    }
    let banned = if cfg!(windows) { "/\\:*?\"<>|" } else { "/" };
    if name == "." || name == ".." || name.chars().any(|c| c == '\0' || banned.contains(c)) || cfg!(windows) && name.ends_with('.') {
        return Err(format!("\"{name}\" is not a valid name."));
    }
    Ok(())
}

pub fn file_icon(name: &str, theme: &Theme) -> (&'static str, Color32) {
    let (icon, hex) = builtin_icon(name);
    let color = Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
    (icon, match hex {
        0 => theme.text_dim,
        _ if theme.dark => color,
        _ => ui::mix(color, theme.text, 0.35),
    })
}

pub fn paint_file_icon(painter: &egui::Painter, theme: &Theme, at: egui::Pos2, name: &str) {
    if !crate::icon_theme::paint(painter, at + vec2(7.5, 0.0), 15.0, name, crate::icon_theme::Kind::File, 1.0) {
        let (icon, color) = file_icon(name, theme);
        painter.text(at, Align2::LEFT_CENTER, icon, FontId::proportional(ui::LARGE), color);
    }
}

fn lowered<'a>(text: &str, buf: &'a mut [u8; 48]) -> &'a str {
    let Some(out) = buf.get_mut(..text.len()) else { return "" };
    out.copy_from_slice(text.as_bytes());
    out.make_ascii_lowercase();
    std::str::from_utf8(out).unwrap_or("")
}

fn builtin_icon(name: &str) -> (&'static str, u32) {
    const RUBY: (&str, u32) = (icons::DIAMOND, 0xe0524a);
    const MAKE: (&str, u32) = (icons::WRENCH, 0xef8f3c);
    const SHELL: (&str, u32) = (icons::TERMINAL, 0x8dc149);
    const DOCKER: (&str, u32) = (icons::CUBE, 0x4aa8f0);
    let (mut a, mut b) = ([0; 48], [0; 48]);
    let raw = name;
    let name = lowered(raw, &mut a);
    let found = match name {
        "dockerfile" | "containerfile" => DOCKER,
        "makefile" | "gnumakefile" | "ocamlmakefile" => MAKE,
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitkeep" => (icons::GIT_BRANCH, 0xe8543e),
        "cargo.toml" => (icons::PACKAGE, 0xdea584),
        "cargo.lock" => (icons::LOCK_SIMPLE, 0xdea584),
        "package.json" => (icons::PACKAGE, 0xe05d5d),
        "package-lock.json" | "yarn.lock" | "pnpm-lock.yaml" | "bun.lockb" => (icons::LOCK_SIMPLE, 0xe05d5d),
        "license" | "license.md" | "license.txt" | "licence" | "copying" => (icons::CERTIFICATE, 0xcbcb41),
        "readme" | "readme.md" | "readme.txt" | "readme.rst" => (icons::INFO, 0x519aba),
        "gemfile" | "rakefile" | "vagrantfile" | "guardfile" | "brewfile" | "config.ru" => RUBY,
        ".bashrc" | ".bash_profile" | ".profile" | ".zshrc" | ".zprofile" => SHELL,
        _ if name.starts_with(".env") => (icons::KEY, 0xe0b341),
        _ => (icons::FILE, 0),
    };
    if found.1 != 0 {
        return found;
    }
    let ext = match name {
        "" => lowered(raw.rsplit_once('.').map_or("", |(_, ext)| ext), &mut b),
        _ => name.rsplit_once('.').map_or("", |(_, ext)| ext),
    };
    match ext {
        "rs" => (icons::FILE_RS, 0xdea584),
        "py" | "pyw" | "pyi" | "py3" | "pyx" | "pxd" | "pxi" | "rpy" | "cpy" | "gyp" | "gypi" => (icons::FILE_PY, 0x4b8bbe),
        "js" | "mjs" | "cjs" | "htc" => (icons::FILE_JS, 0xcbcb41),
        "jsx" => (icons::FILE_JSX, 0x61dafb),
        "ts" | "mts" | "cts" => (icons::FILE_TS, 0x519aba),
        "tsx" => (icons::FILE_TSX, 0x61dafb),
        "c" => (icons::FILE_C, 0x599eff),
        "h" => (icons::FILE_C, 0xa074c4),
        "cpp" | "cc" | "cp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "inl" | "ipp" | "ino" => (icons::FILE_CPP, 0xf34b7d),
        "cs" | "csx" => (icons::FILE_C_SHARP, 0x9b6bd6),
        "css" => (icons::FILE_CSS, 0x519aba),
        "scss" | "sass" => (icons::FILE_CSS, 0xf55385),
        "less" => (icons::FILE_CSS, 0x7d9ad6),
        "html" | "htm" | "shtml" | "xhtml" | "inc" | "tmpl" | "tpl" => (icons::FILE_HTML, 0xe37933),
        "asp" => (icons::FILE_HTML, 0x7b7bd0),
        "asa" => (icons::FILE_CODE, 0x7b7bd0),
        "yaws" => (icons::FILE_HTML, 0xd457b0),
        "adp" => (icons::FILE_HTML, 0xe4cc98),
        "rails" | "rhtml" | "erb" => (icons::FILE_HTML, 0xcc3e44),
        "erbsql" => (icons::DATABASE, 0xcc3e44),
        "rxml" | "builder" => (icons::BRACKETS_ANGLE, 0xcc3e44),
        "vue" => (icons::FILE_VUE, 0x41b883),
        "svelte" => (icons::FILE_CODE, 0xff5a1f),
        "json" | "jsonc" | "json5" => (icons::BRACKETS_CURLY, 0xcbcb41),
        "yaml" | "yml" => (icons::LIST_DASHES, 0xa074c4),
        "toml" => (icons::GEAR_SIX, 0xc0a07a),
        "properties" => (icons::GEAR, 0xd4a04a),
        "ini" | "cfg" | "conf" | "editorconfig" => (icons::GEAR_SIX, 0x8fa1b3),
        "xml" | "xsd" | "xslt" | "tld" | "dtml" | "rss" | "opml" | "plist" | "csproj" => (icons::BRACKETS_ANGLE, 0xe37933),
        "md" | "mdown" | "markdown" | "markdn" | "mdx" => (icons::MARKDOWN_LOGO, 0x519aba),
        "txt" => (icons::FILE_TXT, 0),
        "log" => (icons::FILE_TEXT, 0),
        "rst" | "rest" => (icons::FILE_TEXT, 0x6fa8dc),
        "textile" => (icons::FILE_TEXT, 0xd8c48a),
        "rd" => (icons::FILE_TEXT, 0x4a90e2),
        "go" => (icons::FILE_CODE, 0x00add8),
        "java" | "bsh" => (icons::COFFEE, 0xf0932b),
        "jsp" => (icons::COFFEE, 0xa074c4),
        "kt" | "kts" => (icons::FILE_CODE, 0xa97bff),
        "scala" | "sbt" => (icons::FILE_CODE, 0xe2504a),
        "groovy" | "gvy" | "gradle" => (icons::FILE_CODE, 0x4298b8),
        "rb" | "rake" | "gemspec" | "podspec" | "rbx" | "jbuilder" | "thor" => RUBY,
        "haml" => (icons::DIAMOND, 0xece2a9),
        "php" | "php3" | "php4" | "php5" | "php7" | "phps" | "phpt" | "phtml" => (icons::FILE_CODE, 0x8993be),
        "swift" => (icons::BIRD, 0xf05138),
        "lua" => (icons::MOON, 0x51a0cf),
        "sh" | "bash" | "zsh" | "fish" | "ksh" => SHELL,
        "bat" | "cmd" => (icons::TERMINAL, 0xc4c44a),
        "ps1" | "psm1" | "psd1" => (icons::TERMINAL, 0x5391fe),
        "sql" | "ddl" | "dml" => (icons::DATABASE, 0xf29111),
        "hs" => (icons::FUNCTION, 0xa074c4),
        "lhs" => (icons::FUNCTION, 0xcbcb41),
        "lisp" | "cl" | "clisp" | "l" | "mud" | "el" | "scm" | "ss" | "lsp" | "fasl" => (icons::BRACKETS_ROUND, 0x3fb68b),
        "clj" | "cljs" | "cljc" | "edn" => (icons::BRACKETS_ROUND, 0x91dc47),
        "erl" | "hrl" => (icons::FILE_CODE, 0xd457b0),
        "ml" | "mli" => (icons::FILE_CODE, 0xef7a08),
        "mll" => (icons::FILE_CODE, 0xe0a33a),
        "mly" => (icons::FILE_CODE, 0xc8783a),
        "d" | "di" => (icons::FILE_CODE, 0xba595e),
        "as" => (icons::FILE_CODE, 0xd65b4f),
        "applescript" | "scpt" => (icons::APPLE_LOGO, 0x9aa5b1),
        "matlab" => (icons::CHART_LINE, 0xe16737),
        "m" => (icons::FILE_CODE, 0x438eff),
        "mm" => (icons::FILE_CODE, 0x6866fb),
        "pas" | "p" | "dpr" => (icons::FILE_CODE, 0xb0ce4e),
        "pl" | "pm" | "pod" | "t" => (icons::FILE_CODE, 0x6f86c9),
        "r" | "s" | "rprofile" => (icons::CHART_BAR, 0x4a90e2),
        "re" => (icons::ASTERISK, 0xe37933),
        "tcl" => (icons::FILE_CODE, 0xe4cc98),
        "tex" | "ltx" => (icons::TEXT_T, 0x8dc149),
        "sty" | "cls" => (icons::TEXT_T, 0x6a9955),
        "bib" => (icons::BOOK, 0x8dc149),
        "diff" | "patch" => (icons::GIT_DIFF, 0xcbcb41),
        "dot" | "gv" => (icons::GRAPH, 0x6a9fb5),
        "build" => (icons::HAMMER, 0xb08a5a),
        "make" | "mak" | "mk" => MAKE,
        "dockerfile" => DOCKER,
        "csv" | "tsv" => (icons::FILE_CSV, 0x8dc149),
        "lock" => (icons::LOCK_SIMPLE, 0),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "ico" | "bmp" | "tif" | "tiff" | "avif" => (icons::FILE_IMAGE, 0xa074c4),
        "svg" => (icons::FILE_SVG, 0xffb13b),
        "zip" | "tar" | "gz" | "tgz" | "7z" | "rar" | "xz" | "bz2" | "zst" => (icons::FILE_ZIP, 0xb8a57a),
        "pdf" => (icons::FILE_PDF, 0xe05d5d),
        "ttf" | "otf" | "woff" | "woff2" | "eot" => (icons::TEXT_AA, 0xb4b8c0),
        "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac" | "opus" => (icons::FILE_AUDIO, 0xd77ee6),
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "wmv" => (icons::FILE_VIDEO, 0xf55385),
        "env" => (icons::KEY, 0xe0b341),
        _ => (icons::FILE, 0),
    }
}

pub fn state_color(theme: &Theme, state: Option<FileState>) -> Color32 {
    match state {
        Some(FileState::Added) => theme.added,
        Some(FileState::Modified) => theme.modified,
        Some(FileState::Deleted | FileState::Conflicted) => theme.deleted,
        Some(FileState::Ignored) => theme.text_dim,
        None => theme.text,
    }
}

fn strongest(own: Option<FileState>, nested: impl Iterator<Item = FileState>) -> Option<FileState> {
    nested.filter(|state| *state != FileState::Ignored).chain(own).max_by_key(|state| state.strength())
}

pub fn name_color(theme: &Theme, severity: Option<u8>, state: Option<FileState>) -> Color32 {
    match severity {
        Some(1) => theme.error,
        Some(_) => theme.warning,
        None => state_color(theme, state),
    }
}

pub fn state_badge(state: Option<FileState>) -> &'static str {
    match state {
        Some(FileState::Added) => "U",
        Some(FileState::Modified) => "M",
        Some(FileState::Deleted) => "D",
        Some(FileState::Conflicted) => "C",
        _ => "",
    }
}

fn reveal(path: &Path) {
    #[cfg(windows)]
    let shown = std::os::windows::process::CommandExt::raw_arg(&mut std::process::Command::new("explorer.exe"), format!("/select,\"{}\"", path.display())).spawn();
    #[cfg(target_os = "macos")]
    let shown = std::process::Command::new("open").arg("-R").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let shown = std::process::Command::new("xdg-open").arg(path.parent().unwrap_or(path)).spawn();
    if let Err(error) = shown {
        ui::notify_error(format!("Could not show \"{}\" in the file manager: {error}", file_name(path)));
    }
}

fn count_text(paths: &[PathBuf]) -> String {
    match paths {
        [one] => format!("\"{}\"", file_name(one)),
        many => format!("{} items", many.len()),
    }
}

impl Explorer {
    pub fn new() -> Self {
        Self {
            root: None,
            roots: vec![],
            title: None,
            children: HashMap::new(),
            stamps: HashMap::new(),
            peeked: HashMap::new(),
            scan: None,
            rescan: false,
            background: false,
            loading: HashSet::new(),
            peeking: HashSet::new(),
            wanted: vec![],
            fetches: vec![],
            opened: None,
            failed: HashSet::new(),
            revealing: None,
            expanded: HashSet::new(),
            rows: vec![],
            dirty: true,
            sel: Selection::default(),
            compare: None,
            problems: Default::default(),
            last_active: None,
            scroll_to: None,
            edit: None,
            confirm_delete: vec![],
            confirm_permanent: Default::default(),
            confirm_drop: None,
            clash: None,
            clipboard: None,
            work: vec![],
            drag: None,
            hover_dir: None,
            dropped: None,
            drop_area: None,
            filter: Filter { open: false, text: String::new(), hide: true, focus: false, matches: 0 },
            finder: Default::default(),
            focus_tree: false,
            open_editors: true,
            open_focus: false,
            open_cursor: 0,
            focus_open: false,
            compact: false,
            exclude: vec![],
            nest: false,
            nest_expand: true,
            patterns: Default::default(),
            flipped: HashSet::new(),
            confirm_drag: true,
            confirm: true,
            sort: String::new(),
            error: None,
            focused: false,
            collapsed: false,
            animation: None,
        }
    }

    pub fn set_roots(&mut self, roots: Vec<PathBuf>, names: Vec<String>, title: Option<String>) {
        if title.is_none() && self.title.is_none() || !roots.iter().any(|r| self.roots.iter().any(|(p, _)| p == r)) {
            *self = Self { background: self.background, work: std::mem::take(&mut self.work), ..Self::new() };
        }
        let kept = |path: &PathBuf| roots.iter().any(|r| path.starts_with(r));
        self.expanded.retain(kept);
        self.children.retain(|path, _| kept(path));
        self.peeked.retain(|path, _| kept(path));
        let added: Vec<PathBuf> = roots.iter().filter(|r| self.title.is_none() || !self.roots.iter().any(|(p, _)| p == *r)).cloned().collect();
        self.root = roots.first().filter(|_| title.is_none()).cloned();
        self.roots = roots.into_iter().zip(names).collect();
        if title.is_some() {
            added.iter().for_each(|r| self.expand(r));
        }
        self.title = title;
        self.finder.stale = true;
        self.dirty = true;
    }

    pub fn tree_state(&self) -> TreeState {
        let sorted = |set: &HashSet<PathBuf>| {
            let mut list: Vec<PathBuf> = set.iter().cloned().collect();
            list.sort();
            list
        };
        TreeState {
            expanded: sorted(&self.expanded),
            flipped: sorted(&self.flipped),
            cursor: self.sel.cursor.clone(),
            collapsed: self.collapsed,
            open_editors: self.open_editors,
        }
    }

    pub fn restore_tree(&mut self, state: &TreeState, active: Option<PathBuf>) {
        self.expanded.clear();
        let lister = self.lister();
        for path in &state.expanded {
            if self.root_of(path).is_some() && lister.away(path).is_none() && path.is_dir() { self.expand(path); }
        }
        self.flipped = state.flipped.iter().filter(|p| self.root_of(p).is_some()).cloned().collect();
        if let Some(path) = state.cursor.as_ref().filter(|p| self.root_of(p).is_some() && p.parent().is_none_or(|dir| lister.away(dir).is_none()) && p.symlink_metadata().is_ok()) {
            self.sel.set(path.clone());
            self.scroll_to = Some(path.clone());
        }
        self.last_active = active;
        self.collapsed = state.collapsed;
        self.open_editors = state.open_editors;
        self.dirty = true;
    }

    fn root_of(&self, path: &Path) -> Option<&PathBuf> {
        self.roots.iter().map(|(r, _)| r).filter(|r| path.starts_with(r)).max_by_key(|r| r.components().count())
    }

    fn is_root(&self, path: &Path) -> bool {
        self.title.is_some() && self.roots.iter().any(|(r, _)| r == path)
    }

    fn lister(&self) -> Lister {
        Lister { roots: self.roots.iter().map(|(r, _)| r.clone()).collect(), exclude: self.exclude.clone(), sort: self.sort.clone(), seen: Default::default() }
    }

    fn load(&mut self, dir: &Path) {
        if self.children.contains_key(dir) {
            return;
        }
        if self.background {
            return self.want(dir);
        }
        for (dir, found) in self.lister().first(dir, usize::MAX, false).0 {
            self.keep(&dir, found);
        }
    }

    fn want(&mut self, dir: &Path) {
        if self.loading.insert(dir.to_path_buf()) {
            self.wanted.push((dir.to_path_buf(), usize::MAX));
        }
    }

    fn fetch(&mut self, ctx: &egui::Context) {
        if self.wanted.is_empty() {
            return;
        }
        let mut wanted = std::mem::take(&mut self.wanted);
        wanted.sort_by_key(|(dir, limit)| (*limit == PEEK, dir.components().count()));
        let (tx, rx) = std::sync::mpsc::channel();
        let (lister, compact, ctx) = (self.lister(), self.compact, ctx.clone());
        std::thread::spawn(move || {
            for (dir, limit) in wanted {
                if tx.send(lister.first(&dir, limit, compact)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        self.fetches.push(rx);
    }

    fn poll_fetches(&mut self) {
        let mut arrived = vec![];
        self.fetches.retain(|rx| loop {
            match rx.try_recv() {
                Ok(scan) => arrived.push(scan),
                Err(error) => break error == TryRecvError::Empty,
            }
        });
        arrived.into_iter().for_each(|scan| self.arrive(scan));
    }

    fn arrive(&mut self, (found, peeked): Scan) {
        for (dir, found) in found {
            if self.loading.remove(&dir) {
                self.keep(&dir, found);
            }
        }
        peeked.keys().for_each(|dir| _ = self.peeking.remove(dir));
        self.peeked.extend(peeked);
        if let Some(path) = self.revealing.take_if(|p| p.parent().is_some_and(|dir| self.children.contains_key(dir))) {
            self.open_groups(&path);
        }
        self.dirty = true;
    }

    fn waiting(&self, path: &Path) -> bool {
        !self.loading.is_empty() && path.ancestors().skip(1).any(|dir| self.loading.contains(dir))
    }

    fn keep(&mut self, dir: &Path, found: Found) {
        match found {
            Found::Same => {}
            Found::Gone => {
                self.children.remove(dir);
                self.stamps.remove(dir);
            }
            Found::Failed(error) => {
                self.children.entry(dir.to_path_buf()).or_default();
                self.stamps.remove(dir);
                if self.failed.insert(dir.to_path_buf()) {
                    ui::notify_error(error);
                }
            }
            Found::Read(modified, entries) => {
                self.failed.remove(dir);
                match modified.filter(|m| m.elapsed().is_ok_and(|age| age.as_secs() >= 2)) {
                    Some(stamp) => self.stamps.insert(dir.to_path_buf(), stamp),
                    None => self.stamps.remove(dir),
                };
                self.children.insert(dir.to_path_buf(), entries);
            }
        }
    }

    pub fn refresh(&mut self) {
        self.finder.stale = true;
        (self.scan, self.rescan) = (None, self.background);
        if self.background {
            self.fetches.clear();
            let dirs = self.loading.iter().map(|dir| (dir.clone(), usize::MAX));
            self.wanted = dirs.chain(self.peeking.iter().map(|dir| (dir.clone(), PEEK))).collect();
            return;
        }
        self.peeked.clear();
        let lister = self.lister();
        for dir in self.children.keys().cloned().collect::<Vec<_>>() {
            let found = lister.look(&dir, self.stamps.get(&dir).copied());
            self.keep(&dir, found);
        }
        self.scanned();
    }

    fn scanned(&mut self) {
        self.finder.stale = true;
        self.flipped.retain(|p| p.parent().and_then(|dir| self.children.get(dir)).is_none_or(|entries| entries.iter().any(|e| e.path == *p)));
        self.dirty = true;
    }

    pub fn rescan(&mut self, ctx: &egui::Context) {
        if self.scan.is_some() {
            self.rescan = true;
            return;
        }
        let dirs: Vec<(PathBuf, Stamp)> = self.children.keys().map(|dir| (dir.clone(), self.stamps.get(dir).copied())).collect();
        let peeks: Vec<PathBuf> = self.peeked.keys().cloned().collect();
        if dirs.is_empty() {
            return;
        }
        let lister = self.lister();
        self.scan = Some(background(ctx, move || {
            let found = dirs.into_iter().map(|(dir, known)| (lister.look(&dir, known), dir)).map(|(found, dir)| (dir, found)).collect();
            let peeked = peeks.into_iter().map(|dir| (lister.read_dir(&dir, PEEK).unwrap_or_default(), dir)).map(|(entries, dir)| (dir, entries)).collect();
            (found, peeked)
        }));
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(result) = self.scan.as_ref().map(Receiver::try_recv) else {
            if std::mem::take(&mut self.rescan) {
                self.rescan(ctx);
            }
            return;
        };
        match result {
            Ok((found, peeked)) => {
                for (dir, found) in found {
                    if self.children.contains_key(&dir) {
                        self.keep(&dir, found);
                    }
                }
                self.peeked.extend(peeked);
                self.scanned();
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {}
        }
        self.scan = None;
        if std::mem::take(&mut self.rescan) {
            self.rescan(ctx);
        }
    }

    pub fn has_focus(&self) -> bool {
        self.focused || self.open_focus
    }

    pub fn focus_file(&mut self, path: &Path) -> bool {
        if self.collapsed || !path.is_file() {
            return false;
        }
        self.reveal_active(path);
        if self.dirty {
            self.build();
        }
        self.focus_tree = self.row_of(path).is_some() || self.waiting(path);
        self.focus_tree
    }

    pub fn reveal_file(&mut self, path: &Path) -> bool {
        self.collapsed = false;
        self.focus_file(path)
    }

    pub fn target_dir(&self) -> Option<PathBuf> {
        Some(self.dir_for_new(self.sel.cursor.as_deref())).filter(|dir| !dir.as_os_str().is_empty())
    }

    pub fn takes_drop(&self, ctx: &egui::Context, pos: Pos2) -> bool {
        self.drop_area.is_some_and(|(viewport, frame, area)| viewport == ctx.viewport_id() && frame + 1 >= ctx.cumulative_frame_nr() && area.contains(pos))
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn take_drop(&mut self) -> Option<(Vec<PathBuf>, Pos2)> {
        self.dropped.take()
    }

    pub fn open_filter(&mut self) {
        self.filter.open = true;
        self.filter.focus = true;
        self.collapsed = false;
    }

    pub fn focus_open_editors(&mut self) {
        self.open_editors = true;
        self.focus_open = true;
    }

    pub fn exec(&mut self, cmd: &Command, ctx: &egui::Context) -> bool {
        match cmd {
            Command::Cut | Command::CutFiles => self.clip(true, ctx),
            Command::Copy | Command::CopyFiles => self.clip(false, ctx),
            Command::Paste | Command::PasteFiles => self.paste(self.dir_for_new(self.sel.cursor.as_deref()), ctx),
            Command::SelectAll => self.select_all(),
            _ => return false,
        }
        true
    }

    fn expand(&mut self, dir: &Path) {
        self.load(dir);
        self.expanded.insert(dir.to_path_buf());
        self.dirty = true;
    }

    fn row_of(&self, path: &Path) -> Option<usize> {
        self.rows.iter().position(|r| r.holds(path))
    }

    fn filtering(&self) -> bool {
        self.filter.active() && self.filter.hide
    }

    fn seek(&mut self, ctx: &egui::Context) {
        let changed = if self.filtering() {
            let mut finder = std::mem::take(&mut self.finder);
            let changed = finder.tick(self.filter.text.trim(), || self.lister(), || self.children.keys().cloned().collect(), ctx);
            self.finder = finder;
            changed
        } else if self.filter.open && self.filter.hide {
            self.finder.rest()
        } else {
            self.finder.clear()
        };
        self.dirty |= changed;
    }

    fn is_open(&self, dir: &Path) -> bool {
        self.expanded.contains(dir) || (self.filtering() && (self.children.contains_key(dir) || self.finder.hits.folders.contains_key(dir)))
    }

    fn entries(&self, dir: &Path) -> Option<&Vec<Entry>> {
        self.children.get(dir).or_else(|| self.finder.hits.folders.get(dir).filter(|_| self.filtering()).map(|f| &f.entries))
    }

    fn chain_of(&self, dir: &Path) -> Vec<PathBuf> {
        let chain = self.rows.iter().find(|r| r.path == *dir).map(|r| r.chain.clone()).unwrap_or_default();
        if chain.is_empty() { vec![dir.to_path_buf()] } else { chain }
    }

    fn build(&mut self) {
        self.dirty = false;
        self.animation = None;
        let mut rows = vec![];
        if let Some(root) = self.root.clone() {
            self.load(&root);
            self.push_rows(&root, 0, &mut rows);
            self.apply_filter(&mut rows);
        } else if self.title.is_some() {
            for (root, name) in self.roots.clone() {
                rows.push(Row { path: root.clone(), name, depth: 0, is_dir: true, ..Row::default() });
                if self.is_open(&root) {
                    self.push_rows(&root, 1, &mut rows);
                }
            }
            self.apply_filter(&mut rows);
        }
        self.rows = rows;
        self.prune_selection();
        if self.edit.as_ref().is_some_and(|e| !self.rows.iter().any(|r| r.editing) && !self.waiting(&e.target)) {
            self.edit = None;
        }
    }

    fn apply_filter(&mut self, rows: &mut Vec<Row>) {
        self.filter.matches = 0;
        if !self.filter.active() {
            return;
        }
        let names: Vec<(usize, &str)> = rows.iter().map(|r| (r.depth, r.name.as_str())).collect();
        let (hits, keep) = ops::filter_rows(self.filter.text.trim(), &names);
        self.filter.matches = hits.iter().flatten().count();
        let mut keep = keep.into_iter();
        let hide = self.filter.hide;
        for (row, hit) in rows.iter_mut().zip(hits) {
            row.hits = hit.unwrap_or_default();
        }
        rows.retain(|row| keep.next().unwrap_or(true) || row.editing || !hide);
    }

    fn prune_selection(&mut self) {
        let rows = std::mem::take(&mut self.rows);
        let picked: Vec<PathBuf> = self.sel.paths.iter().chain(&self.sel.cursor).chain(&self.sel.anchor).cloned().collect();
        let names: HashSet<_> = picked.iter().map(|p| p.file_name()).collect();
        let shown: HashSet<&Path> = rows.iter().flat_map(|r| r.chain.iter().chain([&r.path])).map(PathBuf::as_path).filter(|p| names.contains(&p.file_name())).collect();
        let loading = &self.loading;
        let visible = |p: &Path| shown.contains(p) || !loading.is_empty() && p.ancestors().skip(1).any(|dir| loading.contains(dir));
        self.sel.paths.retain(|p| visible(p));
        if let Some(cursor) = self.sel.cursor.clone() && !visible(&cursor) {
            match rows.iter().rev().filter(|_| !self.filtering()).find(|r| cursor.starts_with(&r.path)).map(|r| r.path.clone()) {
                Some(path) => self.sel.set(path),
                None if self.filtering() => self.sel.cursor = self.sel.paths.last().cloned(),
                None => self.sel.clear(),
            }
        }
        if self.sel.anchor.as_deref().is_some_and(|a| !visible(a)) {
            self.sel.anchor = self.sel.cursor.clone();
        }
        self.rows = rows;
    }

    fn push_rows(&mut self, dir: &Path, depth: usize, rows: &mut Vec<Row>) {
        if let Some(edit) = &self.edit
            && edit.kind != EditKind::Rename
            && edit.target == dir
        {
            rows.push(Row { path: dir.join("\u{0}"), depth, is_dir: edit.kind == EditKind::NewFolder, editing: true, ..Row::default() });
        }
        let Some(entries) = self.entries(dir).cloned() else { return };
        let owners = self.owners(dir, &entries);
        let mut nested = vec![vec![]; entries.len()];
        for (child, parent) in owners.iter().enumerate() {
            if let Some(parent) = parent {
                nested[*parent].push(child);
            }
        }
        for i in (0..entries.len()).filter(|i| owners[*i].is_none()) {
            self.push_entry(&entries, &nested, i, depth, rows);
        }
    }

    fn owners(&self, dir: &Path, entries: &[Entry]) -> Vec<Option<usize>> {
        let mut out = vec![None; entries.len()];
        if !self.nest {
            return out;
        }
        let files: Vec<usize> = (0..entries.len()).filter(|i| !entries[*i].is_dir).collect();
        let names: Vec<&str> = files.iter().map(|i| entries[*i].name.as_str()).collect();
        let patterns: Vec<(&str, &str)> = self.patterns.iter().map(|(p, c)| (p.as_str(), c.as_str())).collect();
        for (k, parent) in nesting::nest(&names, &file_name(dir), &patterns).into_iter().enumerate() {
            out[files[k]] = parent.map(|p| files[p]);
        }
        out
    }

    fn group_open(&self, path: &Path) -> bool {
        self.nest_expand != self.flipped.contains(path)
    }

    fn opened(&self, row: &Row) -> bool {
        if row.is_dir { self.is_open(&row.path) } else { !row.kids.is_empty() && (self.filtering() || self.group_open(&row.path)) }
    }

    fn push_entry(&mut self, entries: &[Entry], nested: &[Vec<usize>], i: usize, depth: usize, rows: &mut Vec<Row>) {
        let entry = &entries[i];
        let editing = self.edit.as_ref().is_some_and(|e| e.kind == EditKind::Rename && e.target == entry.path);
        let (mut last, mut name, mut chain) = (entry.path.clone(), entry.name.clone(), vec![]);
        if self.compact && entry.is_dir {
            let found = self.filtering() && entry.path.parent().is_some_and(|dir| !self.children.contains_key(dir));
            loop {
                if self.edit.as_ref().is_some_and(|e| e.kind != EditKind::Rename && e.target == last) {
                    break;
                }
                if !self.children.contains_key(&last) && !self.peeked.contains_key(&last) && !found {
                    if self.background {
                        if self.peeking.insert(last.clone()) {
                            self.wanted.push((last.clone(), PEEK));
                        }
                        break;
                    }
                    let entries = self.lister().read_dir(&last, PEEK).unwrap_or_default();
                    self.peeked.insert(last.clone(), entries);
                }
                let only = match self.children.get(&last).or_else(|| self.peeked.get(&last)).map(Vec::as_slice) {
                    Some([only]) if only.is_dir => only.clone(),
                    None if let Some(only) = self.finder.only(&last) => only.clone(),
                    _ => break,
                };
                if self.edit.as_ref().is_some_and(|e| e.kind == EditKind::Rename && e.target == only.path) {
                    break;
                }
                if chain.is_empty() {
                    chain.push(entry.path.clone());
                }
                chain.push(only.path.clone());
                name = format!("{name}/{}", only.name);
                last = only.path;
            }
        }
        let (mut kids, mut stack) = (vec![], nested[i].clone());
        while let Some(k) = stack.pop() {
            kids.push(entries[k].path.clone());
            stack.extend(&nested[k]);
        }
        let open = !kids.is_empty() && (self.filtering() || self.group_open(&entry.path));
        rows.push(Row { path: last.clone(), name, depth, is_dir: entry.is_dir, editing, chain, kids, ..Row::default() });
        if entry.is_dir && self.is_open(&last) {
            if self.expanded.contains(&last) {
                self.load(&last);
            }
            self.push_rows(&last, depth + 1, rows);
        }
        if open {
            for &k in &nested[i] {
                self.push_entry(entries, nested, k, depth + 1, rows);
            }
        }
    }

    fn parents(&self, path: &Path) -> Vec<PathBuf> {
        let Some(root) = self.root_of(path) else { return vec![] };
        let single = self.root.is_some();
        path.ancestors().skip(1).take_while(|a| a.starts_with(root) && !(single && a == root)).map(Path::to_path_buf).collect()
    }

    fn reveal_active(&mut self, active: &Path) {
        if self.root_of(active).is_none() {
            return;
        }
        let mut dirs = self.parents(active);
        dirs.reverse();
        for dir in dirs {
            self.expand(&dir);
        }
        if let Some(dir) = active.parent() {
            self.load(dir);
            self.revealing = self.loading.contains(dir).then(|| active.to_path_buf());
            self.open_groups(active);
        }
        self.sel.set(active.to_path_buf());
        self.scroll_to = Some(active.to_path_buf());
    }

    fn open_groups(&mut self, path: &Path) {
        self.dirty = true;
        let Some((dir, entries)) = path.parent().and_then(|dir| Some((dir, self.children.get(dir)?.clone()))) else { return };
        let owners = self.owners(dir, &entries);
        let mut up = entries.iter().position(|e| e.path == path).and_then(|i| owners[i]);
        while let Some(i) = up {
            if !self.group_open(&entries[i].path) && !self.flipped.remove(&entries[i].path) {
                self.flipped.insert(entries[i].path.clone());
            }
            up = owners[i];
        }
    }

    fn start_edit(&mut self, kind: EditKind, target: PathBuf) {
        self.filter.open = false;
        self.filter.text.clear();
        for dir in self.parents(&target) {
            self.expand(&dir);
        }
        let text = match kind {
            EditKind::Rename => target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            _ => {
                if Some(&target) != self.root.as_ref() {
                    self.expand(&target);
                }
                String::new()
            }
        };
        self.collapsed = false;
        self.scroll_to = Some(if kind == EditKind::Rename { target.clone() } else { target.join("\u{0}") });
        self.edit = Some(Edit { kind, target, text, focus: true });
        self.error = None;
        self.dirty = true;
    }

    fn commit_edit(&mut self, cmds: &mut Vec<Command>) {
        let Some(mut edit) = self.edit.take() else { return };
        self.dirty = true;
        let name = edit.text.trim().to_owned();
        let result = validate(&name).and_then(|_| match edit.kind {
            EditKind::NewFile | EditKind::NewFolder => {
                let path = edit.target.join(&name);
                if path.symlink_metadata().is_ok() {
                    return Err(format!("\"{name}\" already exists here."));
                }
                if edit.kind == EditKind::NewFile {
                    std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| e.to_string())?;
                    cmds.push(Command::OpenPath(path.clone()));
                } else {
                    std::fs::create_dir(&path).map_err(|e| e.to_string())?;
                }
                cmds.push(Command::RefreshExplorer);
                self.sel.set(path);
                self.relist(&edit.target);
                Ok(())
            }
            EditKind::Rename => {
                let new = edit.target.with_file_name(&name);
                if new == edit.target {
                    return Ok(());
                }
                let same = new.to_string_lossy().to_lowercase() == edit.target.to_string_lossy().to_lowercase();
                let taken = match (same, new.parent()) {
                    (true, Some(dir)) => std::fs::read_dir(dir).is_ok_and(|mut dir| dir.any(|e| e.is_ok_and(|e| e.file_name() == *name))),
                    _ => new.symlink_metadata().is_ok(),
                };
                if taken {
                    return Err(format!("\"{name}\" already exists here."));
                }
                std::fs::rename(&edit.target, &new).map_err(|e| e.to_string())?;
                let moved: Vec<PathBuf> = self.expanded.iter().filter(|p| p.starts_with(&edit.target)).cloned().collect();
                for old in moved {
                    self.expanded.remove(&old);
                    self.children.remove(&old);
                    if let Ok(rest) = old.strip_prefix(&edit.target) {
                        self.expand(&new.join(rest));
                    }
                }
                self.sel.set(new.clone());
                new.parent().into_iter().for_each(|dir| self.relist(dir));
                cmds.push(Command::PathChanged(edit.target.clone(), Some(new)));
                Ok(())
            }
        });
        self.error = result.err();
        if self.error.is_some() {
            edit.focus = true;
            self.edit = Some(edit);
        }
    }

    fn relist(&mut self, dir: &Path) {
        self.refresh();
        if self.background {
            self.want(dir);
        }
    }

    fn toggle_folders(&mut self, dir: Option<PathBuf>, now: f64) {
        if dir.is_none() && self.expanded.is_empty() {
            return;
        }
        if self.dirty {
            self.build();
        }
        let row = dir.as_ref().and_then(|d| self.rows.iter().find(|r| r.path == *d));
        let group = row.is_some_and(|r| !r.is_dir && !r.kids.is_empty());
        if let Some(path) = dir.as_ref().filter(|_| self.filtering() && row.is_some_and(|r| self.opened(r))) {
            return self.sel.set(path.clone());
        }
        let opening = dir.as_ref().is_some_and(|d| if group { !self.group_open(d) } else { !self.expanded.contains(d) });
        let elapsed = self.animation.as_ref().filter(|a| a.dir == dir).map_or(0.0, |a| {
            let t = a.progress(now);
            f64::from(if opening { t } else { 1.0 - t }) * FOLDER_TIME
        });
        let chain = dir.as_ref().map(|d| self.chain_of(d)).unwrap_or_default();
        let outgoing = if opening { vec![] } else { std::mem::take(&mut self.rows) };
        if let Some(path) = &dir {
            self.sel.set(path.clone());
            if group {
                toggle(&mut self.flipped, path.clone());
            } else if opening {
                if self.failed.remove(path) {
                    self.children.remove(path);
                }
                chain.iter().for_each(|dir| self.expand(dir));
            } else {
                chain.iter().for_each(|dir| _ = self.expanded.remove(dir));
            }
        } else {
            self.expanded.clear();
        }
        self.build();
        self.opened = dir.clone().filter(|d| opening && self.loading.contains(d));
        self.animate(dir, opening, now - elapsed, outgoing);
    }

    fn animate(&mut self, dir: Option<PathBuf>, opening: bool, start: f64, outgoing: Vec<Row>) {
        let rows = if opening { &self.rows } else { &outgoing };
        let at = dir.as_ref().and_then(|p| rows.iter().position(|r| r.holds(p)));
        let until = at.map_or(0, |a| rows[a + 1..].iter().position(|r| r.depth <= rows[a].depth).map_or(rows.len(), |n| a + 1 + n));
        let moving: Vec<bool> = (0..rows.len()).map(|i| if dir.is_none() { rows[i].depth > 0 } else { at.is_some_and(|a| i > a && i < until) }).collect();
        let mut first = 0;
        let mut spans = Vec::new();
        for group in moving.chunk_by(|a, b| a == b) {
            let end = first + group.len();
            spans.push((first..end, group[0]));
            first = end;
        }
        if spans.iter().any(|(_, moving)| *moving) {
            self.animation = Some(FolderAnimation { dir, start, outgoing, spans });
        }
    }

    fn extend(&mut self, to: PathBuf) {
        let order: Vec<PathBuf> = self.rows.iter().map(|r| r.path.clone()).collect();
        if let Some(row) = self.sel.anchor.as_deref().and_then(|a| self.row_of(a)) {
            self.sel.anchor = Some(order[row].clone());
        }
        let to = self.row_of(&to).map_or(to, |i| order[i].clone());
        self.sel.range(&order, to);
    }

    fn select_all(&mut self) {
        let order: Vec<PathBuf> = self.rows.iter().filter(|r| !r.editing).map(|r| r.path.clone()).collect();
        self.sel.all(&order);
    }

    fn go_match(&mut self, forward: bool) {
        let hits: Vec<usize> = (0..self.rows.len()).filter(|i| !self.rows[*i].hits.is_empty()).collect();
        let (Some(first), Some(last)) = (hits.first().copied(), hits.last().copied()) else { return };
        let current = self.sel.cursor.as_deref().and_then(|c| self.row_of(c));
        let next = match (current, forward) {
            (Some(c), true) => hits.iter().copied().find(|i| *i > c).unwrap_or(first),
            (Some(c), false) => hits.iter().rev().copied().find(|i| *i < c).unwrap_or(last),
            (None, true) => first,
            (None, false) => last,
        };
        let path = self.rows[next].path.clone();
        self.sel.set(path.clone());
        self.scroll_to = Some(path);
    }

    fn clip(&mut self, cut: bool, ctx: &egui::Context) {
        let mut paths = ops::top_level(&self.sel.paths);
        paths.retain(|p| !cut || !self.is_root(p));
        if paths.is_empty() {
            return;
        }
        ctx.copy_text(paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n"));
        self.clipboard = Some((paths, cut));
    }

    fn paste(&mut self, dir: PathBuf, ctx: &egui::Context) {
        let Some((sources, cut)) = self.clipboard.clone() else { return };
        let beside = !cut && sources.contains(&dir) && !self.roots.iter().any(|(root, _)| *root == dir);
        let dir = dir.parent().filter(|_| beside).map(Path::to_path_buf).unwrap_or(dir);
        self.transfer(sources, dir, cut, ctx);
    }

    fn request_move(&mut self, sources: Vec<PathBuf>, dir: PathBuf, ctx: &egui::Context) {
        if !self.confirm_drag {
            return self.transfer(sources, dir, true, ctx);
        }
        let (jobs, errors) = ops::plan(&sources, &dir, true);
        errors.into_iter().for_each(ui::notify);
        if !jobs.is_empty() {
            self.confirm_drop = Some((sources, dir));
        }
    }

    fn transfer(&mut self, sources: Vec<PathBuf>, dir: PathBuf, cut: bool, ctx: &egui::Context) {
        let (jobs, errors) = ops::plan(&sources, &dir, cut);
        errors.into_iter().for_each(ui::notify);
        if jobs.is_empty() {
            return;
        }
        if Some(&dir) != self.root.as_ref() {
            self.expand(&dir);
        }
        if cut && jobs.iter().any(|j| j.replace) {
            self.clash = Some(jobs);
        } else {
            self.spawn(jobs, cut, ctx);
        }
    }

    fn spawn(&mut self, jobs: Vec<Job>, cut: bool, ctx: &egui::Context) {
        self.background(ctx, move || ops::run(jobs, cut));
    }

    fn background(&mut self, ctx: &egui::Context, work: impl FnOnce() -> Done + Send + 'static) {
        let rx = background(ctx, move || {
            let mut done = work();
            done.errors.drain(..).for_each(ui::notify_error);
            done
        });
        self.work.push(rx);
    }

    pub fn poll(&mut self, cmds: &mut Vec<Command>) {
        let mut finished = vec![];
        self.work.retain(|rx| match rx.try_recv() {
            Ok(done) => {
                finished.push(done);
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        for done in finished {
            if !done.remaining.is_empty() {
                self.confirm_permanent.push_back(done.remaining);
            }
            if let Some((paths, true)) = &mut self.clipboard {
                paths.retain(|p| !done.cut || !done.done.iter().any(|(from, _)| p.starts_with(from)));
                if paths.is_empty() {
                    self.clipboard = None;
                }
            }
            if !done.removed.is_empty() {
                self.sel.paths.retain(|p| !done.removed.iter().any(|r| p.starts_with(r)));
                cmds.extend(done.removed.into_iter().map(|p| Command::PathChanged(p, None)));
                continue;
            }
            if done.done.is_empty() {
                cmds.push(Command::RefreshExplorer);
                continue;
            }
            let created: Vec<PathBuf> = done.done.iter().map(|(_, to)| to.clone()).collect();
            for (from, to) in done.done {
                if done.cut {
                    cmds.push(Command::PathChanged(from, Some(to)));
                }
            }
            cmds.push(Command::RefreshExplorer);
            self.refresh();
            if self.background {
                created.iter().filter_map(|p| p.parent()).for_each(|dir| self.want(dir));
            }
            self.scroll_to = created.last().cloned();
            self.sel = Selection { anchor: created.first().cloned(), cursor: created.last().cloned(), paths: created };
        }
    }

    fn delete(&mut self, ctx: &egui::Context) {
        let paths = std::mem::take(&mut self.confirm_delete);
        self.background(ctx, move || ops::trash(paths));
    }

    fn apply(&mut self, action: Action, ui: &Ui, cmds: &mut Vec<Command>) {
        match action {
            Action::Toggle(path) => self.toggle_folders(Some(path), ui.input(|i| i.time)),
            Action::Expand(path) => self.chain_of(&path).iter().for_each(|dir| self.expand(dir)),
            Action::Open(path) => {
                self.sel.set(path.clone());
                self.last_active = Some(path.clone());
                cmds.push(Command::OpenPath(path));
            }
            Action::Select(path) => self.sel.set(path),
            Action::Pick(path) => self.sel.toggle(path),
            Action::Extend(path) => self.extend(path),
            Action::SelectAll => self.select_all(),
            Action::New(kind, dir) => self.start_edit(kind, dir),
            Action::Rename(path) if self.is_root(&path) => {}
            Action::Rename(path) => self.start_edit(EditKind::Rename, path),
            Action::Delete(paths) => self.confirm_delete = ops::top_level(&paths).into_iter().filter(|p| !self.is_root(p)).collect(),
            Action::Clip(cut) => self.clip(cut, ui.ctx()),
            Action::Paste(dir) => self.paste(dir, ui.ctx()),
            Action::Drop(paths, dir) if paths.iter().any(|p| self.is_root(p)) => {
                let index = |path: &Path| self.roots.iter().position(|(r, _)| r == path);
                if let ([from], Some(to)) = (paths.as_slice(), self.root_of(&dir).and_then(|r| index(r)))
                    && let Some(from) = index(from)
                    && from != to
                {
                    cmds.push(Command::MoveWorkspaceFolder(from, to));
                }
            }
            Action::Drop(paths, dir) if paths == [dir.as_path()] => {}
            Action::Drop(paths, dir) => self.request_move(paths, dir, ui.ctx()),
            Action::Import(files, dir) => self.transfer(files, dir, false, ui.ctx()),
            Action::Match(forward) => self.go_match(forward),
            Action::CloseFilter => {
                self.filter.open = false;
                self.filter.text.clear();
                self.focus_tree = true;
                self.dirty = true;
                if let Some(path) = self.sel.cursor.clone().filter(|path| self.row_of(path).is_some()) {
                    self.parents(&path).iter().for_each(|dir| self.expand(dir));
                    self.open_groups(&path);
                    self.scroll_to = Some(path);
                }
            }
            Action::Copy(text) => ui.ctx().copy_text(text),
            Action::Reveal(path) => reveal(&path),
            Action::Compare(cmd) => cmds.push(cmd),
            Action::Refresh => {
                self.stamps.clear();
                cmds.push(Command::RefreshExplorer);
            }
            Action::CollapseAll => self.toggle_folders(None, ui.input(|i| i.time)),
        }
    }

    fn known_dir(&self, path: &Path) -> bool {
        self.children.contains_key(path) || self.row_of(path).map_or_else(|| path.is_dir(), |i| self.rows[i].is_dir)
    }

    fn dir_for_new(&self, path: Option<&Path>) -> PathBuf {
        let root = self.root.clone().or_else(|| self.roots.first().map(|(r, _)| r.clone())).unwrap_or_default();
        match path {
            Some(p) if self.known_dir(p) => p.to_path_buf(),
            Some(p) => p.parent().map(Path::to_path_buf).unwrap_or(root),
            None => root,
        }
    }
}
