use super::buffer::{After, Document, Kind as Edit, Sel};
use super::image_view;
use super::markdown::{self, MdTab, Out};
use super::notebook::{self, Book, Kind};
use super::{Doc, Editors, Tab, layout};
use crate::command::{self, Command, Scope};
use crate::kernel::{Kernel, Msg};
use crate::settings::Settings;
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, Event, EventFilter, FontId, Id, Key, Layout, Modifiers, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui,
    UiBuilder, pos2, vec2,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const GUTTER: f32 = 58.0;
const GAP: f32 = 8.0;
const BAR: f32 = 32.0;
const MAX_TEXT: usize = 200_000;
const OUT_LINES: f32 = 24.0;
const TALL: f32 = 1.0e9;

#[derive(Default)]
pub enum Slot {
    #[default]
    Auto,
    Off(Option<Box<View>>),
    On(Box<View>),
}

pub struct Env<'a> {
    python: Option<&'a Path>,
    label: Option<&'a str>,
    activate: bool,
    size: f32,
    ctx: &'a egui::Context,
}

impl<'a> Env<'a> {
    fn new(python: &'a Option<PathBuf>, label: &'a Option<String>, settings: &Settings, ctx: &'a egui::Context) -> Self {
        Self { python: python.as_deref(), label: label.as_deref(), activate: settings.python_activate_environment, size: settings.font_size, ctx }
    }
}

type Decoded = Result<image_view::Decoded, String>;
type Spans = Arc<Vec<Vec<(usize, Color32)>>>;

enum Img {
    Waiting(String),
    Loading(Receiver<Decoded>),
    Ready(egui::TextureHandle, egui::Vec2),
    Failed(String),
}

enum Shown {
    Text(Arc<LayoutJob>),
    Image(Img),
    Markdown(Box<MdTab>),
}

#[derive(Default)]
struct Cache {
    code: Option<(u64, Spans)>,
    md: Option<(u64, Box<MdTab>)>,
    outs: Vec<(u64, Shown)>,
    outs_key: Option<u64>,
    expanded: bool,
}

#[derive(Default)]
pub(super) struct Spot {
    heights: HashMap<u64, (f32, f32)>,
    scroll_to: Option<f32>,
    show: bool,
    seen: Option<Rect>,
    had_focus: bool,
    pub(super) in_cell: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    List,
    Cell(u64, Option<(usize, usize)>),
    Input,
    Find,
}

#[derive(Default)]
struct Search {
    open: bool,
    query: String,
    hits: Vec<(u64, usize, usize)>,
    key: (String, u64),
    at: usize,
}

pub struct Pass {
    focused: bool,
    pressed: bool,
    cmds: Vec<Command>,
    outs: Vec<Out>,
    changed: bool,
}

pub struct View {
    pub(super) shadow: Option<Box<super::notebook_lsp::Shadow>>,
    pub(super) marks: HashMap<u64, Vec<(usize, usize, Color32)>>,
    pub(super) caret: Option<(u64, usize, egui::Pos2)>,
    pub(super) over: Option<(u64, usize, Arc<egui::Galley>, egui::Pos2)>,
    uid: u64,
    pub book: Book,
    version: u64,
    last: String,
    bad: Option<(u64, String)>,
    dir: PathBuf,
    pub interactive: Option<PathBuf>,
    pub(super) selected: usize,
    pub(super) editing: bool,
    kernel: Option<Kernel>,
    label: Option<String>,
    queue: VecDeque<u64>,
    running: Option<u64>,
    last_ran: Option<u64>,
    cache: HashMap<u64, Cache>,
    pub(super) spot: Spot,
    spots: HashMap<usize, Spot>,
    pane: usize,
    live: bool,
    search: Search,
    input: String,
    typed: Option<u64>,
    typing: (u64, usize),
    sels: Vec<Sel>,
    keys: Option<(Key, f64)>,
    pub(super) focus: Option<Target>,
    clicked: Option<Command>,
    batch: Option<(usize, usize)>,
    pending: bool,
    unsaved: HashSet<u64>,
    flushed: f64,
    pace: f64,
    pub(super) edits: u64,
    orphan: String,
    #[cfg(test)]
    pub drawn: usize,
}

pub(super) fn changed(old: &str, new: &str) -> (usize, usize) {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut start = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    while !(new.is_char_boundary(start) && old.is_char_boundary(start)) {
        start -= 1;
    }
    let room = a.len().min(b.len()) - start;
    let mut end = a.iter().rev().zip(b.iter().rev()).take_while(|(a, b)| a == b).count().min(room);
    while !(new.is_char_boundary(b.len() - end) && old.is_char_boundary(a.len() - end)) {
        end -= 1;
    }
    (start, end)
}

fn underline(ui: &Ui, galley: &egui::Galley, origin: egui::Pos2, (a, b, color): (usize, usize, Color32)) {
    let (from, to) = (galley.pos_from_cursor(CCursor::new(a)), galley.pos_from_cursor(CCursor::new(b)));
    for row in &galley.rows {
        let rect = row.rect();
        let y = rect.center().y;
        if y < from.min.y || y > to.max.y {
            continue;
        }
        let left = if from.y_range().contains(y) { from.min.x } else { rect.left() };
        let right = if to.y_range().contains(y) { to.min.x } else { rect.right() };
        let at = origin.to_vec2();
        super::intel::squiggle(ui.painter(), left + at.x, right.max(left + 6.0) + at.x, rect.bottom() + at.y - 2.5, color);
    }
}

fn hash_of(text: &str, salt: impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (text, salt).hash(&mut hasher);
    hasher.finish()
}

fn code_job(text: &str, spans: &[Vec<(usize, Color32)>], font: &FontId, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let format = |color| TextFormat { font_id: font.clone(), color, ..Default::default() };
    for (n, line) in text.split_inclusive('\n').enumerate() {
        let mut at = 0;
        for &(len, c) in spans.get(n).map_or(&[][..], Vec::as_slice) {
            let end = (at + len).min(line.len());
            if !line.is_char_boundary(end) {
                break;
            }
            if end > at {
                job.append(&line[at..end], 0.0, format(c));
            }
            at = end;
        }
        if at < line.len() {
            job.append(&line[at..], 0.0, format(color));
        }
    }
    job
}

fn sgr(params: &str, theme: &Theme, base: Color32, fg: &mut Color32, bg: &mut Color32) {
    let codes: Vec<u32> = params.split(';').map(|p| p.parse().unwrap_or(0)).collect();
    let mut i = 0;
    while i < codes.len() {
        let code = codes[i];
        match code {
            0 => (*fg, *bg) = (base, Color32::TRANSPARENT),
            30..=37 => *fg = theme.ansi[(code - 30) as usize],
            90..=97 => *fg = theme.ansi[(code - 82) as usize],
            39 => *fg = base,
            40..=47 => *bg = theme.ansi[(code - 40) as usize],
            100..=107 => *bg = theme.ansi[(code - 92) as usize],
            49 => *bg = Color32::TRANSPARENT,
            38 | 48 => {
                let color = match codes.get(i + 1) {
                    Some(5) => {
                        i += 2;
                        codes.get(i).map(|n| crate::terminal::xterm_color(*n as u8))
                    }
                    Some(2) => {
                        i += 4;
                        codes.get(i - 2..=i).map(|c| Color32::from_rgb(c[0] as u8, c[1] as u8, c[2] as u8))
                    }
                    _ => None,
                };
                match (code, color) {
                    (38, Some(c)) => *fg = c,
                    (48, Some(c)) => *bg = c,
                    _ => {}
                }
            }
            _ => {}
        }
        i += 1;
    }
}

fn ansi_job(text: &str, theme: &Theme, font: &FontId, base: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let (mut fg, mut bg) = (base, Color32::TRANSPARENT);
    let mut rest = text;
    while !rest.is_empty() {
        let cut = rest.find('\u{1b}').unwrap_or(rest.len());
        if cut > 0 {
            job.append(&rest[..cut], 0.0, TextFormat { font_id: font.clone(), color: fg, background: bg, ..Default::default() });
        }
        let Some(body) = rest[cut..].strip_prefix('\u{1b}') else { break };
        rest = if let Some(csi) = body.strip_prefix('[') {
            let end = csi.find(|c: char| ('\u{40}'..='\u{7e}').contains(&c)).unwrap_or(csi.len());
            if csi[end..].starts_with('m') {
                sgr(&csi[..end], theme, base, &mut fg, &mut bg);
            }
            &csi[(end + 1).min(csi.len())..]
        } else if let Some(osc) = body.strip_prefix(']') {
            &osc[osc.find('\u{7}').map_or(osc.len(), |i| i + 1)..]
        } else {
            &body[body.chars().next().map_or(0, char::len_utf8)..]
        };
    }
    job
}

fn capped(mut text: String) -> String {
    if text.len() > MAX_TEXT {
        let mut cut = MAX_TEXT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n... (output truncated here; the full text stays in the file)");
    }
    text
}

fn tail(text: &str, max: usize) -> &str {
    let mut cut = text.len().saturating_sub(max);
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    &text[cut..]
}

fn shown(output: &serde_json::Value, theme: &Theme, font: &FontId) -> Shown {
    let text = |t: String, color| Shown::Text(Arc::new(ansi_job(&capped(notebook::on_screen(t)), theme, font, color)));
    let data = &output["data"];
    match output["output_type"].as_str() {
        Some("stream") => text(notebook::joined(&output["text"]), if output["name"] == "stderr" { theme.warning } else { theme.text }),
        Some("error") => {
            let lines: Vec<&str> = output["traceback"].as_array().map(|a| a.iter().filter_map(|l| l.as_str()).collect()).unwrap_or_default();
            let body = match lines.is_empty() {
                true => format!("{}: {}", output["ename"].as_str().unwrap_or("Error"), output["evalue"].as_str().unwrap_or_default()),
                false => lines.join("\n"),
            };
            text(body, theme.error)
        }
        Some("execute_result" | "display_data") if is_picture(output) => {
            let image = if data["image/png"].is_null() { &data["image/jpeg"] } else { &data["image/png"] };
            Shown::Image(Img::Waiting(notebook::joined(image)))
        }
        Some("execute_result" | "display_data") if !data["text/markdown"].is_null() => {
            Shown::Markdown(Box::new(MdTab::compact(markdown::parse(&notebook::joined(&data["text/markdown"])))))
        }
        Some("execute_result" | "display_data") if !data["text/plain"].is_null() => text(notebook::joined(&data["text/plain"]), theme.text),
        Some("execute_result" | "display_data") => {
            let kinds: Vec<&str> = data.as_object().map(|m| m.keys().map(String::as_str).collect()).unwrap_or_default();
            text(format!("[{} output is kept in the file but not shown]", kinds.join(", ")), theme.text_dim)
        }
        _ => text("[An output Halo cannot show is kept in the file]".into(), theme.text_dim),
    }
}

fn is_picture(output: &serde_json::Value) -> bool {
    !output["data"]["image/png"].is_null() || !output["data"]["image/jpeg"].is_null()
}

fn estimate(cell: &notebook::Cell, row: f32) -> f32 {
    let lines = cell.source.matches('\n').count() as f32 + 1.0;
    let scale = if cell.kind == Kind::Markdown { 1.4 } else { 1.0 };
    let outs: f32 = cell
        .outputs()
        .iter()
        .map(|o| match o["output_type"].as_str() {
            Some("stream") => o["text"].as_array().map_or(1, Vec::len) as f32 * row,
            Some("error") => o["traceback"].as_array().map_or(1, Vec::len) as f32 * row * 2.0,
            _ if is_picture(o) => 260.0,
            _ => o["data"]["text/plain"].as_array().map_or(1, Vec::len) as f32 * row,
        })
        .sum();
    lines * row * scale + 30.0 + outs.min(OUT_LINES * row + 30.0)
}

fn decode(text: String, svg: bool, ctx: &egui::Context) -> Receiver<Decoded> {
    let (tx, rx) = channel();
    let wake = ctx.clone();
    std::thread::spawn(move || {
        let bytes = crate::debug::base64(&text).ok_or_else(|| "The image data is not valid base64.".to_owned());
        let _ = tx.send(bytes.and_then(|b| image_view::decode_bytes(&b, svg)));
        wake.request_repaint();
    });
    rx
}

