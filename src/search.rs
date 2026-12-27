use crate::command::{self, Command};
use crate::editor::Editors;
use crate::git;
use crate::lsp;
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::{self, Align2, CornerRadius, FontId, Frame, Id, Key, Modifiers, Order, Rect, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, vec2};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

const ROW: f32 = 26.0;
const SHOWN: usize = 60;

pub type Choice = (String, String, Command);

#[derive(Clone, Debug, PartialEq)]
enum Item {
    File(String, usize),
    Command(Command),
    Hit(String, usize, String),
    Symbol(usize, String),
    Workspace(lsp::Symbol),
    Line(usize, usize),
    Pick(String, String, Command),
    Prefix(&'static str, &'static str),
    Searching,
    Note(&'static str),
}

#[derive(Default)]
pub struct Search {
    open: bool,
    focus: bool,
    query: String,
    selected: usize,
    reveal: bool,
    files: Option<(Vec<PathBuf>, Vec<String>)>,
    files_rx: Option<Receiver<(Vec<PathBuf>, Vec<String>)>>,
    hits: (String, Vec<Item>),
    hits_rx: Option<(String, Receiver<Vec<Item>>)>,
    symbols: Option<Vec<(usize, String)>>,
    globals: Vec<Item>,
    asked: Option<String>,
    waiting: Vec<u64>,
    servers: bool,
    items: (String, Vec<Item>),
    stale: bool,
    cursor: crate::debug::CursorCommands,
    breakpoint_commands: crate::debug::BreakpointCommands,
    pub update_ready: bool,
    opened: u32,
    pick: Option<(String, Vec<Choice>)>,
    source: Option<(&'static str, Vec<Choice>)>,
    pub recent: Vec<String>,
    recent_rows: usize,
    caret_end: bool,
}

const SOURCES: [&str; 6] = ["edt active ", "edt ", "term ", "task ", "debug ", "view "];

const PREFIXES: [(&str, &str); 13] = [
    ("", "Go to File"),
    (">", "Show and Run Commands"),
    ("%", "Search Text in Files"),
    ("@", "Go to Symbol in Editor"),
    ("#", "Go to Symbol in Workspace"),
    (":", "Go to Line"),
    ("edt ", "Show All Opened Editors By Most Recently Used"),
    ("edt active ", "Show Editors in Active Group by Most Recently Used"),
    ("term ", "Show All Opened Terminals"),
    ("task ", "Run Task"),
    ("debug ", "Start Debugging"),
    ("view ", "Open View"),
    ("?", "Help"),
];

fn picks(query: &str, items: &[Choice]) -> Vec<Item> {
    let items = items.iter().map(|(label, detail, command)| Item::Pick(label.clone(), detail.clone(), command.clone()));
    let ranked = rank(query, items, |i| match i {
        Item::Pick(label, ..) => score(query, label),
        _ => None,
    });
    if ranked.is_empty() { vec![Item::Note("No matching items")] } else { ranked }
}

pub(crate) fn score(query: &str, text: &str) -> Option<i32> {
    if query.is_ascii() && text.is_ascii() {
        return score_in(query, text.as_bytes(), |c, q| c.eq_ignore_ascii_case(&(q as u8)), |c| c.is_ascii_alphanumeric());
    }
    let chars: Vec<char> = text.chars().collect();
    score_in(query, &chars, |c, q| c.to_lowercase().eq(q.to_lowercase()), |c| c.is_alphanumeric())
}

fn score_in<T: Copy>(query: &str, chars: &[T], same: impl Fn(T, char) -> bool, alphanumeric: impl Fn(T) -> bool) -> Option<i32> {
    let (mut at, mut total) = (0, 0);
    for q in query.chars().filter(|c| !c.is_whitespace()) {
        let found = (at..chars.len()).find(|&i| same(chars[i], q))?;
        if found == at && at > 0 {
            total += 8;
        }
        if found == 0 || !alphanumeric(chars[found - 1]) {
            total += 6;
        }
        total -= (found - at).min(4) as i32;
        at = found + 1;
    }
    Some(total - chars.len() as i32 / 8)
}

fn score_path(query: &str, path: &str) -> Option<i32> {
    let name = path.rsplit('/').next().unwrap_or(path);
    score(query, name).map(|s| s + 20).max(score(query, path))
}

fn rank<T>(query: &str, items: impl Iterator<Item = T>, text: impl Fn(&T) -> Option<i32>) -> Vec<T> {
    let mut scored: Vec<(i32, T)> = items.filter_map(|item| Some((text(&item)?, item))).collect();
    if !query.trim().is_empty() {
        scored.sort_by_key(|(score, _)| -score);
    }
    scored.into_iter().take(SHOWN).map(|(_, item)| item).collect()
}

pub(crate) fn list_files(folder: &Path) -> Vec<String> {
    if let Some(text) = git::run(folder, &["ls-files", "-co", "--exclude-standard", "-z"]) {
        return text.split_terminator('\0').map(str::to_owned).collect();
    }
    let mut out = vec![];
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let (path, name) = (entry.path(), entry.file_name().to_string_lossy().into_owned());
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_symlink() && path.is_dir() {
                continue;
            }
            if kind.is_dir() {
                if !name.starts_with('.') && name != "node_modules" && name != "target" {
                    stack.push(path);
                }
            } else if let Ok(rel) = path.strip_prefix(folder) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
        if out.len() > 50_000 {
            break;
        }
    }
    out.sort();
    out
}

fn parse_grep(text: &str) -> Vec<Item> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\0');
            let (path, number, text) = (parts.next()?, parts.next()?.parse().ok()?, parts.next()?);
            Some(Item::Hit(path.to_owned(), number, text.trim().to_owned()))
        })
        .take(SHOWN * 4)
        .collect()
}

