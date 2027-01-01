use super::buffer::{After, Document, Kind as Edit, Sel};
use super::intel::{self, Lang};
use super::notebook::{Book, Kind};
use super::notebook_view::{Slot, Target, View};
use super::{Doc, Editors, Tab, is_word};
use crate::lsp::{self, Diagnostic, Lsp, Pos};
use crate::settings::Settings;
use crate::theme::Theme;
use eframe::egui::text::CCursor;
use eframe::egui::{self, Event, FontId, Pos2, Ui};
use std::path::PathBuf;

const PYTHON_MAGICS: [&str; 4] = ["time", "timeit", "capture", "prun"];
const NOTEBOOK_NAMES: [&str; 9] = ["display", "get_ipython", "In", "Out", "_", "__", "___", "exit", "quit"];
const FILE_STYLE: [&str; 11] = ["E402", "E302", "E303", "E305", "E702", "E703", "W291", "W292", "W293", "W391", "E265"];
const LAST_VALUE: [&str; 3] = ["reportUnusedExpression", "B018", "W0104"];

#[derive(Default)]
struct Scan {
    triple: Option<char>,
    depth: usize,
    joined: bool,
}

impl Scan {
    fn open(&self) -> bool {
        self.triple.is_some() || self.depth > 0 || self.joined
    }

    fn feed(&mut self, line: &str) {
        let chars: Vec<char> = line.chars().collect();
        let (mut i, mut quote) = (0, None);
        self.joined = false;
        while let Some(&c) = chars.get(i) {
            let three = |q: char| chars[i..].starts_with(&[q, q, q]);
            if (self.triple.is_some() || quote.is_some()) && c == '\\' {
                i += 2;
                continue;
            }
            if let Some(q) = self.triple {
                if three(q) {
                    self.triple = None;
                    i += 2;
                }
            } else if quote.is_some() {
                quote = quote.filter(|q| *q != c);
            } else {
                match c {
                    '#' => return,
                    '"' | '\'' if three(c) => {
                        self.triple = Some(c);
                        i += 2;
                    }
                    '"' | '\'' => quote = Some(c),
                    '(' | '[' | '{' => self.depth += 1,
                    ')' | ']' | '}' => self.depth = self.depth.saturating_sub(1),
                    '\\' if i + 1 == chars.len() => self.joined = true,
                    _ => {}
                }
            }
            i += 1;
        }
    }
}

fn spaces(text: &str) -> String {
    " ".repeat(text.chars().count())
}

fn magic(line: &str) -> Option<(String, bool)> {
    let body = line.trim_start();
    let lead = &line[..line.len() - body.len()];
    if let Some(rest) = body.strip_prefix("%time ") {
        return Some((format!("{lead}pass; {rest}"), false));
    }
    let asks = |text: &str| text.ends_with('?') && text.trim_end_matches('?').chars().all(|c| is_word(c) || matches!(c, '.' | '*' | '%'));
    if body.starts_with(['%', '!', '?']) || asks(body.trim_end()) {
        let stand_in = if body.chars().count() < 4 { "0" } else { "pass" };
        return Some((format!("{lead}{stand_in}{}", spaces(&body[body.char_indices().nth(stand_in.len()).map_or(body.len(), |c| c.0)..])), true));
    }
    let (left, right) = body.split_once('=')?;
    let value = right.trim_start();
    let names = !left.trim().is_empty() && left.chars().all(|c| is_word(c) || matches!(c, ' ' | ',' | '.'));
    (names && value.starts_with(['!', '%'])).then(|| (format!("{}_{}", &line[..line.len() - value.len()], spaces(&value[1..])), true))
}

fn cell_magic(source: &str) -> Option<&str> {
    let first = source.lines().find(|l| !l.trim().is_empty())?;
    first.strip_prefix("%%").map(|rest| rest.split(|c: char| !is_word(c)).next().unwrap_or_default())
}