fn outputs_ui(ui: &mut Ui, outs: &mut [(u64, Shown)], theme: &Theme, size: f32, uid: (u64, u64), dir: &Path) -> Vec<Out> {
    let mut found = vec![];
    for (n, (_, out)) in outs.iter_mut().enumerate() {
        match out {
            Shown::Text(job) => {
                ui.add(egui::Label::new(egui::WidgetText::LayoutJob(job.clone())).selectable(true).wrap());
            }
            Shown::Markdown(md) => {
                ui.push_id((uid, n), |ui| found.extend(md.cell_ui(ui, theme, size, dir)));
            }
            Shown::Image(img) => {
                if let Img::Waiting(text) = img {
                    *img = Img::Loading(decode(std::mem::take(text), false, ui.ctx()));
                }
                if let Img::Loading(rx) = img
                    && let Ok(done) = rx.try_recv()
                {
                    *img = match done {
                        Ok(d) => {
                            let natural = vec2(d.size[0] as f32, d.size[1] as f32);
                            Img::Ready(crate::ui::texture(ui.ctx(), format!("notebook-{}-{}-{n}", uid.0, uid.1), d.image), natural)
                        }
                        Err(e) => Img::Failed(e),
                    };
                }
                match img {
                    Img::Ready(tex, natural) => {
                        let scale = (ui.available_width() / natural.x).min(1.0);
                        ui.add(egui::Image::from_texture((tex.id(), *natural * scale)));
                    }
                    Img::Failed(error) => {
                        ui.label(RichText::new(error.as_str()).size(ui::NOTE).color(theme.error));
                    }
                    _ => {
                        let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                        ui::spinner(ui, rect.center(), 8.0, theme.text_dim);
                    }
                }
            }
        }
    }
    found
}

fn spans(slot: &mut Option<(u64, Spans)>, text: &str, lang: &str, theme: &Theme) -> Spans {
    let key = hash_of(text, (lang, theme.syntax.keyword.to_array(), theme.text.to_array()));
    match slot {
        Some((k, found)) if *k == key => found.clone(),
        _ => {
            let found: Spans = Arc::new(if lang.is_empty() { vec![] } else { markdown::highlight(text, lang, theme) });
            *slot = Some((key, found.clone()));
            found
        }
    }
}

struct Ids {
    uid: u64,
    list: Id,
    input: Id,
    find: Id,
}

impl Ids {
    fn cell(&self, id: u64) -> Id {
        Id::new(("nb_cell", self.uid, id))
    }
}

#[derive(Clone, Copy)]
struct Paint<'a> {
    theme: &'a Theme,
    size: f32,
    row: f32,
    width: f32,
    read_only: bool,
    language: &'a str,
}

impl View {
    pub fn new(book: Book, version: u64, last: String) -> Self {
        Self {
            shadow: None,
            marks: HashMap::new(),
            caret: None,
            over: None,
            uid: notebook::fresh(),
            book,
            version,
            last,
            bad: None,
            dir: PathBuf::new(),
            interactive: None,
            selected: 0,
            editing: false,
            kernel: None,
            label: None,
            queue: VecDeque::new(),
            running: None,
            last_ran: None,
            cache: HashMap::new(),
            spot: Spot::default(),
            spots: HashMap::new(),
            pane: 0,
            live: true,
            search: Search::default(),
            input: String::new(),
            typed: None,
            typing: (0, 0),
            sels: vec![Sel::caret(0)],
            keys: None,
            focus: None,
            clicked: None,
            batch: None,
            pending: false,
            unsaved: HashSet::new(),
            flushed: 0.0,
            pace: 0.25,
            edits: 0,
            orphan: String::new(),
            #[cfg(test)]
            drawn: 0,
        }
    }

    pub fn interactive(folder: PathBuf) -> Self {
        Self { dir: folder.clone(), interactive: Some(folder), ..Self::new(Book::empty(), 0, String::new()) }
    }

    pub(super) fn index(&self, id: u64) -> Option<usize> {
        self.book.cells.iter().position(|c| c.id == id)
    }

    fn folder(&self) -> PathBuf {
        self.interactive.clone().or_else(|| crate::workspace::current().owner_path(&self.dir)).unwrap_or_else(|| self.dir.clone())
    }

    fn sync(&mut self, buf: &Document) -> Result<(), String> {
        if let Some(dir) = buf.path.as_deref().and_then(Path::parent).filter(|d| *d != self.dir) {
            self.dir = dir.to_path_buf();
        }
        if self.interactive.is_some() || buf.version == self.version {
            return Ok(());
        }
        if let Some((_, error)) = self.bad.as_ref().filter(|b| b.0 == buf.version) {
            return Err(error.clone());
        }
        let text = buf.rope.to_string();
        let mut book = match Book::parse(&text) {
            Ok(book) => book,
            Err(error) => {
                self.bad = Some((buf.version, error.clone()));
                return Err(error);
            }
        };
        let front = self.book.cells.get(self.selected).map(|c| c.id);
        book.adopt(&self.book);
        book.carry(&self.book, &self.unsaved);
        self.book = book;
        (self.version, self.last) = (buf.version, text);
        let ids: HashSet<u64> = self.book.cells.iter().map(|c| c.id).chain([0]).collect();
        self.cache.retain(|id, _| ids.contains(id));
        self.cache.values_mut().for_each(|c| c.outs_key = None);
        self.spots.values_mut().chain([&mut self.spot]).for_each(|s| s.heights.retain(|id, _| ids.contains(id)));
        match front.and_then(|id| self.index(id)) {
            Some(at) => self.selected = at,
            None => (self.selected, self.editing) = (self.selected.min(self.book.cells.len().saturating_sub(1)), false),
        }
        if self.bad.take().is_some() && self.editing && self.focus.is_none() {
            self.focus = front.map(|id| Target::Cell(id, None));
        }
        (self.typed, self.batch) = (None, None);
        self.edits += 1;
        Ok(())
    }

    pub(super) fn enter(&mut self, pane: usize, live: bool) {
        self.live = live;
        if pane != self.pane {
            let next = self.spots.remove(&pane).unwrap_or_default();
            self.spots.insert(self.pane, std::mem::replace(&mut self.spot, next));
            self.pane = pane;
        }
    }

    fn aim(&mut self, target: Target) -> bool {
        self.live && self.focus.take_if(|f| *f == target).is_some()
    }

    fn write(&mut self, buf: &mut Document, mut kind: Edit) -> bool {
        if self.interactive.is_some() || buf.read_only || buf.version != self.version {
            return false;
        }
        let text = self.book.text();
        if self.last == text {
            return false;
        }
        let (start, end) = changed(&self.last, &text);
        let (from, to) = (buf.rope.byte_to_char(start), buf.rope.byte_to_char(self.last.len() - end));
        let insert = text[start..text.len() - end].to_owned();
        if kind == Edit::Type {
            if self.sels.first().is_none_or(|s| !(from..=to).contains(&s.head)) {
                self.sels = vec![Sel::caret(from)];
            }
            if insert.contains("\\n") {
                kind = Edit::Other;
            }
        }
        let frame = insert.contains('\n').then(|| insert.len() - insert.trim_end().trim_end_matches('"').len());
        let applied = buf.apply(&mut self.sels, vec![(from, to, insert)], kind, After::Carets);
        if applied {
            if let Some(back) = frame.filter(|_| kind == Edit::Type) {
                self.sels = self.sels.iter().map(|s| Sel::caret(s.head.saturating_sub(back))).collect();
                buf.fix_after(&self.sels);
            }
            (self.last, self.version) = (text, buf.version);
        }
        applied
    }

    pub(super) fn edit(&mut self, buf: &mut Document, typed: Option<u64>) {
        self.edits += 1;
        if typed.is_none() || typed != self.typed {
            self.sels = vec![Sel::caret(0)];
        }
        self.typed = typed;
        self.batch = None;
        self.write(buf, if typed.is_some() { Edit::Type } else { Edit::Other });
        if buf.version == self.version {
            self.pending = false;
            self.unsaved.clear();
        }
    }

    fn flush(&mut self, buf: &mut Document, now: f64) {
        let began = std::time::Instant::now();
        let mark = buf.undo_mark();
        (self.typed, self.sels) = (None, vec![Sel::caret(0)]);
        if self.write(buf, Edit::Other) {
            match self.batch {
                Some(batch) => buf.squash(batch),
                None => self.batch = Some(mark),
            }
        }
        (self.pending, self.flushed) = (false, now);
        self.unsaved.clear();
        self.pace = (began.elapsed().as_secs_f64() * 10.0).clamp(0.25, 5.0);
    }

    fn touched(&mut self, at: usize) {
        if let Some(cell) = self.book.cells.get(at) {
            self.cache.entry(cell.id).or_default().outs_key = None;
            self.unsaved.insert(cell.id);
        }
        self.pending = true;
    }

    fn poll(&mut self, buf: &mut Document, env: &Env, parked: bool) {
        let held = parked || self.sync(buf).is_err();
        let msgs: Vec<Msg> = self.kernel.as_ref().map(|k| k.rx.try_iter().collect()).unwrap_or_default();
        let mut ended = false;
        for msg in msgs {
            let at = self.running.or(self.last_ran).and_then(|id| self.index(id)).filter(|i| self.book.cells[*i].kind == Kind::Code);
            match (msg, at) {
                (Msg::Stream(name, text), Some(i)) => self.book.stream(i, &name, &text),
                (Msg::Stream(_, text), None) => {
                    self.orphan.push_str(&text);
                    if self.orphan.len() > MAX_TEXT {
                        self.orphan = tail(&self.orphan, 600).to_owned();
                    }
                }
                (Msg::Data(count, data), Some(i)) => self.book.add_output(i, notebook::data_output(count, data)),
                (Msg::Error(name, value, tb), Some(i)) => self.book.add_output(i, notebook::error_output(&name, &value, tb)),
                (Msg::Done(count, ok), _) => {
                    if let Some(i) = at {
                        self.book.set_count(i, Some(count));
                    }
                    self.last_ran = self.running.take().or(self.last_ran);
                    if !ok {
                        self.queue.clear();
                    }
                }
                (Msg::Ended, _) => ended = true,
                _ => continue,
            }
            if let Some(i) = at {
                self.touched(i);
            }
        }
        if ended {
            (self.kernel, self.running, self.label) = (None, None, None);
            self.queue.clear();
            let detail = std::mem::take(&mut self.orphan);
            let detail = tail(detail.trim(), 600);
            ui::notify_error(match detail.is_empty() {
                true => "The notebook's Python process ended.".to_owned(),
                false => format!("The notebook's Python process ended: {detail}"),
            });
        }
        self.pump(env);
        if self.pending && !held {
            let now = env.ctx.input(|i| i.time);
            if self.running.is_none() || now - self.flushed > self.pace {
                self.flush(buf, now);
            } else {
                env.ctx.request_repaint_after(Duration::from_secs_f64(self.pace + 0.01));
            }
        }
    }

    fn start(&mut self, env: &Env) -> bool {
        if self.kernel.is_some() {
            return true;
        }
        let vars = match env.python {
            Some(python) if env.activate && crate::wsl::parse(&self.dir).is_none() => crate::python::activation(python, &crate::login_path::text(), cfg!(windows)),
            _ => vec![],
        };
        match Kernel::start(env.python, &self.dir, &vars, env.ctx.clone()) {
            Ok(kernel) => {
                self.kernel = Some(kernel);
                self.label = Some(env.label.map_or_else(|| env.python.map_or("Python".to_owned(), |p| p.display().to_string()), str::to_owned));
                true
            }
            Err(error) => {
                ui::notify_error(error);
                false
            }
        }
    }

    fn pump(&mut self, env: &Env) {
        while self.running.is_none() {
            let Some(id) = self.queue.pop_front() else { return };
            let Some(at) = self.index(id).filter(|i| self.book.cells[*i].kind == Kind::Code) else { continue };
            if !self.start(env) {
                self.queue.clear();
                return;
            }
            let code = self.book.cells[at].source.clone();
            self.book.clear_outputs(at);
            self.touched(at);
            let Some(kernel) = self.kernel.as_mut() else { return };
            match kernel.run(&code) {
                Ok(()) => self.running = Some(id),
                Err(error) => {
                    ui::notify_error(error);
                    self.kernel = None;
                    self.queue.clear();
                }
            }
        }
    }

    fn run(&mut self, cells: impl IntoIterator<Item = usize>, env: &Env) {
        let ids: Vec<u64> = cells.into_iter().filter_map(|i| self.book.cells.get(i)).filter(|c| c.kind == Kind::Code && !c.source.trim().is_empty()).map(|c| c.id).collect();
        if ids.is_empty() {
            return;
        }
        let language = self.book.language();
        if !language.eq_ignore_ascii_case("python") {
            ui::notify_info(format!("Only Python notebooks can run in Halo; this notebook's kernel language is {language}."));
            return;
        }
        if !crate::trust::trusted(&self.folder()) {
            ui::notify_warning("Notebook cells do not run in Restricted Mode. Trust the folder (Manage Workspace Trust) to run them.");
            return;
        }
        self.batch = None;
        self.queue.extend(ids);
        self.pump(env);
    }

    fn interrupt(&mut self) {
        self.queue.clear();
        if let Some(kernel) = self.kernel.as_mut().filter(|_| self.running.is_some()) {
            kernel.interrupt();
        }
    }

    fn restart(&mut self) {
        self.queue.clear();
        (self.kernel, self.running, self.label) = (None, None, None);
    }

    fn submit(&mut self, cells: Vec<(Kind, String)>, env: &Env) {
        let mut added = vec![];
        for (kind, source) in cells.into_iter().filter(|c| !c.1.trim().is_empty()) {
            added.push(self.book.insert(usize::MAX, kind, &source));
        }
        if let Some(last) = added.last() {
            self.selected = *last;
            self.spots.values_mut().chain([&mut self.spot]).for_each(|s| s.scroll_to = Some(f32::MAX));
            self.edits += 1;
        }
        self.run(added, env);
    }