fn scan(folder: &Path, needle: &str) -> Vec<Item> {
    let needle = needle.to_lowercase();
    let mut out = vec![];
    for path in list_files(folder) {
        let bytes = std::fs::read(folder.join(&path)).unwrap_or_default();
        if bytes.iter().take(8000).any(|b| *b == 0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let hits = text.lines().enumerate().filter(|(_, line)| line.to_lowercase().contains(&needle));
        out.extend(hits.map(|(n, line)| Item::Hit(path.clone(), n + 1, line.trim().to_owned())).take(SHOWN * 4 - out.len()));
        if out.len() >= SHOWN * 4 {
            break;
        }
    }
    out
}

fn grep(folder: &Path, needle: &str) -> Vec<Item> {
    if crate::trust::locked(folder) {
        return scan(folder, needle);
    }
    let args = ["grep", "--no-index", "--exclude-standard", "-n", "-I", "-i", "-F", "-z", "-e", needle];
    match git::exec(folder, &args) {
        Ok(text) => parse_grep(&text),
        Err(error) if error.is_empty() => vec![],
        Err(_) => read_grep(folder, needle),
    }
}

fn read_grep(folder: &Path, needle: &str) -> Vec<Item> {
    let query = crate::find::Query { text: needle.to_owned(), ..Default::default() };
    let mut out = vec![];
    crate::find::each_file(&[(folder.to_path_buf(), String::new())], &query, |path, text, hits| {
        let mut lines: Vec<usize> = hits.iter().map(|hit| hit.line).collect();
        lines.dedup();
        let mut all = text.lines().enumerate();
        for line in lines.into_iter().take(SHOWN * 4) {
            let found = all.find(|(index, _)| index + 1 == line).map_or("", |(_, text)| text.trim());
            out.push(Item::Hit(path.clone(), line, found.to_owned()));
        }
    });
    out.truncate(SHOWN * 4);
    out
}

fn list_roots(roots: &[(PathBuf, String)]) -> Vec<String> {
    roots.iter().flat_map(|(root, prefix)| list_files(root).into_iter().map(move |f| format!("{prefix}{f}"))).collect()
}

fn grep_roots(roots: &[(PathBuf, String)], needle: &str) -> Vec<Item> {
    let hits = roots.iter().flat_map(|(root, prefix)| {
        grep(root, needle).into_iter().map(move |item| match item {
            Item::Hit(path, line, text) => Item::Hit(format!("{prefix}{path}"), line, text),
            other => other,
        })
    });
    hits.take(SHOWN * 4).collect()
}

fn line_suffix(query: &str) -> (&str, usize) {
    match query.rsplit_once(':') {
        Some((head, line)) if !head.is_empty() => line.parse().map_or((query, 0), |line| (head, line)),
        _ => (query, 0),
    }
}

impl Search {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn pick(&mut self, hint: &str, items: Vec<Choice>) {
        self.open("");
        self.pick = Some((hint.to_owned(), items));
    }

    pub fn wants(&self) -> Option<&'static str> {
        let prefix = SOURCES.into_iter().find(|p| self.query.starts_with(p)).filter(|_| self.pick.is_none())?;
        (self.source.as_ref().map(|s| s.0) != Some(prefix)).then_some(prefix)
    }

    pub fn provide(&mut self, prefix: &'static str, items: Vec<Choice>) {
        self.source = Some((prefix, items));
        self.stale = true;
    }

    fn remember(&mut self, command: &Command) {
        let id = command.id();
        self.recent.retain(|r| *r != id);
        self.recent.insert(0, id);
        self.recent.truncate(50);
    }

    pub fn open(&mut self, prefix: &str) {
        self.pick = None;
        self.source = None;
        self.open = true;
        self.focus = true;
        self.query = prefix.to_owned();
        self.selected = 0;
        self.files = None;
        self.symbols = None;
        self.asked = None;
        self.waiting.clear();
        self.stale = true;
        self.opened += 1;
    }

    fn load_globals(&mut self, editors: &mut Editors, ctx: &egui::Context) {
        let Some(query) = self.query.strip_prefix('#').map(|q| q.trim().to_owned()) else { return };
        self.servers = editors.lsp.status().is_some();
        if self.asked.as_deref() != Some(query.as_str()) && self.waiting.is_empty() {
            self.waiting = editors.lsp.workspace_symbols(&query);
            self.asked = Some(query);
            self.globals.clear();
            self.stale = true;
        }
        let before = self.waiting.len();
        let mut replies = vec![];
        self.waiting.retain(|id| editors.lsp.take(*id).map(|reply| replies.push(reply)).is_none());
        for reply in replies.into_iter().flatten() {
            let found = lsp::symbols(&reply).into_iter().filter(|symbol| symbol.path.is_some());
            self.globals.extend(found.take(SHOWN * 3).map(Item::Workspace));
        }
        self.stale |= before != self.waiting.len();
        if !self.waiting.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
        }
    }

    pub fn set_breakpoint_commands(&mut self, commands: crate::debug::BreakpointCommands) {
        self.stale |= self.breakpoint_commands != commands;
        self.breakpoint_commands = commands;
    }

    fn load(&mut self, roots: &[(PathBuf, String)], editors: &mut Editors, ctx: &egui::Context) {
        let cursor = if editors.source_cursor().is_some() { editors.marks.cursor } else { Default::default() };
        self.stale |= self.cursor != cursor;
        self.cursor = cursor;
        self.load_globals(editors, ctx);
        if let Some((folder, files)) = self.files_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.files = Some((folder, files));
            self.files_rx = None;
            self.stale = true;
        }
        if let Some((query, rx)) = &self.hits_rx
            && let Ok(hits) = rx.try_recv()
        {
            self.hits = (query.clone(), hits);
            self.hits_rx = None;
            self.stale = true;
        }
        if roots.is_empty() {
            return;
        }
        let mode = self.query.chars().next();
        let paths: Vec<PathBuf> = roots.iter().map(|(r, _)| r.clone()).collect();
        let listed = self.files.as_ref().is_some_and(|(f, _)| *f == paths);
        let source = SOURCES.iter().any(|p| self.query.starts_with(p));
        if !listed && self.files_rx.is_none() && self.pick.is_none() && !source && !matches!(mode, Some('>' | '%' | '@' | '#' | ':' | '?')) {
            let (tx, rx) = channel();
            let (roots, ctx) = (roots.to_vec(), ctx.clone());
            std::thread::spawn(move || {
                let files = list_roots(&roots);
                let _ = tx.send((paths, files));
                ctx.request_repaint();
            });
            self.files_rx = Some(rx);
        }
        let needle = self.query.strip_prefix('%').map(str::trim).unwrap_or_default();
        if needle.chars().count() >= 2 && self.hits.0 != needle && self.hits_rx.is_none() {
            let (tx, rx) = channel();
            let (roots, ctx, text) = (roots.to_vec(), ctx.clone(), needle.to_owned());
            std::thread::spawn(move || {
                let _ = tx.send(grep_roots(&roots, &text));
                ctx.request_repaint();
            });
            self.hits_rx = Some((needle.to_owned(), rx));
        }
        if mode == Some('@') && self.symbols.is_none() {
            self.symbols = Some(editors.symbols());
            self.stale = true;
        }
    }

    fn compute(&self, roots: &[(PathBuf, String)]) -> Vec<Item> {
        let folder = roots.first().map(|(r, _)| r);
        let query = self.query.as_str();
        if let Some((_, items)) = &self.pick {
            return picks(query, items);
        }
        if let Some(prefix) = SOURCES.into_iter().find(|p| query.starts_with(p)) {
            return match &self.source {
                Some((from, items)) if *from == prefix => picks(&query[prefix.len()..], items),
                _ => vec![Item::Searching],
            };
        }
        let none = |items: Vec<Item>, note| if items.is_empty() { vec![Item::Note(note)] } else { items };
        if let Some(q) = query.strip_prefix('?') {
            return none(rank(q, PREFIXES.iter().map(|(p, d)| Item::Prefix(p, d)), |i| match i {
                Item::Prefix(p, d) => score(q, &format!("{p} {d}")),
                _ => None,
            }), "No matching prefixes");
        }
        if let Some(q) = query.strip_prefix('>') {
            let (mut recent, rest): (Vec<Command>, Vec<Command>) =
                command::all().into_iter().filter(|c| self.cursor.allows(c) && self.breakpoint_commands.allows(c) && (self.update_ready || *c != Command::RestartToUpdate)).partition(|c| self.recent.contains(&c.id()));
            recent.sort_by_key(|c| self.recent.iter().position(|id| *id == c.id()));
            return none(rank(q, recent.into_iter().chain(rest).map(Item::Command), |i| match i {
                Item::Command(c) => score(q, c.label()),
                _ => None,
            }), "No matching commands");
        }
        if let Some(q) = query.strip_prefix('%') {
            let q = q.trim();
            return match (folder, q.chars().count() >= 2) {
                (None, _) => vec![Item::Note("Open a folder to search text in files")],
                (_, false) => vec![Item::Note("Type at least two characters to search text in files")],
                _ if self.hits.0 != q => vec![Item::Searching],
                _ => none(self.hits.1.clone(), "No results"),
            };
        }
        if let Some(q) = query.strip_prefix('@') {
            let symbols = self.symbols.iter().flatten().map(|(line, name)| Item::Symbol(*line, name.clone()));
            return none(rank(q, symbols, |i| match i {
                Item::Symbol(_, name) => score(q, name),
                _ => None,
            }), "No symbols found in the active editor");
        }
        if query.starts_with('#') {
            return match (self.servers, self.waiting.is_empty()) {
                (false, _) => vec![Item::Note("No language server is running yet. Open a source file of the project first")],
                (_, false) if self.globals.is_empty() => vec![Item::Searching],
                _ => none(self.globals.clone(), "No symbols found"),
            };
        }
        if let Some(q) = query.strip_prefix(':') {
            let mut parts = q.split(':').map(|p| p.trim().parse::<usize>().ok());
            return match parts.next().flatten() {
                Some(line) => vec![Item::Line(line, parts.next().flatten().unwrap_or(1))],
                None => vec![Item::Note("Type a line number, optionally :column")],
            };
        }
        let (q, line) = line_suffix(query);
        match (&self.files, folder) {
            (_, None) => vec![Item::Note("Open a folder to search files. > commands, @ symbols, : line")],
            (Some((listed, files)), Some(_)) if listed.iter().eq(roots.iter().map(|(r, _)| r)) => none(
                rank(q, files.iter().map(|f| Item::File(f.clone(), line)), |i| match i {
                    Item::File(path, _) => score_path(q, path),
                    _ => None,
                }),
                "No matching files",
            ),
            _ => vec![Item::Note("Listing files...")],
        }
    }

    fn accept(&mut self, item: &Item, roots: &[(PathBuf, String)], cmds: &mut Vec<Command>) {
        let full = |rel: &str| crate::workspace::resolve(roots, rel);
        match item {
            Item::File(rel, line) => {
                cmds.extend(full(rel).map(Command::OpenPath));
                if *line > 0 {
                    cmds.push(Command::GoTo(*line, 1));
                }
            }
            Item::Hit(rel, line, _) => {
                cmds.extend(full(rel).map(Command::OpenPath));
                cmds.push(Command::GoTo(*line, 1));
            }
            Item::Command(command) => {
                self.remember(command);
                cmds.push(command.clone());
            }
            Item::Pick(_, _, command) => cmds.push(command.clone()),
            Item::Prefix(prefix, _) => {
                self.query = (*prefix).to_owned();
                self.focus = true;
                self.caret_end = true;
                return;
            }
            Item::Symbol(line, _) => cmds.push(Command::GoTo(line + 1, 1)),
            Item::Workspace(symbol) => {
                cmds.extend(symbol.path.clone().map(Command::OpenPath));
                cmds.push(Command::GoTo(symbol.line + 1, symbol.col + 1));
            }
            Item::Line(line, column) => cmds.push(Command::GoTo(*line, *column)),
            Item::Searching | Item::Note(_) => return,
        }
        self.open = false;
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect, roots: &[(PathBuf, String)], editors: &mut Editors, cmds: &mut Vec<Command>) -> bool {
        let ctx = ui.ctx().clone();
        self.load(roots, editors, &ctx);
        let typed = self.items.0 != self.query;
        if typed || std::mem::take(&mut self.stale) {
            self.items = (self.query.clone(), self.compute(roots));
            self.selected = if typed { 0 } else { self.selected.min(self.items.1.len().saturating_sub(1)) };
            let bare = self.pick.is_none() && self.query.strip_prefix('>').is_some_and(|q| q.trim().is_empty());
            self.recent_rows = if bare { self.items.1.iter().take_while(|i| matches!(i, Item::Command(c) if self.recent.contains(&c.id()))).count() } else { 0 };
            ctx.request_repaint();
        }
        let count = self.items.1.len();
        let (down, up, escape) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        if (down || up) && count > 0 {
            self.selected = (self.selected + if down { 1 } else { count - 1 }) % count;
            self.reveal = true;
        }

        ui.painter().rect(rect, CornerRadius::same(6), theme.raised, Stroke::new(1.0, theme.accent), StrokeKind::Inside);
        let hint = self.pick.as_ref().map_or("Search files (> commands, % text, @ symbols, # workspace symbols, : line, ? more)", |p| p.0.as_str());
        let edit = TextEdit::singleline(&mut self.query).hint_text(hint).frame(Frame::NONE).margin(egui::Margin::symmetric(8, 0)).vertical_align(egui::Align::Center).desired_width(f32::INFINITY);
        let resp = ui.put(rect.shrink2(vec2(6.0, 2.0)), edit);
        if std::mem::take(&mut self.focus) {
            resp.request_focus();
        }
        if std::mem::take(&mut self.caret_end)
            && let Some(mut state) = egui::text_edit::TextEditState::load(&ctx, resp.id)
        {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(self.query.chars().count()))));
            state.store(&ctx, resp.id);
        }
        let mut accepted = (resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))).then_some(self.selected);

        let t = ui::fade_in(ui, Id::new(("search_fade", self.opened)));
        let area = egui::Area::new(Id::new("search_results")).order(Order::Foreground).fixed_pos(rect.left_bottom() + vec2(0.0, 4.0)).show(&ctx, |ui| {
            ui.set_opacity(t);
            Frame::new().fill(theme.raised).stroke(Stroke::new(1.0, theme.border)).corner_radius(CornerRadius::same(6)).show(ui, |ui| {
                ui.set_width(rect.width());
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ScrollArea::vertical().max_height((ROW * 28.0).min(ctx.content_rect().bottom() - rect.bottom() - 16.0)).show(ui, |ui| {
                    for (index, item) in self.items.1.iter().enumerate() {
                        let (icon, label, detail) = match item {
                            Item::Searching => {
                                let rows = ui.scope(|ui| ui::skeleton(ui, theme, 3)).response;
                                rows.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), "Searching"));
                                continue;
                            }
                            Item::File(path, _) => {
                                let (dir, name) = path.rsplit_once('/').map_or(("", path.as_str()), |(d, n)| (d, n));
                                (icons::FILE, name.to_owned(), dir.to_owned())
                            }
                            Item::Command(c) => (icons::CARET_RIGHT, c.label().to_owned(), command::shortcut_text(&ctx, c).unwrap_or_default()),
                            Item::Hit(path, line, text) => {
                                let kind = editors.config.hide_secrets.then(|| crate::secrets::kind(Path::new(path))).flatten();
                                let shown = crate::secrets::fragment(kind, text);
                                (icons::TEXT_ALIGN_LEFT, shown.chars().take(200).collect(), format!("{path}:{line}"))
                            },
                            Item::Symbol(line, name) => (icons::CUBE, name.clone(), format!("line {}", line + 1)),
                            Item::Workspace(symbol) => {
                                let file = symbol.path.as_deref().and_then(Path::file_name).unwrap_or_default().to_string_lossy();
                                (lsp::symbol_icon(symbol.kind), symbol.name.clone(), format!("{}  {file}:{}", symbol.container, symbol.line + 1))
                            }
                            Item::Line(line, column) => (icons::ARROW_RIGHT, format!("Go to line {line}, column {column}"), String::new()),
                            Item::Note(text) => (icons::INFO, (*text).to_owned(), String::new()),
                            Item::Pick(label, detail, _) => (icons::PLAY, label.clone(), detail.clone()),
                            Item::Prefix(prefix, text) => (icons::QUESTION, if prefix.is_empty() { "…".to_owned() } else { prefix.to_string() }, (*text).to_owned()),
                        };
                        let (r, row) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                        let note = matches!(item, Item::Note(_));
                        ui::row_bg(ui, theme, r, row.id, row.hovered() && !note, index == self.selected && !note);
                        ui::list_item(ui, &row, &format!("{label} {detail}"), index == self.selected && !note, (index, self.items.1.len()));
                        let painter = ui.painter().with_clip_rect(r.shrink2(vec2(8.0, 0.0)));
                        let color = if note { theme.text_dim } else { theme.text };
                        let file = match item {
                            Item::File(path, _) | Item::Hit(path, ..) => Some(path.rsplit('/').next().unwrap_or(path)),
                            _ => None,
                        };
                        if !file.is_some_and(|name| crate::icon_theme::paint(&painter, r.left_center() + vec2(17.0, 0.0), 14.0, name, crate::icon_theme::Kind::File, 1.0)) {
                            let (icon, tint) = match item {
                                Item::File(..) => crate::explorer::file_icon(&label, theme),
                                _ => (icon, theme.text_dim),
                            };
                            painter.text(r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, icon, FontId::proportional(ui::LARGE), tint);
                        }
                        let max = r.right() - 10.0;
                        let end = ui::fit(ui, r.left_center() + vec2(32.0, 0.0), Align2::LEFT_CENTER, &label, FontId::proportional(ui::BODY), color, max - r.left() - 32.0);
                        ui::fit(ui, egui::pos2(end.right() + 10.0, r.center().y), Align2::LEFT_CENTER, &detail, FontId::proportional(ui::NOTE), theme.text_dim, max - end.right() - 10.0);
                        let group = match index {
                            0 if self.recent_rows > 0 => Some("recently used"),
                            i if i == self.recent_rows && i > 0 => Some("other commands"),
                            _ => None,
                        };
                        if let Some(group) = group {
                            painter.text(r.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, group, FontId::proportional(ui::SMALL), theme.text_dim);
                            if index > 0 {
                                painter.hline(r.x_range(), r.top() + 0.5, Stroke::new(1.0, theme.border));
                            }
                        }
                        if index == self.selected && std::mem::take(&mut self.reveal) {
                            ui.scroll_to_rect(r, None);
                        }
                        if row.clicked() {
                            accepted = Some(index);
                        }
                    }
                });
            });
        });

        if let Some(item) = accepted.and_then(|index| self.items.1.get(index).cloned()) {
            self.accept(&item, roots, cmds);
            self.focus = true;
            return false;
        }
        if resp.lost_focus() && area.response.contains_pointer() {
            self.focus = true;
        } else if resp.lost_focus() || escape {
            self.open = false;
        }
        escape
    }
}

