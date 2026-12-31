use super::{Debug, State, Var, Want, vars};
use crate::app::Halo;
use crate::theme::Theme;
use crate::ui;
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Key as Button, Layout, Rect, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const PAGE: usize = 256;
const STEP: usize = 32;
const WRAP: usize = 16;
const MAX_DIMS: usize = 6;
const MAX_VALUES: usize = 1 << 31;
const MAX_ROWS: usize = 100_000;
const MAX_COLUMNS: usize = 4096;
const KEPT: usize = 1024;
const AT_ONCE: usize = 64;
const HOPS: u8 = 3;
const HEAT: f32 = 14.0;
const BAR: f32 = 40.0;
const LINE: f32 = 24.0;

type Key = (Vec<usize>, usize);
type Cell = (String, Option<f64>);
type Stop = (u64, u64, i64);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Ask {
    Look,
    Cast(usize),
    Describe,
    Page { path: Vec<usize>, start: usize, hops: u8 },
    Block { lead: Vec<usize>, row: usize, column: usize },
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Request {
    Evaluate(String),
    Variables(i64, usize, usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Now {
    Ended,
    Running,
    Paused(Stop, bool),
}

#[derive(Debug, PartialEq)]
enum Phase {
    Asking,
    Pointer(String),
    Ready,
    Failed(String),
}

pub struct ArrayView {
    id: u64,
    expression: String,
    draft: String,
    shape: Vec<usize>,
    shape_draft: String,
    shape_error: Option<String>,
    mode: usize,
    lead: Vec<usize>,
    now: Now,
    stop: Option<Stop>,
    ticket: u64,
    phase: Phase,
    python: bool,
    listed: bool,
    probing: bool,
    kind: String,
    dims: Vec<usize>,
    found: Vec<usize>,
    refs: HashMap<Vec<usize>, i64>,
    cells: HashMap<Key, Vec<Cell>>,
    old: HashMap<Key, Vec<Cell>>,
    seen: HashSet<Key>,
    asked: HashSet<Ask>,
    next: Vec<(Ask, Request)>,
    range: Option<(f64, f64)>,
    note: Option<String>,
    drawn: bool,
    focus: bool,
}

pub(super) struct Reply {
    pub view: u64,
    pub ticket: u64,
    pub ask: Ask,
    pub result: Result<Value, String>,
}

fn number(text: &str) -> Option<f64> {
    match text {
        "true" | "True" => return Some(1.0),
        "false" | "False" => return Some(0.0),
        _ => {}
    }
    let word = text.split_whitespace().next()?;
    let value = match word.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok()? as f64,
        None => word.parse().or_else(|_| word.trim_end_matches(['f', 'F', 'u', 'U', 'l', 'L']).parse()).ok()?,
    };
    value.is_finite().then_some(value)
}

fn product(shape: &[usize]) -> Option<usize> {
    shape.iter().try_fold(1usize, |n, d| n.checked_mul(*d)).filter(|n| *n <= MAX_VALUES)
}

pub(super) fn parse_shape(text: &str) -> Result<Vec<usize>, String> {
    let parts: Vec<&str> = text.split(|c: char| c.is_whitespace() || "x*,[]()\u{d7}".contains(c)).filter(|p| !p.is_empty()).collect();
    let shape: Vec<usize> = parts.iter().map(|p| p.parse().ok().filter(|n| *n > 0)).collect::<Option<_>>().ok_or("Type a length or a shape, such as 64 or 8x8.")?;
    match product(&shape) {
        _ if shape.len() > MAX_DIMS => Err(format!("A shape can have up to {MAX_DIMS} dimensions.")),
        None => Err("The shape is too large.".into()),
        Some(_) => Ok(shape),
    }
}

fn shape_text(shape: &[usize]) -> String {
    shape.iter().map(usize::to_string).collect::<Vec<_>>().join(" x ")
}

fn stated(kind: &str, value: &str) -> Option<usize> {
    let digits = |text: &str| text.trim_start().chars().take_while(char::is_ascii_digit).collect::<String>().parse::<usize>().ok();
    let kind = kind.trim_end();
    if kind.ends_with(']') {
        let mut start = kind.len();
        while let Some(open) = kind[..start].trim_end().strip_suffix(']').and_then(|t| t.rfind('[')) {
            start = open;
        }
        if let Some(count) = digits(&kind[start + 1..]) {
            return Some(count);
        }
    }
    ["size=", "size: ", "length ", "length=", "length: ", "len: "].iter().find_map(|mark| value.find(mark).and_then(|at| digits(&value[at + mark.len()..])))
}

fn element(kind: &str) -> Option<String> {
    let mut kind = kind.trim();
    loop {
        let shorter = ["__restrict__", "__restrict", "restrict", "const", "volatile", "&"].iter().find_map(|word| kind.strip_suffix(word));
        match shorter {
            Some(rest) if rest.contains('*') => kind = rest.trim_end(),
            _ => break,
        }
    }
    kind.strip_suffix('*').map(|kind| kind.trim_end().to_owned()).filter(|kind| !kind.is_empty())
}

fn child_index(name: &str) -> Option<usize> {
    name.strip_prefix('[').and_then(|n| n.strip_suffix(']')).unwrap_or(name).parse().ok()
}

fn cell(text: &str) -> Cell {
    let short: String = text.lines().next().unwrap_or_default().chars().take(80).collect();
    let value = number(&short);
    (short, value)
}

fn python_text(result: &str) -> Option<Value> {
    let quote = result.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    let inner = result.strip_prefix(quote)?.strip_suffix(quote)?;
    let (mut out, mut chars) = (String::new(), inner.chars().peekable());
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some('\\' | '\'' | '"')) => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    serde_json::from_str(&out).ok()
}

fn describe(expression: &str) -> String {
    format!(
        "(lambda a:__import__('json').dumps(['array',[int(n) for n in a.shape],str(a.dtype)] if hasattr(a,'shape') and hasattr(a,'dtype') else \
         ['list',(lambda s:[s[0],max(len(r) for r in a[:{MAX_ROWS}] if isinstance(r,(list,tuple)))] if len(s)==2 else s)((lambda f:f(f,a,0))(lambda f,x,d:[len(x)]+(f(f,x[0],d+1) if d<{} and len(x) and isinstance(x[0],(list,tuple)) else []))),type(a).__name__] \
         if isinstance(a,(list,tuple,range)) else ['other',[],type(a).__name__]))({expression})",
        MAX_DIMS - 1
    )
}

fn python_values(expression: &str, values: &str, nested: bool) -> String {
    let body = if nested { format!("[[F(v) for v in r] for r in {values}]") } else { format!("[F(v) for v in {values}]") };
    format!("(lambda a,F:__import__('json').dumps({body}))({expression},lambda v:'%.6g'%v if isinstance(v,float) else str(v)[:40])")
}

impl ArrayView {
    pub(super) fn new(id: u64, expression: String) -> Self {
        Self {
            id,
            draft: expression.clone(),
            focus: expression.is_empty(),
            expression,
            shape: vec![],
            shape_draft: String::new(),
            shape_error: None,
            mode: 0,
            lead: vec![],
            now: Now::Ended,
            stop: None,
            ticket: 0,
            phase: Phase::Asking,
            python: false,
            listed: false,
            probing: false,
            kind: String::new(),
            dims: vec![],
            found: vec![],
            refs: HashMap::new(),
            cells: HashMap::new(),
            old: HashMap::new(),
            seen: HashSet::new(),
            asked: HashSet::new(),
            next: vec![],
            range: None,
            note: None,
            drawn: false,
        }
    }

    pub fn title(&self) -> String {
        match self.expression.is_empty() {
            true => "Array View".into(),
            false => format!("Array: {}", self.expression.chars().take(40).collect::<String>()),
        }
    }

    fn step(&self) -> usize {
        if self.dims.len() == 1 { PAGE } else { STEP }
    }

    fn begin(&mut self) {
        self.ticket += 1;
        if !self.cells.is_empty() {
            self.old = std::mem::take(&mut self.cells);
        }
        (self.refs, self.asked, self.next, self.found) = (HashMap::new(), HashSet::new(), vec![], vec![]);
        (self.range, self.note, self.probing, self.phase) = (None, None, false, Phase::Asking);
        let ask = if self.python { (Ask::Describe, Request::Evaluate(describe(&self.expression))) } else { (Ask::Look, Request::Evaluate(self.expression.clone())) };
        self.next.push(ask);
    }

    fn forget(&mut self) {
        (self.stop, self.dims, self.lead) = (None, vec![], vec![]);
        (self.cells, self.old) = (HashMap::new(), HashMap::new());
        self.ticket += 1;
    }

    fn fail(&mut self, text: String) {
        (self.dims, self.lead, self.cells, self.old, self.next) = (vec![], vec![], HashMap::new(), HashMap::new(), vec![]);
        self.probing = false;
        self.phase = Phase::Failed(text);
    }

    fn finish(&mut self, dims: Vec<usize>) {
        if dims != self.dims {
            self.old.clear();
            self.lead.clear();
        }
        self.lead.resize(dims.len().saturating_sub(2), 0);
        (self.dims, self.phase, self.probing) = (dims, Phase::Ready, false);
        self.asked.clear();
        self.seen.clear();
        self.check_shape();
    }

    fn check_shape(&mut self) {
        self.shape_error = match (self.dims.as_slice(), product(&self.shape)) {
            ([length], Some(count)) if !self.shape.is_empty() && count != *length => Some(format!("The shape {} is {count} values, but this has {length}.", shape_text(&self.shape))),
            _ => None,
        };
        let layout = self.layout().0;
        self.lead.resize(layout.len().saturating_sub(2), 0);
        for (at, size) in self.lead.iter_mut().zip(layout) {
            *at = (*at).min(size.saturating_sub(1));
        }
    }

    fn layout(&self) -> (Vec<usize>, bool) {
        match self.dims.as_slice() {
            [_] if self.shape.len() > 1 && self.shape_error.is_none() && product(&self.shape) == Some(self.dims[0]) => (self.shape.clone(), false),
            [length] => (vec![length.div_ceil(WRAP), WRAP.min((*length).max(1))], true),
            dims => (dims.to_vec(), false),
        }
    }

    fn locate(&self, layout: &[usize], row: usize, column: usize) -> Option<(Key, usize)> {
        let (columns, rows) = (*layout.last()?, layout[layout.len() - 2]);
        if self.dims.len() > 1 {
            let path = self.lead.iter().copied().chain([row]).collect();
            return Some(((path, column / STEP), column % STEP));
        }
        let plane = self.lead.iter().zip(layout).fold(0, |at, (index, size)| at * size + index);
        let at = (plane * rows + row) * columns + column;
        (at < self.dims[0]).then_some(((vec![], at / PAGE), at % PAGE))
    }

    fn store(&mut self, path: &[usize], start: usize, values: Vec<(usize, Cell)>) {
        let step = self.step();
        self.cells.entry((path.to_vec(), start / step)).or_default();
        for (index, cell) in values {
            if let Some(value) = cell.1 {
                let (low, high) = self.range.unwrap_or((value, value));
                self.range = Some((low.min(value), high.max(value)));
            }
            let chunk = self.cells.entry((path.to_vec(), index / step)).or_default();
            if chunk.len() <= index % step {
                chunk.resize(index % step + 1, Cell::default());
            }
            chunk[index % step] = cell;
        }
    }

    pub(super) fn receive(&mut self, ticket: u64, ask: Ask, result: Result<Value, String>) {
        if ticket != self.ticket {
            return;
        }
        let body = match (result, &ask) {
            (Ok(body), _) => body,
            (Err(message), Ask::Look | Ask::Describe | Ask::Cast(_)) => return self.fail(format!("\"{}\" is not available here. {message}", self.expression)),
            (Err(message), _) if self.probing => return self.fail(format!("The values of \"{}\" could not be read. {message}", self.expression)),
            (Err(message), _) => {
                self.old.clear();
                return self.note = Some(format!("Some values could not be read. {message}"));
            }
        };
        match ask {
            Ask::Look => self.looked(&body),
            Ask::Cast(length) => match body["variablesReference"].as_i64().filter(|r| *r > 0) {
                Some(reference) => self.probe(vec![], reference, length),
                None => self.fail(format!("The memory behind \"{}\" could not be read as {length} values.", self.expression)),
            },
            Ask::Describe => self.described(&body),
            Ask::Page { path, start, hops } => self.paged(path, start, hops, &body),
            Ask::Block { lead, row, column } => {
                let Some(Value::Array(rows)) = body["result"].as_str().and_then(python_text) else {
                    self.old.clear();
                    return self.note = Some("Some values are too long to show.".into());
                };
                let cells = |list: &Value, from: usize| list.as_array().into_iter().flatten().enumerate().map(|(i, v)| (from + i, cell(v.as_str().unwrap_or_default()))).collect::<Vec<_>>();
                if self.dims.len() == 1 {
                    return self.store(&[], column, cells(&Value::Array(rows), column));
                }
                for (index, list) in rows.iter().enumerate() {
                    let path: Vec<usize> = lead.iter().copied().chain([row + index]).collect();
                    self.store(&path, column, cells(list, column));
                }
            }
        }
    }

    fn looked(&mut self, body: &Value) {
        let kind = body["type"].as_str().unwrap_or_default();
        let first = self.kind.is_empty();
        self.kind = kind.to_owned();
        let indexed = body["indexedVariables"].as_u64().unwrap_or(0) as usize;
        if let Some(element) = element(kind).filter(|_| indexed == 0) {
            let element_only = element.trim_start_matches("const ").trim();
            if element_only == "void" {
                return self.fail(format!("\"{}\" points to void. Cast it to a typed pointer first, such as (float*){0}.", self.expression));
            }
            let Some(length) = product(&self.shape).filter(|_| !self.shape.is_empty()) else {
                (self.dims, self.lead) = (vec![], vec![]);
                self.focus = first;
                return self.phase = Phase::Pointer(element);
            };
            return self.next.push((Ask::Cast(length), Request::Evaluate(format!("*({element}(*)[{length}])({})", self.expression))));
        }
        match body["variablesReference"].as_i64().filter(|r| *r > 0) {
            Some(reference) => {
                let length = if indexed > 0 { Some(indexed) } else { stated(kind, body["result"].as_str().unwrap_or_default()) };
                self.probe(vec![], reference, length.unwrap_or(0));
            }
            None => self.fail(format!("\"{}\" is a single value, not an array.", self.expression)),
        }
    }

    fn probe(&mut self, path: Vec<usize>, reference: i64, length: usize) {
        self.probing = true;
        self.found.push(length);
        self.refs.insert(path.clone(), reference);
        self.next.push((Ask::Page { path, start: 0, hops: 0 }, Request::Variables(reference, 0, PAGE)));
    }

    fn described(&mut self, body: &Value) {
        let Some(list) = body["result"].as_str().and_then(python_text) else {
            return self.fail(format!("\"{}\" could not be described by the debug adapter.", self.expression));
        };
        let dims: Vec<usize> = list[1].as_array().into_iter().flatten().map(|d| d.as_u64().unwrap_or(0) as usize).collect();
        self.kind = list[2].as_str().unwrap_or_default().to_owned();
        self.listed = list[0] == "list";
        match dims.len() {
            _ if list[0] == "other" => self.fail(format!("\"{}\" is of type {}, not an array.", self.expression, self.kind)),
            0 => self.fail(format!("\"{}\" is a single value, not an array.", self.expression)),
            _ => self.finish(dims),
        }
    }

    fn paged(&mut self, path: Vec<usize>, start: usize, hops: u8, body: &Value) {
        let list = vars(body, "variables");
        let kids: Vec<(usize, &Var)> = list.iter().filter_map(|var| Some((child_index(&var.name)?, var))).collect();
        let depth = path.len();
        if kids.is_empty() {
            let inner: Vec<i64> = list.iter().filter(|v| v.reference > 0).map(|v| v.reference).collect();
            if let ([inner], true) = (inner.as_slice(), hops < HOPS && start == 0) {
                self.refs.insert(path.clone(), *inner);
                let count = if self.probing || depth + 1 < self.dims.len() { PAGE } else { self.step() };
                return self.next.push((Ask::Page { path, start, hops: hops + 1 }, Request::Variables(*inner, start, count)));
            }
            if !self.probing {
                return self.store(&path, start, vec![]);
            }
            let known = self.found.pop().unwrap_or(0);
            return match depth {
                0 if known == 0 && list.is_empty() => self.finish(vec![0]),
                0 => self.fail(format!("\"{}\" has no numbered elements to show.", self.expression)),
                _ => self.finish(self.found.clone()),
            };
        }
        for (index, var) in &kids {
            self.refs.insert(path.iter().copied().chain([*index]).collect(), var.reference);
        }
        let leaves = |kids: &[(usize, &Var)]| kids.iter().map(|(index, var)| (*index, cell(&var.value))).collect::<Vec<_>>();
        if self.probing {
            let last = kids.iter().map(|k| k.0 + 1).max().unwrap_or(0);
            if self.found[depth] < last {
                self.found[depth] = last;
                if last == PAGE {
                    self.note = Some(format!("The adapter gives no length, so only the first {PAGE} values show."));
                }
            }
            let (index, first) = kids[0];
            if first.reference > 0 && depth + 1 < MAX_DIMS && index == 0 {
                let length = if first.indexed > 0 { Some(first.indexed) } else { stated(&first.kind, &first.value) };
                return self.probe([path, vec![0]].concat(), first.reference, length.unwrap_or(0));
            }
            self.finish(self.found.clone());
            return self.store(&path, 0, leaves(&kids));
        }
        if depth + 1 == self.dims.len() {
            return self.store(&path, start, leaves(&kids));
        }
        if depth + 2 == self.dims.len() {
            let widest = kids.iter().filter_map(|(_, var)| if var.indexed > 0 { Some(var.indexed) } else { stated(&var.kind, &var.value) }).max().unwrap_or(0);
            self.dims[depth + 1] = self.dims[depth + 1].max(widest);
        }
    }

    pub(super) fn requests(&mut self, now: Now) -> Vec<(Ask, Request)> {
        self.now = now;
        if !std::mem::take(&mut self.drawn) || self.expression.is_empty() {
            return vec![];
        }
        let Now::Paused(stop, python) = now else {
            self.stop = None;
            return vec![];
        };
        if self.stop != Some(stop) {
            (self.stop, self.python) = (Some(stop), python);
            self.begin();
        }
        if self.phase == Phase::Ready {
            self.pages();
        }
        std::mem::take(&mut self.next)
    }

    fn pages(&mut self) {
        if self.cells.len() > KEPT {
            self.cells.retain(|key, _| self.seen.contains(key));
            self.asked.clear();
        }
        let mut missing: Vec<Key> = self.seen.iter().filter(|key| !self.cells.contains_key(*key)).cloned().collect();
        missing.sort();
        for (path, chunk) in missing {
            if self.next.len() >= AT_ONCE {
                break;
            }
            let start = chunk * self.step();
            let found = match self.python {
                true => Some(self.block(&path, start)),
                false => self.page(path, start),
            };
            if let Some((ask, request)) = found
                && self.asked.insert(ask.clone())
            {
                self.next.push((ask, request));
            }
        }
    }

    fn block(&self, path: &[usize], start: usize) -> (Ask, Request) {
        let Some((row, lead)) = path.split_last() else {
            let end = start + PAGE;
            let values = if self.listed { format!("a[{start}:{end}]") } else { format!("a[{start}:{end}].tolist()") };
            return (Ask::Block { lead: vec![], row: 0, column: start }, Request::Evaluate(python_values(&self.expression, &values, false)));
        };
        let row = row / STEP * STEP;
        let (last_row, end) = (row + STEP, start + STEP);
        let values = match self.listed {
            true => {
                let at: String = lead.iter().map(|i| format!("[{i}]")).collect();
                format!("[x[{start}:{end}] if isinstance(x,(list,tuple)) else [x][{start}:{end}] for x in a{at}[{row}:{last_row}]]")
            }
            false => {
                let at: String = lead.iter().map(|i| format!("{i},")).collect();
                format!("a[{at}{row}:{last_row},{start}:{end}].tolist()")
            }
        };
        (Ask::Block { lead: lead.to_vec(), row, column: start }, Request::Evaluate(python_values(&self.expression, &values, true)))
    }

    fn page(&mut self, mut path: Vec<usize>, mut start: usize) -> Option<(Ask, Request)> {
        let mut count = self.step();
        loop {
            match self.refs.get(&path) {
                Some(0) => {
                    if path.len() + 1 == self.dims.len() {
                        self.store(&path, start, vec![]);
                    }
                    return None;
                }
                Some(reference) => return Some((Ask::Page { path, start, hops: 0 }, Request::Variables(*reference, start, count))),
                None => (start, count) = (path.pop()? / PAGE * PAGE, PAGE),
            }
        }
    }

    fn fields(&mut self, ui: &mut Ui, theme: &Theme) {
        let left = |ui: &Ui| ui.input(|i| i.key_pressed(Button::Escape));
        let width = (ui.available_width() * 0.4).clamp(80.0, 260.0);
        let edit = ui.add(TextEdit::singleline(&mut self.draft).margin(ui::FIELD).hint_text("Array or pointer").desired_width(width));
        if self.expression.is_empty() && std::mem::take(&mut self.focus) {
            edit.request_focus();
        }
        if edit.lost_focus() {
            let text = self.draft.trim().to_owned();
            if left(ui) || text.is_empty() {
                self.draft.clone_from(&self.expression);
            } else if text != self.expression {
                self.expression = text;
                self.kind.clear();
                self.phase = Phase::Asking;
                self.forget();
            }
        }
        if self.dims.len() == 1 || matches!(self.phase, Phase::Pointer(_)) || !self.shape.is_empty() && self.dims.len() < 2 {
            let edit = ui.add(TextEdit::singleline(&mut self.shape_draft).margin(ui::FIELD).hint_text("Shape, e.g. 8x8").desired_width(120.0));
            if matches!(self.phase, Phase::Pointer(_)) && std::mem::take(&mut self.focus) {
                edit.request_focus();
            }
            if edit.lost_focus() {
                match parse_shape(&self.shape_draft) {
                    _ if left(ui) => self.shape_draft = shape_text(&self.shape),
                    Err(error) => self.shape_error = Some(error),
                    Ok(shape) if shape != self.shape || self.shape_error.is_some() => {
                        self.shape = shape;
                        self.lead.clear();
                        match element(&self.kind).is_some() && !self.python {
                            true => {
                                self.shape_error = None;
                                self.forget();
                            }
                            false => self.check_shape(),
                        }
                    }
                    Ok(_) => {}
                }
            }
        }
        let layout = self.layout().0;
        for (at, size) in self.lead.iter_mut().zip(&layout) {
            ui.add(egui::DragValue::new(at).range(0..=size.saturating_sub(1)).speed(0.1)).on_hover_text(format!("Index in the dimension of size {size}"));
        }
        if !self.lead.is_empty() {
            ui.label(egui::RichText::new(format!("of {}", shape_text(&layout[..self.lead.len()]))).size(ui::NOTE).color(theme.text_dim));
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect) {
        self.drawn = true;
        self.seen.clear();
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme.bg);
        let bar = Rect::from_min_size(rect.min, vec2(rect.width(), BAR));
        let line = Rect::from_min_size(bar.left_bottom(), vec2(rect.width(), LINE));
        ui.painter().rect_filled(bar.union(line), CornerRadius::ZERO, theme.panel);
        ui.painter().hline(line.x_range(), line.bottom() - 0.5, Stroke::new(1.0, theme.border));
        ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(vec2(12.0, 0.0))).layout(Layout::right_to_left(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let mut mode = 1 - self.mode;
            ui::tabs(ui, theme, ui.id().with("array_modes"), &["Heatmap", "Table"], &mut mode);
            self.mode = 1 - mode;
            ui.add_space(8.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                self.fields(ui, theme);
            });
        });
        let body = rect.with_min_y(line.bottom());
        let paused = matches!(self.now, Now::Paused(..));
        let (layout, wrapped) = self.layout();
        self.status(ui, theme, line, &layout);
        let message = match &self.phase {
            _ if self.expression.is_empty() => Some("Type the name of an array, a matrix or a pointer.".to_owned()),
            Phase::Failed(text) if paused => Some(text.clone()),
            Phase::Pointer(element) if paused => Some(format!("\"{}\" is a pointer to {element}. Type how many values it points to, or a shape such as 8x8.", self.expression)),
            _ if self.dims.is_empty() && !paused => Some("Values show while the program is paused.".to_owned()),
            Phase::Ready if self.dims.contains(&0) => Some("The array is empty.".to_owned()),
            _ => None,
        };
        if let Some(text) = message {
            let area = Rect::from_center_size(body.center(), vec2((body.width() - 24.0).clamp(0.0, 460.0), 80.0));
            ui.scope_builder(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Center)), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(text).color(theme.text_dim)).wrap());
            });
            return;
        }
        if self.dims.is_empty() {
            return ui::spinner(ui, body.center(), 10.0, theme.text_dim);
        }
        self.grid(ui, theme, body, &layout, wrapped, paused);
    }

    fn status(&self, ui: &mut Ui, theme: &Theme, line: Rect, layout: &[usize]) {
        let mut parts = vec![];
        if !self.dims.is_empty() {
            parts.extend((!self.kind.is_empty()).then(|| self.kind.clone()));
            parts.push(shape_text(&self.dims));
            if layout[layout.len() - 2] > MAX_ROWS || layout[layout.len() - 1] > MAX_COLUMNS {
                parts.push(format!("the first {MAX_ROWS} rows and {MAX_COLUMNS} columns show"));
            }
            match self.now {
                Now::Running => parts.push("running, values from the last pause".into()),
                Now::Ended => parts.push("the session has ended, values from the last pause".into()),
                Now::Paused(..) => {}
            }
        }
        let trouble = self.shape_error.as_ref().or(self.note.as_ref());
        let font = FontId::proportional(ui::NOTE);
        let mut right = line.right() - 12.0;
        if let (Some((low, high)), 1) = (self.range.filter(|_| !self.dims.is_empty()), self.mode) {
            let shown = |value: f64| format!("{}", (value * 1e4).round() / 1e4);
            let end = ui::fit(ui, pos2(right, line.center().y), Align2::RIGHT_CENTER, &shown(high), font.clone(), theme.text_dim, 90.0);
            let strip = Rect::from_center_size(pos2(end.left() - 48.0, line.center().y), vec2(80.0, 8.0));
            for step in 0..16 {
                let r = Rect::from_min_size(strip.min + vec2(step as f32 * 5.0, 0.0), vec2(5.0, 8.0));
                ui.painter().rect_filled(r, CornerRadius::ZERO, heat(theme, step as f32 / 15.0));
            }
            right = ui::fit(ui, pos2(strip.left() - 8.0, line.center().y), Align2::RIGHT_CENTER, &shown(low), font.clone(), theme.text_dim, 90.0).left() - 12.0;
        }
        let (text, color) = match trouble {
            Some(trouble) => (trouble.clone(), theme.warning),
            None => (parts.join("   "), theme.text_dim),
        };
        ui::fit(ui, line.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, &text, font, color, right - line.left() - 12.0);
    }

    fn grid(&mut self, ui: &mut Ui, theme: &Theme, body: Rect, layout: &[usize], wrapped: bool, paused: bool) {
        let (rows, columns) = (layout[layout.len() - 2].min(MAX_ROWS), layout[layout.len() - 1].min(MAX_COLUMNS));
        let hot = self.mode == 1;
        let font = FontId::monospace(ui::NOTE);
        let glyph = ui.ctx().fonts_mut(|f| f.glyph_width(&font, '0'));
        let size = if hot { vec2(HEAT, HEAT) } else { vec2(glyph * 11.0 + 16.0, LINE) };
        let label = |row: usize| if wrapped { row * WRAP } else { row };
        let side = (label(rows.max(1) - 1).to_string().len() as f32 + 1.0) * glyph + 16.0;
        let total = vec2(side + columns as f32 * size.x + 12.0, LINE + rows as f32 * size.y + 12.0);
        let text = if paused { theme.text } else { theme.text_dim };
        let range = self.range;
        let mut seen = std::mem::take(&mut self.seen);
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ScrollArea::both().id_salt(("array_view", self.id, hot)).auto_shrink(false).show_viewport(ui, |ui, view| {
                let (area, resp) = ui.allocate_exact_size(total, Sense::hover());
                let origin = area.min + vec2(side, LINE);
                let span = |from: f32, to: f32, size: f32, count: usize| ((from / size).floor().max(0.0) as usize).min(count)..((to / size).ceil().max(0.0) as usize).min(count);
                let (down, across) = (span(view.min.y, view.max.y - LINE, size.y, rows), span(view.min.x, view.max.x - side, size.x, columns));
                let painter = ui.painter().clone();
                for row in down.clone() {
                    for column in across.clone() {
                        let Some((key, at)) = self.locate(layout, row, column) else { continue };
                        let chunk = self.cells.get(&key).or_else(|| self.old.get(&key));
                        let found = chunk.map(|chunk| chunk.get(at));
                        let r = Rect::from_min_size(origin + vec2(column as f32 * size.x, row as f32 * size.y), size);
                        if hot {
                            let color = match (found, range) {
                                (Some(Some((_, Some(value)))), Some((low, high))) => heat(theme, if high > low { ((value - low) / (high - low)) as f32 } else { 0.5 }),
                                (Some(Some((text, None))), _) if !text.is_empty() => ui::mix(theme.panel, theme.text_dim, 0.5),
                                _ => theme.panel,
                            };
                            painter.rect_filled(r.shrink(0.5), CornerRadius::ZERO, if paused { color } else { ui::mix(color, theme.bg, 0.4) });
                        } else {
                            let shown = match found {
                                Some(cell) => cell.map_or("", |cell| cell.0.as_str()),
                                None => "\u{2026}",
                            };
                            ui::fit(ui, pos2(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER, shown, font.clone(), if found.is_some() { text } else { theme.text_dim }, r.width() - 16.0);
                        }
                        seen.insert(key);
                    }
                }
                let corner = area.min + view.min.to_vec2();
                let top = Rect::from_min_size(corner, vec2(view.width().max(total.x), LINE));
                let edge = Rect::from_min_size(corner, vec2(side, view.height().max(total.y)));
                painter.rect_filled(edge, CornerRadius::ZERO, theme.panel);
                let every = if hot { 8 } else { 1 };
                for row in down.filter(|row| row % every == 0) {
                    let y = origin.y + (row as f32 + 0.5) * size.y;
                    painter.text(pos2(edge.right() - 8.0, y), Align2::RIGHT_CENTER, label(row).to_string(), font.clone(), theme.text_dim);
                }
                painter.rect_filled(top, CornerRadius::ZERO, theme.panel);
                painter.hline(top.x_range(), top.bottom() - 0.5, Stroke::new(1.0, theme.border));
                let heads = painter.with_clip_rect(painter.clip_rect().intersect(Rect::from_min_max(pos2(edge.right(), top.top()), top.max)));
                for column in across.filter(|column| column % every == 0) {
                    let x = origin.x + column as f32 * size.x;
                    let (x, anchor) = if hot { (x + 1.0, Align2::LEFT_CENTER) } else { (x + size.x - 8.0, Align2::RIGHT_CENTER) };
                    heads.text(pos2(x, top.center().y), anchor, column.to_string(), font.clone(), theme.text_dim);
                }
                let Some(pos) = resp.hover_pos().filter(|pos| hot && pos.x > edge.right() && pos.y > top.bottom()) else { return };
                let (row, column) = (((pos.y - origin.y) / size.y) as usize, ((pos.x - origin.x) / size.x) as usize);
                if row >= rows || column >= columns {
                    return;
                }
                if let Some((key, at)) = self.locate(layout, row, column)
                    && let Some((value, _)) = self.cells.get(&key).or_else(|| self.old.get(&key)).and_then(|chunk| chunk.get(at))
                {
                    let index = match wrapped {
                        true => (row * WRAP + column).to_string(),
                        false => self.lead.iter().chain([&row, &column]).map(usize::to_string).collect::<Vec<_>>().join(", "),
                    };
                    resp.on_hover_text_at_pointer(format!("[{index}] = {value}"));
                }
            });
        });
        self.seen = seen;
    }
}