fn mask(source: &str) -> (String, Vec<usize>) {
    let mut top = cell_magic(source);
    let other = top.is_some_and(|name| !PYTHON_MAGICS.contains(&name));
    let (mut out, mut masked, mut scan, mut going) = (Vec::new(), vec![], Scan::default(), false);
    for (n, line) in source.split('\n').enumerate() {
        let hidden = if other || going || (top.is_some() && !line.trim().is_empty()) {
            top = None;
            Some((spaces(line), true))
        } else if scan.open() {
            None
        } else {
            magic(line)
        };
        let on_magic = hidden.as_ref().is_some_and(|h| h.1);
        let text = hidden.map_or_else(|| line.to_owned(), |h| h.0);
        going = on_magic && line.trim_end().ends_with('\\');
        if on_magic {
            masked.push(n);
        } else {
            scan.feed(&text);
        }
        out.push(text);
    }
    (out.join("\n"), masked)
}

#[derive(Default)]
struct Joined {
    text: String,
    starts: Vec<(u64, usize, usize)>,
    masked: Vec<usize>,
    last: Vec<usize>,
}

fn join(book: &Book) -> Joined {
    let mut all = Joined::default();
    let (mut at, mut line) = (0, 0);
    for cell in book.cells.iter().filter(|c| c.kind == Kind::Code) {
        let (text, masked) = mask(&cell.source);
        let length = text.chars().count();
        all.starts.push((cell.id, at, length));
        all.masked.extend(masked.iter().map(|n| n + line));
        all.last.extend(text.split('\n').enumerate().filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with('#')).last().map(|(n, _)| n + line));
        all.text.push_str(&text);
        all.text.push('\n');
        at += length + 1;
        line += text.matches('\n').count() + 1;
    }
    all
}

fn quoted(message: &str) -> Option<&str> {
    message.split(['"', '\'', '`']).nth(1)
}

pub(super) struct Shadow {
    pub buf: Document,
    pub lang: Lang,
    tab: Tab,
    edits: Option<u64>,
    starts: Vec<(u64, usize, usize)>,
    masked: Vec<usize>,
    last: Vec<usize>,
    caret: Option<Pos2>,
    anchor: Option<Pos2>,
}

impl Shadow {
    fn new(path: PathBuf) -> Self {
        let mut buf = Document::from_text("", String::new());
        buf.path = Some(path);
        let tab = Tab { sels: vec![Sel::caret(0)], ..Default::default() };
        Self { buf, lang: Lang::default(), tab, edits: None, starts: vec![], masked: vec![], last: vec![], caret: None, anchor: None }
    }

    fn update(&mut self, book: &Book, edits: u64, lsp: &mut Lsp) {
        if self.edits.replace(edits) == Some(edits) {
            return;
        }
        let new = join(book);
        (self.starts, self.masked, self.last) = (new.starts, new.masked, new.last);
        let old = self.buf.rope.to_string();
        let (start, end) = super::notebook_view::changed(&old, &new.text);
        if start + end == old.len() && old.len() == new.text.len() {
            return;
        }
        let (from, to) = (self.buf.rope.byte_to_char(start), self.buf.rope.byte_to_char(old.len() - end));
        let (line, count) = (self.buf.line_of(from), self.buf.lines());
        self.buf.apply(&mut self.tab.sels, vec![(from, to, new.text[start..new.text.len() - end].to_owned())], Edit::Type, After::Map);
        if let Some(path) = &self.buf.path {
            lsp.shift_diagnostics(path, line, self.buf.lines() as isize - count as isize);
        }
    }

    fn place(&self, cell: u64, at: usize) -> Option<usize> {
        self.starts.iter().find(|s| s.0 == cell).map(|s| s.1 + at.min(s.2))
    }

    fn cell_at(&self, pos: usize) -> Option<(u64, usize)> {
        let index = self.starts.partition_point(|s| s.1 <= pos).checked_sub(1)?;
        let (cell, start, length) = self.starts[index];
        Some((cell, (pos - start).min(length)))
    }

    fn in_function(&self, line: usize) -> bool {
        let lead = |l: usize| {
            let text = self.buf.line_text(l);
            let body = text.trim_start();
            (!body.is_empty()).then(|| (text.len() - body.len(), body.starts_with("def ") || body.starts_with("async def ")))
        };
        let Some((mut indent, _)) = lead(line.min(self.buf.lines() - 1)) else { return false };
        for (above, def) in (0..line).rev().filter_map(lead) {
            if indent == 0 {
                break;
            }
            if above < indent {
                if def {
                    return true;
                }
                indent = above;
            }
        }
        false
    }

