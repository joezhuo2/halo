use super::diff::{self, Hunk};
use super::diff_view::line_text;
use super::highlight::Highlighter;
use super::{Editors, Encoding, MAX_COLS, job, load::Content, prefs, typography};
use crate::command::Command;
use crate::history::{self, Temp};
use crate::settings::Settings;
use crate::theme::Theme;
use crate::timeline::{self, Item};
use crate::ui::{self, icons};
use eframe::egui::text::TextFormat;
use eframe::egui::{self, Align, Align2, CornerRadius, EventFilter, FontId, Id, Key, Layout, Modifiers, Rect, ScrollArea, Sense, Stroke, Ui, UiBuilder, pos2, vec2};
use ropey::Rope;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

const FIRST: usize = 50;
const LIMIT: usize = 1000;
const MAX_TEXT: usize = 5 * 1024 * 1024;
const CACHED_BYTES: usize = 48 * 1024 * 1024;
const CACHED_PAGES: usize = 64;
const TEXTS: usize = 8;
const BAR: f32 = 68.0;

type PageKey = (String, String);
type Listed = (Vec<Item>, bool);
type Want = (Arc<Vec<Item>>, Vec<usize>);
type Text = Result<(Arc<str>, Kept), String>;
type Aligning = (PageKey, Arc<Page>, Receiver<Vec<Hunk>>);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    old: Option<usize>,
    new: Option<usize>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Kept {
    #[default]
    Whole,
    Latin,
    Damaged,
}

#[derive(Default)]
struct Page {
    text: Arc<str>,
    old: Rope,
    new: Rope,
    kept: Kept,
    hunks: Vec<Hunk>,
    rows: Vec<Row>,
    changes: Vec<usize>,
    added: usize,
    removed: usize,
    cols: usize,
    secret: [Vec<bool>; 2],
    note: Option<String>,
}

fn id_of(item: &Item) -> String {
    match item {
        Item::Commit(entry) => entry.hash.clone(),
        Item::Saved(_, path) => path.to_string_lossy().into_owned(),
    }
}

fn key_of(items: &[Item], at: usize) -> PageKey {
    (id_of(&items[at]), at.checked_sub(1).map(|p| id_of(&items[p])).unwrap_or_default())
}

fn decode(bytes: &[u8]) -> (String, Kept) {
    let encoding = Encoding::detect(bytes);
    match encoding.decode(bytes) {
        (text, false) => (text, Kept::Whole),
        (_, true) if encoding == Encoding::Utf8 && bytes.utf8_chunks().all(|chunk| chunk.valid().is_ascii()) => (Encoding::Latin1.decode(bytes).0, Kept::Latin),
        (text, true) => (text, Kept::Damaged),
    }
}