fn heat(theme: &Theme, share: f32) -> Color32 {
    ui::mix(ui::mix(theme.bg, theme.accent, 0.1), theme.accent, share.clamp(0.0, 1.0))
}

impl Debug {
    pub(super) fn serve(&mut self, view: &mut ArrayView) -> bool {
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.views.replies).into_iter().partition(|reply| reply.view == view.id);
        self.views.replies = rest;
        let mut changed = !mine.is_empty();
        let before = view.now;
        for reply in mine {
            view.receive(reply.ticket, reply.ask, reply.result);
        }
        let Some(live) = self.live.get_mut(self.focus) else {
            view.requests(Now::Ended);
            return changed || before != Now::Ended;
        };
        let python = matches!(live.config.kind.as_str(), "debugpy" | "python");
        let now = match (live.state, live.frame_id()) {
            (State::Stopped, Some(frame)) => Now::Paused((live.id, live.epoch, frame), python),
            _ => Now::Running,
        };
        changed |= before != now;
        for (ask, request) in view.requests(now) {
            let want = Want::Array(view.id, view.ticket, ask);
            match request {
                Request::Evaluate(expression) => live.evaluate(&expression, "watch", want),
                Request::Variables(reference, start, count) => live.ask("variables", json!({"variablesReference": reference, "start": start, "count": count}), want),
            }
        }
        changed
    }
}