    fn real(&self, d: &Diagnostic) -> bool {
        let code = d.raw["code"].as_str().or(d.raw["code"]["value"].as_str()).unwrap_or_default();
        let message = d.message.to_lowercase();
        let unknown = (message.contains("not defined") || message.contains("undefined name")) && quoted(&d.message).is_some_and(|name| NOTEBOOK_NAMES.contains(&name));
        let awaited = (message.contains("await") || message.contains("async")) && ["outside", "only within", "not allowed"].iter().any(|w| message.contains(w)) && !self.in_function(d.start.0);
        let shown = LAST_VALUE.contains(&code) && self.last.iter().any(|l| (d.start.0..=d.end.0).contains(l));
        !(self.masked.binary_search(&d.start.0).is_ok() || FILE_STYLE.contains(&code) || unknown || awaited || shown)
    }

    fn under(&self, pos: usize, problems: &[Diagnostic]) -> Option<(usize, usize)> {
        let (a, b) = self.buf.word_at(pos);
        let hidden = self.masked.binary_search(&self.buf.line_of(pos)).is_ok();
        let word = (!hidden && a < b && self.buf.rope.get_char(a).is_some_and(is_word)).then_some((a, b));
        word.or_else(|| intel::problem_at(problems, intel::to_lsp(&self.buf, pos)).then_some((pos, pos + 1)))
    }

    fn write_back(&mut self, since: u64, view: &mut View, buf: &mut Document) {
        self.tab.snippet = None;
        let Some(current) = view.book.cells.get(view.selected).map(|c| c.id) else { return };
        let Some(start) = self.place(current, 0) else { return };
        let source = |id: u64| view.book.cells.iter().find(|c| c.id == id).map_or("", |c| c.source.as_str());
        let below = |text: &str| text.char_indices().filter(|c| c.1 == '\n').map(|c| c.0).find(|n| !text[..*n].trim().is_empty()).map_or(text.chars().count(), |n| text[..n].chars().count() + 1);
        let (mut found, mut before, mut moved) = (vec![], 0isize, 0isize);
        for (a, b, text) in self.buf.edits_since(since).unwrap_or_default() {
            let (Some((cell, from)), Some((end, to))) = (self.cell_at(*a), self.cell_at(*b)) else { continue };
            let grown = text.chars().count() as isize;
            if cell != current && *a < start {
                before += grown - (b - a) as isize;
            }
            if cell != end {
                continue;
            }
            let Some(name) = cell_magic(source(cell)).filter(|_| a == b && from == 0) else {
                found.push((cell, from, to, text.clone()));
                continue;
            };
            let home = if PYTHON_MAGICS.contains(&name) { cell } else { current };
            let at = if cell_magic(source(home)).is_some() { below(source(home)) } else { 0 };
            moved += if home != cell { grown } else { 0 };
            found.push((home, at, at, text.clone()));
        }
        let spot = |pos: usize| (pos as isize - start as isize - before + moved).max(0) as usize;
        let caret = self.tab.sels.first().map(|s| (spot(s.anchor), spot(s.head)));
        for (cell, from, to, text) in found.into_iter().rev() {
            let Some(index) = view.index(cell) else { continue };
            let source = &mut view.book.cells[index].source;
            let byte = |at: usize| source.char_indices().nth(at).map_or(source.len(), |c| c.0);
            let (from, to) = (byte(from), byte(to));
            source.replace_range(from..to, &text);
            view.book.set_source(index);
        }
        view.edit(buf, None);
        view.focus = Some(Target::Cell(current, caret));
    }
}

impl Doc {
    fn shadow(&self) -> Option<&Shadow> {
        match &self.nb {
            Slot::On(view) => view.shadow.as_deref(),
            _ => None,
        }
    }

    pub(super) fn code(&self) -> (&Document, &Lang) {
        self.shadow().map_or((&self.buf, &self.lang), |s| (&s.buf, &s.lang))
    }