    pub(super) fn select(&mut self, at: usize) {
        self.selected = at.min(self.book.cells.len().saturating_sub(1));
        self.spot.show = true;
    }

    fn bring(&mut self) {
        let height = |c: &notebook::Cell| self.spot.heights.get(&c.id).map_or(0.0, |h| h.0);
        let y = 8.0 + self.book.cells[..self.selected].iter().map(|c| height(c) + GAP).sum::<f32>();
        let h = self.book.cells.get(self.selected).map_or(0.0, height);
        let seen = self.spot.seen.unwrap_or(Rect::NOTHING);
        if y < seen.top() || h > seen.height() {
            self.spot.scroll_to = Some((y - 8.0).max(0.0));
        } else if y + h > seen.bottom() {
            self.spot.scroll_to = Some(y + h - seen.height() + 8.0);
        }
    }

    fn reveal(&mut self, pos: usize) {
        let Some((at, place)) = notebook::locate(&self.last, pos) else { return };
        let Some(id) = self.book.cells.get(at).map(|c| c.id) else { return };
        self.select(at);
        self.editing = place.is_some();
        self.focus = Some(place.map_or(Target::List, |p| Target::Cell(id, Some((p, p)))));
    }

    fn insert(&mut self, buf: &mut Document, text: &str) {
        let text = text.replace("\r\n", "\n");
        if self.interactive.is_some() {
            self.input.push_str(&text);
            self.focus = Some(Target::Input);
            return;
        }
        if self.sync(buf).is_err() || buf.read_only {
            return;
        }
        let at = self.selected;
        let Some(cell) = self.book.cells.get_mut(at) else { return };
        let count = cell.source.chars().count();
        let pos = if self.typing.0 == cell.id { self.typing.1.min(count) } else { count };
        let byte = cell.source.char_indices().nth(pos).map_or(cell.source.len(), |(b, _)| b);
        cell.source.insert_str(byte, &text);
        let (id, end) = (cell.id, pos + text.chars().count());
        self.book.set_source(at);
        self.edit(buf, None);
        self.typing = (id, end);
        (self.editing, self.focus) = (true, Some(Target::Cell(id, Some((end, end)))));
    }

    fn ids(&self) -> Ids {
        let uid = self.uid | (self.pane as u64) << 48;
        Ids { uid, list: Id::new(("nb_list", uid)), input: Id::new(("nb_input", uid)), find: Id::new(("nb_find", uid)) }
    }

    fn cursor(&self, ctx: &egui::Context, id: u64) -> Option<usize> {
        let state = TextEdit::load_state(ctx, self.ids().cell(id))?;
        state.cursor.char_range().map(|r| r.primary.index.into())
    }

    fn exec(&mut self, cmd: &Command, buf: &mut Document, env: &Env) {
        use Command::*;
        let synced = self.sync(buf).is_ok();
        let changes = [NotebookClearCellOutputs, NotebookClearAllOutputs, NotebookInsertAbove, NotebookInsertBelow, NotebookDeleteCell, NotebookMoveCellUp, NotebookMoveCellDown, NotebookToCode, NotebookToMarkdown, NotebookSplitCell, NotebookMergeNext];
        if !synced && changes.contains(cmd) {
            ui::notify_warning("The text of this notebook is not valid JSON right now, so its cells cannot change.");
            return;
        }
        let n = self.book.cells.len();
        let at = self.selected.min(n.saturating_sub(1));
        let writable = synced && !buf.read_only && self.interactive.is_none();
        match cmd {
            Find | Replace => (self.search.open, self.focus) = (true, Some(Target::Find)),
            NotebookInterrupt => self.interrupt(),
            NotebookRestart => self.restart(),
            NotebookRestartRunAll if self.interactive.is_none() => {
                self.restart();
                self.run(0..n, env);
            }
            NotebookClearAllOutputs => {
                let mut changed = false;
                for i in 0..n {
                    changed |= self.book.clear_outputs(i);
                    self.touched(i);
                }
                self.pending = false;
                if changed {
                    self.edit(buf, None);
                }
            }
            NotebookRunCell | NotebookRunCellAndSelectNext if self.interactive.is_some() => {
                let code = std::mem::take(&mut self.input);
                self.submit(vec![(Kind::Code, code)], env);
                self.focus = Some(Target::Input);
            }
            _ if self.interactive.is_some() || (n == 0 && !matches!(cmd, NotebookInsertAbove | NotebookInsertBelow)) => {}
            NotebookRunCell | NotebookRunCellAndSelectNext => {
                let markdown = self.book.cells[at].kind != Kind::Code;
                if markdown {
                    self.editing = false;
                } else {
                    self.run([at], env);
                }
                if *cmd == NotebookRunCellAndSelectNext {
                    if at + 1 >= n && writable {
                        let i = self.book.insert(at + 1, Kind::Code, "");
                        self.edit(buf, None);
                        self.select(i);
                        (self.editing, self.focus) = (true, Some(Target::Cell(self.book.cells[i].id, None)));
                    } else {
                        self.select(at + 1);
                        (self.editing, self.focus) = (false, Some(Target::List));
                    }
                } else if markdown {
                    self.focus = Some(Target::List);
                }
            }
            NotebookRunAll => self.run(0..n, env),
            NotebookRunAbove => self.run(0..at, env),
            NotebookRunCellAndBelow => self.run(at..n, env),
            NotebookClearCellOutputs => {
                if self.book.clear_outputs(at) {
                    self.touched(at);
                    self.edit(buf, None);
                }
            }
            NotebookInsertAbove | NotebookInsertBelow if writable => {
                let i = self.book.insert(if *cmd == NotebookInsertAbove || n == 0 { at } else { at + 1 }, Kind::Code, "");
                self.edit(buf, None);
                self.select(i);
                (self.editing, self.focus) = (true, Some(Target::Cell(self.book.cells[i].id, None)));
            }
            NotebookDeleteCell if writable => {
                self.book.cells.remove(at);
                self.edit(buf, None);
                self.select(at.min(n.saturating_sub(2)));
                (self.editing, self.focus) = (false, Some(Target::List));
            }
            NotebookMoveCellUp | NotebookMoveCellDown if writable => {
                let to = if *cmd == NotebookMoveCellUp { at.checked_sub(1) } else { Some(at + 1).filter(|t| *t < n) };
                if let Some(to) = to {
                    self.book.cells.swap(at, to);
                    self.edit(buf, None);
                    self.select(to);
                }
            }
            NotebookToCode | NotebookToMarkdown if writable => {
                self.book.set_kind(at, if *cmd == NotebookToCode { Kind::Code } else { Kind::Markdown });
                self.touched(at);
                self.edit(buf, None);
            }
            NotebookSplitCell if writable => {
                let pos = self.cursor(env.ctx, self.book.cells[at].id).unwrap_or(0);
                if let Some(i) = self.book.split(at, pos) {
                    self.edit(buf, None);
                    self.select(i);
                    (self.editing, self.focus) = (true, Some(Target::Cell(self.book.cells[i].id, Some((0, 0)))));
                }
            }
            NotebookMergeNext if writable => {
                if self.book.merge(at) {
                    self.touched(at);
                    self.edit(buf, None);
                }
            }
            NotebookSelectNext | NotebookSelectPrev => {
                self.select(if *cmd == NotebookSelectNext { at + 1 } else { at.saturating_sub(1) });
                (self.editing, self.focus) = (false, Some(Target::List));
            }
            _ => {}
        }
    }

    fn double(&mut self, key: Key, now: f64) -> bool {
        let hit = self.keys.is_some_and(|(k, t)| k == key && now - t < 0.6);
        self.keys = if hit { None } else { Some((key, now)) };
        hit
    }

    fn hits(&mut self) {
        let key = (self.search.query.to_lowercase(), self.edits);
        let size = key.0.chars().count();
        if self.search.key == key {
            return;
        }
        self.search.hits.clear();
        if !key.0.is_empty() {
            for cell in &self.book.cells {
                let lower = cell.source.to_lowercase();
                let places: Vec<usize> = match lower.len() == cell.source.len() && lower.is_ascii() {
                    true => vec![],
                    false => cell.source.chars().enumerate().flat_map(|(i, c)| c.to_lowercase().map(move |_| i)).collect(),
                };
                for (at, _) in lower.match_indices(&key.0) {
                    let from = if places.is_empty() { at } else { lower[..at].chars().count() };
                    let place = |i: usize| places.get(i).copied().unwrap_or(i);
                    self.search.hits.push((cell.id, place(from), place(from + size - 1) + 1));
                }
            }
        }
        self.search.at = self.search.at.min(self.search.hits.len().saturating_sub(1));
        self.search.key = key;
    }

    fn step(&mut self, forward: bool) {
        self.hits();
        let count = self.search.hits.len();
        if count == 0 {
            return;
        }
        self.search.at = if forward { (self.search.at + 1) % count } else { (self.search.at + count - 1) % count };
        if let Some(i) = self.index(self.search.hits[self.search.at].0) {
            self.select(i);
            self.editing = self.interactive.is_none();
        }
    }

