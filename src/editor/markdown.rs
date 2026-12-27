use super::buffer::{Document, Sel};
use super::highlight::Highlighter;
use super::image_view;
use super::Editors;
use super::layout::Dir;
use super::markdown_html::{self, Tok};
use super::math::{self, MathBox};
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::text::{CCursor, LayoutJob, TextFormat};
use eframe::egui::text_selection::{CCursorRange, visuals::paint_text_selection};
use eframe::egui::{self, Align, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind, TextureHandle, Ui, UiBuilder, Vec2, pos2, vec2};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use ropey::Rope;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const DEBOUNCE: f64 = 0.2;
const CELL: Vec2 = vec2(12.0, 6.0);
pub(super) const MAX_DEPTH: usize = 24;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
    pub underline: bool,
    pub kbd: bool,
    pub mark: bool,
    pub sub: bool,
    pub sup: bool,
    pub small: bool,
    pub color: Option<Color32>,
    pub bg: Option<Color32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len {
    Px(f32),
    Pct(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Span {
    Text(String, Style),
    Break(bool),
    Image { url: String, alt: String, link: Option<String>, size: [Option<Len>; 2], align: Option<Align> },
    Note(String),
    Anchor(String),
    Math(String, bool),
}

#[derive(Debug, PartialEq)]
pub struct Item {
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, PartialEq)]
pub enum Kind {
    Heading(u8, String, Vec<Span>),
    Para(Vec<Span>),
    Code(String, String),
    Quote(Vec<Block>),
    List(Option<u64>, Vec<Item>),
    Rule,
    Table(Vec<Alignment>, Vec<Vec<Span>>, Vec<Vec<Vec<Span>>>),
    Note(String, Vec<Block>),
    Align(Align, Vec<Block>),
    Details(bool, Vec<Span>, Vec<Block>),
}

#[derive(Debug, PartialEq)]
pub struct Block {
    pub line: usize,
    pub kind: Kind,
}

type Events<'a> = std::iter::Peekable<pulldown_cmark::OffsetIter<'a>>;

struct Parse {
    starts: Vec<usize>,
    depth: Cell<usize>,
    nested: Cell<usize>,
}

fn inline(tag: &Tag) -> bool {
    matches!(tag, Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. })
}

pub fn plain(spans: &[Span]) -> String {
    spans
        .iter()
        .map(|span| match span {
            Span::Text(text, _) => text.as_str(),
            Span::Image { alt, .. } => alt.as_str(),
            Span::Math(tex, _) => tex.as_str(),
            Span::Break(_) => " ",
            Span::Note(_) | Span::Anchor(_) => "",
        })
        .collect()
}

pub fn slug(text: &str) -> String {
    text.trim().to_lowercase().chars().filter_map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { Some(c) } else if c == ' ' { Some('-') } else { None }).collect()
}

impl Parse {
    fn line(&self, offset: usize) -> usize {
        self.starts.partition_point(|s| *s <= offset).saturating_sub(1)
    }

    fn blocks(&self, it: &mut Events) -> Vec<Block> {
        let base = self.depth.get();
        let mut out = markdown_html::Tree::new(base);
        let mut over = 0;
        while let Some((event, range)) = it.peek().cloned() {
            let line = self.line(range.start);
            match event {
                Event::End(_) if over > 0 => {
                    it.next();
                    over -= 1;
                }
                Event::End(_) => break,
                Event::Start(Tag::BlockQuote(_) | Tag::List(_) | Tag::Item | Tag::FootnoteDefinition(_)) if over > 0 || out.depth() >= MAX_DEPTH => {
                    it.next();
                    over += 1;
                }
                Event::Start(Tag::HtmlBlock) => {
                    it.next();
                    out.html(&self.text(it), line);
                }
                Event::Start(tag) if !inline(&tag) => {
                    it.next();
                    self.depth.set(out.depth() + 1);
                    if let Some(kind) = self.container(tag, it) {
                        out.push(Block { line, kind });
                    }
                    self.depth.set(base);
                }
                Event::Rule => {
                    it.next();
                    out.push(Block { line, kind: Kind::Rule });
                }
                Event::Html(text) => {
                    it.next();
                    out.html(&text, line);
                }
                _ => {
                    let spans = self.spans(it, Style::default(), true);
                    out.push(Block { line, kind: Kind::Para(spans) });
                }
            }
        }
        out.finish()
    }

    fn container(&self, tag: Tag, it: &mut Events) -> Option<Kind> {
        Some(match tag {
            Tag::Paragraph => Kind::Para(self.spans(it, Style::default(), false)),
            Tag::Heading { level, .. } => {
                let spans = self.spans(it, Style::default(), false);
                Kind::Heading(level as u8, slug(&plain(&spans)), spans)
            }
            Tag::BlockQuote(_) => {
                let blocks = self.blocks(it);
                it.next();
                Kind::Quote(blocks)
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info.split_whitespace().next().unwrap_or_default().to_owned(),
                    CodeBlockKind::Indented => String::new(),
                };
                Kind::Code(lang, self.text(it))
            }
            Tag::List(first) => {
                let mut items = vec![];
                while let Some((Event::Start(Tag::Item), _)) = it.peek().cloned() {
                    it.next();
                    let task = match it.peek() {
                        Some((Event::TaskListMarker(done), _)) => Some(*done),
                        _ => None,
                    };
                    if task.is_some() {
                        it.next();
                    }
                    let blocks = self.blocks(it);
                    it.next();
                    items.push(Item { task, blocks });
                }
                it.next();
                Kind::List(first, items)
            }
            Tag::FootnoteDefinition(label) => {
                let blocks = self.blocks(it);
                it.next();
                Kind::Note(label.to_string(), blocks)
            }
            Tag::Table(aligns) => {
                let (mut head, mut rows) = (vec![], vec![]);
                while let Some((event, _)) = it.next() {
                    match event {
                        Event::Start(Tag::TableHead) => head = self.cells(it),
                        Event::Start(Tag::TableRow) => rows.push(self.cells(it)),
                        Event::End(TagEnd::Table) => break,
                        _ => {}
                    }
                }
                Kind::Table(aligns, head, rows)
            }
            _ => return None,
        })
    }

    fn text(&self, it: &mut Events) -> String {
        let mut text = String::new();
        for (event, _) in it.by_ref() {
            match event {
                Event::Text(t) | Event::Html(t) => text.push_str(&t),
                Event::End(_) => break,
                _ => {}
            }
        }
        text
    }

    fn cells(&self, it: &mut Events) -> Vec<Vec<Span>> {
        let mut cells = vec![];
        while let Some((event, _)) = it.next() {
            match event {
                Event::Start(Tag::TableCell) => cells.push(self.spans(it, Style::default(), false)),
                Event::End(_) => break,
                _ => {}
            }
        }
        cells
    }

    fn spans(&self, it: &mut Events, base: Style, tight: bool) -> Vec<Span> {
        let (mut out, mut html) = (vec![], markdown_html::Inline::default());
        let (nested, mut over) = (self.nested.get(), 0);
        self.nested.set(nested + 1);
        while let Some((event, _)) = it.peek().cloned() {
            match &event {
                Event::End(_) if over > 0 => {
                    it.next();
                    over -= 1;
                    continue;
                }
                Event::End(_) => {
                    if !tight {
                        it.next();
                    }
                    break;
                }
                Event::Start(tag) if !inline(tag) => break,
                Event::Start(_) if over > 0 || nested >= MAX_DEPTH => {
                    it.next();
                    over += 1;
                    continue;
                }
                Event::Rule => break,
                _ => {}
            }
            it.next();
            let style = html.style(&base);
            if html.skipping() && !matches!(event, Event::InlineHtml(_)) {
                if let Event::Start(_) = event {
                    self.spans(it, style, false);
                }
                continue;
            }
            let styled = |change: &dyn Fn(&mut Style)| {
                let mut next = style.clone();
                change(&mut next);
                next
            };
            match event {
                Event::Text(text) | Event::Html(text) => out.push(Span::Text(text.to_string(), style.clone())),
                Event::InlineHtml(text) => {
                    for (_, tok) in markdown_html::tokens(&text) {
                        match tok {
                            Tok::Text(t) if !html.skipping() => out.push(Span::Text(markdown_html::decode(&t), html.style(&base))),
                            tok => {
                                html.tag(&tok, &base, &mut out);
                            }
                        }
                    }
                }
                Event::InlineMath(tex) => out.push(Span::Math(tex.to_string(), false)),
                Event::DisplayMath(tex) => out.push(Span::Math(tex.to_string(), true)),
                Event::Code(text) => out.push(Span::Text(text.to_string(), styled(&|s| s.code = true))),
                Event::SoftBreak => out.push(Span::Break(false)),
                Event::HardBreak => out.push(Span::Break(true)),
                Event::FootnoteReference(label) => out.push(Span::Note(label.to_string())),
                Event::Start(Tag::Emphasis) => out.extend(self.spans(it, styled(&|s| s.italic = true), false)),
                Event::Start(Tag::Strong) => out.extend(self.spans(it, styled(&|s| s.bold = true), false)),
                Event::Start(Tag::Strikethrough) => out.extend(self.spans(it, styled(&|s| s.strike = true), false)),
                Event::Start(Tag::Link { dest_url, .. }) => out.extend(self.spans(it, styled(&|s| s.link = Some(dest_url.to_string())), false)),
                Event::Start(Tag::Image { dest_url, .. }) => {
                    let alt = plain(&self.spans(it, style.clone(), false));
                    out.push(Span::Image { url: dest_url.to_string(), alt, link: style.link.clone(), size: [None, None], align: None });
                }
                _ => {}
            }
        }
        self.nested.set(nested);
        out
    }
}

pub fn parse(text: &str) -> Vec<Block> {
    let mut starts = vec![0];
    starts.extend(text.match_indices('\n').map(|(at, _)| at + 1));
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_MATH;
    let mut it = Parser::new_ext(text, options).into_offset_iter().peekable();
    let parse = Parse { starts, depth: Cell::new(0), nested: Cell::new(0) };
    let mut out = vec![];
    while it.peek().is_some() {
        out.extend(parse.blocks(&mut it));
        it.next();
    }
    out
}

#[derive(Debug, PartialEq)]
pub enum Link {
    Web(String),
    Anchor(String),
    File(PathBuf),
    None,
}

pub(super) fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => (out.push(byte), i += 3),
            (byte, _) => (out.push(byte), i += 1),
        };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

