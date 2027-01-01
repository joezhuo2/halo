use super::buffer::{After, Document, Kind as Edit, Sel};
use super::image_view;
use super::markdown::{self, MdTab, Out};
use super::notebook::{self, Book, Kind};
use super::{Doc, Editors, layout};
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
use std::collections::{HashMap, VecDeque};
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
    Off,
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
    height: f32,
    code: Option<(u64, Spans)>,
    md: Option<(u64, Box<MdTab>)>,
    outs: Option<Vec<Shown>>,
    out_h: f32,
    expanded: bool,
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
    scroll_to: Option<f32>,
    seen: Rect,
    search: Search,
    input: String,
    typed: Option<u64>,
    sels: Vec<Sel>,
    keys: Option<(Key, f64)>,
    pub(super) focus: Option<Target>,
    clicked: Option<Command>,
    pub(super) had_focus: bool,
    batch: Option<(usize, usize)>,
    pending: bool,
    flushed: f64,
    pub(super) edits: u64,
    orphan: String,
    shared: bool,
    broken: u64,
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
    let text = |t: String, color| Shown::Text(Arc::new(ansi_job(&capped(t), theme, font, color)));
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
        Some("execute_result" | "display_data") if !data["image/png"].is_null() || !data["image/jpeg"].is_null() => {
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

fn estimate(cell: &notebook::Cell, row: f32) -> f32 {
    let lines = cell.source.matches('\n').count() as f32 + 1.0;
    let scale = if cell.kind == Kind::Markdown { 1.4 } else { 1.0 };
    let outs: f32 = cell
        .outputs()
        .iter()
        .map(|o| match o["output_type"].as_str() {
            Some("stream") => o["text"].as_array().map_or(1, Vec::len) as f32 * row,
            Some("error") => o["traceback"].as_array().map_or(1, Vec::len) as f32 * row * 2.0,
            _ if !o["data"]["image/png"].is_null() || !o["data"]["image/jpeg"].is_null() => 260.0,
            _ => o["data"]["text/plain"].as_array().map_or(1, Vec::len) as f32 * row,
        })
        .sum();
    lines * row * scale + 30.0 + outs.min(OUT_LINES * row + 30.0)
}

fn decode(text: String, ctx: &egui::Context) -> Receiver<Decoded> {
    let (tx, rx) = channel();
    let wake = ctx.clone();
    std::thread::spawn(move || {
        let bytes = crate::debug::base64(&text).ok_or_else(|| "The image data is not valid base64.".to_owned());
        let _ = tx.send(bytes.and_then(|b| image_view::decode_bytes(&b, false)));
        wake.request_repaint();
    });
    rx
}

fn outputs_ui(ui: &mut Ui, outs: &mut [Shown], theme: &Theme, size: f32, uid: (u64, u64)) -> Vec<Out> {
    let mut found = vec![];
    for (n, out) in outs.iter_mut().enumerate() {
        match out {
            Shown::Text(job) => {
                ui.add(egui::Label::new(egui::WidgetText::LayoutJob(job.clone())).selectable(true).wrap());
            }
            Shown::Markdown(md) => {
                ui.push_id((uid, n), |ui| found.extend(md.cell_ui(ui, theme, size, Path::new(""))));
            }
            Shown::Image(img) => {
                if let Img::Waiting(text) = img {
                    *img = Img::Loading(decode(std::mem::take(text), ui.ctx()));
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
            scroll_to: None,
            seen: Rect::NOTHING,
            search: Search::default(),
            input: String::new(),
            typed: None,
            sels: vec![Sel::caret(0)],
            keys: None,
            focus: None,
            clicked: None,
            had_focus: false,
            batch: None,
            pending: false,
            flushed: 0.0,
            edits: 0,
            orphan: String::new(),
            shared: false,
            broken: 0,
            #[cfg(test)]
            drawn: 0,
        }
    }

    pub fn interactive(folder: PathBuf) -> Self {
        Self { dir: folder.clone(), interactive: Some(folder), focus: Some(Target::Input), ..Self::new(Book::empty(), 0, String::new()) }
    }

    pub(super) fn index(&self, id: u64) -> Option<usize> {
        self.book.cells.iter().position(|c| c.id == id)
    }

    fn folder(&self) -> PathBuf {
        self.interactive.clone().or_else(|| crate::workspace::current().owner_path(&self.dir)).unwrap_or_else(|| self.dir.clone())
    }

    fn stuck(&self, buf: &Document) -> bool {
        self.shared && self.broken == buf.version
    }

    fn sync(&mut self, buf: &Document) -> Result<(), String> {
        if let Some(dir) = buf.path.as_deref().and_then(Path::parent).filter(|d| *d != self.dir) {
            self.dir = dir.to_path_buf();
        }
        if self.interactive.is_some() || buf.version == self.version || self.stuck(buf) {
            return Ok(());
        }
        let text = buf.rope.to_string();
        let book = match Book::parse(&text) {
            Err(_) if self.shared => {
                self.broken = buf.version;
                return Ok(());
            }
            parsed => parsed?,
        };
        let keep = |id: Option<u64>, old: &Book| id.and_then(|id| old.cells.iter().position(|c| c.id == id)).and_then(|i| book.cells.get(i)).map(|c| c.id);
        (self.running, self.last_ran) = (keep(self.running, &self.book), keep(self.last_ran, &self.book));
        self.book = book;
        (self.version, self.last) = (buf.version, text);
        self.cache.clear();
        self.queue.clear();
        self.selected = self.selected.min(self.book.cells.len().saturating_sub(1));
        (self.editing, self.typed, self.batch, self.pending) = (false, None, None, false);
        self.edits += 1;
        Ok(())
    }

    fn write(&mut self, buf: &mut Document, kind: Edit) -> bool {
        if self.interactive.is_some() || buf.read_only || self.stuck(buf) {
            return false;
        }
        let text = self.book.text();
        if self.last == text {
            return false;
        }
        let (start, end) = changed(&self.last, &text);
        let (from, to) = (buf.rope.byte_to_char(start), buf.rope.byte_to_char(self.last.len() - end));
        let insert = text[start..text.len() - end].to_owned();
        let applied = buf.apply(&mut self.sels, vec![(from, to, insert)], kind, After::Carets);
        if applied {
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
        self.pending = false;
    }

    fn flush(&mut self, buf: &mut Document, now: f64) {
        let mark = buf.undo_mark();
        (self.typed, self.sels) = (None, vec![Sel::caret(0)]);
        if self.write(buf, Edit::Other) {
            match self.batch {
                Some(batch) => buf.squash(batch),
                None => self.batch = Some(mark),
            }
        }
        (self.pending, self.flushed) = (false, now);
    }

    fn touched(&mut self, at: usize) {
        if let Some(cell) = self.book.cells.get(at) {
            self.cache.entry(cell.id).or_default().outs = None;
        }
        self.pending = true;
    }

    fn poll(&mut self, buf: &mut Document, env: &Env) {
        let msgs: Vec<Msg> = self.kernel.as_ref().map(|k| k.rx.try_iter().collect()).unwrap_or_default();
        let mut ended = false;
        for msg in msgs {
            let at = self.running.or(self.last_ran).and_then(|id| self.index(id));
            match (msg, at) {
                (Msg::Stream(name, text), Some(i)) => self.book.stream(i, &name, &text),
                (Msg::Stream(_, text), None) => self.orphan.push_str(&text),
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
        if self.pending {
            let now = env.ctx.input(|i| i.time);
            if self.running.is_none() || now - self.flushed > 0.25 {
                self.flush(buf, now);
            } else {
                env.ctx.request_repaint_after(Duration::from_millis(260));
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
            let Some(at) = self.index(id) else { continue };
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
            self.scroll_to = Some(f32::MAX);
        }
        self.run(added, env);
    }

    pub(super) fn select(&mut self, at: usize) {
        self.selected = at.min(self.book.cells.len().saturating_sub(1));
        let height = |c: &notebook::Cell| self.cache.get(&c.id).map_or(0.0, |c| c.height);
        let y = 8.0 + self.book.cells[..self.selected].iter().map(|c| height(c) + GAP).sum::<f32>();
        let h = self.book.cells.get(self.selected).map_or(0.0, height);
        if y < self.seen.top() || h > self.seen.height() {
            self.scroll_to = Some((y - 8.0).max(0.0));
        } else if y + h > self.seen.bottom() {
            self.scroll_to = Some(y + h - self.seen.height() + 8.0);
        }
    }

    fn cursor(&self, ctx: &egui::Context, id: u64) -> Option<usize> {
        let state = TextEdit::load_state(ctx, Id::new(("nb_cell", self.uid, id)))?;
        state.cursor.char_range().map(|r| r.primary.index.into())
    }

    fn exec(&mut self, cmd: &Command, buf: &mut Document, env: &Env) {
        use Command::*;
        let n = self.book.cells.len();
        let at = self.selected.min(n.saturating_sub(1));
        let writable = !buf.read_only && self.interactive.is_none() && !self.stuck(buf);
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
        if self.search.key == key {
            return;
        }
        self.search.hits.clear();
        if !key.0.is_empty() {
            for cell in &self.book.cells {
                let lower = cell.source.to_lowercase();
                if lower.len() != cell.source.len() {
                    continue;
                }
                for (at, _) in lower.match_indices(&key.0) {
                    let start = cell.source[..at].chars().count();
                    self.search.hits.push((cell.id, start, start + key.0.chars().count()));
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
        let (id, start, end) = self.search.hits[self.search.at];
        if let Some(i) = self.index(id) {
            self.select(i);
            self.editing = self.interactive.is_none();
            self.focus = Some(Target::Cell(id, Some((start, end))));
        }
    }

    fn keys_ui(&mut self, ui: &mut Ui, ids: &Ids, buf: &mut Document, cmds: &mut Vec<Command>) {
        let focused = ui.memory(|m| m.focused());
        if focused.is_none() && self.had_focus && ui.input(|i| i.key_pressed(Key::Escape)) {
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
                    cmds.push(cmd);
                }
            }
            for (key, cmd) in [(Key::D, Command::NotebookDeleteCell), (Key::I, Command::NotebookInterrupt), (Key::Num0, Command::NotebookRestart)] {
                if take(ui, Modifiers::NONE, key) && self.double(key, now) {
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

    fn ui(&mut self, ui: &mut Ui, rect: Rect, theme: &Theme, buf: &mut Document, env: &Env, want: bool) -> Result<Pass, String> {
        self.sync(buf)?;
        #[cfg(test)]
        {
            self.drawn = 0;
        }
        let ids = Ids { uid: self.uid, list: Id::new(("nb_list", self.uid)), input: Id::new(("nb_input", self.uid)), find: Id::new(("nb_find", self.uid)) };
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
        let paint = Paint { theme, size: env.size, row, width: body.width(), read_only: buf.read_only || self.interactive.is_some() || self.stuck(buf), language: &language };
        let (outs, typed) = self.list_ui(ui, body, paint, &ids);
        if let Some(id) = typed {
            self.edit(buf, Some(id));
        }
        cmds.extend(self.clicked.take());
        let selected = self.book.cells.get(self.selected).map(|c| ids.cell(c.id));
        let focused = ui.memory(|m| m.focused()).is_some_and(|f| f == ids.list || f == ids.input || f == ids.find || Some(f) == selected);
        self.had_focus = focused;
        Ok(Pass { focused, pressed, cmds, outs, changed: typed.is_some() })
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
            if self.focus == Some(Target::Find) {
                field.request_focus();
                self.focus = None;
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
            .inner;
        if self.focus == Some(Target::Input) {
            resp.request_focus();
            self.focus = None;
        }
    }

    fn list_ui(&mut self, ui: &mut Ui, body: Rect, paint: Paint, ids: &Ids) -> (Vec<Out>, Option<u64>) {
        let back = ui.interact(body, ids.list, Sense::click());
        ui::access(ui, ids.list, ui::Role::List, if self.interactive.is_some() { "Interactive window history" } else { "Notebook cells" }, |_| {});
        if back.clicked() {
            (self.editing, self.focus) = (false, Some(Target::List));
        }
        if self.focus == Some(Target::List) {
            back.request_focus();
            self.focus = None;
        }
        ui::focus_ring(ui, paint.theme, body, ids.list);
        if self.book.cells.is_empty() {
            let text = if self.interactive.is_some() { "Run a # %% cell, or type code below." } else { "This notebook has no cells. Press B or + to add one." };
            ui.painter().text(body.center(), Align2::CENTER_CENTER, text, FontId::proportional(ui::BODY), paint.theme.text_dim);
            return (vec![], None);
        }
        for cell in &self.book.cells {
            let entry = self.cache.entry(cell.id).or_default();
            if entry.height <= 0.0 {
                entry.height = estimate(cell, paint.row);
            }
        }
        let total: f32 = self.book.cells.iter().map(|c| self.cache[&c.id].height + GAP).sum::<f32>() + 24.0;
        let mut area = ScrollArea::vertical().id_salt(("nb_scroll", self.uid)).auto_shrink(false).stick_to_bottom(self.interactive.is_some());
        if let Some(y) = self.scroll_to.take() {
            area = area.vertical_scroll_offset(y.min(total));
        }
        let (mut outs, mut typed, mut grew) = (vec![], None, false);
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            area.show_viewport(ui, |ui, viewport| {
                self.seen = viewport;
                let origin = ui.max_rect().min;
                let paint = Paint { width: ui.available_width(), ..paint };
                ui.set_min_size(vec2(paint.width, total));
                let mut y = 8.0;
                for i in 0..self.book.cells.len() {
                    let h = self.cache[&self.book.cells[i].id].height;
                    if y + h >= viewport.top() - 50.0 && y <= viewport.bottom() + 50.0 {
                        let (used, found, changed) = self.cell_ui(ui, i, origin + vec2(0.0, y), paint, ids);
                        outs.extend(found);
                        if changed {
                            typed = Some(self.book.cells[i].id);
                        }
                        if (used - h).abs() > 0.5 {
                            self.cache.entry(self.book.cells[i].id).or_default().height = used;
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
        let guess = Rect::from_min_size(top, vec2(paint.width, self.cache[&id].height));
        let selected = i == self.selected;
        let back = ui.interact(guess, Id::new(("nb_back", self.uid, id)), Sense::click());
        let editing = selected && self.editing;
        let state = if self.running == Some(id) { 2 } else if self.queue.contains(&id) { 1 } else { 0 };
        if selected {
            ui.painter().rect_filled(guess, CornerRadius::same(4), ui::mix(theme.bg, theme.hover, 0.45));
            ui.painter().rect_filled(Rect::from_min_size(guess.min, vec2(3.0, guess.height())), CornerRadius::ZERO, if editing { theme.accent } else { theme.text_dim });
        }
        if back.clicked() {
            (self.selected, self.editing, self.focus) = (i, false, Some(Target::List));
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
        let mut child = ui.new_child(UiBuilder::new().max_rect(content).layout(Layout::top_down(Align::Min)).id_salt(("nb_cell_ui", id)));
        let (mut found, changed) = match kind {
            Kind::Markdown if !editing => (self.markdown_ui(&mut child, i, paint), false),
            _ => (vec![], self.editor_ui(&mut child, i, paint, ids, editing)),
        };
        if kind == Kind::Code && !self.book.cells[i].outputs().is_empty() {
            child.add_space(6.0);
            found.extend(self.outputs_cell(&mut child, i, paint));
        }
        (child.min_rect().bottom() - top.y + 6.0, found, changed)
    }

    fn markdown_ui(&mut self, ui: &mut Ui, i: usize, paint: Paint) -> Vec<Out> {
        let cell = &self.book.cells[i];
        if cell.source.trim().is_empty() {
            ui.label(RichText::new("Empty Markdown cell. Double-click or press Enter to edit it.").size(ui::NOTE).color(paint.theme.text_dim));
            return vec![];
        }
        let key = hash_of(&cell.source, 0);
        let entry = self.cache.entry(cell.id).or_default();
        if entry.md.as_ref().is_none_or(|m| m.0 != key) {
            entry.md = Some((key, Box::new(MdTab::compact(markdown::parse(&cell.source)))));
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
        let View { book, cache, focus, search, interactive, marks, caret, over, .. } = self;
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
            for &(_, a, b) in search.hits.iter().filter(|h| search.open && h.0 == id) {
                let (start, end) = (out.galley.pos_from_cursor(CCursor::new(a)), out.galley.pos_from_cursor(CCursor::new(b)));
                let rect = Rect::from_min_max(start.min, pos2(end.max.x.max(start.min.x + 4.0), start.max.y)).translate(out.galley_pos.to_vec2());
                ui.painter().rect_filled(rect, CornerRadius::same(2), ui::with_alpha(theme.warning, 0.3));
            }
        });
        if changed {
            book.set_source(i);
            self.edits += 1;
        }
        if ui.memory(|m| m.has_focus(eid)) {
            (self.selected, self.editing) = (i, true);
        }
        changed
    }

    fn outputs_cell(&mut self, ui: &mut Ui, i: usize, paint: Paint) -> Vec<Out> {
        let theme = paint.theme;
        let id = self.book.cells[i].id;
        let font = FontId::monospace(paint.size);
        let entry = self.cache.entry(id).or_default();
        if entry.outs.is_none() {
            entry.outs = Some(self.book.cells[i].outputs().iter().map(|o| shown(o, theme, &font)).collect());
        }
        let limit = OUT_LINES * paint.row;
        let uid = (self.uid, id);
        let Cache { outs, out_h, expanded, .. } = entry;
        let Some(outs) = outs.as_mut() else { return vec![] };
        let found = match *out_h > limit + 1.0 && !*expanded {
            true => {
                let area = ScrollArea::vertical().id_salt(("nb_out", uid)).max_height(limit).auto_shrink([false, true]).show(ui, |ui| outputs_ui(ui, outs, theme, paint.size, uid));
                *out_h = area.content_size.y;
                area.inner
            }
            false => {
                let start = ui.cursor().top();
                let found = outputs_ui(ui, outs, theme, paint.size, uid);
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
        Slot::Off if doc.buf.path.as_deref().is_some_and(notebook::is_notebook) => Some("Reopen as Notebook"),
        _ => svg.then_some("Reopen as Text"),
    }
}

pub fn swap(doc: &mut Doc) -> bool {
    match &doc.nb {
        Slot::On(view) if view.interactive.is_none() => doc.nb = Slot::Off,
        Slot::Off if doc.buf.path.as_deref().is_some_and(notebook::is_notebook) => doc.nb = Slot::Auto,
        _ => return false,
    }
    true
}

fn folder_of(path: &Path) -> PathBuf {
    crate::workspace::current().owner_path(path).or_else(|| path.parent().map(Path::to_path_buf)).unwrap_or_default()
}

impl Editors {
    pub(super) fn poll_notebooks(&mut self, settings: &Settings, ctx: &egui::Context) {
        let env = Env::new(&self.python, &self.python_label, settings, ctx);
        for doc in self.docs.values_mut() {
            if let Slot::On(view) = &mut doc.nb {
                view.poll(&mut doc.buf, &env);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn notebook_ui(&mut self, ui: &mut Ui, g: usize, body: Rect, theme: &Theme, settings: &Settings, doc_id: u64, doc: &mut Doc, pending: &mut Vec<Command>) -> bool {
        if !doc.content.is_text() {
            return false;
        }
        if matches!(doc.nb, Slot::Auto) {
            if !doc.buf.path.as_deref().is_some_and(notebook::is_notebook) {
                return false;
            }
            let text = doc.buf.rope.to_string();
            doc.nb = match Book::parse(&text) {
                Ok(book) => Slot::On(Box::new(View::new(book, doc.buf.version, text))),
                Err(error) => {
                    self.banner = Some((error, None));
                    Slot::Off
                }
            };
        }
        let Slot::On(view) = &mut doc.nb else { return false };
        view.shared = doc.share.is_some();
        let want = g == self.active && std::mem::take(&mut self.want_focus);
        let ctx = ui.ctx().clone();
        (view.caret, view.over) = (None, None);
        self.cells_before(ui, doc_id, view, &mut doc.buf, theme, settings);
        let env = Env::new(&self.python, &self.python_label, settings, &ctx);
        let pass = match view.ui(ui, body, theme, &mut doc.buf, &env, want) {
            Ok(pass) => pass,
            Err(error) => {
                self.banner = Some((error, None));
                doc.nb = Slot::Off;
                return false;
            }
        };
        if pass.focused && self.grid.os_focus {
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
        let title = folder.file_name().map_or_else(|| "Interactive".to_owned(), |n| format!("Interactive - {}", n.to_string_lossy()));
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
            self.interactive_for(&folder);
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
            InteractiveRunAbove => cells[..current.unwrap_or(0)].iter().map(source).collect(),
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
        if !notebook && !matches!(cmd, Find | Replace) {
            return false;
        }
        let Some((g, t)) = self.active_tab() else { return notebook };
        let id = self.groups[g].tabs[t].doc;
        let target = match self.docs.get(&id).map(|d| (&d.nb, d.buf.path.as_deref())) {
            Some((Slot::On(_), _)) => Some(id),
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
            view.exec(cmd, &mut doc.buf, &env);
        }
        true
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
            view.poll(buf, env);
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