    fn keys_ui(&mut self, ui: &mut Ui, ids: &Ids, buf: &mut Document, cmds: &mut Vec<Command>) {
        let focused = ui.memory(|m| m.focused());
        if focused.is_none() && self.spot.had_focus && ui.input(|i| i.key_pressed(Key::Escape)) {
            (self.editing, self.focus) = (false, Some(Target::List));
            return;
        }
        let editor = self.book.cells.get(self.selected).map(|c| (c.id, ids.cell(c.id)));
        let in_cell = editor.is_some_and(|e| focused == Some(e.1));
        let (in_list, in_input, in_find) = (focused == Some(ids.list), focused == Some(ids.input), focused == Some(ids.find));
        if !(in_cell || in_list || in_input || in_find) || !ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. }))) {
            return;
        }
        let now = ui.input(|i| i.time);
        if !in_find {
            let mut keys = (*command::context()).clone();
            keys.insert("notebookEditorFocus".into(), true.into());
            keys.insert("jupyter.hascodecells".into(), false.into());
            for b in command::bindings().iter().filter(|b| b.scope == Scope::Editor && b.chord.is_none() && b.command.category() == "Notebook" && b.active(&keys)) {
                if ui.input_mut(|i| command::consume(i, &b.shortcut)) {
                    cmds.push(b.command.clone());
                }
            }
        }
        let take = |ui: &mut Ui, m: Modifiers, k: Key| ui.input_mut(|i| i.consume_key(m, k));
        if in_find {
            if take(ui, Modifiers::SHIFT, Key::Enter) {
                self.step(false);
            } else if take(ui, Modifiers::NONE, Key::Enter) {
                self.step(true);
            }
            return;
        }
        if take(ui, Modifiers::COMMAND, Key::F) {
            cmds.push(Command::Find);
        }
        if in_list {
            ui.memory_mut(|m| m.set_focus_lock_filter(ids.list, EventFilter { tab: false, horizontal_arrows: true, vertical_arrows: true, escape: true }));
            let simple = [
                (Modifiers::SHIFT, Key::M, Command::NotebookMergeNext),
                (Modifiers::NONE, Key::M, Command::NotebookToMarkdown),
                (Modifiers::NONE, Key::Y, Command::NotebookToCode),
                (Modifiers::NONE, Key::A, Command::NotebookInsertAbove),
                (Modifiers::NONE, Key::B, Command::NotebookInsertBelow),
                (Modifiers::NONE, Key::ArrowUp, Command::NotebookSelectPrev),
                (Modifiers::NONE, Key::K, Command::NotebookSelectPrev),
                (Modifiers::NONE, Key::ArrowDown, Command::NotebookSelectNext),
                (Modifiers::NONE, Key::J, Command::NotebookSelectNext),
            ];
            for (m, k, cmd) in simple {
                if take(ui, m, k) {
                    self.keys = None;
                    cmds.push(cmd);
                }
            }
            for (key, cmd) in [(Key::D, Command::NotebookDeleteCell), (Key::I, Command::NotebookInterrupt), (Key::Num0, Command::NotebookRestart)] {
                let held = !ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key: k, pressed: true, repeat: false, .. } if *k == key)));
                if take(ui, Modifiers::NONE, key) && !held && self.double(key, now) {
                    cmds.push(cmd);
                }
            }
            if take(ui, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || take(ui, Modifiers::COMMAND, Key::Y) {
                buf.redo(&mut self.sels);
            } else if take(ui, Modifiers::COMMAND, Key::Z) || take(ui, Modifiers::NONE, Key::Z) {
                buf.undo(&mut self.sels);
            }
            if take(ui, Modifiers::NONE, Key::Enter)
                && let Some((id, _)) = editor
            {
                (self.editing, self.focus) = (true, Some(Target::Cell(id, None)));
            }
            return;
        }
        let (text, edit_id) = match (in_input, editor) {
            (true, _) => (self.input.clone(), ids.input),
            (false, Some((_, eid))) => (self.book.cells[self.selected].source.clone(), eid),
            _ => return,
        };
        let pos = TextEdit::load_state(ui.ctx(), edit_id).and_then(|s| s.cursor.char_range()).map_or(0, |r| r.primary.index.into());
        let byte = text.char_indices().nth(pos).map_or(text.len(), |(b, _)| b);
        let plain = ui.input(|i| i.modifiers.is_none());
        if in_cell && plain {
            if !text[..byte].contains('\n') && self.selected > 0 && take(ui, Modifiers::NONE, Key::ArrowUp) {
                let prev = &self.book.cells[self.selected - 1];
                let end = prev.source.chars().count();
                self.focus = Some(Target::Cell(prev.id, Some((end, end))));
                self.select(self.selected - 1);
                return;
            }
            if !text[byte..].contains('\n') && self.selected + 1 < self.book.cells.len() && take(ui, Modifiers::NONE, Key::ArrowDown) {
                self.focus = Some(Target::Cell(self.book.cells[self.selected + 1].id, Some((0, 0))));
                self.select(self.selected + 1);
                return;
            }
        }
        let code = in_input || self.book.cells.get(self.selected).is_some_and(|c| c.kind == Kind::Code);
        let line = &text[text[..byte].rfind('\n').map_or(0, |i| i + 1)..byte];
        let mut indent: String = line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        if line.trim_end().ends_with(':') {
            indent.push_str("    ");
        }
        ui.input_mut(|i| {
            for event in &mut i.events {
                match event {
                    Event::Key { key: Key::Tab, pressed: true, modifiers, .. } if modifiers.is_none() && code => *event = Event::Text("    ".into()),
                    Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if modifiers.is_none() && code && !indent.is_empty() => *event = Event::Text(format!("\n{indent}")),
                    _ => {}
                }
            }
        });
    }

    fn ui(&mut self, ui: &mut Ui, rect: Rect, theme: &Theme, buf: &mut Document, env: &Env, want: bool) -> Pass {
        #[cfg(test)]
        {
            self.drawn = 0;
        }
        let ids = self.ids();
        if want && self.focus.is_none() {
            let id = self.book.cells.get(self.selected).map(|c| c.id);
            self.focus = Some(match (self.interactive.is_some(), id) {
                (true, _) => Target::Input,
                (false, Some(id)) if self.editing => Target::Cell(id, None),
                _ => Target::List,
            });
        }
        let mut cmds = vec![];
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme.bg);
        let pressed = ui.input(|i| i.pointer.any_pressed()) && ui.rect_contains_pointer(rect);
        self.keys_ui(ui, &ids, buf, &mut cmds);
        let bar = Rect::from_min_size(rect.min, vec2(rect.width(), BAR));
        self.toolbar(ui, bar, theme, &mut cmds);
        let mut body = Rect::from_min_max(pos2(rect.left(), bar.bottom()), rect.max);
        if self.search.open {
            let row = Rect::from_min_size(body.min, vec2(body.width(), 30.0));
            self.find_ui(ui, row, theme, &ids);
            body.min.y = row.bottom();
        }
        let row = ui.ctx().fonts_mut(|f| f.row_height(&FontId::monospace(env.size)));
        if self.interactive.is_some() {
            let lines = (self.input.matches('\n').count() + 1).min(8) as f32;
            let input = Rect::from_min_max(pos2(body.left(), body.bottom() - lines * row - 18.0), body.max);
            body.max.y = input.top();
            self.input_ui(ui, input, theme, env, &ids);
        }
        let language = self.book.language().to_lowercase();
        let paint = Paint { theme, size: env.size, row, width: body.width(), read_only: buf.read_only || self.interactive.is_some() || self.bad.is_some(), language: &language };
        let (outs, typed) = self.list_ui(ui, body, paint, &ids);
        if let Some(id) = typed {
            self.edit(buf, Some(id));
        }
        cmds.extend(self.clicked.take());
        let selected = self.book.cells.get(self.selected).map(|c| ids.cell(c.id));
        let focused = ui.memory(|m| m.focused());
        self.spot.in_cell = focused.is_some() && focused == selected;
        let focused = self.spot.in_cell || focused.is_some_and(|f| f == ids.list || f == ids.input || f == ids.find);
        self.spot.had_focus = focused;
        Pass { focused, pressed, cmds, outs, changed: typed.is_some() }
    }

    fn toolbar(&mut self, ui: &mut Ui, bar: Rect, theme: &Theme, cmds: &mut Vec<Command>) {
        ui::bar_bg(ui.painter(), theme, bar);
        let buttons = match self.interactive.is_some() {
            true => vec![
                (icons::STOP, Command::NotebookInterrupt),
                (icons::ARROW_CLOCKWISE, Command::NotebookRestart),
                (icons::ERASER, Command::NotebookClearAllOutputs),
                (icons::EXPORT, Command::InteractiveExport),
                (icons::MAGNIFYING_GLASS, Command::Find),
            ],
            false => vec![
                (icons::PLAY, Command::NotebookRunAll),
                (icons::STOP, Command::NotebookInterrupt),
                (icons::ARROW_CLOCKWISE, Command::NotebookRestart),
                (icons::FAST_FORWARD, Command::NotebookRestartRunAll),
                (icons::ERASER, Command::NotebookClearAllOutputs),
                (icons::PLUS, Command::NotebookInsertBelow),
                (icons::TEXT_T, Command::NotebookToMarkdown),
                (icons::CODE, Command::NotebookToCode),
                (icons::ARROW_UP, Command::NotebookMoveCellUp),
                (icons::ARROW_DOWN, Command::NotebookMoveCellDown),
                (icons::TRASH, Command::NotebookDeleteCell),
                (icons::MAGNIFYING_GLASS, Command::Find),
            ],
        };
        let mut right = bar.left() + 8.0;
        ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(vec2(8.0, 3.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
            for (icon, cmd) in buttons {
                let label = cmd.label().trim_start_matches("Notebook: ");
                let tip = match command::shortcut_text(ui.ctx(), &cmd) {
                    Some(keys) => format!("{label} ({keys})"),
                    None => label.to_owned(),
                };
                if ui::icon_button(ui, theme, icon, 26.0, false, &tip).clicked() {
                    cmds.push(cmd);
                }
            }
            right = ui.min_rect().right() + 12.0;
        });
        let state = match (&self.kernel, self.running) {
            (None, _) => "not started",
            (Some(_), Some(_)) => "busy",
            (Some(_), None) => "idle",
        };
        let state = if self.bad.is_some() { "waiting for valid JSON" } else { state };
        let text = format!("{}  -  {state}", self.label.as_deref().unwrap_or("Python"));
        let color = if self.running.is_some() { theme.accent } else { theme.text_dim };
        ui::fit(ui, pos2(bar.right() - 12.0, bar.center().y), Align2::RIGHT_CENTER, &text, FontId::proportional(ui::NOTE), color, (bar.right() - 12.0 - right).max(0.0));
    }

    fn find_ui(&mut self, ui: &mut Ui, row: Rect, theme: &Theme, ids: &Ids) {
        ui::bar_bg(ui.painter(), theme, row);
        self.hits();
        let count = self.search.hits.len();
        ui.scope_builder(UiBuilder::new().max_rect(row.shrink2(vec2(10.0, 3.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
            let field = ui.add(TextEdit::singleline(&mut self.search.query).id(ids.find).hint_text("Find in cells").desired_width(260.0).margin(ui::FIELD));
            if self.aim(Target::Find) {
                field.request_focus();
            }
            let label = if count == 0 { "No results".to_owned() } else { format!("{} of {count}", self.search.at + 1) };
            ui.label(RichText::new(label).size(ui::NOTE).color(theme.text_dim));
            if ui::icon_button(ui, theme, icons::ARROW_UP, 24.0, false, "Previous match (Shift+Enter)").clicked() {
                self.step(false);
            }
            if ui::icon_button(ui, theme, icons::ARROW_DOWN, 24.0, false, "Next match (Enter)").clicked() {
                self.step(true);
            }
            if ui::icon_button(ui, theme, icons::X, 24.0, false, "Close find").clicked() {
                (self.search.open, self.focus) = (false, Some(Target::List));
            }
        });
    }

    fn input_ui(&mut self, ui: &mut Ui, rect: Rect, theme: &Theme, env: &Env, ids: &Ids) {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme.panel);
        ui.painter().hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, theme.border));
        let font = FontId::monospace(env.size);
        let entry = self.cache.entry(0).or_default();
        let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
            let mut job = code_job(text.as_str(), &spans(&mut entry.code, text.as_str(), "python", theme), &font, theme.text);
            job.wrap.max_width = width;
            ui.ctx().fonts_mut(|f| f.layout_job(job))
        };
        let inner = rect.shrink2(vec2(12.0, 8.0));
        let resp = ui
            .scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                ScrollArea::vertical().id_salt(("nb_input_scroll", ids.uid)).auto_shrink(false).show(ui, |ui| {
                    TextEdit::multiline(&mut self.input)
                        .id(ids.input)
                        .font(font.clone())
                        .frame(egui::Frame::NONE)
                        .desired_width(inner.width())
                        .desired_rows(1)
                        .lock_focus(true)
                        .hint_text("Type Python here. Shift+Enter runs it in this window.")
                        .layouter(&mut layouter)
                        .show(ui)
                        .response
                })
            })
            .inner
            .inner;
        if self.aim(Target::Input) {
            resp.request_focus();
        }
    }

    fn list_ui(&mut self, ui: &mut Ui, body: Rect, paint: Paint, ids: &Ids) -> (Vec<Out>, Option<u64>) {
        let back = ui.interact(body, ids.list, Sense::click());
        ui::access(ui, ids.list, ui::Role::List, if self.interactive.is_some() { "Interactive window history" } else { "Notebook cells" }, |_| {});
        if back.clicked() {
            (self.editing, self.focus) = (false, Some(Target::List));
        }
        if self.aim(Target::List) {
            back.request_focus();
        }
        ui::focus_ring(ui, paint.theme, body, ids.list);
        if self.book.cells.is_empty() {
            let text = if self.interactive.is_some() { "Run a # %% cell, or type code below." } else { "This notebook has no cells. Press B or + to add one." };
            ui.painter().text(body.center(), Align2::CENTER_CENTER, text, FontId::proportional(ui::BODY), paint.theme.text_dim);
            return (vec![], None);
        }
        for cell in &self.book.cells {
            let entry = self.spot.heights.entry(cell.id).or_default();
            if entry.0 <= 0.0 {
                entry.0 = estimate(cell, paint.row);
            }
        }
        if std::mem::take(&mut self.spot.show) {
            self.bring();
        }
        let total: f32 = self.book.cells.iter().map(|c| self.spot.heights[&c.id].0 + GAP).sum::<f32>() + 24.0;
        let mut area = ScrollArea::vertical().id_salt(("nb_scroll", ids.uid)).auto_shrink(false).stick_to_bottom(self.interactive.is_some());
        if let Some(y) = self.spot.scroll_to.take() {
            area = area.vertical_scroll_offset(y.min(total));
        }
        let (mut outs, mut typed, mut grew) = (vec![], None, false);
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            area.show_viewport(ui, |ui, viewport| {
                self.spot.seen = Some(viewport);
                let origin = ui.max_rect().min;
                let paint = Paint { width: ui.available_width(), ..paint };
                ui.set_min_size(vec2(paint.width, total));
                let mut y = 8.0;
                for i in 0..self.book.cells.len() {
                    let h = self.spot.heights[&self.book.cells[i].id].0;
                    if y + h >= viewport.top() - 50.0 && y <= viewport.bottom() + 50.0 {
                        let (used, found, changed) = self.cell_ui(ui, i, origin + vec2(0.0, y), paint, ids);
                        outs.extend(found);
                        if changed {
                            typed = Some(self.book.cells[i].id);
                        }
                        if (used - h).abs() > 0.5 {
                            self.spot.heights.entry(self.book.cells[i].id).or_default().0 = used;
                            grew = true;
                        }
                        #[cfg(test)]
                        {
                            self.drawn += 1;
                        }
                    }
                    y += h + GAP;
                }
            });
        });
        if grew {
            ui.ctx().request_repaint();
        }
        (outs, typed)
    }

    fn cell_ui(&mut self, ui: &mut Ui, i: usize, top: egui::Pos2, paint: Paint, ids: &Ids) -> (f32, Vec<Out>, bool) {
        let theme = paint.theme;
        let (id, kind) = (self.book.cells[i].id, self.book.cells[i].kind);
        let guess = Rect::from_min_size(top, vec2(paint.width, self.spot.heights[&id].0));
        let selected = i == self.selected;
        let back = ui.interact(guess, Id::new(("nb_back", ids.uid, id)), Sense::click());
        let editing = selected && self.editing;
        let state = if self.running == Some(id) { 2 } else if self.queue.contains(&id) { 1 } else { 0 };
        if selected {
            ui.painter().rect_filled(guess, CornerRadius::same(4), ui::mix(theme.bg, theme.hover, 0.45));
            ui.painter().rect_filled(Rect::from_min_size(guess.min, vec2(3.0, guess.height())), CornerRadius::ZERO, if editing { theme.accent } else { theme.text_dim });
        }
        if back.clicked() {
            (self.selected, self.editing, self.focus, self.keys) = (i, false, Some(Target::List), None);
        }
        if back.double_clicked() && kind != Kind::Code && !paint.read_only {
            (self.selected, self.editing, self.focus) = (i, true, Some(Target::Cell(id, None)));
        }
        if kind == Kind::Code {
            let gutter = Rect::from_min_size(top + vec2(16.0, 6.0), vec2(28.0, 28.0));
            if self.interactive.is_none() {
                ui.scope_builder(UiBuilder::new().max_rect(gutter), |ui| {
                    let (icon, tip) = if state == 2 { (icons::STOP, "Interrupt") } else { (icons::PLAY, "Run cell (Ctrl+Enter)") };
                    if ui::icon_button(ui, theme, icon, 26.0, false, tip).clicked() {
                        self.selected = i;
                        self.clicked = Some(if state == 2 { Command::NotebookInterrupt } else { Command::NotebookRunCell });
                    }
                });
            }
            let count = match (state, self.book.cells[i].count()) {
                (0, Some(n)) => format!("[{n}]"),
                (0, None) => "[ ]".to_owned(),
                _ => "[*]".to_owned(),
            };
            let y = if self.interactive.is_none() { gutter.bottom() + 9.0 } else { top.y + 16.0 };
            ui.painter().text(pos2(top.x + GUTTER - 8.0, y), Align2::RIGHT_CENTER, count, FontId::monospace(ui::SMALL), if state > 0 { theme.accent } else { theme.text_dim });
        }
        let content = Rect::from_min_size(top + vec2(GUTTER, 6.0), vec2((paint.width - GUTTER - 16.0).max(40.0), TALL));
        let mut child = ui.new_child(UiBuilder::new().max_rect(content).layout(Layout::top_down(Align::Min)).id_salt(("nb_cell_ui", ids.uid, id)));
        let (mut found, changed) = match kind {
            Kind::Markdown if !editing => (self.markdown_ui(&mut child, i, paint), false),
            _ => (vec![], self.editor_ui(&mut child, i, paint, ids, editing)),
        };
        if kind == Kind::Code && !self.book.cells[i].outputs().is_empty() {
            child.add_space(6.0);
            found.extend(self.outputs_cell(&mut child, i, paint, ids));
        }
        (child.min_rect().bottom() - top.y + 6.0, found, changed)
    }

    fn markdown_ui(&mut self, ui: &mut Ui, i: usize, paint: Paint) -> Vec<Out> {
        let cell = &self.book.cells[i];
        if cell.source.trim().is_empty() {
            ui.label(RichText::new("Empty Markdown cell. Double-click or press Enter to edit it.").size(ui::NOTE).color(paint.theme.text_dim));
            return vec![];
        }
        let key = hash_of(&cell.source, &cell.json["attachments"]);
        let entry = self.cache.entry(cell.id).or_default();
        if entry.md.as_ref().is_none_or(|m| m.0 != key) {
            let mut md = MdTab::compact(markdown::parse(&cell.source));
            for (name, data) in cell.json["attachments"].as_object().into_iter().flatten() {
                if let Some((mime, data)) = data.as_object().and_then(|d| d.iter().find(|d| d.0.starts_with("image/"))) {
                    md.attach(name, decode(notebook::joined(data), mime == "image/svg+xml", ui.ctx()));
                }
            }
            entry.md = Some((key, Box::new(md)));
        }
        let Some((_, md)) = entry.md.as_mut() else { return vec![] };
        md.cell_ui(ui, paint.theme, paint.size + 1.0, &self.dir)
    }

    fn editor_ui(&mut self, ui: &mut Ui, i: usize, paint: Paint, ids: &Ids, editing: bool) -> bool {
        let theme = paint.theme;
        let font = FontId::monospace(paint.size);
        let id = self.book.cells[i].id;
        let lang = match self.book.cells[i].kind {
            Kind::Code => paint.language,
            Kind::Markdown => "markdown",
            Kind::Raw => "",
        };
        let eid = ids.cell(id);
        let View { book, cache, focus, search, interactive, marks, caret, over, typing, live, .. } = self;
        let entry = cache.entry(id).or_default();
        let stroke = if editing { theme.accent } else { theme.border };
        let mut changed = false;
        egui::Frame::new().fill(theme.panel).stroke(Stroke::new(1.0, stroke)).corner_radius(CornerRadius::same(4)).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let source = &mut book.cells[i].source;
            if interactive.is_some() {
                let job = code_job(source, &spans(&mut entry.code, source, lang, theme), &font, theme.text);
                ui.add(egui::Label::new(egui::WidgetText::LayoutJob(Arc::new(job))).selectable(true).wrap());
                return;
            }
            let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
                let mut job = code_job(text.as_str(), &spans(&mut entry.code, text.as_str(), lang, theme), &font, theme.text);
                job.wrap.max_width = width;
                ui.ctx().fonts_mut(|f| f.layout_job(job))
            };
            let out = TextEdit::multiline(source)
                .id(eid)
                .font(font.clone())
                .frame(egui::Frame::NONE)
                .desired_width(f32::INFINITY)
                .desired_rows(1)
                .lock_focus(true)
                .interactive(!paint.read_only)
                .layouter(&mut layouter)
                .show(ui);
            changed = out.response.changed();
            if let Some(Target::Cell(target, place)) = *focus
                && *live
                && target == id
            {
                out.response.request_focus();
                if let Some((a, b)) = place {
                    let mut state = out.state.clone();
                    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
                    state.store(ui.ctx(), eid);
                    ui.ctx().request_repaint();
                }
                *focus = None;
            }
            let place = |at: usize| out.galley.pos_from_cursor(CCursor::new(at)).translate(out.galley_pos.to_vec2());
            for mark in marks.get(&id).into_iter().flatten() {
                underline(ui, &out.galley, out.galley_pos, *mark);
            }
            if let Some(range) = out.cursor_range.filter(|r| r.is_empty() && out.response.has_focus()) {
                let at = range.primary.index.into();
                *caret = Some((id, at, place(at).min));
                *typing = (id, at);
            }
            if let Some(pos) = out.response.hover_pos().filter(|_| lang == "python" && !ui.input(|i| i.pointer.any_down())) {
                let at: usize = out.galley.cursor_from_pos(pos - out.galley_pos).index.into();
                let (left, right) = (place(at.saturating_sub(1)), place(at + 1));
                let near = place(at);
                if near.y_range().contains(pos.y) && (pos.x - near.min.x).abs() <= paint.size {
                    let before = at > 0 && pos.x < near.min.x && left.y_range().contains(pos.y);
                    if before || right.min.x > pos.x {
                        *over = Some((id, at - usize::from(before), out.galley.clone(), out.galley_pos));
                    }
                }
            }
            for (n, &(_, a, b)) in search.hits.iter().enumerate().filter(|h| search.open && h.1.0 == id) {
                let (start, end) = (out.galley.pos_from_cursor(CCursor::new(a)), out.galley.pos_from_cursor(CCursor::new(b)));
                let rect = Rect::from_min_max(start.min, pos2(end.max.x.max(start.min.x + 4.0), start.max.y)).translate(out.galley_pos.to_vec2());
                ui.painter().rect_filled(rect, CornerRadius::same(2), ui::with_alpha(theme.warning, if n == search.at { 0.6 } else { 0.3 }));
            }
        });
        if changed {
            book.set_source(i);
            self.edits += 1;
        }
        if self.focus.is_none() && ui.memory(|m| m.has_focus(eid)) {
            (self.selected, self.editing) = (i, true);
        }
        changed
    }

    fn outputs_cell(&mut self, ui: &mut Ui, i: usize, paint: Paint, ids: &Ids) -> Vec<Out> {
        let theme = paint.theme;
        let id = self.book.cells[i].id;
        let font = FontId::monospace(paint.size);
        let entry = self.cache.entry(id).or_default();
        let look = hash_of("", (theme.text, theme.text_dim, theme.warning, theme.error, theme.ansi, paint.size.to_bits()));
        if entry.outs_key.replace(look) != Some(look) {
            let mut old: Vec<Option<(u64, Shown)>> = std::mem::take(&mut entry.outs).into_iter().map(Some).collect();
            for (n, output) in self.book.cells[i].outputs().iter().enumerate() {
                let key = hash_of("", (output, if is_picture(output) { 0 } else { look }));
                let kept = old.get_mut(n).and_then(|slot| slot.take_if(|o| o.0 == key));
                entry.outs.push(kept.unwrap_or_else(|| (key, shown(output, theme, &font))));
            }
        }
        let limit = OUT_LINES * paint.row;
        let uid = (ids.uid, id);
        let Cache { outs, expanded, .. } = entry;
        let out_h = &mut self.spot.heights.entry(id).or_default().1;
        let found = match *out_h > limit + 1.0 && !*expanded {
            true => {
                let area = ScrollArea::vertical().id_salt(("nb_out", uid)).max_height(limit).auto_shrink([false, true]).show(ui, |ui| outputs_ui(ui, outs, theme, paint.size, uid, &self.dir));
                *out_h = area.content_size.y;
                area.inner
            }
            false => {
                let start = ui.cursor().top();
                let found = outputs_ui(ui, outs, theme, paint.size, uid, &self.dir);
                *out_h = ui.min_rect().bottom() - start;
                found
            }
        };
        if *out_h > limit + 1.0 {
            let text = if *expanded { "Limit output height" } else { "Show all output" };
            let link = ui.add(egui::Label::new(RichText::new(text).size(ui::NOTE).color(theme.accent)).sense(Sense::click()));
            if link.clicked() {
                *expanded = !*expanded;
            }
            if link.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        found
    }
}