pub fn resolve(dir: &Path, url: &str) -> Link {
    let url = url.trim();
    if url.starts_with("http://") || url.starts_with("https://") {
        return Link::Web(url.to_owned());
    }
    if url.starts_with("//") {
        return Link::Web(format!("https:{url}"));
    }
    if let Some(anchor) = url.strip_prefix('#') {
        return Link::Anchor(slug(&unescape(anchor)));
    }
    let scheme = url.split(['/', '\\']).next().unwrap_or_default();
    if scheme.contains(':') && scheme.len() > 2 {
        return Link::None;
    }
    let file = unescape(url.split(['#', '?']).next().unwrap_or_default());
    if file.is_empty() {
        return Link::None;
    }
    let path = Path::new(&file);
    Link::File(if path.is_absolute() { path.to_path_buf() } else { clean(&dir.join(path)) })
}

fn on_this_computer(path: &Path, dir: &Path) -> bool {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) || dir.components().next() == Some(Component::Prefix(prefix)),
        _ => true,
    }
}

pub fn is_markdown(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["md", "markdown", "mdown", "mkd"].contains(&e.to_string_lossy().to_lowercase().as_str()))
}

pub fn y_for_line(marks: &[(usize, f32)], line: f32) -> f32 {
    let at = marks.partition_point(|m| m.0 as f32 <= line);
    let Some(before) = at.checked_sub(1).map(|i| marks[i]) else { return 0.0 };
    match marks[at..].iter().find(|m| m.0 > before.0) {
        Some(after) => before.1 + (after.1 - before.1) * (line - before.0 as f32) / (after.0 - before.0) as f32,
        None => before.1,
    }
}

fn columns(natural: &[f32], width: f32) -> Vec<f32> {
    let mut order: Vec<usize> = (0..natural.len()).collect();
    order.sort_by(|a, b| natural[*a].total_cmp(&natural[*b]));
    let (mut out, mut left) = (natural.to_vec(), width);
    for (n, &c) in order.iter().enumerate() {
        out[c] = natural[c].min(left / (order.len() - n) as f32);
        left -= out[c];
    }
    out
}

pub enum Out {
    Open(PathBuf),
    Preview(PathBuf),
    Reveal(usize),
}

enum Img {
    Loading(Receiver<Result<image_view::Decoded, String>>),
    Ready(TextureHandle, [u32; 2]),
    Failed,
}

#[derive(Default)]
pub struct MdTab {
    blocks: Vec<Block>,
    shown: Option<u64>,
    seen: u64,
    changed: f64,
    marks: Vec<(usize, f32)>,
    anchors: Vec<(String, f32)>,
    followed: Option<usize>,
    scroll_to: Option<f32>,
    images: HashMap<PathBuf, Img>,
    code: HashMap<usize, Vec<Vec<(usize, Color32)>>>,
    code_key: Option<[Color32; 4]>,
    math: HashMap<(String, bool, u32), Result<Arc<MathBox>, String>>,
    details: HashMap<usize, bool>,
    pick: Option<Pick>,
}

#[derive(Clone, Copy, PartialEq)]
struct Pick {
    anchor: (usize, usize),
    head: (usize, usize),
    unit: Option<(u8, Spot, Spot)>,
    held: bool,
}

type Shown = (Rect, Pos2, Arc<egui::Galley>);
type Spot = (usize, usize);

pub(super) fn highlight(code: &str, lang: &str, theme: &Theme) -> Vec<Vec<(usize, Color32)>> {
    let rope = Rope::from_str(code);
    let mut hl = Highlighter::fenced(lang, &rope);
    hl.ensure(&rope, 0..rope.len_lines(), theme, Duration::from_millis(200));
    (0..rope.len_lines()).map(|line| hl.get(line).map(|spans| spans.to_vec()).unwrap_or_default()).collect()
}

struct Paint<'a> {
    theme: &'a Theme,
    size: f32,
    dir: &'a Path,
    top: f32,
    gap: f32,
    marks: Vec<(usize, f32)>,
    anchors: Vec<(String, f32)>,
    old: &'a [(String, f32)],
    images: &'a mut HashMap<PathBuf, Img>,
    code: &'a mut HashMap<usize, Vec<Vec<(usize, Color32)>>>,
    out: Vec<Out>,
    scroll_to: Option<f32>,
    halign: Align,
    math: &'a mut HashMap<(String, bool, u32), Result<Arc<MathBox>, String>>,
    spaces: HashMap<u32, f32>,
    details: &'a mut HashMap<usize, bool>,
    compact: Option<FontId>,
    pick: Option<Pick>,
    texts: Vec<Shown>,
    down: Option<usize>,
}