impl crate::app::Halo {
    pub(crate) fn quick_open_source(&mut self, prefix: &str, ctx: &egui::Context) -> Vec<Choice> {
        match prefix {
            "edt " | "edt active " => self.editors.recent_tabs(prefix == "edt active "),
            "term " => {
                let open = self.bottom.terminal_list().into_iter().map(|(id, title)| (title, String::new(), Command::FocusTerminal(id)));
                open.chain([("Create New Terminal".to_owned(), String::new(), Command::NewTerminal)]).collect()
            }
            "task " => self.task_picks(),
            "debug " => self.debug_picks(ctx),
            _ => crate::workbench::ALL.iter().map(|v| (v.name().to_owned(), self.session.layout.place(*v).name().to_owned(), Command::ShowView(*v))).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_link_back_to_its_parent_is_not_followed() {
        let dir = std::env::temp_dir().join(format!("halo-search-loop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("a.txt"), "Needle one\nneedle needle\n").unwrap();
        let link = dir.join("sub").join("up");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(&link).arg(&dir).output().unwrap().status.success());
        assert_eq!(list_files(&dir), ["sub/a.txt"]);
        let hit = |line, text: &str| Item::Hit("sub/a.txt".into(), line, text.into());
        assert_eq!(read_grep(&dir, "needle"), [hit(1, "Needle one"), hit(2, "needle needle")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ranks_parses_and_picks_modes() {
        assert!(score("xyz", "src/app.rs").is_none());
        for (query, text) in [("sar", "src/App.rs"), ("S r", "src/app.rs"), ("zz", "abc"), ("_b", "a_b9c"), ("", "abc")] {
            let plain = score(query, text);
            let wide = score(query, &format!("{text}\u{e9}"));
            assert_eq!(plain.is_some(), wide.is_some());
            assert_eq!(plain.map(|s| s + text.len() as i32 / 8), wide.map(|s| s + (text.len() as i32 + 1) / 8));
        }
        assert!(score_path("app", "src/app.rs") > score_path("app", "docs/a/p/p.md"));
        assert!(score_path("edmod", "src/editor/mod.rs").is_some());
        assert_eq!(line_suffix("app.rs:42"), ("app.rs", 42));
        assert_eq!(line_suffix("app.rs"), ("app.rs", 0));
        assert_eq!(parse_grep("src/a.rs\x0012\0  let x = 1;\nbad line\n"), vec![Item::Hit("src/a.rs".into(), 12, "let x = 1;".into())]);

        let mut search = Search::default();
        search.open(">toggle ai");
        assert_eq!(search.compute(&[])[0], Item::Command(Command::ToggleAi));
        search.query = ":12:4".into();
        assert_eq!(search.compute(&[]), vec![Item::Line(12, 4)]);
        let folder = Path::new("x");
        let single = [(folder.to_path_buf(), String::new())];
        search.files = Some((vec![folder.into()], vec!["src/app.rs".into(), "README.md".into()]));
        search.query = "app:7".into();
        let found = search.compute(&single);
        assert_eq!(found, vec![Item::File("src/app.rs".into(), 7)]);
        let mut cmds = vec![];
        search.accept(&found[0], &single, &mut cmds);
        assert_eq!(cmds, vec![Command::OpenPath(folder.join("src/app.rs")), Command::GoTo(7, 1)]);
        assert!(!search.is_open());
        let two = [(PathBuf::from("x"), "api/".to_owned()), (PathBuf::from("y"), "web/".to_owned())];
        search.files = Some((vec!["x".into(), "y".into()], vec!["api/src/app.rs".into(), "web/src/app.rs".into()]));
        search.query = "webapp".into();
        let found = search.compute(&two);
        assert_eq!(found[0], Item::File("web/src/app.rs".into(), 0));
        let mut cmds = vec![];
        search.accept(&found[0], &two, &mut cmds);
        assert_eq!(cmds, vec![Command::OpenPath(PathBuf::from("y").join("src/app.rs"))]);

        let mut search = Search::default();
        search.open("edt mai");
        assert_eq!(search.wants(), Some("edt "));
        assert_eq!(search.compute(&[]), vec![Item::Searching]);
        let editors = vec![("lib.rs".to_owned(), String::new(), Command::ShowTab(0, 1)), ("main.rs".to_owned(), String::new(), Command::ShowTab(1, 0))];
        search.provide("edt ", editors);
        assert_eq!(search.wants(), None);
        assert_eq!(search.compute(&[]), vec![Item::Pick("main.rs".into(), String::new(), Command::ShowTab(1, 0))]);
        search.query = "edt active ".into();
        assert_eq!(search.wants(), Some("edt active "));
        for prefix in ["term ", "task ", "debug ", "view "] {
            search.query = format!("{prefix}x");
            assert_eq!(search.wants(), Some(prefix));
        }
        search.query = "?term".into();
        assert_eq!(search.compute(&[])[0], Item::Prefix("term ", "Show All Opened Terminals"));
        search.query = "?".into();
        let all = search.compute(&[]);
        assert_eq!(all.len(), PREFIXES.len());
        search.accept(&all[6], &[], &mut vec![]);
        assert_eq!((search.query.as_str(), search.is_open()), ("edt ", true));

        search.open(">");
        let first = |s: &Search| s.compute(&[]).into_iter().take(2).collect::<Vec<_>>();
        search.accept(&Item::Command(Command::ToggleTheme), &[], &mut vec![]);
        search.accept(&Item::Command(Command::ToggleAi), &[], &mut vec![]);
        assert_eq!(first(&search), vec![Item::Command(Command::ToggleAi), Item::Command(Command::ToggleTheme)]);
        search.query = ">toggle ai".into();
        assert_eq!(search.compute(&[])[0], Item::Command(Command::ToggleAi));
        for i in 0..60 {
            search.remember(&Command::FoldLevel(i));
        }
        assert_eq!(search.recent.len(), 50);
        let session: crate::settings::Session = serde_json::from_value(serde_json::json!({ "recent_commands": search.recent })).unwrap();
        assert_eq!(serde_json::from_value::<crate::settings::Session>(serde_json::to_value(&session).unwrap()).unwrap().recent_commands, search.recent);

        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(list_files(here).contains(&"src/search.rs".to_owned()));
        assert!(grep(here, "fn ranks_parses_and_picks_modes").iter().any(|i| matches!(i, Item::Hit(p, _, _) if p == "src/search.rs")));
    }

    #[test]
    fn text_search_works_without_git() {
        let dir = std::env::temp_dir().join(format!("halo-scan-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "one\n  Needle here\n").unwrap();
        std::fs::write(dir.join("b.bin"), b"needle\0").unwrap();
        let hits = scan(&dir, "needle");
        assert!(matches!(&hits[..], [Item::Hit(path, 2, text)] if path == "src/a.rs" && text == "Needle here"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