pub fn swap_label(doc: &Doc, svg: bool) -> Option<&'static str> {
    match &doc.nb {
        Slot::On(view) if view.interactive.is_none() => Some("Reopen as Text"),
        Slot::Off(_) if doc.buf.path.as_deref().is_some_and(notebook::is_notebook) => Some("Reopen as Notebook"),
        _ => svg.then_some("Reopen as Text"),
    }
}

pub fn swap(doc: &mut Doc) -> bool {
    match &mut doc.nb {
        Slot::On(view) if view.interactive.is_none() => park(doc),
        Slot::Off(view) if doc.buf.path.as_deref().is_some_and(notebook::is_notebook) => doc.nb = view.take().map_or(Slot::Auto, Slot::On),
        _ => return false,
    }
    true
}

fn park(doc: &mut Doc) {
    if let Slot::On(mut view) = std::mem::take(&mut doc.nb) {
        view.shadow = None;
        doc.nb = Slot::Off(Some(view));
    }
}

fn is_plain(tab: &Tab) -> bool {
    tab.diff.is_none() && tab.merge.is_none() && tab.md.is_none() && tab.table.is_none()
}

pub(super) fn is_shown(doc: &Doc, tab: &Tab) -> bool {
    is_plain(tab) && matches!(&doc.nb, Slot::On(view) if view.interactive.is_none())
}

fn edits_text(cmd: &Command) -> bool {
    use Command::*;
    let fine = matches!(cmd, Undo | Redo | UndoTree | UndoGoto(_) | Cut | Copy | Paste | Find | Replace | PasteFromHistory | ToggleMacroRecording | PlayMacro | SelectAll);
    matches!(cmd.category(), "Edit" | "Selection") && !fine
}

fn folder_of(path: &Path) -> PathBuf {
    crate::workspace::current().owner_path(path).or_else(|| path.parent().map(Path::to_path_buf)).unwrap_or_default()
}