impl Paint<'_> {
    fn blocks(&mut self, ui: &mut Ui, blocks: &[Block]) {
        for block in blocks {
            self.marks.push((block.line, ui.cursor().top() - self.top));
            self.block(ui, block);
            ui.add_space(self.gap);
        }
    }

    fn block(&mut self, ui: &mut Ui, block: &Block) {
        let theme = self.theme;
        match &block.kind {
            Kind::Heading(level, anchor, spans) => {
                self.anchors.push((anchor.clone(), ui.cursor().top() - self.top));
                let scale = if self.compact.is_some() { [1.15, 1.1, 1.05, 1.0, 1.0, 1.0] } else { [1.9, 1.6, 1.35, 1.18, 1.05, 1.0] };
                let size = self.size * scale[(*level as usize).clamp(1, 6) - 1];
                let bold = spans.iter().map(|s| match s {
                    Span::Text(t, style) => Span::Text(t.clone(), Style { bold: true, ..style.clone() }),
                    other => other.clone(),
                });
                let old = std::mem::replace(&mut self.size, size);
                self.paragraph(ui, &bold.collect::<Vec<_>>(), block.line);
                self.size = old;
                if *level <= 2 && self.compact.is_none() {
                    ui.add_space(3.0);
                    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
                    ui.painter().rect_filled(line, CornerRadius::ZERO, theme.border);
                }
            }
            Kind::Para(spans) => self.paragraph(ui, spans, block.line),
            Kind::Code(lang, text) if lang == "math" => self.display_math(ui, text, block.line),
            Kind::Code(lang, text) if lang.eq_ignore_ascii_case("mermaid") => match super::mermaid::show(ui, theme, self.size, text, block.line) {
                Ok(resp) if resp.double_clicked() => self.out.push(Out::Reveal(block.line)),
                Ok(_) => {}
                Err(note) => {
                    self.rich(ui, &[Span::Text(note, Style::default())], self.size * 0.9, theme.text_dim, block.line);
                    self.code_block(ui, lang, text, block.line);
                }
            },
            Kind::Code(lang, text) => self.code_block(ui, lang, text, block.line),
            Kind::Quote(blocks) => {
                ui.indent(("md_quote", block.line), |ui| self.blocks(ui, blocks));
            }
            Kind::List(first, items) => {
                for (n, item) in items.iter().enumerate() {
                    let gap = std::mem::replace(&mut self.gap, 3.0);
                    ui.horizontal_top(|ui| {
                        ui.add_space(6.0);
                        let marker = match (item.task, first) {
                            (Some(true), _) => icons::CHECK_SQUARE.to_owned(),
                            (Some(false), _) => icons::SQUARE.to_owned(),
                            (None, Some(start)) => format!("{}.", start + n as u64),
                            (None, None) => "\u{2022}".to_owned(),
                        };
                        ui.label(RichText::new(marker).size(self.size).color(theme.text_dim));
                        ui.vertical(|ui| self.blocks(ui, &item.blocks));
                    });
                    self.gap = gap;
                    ui.add_space(2.0);
                }
            }
            Kind::Rule => {
                if self.compact.is_none() {
                    ui.add_space(6.0);
                }
                let width = if ui.is_sizing_pass() { 0.0 } else { ui.available_width() };
                let (line, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
                ui.painter().rect_filled(line, CornerRadius::ZERO, theme.border);
            }
            Kind::Table(aligns, head, rows) => self.table(ui, aligns, head, rows, block.line),
            Kind::Note(label, blocks) => {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new(format!("[{label}]")).size(self.size * 0.9).color(theme.accent));
                    ui.vertical(|ui| self.blocks(ui, blocks));
                });
            }
            Kind::Align(align, blocks) => {
                let old = std::mem::replace(&mut self.halign, *align);
                ui.with_layout(Layout::top_down(*align), |ui| self.blocks(ui, blocks));
                self.halign = old;
            }
            Kind::Details(open, summary, blocks) => {
                let shown = *self.details.entry(block.line).or_insert(*open);
                let row = ui
                    .horizontal_top(|ui| {
                        ui.label(RichText::new(if shown { icons::CARET_DOWN } else { icons::CARET_RIGHT }).size(self.size).color(theme.text_dim));
                        self.rich(ui, summary, self.size, theme.text, block.line);
                    })
                    .response
                    .rect;
                let resp = ui.interact(row, ui.id().with(("md_details", block.line)), Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::CollapsingHeader, true, plain(summary)));
                if resp.has_focus() {
                    ui.painter().rect_stroke(row.expand(2.0), CornerRadius::same(3), Stroke::new(1.0, theme.accent), StrokeKind::Outside);
                }
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    self.details.insert(block.line, !shown);
                    ui.ctx().request_repaint();
                }
                if shown {
                    ui.add_space(4.0);
                    ui.indent(("md_details", block.line), |ui| self.blocks(ui, blocks));
                }
            }
        }
    }

    fn paragraph(&mut self, ui: &mut Ui, spans: &[Span], line: usize) {
        let blank = |s: &Span| matches!(s, Span::Break(false)) || matches!(s, Span::Text(t, _) if t.trim().is_empty());
        let (mut run, mut pics): (Vec<Span>, Vec<&Span>) = (vec![], vec![]);
        let flush = |me: &mut Self, ui: &mut Ui, run: &mut Vec<Span>, pics: &mut Vec<&Span>| {
            if run.iter().any(|s| !blank(s)) {
                me.rich(ui, run, me.size, me.theme.text, line);
            }
            run.clear();
            if !pics.is_empty() {
                me.pictures(ui, pics, line);
                pics.clear();
            }
        };
        for span in spans {
            match span {
                Span::Anchor(id) => self.anchors.push((id.clone(), ui.cursor().top() - self.top)),
                Span::Image { align: Some(_), .. } => {
                    flush(self, ui, &mut run, &mut pics);
                    self.pictures(ui, &[span], line);
                }
                Span::Image { .. } => {
                    if run.iter().any(|s| !blank(s)) {
                        flush(self, ui, &mut run, &mut pics);
                    }
                    run.clear();
                    pics.push(span);
                }
                Span::Math(tex, true) => {
                    flush(self, ui, &mut run, &mut pics);
                    self.display_math(ui, tex, line);
                }
                s if blank(s) && !pics.is_empty() => {}
                s => {
                    if !pics.is_empty() {
                        flush(self, ui, &mut run, &mut pics);
                    }
                    run.push(s.clone());
                }
            }
        }
        flush(self, ui, &mut run, &mut pics);
    }

    fn table(&mut self, ui: &mut Ui, aligns: &[Alignment], head: &[Vec<Span>], rows: &[Vec<Vec<Span>>], line: usize) {
        let theme = self.theme;
        let bold = |cell: &Vec<Span>| -> Vec<Span> {
            cell.iter().map(|s| match s {
                Span::Text(t, style) => Span::Text(t.clone(), Style { bold: true, ..style.clone() }),
                other => other.clone(),
            }).collect()
        };
        let head: Vec<Vec<Span>> = head.iter().map(bold).collect();
        let has_head = !head.is_empty();
        let all: Vec<&[Vec<Span>]> = std::iter::once(head.as_slice()).filter(|_| has_head).chain(rows.iter().map(Vec::as_slice)).collect();
        let mut natural = vec![0.0f32; all.iter().map(|r| r.len()).max().unwrap_or(0)];
        for row in &all {
            for (c, cell) in row.iter().enumerate() {
                natural[c] = natural[c].max(self.natural(ui, cell) + 2.0 * CELL.x);
            }
        }
        let widths = columns(&natural, ui.available_width());
        let (left, start) = (ui.cursor().left(), ui.cursor().top());
        let (mut top, clip) = (start, ui.clip_rect());
        for (r, row) in all.iter().enumerate() {
            let bg = ui.painter().add(Shape::Noop);
            let (mut x, mut height, mut cells) = (left, self.size, vec![]);
            for (c, w) in widths.iter().enumerate() {
                if let Some(cell) = row.get(c) {
                    let align = match aligns.get(c) {
                        Some(Alignment::Center) => Align::Center,
                        Some(Alignment::Right) => Align::Max,
                        _ => Align::Min,
                    };
                    let inner = Rect::from_min_size(pos2(x, top) + CELL, vec2((w - 2.0 * CELL.x).max(1.0), f32::INFINITY));
                    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(align)));
                    child.set_clip_rect(Rect::from_x_y_ranges(x..=x + w, clip.y_range()).intersect(clip));
                    self.paragraph(&mut child, cell, line);
                    height = height.max(child.min_rect().height());
                }
                cells.push(x..=x + w);
                x += w;
            }
            let rect = Rect::from_min_size(pos2(left, top), vec2(x - left, height + 2.0 * CELL.y));
            let fill = match r {
                0 if has_head => theme.panel,
                r if r % 2 == 0 => ui::mix(theme.bg, theme.panel, 0.5),
                _ => Color32::TRANSPARENT,
            };
            let stroke = Stroke::new(1.0, theme.border);
            let mut shapes = vec![Shape::rect_filled(rect, CornerRadius::ZERO, fill)];
            shapes.extend(cells.into_iter().map(|xs| Shape::rect_stroke(Rect::from_x_y_ranges(xs, rect.y_range()), CornerRadius::ZERO, stroke, StrokeKind::Middle)));
            if r == 0 && has_head {
                shapes.push(Shape::line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(2.0, theme.border)));
            }
            ui.painter().set(bg, Shape::Vec(shapes));
            top = rect.bottom();
        }
        ui.allocate_rect(Rect::from_min_max(pos2(left, start), pos2(left + widths.iter().sum::<f32>(), top)), Sense::hover());
    }

    fn natural(&mut self, ui: &Ui, spans: &[Span]) -> f32 {
        let text: Vec<Span> = spans.iter().filter(|s| !matches!(s, Span::Image { .. })).cloned().collect();
        let avail = ui.available_width();
        let images: Vec<f32> = spans.iter().filter_map(|s| self.picture(ui, s, avail).map(|p| p.1.x)).collect();
        self.prepare(ui, &text, self.size);
        let (job, _, _) = self.job(&text, self.size, self.theme.text, f32::INFINITY);
        images.into_iter().fold(ui.painter().layout_job(job).size().x, f32::max)
    }

    fn formula(&mut self, ui: &Ui, tex: &str, display: bool, size: f32) -> Result<Arc<MathBox>, String> {
        self.math.entry((tex.to_owned(), display, size.to_bits())).or_insert_with(|| ui.ctx().fonts_mut(|f| math::layout(tex, size, display, f)).map(Arc::new)).clone()
    }

    fn prepare(&mut self, ui: &Ui, spans: &[Span], size: f32) {
        if spans.iter().any(|s| matches!(s, Span::Math(_, false))) {
            let nbsp = ui.ctx().fonts_mut(|f| f.glyph_width(&FontId::proportional(size), '\u{a0}'));
            self.spaces.insert(size.to_bits(), nbsp);
            for span in spans {
                if let Span::Math(tex, false) = span {
                    let _ = self.formula(ui, tex, false, size);
                }
            }
        }
    }

    fn job(&self, spans: &[Span], size: f32, color: Color32, width: f32) -> Job {
        let theme = self.theme;
        let mut job = LayoutJob::default();
        job.wrap.max_width = width;
        let (mut links, mut marks, mut chars) = (vec![], vec![], 0);
        for span in spans {
            let (text, style) = match span {
                Span::Text(text, style) => (text.clone(), style.clone()),
                Span::Break(hard) => (if *hard { "\n" } else { " " }.to_owned(), Style::default()),
                Span::Note(label) => (format!("[{label}]"), Style { link: Some(String::new()), ..Style::default() }),
                Span::Image { alt, .. } => (alt.clone(), Style::default()),
                Span::Anchor(_) => continue,
                Span::Math(tex, _) => match self.math.get(&(tex.clone(), false, size.to_bits())) {
                    Some(Ok(b)) => {
                        let pad = (b.ascent - size * 0.8).max(b.descent - size * 0.25).max(0.0);
                        let format = TextFormat {
                            font_id: FontId::proportional(size),
                            color: Color32::TRANSPARENT,
                            extra_letter_spacing: b.width - self.spaces.get(&size.to_bits()).copied().unwrap_or(0.0),
                            line_height: (pad > 0.0).then_some(size * 1.3 + 2.0 * pad),
                            ..Default::default()
                        };
                        marks.push((chars, Mark::Math(b.clone())));
                        job.append("\u{a0}", 0.0, format);
                        chars += 1;
                        continue;
                    }
                    found => {
                        let count = tex.chars().count();
                        if let Some(Err(error)) = found {
                            marks.push((chars, Mark::Tip(chars + count, error.clone())));
                        }
                        (tex.clone(), Style { code: true, color: Some(theme.error), ..Style::default() })
                    }
                },
            };
            let shade = style.color.unwrap_or(match (&style.link, style.code || style.kbd, style.bold) {
                (Some(_), _, _) => theme.accent,
                (_, true, _) => theme.syntax.string,
                (_, _, true) => ui::mix(color, theme.accent, 0.35),
                _ => color,
            });
            let size = size * if style.sub || style.sup { 0.75 } else { 1.0 } * if style.small { 0.85 } else { 1.0 };
            let font = if style.code || style.kbd { FontId::monospace(size * 0.92) } else { FontId::proportional(size) };
            let background = match (style.bg, style.code || style.kbd, style.mark) {
                (Some(bg), _, _) => bg,
                (_, true, _) => theme.panel,
                (_, _, true) => ui::mix(theme.bg, Color32::from_rgb(0xff, 0xd0, 0x30), 0.4),
                _ => Color32::TRANSPARENT,
            };
            let format = TextFormat {
                font_id: font,
                color: shade,
                italics: style.italic,
                strikethrough: if style.strike { Stroke::new(1.0, shade) } else { Stroke::NONE },
                underline: if style.link.is_some() || style.underline { Stroke::new(1.0, shade) } else { Stroke::NONE },
                background,
                valign: if style.sup { Align::TOP } else { Align::BOTTOM },
                ..Default::default()
            };
            let count = text.chars().count();
            if let Some(url) = style.link {
                links.push((chars, chars + count, url));
            }
            if style.kbd {
                marks.push((chars, Mark::Kbd(chars + count)));
            }
            chars += count;
            job.append(&text, 0.0, format);
        }
        (job, links, marks)
    }

    fn rich(&mut self, ui: &mut Ui, spans: &[Span], size: f32, color: Color32, line: usize) {
        for span in spans {
            if let Span::Anchor(id) = span {
                self.anchors.push((id.clone(), ui.cursor().top() - self.top));
            }
        }
        self.prepare(ui, spans, size);
        let (mut job, links, marks) = self.job(spans, size, color, ui.available_width());
        job.halign = self.halign;
        let galley = ui.painter().layout_job(job);
        let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::click_and_drag());
        let origin = rect.min - galley.rect.min.to_vec2();
        for (start, mark) in &marks {
            if let Mark::Kbd(end) = mark {
                for cell in cells(&galley, *start, *end) {
                    ui.painter().rect_stroke(cell.translate(origin.to_vec2()).expand2(vec2(1.0, 0.0)), CornerRadius::same(3), Stroke::new(1.0, self.theme.border), StrokeKind::Outside);
                }
            }
        }
        let galley = self.selectable(ui, &resp, origin, galley, color);
        for (start, mark) in &marks {
            if let Mark::Math(b) = mark
                && let Some((base, _)) = glyph_at(&galley, *start)
            {
                math::paint(ui.painter(), b, origin + base.to_vec2(), color);
            }
        }
        let at = resp.hover_pos().map(|pos| usize::from(galley.cursor_from_pos(pos - origin).index));
        let tip = at.and_then(|at| {
            marks.iter().find_map(|(start, m)| match m {
                Mark::Tip(end, tip) if *start <= at && at < *end => Some(tip.clone()),
                _ => None,
            })
        });
        if let Some(tip) = tip {
            resp.clone().on_hover_text(tip);
        }
        if let Some((_, _, url)) = at.and_then(|at| links.iter().find(|l| l.0 <= at && at < l.1)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                let url = url.clone();
                self.follow(&url);
            }
        }
        if resp.double_clicked() && ui.input(|i| i.modifiers.command) {
            self.out.push(Out::Reveal(line));
        }
    }

    fn selectable(&mut self, ui: &Ui, resp: &egui::Response, origin: Pos2, mut galley: Arc<egui::Galley>, color: Color32) -> Arc<egui::Galley> {
        let n = self.texts.len();
        if let Some(p) = self.pick {
            let (from, to) = if p.anchor <= p.head { (p.anchor, p.head) } else { (p.head, p.anchor) };
            if from.0 <= n && n <= to.0 {
                let a = if from.0 == n { from.1 } else { 0 };
                let b = if to.0 == n { to.1 } else { usize::MAX };
                let range = CCursorRange::two(galley.clamp_cursor(&CCursor::new(a)), galley.clamp_cursor(&CCursor::new(b)));
                paint_text_selection(&mut galley, ui.visuals(), &range, None);
            }
        }
        ui.painter().galley(origin, galley.clone(), color);
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) {
            self.down = Some(n);
        }
        self.texts.push((resp.rect, origin, galley.clone()));
        galley
    }

    fn follow(&mut self, url: &str) {
        match resolve(self.dir, url) {
            Link::Web(url) => ui::open_url(&url),
            Link::Anchor(anchor) => self.scroll_to = self.old.iter().find(|a| a.0 == anchor).map(|a| a.1),
            Link::File(path) if is_markdown(&path) => self.out.push(Out::Preview(path)),
            Link::File(path) => self.out.push(Out::Open(path)),
            Link::None => {}
        }
    }

    fn code_block(&mut self, ui: &mut Ui, lang: &str, text: &str, line: usize) {
        let theme = self.theme;
        let lines = self.code.entry(line).or_insert_with(|| highlight(text, lang, theme));
        let font = self.compact.clone().unwrap_or_else(|| FontId::monospace(self.size * 0.92));
        let body = if self.compact.is_some() { text.trim_end_matches('\n') } else { text };
        let mut job = LayoutJob::default();
        for (n, row) in body.split_inclusive('\n').enumerate() {
            let (mut at, spans) = (0, lines.get(n).map(Vec::as_slice).unwrap_or_default());
            for (len, color) in spans {
                let end = (at + len).min(row.len());
                if end > at && row.is_char_boundary(end) {
                    job.append(&row[at..end], 0.0, TextFormat::simple(font.clone(), *color));
                    at = end;
                }
            }
            if at < row.len() {
                job.append(&row[at..], 0.0, TextFormat::simple(font.clone(), theme.text));
            }
        }
        if self.compact.is_some() {
            job.wrap.max_width = ui.available_width();
            let galley = ui.painter().layout_job(job);
            let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::click_and_drag());
            self.selectable(ui, &resp, rect.min, galley, theme.text);
            return;
        }
        job.wrap.max_width = (ui.available_width() - 20.0).max(40.0);
        let galley = ui.painter().layout_job(job);
        let width = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(width, galley.size().y + 20.0), Sense::click_and_drag());
        ui.painter().rect_filled(rect, CornerRadius::same(4), theme.panel);
        self.selectable(ui, &resp, rect.min + vec2(10.0, 10.0), galley, theme.text);
        if resp.double_clicked() && ui.input(|i| i.modifiers.command) {
            self.out.push(Out::Reveal(line));
        }
        let key = ui.id().with(("md_copy", line));
        let now = ui.input(|i| i.time);
        let since = ui.data(|d| d.get_temp::<f64>(key)).map(|t| now - t).filter(|s| *s < 1.5);
        if let Some(since) = since {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(1.5 - since));
        }
        let button = Rect::from_min_size(pos2(rect.right() - 30.0, rect.top() + 4.0), vec2(26.0, 26.0));
        ui.new_child(UiBuilder::new().max_rect(button).id_salt(key)).scope(|ui| {
            let focused = ui.memory(|m| m.has_focus(ui.next_auto_id()));
            ui.set_opacity(ui::anim(ui, key.with("shown"), focused || since.is_some() || ui.rect_contains_pointer(rect)));
            let icon = if since.is_some() { icons::CHECK } else { icons::COPY };
            if ui::icon_button(ui, theme, icon, 26.0, false, "Copy code").clicked() {
                ui.ctx().copy_text(text.strip_suffix('\n').unwrap_or(text).to_owned());
                ui.data_mut(|d| d.insert_temp(key, now));
            }
        });
    }

    fn picture(&mut self, ui: &Ui, span: &Span, avail: f32) -> Option<(Pic, Vec2)> {
        let Span::Image { url, alt, link, size, .. } = span else { return None };
        let label = if alt.is_empty() { url.as_str() } else { alt.as_str() };
        let text = |me: &Self, target: Option<String>| {
            let style = Style { link: target.clone(), ..Style::default() };
            let (job, _, _) = me.job(&[Span::Text(label.to_owned(), style)], me.size, me.theme.text_dim, avail);
            let galley = ui.painter().layout_job(job);
            let size = galley.size();
            (Pic::Label(galley, target), size)
        };
        let Link::File(path) = resolve(self.dir, url) else {
            return Some(text(self, link.clone().or_else(|| Some(url.clone()))));
        };
        if !on_this_computer(&path, self.dir) {
            return Some(text(self, link.clone()));
        }
        let entry = self.images.entry(path.clone()).or_insert_with(|| {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(image_view::decode(&path));
            });
            Img::Loading(rx)
        });
        if let Img::Loading(rx) = entry
            && let Ok(done) = rx.try_recv()
        {
            *entry = match done {
                Ok(done) => Img::Ready(crate::ui::texture(ui.ctx(), url, done.image), done.size),
                Err(_) => Img::Failed,
            };
        }
        Some(match entry {
            Img::Ready(tex, natural) => (Pic::Tex(tex.id(), alt.clone()), dims(vec2(natural[0] as f32, natural[1] as f32), *size, avail)),
            Img::Loading(_) => (Pic::Spin, vec2(32.0, 32.0)),
            Img::Failed => text(self, link.clone()),
        })
    }

    fn pictures(&mut self, ui: &mut Ui, spans: &[&Span], line: usize) {
        if let Some(Span::Image { align: Some(align), .. }) = spans.first() {
            let mut plain = spans[0].clone();
            if let Span::Image { align, .. } = &mut plain {
                *align = None;
            }
            let old = std::mem::replace(&mut self.halign, Align::Min);
            ui.with_layout(Layout::top_down(*align), |ui| self.pictures(ui, &[&plain], line));
            self.halign = old;
            return;
        }
        let (avail, gap) = (ui.available_width(), 4.0);
        let mut rows: Vec<Vec<(Pic, Vec2, Option<String>)>> = vec![vec![]];
        let mut width = 0.0;
        for span in spans {
            let Some((pic, size)) = self.picture(ui, span, avail) else { continue };
            let link = match span {
                Span::Image { link, .. } => link.clone(),
                _ => None,
            };
            if width > 0.0 && width + gap + size.x > avail {
                rows.push(vec![]);
                width = 0.0;
            }
            width += size.x + if width > 0.0 { gap } else { 0.0 };
            rows.last_mut().unwrap().push((pic, size, link));
        }
        for (r, row) in rows.into_iter().enumerate().filter(|r| !r.1.is_empty()) {
            let total = row.iter().map(|p| p.1.x).sum::<f32>() + gap * (row.len() - 1) as f32;
            let height = row.iter().map(|p| p.1.y).fold(0.0, f32::max);
            let (rect, _) = ui.allocate_exact_size(vec2(total.min(avail), height), Sense::hover());
            let mut x = rect.left();
            for (i, (pic, size, link)) in row.into_iter().enumerate() {
                let item = Rect::from_min_size(pos2(x, rect.bottom() - size.y), size);
                x += size.x + gap;
                let resp = ui.interact(item, ui.id().with(("md_pic", line, r, i)), Sense::click());
                let target = match pic {
                    Pic::Tex(id, alt) => {
                        ui.painter().image(id, item, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                        if !alt.is_empty() {
                            resp.clone().on_hover_text(alt);
                        }
                        link
                    }
                    Pic::Spin => {
                        ui::spinner(ui, item.center(), 8.0, self.theme.text_dim);
                        link
                    }
                    Pic::Label(galley, target) => {
                        ui.painter().galley(item.min, galley, self.theme.text_dim);
                        target
                    }
                };
                if let Some(target) = target {
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        self.follow(&target);
                    }
                }
                if resp.double_clicked() {
                    self.out.push(Out::Reveal(line));
                }
            }
        }
    }

    fn display_math(&mut self, ui: &mut Ui, tex: &str, line: usize) {
        let resp = match self.formula(ui, tex, true, self.size) {
            Ok(b) => {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), b.ascent + b.descent + 8.0), Sense::click());
                let x = (rect.center().x - b.width / 2.0).max(rect.left());
                math::paint(ui.painter(), &b, pos2(x, rect.top() + 4.0 + b.ascent), self.theme.text);
                resp
            }
            Err(error) => {
                let galley = ui.painter().layout(tex.trim().to_owned(), FontId::monospace(self.size * 0.92), self.theme.error, ui.available_width());
                let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::click());
                ui.painter().galley(rect.min, galley, self.theme.error);
                resp.on_hover_text(error)
            }
        };
        if resp.double_clicked() {
            self.out.push(Out::Reveal(line));
        }
    }
}