fn read(dir: &Path, item: &Item) -> Text {
    let (text, kept) = match item {
        Item::Saved(_, path) => (history::snapshot_text(path)?, Kept::Whole),
        Item::Commit(entry) => {
            let bytes = match crate::git::read_bytes(dir, &["cat-file", "blob", &format!("{}:{}", entry.hash, entry.name)]) {
                Ok(bytes) => bytes,
                Err(error) => match crate::git::read(dir, &["ls-tree", "--full-tree", &entry.hash, "--", &format!(":(top,literal){}", entry.name)]) {
                    Ok(found) if found.trim().is_empty() => vec![],
                    _ => return Err(error),
                },
            };
            decode(&bytes)
        }
    };
    if text.len() > MAX_TEXT {
        return Err("This version is too large to show.".into());
    }
    if text.as_bytes().iter().take(8000).any(|b| *b == 0) {
        return Err("This version is a binary file.".into());
    }
    Ok((text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n").into(), kept))
}

fn rows(hunks: &[Hunk], lines: usize) -> (Vec<Row>, Vec<usize>) {
    let (mut out, mut changes) = (Vec::with_capacity(lines), vec![]);
    let (mut old, mut new) = (0, 0);
    for hunk in hunks {
        while new < hunk.right.start {
            out.push(Row { old: Some(old), new: Some(new) });
            (old, new) = (old + 1, new + 1);
        }
        changes.push(out.len());
        out.extend(hunk.left.clone().map(|line| Row { old: Some(line), new: None }));
        out.extend(hunk.right.clone().map(|line| Row { old: None, new: Some(line) }));
        (old, new) = (hunk.left.end, hunk.right.end);
    }
    out.extend((new..lines).map(|line| Row { old: Some(old + line - new), new: Some(line) }));
    (out, changes)
}

fn build(kind: Option<crate::secrets::Kind>, before: Option<Text>, after: Text) -> Page {
    let (after, kept) = match after {
        Ok(after) => after,
        Err(note) => return Page { note: Some(note), ..Page::default() },
    };
    let before = before.and_then(Result::ok).map_or_else(|| after.clone(), |(before, _)| before);
    let hunks = diff::lines(&before, &after);
    let (rows, changes) = rows(&hunks, diff::split(&after).len());
    let width = |line: &str| line.chars().take(MAX_COLS).map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>();
    Page {
        cols: before.lines().chain(after.lines()).map(width).max().unwrap_or(0),
        old: Rope::from_str(&before),
        new: Rope::from_str(&after),
        added: hunks.iter().map(|h| h.right.len()).sum(),
        removed: hunks.iter().map(|h| h.left.len()).sum(),
        secret: [&before, &after].map(|text| crate::secrets::line_states(kind, text.lines())),
        note: rows.is_empty().then(|| "The file is empty in this version.".to_owned()),
        text: after,
        kept,
        hunks,
        rows,
        changes,
    }
}

fn mapped(hunks: &[Hunk], line: usize) -> usize {
    let at = hunks.partition_point(|h| h.left.end <= line);
    match hunks.get(at).filter(|h| h.left.contains(&line)) {
        Some(h) => h.right.start + (line - h.left.start).min(h.right.len()),
        None => at.checked_sub(1).map_or(line, |i| line - hunks[i].left.end + hunks[i].right.end),
    }
}

fn steady(from: &Page, to: &Page, hunks: &[Hunk], scroll: f32, row_h: f32) -> f32 {
    let top = (scroll / row_h) as usize;
    if scroll <= 0.0 {
        return 0.0;
    }
    let Some((row, line)) = from.rows.iter().enumerate().skip(top).find_map(|(i, r)| Some((i, r.new?))) else { return scroll };
    let line = mapped(hunks, line);
    let at = to.rows.iter().position(|r| r.new.is_some_and(|new| new >= line)).unwrap_or(to.rows.len());
    (scroll + (at as f32 - row as f32) * row_h).max(0.0)
}

fn work(file: PathBuf, rx: Receiver<Want>, tx: Sender<(PageKey, Page)>, ctx: egui::Context) {
    let dir = file.parent().unwrap_or(Path::new(".")).to_path_buf();
    let kind = crate::secrets::kind(&file);
    let mut texts: VecDeque<(String, Text)> = VecDeque::new();
    let mut text = |item: &Item| {
        let id = id_of(item);
        if let Some((_, text)) = texts.iter().find(|(known, _)| *known == id) {
            return text.clone();
        }
        let text = read(&dir, item);
        texts.push_back((id, text.clone()));
        if texts.len() > TEXTS {
            texts.pop_front();
        }
        text
    };
    while let Ok(mut want) = rx.recv() {
        let mut next = 0;
        loop {
            if let Some(newer) = rx.try_iter().last() {
                (want, next) = (newer, 0);
            }
            let (items, list) = &want;
            let Some(&at) = list.get(next) else { break };
            next += 1;
            let before = at.checked_sub(1).map(|p| text(&items[p]));
            if tx.send((key_of(items, at), build(kind, before, text(&items[at])))).is_err() {
                return;
            }
            if next == 1 {
                ctx.request_repaint();
            }
        }
    }
}

fn title(file: &Path) -> String {
    let shown = crate::workspace::current().relative(file).unwrap_or_else(|| file.to_string_lossy().replace('\\', "/"));
    match shown.rsplit_once('/') {
        Some((folder, name)) => format!("{name} (History, {folder})"),
        None => format!("{shown} (History)"),
    }
}

fn list(file: PathBuf, ctx: &egui::Context, counts: &'static [usize]) -> Receiver<Listed> {
    let ((tx, rx), ctx) = (channel(), ctx.clone());
    std::thread::spawn(move || {
        for &count in counts {
            let (items, more, error) = timeline::steps(&file, count);
            if let Some(error) = error {
                ui::notify_warning(format!("The file history shows only versions saved in Halo: {}", error.lines().next().unwrap_or_default()));
            }
            let sent = tx.send((items, more));
            ctx.request_repaint();
            if sent.is_err() || !more {
                return;
            }
        }
    });
    rx
}

pub struct HistoryView {
    file: PathBuf,
    listing: Option<Receiver<Listed>>,
    loaded: bool,
    stale: bool,
    items: Arc<Vec<Item>>,
    more: bool,
    at: usize,
    back: bool,
    want: Sender<Want>,
    rx: Receiver<(PageKey, Page)>,
    asked: Option<PageKey>,
    pages: HashMap<PageKey, Arc<Page>>,
    shown: Option<(PageKey, Arc<Page>)>,
    aligning: Option<Aligning>,
    colors: [Highlighter; 2],
    scroll: f32,
    jump: Option<f32>,
    focus: bool,
    temps: Vec<Temp>,
}

impl HistoryView {
    pub fn open(file: &Path, ctx: &egui::Context) -> Self {
        let ((want, wanted), (tx, rx)) = (channel(), channel());
        let (path, repaint) = (file.to_path_buf(), ctx.clone());
        std::thread::spawn(move || work(path, wanted, tx, repaint));
        let colors = [Highlighter::new(Some(file), &Rope::new()), Highlighter::new(Some(file), &Rope::new())];
        Self {
            file: file.to_path_buf(),
            listing: Some(list(file.to_path_buf(), ctx, &[FIRST, LIMIT])),
            loaded: false,
            stale: false,
            items: Arc::default(),
            more: false,
            at: 0,
            back: true,
            want,
            rx,
            asked: None,
            pages: HashMap::new(),
            shown: None,
            aligning: None,
            colors,
            scroll: 0.0,
            jump: None,
            focus: false,
            temps: vec![],
        }
    }

    pub fn reload(&mut self) {
        self.stale = true;
    }

    fn listed(&mut self, (items, more): Listed) {
        let places: HashMap<String, usize> = items.iter().enumerate().map(|(i, item)| (id_of(item), i)).collect();
        let kept = self.items.iter().skip(self.at).find_map(|item| places.get(&id_of(item)).copied());
        self.at = kept.unwrap_or(items.len().saturating_sub(1));
        (self.items, self.more, self.loaded, self.asked) = (Arc::new(items), more, true, None);
    }

    fn go(&mut self, at: usize) {
        let at = at.min(self.items.len().saturating_sub(1));
        if at != self.at {
            (self.back, self.at) = (at < self.at, at);
        }
    }

    fn request(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let key = key_of(&self.items, self.at);
        if self.asked.as_ref() == Some(&key) {
            return;
        }
        let ahead = |n: usize| if self.back { self.at.checked_sub(n) } else { Some(self.at + n) };
        let behind = if self.back { Some(self.at + 1) } else { self.at.checked_sub(1) };
        let list: Vec<usize> = [Some(self.at), ahead(1), ahead(2), behind].into_iter().flatten()
            .filter(|&i| i < self.items.len() && !self.pages.contains_key(&key_of(&self.items, i))).collect();
        self.asked = Some(key);
        if !list.is_empty() {
            let _ = self.want.send((self.items.clone(), list));
        }
    }

    fn trim(&mut self) {
        let bytes: usize = self.pages.values().map(|p| p.old.len_bytes() + 2 * p.new.len_bytes()).sum();
        let near = match () {
            _ if bytes > CACHED_BYTES => 2,
            _ if self.pages.len() > CACHED_PAGES => CACHED_PAGES / 4,
            _ => return,
        };
        let range = self.at.saturating_sub(near)..(self.at + near + 1).min(self.items.len());
        let keep: Vec<PageKey> = range.map(|i| key_of(&self.items, i)).collect();
        self.pages.retain(|key, _| keep.contains(key));
    }

    fn swap(&mut self, row_h: f32, ctx: &egui::Context) {
        if let Some((key, page, hunks)) = self.aligning.take() {
            match hunks.try_recv() {
                Err(TryRecvError::Empty) => return self.aligning = Some((key, page, hunks)),
                done => self.show(key, page, &done.unwrap_or_default(), row_h),
            }
        }
        if self.items.is_empty() {
            return;
        }
        let key = key_of(&self.items, self.at);
        if self.shown.as_ref().is_some_and(|(shown, _)| *shown == key) {
            return;
        }
        let Some(page) = self.pages.get(&key).cloned() else { return };
        let hunks = match &self.shown {
            Some((from, old)) if old.note.is_none() && page.note.is_none() => {
                if key.1 == from.0 {
                    page.hunks.clone()
                } else if from.1 == key.0 {
                    old.hunks.iter().map(|h| Hunk { left: h.right.clone(), right: h.left.clone() }).collect()
                } else {
                    let ((tx, rx), ctx) = (channel(), ctx.clone());
                    let (old, new) = (old.text.clone(), page.text.clone());
                    std::thread::spawn(move || {
                        let _ = tx.send(diff::lines(&old, &new));
                        ctx.request_repaint();
                    });
                    self.aligning = Some((key, page, rx));
                    return;
                }
            }
            _ => vec![],
        };
        self.show(key, page, &hunks, row_h);
    }

    fn show(&mut self, key: PageKey, page: Arc<Page>, hunks: &[Hunk], row_h: f32) {
        let mut first = 0;
        if let Some((_, old)) = self.shown.as_ref().filter(|(_, old)| old.note.is_none() && page.note.is_none()) {
            first = hunks.first().map_or(old.new.len_lines(), |h| h.right.start);
            self.jump = Some(steady(old, &page, hunks, self.scroll, row_h));
        }
        self.colors[0].invalidate(0);
        self.colors[1].invalidate(first);
        self.shown = Some((key, page));
        self.trim();
    }

    fn version(&mut self, page: &Page) -> Result<PathBuf, String> {
        if let Some(Item::Saved(_, path)) = self.items.get(self.at) {
            return Ok(path.clone());
        }
        let temp = if page.kept == Kept::Latin { Temp::latin(&page.new) } else { Temp::text(&page.new) }.map_err(|e| format!("Cannot prepare this version: {e}"))?;
        let path = temp.0.clone();
        self.temps.push(temp);
        Ok(path)
    }

    fn act(&mut self, restore: bool, page: &Page, cmds: &mut Vec<Command>) {
        let path = match self.version(page) {
            Ok(path) => path,
            Err(error) => return ui::notify_error(error),
        };
        if restore {
            cmds.extend([Command::OpenPath(self.file.clone()), Command::RestoreSnapshot(self.file.clone(), path)]);
            return;
        }
        let name = crate::util::file_name(&self.file);
        let label = match &self.items[self.at] {
            Item::Commit(entry) => entry.hash.get(..8).unwrap_or(&entry.hash).to_owned(),
            Item::Saved(..) => "Saved".to_owned(),
        };
        cmds.push(Command::OpenDiff(format!("{name} ({label}) ↔ {name}"), history::diff_args(&path, &self.file)));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect, settings: &Settings, id: Id, focus: bool, cmds: &mut Vec<Command>) {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme.bg);
        self.focus |= focus;
        if std::mem::take(&mut self.stale) {
            self.listing = Some(list(self.file.clone(), ui.ctx(), if self.loaded { &[LIMIT] } else { &[FIRST, LIMIT] }));
        }
        while let Some(Ok(listed)) = self.listing.as_ref().map(Receiver::try_recv) {
            self.listed(listed);
        }
        while let Ok((key, page)) = self.rx.try_recv() {
            self.pages.insert(key, Arc::new(page));
        }
        if !self.loaded {
            return ui::spinner(ui, rect.center(), 10.0, theme.text_dim);
        }
        if self.items.is_empty() {
            let text = if crate::trust::locked(self.file.parent().unwrap_or(&self.file)) {
                "Git is off because this folder is not trusted, and Halo has no saved versions of this file."
            } else {
                "No commits or saved versions of this file yet."
            };
            ui::fit(ui, rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(ui::BODY), theme.text_dim, rect.width() - 24.0);
            return;
        }
        let font = FontId::monospace(settings.font_size);
        let (char_w, glyph_h) = ui.ctx().fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font)));
        let row_h = prefs::line_height(settings.line_height, glyph_h, settings.font_size);
        let (bar, body) = rect.split_top_bottom_at_y(rect.top() + BAR);
        let resp = ui.interact(body, id, Sense::click());
        if std::mem::take(&mut self.focus) || resp.clicked() {
            resp.request_focus();
        }
        if resp.has_focus() {
            ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
            self.keys(ui, body.height(), row_h);
        }
        self.header(ui, theme, bar, id, cmds);
        self.request();
        self.swap(row_h, ui.ctx());
        self.body(ui, theme, body, settings, (&font, char_w, row_h), id);
    }

    fn keys(&mut self, ui: &Ui, height: f32, row_h: f32) {
        let pressed = |key| ui.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, key));
        let (left, right) = (pressed(Key::ArrowLeft), pressed(Key::ArrowRight));
        let (home, end) = (pressed(Key::Home), pressed(Key::End));
        let lines = pressed(Key::ArrowDown) as f32 - pressed(Key::ArrowUp) as f32;
        let pages = pressed(Key::PageDown) as f32 - pressed(Key::PageUp) as f32;
        if left + right > 0 {
            self.go((self.at + right).saturating_sub(left));
        }
        if home > 0 {
            self.go(0);
        }
        if end > 0 {
            self.go(self.items.len() - 1);
        }
        let by = lines * row_h + pages * (height - row_h).max(row_h);
        if by != 0.0 {
            self.jump = Some((self.scroll + by).max(0.0));
        }
    }

    fn header(&mut self, ui: &mut Ui, theme: &Theme, bar: Rect, id: Id, cmds: &mut Vec<Command>) {
        ui.painter().rect_filled(bar, CornerRadius::ZERO, theme.panel);
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, theme.border));
        let last = self.items.len() - 1;
        let row = |top: f32| Rect::from_min_max(pos2(bar.left() + 12.0, bar.top() + top), pos2(bar.right() - 12.0, bar.top() + top + 28.0));
        ui.scope_builder(UiBuilder::new().max_rect(row(4.0)).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let total = format!("{}{}", self.items.len(), if self.more { "+" } else { "" });
            let count = ui.painter().layout_no_wrap(format!("{total} of {total}"), FontId::proportional(ui::NOTE), theme.text_dim).size().x;
            let mut at = self.at;
            if ui.add_enabled_ui(at > 0, |ui| ui::icon_button(ui, theme, icons::CARET_LEFT, 22.0, false, "Older Version (Left)")).inner.clicked() {
                at -= 1;
            }
            ui.spacing_mut().slider_width = (ui.available_width() - 22.0 - count - 16.0).max(40.0);
            let slider = ui.add_enabled(last > 0, egui::Slider::new(&mut at, 0..=last).show_value(false));
            if slider.changed() || slider.drag_stopped() {
                ui.memory_mut(|m| m.request_focus(id));
            }
            if ui.add_enabled_ui(at < last, |ui| ui::icon_button(ui, theme, icons::CARET_RIGHT, 22.0, false, "Newer Version (Right)")).inner.clicked() {
                at += 1;
            }
            let area = ui.max_rect();
            ui.painter().text(area.right_center(), Align2::RIGHT_CENTER, format!("{} of {total}", at + 1), FontId::proportional(ui::NOTE), theme.text_dim);
            self.go(at);
        });
        let line = row(34.0);
        let page = self.shown.as_ref().filter(|(key, _)| *key == key_of(&self.items, self.at)).map(|(_, page)| page.clone());
        let mut right = line.right();
        let usable = page.as_deref().is_some_and(|p| p.note.is_none());
        let changed = page.as_deref().is_some_and(|p| !p.changes.is_empty());
        let damaged = page.as_deref().is_some_and(|p| p.kept == Kept::Damaged);
        let buttons = [
            (icons::ARROW_COUNTER_CLOCKWISE, "Restore This Version in the Editor", usable && !damaged),
            (icons::GIT_DIFF, "Compare with the Current File", usable),
            (icons::ARROW_DOWN, "Next Change", changed),
        ];
        for (index, (icon, tip, on)) in buttons.into_iter().enumerate() {
            let spot = Rect::from_center_size(pos2(right - 11.0, line.center().y), vec2(22.0, 22.0));
            right -= 26.0;
            let hit = ui.scope_builder(UiBuilder::new().max_rect(spot), |ui| {
                let button = ui.add_enabled_ui(on, |ui| ui::icon_button(ui, theme, icon, 22.0, false, tip)).inner;
                let button = if index == 0 && damaged { button.on_disabled_hover_text("Halo cannot restore this version: some of its bytes are not valid text.") } else { button };
                button.clicked()
            }).inner;
            let Some(page) = page.as_deref().filter(|_| hit) else { continue };
            match index {
                0 | 1 => self.act(index == 0, page, cmds),
                _ => {
                    let row_h = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(1.0);
                    let top = ((self.scroll + 3.0 * row_h) / row_h).round() as usize;
                    let next = page.changes.iter().find(|row| **row > top).or(page.changes.first());
                    self.jump = next.map(|row| (*row as f32 - 3.0).max(0.0) * row_h);
                }
            }
        }
        right -= 8.0;
        let y = line.center().y;
        let note = FontId::proportional(ui::NOTE);
        match page.as_deref() {
            None => {
                ui::spinner(ui, pos2(right - 8.0, y), 6.0, theme.text_dim);
                right -= 24.0;
            }
            Some(page) if page.note.is_some() || self.at == 0 => {}
            Some(page) if page.changes.is_empty() => {
                right = ui.painter().text(pos2(right, y), Align2::RIGHT_CENTER, "Same as the step before", note.clone(), theme.text_dim).left() - 12.0;
            }
            Some(page) => {
                let removed = ui.painter().text(pos2(right, y), Align2::RIGHT_CENTER, format!("\u{2212}{}", page.removed), note.clone(), theme.deleted);
                right = ui.painter().text(pos2(removed.left() - 8.0, y), Align2::RIGHT_CENTER, format!("+{}", page.added), note.clone(), theme.added).left() - 12.0;
            }
        }
        let (icon, title, meta, tip) = match &self.items[self.at] {
            Item::Commit(entry) => {
                let tip = format!("{}\n{}, {}\n{}\n\n{}", entry.hash, entry.author, entry.date, entry.name, entry.subject);
                (icons::GIT_COMMIT, entry.subject.clone(), format!("{}, {}", entry.author, entry.ago), tip)
            }
            Item::Saved(time, _) => (icons::FLOPPY_DISK, "File Saved".to_owned(), history::age(*time), "A version saved in Halo".to_owned()),
        };
        ui.painter().text(pos2(line.left() + 11.0, y), Align2::CENTER_CENTER, icon, FontId::proportional(ui::LARGE), theme.accent);
        let left = line.left() + 30.0;
        let meta_w = ui.painter().layout_no_wrap(meta.clone(), note.clone(), theme.text_dim).size().x.min((right - left) * 0.5);
        let shown = ui::elide(ui, &title, FontId::proportional(ui::BODY), theme.text, (right - left - meta_w - 8.0).max(1.0));
        let title = Rect::from_min_size(pos2(left, y - shown.size().y / 2.0), shown.size());
        ui.painter().galley(title.min, shown, theme.text);
        ui.interact(title, id.with("step"), Sense::hover()).on_hover_text(tip);
        ui::fit(ui, pos2(title.right() + 8.0, y), Align2::LEFT_CENTER, &meta, note, theme.text_dim, right - title.right() - 8.0);
    }

    fn body(&mut self, ui: &mut Ui, theme: &Theme, body: Rect, settings: &Settings, (font, char_w, row_h): (&FontId, f32, f32), id: Id) {
        ui.data_mut(|d| d.insert_temp(id, row_h));
        let Some((_, page)) = self.shown.clone() else {
            return ui::spinner(ui, body.center(), 10.0, theme.text_dim);
        };
        if let Some(text) = page.note.as_ref().filter(|_| page.rows.is_empty()) {
            ui::fit(ui, body.center(), Align2::CENTER_CENTER, text, FontId::proportional(ui::BODY), theme.text_dim, body.width() - 24.0);
            return;
        }
        let kind = crate::secrets::kind(&self.file);
        let style = typography::FontStyle::new(settings, char_w);
        let digits = page.old.len_lines().max(page.new.len_lines()).to_string().len().max(3) as f32;
        let number_w = (digits + 1.0) * char_w;
        let gutter = 2.0 * number_w + 3.0 * char_w;
        let width = gutter + (page.cols as f32 + 2.0) * (char_w + style.spacing);
        let number_font = FontId::monospace(font.size - 1.0);
        let mut area = ScrollArea::both().id_salt(id.with("lines")).auto_shrink(false);
        if let Some(to) = self.jump.take() {
            area = area.vertical_scroll_offset(to.min((page.rows.len() as f32 * row_h - body.height()).max(0.0)));
        }
        let colors = &mut self.colors;
        let out = ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            area.show_rows(ui, row_h, page.rows.len(), |ui, range| {
                let shown = &page.rows[range.clone()];
                let lines = |pick: fn(&Row) -> Option<usize>| {
                    let mut lines = shown.iter().filter_map(pick);
                    lines.next().map_or(0..0, |first| first..lines.next_back().unwrap_or(first) + 1)
                };
                let wanted = [lines(|r| r.old.filter(|_| r.new.is_none())), lines(|r| r.new)];
                for (side, (rope, wanted)) in [&page.old, &page.new].into_iter().zip(wanted).enumerate() {
                    if !colors[side].ensure(rope, wanted, theme, Duration::from_millis(6)) {
                        ui.ctx().request_repaint();
                    }
                }
                let (area, _) = ui.allocate_exact_size(vec2(width.max(ui.available_width()), shown.len() as f32 * row_h), Sense::hover());
                let clip = ui.clip_rect();
                let painter = ui.painter();
                for (i, row) in shown.iter().enumerate() {
                    let band = Rect::from_min_size(pos2(clip.left(), area.top() + i as f32 * row_h), vec2(clip.width(), row_h));
                    let (side, line, tint, mark) = match (row.old, row.new) {
                        (_, Some(new)) if row.old.is_some() => (1, new, None, ""),
                        (_, Some(new)) => (1, new, Some(theme.added), "+"),
                        (Some(old), None) => (0, old, Some(theme.deleted), "\u{2212}"),
                        _ => continue,
                    };
                    if let Some(tint) = tint {
                        painter.rect_filled(band, CornerRadius::ZERO, ui::with_alpha(tint, 0.2));
                        ui::contrast_border(painter, theme, band, tint);
                    }
                    let y = band.center().y;
                    let dim = if tint.is_some() { theme.text } else { ui::with_alpha(theme.text_dim, 0.75) };
                    for (k, number) in [row.old, row.new].into_iter().enumerate() {
                        if let Some(number) = number {
                            painter.text(pos2(area.left() + number_w * (k + 1) as f32, y), Align2::RIGHT_CENTER, number + 1, number_font.clone(), dim);
                        }
                    }
                    painter.text(pos2(area.left() + gutter - 1.5 * char_w, y), Align2::CENTER_CENTER, mark, font.clone(), tint.unwrap_or(theme.text_dim));
                    let rope = if side == 0 { &page.old } else { &page.new };
                    let text = line_text(rope, line, kind, page.secret[side].get(line).copied().unwrap_or(false));
                    let galley = painter.layout_job(style.apply(job(&text, 0..text.len(), colors[side].get(line), font, theme.text, &[], &[], &TextFormat::default())));
                    painter.galley(pos2(area.left() + gutter, y - galley.size().y / 2.0), galley, theme.text);
                }
            })
        });
        self.scroll = out.inner.state.offset.y;
    }
}