impl Halo {
    pub(crate) fn debug_arrays(&mut self, ctx: &egui::Context) {
        let mut open = std::mem::take(&mut self.debug.views.arrays);
        open.extend(self.editors.marks.array.take());
        for expression in open {
            self.debug.views.next += 1;
            self.editors.open_array(ArrayView::new(self.debug.views.next, expression));
            ctx.request_repaint();
        }
        for view in self.editors.arrays() {
            if self.debug.serve(view) {
                ctx.request_repaint();
            }
        }
        self.debug.views.replies.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::Ask;
    use super::*;
    use std::time::{Duration, Instant};

    const PAUSED: Now = Now::Paused((1, 1, 7), true);

    fn draw(ctx: &egui::Context, view: &mut ArrayView) {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 400.0));
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| view.ui(ui, &Theme::dark(), rect));
        out.textures_delta.clear();
    }

    fn at(view: &ArrayView, row: usize, column: usize) -> Option<String> {
        let (key, at) = view.locate(&view.layout().0, row, column)?;
        view.cells.get(&key).or_else(|| view.old.get(&key))?.get(at).map(|cell| cell.0.clone())
    }

    fn answer(view: &mut ArrayView, ask: Ask, result: &str) {
        view.receive(view.ticket, ask, Ok(json!({"result": result})));
    }

    #[test]
    fn reads_shapes_lengths_and_types() {
        assert_eq!(parse_shape("8x8"), Ok(vec![8, 8]));
        assert_eq!(parse_shape(" [2, 3, 4] "), Ok(vec![2, 3, 4]));
        assert_eq!(parse_shape(""), Ok(vec![]));
        for bad in ["a", "0", "8x-1", "1x1x1x1x1x1x1", "99999999999x99999999999", "2147483648x2"] {
            assert!(parse_shape(bad).is_err(), "{bad}");
        }
        assert_eq!([stated("int [3][4]", ""), stated("float[12]", ""), stated("std::vector<int>", "{ size=5 }"), stated("", "std::vector of length 7, capacity 8"), stated("Foo", "{...}")], [Some(3), Some(12), Some(5), Some(7), None]);
        assert_eq!(["float *", "const float *const", "char **", "float *&", "std::vector<int*> &", "int"].map(element), [Some("float".into()), Some("const float".into()), Some("char *".into()), Some("float".into()), None, None]);
        assert_eq!([number("1.5"), number("-2e3"), number("97 'a'"), number("1.5f"), number("0x10"), number("True"), number("nan"), number("{...}")], [Some(1.5), Some(-2000.0), Some(97.0), Some(1.5), Some(16.0), Some(1.0), None, None]);
        assert_eq!((child_index("[12]"), child_index("3"), child_index("[size]")), (Some(12), Some(3), None));
        assert_eq!(python_text(r#"'["it\'s", "a\\\\b"]'"#), Some(json!(["it's", "a\\b"])));
        assert_eq!(python_text("'[\"1\", ...'"), None);
    }

    #[test]
    fn asks_python_only_for_the_part_that_shows() {
        let ctx = egui::Context::default();
        let mut view = ArrayView::new(1, "m".into());
        assert!(view.requests(PAUSED).is_empty());
        draw(&ctx, &mut view);
        let first = view.requests(PAUSED);
        assert_eq!((first.len(), &first[0].0), (1, &Ask::Describe));
        answer(&mut view, Ask::Describe, r#"'["array", [2, 100000, 5000], "torch.float32"]'"#);
        draw(&ctx, &mut view);
        let asked = view.requests(PAUSED);
        assert!(!asked.is_empty() && asked.len() < 8, "{}", asked.len());
        assert_eq!(asked[0].0, Ask::Block { lead: vec![0], row: 0, column: 0 });
        assert!(matches!(&asked[0].1, Request::Evaluate(text) if text.contains("a[0,0:32,0:32].tolist()") && text.contains("(m,lambda")));
        draw(&ctx, &mut view);
        assert!(view.requests(PAUSED).is_empty());
        answer(&mut view, asked[0].0.clone(), r#"'[["1", "nan"], ["-3", "4"]]'"#);
        assert_eq!((at(&view, 1, 0).as_deref(), at(&view, 0, 1).as_deref(), view.range), (Some("-3"), Some("nan"), Some((-3.0, 4.0))));
        view.mode = 1;
        draw(&ctx, &mut view);
        view.receive(view.ticket - 1, Ask::Describe, Err("late".into()));
        assert_eq!(view.phase, Phase::Ready);
        let next = Now::Paused((1, 2, 7), true);
        draw(&ctx, &mut view);
        assert_eq!(view.requests(next)[0].0, Ask::Describe);
        answer(&mut view, Ask::Describe, r#"'["array", [2, 100000, 5000], "torch.float32"]'"#);
        assert_eq!(at(&view, 1, 0).as_deref(), Some("-3"));
        view.receive(view.ticket, asked[0].0.clone(), Err("busy".into()));
        assert!(at(&view, 1, 0).is_none() && view.note.is_some());
        view.receive(view.ticket, Ask::Describe, Err("NameError: m".into()));
        assert!(matches!(&view.phase, Phase::Failed(text) if text.contains("NameError")) && view.cells.is_empty() && view.old.is_empty());
        draw(&ctx, &mut view);
    }

    #[test]
    fn shows_a_flat_list_in_a_typed_shape() {
        let ctx = egui::Context::default();
        let mut view = ArrayView::new(1, "v".into());
        draw(&ctx, &mut view);
        view.requests(PAUSED);
        answer(&mut view, Ask::Describe, r#"'["list", [24], "list"]'"#);
        assert_eq!(view.layout(), (vec![2, 16], true));
        draw(&ctx, &mut view);
        let asked = view.requests(PAUSED);
        assert_eq!(asked.len(), 1);
        let values: Vec<String> = (0..24).map(|n| format!("\"{n}\"")).collect();
        answer(&mut view, asked[0].0.clone(), &format!("'[{}]'", values.join(", ")));
        assert_eq!((at(&view, 1, 7).as_deref(), at(&view, 1, 8)), (Some("23"), None));
        view.shape = vec![2, 3, 4];
        view.check_shape();
        view.lead = vec![1];
        assert_eq!((view.layout(), at(&view, 2, 3).as_deref()), ((vec![2, 3, 4], false), Some("23")));
        view.shape = vec![5, 5];
        view.check_shape();
        assert!(view.shape_error.as_ref().unwrap().contains("25 values, but this has 24") && view.layout().1);
        draw(&ctx, &mut view);
        view.requests(Now::Paused((1, 2, 7), true));
        answer(&mut view, Ask::Describe, r#"'["other", [], "dict"]'"#);
        assert!(matches!(&view.phase, Phase::Failed(text) if text.contains("type dict")));
    }

    #[test]
    fn pages_nested_and_pointed_to_values_from_a_fake_adapter() {
        let dir = std::env::temp_dir().join(format!("halo-debug-array-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        let file = dir.join("main.cpp");
        std::fs::write(&file, "int a;\nint b;\nint c;\nint d;\n").unwrap();
        let (port, requests) = super::super::tests::adapter(file.clone(), "42");
        std::fs::write(launch_path(&dir), format!("{{\"configurations\": [{{\"type\": \"fake\", \"request\": \"launch\", \"name\": \"Fake\", \"debugServer\": {port}}}]}}")).unwrap();
        let ctx = egui::Context::default();
        let settings = Settings::default();
        let (mut marks, mut bottom, mut panel, mut cmds, mut tasks) = (Marks::default(), BottomPanel::new(), false, vec![], Tasks::default());
        let mut debug = Debug::default();
        let workspace = Workspace::single(dir.clone());
        macro_rules! env {
            () => {
                Env { folder: Some(&dir), workspace: &workspace, file: Some(file.clone()), cursor_line: None, settings: &settings, marks: &mut marks, bottom: &mut bottom, tasks: &mut tasks, panel: &mut panel, cmds: &mut cmds, ctx: &ctx }
            };
        }
        let (mut grid, mut pointer) = (ArrayView::new(1, "grid".into()), ArrayView::new(2, "p".into()));
        macro_rules! pump {
            ($done:expr) => {{
                let deadline = Instant::now() + Duration::from_secs(10);
                while !$done {
                    assert!(Instant::now() < deadline, "the views did not reach the expected state: {:?} {:?}", grid.phase, pointer.phase);
                    debug.poll(&mut env!());
                    for view in [&mut grid, &mut pointer] {
                        draw(&ctx, view);
                        debug.serve(view);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }};
        }
        debug.exec(&Command::StartDebugging, &mut env!());
        pump!(at(&grid, 2, 1).is_some() && matches!(pointer.phase, Phase::Pointer(_)));
        assert_eq!((grid.dims.as_slice(), at(&grid, 2, 1).as_deref()), (&[1000, 3][..], Some("21")));
        assert!(pointer.focus || pointer.dims.is_empty());
        pointer.shape = vec![8, 8];
        pointer.forget();
        pump!(at(&pointer, 7, 7).is_some());
        assert_eq!((pointer.layout().0, at(&pointer, 7, 7).as_deref()), (vec![8, 8], Some("63")));
        debug.exec(&Command::StepOver, &mut env!());
        pump!(debug.live[0].reason == "step" && grid.phase == Phase::Ready && at(&grid, 2, 1).is_some());
        debug.exec(&Command::StartDebugging, &mut env!());
        pump!(matches!(grid.phase, Phase::Failed(_)));
        assert!(matches!(&grid.phase, Phase::Failed(text) if text.contains("\"grid\" is not available here. no symbol grid")) && grid.cells.is_empty());
        debug.exec(&Command::StartDebugging, &mut env!());
        pump!(!debug.active() && pointer.now == Now::Ended);
        assert_eq!(at(&pointer, 0, 1).as_deref(), Some("1"));

        let sent: Vec<Value> = requests.try_iter().filter(|r| r["command"] == "variables" && r["arguments"]["variablesReference"].as_i64() >= Some(300)).collect();
        assert!(sent.iter().all(|r| r["arguments"]["count"].as_u64().is_some_and(|c| c <= PAGE as u64)));
        assert!(!sent.iter().any(|r| r["arguments"]["variablesReference"] == 1000 + 900));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