enum Pic {
    Tex(egui::TextureId, String),
    Spin,
    Label(Arc<egui::Galley>, Option<String>),
}

type Job = (LayoutJob, Vec<(usize, usize, String)>, Vec<(usize, Mark)>);

enum Mark {
    Math(Arc<MathBox>),
    Kbd(usize),
    Tip(usize, String),
}

fn dims(natural: Vec2, size: [Option<Len>; 2], avail: f32) -> Vec2 {
    let natural = natural.max(vec2(1.0, 1.0));
    let px = |len: Option<Len>, full: f32| {
        len.map(|l| match l {
            Len::Px(v) => v,
            Len::Pct(p) => full * p / 100.0,
        })
    };
    let (w, h) = (px(size[0], avail), px(size[1].filter(|l| matches!(l, Len::Px(_))), 0.0));
    let out = match (w, h) {
        (Some(w), Some(h)) => vec2(w, h),
        (Some(w), None) => vec2(w, w * natural.y / natural.x),
        (None, Some(h)) => vec2(h * natural.x / natural.y, h),
        (None, None) => natural,
    };
    if out.x > avail && out.x > 0.0 { out * (avail / out.x) } else { out }
}

fn glyph_at(galley: &egui::Galley, index: usize) -> Option<(Pos2, Rect)> {
    let mut n = 0;
    for row in &galley.rows {
        let len = row.row.glyphs.len();
        if index < n + len {
            let g = &row.row.glyphs[index - n];
            let base = row.pos + g.pos.to_vec2();
            return Some((base, Rect::from_min_size(pos2(base.x, base.y - g.font_ascent), vec2(g.advance_width, g.font_height))));
        }
        n += len + row.ends_with_newline as usize;
    }
    None
}