    pub(super) fn code_caret(&self) -> Option<usize> {
        self.shadow().map(|s| s.tab.sels[0].head)
    }

    pub(super) fn forget_server(&mut self) {
        self.lang = Lang::default();
        self.ranges.0 = None;
        if let Slot::On(view) = &mut self.nb
            && let Some(shadow) = &mut view.shadow
        {
            shadow.lang = Lang::default();
        }
    }
}

impl Editors {
    pub(super) fn sync_cells(&mut self, ctx: &egui::Context) {
        let mut open = vec![];
        for doc in self.docs.values_mut() {
            let Slot::On(view) = &mut doc.nb else { continue };
            let Some(path) = doc.buf.path.as_deref().filter(|_| view.interactive.is_none()).map(lsp::cells_path) else { continue };
            if !view.book.language().eq_ignore_ascii_case("python") {
                view.shadow = None;
                continue;
            }
            let mut shadow = view.shadow.take().filter(|s| s.buf.path.as_ref() == Some(&path)).unwrap_or_else(|| Box::new(Shadow::new(path.clone())));
            shadow.update(&view.book, view.edits, &mut self.lsp);
            let Shadow { buf, lang, .. } = &mut *shadow;
            intel::sync(&mut self.lsp, buf, lang, ctx);
            view.shadow = Some(shadow);
            open.push(path);
        }
        for path in std::mem::replace(&mut self.intel.cells, open) {
            if !self.intel.cells.contains(&path) {
                self.lsp.close(&path);
            }
        }
    }

    pub(super) fn drop_false_problems(&mut self, checked: &[PathBuf]) {
        for path in checked.iter().filter(|p| lsp::notebook_of(p).is_some()) {
            let at = lsp::key(path);
            let same = |s: &&Shadow| s.buf.path.as_deref().is_some_and(|p| lsp::key(p) == at);
            if let Some(shadow) = self.docs.values().filter_map(Doc::shadow).find(same) {
                self.lsp.retain(path, |d| shadow.real(d));
            }
        }
    }