impl Editors {
    pub(super) fn poll_notebooks(&mut self, settings: &Settings, ctx: &egui::Context) {
        let env = Env::new(&self.python, &self.python_label, settings, ctx);
        for doc in self.docs.values_mut() {
            let hidden = !doc.content.is_text();
            match &mut doc.nb {
                Slot::On(view) => view.poll(&mut doc.buf, &env, hidden),
                Slot::Off(Some(view)) => view.poll(&mut doc.buf, &env, true),
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn notebook_ui(&mut self, ui: &mut Ui, g: usize, body: Rect, theme: &Theme, settings: &Settings, doc_id: u64, doc: &mut Doc, tab: &mut Tab, pending: &mut Vec<Command>) -> bool {
        if !doc.content.is_text() || !is_plain(tab) {
            return false;
        }
        if matches!(doc.nb, Slot::Auto) {
            if !doc.buf.path.as_deref().is_some_and(notebook::is_notebook) {
                return false;
            }
            let text = doc.buf.rope.to_string();
            doc.nb = match Book::parse(&text) {
                Ok(book) => {
                    let mut view = Box::new(View::new(book, doc.buf.version, text));
                    if let Some(at) = tab.reveal.take() {
                        view.reveal(doc.buf.rope.char_to_byte(at.min(doc.buf.len())));
                    }
                    Slot::On(view)
                }
                Err(error) => {
                    self.banner = Some((error, None));
                    Slot::Off(None)
                }
            };
        }
        let Slot::On(view) = &mut doc.nb else { return false };
        view.enter(g, g == self.active);
        if let Err(error) = view.sync(&doc.buf)
            && doc.share.is_none()
        {
            self.banner = Some((error, None));
            park(doc);
            return false;
        }
        let want = g == self.active && std::mem::take(&mut self.want_focus);
        let ctx = ui.ctx().clone();
        (view.caret, view.over) = (None, None);
        self.cells_before(ui, doc_id, view, &mut doc.buf, theme, settings);
        let env = Env::new(&self.python, &self.python_label, settings, &ctx);
        let pass = view.ui(ui, body, theme, &mut doc.buf, &env, want);
        if pass.focused && self.grid.os_focus && (g == self.active || !self.want_focus) {
            (self.focused, self.active) = (true, g);
        }
        if pass.pressed || !pass.cmds.is_empty() {
            self.active = g;
        }
        self.cells_after(ui, g, doc_id, view, &mut doc.buf, theme, settings, pass.changed);
        pending.extend(pass.cmds);
        self.previews.extend(pass.outs.into_iter().filter(|o| !matches!(o, Out::Reveal(_))).map(|o| (g, doc_id, o)));
        true
    }

    fn find_interactive(&self, folder: &Path) -> Option<u64> {
        self.docs.iter().find(|(_, d)| matches!(&d.nb, Slot::On(v) if v.interactive.as_deref() == Some(folder))).map(|(id, _)| *id)
    }

    fn interactive_for(&mut self, folder: &Path) -> Option<u64> {
        if let Some(id) = self.find_interactive(folder) {
            if let Some(group) = self.groups.iter_mut().find(|g| g.tabs.iter().any(|t| t.doc == id)) {
                group.active = group.tabs.iter().position(|t| t.doc == id).unwrap_or(group.active);
            }
            return Some(id);
        }
        let mut title = folder.file_name().map_or_else(|| "Interactive".to_owned(), |n| format!("Interactive - {}", n.to_string_lossy()));
        if self.text_doc(&title).is_some() {
            title = format!("Interactive - {}", folder.display());
        }
        let from = self.active.min(self.groups.len() - 1);
        self.active = self.neighbor(from, layout::Dir::Right).unwrap_or_else(|| self.split_group(from, layout::Dir::Right));
        self.open_text_as(&title, " ", None, false);
        let id = self.text_doc(&title);
        if let Some(doc) = id.and_then(|id| self.docs.get_mut(&id)) {
            doc.nb = Slot::On(Box::new(View::interactive(folder.to_path_buf())));
        }
        self.active = from;
        self.want_focus = true;
        id
    }

    fn export_notebook(&mut self, text: String, name: &str, dir: Option<&Path>) {
        let mut dialog = rfd::FileDialog::new().add_filter("Jupyter Notebook", &["ipynb"]).set_file_name(name);
        if let Some(dir) = dir {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else { return };
        match crate::wsl::write_file(&path, text.as_bytes()) {
            Ok(()) => self.open(&path),
            Err(error) => ui::notify_error(format!("{} could not be written: {error}", path.display())),
        }
    }

    fn interactive_exec(&mut self, cmd: &Command, settings: &Settings, ctx: &egui::Context) -> bool {
        use Command::*;
        if !matches!(cmd, InteractiveShow | InteractiveRunCell | InteractiveRunAbove | InteractiveRunBelow | InteractiveRunCellAndAdvance | InteractiveExport) {
            return false;
        }
        let Some((g, t)) = self.active_tab() else {
            ui::notify_info("Open a Python file with # %% cells first.");
            return true;
        };
        let id = self.groups[g].tabs[t].doc;
        if *cmd == InteractiveExport
            && let Some(Slot::On(view)) = self.docs.get_mut(&id).map(|d| &mut d.nb)
            && let Some(folder) = view.interactive.clone()
        {
            let text = view.book.text();
            self.export_notebook(text, "interactive.ipynb", Some(&folder));
            return true;
        }
        let Some(doc) = self.docs.get(&id).filter(|d| d.content.is_text() && crate::python::is_python(d.buf.path.as_deref())) else {
            ui::notify_info("Open a Python file with # %% cells first.");
            return true;
        };
        let Some(path) = doc.buf.path.clone() else { return true };
        let folder = folder_of(&path);
        let text = doc.buf.rope.to_string();
        if *cmd == InteractiveExport {
            let name = path.file_stem().map_or_else(|| "notebook".into(), |s| s.to_string_lossy().into_owned()) + ".ipynb";
            self.export_notebook(Book::from_py(&text).text(), &name, path.parent());
            return true;
        }
        if *cmd == InteractiveShow {
            let new = self.find_interactive(&folder).is_none();
            let id = self.interactive_for(&folder);
            if let Some(g) = self.groups.iter().position(|g| new && g.tabs.iter().any(|t| Some(t.doc) == id)) {
                self.active = g;
            }
            return true;
        }
        let cells = notebook::py_cells(&text);
        if cells.is_empty() {
            ui::notify_info("This file has no # %% cell markers.");
            return true;
        }
        let sel = self.groups[g].tabs[t].sels.first().copied().unwrap_or(Sel::caret(0));
        let current = cells.iter().rposition(|c| c.start <= doc.buf.line_of(sel.head));
        let source = |c: &notebook::PyCell| (c.kind, notebook::py_source(&text, c.start + 1, c.end, c.kind));
        let chosen: Vec<(Kind, String)> = match cmd {
            InteractiveRunCell | InteractiveRunCellAndAdvance if !sel.is_empty() => vec![(Kind::Code, doc.buf.text_of(sel.start(), sel.end()))],
            InteractiveRunCell | InteractiveRunCellAndAdvance => current.map(|i| vec![source(&cells[i])]).unwrap_or_default(),
            InteractiveRunAbove => {
                let first = current.map(|_| (Kind::Code, notebook::py_source(&text, 0, cells[0].start, Kind::Code)));
                first.into_iter().chain(cells[..current.unwrap_or(0)].iter().map(source)).collect()
            }
            _ => cells[current.unwrap_or(0)..].iter().map(source).collect(),
        };
        if *cmd == InteractiveRunCellAndAdvance
            && sel.is_empty()
            && let Some(doc) = self.docs.get_mut(&id)
        {
            let tab = &mut self.groups[g].tabs[t];
            match cells.get(current.map_or(0, |i| i + 1)) {
                Some(cell) => tab.sels = vec![Sel::caret(doc.buf.line_start((cell.start + 1).min(doc.buf.lines() - 1)))],
                None => {
                    let end = doc.buf.len();
                    let gap = if text.ends_with('\n') { "\n# %%\n" } else { "\n\n# %%\n" };
                    doc.buf.apply(&mut tab.sels, vec![(end, end, gap.to_owned())], Edit::Other, After::Carets);
                }
            }
            tab.reveal = tab.sels.first().map(|s| s.head);
        }
        if chosen.is_empty() {
            return true;
        }
        let Some(target) = self.interactive_for(&folder) else { return true };
        let env = Env::new(&self.python, &self.python_label, settings, ctx);
        if let Some(Slot::On(view)) = self.docs.get_mut(&target).map(|d| &mut d.nb) {
            view.submit(chosen, &env);
        }
        true
    }

    pub(super) fn notebook_exec(&mut self, cmd: &Command, settings: &Settings, ctx: &egui::Context) -> bool {
        use Command::*;
        if self.interactive_exec(cmd, settings, ctx) {
            return true;
        }
        let notebook = cmd.category() == "Notebook";
        if !(notebook || matches!(cmd, Find | Replace | GoTo(..)) || edits_text(cmd)) || (matches!(cmd, GoTo(..)) && self.intel.cell_jump.is_some()) {
            return false;
        }
        let Some((g, t)) = self.active_tab() else { return notebook };
        let id = self.groups[g].tabs[t].doc;
        let plain = is_plain(&self.groups[g].tabs[t]);
        let target = match self.docs.get(&id).map(|d| (&d.nb, d.buf.path.as_deref())) {
            Some((Slot::On(_), _)) if plain => Some(id),
            Some((_, path)) if matches!(cmd, NotebookInterrupt | NotebookRestart | NotebookClearAllOutputs) && crate::python::is_python(path) => {
                path.map(folder_of).and_then(|f| self.find_interactive(&f))
            }
            _ => None,
        };
        let Some(target) = target else {
            if notebook {
                ui::notify_info("Open a notebook (.ipynb) or an interactive window to use this command.");
            }
            return notebook;
        };
        let env = Env::new(&self.python, &self.python_label, settings, ctx);
        if let Some(doc) = self.docs.get_mut(&target)
            && let Slot::On(view) = &mut doc.nb
        {
            if target == id {
                view.enter(g, true);
            }
            match cmd {
                GoTo(line, column) => {
                    let line = line.clamp(&1, &doc.buf.lines()) - 1;
                    let at = doc.buf.line_start(line) + (column.max(&1) - 1).min(doc.buf.line_len(line));
                    if view.sync(&doc.buf).is_ok() && view.interactive.is_none() {
                        view.reveal(doc.buf.rope.char_to_byte(at));
                    }
                }
                PasteText(text) => view.insert(&mut doc.buf, text),
                _ if edits_text(cmd) => ui::notify_info(format!("{} does not work in notebook cells. Reopen the notebook as text to use it.", cmd.label())),
                _ => view.exec(cmd, &mut doc.buf, &env),
            }
        }
        true
    }

    pub(super) fn shown_notebook(&mut self) -> Option<(&mut View, &mut Document)> {
        let (g, t) = self.active_tab()?;
        let tab = &self.groups[g].tabs[t];
        let doc = self.docs.get_mut(&tab.doc).filter(|_| is_plain(tab))?;
        match &mut doc.nb {
            Slot::On(view) => Some((view, &mut doc.buf)),
            _ => None,
        }
    }

    pub(super) fn notebook_insert(&mut self, text: &str) -> bool {
        let found = self.shown_notebook().map(|(view, buf)| view.insert(buf, text)).is_some();
        self.want_focus |= found;
        found
    }

    pub fn interactive_folder(&self) -> Option<PathBuf> {
        match &self.active_view()?.1.nb {
            Slot::On(view) => view.interactive.clone(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Git;

    fn frame(ctx: &egui::Context, editors: &mut Editors) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0))), focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), &Settings::default(), &Git::new(), &mut vec![]));
        out.textures_delta.clear();
    }