fn cells(galley: &egui::Galley, start: usize, end: usize) -> Vec<Rect> {
    let mut out: Vec<Rect> = vec![];
    for (_, cell) in (start..end).filter_map(|i| glyph_at(galley, i)) {
        match out.last_mut() {
            Some(last) if (last.top() - cell.top()).abs() < 0.5 => *last = last.union(cell),
            _ => out.push(cell),
        }
    }
    out
}

fn select(ui: &Ui, texts: &[Shown], down: Option<usize>, pick: &mut Option<Pick>) {
    let (pressed, held, pos, shift) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.interact_pos(), i.modifiers.shift));
    let old = *pick;
    let at = |n: usize, pos: Pos2| (n, usize::from(texts[n].2.cursor_from_pos(pos - texts[n].1).index));
    if pressed {
        *pick = match (down, pos) {
            (Some(n), Some(pos)) => Some(match *pick {
                Some(p) if shift => Pick { head: at(n, pos), unit: None, held: true, ..p },
                _ => {
                    let (n, c) = at(n, pos);
                    match ui::press_count(ui, ui.id().with("md_select"), pos) {
                        1 => Pick { anchor: (n, c), head: (n, c), unit: None, held: true },
                        count => {
                            let (a, b) = span(texts[n].2.text(), c, count);
                            Pick { anchor: (n, a), head: (n, b), unit: Some((count, (n, a), (n, b))), held: true }
                        }
                    }
                }
            }),
            _ => None,
        };
    } else if let (Some(p), Some(pos)) = (pick.as_mut().filter(|p| p.held && !texts.is_empty()), pos) {
        let (n, c) = hit(texts, pos);
        match p.unit {
            Some((count, a, b)) => {
                let (c, d) = span(texts[n].2.text(), c, count);
                (p.anchor, p.head) = if (n, c) < a { (b, (n, c)) } else { (a, (n, d).max(b)) };
            }
            None => p.head = (n, c),
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        ui::drag_scroll(ui, ui.clip_rect().expand2(vec2(f32::INFINITY, 0.0)), pos);
    }
    if let Some(p) = pick.as_mut().filter(|_| !held) {
        p.held = false;
    }
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        *pick = None;
    }
    if ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy | egui::Event::Cut)))
        && let Some(text) = pick.and_then(|p| copied(texts, p))
    {
        ui.ctx().copy_text(text);
    }
    if *pick != old {
        ui.ctx().request_repaint();
    }
}

fn hit(texts: &[Shown], pos: Pos2) -> (usize, usize) {
    let gap = |r: &Rect| (r.left() - pos.x).max(pos.x - r.right()).max(0.0);
    let row = texts.iter().enumerate().filter(|t| t.1.0.y_range().contains(pos.y)).min_by(|a, b| gap(&a.1.0).total_cmp(&gap(&b.1.0)));
    if let Some((n, (_, origin, galley))) = row {
        return (n, usize::from(galley.cursor_from_pos(pos - *origin).index));
    }
    texts.iter().rposition(|t| t.0.bottom() <= pos.y).map_or((0, 0), |n| (n, texts[n].2.text().chars().count()))
}

fn span(text: &str, at: usize, count: u8) -> (usize, usize) {
    let chars: Vec<char> = text.chars().collect();
    let at = at.min(chars.len());
    if count > 2 {
        let a = chars[..at].iter().rposition(|c| *c == '\n').map_or(0, |i| i + 1);
        return (a, chars[at..].iter().position(|c| *c == '\n').map_or(chars.len(), |i| at + i));
    }
    let class = |c: char| if c.is_alphanumeric() || c == '_' { 0 } else if c == '\n' { 1 } else if c.is_whitespace() { 2 } else { 3 };
    let i = match at {
        _ if at < chars.len() && (at == 0 || class(chars[at]) == 0 || class(chars[at - 1]) != 0) => at,
        0 => return (0, 0),
        _ => at - 1,
    };
    let kind = class(chars[i]);
    if kind == 1 {
        return (at, at);
    }
    let a = chars[..i].iter().rposition(|c| class(*c) != kind).map_or(0, |j| j + 1);
    (a, chars[i..].iter().position(|c| class(*c) != kind).map_or(chars.len(), |j| i + j))
}

fn copied(texts: &[Shown], pick: Pick) -> Option<String> {
    let (from, to) = if pick.anchor <= pick.head { (pick.anchor, pick.head) } else { (pick.head, pick.anchor) };
    let (mut out, mut last) = (String::new(), None::<Rect>);
    for (n, (rect, _, galley)) in texts.iter().enumerate().take(to.0 + 1).skip(from.0) {
        let a = if n == from.0 { from.1 } else { 0 };
        let b = if n == to.0 { to.1 } else { usize::MAX };
        let part: String = galley.text().chars().skip(a).take(b.saturating_sub(a)).collect();
        if part.is_empty() {
            continue;
        }
        if let Some(last) = last {
            if rect.top() >= last.bottom() - 0.5 {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            } else if !out.ends_with(char::is_whitespace) && !part.starts_with(char::is_whitespace) {
                out.push(' ');
            }
        }
        out.push_str(&part);
        last = Some(*rect);
    }
    (!out.is_empty()).then_some(out)
}

impl MdTab {
    pub fn sync(&mut self, buf: &Document, now: f64) -> Option<f64> {
        if self.shown == Some(buf.version) {
            return None;
        }
        if self.shown.is_some() {
            if self.seen != buf.version {
                (self.seen, self.changed) = (buf.version, now);
            }
            let wait = DEBOUNCE - (now - self.changed);
            if wait > 0.0 {
                return Some(wait);
            }
        }
        self.blocks = parse(&buf.rope.to_string());
        self.shown = Some(buf.version);
        self.code.clear();
        self.math.clear();
        None
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect, buf: &Document, top: usize, size: f32) -> Vec<Out> {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme.bg);
        if let Some(wait) = self.sync(buf, ui.input(|i| i.time)) {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(wait));
        }
        let key = [theme.text, theme.syntax.keyword, theme.syntax.string, theme.syntax.comment];
        if self.code_key.replace(key) != Some(key) {
            self.code.clear();
        }
        let mut area = ScrollArea::vertical().id_salt("markdown_preview").auto_shrink(false);
        if let Some(y) = self.scroll_to.take() {
            area = area.vertical_scroll_offset(y);
        } else if self.followed != Some(top) {
            self.followed = Some(top);
            area = area.vertical_scroll_offset(y_for_line(&self.marks, top as f32).max(0.0));
        }
        let dir = buf.path.as_deref().and_then(Path::parent).unwrap_or(Path::new("")).to_path_buf();
        let blocks = std::mem::take(&mut self.blocks);
        let mut paint = Paint {
            theme,
            size,
            dir: &dir,
            top: 0.0,
            gap: 8.0,
            marks: vec![],
            anchors: vec![],
            old: &self.anchors,
            images: &mut self.images,
            code: &mut self.code,
            out: vec![],
            scroll_to: None,
            halign: Align::Min,
            math: &mut self.math,
            spaces: HashMap::new(),
            details: &mut self.details,
            compact: None,
            pick: self.pick,
            texts: vec![],
            down: None,
        };
        let pad = ((rect.width() - 860.0) / 2.0).max(24.0);
        let column = Rect::from_min_max(pos2(rect.left() + pad, rect.top()), pos2(rect.right() - pad, rect.bottom()));
        ui.scope_builder(UiBuilder::new().max_rect(column), |ui| {
            area.show(ui, |ui| {
                ui.add_space(20.0);
                paint.top = ui.min_rect().top();
                paint.blocks(ui, &blocks);
                select(ui, &paint.texts, paint.down, &mut self.pick);
                ui.add_space(40.0);
            });
        });
        let (marks, anchors, scroll_to, out) = (paint.marks, paint.anchors, paint.scroll_to, paint.out);
        (self.marks, self.anchors, self.blocks) = (marks, anchors, blocks);
        if scroll_to.is_some() {
            self.scroll_to = scroll_to;
            ui.ctx().request_repaint();
        }
        out
    }

    pub(super) fn compact(blocks: Vec<Block>) -> Self {
        Self { blocks, ..Default::default() }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    pub(super) fn compact_ui(&mut self, ui: &mut Ui, theme: &Theme, code: &FontId) {
        let size = egui::TextStyle::Body.resolve(ui.style()).size;
        self.blocks_ui(ui, theme, size, Path::new(""), Some(code.clone()));
    }

    pub(super) fn cell_ui(&mut self, ui: &mut Ui, theme: &Theme, size: f32, dir: &Path) -> Vec<Out> {
        self.blocks_ui(ui, theme, size, dir, None)
    }

    fn blocks_ui(&mut self, ui: &mut Ui, theme: &Theme, size: f32, dir: &Path, compact: Option<FontId>) -> Vec<Out> {
        let key = [theme.text, theme.syntax.keyword, theme.syntax.string, theme.syntax.comment];
        if self.code_key.replace(key) != Some(key) {
            self.code.clear();
        }
        let mut paint = Paint {
            theme,
            size,
            dir,
            top: 0.0,
            gap: 6.0,
            marks: vec![],
            anchors: vec![],
            old: &[],
            images: &mut self.images,
            code: &mut self.code,
            out: vec![],
            scroll_to: None,
            halign: Align::Min,
            math: &mut self.math,
            spaces: HashMap::new(),
            details: &mut self.details,
            compact,
            pick: self.pick,
            texts: vec![],
            down: None,
        };
        for (n, block) in self.blocks.iter().enumerate() {
            if n > 0 {
                ui.add_space(paint.gap);
            }
            paint.block(ui, block);
        }
        select(ui, &paint.texts, paint.down, &mut self.pick);
        paint.out
    }
}

impl Editors {
    pub(super) fn open_preview(&mut self, side: bool) {
        let Some((g, t)) = self.active_tab() else { return };
        let doc = self.groups[g].tabs[t].doc;
        let markdown = self.docs.get(&doc).is_some_and(|d| d.buf.path.as_deref().is_some_and(is_markdown));
        if self.groups[g].tabs[t].md.is_some() || !markdown {
            return;
        }
        let to = match side {
            true => self.neighbor(g, Dir::Right).unwrap_or_else(|| self.split_group(g, Dir::Right)),
            false => g,
        };
        self.show_preview(doc, to);
    }