impl Editors {
    pub fn open_file_history(&mut self, ctx: &egui::Context) {
        let Some(file) = self.active_path() else { return ui::notify_warning("Open a saved file to go through its history.") };
        let title = title(&file);
        if let Some(id) = self.text_doc(&title)
            && let Some(Content::History(view)) = self.docs.get_mut(&id).map(|doc| &mut doc.content)
        {
            view.reload();
            return self.show_doc(id, false);
        }
        self.open_text_as(&title, " ", None, false);
        if let Some(doc) = self.text_doc(&title).and_then(|id| self.docs.get_mut(&id)) {
            doc.content = Content::History(Box::new(HistoryView::open(&file, ctx)));
        }
    }

    pub fn reload_histories(&mut self) {
        for doc in self.docs.values_mut() {
            if let Content::History(view) = &mut doc.content {
                view.reload();
            }
        }
    }

    #[cfg(test)]
    pub fn history_step(&self) -> Option<(u64, usize, usize)> {
        self.docs.iter().find_map(|(id, doc)| match &doc.content {
            Content::History(view) if view.loaded => Some((*id, view.at, view.items.len())),
            _ => None,
        })
    }

    #[cfg(test)]
    pub fn has_title(&self, title: &str) -> bool {
        self.docs.values().any(|doc| doc.buf.title.ends_with(title))
    }