    fn play(ctx: &egui::Context, editors: &mut Editors, mut events: Vec<Event>) -> Duration {
        let modifiers = events.iter().find_map(|e| if let Event::Key { modifiers, .. } = e { Some(*modifiers) } else { None }).unwrap_or_default();
        if !events.is_empty() {
            events.insert(0, Event::ModifiersChanged(modifiers));
        }
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0))), focused: true, events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), &Settings::default(), &Git::new(), &mut vec![]));
        out.textures_delta.clear();
        out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or(Duration::MAX)
    }

    fn press(ctx: &egui::Context, editors: &mut Editors, modifiers: Modifiers, key: Key) {
        for pressed in [true, false] {
            play(ctx, editors, vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
        }
        play(ctx, editors, vec![]);
    }

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn book_of(cells: &[(Kind, &str)]) -> Book {
        let mut book = Book::empty();
        for (kind, source) in cells {
            book.insert(usize::MAX, *kind, source);
        }
        book
    }

    fn opened(name: &str, text: &str) -> (Folder, PathBuf, egui::Context, Editors) {
        let dir = std::env::temp_dir().join(format!("halo-notebook-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.ipynb");
        std::fs::write(&path, text).unwrap();
        let (ctx, mut editors) = (egui::Context::default(), Editors::new());
        editors.open(&path);
        editors.finish_loads();
        for _ in 0..3 {
            play(&ctx, &mut editors, vec![]);
        }
        (Folder(dir), path, ctx, editors)
    }

    fn sources(editors: &mut Editors) -> Vec<String> {
        view(editors).book.cells.iter().map(|c| c.source.clone()).collect()
    }

    #[test]
    fn output_lands_in_its_cell_after_the_text_changed_outside() {
        let (ctx, settings, python, label) = (egui::Context::default(), Settings::default(), None, None);
        let env = Env::new(&python, &label, &settings, &ctx);
        for shared_end in [false, true] {
            let mut book = book_of(&[(Kind::Markdown, &"long text ".repeat(40)), (Kind::Code, "print(1)"), (Kind::Code, "print(2)")]);
            let text = book.text();
            let mut buf = Document::from_text(&text, "a.ipynb".to_owned());
            let mut view = View::new(book, buf.version, text.clone());
            let id = view.book.cells[1].id;
            view.running = Some(id);
            view.queue.push_back(view.book.cells[2].id);
            view.book.stream(1, "stdout", "early\n");
            view.touched(1);
            let mut outside = Book::parse(&text).unwrap();
            outside.cells[0].source = if shared_end { "short".into() } else { "longer ".repeat(90) };
            outside.set_source(0);
            let all = (0, buf.len(), outside.text());
            buf.apply(&mut vec![Sel::caret(0)], vec![all], Edit::Other, After::Map);
            view.book.stream(1, "stdout", "late\n");
            view.touched(1);
            view.poll(&mut buf, &env, false);
            view.running = None;
            view.queue.clear();
            view.poll(&mut buf, &env, false);
            let after = Book::parse(&buf.rope.to_string()).expect("the file is still a notebook");
            assert_eq!(after.cells[0].source, outside.cells[0].source);
            assert_eq!(after.cells[1].outputs()[0]["text"], serde_json::json!(["early\n", "late\n"]));
            assert_eq!(view.book.cells[1].id, id);
        }
    }

    #[test]
    fn a_text_that_is_not_valid_for_a_moment_keeps_the_view_and_the_queue() {
        let (_dir, path, ctx, mut editors) = opened("broken", &book_of(&[(Kind::Code, "a = 1"), (Kind::Code, "b = 2")]).text());
        let id = editors.find_doc(&path).unwrap();
        let (good, last) = (editors.docs[&id].buf.rope.to_string(), view(&mut editors).book.cells[1].id);
        view(&mut editors).running = Some(last);
        view(&mut editors).queue.push_back(last);
        editors.share_load(1, &path, 1 << 20).unwrap();
        let put = |editors: &mut Editors, text: String| {
            let buf = &mut editors.docs.get_mut(&id).unwrap().buf;
            let all = (0, buf.len(), text);
            buf.apply(&mut vec![Sel::caret(0)], vec![all], Edit::Other, After::Map);
        };
        put(&mut editors, good.replace("a = 1", "a = \"1"));
        play(&ctx, &mut editors, vec![]);
        assert!(view(&mut editors).bad.is_some());
        editors.exec(&Command::NotebookDeleteCell, &Settings::default(), &ctx);
        assert_eq!(sources(&mut editors), ["a = 1", "b = 2"]);
        put(&mut editors, good.replace("a = 1", "a = 12"));
        play(&ctx, &mut editors, vec![]);
        assert_eq!(sources(&mut editors), ["a = 12", "b = 2"]);
        let v = view(&mut editors);
        assert!(v.bad.is_none() && v.running == Some(last) && v.queue == [last] && v.book.cells[1].id == last);

        editors.docs.get_mut(&id).unwrap().share = None;
        put(&mut editors, "{ not json".into());
        play(&ctx, &mut editors, vec![]);
        assert!(matches!(&editors.docs[&id].nb, Slot::Off(Some(v)) if v.running == Some(last)), "the text opens and the run is kept");
        put(&mut editors, good);
        assert!(swap(editors.docs.get_mut(&id).unwrap()));
        play(&ctx, &mut editors, vec![]);
        assert_eq!(view(&mut editors).running, Some(last));
    }

    #[test]
    fn reopening_as_text_keeps_the_run_and_its_output() {
        let (_dir, path, ctx, mut editors) = opened("swap", &book_of(&[(Kind::Code, "a = 1")]).text());
        let id = editors.find_doc(&path).unwrap();
        let cell = view(&mut editors).book.cells[0].id;
        let v = view(&mut editors);
        v.running = Some(cell);
        v.book.stream(0, "stdout", "kept\n");
        v.touched(0);
        assert!(swap(editors.docs.get_mut(&id).unwrap()));
        play(&ctx, &mut editors, vec![]);
        assert!(!editors.docs[&id].buf.rope.to_string().contains("kept"), "the text someone may be editing is left alone");
        assert!(swap(editors.docs.get_mut(&id).unwrap()));
        play(&ctx, &mut editors, vec![]);
        assert_eq!(view(&mut editors).running, Some(cell));
        view(&mut editors).running = None;
        play(&ctx, &mut editors, vec![]);
        assert!(editors.docs[&id].buf.rope.to_string().contains("kept"));
    }

    #[test]
    fn a_split_editor_types_once_and_settles() {
        let (_dir, path, ctx, mut editors) = opened("split", &book_of(&[(Kind::Code, &"word ".repeat(60)), (Kind::Code, "")]).text());
        let id = editors.find_doc(&path).unwrap();
        for dir in [layout::Dir::Right, layout::Dir::Right] {
            editors.split_group(0, dir);
        }
        for g in [1, 2] {
            editors.active = g;
            editors.show_doc(id, false);
        }
        view(&mut editors).select(1);
        let cell = view(&mut editors).book.cells[1].id;
        (view(&mut editors).editing, view(&mut editors).focus) = (true, Some(Target::Cell(cell, None)));
        let mut wait = Duration::ZERO;
        for _ in 0..30 {
            wait = play(&ctx, &mut editors, vec![]);
        }
        assert!(wait > Duration::ZERO, "different widths do not repaint for ever");
        play(&ctx, &mut editors, vec![Event::Text("7".into())]);
        play(&ctx, &mut editors, vec![]);
        assert_eq!(sources(&mut editors)[1], "7");
        press(&ctx, &mut editors, Modifiers::NONE, Key::Enter);
        assert_eq!(sources(&mut editors)[1], "7\n");
        assert_eq!(editors.active, 2);
    }

    #[test]
    fn enter_in_find_steps_and_changes_nothing() {
        let (_dir, path, ctx, mut editors) = opened("find", &book_of(&[(Kind::Code, "İstanbul = one"), (Kind::Code, "two = one")]).text());
        let id = editors.find_doc(&path).unwrap();
        let before = editors.docs[&id].buf.rope.to_string();
        editors.exec(&Command::Find, &Settings::default(), &ctx);
        play(&ctx, &mut editors, vec![]);
        play(&ctx, &mut editors, vec![Event::Text("ONE".into())]);
        play(&ctx, &mut editors, vec![]);
        let ids: Vec<u64> = view(&mut editors).book.cells.iter().map(|c| c.id).collect();
        assert_eq!(view(&mut editors).search.hits, [(ids[0], 11, 14), (ids[1], 6, 9)]);
        for at in [1, 0, 1] {
            press(&ctx, &mut editors, Modifiers::NONE, Key::Enter);
            assert_eq!((view(&mut editors).search.at, view(&mut editors).selected), (at, at));
        }
        press(&ctx, &mut editors, Modifiers::SHIFT, Key::Enter);
        assert_eq!(view(&mut editors).search.at, 0);
        assert_eq!(editors.docs[&id].buf.rope.to_string(), before);
        assert!(view(&mut editors).kernel.is_none() && view(&mut editors).queue.is_empty());
    }

    #[test]
    fn holding_d_deletes_nothing_and_two_presses_delete_one_cell() {
        let (_dir, _path, ctx, mut editors) = opened("keys", &book_of(&[(Kind::Code, "a"), (Kind::Code, "b"), (Kind::Code, "c")]).text());
        let down = |repeat| Event::Key { key: Key::D, physical_key: None, pressed: true, repeat, modifiers: Modifiers::NONE };
        for n in 0..6 {
            play(&ctx, &mut editors, vec![down(n > 0)]);
        }
        play(&ctx, &mut editors, vec![Event::Key { key: Key::D, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }]);
        press(&ctx, &mut editors, Modifiers::NONE, Key::ArrowDown);
        press(&ctx, &mut editors, Modifiers::NONE, Key::D);
        assert_eq!(sources(&mut editors), ["a", "b", "c"]);
        press(&ctx, &mut editors, Modifiers::NONE, Key::D);
        assert_eq!(sources(&mut editors), ["a", "c"]);
    }

    #[test]
    fn arrow_down_enters_a_rendered_markdown_cell() {
        let (_dir, _path, ctx, mut editors) = opened("arrows", &book_of(&[(Kind::Code, "a"), (Kind::Markdown, "b")]).text());
        press(&ctx, &mut editors, Modifiers::NONE, Key::Enter);
        press(&ctx, &mut editors, Modifiers::NONE, Key::ArrowDown);
        play(&ctx, &mut editors, vec![Event::Text("x".into())]);
        play(&ctx, &mut editors, vec![]);
        assert_eq!(sources(&mut editors), ["a", "xb"]);
    }

    #[test]
    fn text_commands_leave_the_hidden_file_alone_and_pasted_text_goes_to_the_cell() {
        let (_dir, path, ctx, mut editors) = opened("commands", &book_of(&[(Kind::Code, "a"), (Kind::Code, "b")]).text());
        let id = editors.find_doc(&path).unwrap();
        let (before, settings) = (editors.docs[&id].buf.rope.to_string(), Settings::default());
        for cmd in [Command::ToggleComment, Command::DeleteLine, Command::SortLinesAscending, Command::MoveLineDown, Command::TransformToUppercase] {
            assert!(editors.exec(&cmd, &settings, &ctx));
        }
        assert_eq!(editors.docs[&id].buf.rope.to_string(), before);
        press(&ctx, &mut editors, Modifiers::NONE, Key::Enter);
        play(&ctx, &mut editors, vec![Event::Text("=".into())]);
        play(&ctx, &mut editors, vec![]);
        editors.exec(&Command::PasteText("1\r\n2".into()), &settings, &ctx);
        play(&ctx, &mut editors, vec![]);
        play(&ctx, &mut editors, vec![Event::Text("3".into())]);
        let first = sources(&mut editors).remove(0);
        assert!(["a=1\n23", "=1\n23a"].contains(&first.as_str()), "{first:?}");
        assert!(editors.chat_insert("!") && sources(&mut editors)[0].contains("3!"));
    }

    #[test]
    fn a_line_of_the_file_opens_its_cell() {
        let (_dir, path, ctx, mut editors) = opened("goto", &book_of(&[(Kind::Code, "a"), (Kind::Markdown, "one\ntwo words"), (Kind::Code, "z")]).text());
        let id = editors.find_doc(&path).unwrap();
        let text = editors.docs[&id].buf.rope.to_string();
        let line = text.lines().position(|l| l.contains("two words")).unwrap();
        let column = text.lines().nth(line).unwrap().find("words").unwrap();
        editors.exec(&Command::GoTo(line + 1, column + 1), &Settings::default(), &ctx);
        play(&ctx, &mut editors, vec![]);
        play(&ctx, &mut editors, vec![Event::Text("x".into())]);
        assert_eq!(sources(&mut editors)[1], "one\ntwo xwords");

        let mut fresh = Editors::new();
        fresh.open(&path);
        fresh.exec(&Command::GoTo(line + 1, column + 1), &Settings::default(), &ctx);
        fresh.finish_loads();
        play(&egui::Context::default(), &mut fresh, vec![]);
        assert_eq!(view(&mut fresh).selected, 1);
    }

    #[test]
    fn an_empty_file_is_an_empty_notebook() {
        let (_dir, path, ctx, mut editors) = opened("empty", "");
        editors.exec(&Command::NotebookInsertBelow, &Settings::default(), &ctx);
        play(&ctx, &mut editors, vec![]);
        let id = editors.find_doc(&path).unwrap();
        assert_eq!(Book::parse(&editors.docs[&id].buf.rope.to_string()).unwrap().cells.len(), 1);
    }

    #[test]
    fn typing_undoes_in_steps() {
        let mut book = book_of(&[(Kind::Code, "")]);
        let text = book.text();
        let mut buf = Document::from_text(&text, "a.ipynb".to_owned());
        let mut view = View::new(book, buf.version, text);
        let id = view.book.cells[0].id;
        for source in ["a", "ab", "ab\n", "ab\nc", "ab\ncd", "Xab\ncd", "XYab\ncd"] {
            view.book.cells[0].source = source.into();
            view.book.set_source(0);
            view.edit(&mut buf, Some(id));
        }
        let mut seen = vec![];
        while buf.undo(&mut view.sels) {
            view.sync(&buf).unwrap();
            seen.push(view.book.cells[0].source.clone());
        }
        assert_eq!(seen, ["ab\ncd", "ab\n", "ab", ""]);
    }

    #[test]
    fn output_pictures_stay_while_text_grows_and_text_follows_the_theme() {
        let mut book = book_of(&[(Kind::Code, "x")]);
        book.add_output(0, serde_json::json!({"output_type": "display_data", "data": {"image/png": "AAAA"}, "metadata": {}}));
        book.stream(0, "stdout", "one\n");
        let (_dir, _path, ctx, mut editors) = opened("outputs", &book.text());
        let (cell, ids) = (view(&mut editors).book.cells[0].id, view(&mut editors).ids());
        let waiting = |editors: &mut Editors| matches!(view(editors).cache[&cell].outs[0].1, Shown::Image(Img::Waiting(_)));
        assert!(!waiting(&mut editors));
        let key = view(&mut editors).cache[&cell].outs[0].0;
        view(&mut editors).book.stream(0, "stdout", "two\n");
        view(&mut editors).touched(0);
        let light = Theme::light();
        let draw = |editors: &mut Editors, theme: &Theme| {
            let paint = Paint { theme, size: 13.0, row: 16.0, width: 500.0, read_only: false, language: "python" };
            ctx.run_ui(Default::default(), |ui| drop(view(editors).outputs_cell(ui, 0, paint, &ids))).textures_delta.clear();
            let outs = &view(editors).cache[&cell].outs;
            assert!(outs[0].0 == key && !matches!(outs[0].1, Shown::Image(Img::Waiting(_))));
            let Shown::Text(job) = &outs[1].1 else { panic!("no text") };
            (job.text.clone(), job.sections[0].format.color)
        };
        assert_eq!(draw(&mut editors, &Theme::dark()), ("one\ntwo\n".to_owned(), Theme::dark().text));
        assert_eq!(draw(&mut editors, &light).1, light.text);
    }

    #[test]
    fn a_cell_turned_into_markdown_gets_no_output() {
        let (ctx, settings, python, label) = (egui::Context::default(), Settings::default(), None, None);
        let env = Env::new(&python, &label, &settings, &ctx);
        let mut book = book_of(&[(Kind::Code, "a"), (Kind::Code, "b")]);
        let text = book.text();
        let mut buf = Document::from_text(&text, "a.ipynb".to_owned());
        let mut view = View::new(book, buf.version, text);
        view.queue.push_back(view.book.cells[1].id);
        view.selected = 1;
        view.exec(&Command::NotebookToMarkdown, &mut buf, &env);
        view.poll(&mut buf, &env, false);
        assert!(view.kernel.is_none() && view.running.is_none() && view.queue.is_empty());
        assert!(!buf.rope.to_string().contains("\"outputs\": [],\n   \"source\": [\n    \"b"));
    }

    #[test]
    fn interactive_windows_of_folders_with_one_name_stay_apart() {
        let root = std::env::temp_dir();
        let (a, b) = (root.join("a").join("src"), root.join("b").join("src"));
        let mut editors = Editors::new();
        let first = editors.interactive_for(&a);
        let second = editors.interactive_for(&b);
        assert!(first.is_some() && second.is_some() && first != second);
        assert_eq!((editors.interactive_for(&a), editors.interactive_for(&b)), (first, second));
        let g = editors.groups.iter().position(|g| g.tabs.iter().any(|t| Some(t.doc) == second)).unwrap();
        editors.groups[g].active = editors.groups[g].tabs.iter().position(|t| Some(t.doc) == second).unwrap();
        editors.active = g;
        assert_eq!(editors.interactive_folder(), Some(b));
    }

    #[test]
    fn running_cells_of_a_file_keeps_the_caret_in_the_file() {
        let dir = Folder(std::env::temp_dir().join(format!("halo-notebook-percent-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join("a.txt");
        std::fs::write(&path, "import os\n# %%\none = 1\n# %%\ntwo = 2\n").unwrap();
        let (ctx, settings, mut editors) = (egui::Context::default(), Settings::default(), Editors::new());
        editors.open(&path);
        editors.finish_loads();
        play(&ctx, &mut editors, vec![]);
        let id = editors.find_doc(&path).unwrap();
        assert!(editors.docs[&id].cells.1.is_empty());
        editors.docs.get_mut(&id).unwrap().buf.path = Some(dir.0.join("a.py"));
        play(&ctx, &mut editors, vec![]);
        assert_eq!(editors.docs[&id].cells.1, [1, 3], "the rows follow the new name");
        editors.exec(&Command::GoTo(5, 1), &settings, &ctx);
        editors.exec(&Command::InteractiveRunAbove, &settings, &ctx);
        for _ in 0..3 {
            play(&ctx, &mut editors, vec![]);
        }
        assert_eq!(sources(&mut editors), ["import os", "one = 1"]);
        assert!(editors.active_path().is_some_and(|p| p.ends_with("a.py")) && editors.active == 0);
        assert!(view(&mut editors).edits > 0);
        editors.exec(&Command::InteractiveShow, &settings, &ctx);
        assert_eq!(editors.active, 0);
    }

    fn view(editors: &mut Editors) -> &mut View {
        editors
            .docs
            .values_mut()
            .find_map(|d| match &mut d.nb {
                Slot::On(view) => Some(view.as_mut()),
                _ => None,
            })
            .expect("a notebook view")
    }

    #[test]
    fn a_large_notebook_lays_out_only_visible_cells_and_cell_edits_undo() {
        let dir = std::env::temp_dir().join(format!("halo-notebook-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.ipynb");
        let mut book = Book::empty();
        for n in 0..3000 {
            let i = book.insert(usize::MAX, if n % 3 == 0 { Kind::Markdown } else { Kind::Code }, &format!("value_{n} = {n}\nprint(value_{n})"));
            if n % 3 == 1 {
                book.stream(i, "stdout", &"line of output\n".repeat(40));
            }
        }
        let text = book.text();
        std::fs::write(&path, &text).unwrap();
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        for _ in 0..3 {
            frame(&ctx, &mut editors);
        }
        let drawn = view(&mut editors).drawn;
        assert!(drawn > 0 && drawn < 40, "drew {drawn} cells");
        assert_eq!(view(&mut editors).book.cells.len(), 3000);

        let id = editors.find_doc(&path).unwrap();
        editors.exec(&Command::NotebookInsertBelow, &settings, &ctx);
        frame(&ctx, &mut editors);
        assert_eq!(view(&mut editors).book.cells.len(), 3001);
        let changed = editors.docs[&id].buf.rope.to_string();
        assert!(editors.docs[&id].buf.is_dirty() && changed.len() > text.len() && changed.len() < text.len() + 200);
        editors.exec(&Command::NotebookDeleteCell, &settings, &ctx);
        frame(&ctx, &mut editors);
        assert_eq!(editors.docs[&id].buf.rope.to_string(), text);
        editors.exec(&Command::Undo, &settings, &ctx);
        frame(&ctx, &mut editors);
        assert_eq!(view(&mut editors).book.cells.len(), 3001);
        editors.exec(&Command::Undo, &settings, &ctx);
        frame(&ctx, &mut editors);
        assert_eq!(view(&mut editors).book.cells.len(), 3000);
        assert!(!editors.docs[&id].buf.is_dirty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_half_typed_guest_edit_keeps_the_notebook_open_but_locked() {
        use crate::live_share::ot::{Op, Part};
        let dir = std::env::temp_dir().join(format!("halo-notebook-share-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.ipynb");
        let mut book = Book::empty();
        book.insert(usize::MAX, Kind::Code, "one = 1");
        std::fs::write(&path, book.text()).unwrap();
        let (ctx, settings, mut editors) = (egui::Context::default(), Settings::default(), Editors::new());
        editors.open(&path);
        editors.finish_loads();
        let text = editors.share_load(1, &path, 1 << 20).unwrap().unwrap().0;
        frame(&ctx, &mut editors);
        let (uid, cells) = (view(&mut editors).uid, view(&mut editors).book.cells.len());
        let typed = format!("{{\"{text}");
        let op = Op(vec![Part::R(0), Part::I("{\"".into()), Part::R(text.chars().count())]).normalized();
        editors.share_apply(1, Some(&op), &ropey::Rope::from_str(&typed));
        frame(&ctx, &mut editors);
        assert_eq!((view(&mut editors).uid, view(&mut editors).book.cells.len()), (uid, cells));
        editors.exec(&Command::NotebookInsertBelow, &settings, &ctx);
        frame(&ctx, &mut editors);
        assert_eq!(editors.share_text(1), typed);
        let back = Op(vec![Part::D(2), Part::R(text.chars().count())]);
        editors.share_apply(1, Some(&back), &ropey::Rope::from_str(&text));
        frame(&ctx, &mut editors);
        assert_eq!(view(&mut editors).uid, uid);
        editors.exec(&Command::NotebookInsertBelow, &settings, &ctx);
        frame(&ctx, &mut editors);
        assert!(editors.share_text(1).len() > text.len());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn python_ready() -> bool {
        let Ok(program) = crate::kernel::program(None, &std::env::temp_dir()) else { return false };
        std::process::Command::new(program).args(["-c", "import sys; print(sys.version_info[0])"]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "3")
    }

    fn settle(view: &mut View, buf: &mut Document, env: &Env) {
        for _ in 0..3000 {
            view.poll(buf, env, false);
            if view.queue.is_empty() && view.running.is_none() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the cells did not finish");
    }

    #[test]
    fn running_cells_fills_outputs_counts_and_stops_after_an_error() {
        if !python_ready() {
            eprintln!("python not found, notebook run test skipped");
            return;
        }
        let mut book = Book::empty();
        for source in ["print('a')\n1 + 1", "raise ValueError('boom')", "print('skipped')"] {
            book.insert(usize::MAX, Kind::Code, source);
        }
        let text = book.text();
        let mut buf = Document::from_text(&text, "run.ipynb".to_owned());
        let mut view = View::new(book, buf.version, text);
        view.dir = std::env::temp_dir();
        let (ctx, settings, python, label) = (egui::Context::default(), Settings::default(), None, None);
        let env = Env::new(&python, &label, &settings, &ctx);
        assert!(view.kernel.is_none());
        view.run(0..3, &env);
        settle(&mut view, &mut buf, &env);
        let cells = &view.book.cells;
        let kinds: Vec<&str> = cells[0].outputs().iter().filter_map(|o| o["output_type"].as_str()).collect();
        assert_eq!(kinds, ["stream", "execute_result"]);
        assert_eq!(notebook::joined(&cells[0].outputs()[0]["text"]), "a\n");
        assert_eq!(notebook::joined(&cells[0].outputs()[1]["data"]["text/plain"]), "2");
        assert_eq!((cells[0].count(), cells[1].count()), (Some(1), Some(2)));
        assert_eq!(cells[1].outputs()[0]["ename"], "ValueError");
        assert!(cells[2].outputs().is_empty() && cells[2].count().is_none());
        assert_eq!(buf.rope.to_string(), view.book.text());
        assert!(buf.is_dirty());
        view.restart();
        assert!(view.kernel.is_none());
    }

    #[test]
    fn the_interactive_window_keeps_one_process_and_only_python_runs() {
        if !python_ready() {
            eprintln!("python not found, interactive test skipped");
            return;
        }
        let dir = std::env::temp_dir();
        let mut view = View::interactive(dir.clone());
        let mut buf = Document::from_text(" ", "Interactive".to_owned());
        buf.read_only = true;
        let (ctx, settings, python, label) = (egui::Context::default(), Settings::default(), None, None);
        let env = Env::new(&python, &label, &settings, &ctx);
        view.submit(vec![(Kind::Code, "x = 20".into()), (Kind::Markdown, "# note".into()), (Kind::Code, "  ".into()), (Kind::Code, "x + 1".into())], &env);
        settle(&mut view, &mut buf, &env);
        assert_eq!(view.book.cells.len(), 3);
        assert_eq!(notebook::joined(&view.book.cells[2].outputs()[0]["data"]["text/plain"]), "21");
        assert_eq!(buf.rope.to_string(), " ");

        let mut other = Book::parse("{\"cells\": [{\"cell_type\": \"code\", \"execution_count\": null, \"metadata\": {}, \"outputs\": [], \"source\": \"1\"}], \"metadata\": {\"kernelspec\": {\"language\": \"julia\"}}, \"nbformat\": 4, \"nbformat_minor\": 2}").ok().unwrap();
        assert_eq!(other.language(), "julia");
        let text = other.text();
        let mut julia = View::new(other, 0, text);
        julia.run(0..1, &env);
        assert!(julia.queue.is_empty() && julia.kernel.is_none() && julia.running.is_none());
    }

    #[test]
    fn outputs_are_shown_by_kind_and_long_text_is_capped() {
        let (theme, font) = (Theme::dark(), FontId::monospace(13.0));
        let png = serde_json::json!({"output_type": "display_data", "data": {"image/png": "AAAA", "text/plain": ["fig"]}, "metadata": {}});
        let md = serde_json::json!({"output_type": "execute_result", "data": {"text/markdown": ["**x**"]}, "execution_count": 1, "metadata": {}});
        let html = serde_json::json!({"output_type": "display_data", "data": {"text/html": ["<b>x</b>"], "text/plain": ["bold"]}, "metadata": {}});
        let odd = serde_json::json!({"output_type": "display_data", "data": {"application/vnd.x": {}}, "metadata": {}});
        assert!(matches!(shown(&png, &theme, &font), Shown::Image(Img::Waiting(text)) if text == "AAAA"));
        assert!(matches!(shown(&md, &theme, &font), Shown::Markdown(_)));
        assert!(matches!(shown(&html, &theme, &font), Shown::Text(job) if job.text == "bold"));
        assert!(matches!(shown(&odd, &theme, &font), Shown::Text(job) if job.text.contains("application/vnd.x")));
        let long = "x".repeat(MAX_TEXT + 10);
        let kept = capped(long);
        assert!(kept.len() < MAX_TEXT + 100 && kept.ends_with("stays in the file)"));
        assert_eq!(tail("héllo wörld", 5), "örld");
        assert!(tail("ab", 10) == "ab");
    }

    #[test]
    fn ansi_colours_and_escapes_are_parsed() {
        let theme = Theme::dark();
        let job = ansi_job("a\u{1b}[31mred\u{1b}[0m\u{1b}]0;title\u{7}b\u{1b}[38;5;196mx\u{1b}[48;2;1;2;3my", &theme, &FontId::monospace(13.0), theme.text);
        assert_eq!(job.text, "aredbxy");
        assert_eq!(job.sections[1].format.color, theme.ansi[1]);
        assert_eq!(job.sections[2].format.color, theme.text);
        assert_eq!(job.sections[4].format.background, Color32::from_rgb(1, 2, 3));
    }
}