    pub fn open_markdown_text(&mut self, title: &str, text: &str) {
        let shown = self.text_doc(title).and_then(|id| self.groups.iter().enumerate().find_map(|(g, group)| Some((g, group.tabs.iter().position(|t| t.doc == id && t.md.is_some())?))));
        if let Some((g, t)) = shown {
            (self.active, self.groups[g].active, self.want_focus) = (g, t, true);
            return;
        }
        self.open_text_as(title, text, Some(Path::new("notes.md")), false);
        if let Some((g, t)) = self.active_tab() {
            self.groups[g].tabs[t].md = Some(Default::default());
        }
    }

    fn show_preview(&mut self, doc: u64, group: usize) {
        self.active = group.min(self.groups.len() - 1);
        match self.groups[self.active].tabs.iter().position(|t| t.doc == doc && t.md.is_some()) {
            Some(t) => {
                self.groups[self.active].active = t;
                self.want_focus = true;
            }
            None => {
                self.add_tab(doc, vec![Sel::caret(0)]);
                self.groups[self.active].tabs.last_mut().into_iter().for_each(|tab| tab.md = Some(Default::default()));
            }
        }
    }

    pub(super) fn after_previews(&mut self) {
        for (g, doc, out) in std::mem::take(&mut self.previews) {
            match out {
                Out::Open(path) => {
                    self.active = g.min(self.groups.len() - 1);
                    self.open(&path);
                }
                Out::Preview(path) => {
                    let id = self.find_doc(&path).unwrap_or_else(|| self.insert_pending(&path));
                    self.show_preview(id, g);
                }
                Out::Reveal(line) => {
                    let Some(at) = self.docs.get(&doc).map(|d| d.buf.line_start(line)) else { continue };
                    for tab in self.groups.iter_mut().flat_map(|g| &mut g.tabs).filter(|t| t.doc == doc && t.md.is_none() && t.diff.is_none()) {
                        tab.sels = vec![Sel::caret(at)];
                        tab.reveal = Some(at);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(spans: &[Span]) -> String {
        plain(spans)
    }

    fn only(source: &str) -> Block {
        let mut blocks = parse(source);
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        blocks.remove(0)
    }

    #[test]
    fn parses_headings_inline_styles_links_and_breaks() {
        let blocks = parse("# Hello *World*\n\nSome **bold** ~~gone~~ `code` [site](https://a.b/c) and ![alt](img.png)  \nnext\\\nline\n");
        let Kind::Heading(1, anchor, spans) = &blocks[0].kind else { panic!("{blocks:?}") };
        assert_eq!((anchor.as_str(), text(spans).as_str()), ("hello-world", "Hello World"));
        assert!(matches!(&spans[1], Span::Text(t, s) if t == "World" && s.italic));
        let Kind::Para(spans) = &blocks[1].kind else { panic!() };
        assert_eq!(blocks[1].line, 2);
        assert!(spans.iter().any(|s| matches!(s, Span::Text(t, st) if t == "bold" && st.bold)));
        assert!(spans.iter().any(|s| matches!(s, Span::Text(t, st) if t == "gone" && st.strike)));
        assert!(spans.iter().any(|s| matches!(s, Span::Text(t, st) if t == "code" && st.code)));
        assert!(spans.iter().any(|s| matches!(s, Span::Text(t, st) if t == "site" && st.link.as_deref() == Some("https://a.b/c"))));
        assert!(spans.iter().any(|s| matches!(s, Span::Image { url, alt, .. } if url == "img.png" && alt == "alt")));
        assert_eq!(spans.iter().filter(|s| matches!(s, Span::Break(true))).count(), 2);
    }

    #[test]
    fn parses_nested_and_task_lists() {
        let Kind::List(None, items) = only("- one\n  - inner\n- [x] done\n- [ ] todo\n").kind else { panic!() };
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].task, None);
        assert!(matches!(&items[0].blocks[0].kind, Kind::Para(s) if text(s) == "one"));
        assert!(matches!(&items[0].blocks[1].kind, Kind::List(None, inner) if inner.len() == 1));
        assert_eq!((items[1].task, items[2].task), (Some(true), Some(false)));
        let Kind::List(Some(3), items) = only("3. a\n4. b\n").kind else { panic!() };
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn parses_code_quotes_rules_html_and_footnotes() {
        assert_eq!(only("```rust\nfn a() {}\n```\n").kind, Kind::Code("rust".into(), "fn a() {}\n".into()));
        assert_eq!(only("    indented\n").kind, Kind::Code(String::new(), "indented\n".into()));
        let Kind::Quote(inner) = only("> quoted\n> > deeper\n").kind else { panic!() };
        assert!(matches!(&inner[0].kind, Kind::Para(s) if text(s) == "quoted"));
        assert!(matches!(&inner[1].kind, Kind::Quote(_)));
        assert_eq!(only("---\n").kind, Kind::Rule);
        assert!(matches!(only("<div>raw</div>\n").kind, Kind::Para(s) if text(&s) == "raw"));
        let blocks = parse("Text[^1]\n\n[^1]: The note\n");
        assert!(matches!(&blocks[0].kind, Kind::Para(s) if s.contains(&Span::Note("1".into()))));
        assert!(matches!(&blocks[1].kind, Kind::Note(label, inner) if label == "1" && inner.len() == 1));
    }

    #[test]
    fn parses_tables_with_alignment() {
        let Kind::Table(aligns, head, rows) = only("| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |\n| x | y | z |\n").kind else { panic!() };
        assert_eq!(aligns, [Alignment::Left, Alignment::Center, Alignment::Right]);
        assert_eq!(head.iter().map(|c| text(c)).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(rows.len(), 2);
        assert_eq!(text(&rows[1][2]), "z");
    }

    #[test]
    fn maps_blocks_to_source_lines() {
        let blocks = parse("# One\n\npara\n\n- a\n- b\n\n```\ncode\n```\n");
        assert_eq!(blocks.iter().map(|b| b.line).collect::<Vec<_>>(), [0, 2, 4, 7]);
        let marks = [(0, 0.0), (2, 100.0), (6, 300.0)];
        assert_eq!(y_for_line(&marks, 0.0), 0.0);
        assert_eq!(y_for_line(&marks, 1.0), 50.0);
        assert_eq!(y_for_line(&marks, 4.0), 200.0);
        assert_eq!(y_for_line(&marks, 99.0), 300.0);
        assert_eq!(y_for_line(&[], 5.0), 0.0);
    }

    #[test]
    fn resolves_links() {
        let dir = Path::new("docs/guide");
        assert_eq!(resolve(dir, "https://x.y/z"), Link::Web("https://x.y/z".into()));
        assert_eq!(resolve(dir, "#My Heading!"), Link::Anchor("my-heading".into()));
        assert_eq!(resolve(dir, "../img/a%20b.png#top"), Link::File(PathBuf::from("docs/img/a b.png")));
        assert_eq!(resolve(dir, "./other.md"), Link::File(PathBuf::from("docs/guide/other.md")));
        assert_eq!(resolve(dir, "//cdn.example/logo.png"), Link::Web("https://cdn.example/logo.png".into()));
        assert_eq!(resolve(dir, "mailto:a@b.c"), Link::None);
        assert_eq!(resolve(dir, ""), Link::None);
        assert!(is_markdown(Path::new("a/README.MD")) && !is_markdown(Path::new("a.txt")));
    }

    #[test]
    fn debounces_edits_and_parses_the_first_time_at_once() {
        let mut buf = Document::from_text("# a\n", "a.md".into());
        let mut tab = MdTab::default();
        assert_eq!(tab.sync(&buf, 0.0), None);
        assert_eq!(tab.blocks.len(), 1);
        buf.apply(&mut vec![super::super::buffer::Sel::caret(3)], vec![(3, 3, "b".into())], super::super::buffer::Kind::Type, super::super::buffer::After::Carets);
        assert!(tab.sync(&buf, 1.0).is_some_and(|w| w > 0.0));
        assert!(tab.sync(&buf, 1.1).is_some());
        assert!(matches!(&tab.blocks[0].kind, Kind::Heading(_, _, s) if text(s) == "a"));
        assert_eq!(tab.sync(&buf, 1.3), None);
        assert!(matches!(&tab.blocks[0].kind, Kind::Heading(_, _, s) if text(s) == "ab"));
    }

    #[test]
    fn renders_every_construct_without_panicking() {
        let source = "# Title\n\npara **b** *i* `c` [l](#title) ![x](https://e/x.png)\n\n- [x] a\n  1. n\n\n> q\n\n```rust\nfn a() {}\n```\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n---\n\nnote[^1]\n\n[^1]: text\n\n<b>raw</b>\n";
        let ctx = egui::Context::default();
        let (theme, buf, mut tab) = (Theme::dark(), Document::from_text(source, "a.md".into()), MdTab::default());
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                tab.ui(ui, &theme, Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0)), &buf, 0, 14.0);
            });
            out.textures_delta.clear();
        }
        assert!(tab.marks.len() >= 8 && tab.anchors.iter().any(|a| a.0 == "title"));
        assert!(tab.marks.windows(2).all(|w| w[0].1 <= w[1].1));
    }

    #[test]
    fn parses_inline_display_and_fenced_math() {
        let Kind::Para(spans) = only("Cost $5 and $x^2$ then $$\\frac{a}{b}$$ end\n").kind else { panic!() };
        assert!(spans.contains(&Span::Math("x^2".into(), false)) && spans.contains(&Span::Math("\\frac{a}{b}".into(), true)));
        assert!(text(&spans).starts_with("Cost $5 and"));
        assert_eq!(only("```math\na^2\n```\n").kind, Kind::Code("math".into(), "a^2\n".into()));
        assert!(matches!(only("Just $ one dollar\n").kind, Kind::Para(s) if s.iter().all(|s| !matches!(s, Span::Math(..)))));
    }