    pub fn finish_loading(&mut self, path: &Path) {
        if let Some(id) = self.find_doc(path) {
            self.load_now(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn page(before: &str, after: &str) -> Page {
        build(None, Some(Ok((before.into(), Kept::Whole))), Ok((after.into(), Kept::Whole)))
    }

    fn frame(ctx: &egui::Context, view: &mut HistoryView, key: Option<Key>) {
        let events = key.into_iter().flat_map(|key| [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE })).collect();
        let area = Rect::from_min_size(pos2(0.0, 0.0), vec2(700.0, 400.0));
        let input = egui::RawInput { screen_rect: Some(area), events, focused: true, ..Default::default() };
        let (theme, settings) = (Theme::dark(), Settings::default());
        ctx.run_ui(input, |ui| view.ui(ui, &theme, area, &settings, Id::new("history"), !view.loaded, &mut vec![])).textures_delta.clear();
    }

    fn settle(ctx: &egui::Context, view: &mut HistoryView, key: Option<Key>) -> String {
        frame(ctx, view, key);
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            frame(ctx, view, None);
            if !view.items.is_empty() && view.shown.as_ref().is_some_and(|(key, _)| *key == key_of(&view.items, view.at)) {
                return view.shown.as_ref().unwrap().1.text.lines().last().unwrap().to_owned();
            }
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_reload_keeps_an_old_step_of_a_long_history_and_latin_1_text_comes_back_whole() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("halo-history-long-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        crate::git::exec(&dir, &["init", "-q", "-b", "main"]).unwrap();
        let mut import = std::process::Command::new("git").args(["fast-import", "--quiet"]).current_dir(&dir).stdin(std::process::Stdio::piped()).spawn().unwrap();
        let mut stream = import.stdin.take().unwrap();
        let text = |n: usize| [b"caf\xe9 ".as_slice(), n.to_string().as_bytes(), b"\n"].concat();
        for n in 0..FIRST + 10 {
            write!(stream, "commit refs/heads/main\ncommitter t <t@example.com> {} +0000\ndata 1\nx\nM 100644 inline a.txt\ndata {}\n", 1_000_000_000 + n, text(n).len()).unwrap();
            stream.write_all(&text(n)).unwrap();
        }
        drop(stream);
        assert!(import.wait().unwrap().success());
        let file = dir.join("a.txt");
        std::fs::write(&file, text(FIRST + 9)).unwrap();

        let ctx = egui::Context::default();
        let mut view = HistoryView::open(&file, &ctx);
        let limit = Instant::now() + Duration::from_secs(20);
        while view.items.len() < FIRST + 10 {
            assert!(Instant::now() < limit);
            settle(&ctx, &mut view, None);
        }
        view.go(3);
        assert_eq!(settle(&ctx, &mut view, None), "caf\u{e9} 3");
        let before = view.items.clone();
        view.reload();
        while Arc::ptr_eq(&view.items, &before) {
            assert!(Instant::now() < limit);
            settle(&ctx, &mut view, None);
        }
        assert_eq!((view.at, view.items.len()), (3, FIRST + 10));

        let page = view.shown.clone().unwrap().1;
        let version = view.version(&page).unwrap();
        assert_eq!(std::fs::read(&version).unwrap(), text(3));
        assert_eq!(history::snapshot_text(&version).unwrap(), "caf\u{e9} 3\n");
        drop(view);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_stray_byte_does_not_turn_utf_8_into_latin_1() {
        assert_eq!(decode("caf\u{e9}".as_bytes()), ("caf\u{e9}".to_owned(), Kept::Whole));
        assert_eq!(decode(b"caf\xe9 x"), ("caf\u{e9} x".to_owned(), Kept::Latin));
        assert_eq!(decode(b"caf\xc3\xa9 \xe9 x"), ("caf\u{e9} \u{fffd} x".to_owned(), Kept::Damaged));
        assert_eq!(decode(b"\xff\xfea\0b"), ("a".to_owned(), Kept::Damaged));
    }

    #[test]
    fn files_with_the_same_name_get_their_own_tabs() {
        let [a, b] = ["a", "b"].map(|folder| title(&std::env::temp_dir().join(folder).join("mod.rs")));
        assert!(a.starts_with("mod.rs (History, ") && a.ends_with("a)") && b.ends_with("b)"), "{a} {b}");
    }

    #[test]
    fn rows_show_removed_lines_before_added_ones() {
        let page = page("a\nb\nc\n", "a\nx\ny\nc\n");
        let shown: Vec<_> = page.rows.iter().map(|r| (r.old, r.new)).collect();
        assert_eq!(shown, [(Some(0), Some(0)), (Some(1), None), (None, Some(1)), (None, Some(2)), (Some(2), Some(3))]);
        assert_eq!((page.changes.as_slice(), page.added, page.removed), (&[1][..], 2, 1));
        let first = build(None, None, Ok(("a\nb\n".into(), Kept::Whole)));
        assert!(first.changes.is_empty() && first.rows.len() == 2);
        let gone = self::page("a\nb\n", "");
        assert!(gone.rows.iter().all(|r| r.new.is_none()) && gone.rows.len() == 2);
        assert!(build(None, None, Err("binary".into())).note.is_some());
    }

    #[test]
    fn the_same_line_stays_at_the_same_height_between_steps() {
        let text = |extra: usize| (0..extra).map(|n| format!("new {n}\n")).chain((0..200).map(|n| format!("line {n}\n"))).collect::<String>();
        let (a, b) = (page(&text(0), &text(0)), page(&text(0), &text(7)));
        let forward = diff::lines(&a.text, &b.text);
        let moved = steady(&a, &b, &forward, 1005.0, 10.0);
        assert_eq!(moved, 1075.0);
        assert_eq!(steady(&b, &a, &diff::lines(&b.text, &a.text), moved, 10.0), 1005.0);
        assert_eq!(steady(&a, &b, &forward, 0.0, 10.0), 0.0);
        let cut = page(&text(0), "line 100\n");
        assert_eq!(steady(&a, &cut, &diff::lines(&a.text, &cut.text), 1000.0, 10.0), 1000.0);
    }

    #[test]
    fn steps_through_saves_and_commits_across_a_rename() {
        let dir = std::env::temp_dir().join(format!("halo-history-view-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| crate::git::exec(&dir, args).unwrap();
        for args in [["init", "-q"].as_slice(), &["config", "user.email", "t@example.com"], &["config", "user.name", "t"], &["config", "core.autocrlf", "false"]] {
            git(args);
        }
        let body = |last: &str| format!("one\ntwo\nthree\nfour\nfive\n{last}\n");
        std::fs::write(dir.join("old.txt"), body("a")).unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "first", "--date=2020-01-01T00:00:00Z"]);
        git(&["mv", "old.txt", "new.txt"]);
        std::fs::write(dir.join("new.txt"), body("b")).unwrap();
        git(&["commit", "-qam", "rename", "--date=2020-01-02T00:00:00Z"]);
        let file = dir.join("new.txt");
        let ctx = egui::Context::default();
        let mut recorder = history::Recorder::default();
        recorder.context = Some(ctx.clone());
        recorder.save(&file, body("c").into_bytes(), crate::editor::Encoding::Utf8);
        let limit = Instant::now() + Duration::from_secs(20);
        while !recorder.changed() {
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
        }

        let mut view = HistoryView::open(&file, &ctx);
        assert_eq!(settle(&ctx, &mut view, None), "c");
        assert_eq!((view.items.len(), view.at, view.more), (3, 2, false));
        assert_eq!(settle(&ctx, &mut view, Some(Key::ArrowLeft)), "b");
        assert_eq!(settle(&ctx, &mut view, Some(Key::ArrowLeft)), "a");
        assert_eq!(settle(&ctx, &mut view, Some(Key::ArrowLeft)), "a");
        assert_eq!(settle(&ctx, &mut view, Some(Key::ArrowRight)), "b");
        let page = view.shown.clone().unwrap().1;
        assert_eq!((page.added, page.removed), (1, 1));

        let mut cmds = vec![];
        view.act(true, &page, &mut cmds);
        let [Command::OpenPath(open), Command::RestoreSnapshot(target, version)] = &cmds[..] else { panic!("{cmds:?}") };
        assert_eq!((open, target), (&file, &file));
        assert_eq!(history::snapshot_text(version).unwrap(), body("b"));
        let version = version.clone();
        drop(view);
        assert!(!version.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