    pub(super) fn cells_before(&mut self, ui: &mut Ui, id: u64, view: &mut View, buf: &mut Document, theme: &Theme, settings: &Settings) {
        view.marks.clear();
        let Some(mut shadow) = view.shadow.take() else { return };
        if view.spot.in_cell && view.editing && ui.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. }))) {
            let mut events = ui.input_mut(|i| std::mem::take(&mut i.events));
            let (count, since) = (events.len(), shadow.buf.version);
            self.popup_keys(&mut events, id, &mut shadow.buf, &mut shadow.tab);
            let eaten = events.len() < count;
            ui.input_mut(|i| i.events = events);
            if shadow.buf.version != since {
                shadow.write_back(since, view, buf);
            } else if eaten && view.focus.is_none() {
                view.focus = view.book.cells.get(view.selected).map(|c| Target::Cell(c.id, None));
            }
        }
        shadow.update(&view.book, view.edits, &mut self.lsp);
        let problems = shadow.buf.path.as_deref().filter(|_| settings.diagnostics).map_or(&[][..], |p| self.lsp.diagnostics(p));
        for d in problems.iter().filter(|d| d.severity <= 3) {
            let (from, to) = (intel::from_lsp(&shadow.buf, d.start), intel::from_lsp(&shadow.buf, d.end));
            if let (Some((cell, a)), Some((end, b))) = (shadow.cell_at(from), shadow.cell_at(to)) {
                let b = if cell == end { b.max(a) } else { usize::MAX };
                view.marks.entry(cell).or_default().push((a, b, intel::severity_color(theme, d.severity)));
            }
        }
        view.shadow = Some(shadow);
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn cells_after(&mut self, ui: &mut Ui, g: usize, id: u64, view: &mut View, buf: &mut Document, theme: &Theme, settings: &Settings, changed: bool) {
        let Some(mut boxed) = view.shadow.take() else { return };
        let shadow = &mut *boxed;
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let font = FontId::monospace(settings.font_size);
        let line_h = ctx.fonts_mut(|f| f.row_height(&font));
        shadow.update(&view.book, view.edits, &mut self.lsp);
        let head = view.caret.and_then(|(cell, at, _)| shadow.place(cell, at));
        if let (Some(head), Some((.., pos))) = (head, view.caret) {
            shadow.tab.sels = vec![Sel::caret(head)];
            shadow.caret = Some(pos);
            let last = ctx.input(|i| i.events.iter().rev().find_map(|e| if let Event::Text(t) = e { t.chars().last() } else { None }));
            if let Some(c) = last.filter(|c| changed && head > 0 && shadow.buf.rope.get_char(head - 1) == Some(*c)) {
                self.last_input = now;
                self.typed(c, id, &shadow.buf, &mut shadow.lang, &shadow.tab, false, &ctx);
            }
        }
        let on_popup = ctx.pointer_latest_pos().is_some_and(|p| self.intel.over_popup(p));
        match view.caret.map(|c| c.2).or(shadow.caret.filter(|_| on_popup)) {
            Some(caret) if g == self.active => {
                let since = shadow.buf.version;
                self.popups(ui, theme, id, &mut shadow.buf, &mut shadow.tab, Some(caret), line_h, &font);
                if shadow.buf.version != since {
                    shadow.write_back(since, view, buf);
                    ctx.request_repaint();
                }
            }
            _ if g == self.active || self.active_tab().is_none_or(|(g, t)| self.groups[g].tabs[t].doc != id) => self.intel.leave(id),
            _ => {}
        }
        let problems = shadow.buf.path.as_deref().map_or(&[][..], |p| self.lsp.diagnostics(p));
        let word = view.over.as_ref().and_then(|(cell, at, ..)| shadow.under(shadow.place(*cell, *at)?, problems));
        if let (Some((start, _)), Some((_, _, galley, origin))) = (word, &view.over)
            && let Some((_, at)) = shadow.cell_at(start)
        {
            shadow.anchor = Some(galley.pos_from_cursor(CCursor::new(at)).min + origin.to_vec2());
        }
        self.track_hover(word, None, g, id, &shadow.buf, &mut shadow.lang, now, &ctx);
        self.hover_ui(&ctx, theme, &font, g, id, shadow.anchor, line_h, None);
        view.shadow = Some(boxed);
    }

    pub(super) fn cells_doc(&self, path: &std::path::Path) -> Option<u64> {
        self.find_doc(&lsp::notebook_of(path)?)
    }

    pub(super) fn goto_cell(&mut self, id: u64, at: Pos) -> bool {
        let Some(Slot::On(view)) = self.docs.get_mut(&id).map(|d| &mut d.nb) else { return false };
        let Some((cell, spot)) = view.shadow.as_ref().and_then(|s| s.cell_at(intel::from_lsp(&s.buf, at))) else { return false };
        if let Some(index) = view.index(cell) {
            view.select(index);
            (view.editing, view.focus) = (true, Some(Target::Cell(cell, Some((spot, spot)))));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn problem(line: usize, code: &str, message: &str) -> Diagnostic {
        let raw = json!({"code": code});
        Diagnostic { start: (line, 0), end: (line, 3), severity: 1, message: message.into(), source: "Pyright".into(), raw }
    }

    #[test]
    fn magics_become_harmless_python_of_the_same_length() {
        let cases = [
            ("%matplotlib inline\nx = 1", "pass              \nx = 1", vec![0]),
            ("!ls", "0  ", vec![0]),
            ("if a:\n    !pip install é\nelse:\n    b", "if a:\n    pass          \nelse:\n    b", vec![1]),
            ("%time f(1)", "pass; f(1)", vec![]),
            ("files = !ls *.py\na, b = %env X", "files = _       \na, b = _     ", vec![0, 1]),
            ("df.head?\nnp.*load*??", "pass    \npass       ", vec![0, 1]),
            ("!echo a \\\n  b\nc", "pass     \n   \nc", vec![0, 1]),
            ("%%time\nf()", "      \nf()", vec![0]),
            ("\n%%bash\necho hi", "\n      \n       ", vec![0, 1, 2]),
            ("a = [10\n% 3]\nb = 5 \\\n% 2", "a = [10\n% 3]\nb = 5 \\\n% 2", vec![]),
            ("s = \"\"\"\n!ls\n\"\"\"\na != b", "s = \"\"\"\n!ls\n\"\"\"\na != b", vec![]),
        ];
        for (source, expected, lines) in cases {
            let (text, masked) = mask(source);
            assert_eq!((text.as_str(), masked), (expected, lines), "{source}");
            assert_eq!(text.chars().count(), source.chars().count());
        }
    }

    fn book(cells: &[(Kind, &str)]) -> Book {
        let mut book = Book::empty();
        for (kind, source) in cells {
            book.insert(usize::MAX, *kind, source);
        }
        book
    }

    #[test]
    fn positions_map_between_cells_and_the_joined_document() {
        let mut book = book(&[(Kind::Code, "é = 1"), (Kind::Markdown, "# title"), (Kind::Code, "é.real\nx")]);
        let mut shadow = Shadow::new(PathBuf::from("a.ipynb.py"));
        let mut lsp = Lsp::default();
        shadow.update(&book, 1, &mut lsp);
        assert_eq!(shadow.buf.rope.to_string(), "é = 1\né.real\nx\n");
        let (first, last) = (book.cells[0].id, book.cells[2].id);
        assert_eq!((shadow.place(last, 7), shadow.cell_at(13)), (Some(13), Some((last, 7))));
        assert_eq!((shadow.cell_at(5), shadow.cell_at(6)), (Some((first, 5)), Some((last, 0))));
        book.cells[0].source.push_str("\nnew = 2");
        let version = shadow.buf.version;
        shadow.update(&book, 1, &mut lsp);
        assert_eq!(shadow.buf.version, version, "nothing is rebuilt until the notebook changes");
        shadow.update(&book, 2, &mut lsp);
        assert_eq!(shadow.buf.rope.to_string(), "é = 1\nnew = 2\né.real\nx\n");
        assert_eq!(shadow.place(last, 0), Some(14));
    }

    #[test]
    fn notebook_habits_are_no_problems_and_real_ones_stay() {
        let book = book(&[(Kind::Code, "%load_ext foo\nimport os\nos.name"), (Kind::Code, "await f()\ndef g():\n    await f()\nx + 1\nx = 2")]);
        let mut shadow = Shadow::new(PathBuf::from("a.ipynb.py"));
        shadow.update(&book, 1, &mut Lsp::default());
        let real = |line, code, message| shadow.real(&problem(line, code, message));
        assert!(!real(0, "", "Expected expression"));
        assert!(!real(1, "E402", "module level import not at top of file"));
        assert!(!real(2, "reportUnusedExpression", "Expression value is unused"));
        assert!(real(6, "reportUnusedExpression", "Expression value is unused"), "only the last value of a cell is shown");
        assert!(!real(3, "", "\"await\" allowed only within async function"));
        assert!(real(5, "", "\"await\" allowed only within async function"));
        assert!(!real(1, "reportUndefinedVariable", "\"display\" is not defined"));
        assert!(!real(1, "F821", "undefined name 'get_ipython'"));
        assert!(real(1, "reportUndefinedVariable", "\"dispaly\" is not defined"));
    }

    fn frame(ctx: &egui::Context, editors: &mut Editors, settings: &Settings, events: Vec<Event>, t: f64) {
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(900.0, 600.0))), events, focused: true, time: Some(t), ..Default::default() };
        ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), settings, &crate::git::Git::new(), &mut vec![])).textures_delta.clear();
    }

    fn view(editors: &mut Editors, id: u64) -> &mut View {
        match &mut editors.docs.get_mut(&id).unwrap().nb {
            Slot::On(view) => view,
            _ => panic!("no notebook view"),
        }
    }

    #[test]
    fn a_cell_completes_hovers_and_shows_problems_through_the_python_server() {
        let dir = std::env::temp_dir().join(format!("halo-notebook-lsp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.ipynb");
        std::fs::write(&path, book(&[(Kind::Code, "%matplotlib inline\nimport os"), (Kind::Markdown, "text"), (Kind::Code, "")]).text()).unwrap();
        let cells = lsp::cells_path(&path);
        let ctx = egui::Context::default();
        let settings = Settings { servers: [("py".to_owned(), "fake".to_owned())].into(), ..Settings::default() };
        let mut editors = Editors::new();
        editors.lsp.configure(&settings, None);
        let (out, back) = editors.lsp.fake(&cells, json!({"completionProvider": {"triggerCharacters": ["."]}, "hoverProvider": true}));
        let sent = |method: &str| -> Vec<Value> {
            let all = out.try_iter().filter_map(|frame| serde_json::from_str::<Value>(frame.split("\r\n\r\n").nth(1)?).ok());
            all.filter(|m| m["method"] == method).collect()
        };
        editors.open(&path);
        editors.finish_loads();
        for n in 0..3 {
            frame(&ctx, &mut editors, &settings, vec![], 1.0 + n as f64 * 0.01);
        }
        let id = editors.find_doc(&path).unwrap();
        assert!(editors.docs[&id].code().1.attached);

        assert!(editors.goto_cell(id, (2, 0)));
        for n in 0..3 {
            frame(&ctx, &mut editors, &settings, vec![], 1.1 + n as f64 * 0.01);
        }
        sent("");
        frame(&ctx, &mut editors, &settings, vec![Event::Text("g".into())], 1.2);
        let asked = sent("textDocument/completion");
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0]["params"]["position"], json!({"line": 2, "character": 1}));
        let edit = json!({"newText": "getcwd", "range": {"start": {"line": 2, "character": 0}, "end": {"line": 2, "character": 1}}});
        let import = json!([{"newText": "from os import getcwd\n", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}}]);
        back.send(json!({"id": asked[0]["id"], "result": [{"label": "getcwd", "kind": 3, "textEdit": edit, "additionalTextEdits": import}]})).unwrap();
        frame(&ctx, &mut editors, &settings, vec![], 1.25);
        frame(&ctx, &mut editors, &settings, vec![], 1.3);
        let enter = Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&ctx, &mut editors, &settings, vec![enter], 1.35);
        let sources: Vec<String> = view(&mut editors, id).book.cells.iter().map(|c| c.source.clone()).collect();
        assert_eq!(sources, ["from os import getcwd\n%matplotlib inline\nimport os", "text", "getcwd"]);
        assert!(editors.docs[&id].buf.is_dirty() && editors.docs[&id].buf.rope.to_string().contains("\"getcwd\""));
        frame(&ctx, &mut editors, &settings, vec![], 1.4);
        frame(&ctx, &mut editors, &settings, vec![Event::Text("x".into())], 1.45);
        assert_eq!(view(&mut editors, id).book.cells[2].source, "getcwdx", "typing goes on behind the accepted name");

        let range = |line: usize| json!({"start": {"line": line, "character": 0}, "end": {"line": line, "character": 7}});
        let found = json!([{"range": range(1), "message": "Expected expression"}, {"range": range(3), "message": "\"getcwdx\" is not defined", "code": "reportUndefinedVariable"}]);
        back.send(json!({"method": "textDocument/publishDiagnostics", "params": {"uri": lsp::uri(&cells), "diagnostics": found}})).unwrap();
        frame(&ctx, &mut editors, &settings, vec![], 1.5);
        assert_eq!(editors.lsp.counts(), (1, 0), "the magic line is no problem");
        let last = view(&mut editors, id).book.cells[2].id;
        let marks = &view(&mut editors, id).marks;
        assert_eq!((marks.len(), marks[&last][0].0, marks[&last][0].1), (1, 0, 7));

        let beside = dir.join("a.ipynb.py");
        std::fs::write(&beside, "real = 1\n").unwrap();
        editors.open(&beside);
        editors.finish_loads();
        frame(&ctx, &mut editors, &settings, vec![], 1.55);
        assert_eq!(editors.active_path(), Some(beside.clone()), "a real file with a similar name opens itself");
        assert_ne!(lsp::key(&beside), lsp::key(&cells));

        editors.docs.get_mut(&id).unwrap().nb = Slot::Off(None);
        frame(&ctx, &mut editors, &settings, vec![], 1.6);
        assert_eq!(editors.lsp.counts(), (0, 0), "closing the notebook closes its document");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