    #[test]
    fn renders_html_and_math_and_toggles_details() {
        let source = "<p align=\"center\"><img src=\"missing.png\" width=\"50%\"> <b>bold</b></p>\n\n<details>\n<summary>More</summary>\n\nHidden text\n\n</details>\n\nInline $\\frac{a}{b} + x^2$ and <kbd>Ctrl</kbd> H<sub>2</sub>O.\n\n$$\n\\sum_{i=1}^n i = \\frac{n(n+1)}{2}\n$$\n\n```math\n\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}\n```\n\n$\\unknown$\n";
        let ctx = egui::Context::default();
        let (theme, buf, mut tab) = (Theme::dark(), Document::from_text(source, "a.md".into()), MdTab::default());
        let preview = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0));
        let frame = |tab: &mut MdTab, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(preview), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                tab.ui(ui, &theme, preview, &buf, 0, 14.0);
            });
            out.textures_delta.clear();
            let (mut found, mut rects) = (vec![], vec![]);
            texts(&out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>(), &mut found, &mut rects);
            found
        };
        frame(&mut tab, vec![]);
        let found = frame(&mut tab, vec![]);
        assert!(found.iter().any(|f| f.0 == "bold") && found.iter().any(|f| f.0 == "\\unknown"), "{found:?}");
        assert!(!found.iter().any(|f| f.0.contains("Hidden")) && !found.iter().any(|f| f.0.contains("\\frac")));
        assert!(found.iter().any(|f| f.0 == "∑") && found.iter().filter(|f| f.0 == "n").count() >= 2);
        assert!(tab.marks.last().is_some_and(|m| m.1 > 200.0));
        let at = found.iter().find(|f| f.0 == "More").unwrap().1.center();
        let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&mut tab, vec![egui::Event::PointerMoved(at), click(true)]);
        frame(&mut tab, vec![click(false)]);
        let found = frame(&mut tab, vec![]);
        assert!(found.iter().any(|f| f.0.contains("Hidden")), "{found:?}");
    }

    #[test]
    fn drag_selects_text_across_blocks_and_copies_it() {
        let ctx = egui::Context::default();
        let (theme, buf, mut tab) = (Theme::dark(), Document::from_text("First words

```
code
```

Last words
", "a.md".into()), MdTab::default());
        let preview = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0));
        let frame = |tab: &mut MdTab, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(preview), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                tab.ui(ui, &theme, preview, &buf, 0, 14.0);
            });
            out.textures_delta.clear();
            let (mut found, mut rects) = (vec![], vec![]);
            texts(&out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>(), &mut found, &mut rects);
            let copied = out.platform_output.commands.into_iter().find_map(|c| match c {
                egui::OutputCommand::CopyText(text) => Some(text),
                _ => None,
            });
            (found, copied)
        };
        frame(&mut tab, vec![]);
        let (found, _) = frame(&mut tab, vec![]);
        let rect = |text: &str| found.iter().find(|f| f.0.starts_with(text)).unwrap().1;
        let (from, to) = (rect("First").left_center() + vec2(1.0, 0.0), rect("Last").right_center() - vec2(1.0, 0.0));
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&mut tab, vec![egui::Event::PointerMoved(from), button(from, true)]);
        frame(&mut tab, vec![egui::Event::PointerMoved(to)]);
        frame(&mut tab, vec![button(to, false)]);
        let (_, copied) = frame(&mut tab, vec![egui::Event::Copy]);
        let copied = copied.expect("the selection is copied");
        assert!(copied.starts_with("First words") && copied.contains("code") && copied.ends_with("Last words"), "{copied:?}");
    }

    fn preview(ctx: &egui::Context, tab: &mut MdTab, buf: &Document, rect: Rect, events: Vec<egui::Event>) -> (Vec<egui::Shape>, Option<String>, bool, bool) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0))), events, ..Default::default() };
        let mut reveal = false;
        let mut out = ctx.run_ui(input, |ui| {
            reveal = tab.ui(ui, &Theme::dark(), rect, buf, 0, 14.0).iter().any(|o| matches!(o, Out::Reveal(_)));
        });
        out.textures_delta.clear();
        let copied = out.platform_output.commands.iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
        let repaint = out.viewport_output.values().any(|v| v.repaint_delay.is_zero());
        (out.shapes.into_iter().map(|c| c.shape).collect(), copied, reveal, repaint)
    }

    #[test]
    #[cfg(windows)]
    fn pictures_on_other_computers_are_not_read() {
        let local = Path::new(r"C:\docs");
        for url in [r"\\evil\share\a.png", r"/\evil\share\a.png", r"\/evil\share\a.png", r"\\%3F\UNC\evil\share\a.png", r"\\.\pipe\a.png", "%5C%5Cevil/share/a.png", "%2F%2Fevil/share/a.png"] {
            let Link::File(path) = resolve(local, url) else { continue };
            assert!(!on_this_computer(&path, local), "{url} {path:?}");
        }
        for url in ["a.png", "../img/a.png", r"D:\img\a.png", "/img/a.png"] {
            let Link::File(path) = resolve(local, url) else { panic!("{url}") };
            assert!(on_this_computer(&path, local), "{url} {path:?}");
        }
        let share = Path::new(r"\\server\share\docs");
        assert!(matches!(resolve(share, "a.png"), Link::File(path) if on_this_computer(&path, share)));
        assert!(!on_this_computer(Path::new(r"\\evil\share\a.png"), share));
    }

    #[test]
    fn ten_thousand_levels_neither_crash_nor_hang() {
        let n = 10_000;
        let sources = [
            format!("{}a", ">".repeat(n)),
            format!("{}a", "- ".repeat(n)),
            format!("{}a", "1. ".repeat(n)),
            format!("{}a", "> - ".repeat(n)),
            format!("{}a", "<blockquote>".repeat(n)),
            format!("{}a", "<div align=center>".repeat(n)),
            format!("{}a", "<details open>".repeat(n)),
            format!("{}a", "<ul><li>".repeat(n)),
            format!("{}a{}\n\nb", "<blockquote>".repeat(n), "</blockquote>".repeat(n)),
            (1..40).map(|i| format!("{}<blockquote>\n{}\n", "> ".repeat(i), "> ".repeat(i))).collect::<String>() + &"> ".repeat(40) + "a",
            format!("{}a{}", "*b **c ".repeat(n / 2), "** *".repeat(n / 2)),
            format!("{}a{}", "![b".repeat(n), "](c)".repeat(n)),
            format!("{}a", "<b>".repeat(n)),
            format!("${}x$", "\\hat".repeat(n)),
            format!("$x{}$", "'".repeat(n)),
        ];
        let run = move || {
            for source in sources {
                let start = std::time::Instant::now();
                let (buf, mut tab, ctx) = (Document::from_text(&source, "a.md".into()), MdTab::default(), egui::Context::default());
                let (shapes, ..) = preview(&ctx, &mut tab, &buf, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), vec![]);
                assert!(!shapes.is_empty());
                drop(tab);
                let took = start.elapsed();
                println!("{took:?} {}", &source[..12]);
                assert!(took < Duration::from_secs(if cfg!(debug_assertions) { 20 } else { 5 }), "{took:?} {}", &source[..12]);
            }
        };
        std::thread::Builder::new().stack_size(1 << 20).spawn(run).unwrap().join().unwrap();
    }

    #[test]
    fn deep_levels_keep_their_text() {
        fn depth(blocks: &[Block]) -> usize {
            blocks.iter().map(|b| match &b.kind {
                Kind::Quote(inner) => 1 + depth(inner),
                Kind::List(_, items) => 1 + items.iter().map(|i| depth(&i.blocks)).max().unwrap_or(0),
                _ => 0,
            }).max().unwrap_or(0)
        }
        for open in ["> ", "- ", "<blockquote>"] {
            let blocks = parse(&format!("{}deep\n\nafter", open.repeat(100)));
            assert_eq!(depth(&blocks), MAX_DEPTH, "{open}");
            assert!(format!("{blocks:?}").contains("deep") && format!("{blocks:?}").contains("after"), "{open}");
        }
        assert_eq!(depth(&parse(&format!("{}a", "> ".repeat(10)))), 10);
        assert!(format!("{:?}", parse(&format!("{}a{} tail", "*b **c ".repeat(50), "** *".repeat(50)))).contains("tail"));
    }

    fn spot(shapes: &[egui::Shape], text: &str, index: usize) -> Option<Pos2> {
        shapes.iter().find_map(|shape| match shape {
            egui::Shape::Text(t) if t.galley.job.text == text => Some(t.pos + t.galley.pos_from_cursor(CCursor::new(index)).center().to_vec2()),
            egui::Shape::Vec(inner) => spot(inner, text, index),
            _ => None,
        })
    }

    fn press(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    #[test]
    fn multi_presses_select_words_and_lines_and_drags_extend_them_across_blocks() {
        let ctx = egui::Context::default();
        let (buf, mut tab) = (Document::from_text("alpha beta gamma\n\n```\nlet value = 1\nnext line\n```\n\ndelta epsilon\n", "a.md".into()), MdTab::default());
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0));
        preview(&ctx, &mut tab, &buf, rect, vec![]);
        let shapes = preview(&ctx, &mut tab, &buf, rect, vec![]).0;
        let at = |text: &str, index: usize| spot(&shapes, text, index).unwrap();
        let code = "let value = 1\nnext line\n";
        let mut presses = |from: Pos2, count: usize, to: Option<Pos2>| {
            let mut reveal = preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::PointerMoved(from)]).2;
            for i in 0..count {
                reveal |= preview(&ctx, &mut tab, &buf, rect, vec![press(from, true)]).2;
                if i + 1 < count {
                    reveal |= preview(&ctx, &mut tab, &buf, rect, vec![press(from, false)]).2;
                }
            }
            if let Some(to) = to {
                for step in [0.5, 1.0] {
                    reveal |= preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::PointerMoved(from + (to - from) * step)]).2;
                }
            }
            reveal |= preview(&ctx, &mut tab, &buf, rect, vec![press(to.unwrap_or(from), false)]).2;
            for _ in 0..30 {
                preview(&ctx, &mut tab, &buf, rect, vec![]);
            }
            assert!(!reveal, "a plain multi-press does not jump to the source");
            preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::Copy]).1.unwrap_or_default()
        };
        assert_eq!(presses(at("alpha beta gamma", 8), 2, None), "beta");
        assert_eq!(presses(at("alpha beta gamma", 8), 2, Some(at("delta epsilon", 2))), "beta gamma\nlet value = 1\nnext line\ndelta");
        assert_eq!(presses(at("alpha beta gamma", 13), 2, Some(at("alpha beta gamma", 1))), "alpha beta gamma");
        assert_eq!(presses(at(code, 6), 2, None), "value");
        assert_eq!(presses(at(code, 6), 3, None), "let value = 1");
        assert_eq!(presses(at(code, 16), 3, Some(at(code, 2))), "let value = 1\nnext line");
        let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
        let from = at("delta epsilon", 2);
        let mut reveal = false;
        for pressed in [true, false, true, false] {
            let event = egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed, modifiers: ctrl };
            reveal |= preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::ModifiersChanged(ctrl), event]).2;
        }
        assert!(reveal, "ctrl+double-click jumps to the source");
    }

    #[test]
    fn the_wheel_and_the_edges_scroll_a_selection_drag_and_extend_it() {
        let source: String = (0..120).map(|n| format!("line {n}\n\n")).collect();
        let buf = Document::from_text(&source, "a.md".into());
        let last = |copied: Option<String>| -> usize {
            let copied = copied.expect("the selection is copied");
            assert!(copied.starts_with("line 0"), "{copied:?}");
            copied.lines().last().and_then(|l| l.strip_prefix("line ")).and_then(|n| n.parse().ok()).unwrap()
        };
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 400.0));
        let start = |ctx: &egui::Context, tab: &mut MdTab| {
            preview(ctx, tab, &buf, rect, vec![]);
            let from = spot(&preview(ctx, tab, &buf, rect, vec![]).0, "line 0", 0).unwrap() + vec2(1.0, 0.0);
            preview(ctx, tab, &buf, rect, vec![egui::Event::PointerMoved(from), press(from, true)]);
            from
        };

        let (ctx, mut tab) = (egui::Context::default(), MdTab::default());
        let from = start(&ctx, &mut tab);
        let to = from + vec2(300.0, 60.0);
        preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::PointerMoved(to)]);
        let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -150.0), phase: egui::TouchPhase::Move, modifiers: Default::default() };
        for _ in 0..8 {
            preview(&ctx, &mut tab, &buf, rect, vec![wheel.clone()]);
        }
        for _ in 0..30 {
            preview(&ctx, &mut tab, &buf, rect, vec![]);
        }
        preview(&ctx, &mut tab, &buf, rect, vec![press(to, false)]);
        let wheeled = last(preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::Copy]).1);
        assert!(wheeled > 30, "{wheeled}");

        let (ctx, mut tab) = (egui::Context::default(), MdTab::default());
        let from = start(&ctx, &mut tab);
        let below = pos2(from.x + 300.0, rect.bottom() + 30.0);
        preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::PointerMoved(below)]);
        let mut shown = vec![];
        for _ in 0..60 {
            let (shapes, _, _, repaint) = preview(&ctx, &mut tab, &buf, rect, vec![]);
            assert!(repaint, "a drag held still below the preview keeps repainting");
            shown.push(spot(&shapes, "line 0", 0).unwrap().y);
        }
        assert!(shown.windows(2).all(|w| w[1] <= w[0]) && shown[59] < from.y - 150.0, "{shown:?}");
        preview(&ctx, &mut tab, &buf, rect, vec![press(below, false)]);
        let edged = last(preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::Copy]).1);
        assert!(edged > 20, "{edged}");
    }

    #[test]
    fn sizes_images_from_attributes() {
        let natural = vec2(400.0, 200.0);
        assert_eq!(dims(natural, [None, None], 800.0), natural);
        assert_eq!(dims(natural, [Some(Len::Px(100.0)), None], 800.0), vec2(100.0, 50.0));
        assert_eq!(dims(natural, [None, Some(Len::Px(50.0))], 800.0), vec2(100.0, 50.0));
        assert_eq!(dims(natural, [Some(Len::Pct(50.0)), None], 600.0), vec2(300.0, 150.0));
        assert_eq!(dims(natural, [None, None], 200.0), vec2(200.0, 100.0));
    }

    #[test]
    fn sizes_table_columns_to_content_up_to_a_fair_share() {
        assert_eq!(columns(&[40.0, 100.0], 500.0), [40.0, 100.0]);
        assert_eq!(columns(&[40.0, 900.0, 600.0], 500.0), [40.0, 230.0, 230.0]);
        assert_eq!(columns(&[300.0, 300.0], 200.0), [100.0, 100.0]);
        assert!(columns(&[], 100.0).is_empty());
    }

    fn texts(shapes: &[egui::Shape], out: &mut Vec<(String, Rect, usize)>, rects: &mut Vec<Rect>) {
        for shape in shapes {
            match shape {
                egui::Shape::Text(t) => out.push((t.galley.job.text.clone(), t.galley.rect.translate(t.pos.to_vec2()), t.galley.rows.len())),
                egui::Shape::Rect(r) => rects.push(r.rect),
                egui::Shape::Vec(inner) => texts(inner, out, rects),
                _ => {}
            }
        }
    }

    #[test]
    fn lays_tables_out_inside_the_preview_at_any_width() {
        let long = "a long description that keeps going well past any narrow preview width so it has to wrap";
        let source = format!("| id | description | n |\n|:--|:--|--:|\n| 1 | {long} | **7** |\n| 2 | `short` | 8 |\n");
        for width in [320.0, 1000.0] {
            let ctx = egui::Context::default();
            let (theme, buf, mut tab) = (Theme::dark(), Document::from_text(&source, "a.md".into()), MdTab::default());
            let preview = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 600.0));
            let (mut found, mut rects) = (vec![], vec![]);
            for _ in 0..2 {
                let input = egui::RawInput { screen_rect: Some(preview), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    tab.ui(ui, &theme, preview, &buf, 0, 14.0);
                });
                out.textures_delta.clear();
                (found, rects) = (vec![], vec![]);
                texts(&out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>(), &mut found, &mut rects);
            }
            for rect in found.iter().map(|f| f.1).chain(rects) {
                assert!(rect.left() >= preview.left() - 0.5 && rect.right() <= preview.right() + 0.5, "{width}: {rect:?}");
            }
            let at = |text: &str| found.iter().find(|f| f.0 == text).unwrap_or_else(|| panic!("{text} in {found:?}"));
            let (id, desc, n) = (at("id").1.left(), at("description").1.left(), at("n").1.right());
            assert!(desc - id < n - desc, "{width}: {id} {desc} {n}");
            assert_eq!(at(long).2 > 1, width < 900.0);
            assert!(at("7").1.right() > at("n").1.right() - 1.0);
        }
    }

    #[test]
    fn ctrl_shift_v_opens_the_preview_in_markdown_and_pastes_elsewhere() {
        let dir = std::env::temp_dir().join(format!("halo-md-keys-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (md, rs) = (dir.join("a.md"), dir.join("b.rs"));
        std::fs::write(&md, "# A\n").unwrap();
        std::fs::write(&rs, "fn a() {}\n").unwrap();
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        let theme = Theme::dark();
        let (git, settings) = (crate::git::Git::new(), crate::settings::Settings::default());
        let ctrl_shift = egui::Modifiers { ctrl: true, shift: true, command: true, ..Default::default() };
        let release = egui::Event::Key { key: egui::Key::V, physical_key: Some(egui::Key::V), pressed: false, repeat: false, modifiers: ctrl_shift };
        let run = |editors: &mut Editors, events: Vec<egui::Event>| {
            let mut keys = serde_json::Map::new();
            editors.when_keys(&mut keys);
            crate::command::set_context(keys);
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))), focused: true, events, ..Default::default() };
            let mut cmds = vec![];
            let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &theme, &settings, &git, &mut cmds));
            out.textures_delta.clear();
        };
        for (path, before) in [(&md, "# A\n"), (&rs, "fn a() {}\n")] {
            editors.open(path);
            editors.finish_loads();
            run(&mut editors, vec![]);
            run(&mut editors, vec![]);
            run(&mut editors, vec![egui::Event::ModifiersChanged(ctrl_shift), egui::Event::Paste("pasted".into())]);
            run(&mut editors, vec![release.clone(), egui::Event::ModifiersChanged(Default::default())]);
            let doc = editors.find_doc(path).unwrap();
            let text = editors.docs[&doc].buf.rope.to_string();
            let markdown = path == &md;
            assert_eq!(editors.groups.iter().flat_map(|g| &g.tabs).any(|t| t.doc == doc && t.md.is_some()), markdown, "{path:?}");
            assert_eq!(text == before, markdown, "{path:?} {text:?}");
        }
        crate::command::set_context(Default::default());
        drop(editors);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn frame(ctx: &egui::Context, editors: &mut Editors) {
        let (theme, git, settings) = (Theme::dark(), crate::git::Git::new(), crate::settings::Settings::default());
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))), focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &theme, &settings, &git, &mut vec![]));
        out.textures_delta.clear();
    }

    #[test]
    fn text_opens_once_as_a_read_only_preview() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        editors.open_text("other.txt", "kept", None);
        assert!(editors.groups[0].tabs[0].preview);
        editors.open_markdown_text("Release Notes", "# Release Notes\n\n## [0.2.8]\n\n- new\n");
        editors.open_markdown_text("Release Notes", "# Release Notes\n");
        let tabs: Vec<_> = editors.groups.iter().flat_map(|g| &g.tabs).filter(|t| t.md.is_some()).collect();
        assert!(tabs.len() == 1 && !tabs[0].preview && editors.groups[0].tabs.len() == 2, "the release notes keep the open preview tab");
        let doc = &editors.docs[&tabs[0].doc];
        assert!(doc.buf.read_only && doc.buf.rope.to_string().contains("- new"));
        frame(&ctx, &mut editors);
    }

    #[test]
    fn opens_previews_in_place_and_to_the_side_and_scrolls_the_source() {
        use crate::command::Command;
        let dir = std::env::temp_dir().join(format!("halo-md-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.md"), dir.join("b.md"));
        std::fs::write(&a, "# A

[b](b.md)

text

more
").unwrap();
        std::fs::write(&b, "# B
").unwrap();
        let (ctx, settings) = (egui::Context::default(), crate::settings::Settings::default());
        let mut editors = Editors::new();
        editors.open(&a);
        editors.finish_loads();
        editors.exec(&Command::MarkdownPreview, &settings, &ctx);
        editors.exec(&Command::MarkdownPreview, &settings, &ctx);
        assert_eq!((editors.groups.len(), editors.groups[0].tabs.len()), (1, 2));
        assert!(editors.groups[0].tabs[0].md.is_none() && editors.groups[0].tabs[1].md.is_some());
        assert_eq!(editors.open_tabs()[0].iter().map(|t| t.markdown_preview).collect::<Vec<_>>(), [false, true]);
        editors.groups[0].active = 0;
        editors.exec(&Command::MarkdownPreviewSide, &settings, &ctx);
        assert_eq!(editors.groups.len(), 2);
        assert!(editors.groups[1].tabs[0].md.is_some());
        assert_eq!(editors.pinned_paths(), vec![]);
        frame(&ctx, &mut editors);
        editors.exec(&Command::Paste, &settings, &ctx);
        editors.previews.push((1, editors.groups[1].tabs[0].doc, Out::Reveal(4)));
        editors.after_previews();
        assert_eq!(editors.groups[0].tabs[0].sels[0].head, 16);
        editors.previews.push((1, editors.groups[1].tabs[0].doc, Out::Preview(b.clone())));
        editors.after_previews();
        editors.finish_loads();
        frame(&ctx, &mut editors);
        assert_eq!(editors.groups[1].tabs.len(), 2);
        assert!(editors.groups[1].tabs[1].md.is_some() && editors.docs.len() == 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
