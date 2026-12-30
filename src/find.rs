use crate::command::Command;
use crate::editor::{Editors, Encoding, Grammar, Pattern, Structural};
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Align, Align2, Color32, FontId, Id, Key, Layout, Rect, RichText, ScrollArea, Sense, TextEdit, Ui, UiBuilder, pos2, vec2};
use fancy_regex::Regex;
use crate::workspace::resolve;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const ROW: f32 = 22.0;
pub(crate) const MAX_HITS: usize = 5000;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hit {
    pub(crate) line: usize,
    pub(crate) col: usize,
    text: String,
    masked: Option<String>,
    mark: (usize, usize),
}

struct FileHits {
    path: String,
    hits: Vec<Hit>,
    open: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Query {
    pub(crate) text: String,
    pub(crate) case: bool,
    pub(crate) word: bool,
    pub(crate) regex: bool,
    pub(crate) structural: bool,
    pub(crate) include: String,
    pub(crate) exclude: String,
}

struct Replacing {
    paths: VecDeque<PathBuf>,
    total: usize,
    failed: Vec<String>,
    query: Query,
    with: String,
    preserve: bool,
}

#[derive(Default)]
pub struct FindPanel {
    query: Query,
    with: String,
    preserve: bool,
    replace: bool,
    focus: bool,
    searched: Query,
    results: Vec<FileHits>,
    note: String,
    rx: Option<Receiver<(Vec<FileHits>, Vec<String>)>>,
    confirm: Option<Option<usize>>,
    focused: Option<u64>,
    go: bool,
    replacing: Option<Replacing>,
}

fn glob(text: &str) -> Option<Regex> {
    let text = text.trim().replace('\\', "/");
    let text = text.trim_start_matches("./").trim_matches('/');
    let mut source = String::from("(?:^|/)");
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' if chars.peek() == Some(&'*') => {
                chars.next();
                let dirs = chars.next_if_eq(&'/').is_some();
                source.push_str(if dirs { "(?:.*/)?" } else { ".*" });
            }
            '*' => source.push_str("[^/]*"),
            '?' => source.push_str("[^/]"),
            c => source.push_str(&fancy_regex::escape(c.encode_utf8(&mut [0; 4]))),
        }
    }
    Regex::new(&(source + "(?:/|$)")).ok().filter(|_| !text.is_empty())
}

fn globs(text: &str) -> Vec<Regex> {
    text.split(',').filter_map(glob).collect()
}

fn listed(globs: &[Regex], path: &str) -> bool {
    globs.iter().any(|glob| glob.is_match(path).unwrap_or(false))
}

fn scan(text: &str, found: Vec<(usize, usize)>, limit: usize, kind: Option<crate::secrets::Kind>) -> Vec<Hit> {
    let (mut line, mut line_start, mut seen) = (1, 0, 0);
    let mut hits = vec![];
    let (mut context_at, mut inside) = (0, false);
    for (from, to) in found.into_iter().take(limit) {
        for (at, _) in text[seen..from].match_indices('\n') {
            line += 1;
            line_start = seen + at + 1;
        }
        seen = from;
        let line_end = text[from..].find('\n').map_or(text.len(), |at| from + at);
        let whole = &text[line_start..from];
        let shown = line_start + (whole.len() - whole.trim_start().len());
        let before = text[shown..from].chars().count();
        let length = text[from..to.min(line_end)].chars().count();
        if crate::secrets::contextual(kind) {
            for previous in text[context_at..line_start].lines() {
                inside = crate::secrets::after(kind, previous, inside);
            }
            context_at = line_start;
        }
        let masked = match crate::secrets::mask(kind, &text[line_start..line_end], inside) {
            std::borrow::Cow::Owned(s) => Some(s.chars().skip(text[line_start..shown].chars().count()).take(240).collect()),
            _ => None,
        };
        hits.push(Hit {
            masked,
            line,
            col: whole.chars().count() + 1,
            text: text[shown..line_end].chars().take(240).collect(),
            mark: (before.min(240), (before + length).min(240)),
        });
    }
    hits
}

// shortcut: files are read from disk, so unsaved edits are not searched, upgrade to reading open buffers if that matters
fn search(roots: &[(PathBuf, String)], query: &Query) -> (Vec<FileHits>, Vec<String>) {
    let mut out = vec![];
    let errors = each_file(roots, query, |_, path, _, hits| out.push(FileHits { path, hits, open: true }));
    (out, errors)
}

pub(crate) fn decode(path: &Path, bytes: &[u8]) -> (String, Encoding, bool) {
    let detected = Encoding::detect(bytes);
    let latin = detected == Encoding::Utf8 && !bytes.is_ascii() && crate::editorconfig::lookup(path).charset == Some(Encoding::Latin1);
    let encoding = if latin { Encoding::Latin1 } else { detected };
    let (text, lossy) = encoding.decode(bytes);
    (text, encoding, lossy)
}

pub(crate) fn each_file(roots: &[(PathBuf, String)], query: &Query, mut found: impl FnMut(&Path, String, &str, Vec<Hit>)) -> Vec<String> {
    let Ok(pattern) = Pattern::new(&query.text, query.case, query.word, query.regex && !query.structural) else { return vec![] };
    let mut structural = query.structural.then(|| Structural::new(&query.text));
    let (include, exclude) = (globs(&query.include), globs(&query.exclude));
    let (mut total, mut errors) = (0, vec![]);
    let files = roots.iter().flat_map(|(root, prefix)| crate::search::list_files(root).into_iter().map(move |p| (root.join(&p), format!("{prefix}{p}"))));
    for (full, path) in files {
        if (!include.is_empty() && !listed(&include, &path)) || listed(&exclude, &path) {
            continue;
        }
        let grammar = Grammar::of(std::path::Path::new(&path));
        if structural.is_some() && grammar.is_none() {
            continue;
        }
        let Ok(bytes) = std::fs::read(&full) else { continue };
        if bytes.len() > 4 * 1024 * 1024 || bytes.iter().take(8192).any(|b| *b == 0) {
            continue;
        }
        let text = decode(&full, &bytes).0.replace("\r\n", "\n");
        let ranges = match (structural.as_mut(), grammar) {
            (Some(structural), Some(grammar)) => match structural.find(grammar, &text) {
                Ok(found) => found.into_iter().map(|f| f.range).collect(),
                Err(error) => {
                    if !errors.contains(&error) {
                        errors.push(error);
                    }
                    continue;
                }
            },
            _ => pattern.find(&text),
        };
        let hits = scan(&text, ranges, MAX_HITS - total, crate::secrets::kind(std::path::Path::new(&path)));
        if !hits.is_empty() {
            total += hits.len();
            found(&full, path, &text, hits);
        }
        if total >= MAX_HITS {
            break;
        }
    }
    errors
}

impl FindPanel {
    pub fn focus(&mut self) {
        self.focus = true;
    }

    pub fn find_in(&mut self, include: String) {
        self.query.include = include;
        self.focus = true;
    }

    #[cfg(test)]
    pub(crate) fn include(&self) -> &str {
        &self.query.include
    }

    pub fn search_for(&mut self, query: Query) {
        self.query = query;
        self.go = true;
    }

    fn start(&mut self, roots: &[(PathBuf, String)], ctx: &egui::Context) {
        self.searched = self.query.clone();
        self.results.clear();
        self.rx = None;
        self.note.clear();
        if self.query.text.is_empty() {
            return;
        }
        if let Err(error) = Pattern::new(&self.query.text, self.query.case, self.query.word, self.query.regex && !self.query.structural) {
            self.note = error;
            return;
        }
        let (tx, rx) = channel();
        let (roots, query, ctx) = (roots.to_vec(), self.query.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(search(&roots, &query));
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    pub fn editor_query(&self, results: bool) -> Query {
        if results && !self.results.is_empty() { self.searched.clone() } else { self.query.clone() }
    }

    pub fn has_focus(&self, ctx: &egui::Context) -> bool {
        self.focused.is_some_and(|pass| pass + 1 >= ctx.cumulative_pass_nr())
    }

    fn run_replace(&mut self, target: Option<usize>, roots: &[(PathBuf, String)], ctx: &egui::Context) {
        if self.replacing.is_some() {
            return;
        }
        let files = self.results.iter().enumerate().filter(|(index, _)| target.is_none_or(|only| only == *index));
        let paths: VecDeque<PathBuf> = files.filter_map(|(_, file)| resolve(roots, &file.path)).collect();
        self.replacing = Some(Replacing { total: paths.len(), paths, failed: vec![], query: self.searched.clone(), with: self.with.clone(), preserve: self.preserve });
        ctx.request_repaint();
    }

    pub fn replacing(&self) -> bool {
        self.replacing.is_some()
    }

    pub fn replace_step(&mut self, limit: Duration, roots: &[(PathBuf, String)], editors: &mut Editors, cmds: &mut Vec<Command>, ctx: &egui::Context) {
        let Some(job) = self.replacing.as_mut() else { return };
        let (q, with, preserve) = (&job.query, &job.with, job.preserve);
        let pattern = Pattern::new(&q.text, q.case, q.word, q.regex && !q.structural);
        let mut structural = q.structural.then(|| Structural::new(&q.text));
        let started = Instant::now();
        while let Ok(pattern) = &pattern
            && let Some(path) = job.paths.pop_front()
        {
            let edits = |buf: &crate::editor::Document| match structural.as_mut() {
                Some(structural) => structural.edits(buf, with),
                None => buf.replacements(pattern, with, preserve, None),
            };
            job.failed.extend(editors.replace_in(&path, edits).err());
            if started.elapsed() >= limit {
                break;
            }
        }
        ctx.request_repaint();
        if pattern.is_ok() && !job.paths.is_empty() {
            self.note = format!("Replacing in file {} of {}...", job.total - job.paths.len(), job.total);
            return;
        }
        let failed = std::mem::take(&mut job.failed);
        self.replacing = None;
        if !failed.is_empty() {
            ui::notify(failed.join("\n"));
        }
        cmds.push(Command::RefreshExplorer);
        self.start(roots, ctx);
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, roots: &[(PathBuf, String)], editors: &mut Editors, cmds: &mut Vec<Command>) {
        let ctx = ui.ctx().clone();
        if let Some((found, errors)) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            let (hits, files) = (found.iter().map(|file| file.hits.len()).sum::<usize>(), found.len());
            self.note = match hits {
                0 if !errors.is_empty() => errors.join("\n"),
                0 => "No results".to_owned(),
                n if n >= MAX_HITS => format!("First {n} results in {files} files"),
                n => format!("{n} results in {files} files"),
            };
            if hits > 0 && !errors.is_empty() {
                self.note = format!("{}\n{}", self.note, errors.join("\n"));
            }
            self.results = found;
            self.rx = None;
        }
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        ui.painter().rect_filled(rect, 0, ui::mix(theme.panel, theme.bar, 0.5));
        ui.painter().text(pos2(rect.left() + 12.0, rect.center().y), Align2::LEFT_CENTER, "SEARCH", FontId::proportional(ui::NOTE), theme.text);
        if roots.is_empty() {
            ui.add_space(12.0);
            ui.label(RichText::new("   Open a folder to search in files.").color(theme.text_dim));
            return;
        }
        let mut go = std::mem::take(&mut self.go);
        let body = ui.available_rect_before_wrap().shrink2(vec2(8.0, 6.0));
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.spacing_mut().item_spacing = vec2(2.0, 5.0);
            let width = ui.available_width();
            let enter = ui.input(|i| i.key_pressed(Key::Enter));
            let (pass, mut focused) = (ui.ctx().cumulative_pass_nr(), None);
            let mut field = |ui: &mut Ui, text: &mut String, hint: &str, focus: bool| {
                let resp = ui.add(TextEdit::singleline(text).margin(ui::FIELD).desired_width(width).hint_text(hint));
                focused = focused.or(resp.has_focus().then_some(pass));
                let entered = resp.lost_focus() && enter;
                if focus || entered {
                    resp.request_focus();
                }
                entered
            };
            go |= field(ui, &mut self.query.text, "Search", std::mem::take(&mut self.focus));
            let (mut open, mut new, mut collapse, mut clear) = (false, false, false, false);
            ui.horizontal(|ui| {
                let q = &mut self.query;
                for (icon, value, tip) in [
                    (icons::TEXT_AA, &mut q.case, "Match Case"),
                    (icons::TEXT_UNDERLINE, &mut q.word, "Match Whole Word"),
                    (icons::ASTERISK, &mut q.regex, "Use Regular Expression"),
                    (icons::TREE_STRUCTURE, &mut q.structural, "Structural Search (code pattern with $NAME and $$$NAME holes)"),
                    (icons::SWAP, &mut self.replace, "Toggle Replace"),
                ] {
                    if ui::icon_button(ui, theme, icon, 22.0, *value, tip).clicked() {
                        *value ^= true;
                        go |= icon != icons::SWAP && !q.text.is_empty();
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    clear = ui::icon_button(ui, theme, icons::X, 22.0, false, "Clear Results").clicked();
                    collapse = ui::icon_button(ui, theme, icons::ARROWS_IN_LINE_VERTICAL, 22.0, false, "Collapse All").clicked();
                    open = ui::icon_button(ui, theme, icons::ARROW_SQUARE_OUT, 22.0, false, "Open Results in Editor").clicked();
                    new = ui::icon_button(ui, theme, icons::FILE_PLUS, 22.0, false, "New Search Editor").clicked();
                });
            });
            if self.replace {
                go |= field(ui, &mut self.with, "Replace", false);
                ui.horizontal(|ui| {
                    if ui::icon_button(ui, theme, icons::TEXT_T, 22.0, self.preserve, "Preserve Case").clicked() {
                        self.preserve ^= true;
                    }
                    if ui.add_enabled(!self.results.is_empty(), egui::Button::new("Replace All")).clicked() {
                        self.confirm = Some(None);
                    }
                });
            }
            go |= field(ui, &mut self.query.include, "Files to include, like src, *.rs", false);
            go |= field(ui, &mut self.query.exclude, "Files to exclude", false);
            self.focused = focused;
            if self.rx.is_none() {
                ui.label(RichText::new(&self.note).size(ui::NOTE).color(theme.text_dim));
            }
            if clear {
                self.results.clear();
                self.note.clear();
            }
            if collapse {
                self.results.iter_mut().for_each(|file| file.open = false);
            }
            if open || new {
                cmds.push(if open { Command::OpenSearchEditor } else { Command::NewSearchEditor });
            }
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ScrollArea::vertical().id_salt("find_results").auto_shrink(false).show_viewport(ui, |ui, viewport| {
                if self.rx.is_some() && self.results.is_empty() {
                    let rows = ui.scope(|ui| ui::skeleton(ui, theme, 5)).response;
                    rows.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), "Searching"));
                }
                let width = ui.available_width();
                let total: usize = self.results.iter().map(|file| 1 + if file.open { file.hits.len() } else { 0 }).sum();
                let origin = ui.cursor().min;
                ui.allocate_space(vec2(width, total as f32 * ROW));
                let first = (viewport.min.y / ROW).floor().max(0.0) as usize;
                let last = (viewport.max.y / ROW).ceil().max(0.0) as usize + 1;
                let at = |row: usize| Rect::from_min_size(origin + vec2(0.0, row as f32 * ROW), vec2(width, ROW));
                let mut next = 0;
                for (index, file) in self.results.iter_mut().enumerate() {
                    if next >= last {
                        break;
                    }
                    let top = next;
                    next += 1 + if file.open { file.hits.len() } else { 0 };
                    if next <= first {
                        continue;
                    }
                    if top >= first {
                        let r = at(top);
                        let id = Id::new(("find_file", &file.path));
                        let row = ui.interact(r, id, Sense::click());
                        ui::row_bg(ui, theme, r, row.id, row.hovered(), false);
                        let (dir, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
                        ui::tree_item(ui, &row, &format!("{name} {dir}, {} matches", file.hits.len()), false, 0, Some(file.open));
                        let max = r.right() - 52.0;
                        let caret = if file.open { icons::CARET_DOWN } else { icons::CARET_RIGHT };
                        ui.painter().text(pos2(r.left() + 12.0, r.center().y), Align2::CENTER_CENTER, caret, FontId::proportional(ui::SMALL), theme.text_dim);
                        let end = ui::fit(ui, pos2(r.left() + 22.0, r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(ui::BODY), theme.text, max - r.left() - 22.0);
                        ui::fit(ui, pos2(end.right() + 8.0, r.center().y), Align2::LEFT_CENTER, dir, FontId::proportional(ui::NOTE), theme.text_dim, max - end.right() - 8.0);
                        let side = r.with_min_x(r.right() - 50.0);
                        if self.replace && ui.rect_contains_pointer(r) {
                            ui.scope_builder(UiBuilder::new().max_rect(side).layout(Layout::right_to_left(Align::Center)), |ui| {
                                if ui::icon_button(ui, theme, icons::SWAP, 20.0, false, "Replace All in This File").clicked() {
                                    self.confirm = Some(Some(index));
                                }
                            });
                        } else {
                            ui.painter().text(side.right_center() - vec2(8.0, 0.0), Align2::RIGHT_CENTER, file.hits.len(), FontId::proportional(ui::NOTE), theme.text_dim);
                        }
                        if row.clicked() {
                            file.open ^= true;
                        }
                    }
                    if !file.open {
                        continue;
                    }
                    let skip = first.saturating_sub(top + 1);
                    let take = last.saturating_sub(top + 1).min(file.hits.len());
                    for (n, hit) in file.hits.iter().enumerate().take(take).skip(skip) {
                        let r = at(top + 1 + n);
                        let id = Id::new(("find_hit", &file.path, n));
                        let row = ui.interact(r, id, Sense::click());
                        ui::row_bg(ui, theme, r, row.id, row.hovered(), false);
                        let text = hit.masked.as_deref().filter(|_| editors.config.hide_secrets).unwrap_or(&hit.text);
                        let byte = |col: usize| text.char_indices().nth(col).map_or(text.len(), |c| c.0);
                        ui::tree_item(ui, &row, text.trim(), false, 1, None);
                        let (from, to) = (byte(hit.mark.0), byte(hit.mark.1));
                        let plain = TextFormat::simple(FontId::monospace(12.0), theme.text);
                        let found = TextFormat { background: ui::with_alpha(theme.accent, 0.3), ..plain.clone() };
                        let mut job = LayoutJob::default();
                        job.append(&text[..from], 0.0, plain.clone());
                        job.append(&text[from..to], 0.0, found);
                        job.append(&text[to..], 0.0, plain);
                        job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 38.0);
                        let painter = ui.painter().with_clip_rect(r);
                        let galley = painter.layout_job(job);
                        painter.galley(pos2(r.left() + 30.0, r.center().y - galley.size().y / 2.0), galley, Color32::PLACEHOLDER);
                        if row.on_hover_text(format!("{}:{}", file.path, hit.line)).clicked() {
                            cmds.extend(resolve(roots, &file.path).map(Command::OpenPath));
                            cmds.push(Command::GoTo(hit.line, hit.col));
                        }
                    }
                }
            });
        });
        if go {
            self.start(roots, &ctx);
        }
        let Some(target) = self.confirm else { return };
        let chosen = || self.results.iter().enumerate().filter(|(index, _)| target.is_none_or(|only| only == *index)).map(|(_, file)| file.hits.len());
        let about = format!(
            "Replace {} occurrences in {} files with \"{}\"? Files that are not open in the editor are changed on disk, and that cannot be undone.",
            chosen().sum::<usize>(),
            chosen().count(),
            self.with
        );
        let mut choice = None;
        let modal = ui::modal(&ctx, "find_replace", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(380.0);
            ui.heading("Replace in files");
            ui.add(egui::Label::new(about).wrap());
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                for (label, value) in [("Replace", true), ("Cancel", false)] {
                    if keys.choice(ui, label, value) {
                        choice = Some(value);
                    }
                }
            });
        });
        if modal.should_close() {
            choice = Some(false);
        }
        if let Some(replace) = choice {
            self.confirm = None;
            if replace {
                self.run_replace(target, roots, &ctx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_search_results_before_clipping_and_keeps_match_columns() {
        use crate::secrets::Kind;
        let pattern = Pattern::new("token", true, false, false).unwrap();
        let url = format!("   https://me:token{}@host", "x".repeat(250));
        let hits = scan(&url, pattern.find(&url), 10, Some(Kind::Url));
        let hit = &hits[0];
        assert_eq!((hit.col, hit.mark), (15, (11, 16)));
        assert!(hit.text.contains("token"));
        assert_eq!(hit.masked, Some(format!("https://me:{}", "\u{2022}".repeat(229))));
        let pem = "token\n-----BEGIN KEY-----\ntoken\n-----END KEY-----\ntoken";
        let hits = scan(pem, pattern.find(pem), 10, Some(Kind::Pem));
        assert_eq!(hits.iter().map(|h| h.masked.is_some()).collect::<Vec<_>>(), [false, true, false]);
    }

    #[test]
    fn matches_globs_scans_lines_and_replaces_on_disk() {
        let globs = globs("src, *.md,docs/**/*.txt ");
        let hit = |path: &str| listed(&globs, path);
        assert!(hit("src/a.rs") && hit("x/src/b.rs") && hit("README.md") && hit("docs/a/b/c.txt") && hit("docs/c.txt"));
        assert!(!hit("srcs/a.rs") && !hit("a.mdx") && !hit("docs/c.rs"));

        let pattern = Pattern::new("foo", true, false, false).unwrap();
        let hits = scan("a\n  x foo foo\nfoo", pattern.find("a\n  x foo foo\nfoo"), 10, None);
        assert_eq!(hits[0], Hit { masked: None, line: 2, col: 5, text: "x foo foo".into(), mark: (2, 5) });
        assert_eq!(hits.iter().map(|h| (h.line, h.col)).collect::<Vec<_>>(), vec![(2, 5), (2, 9), (3, 1)]);

        let dir = std::env::temp_dir().join(format!("halo-find-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/a.txt"), "one foo\r\nFoo two\r\n").unwrap();
        std::fs::write(dir.join("b.md"), "foo").unwrap();
        let query = Query { text: "foo".into(), include: "*.txt".into(), ..Default::default() };
        let found = search(&[(dir.clone(), String::new())], &query).0;
        assert_eq!((found.len(), found[0].path.as_str(), found[0].hits.len()), (1, "sub/a.txt", 2));
        let other = std::env::temp_dir().join(format!("halo-find-other-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("c.txt"), "foo").unwrap();
        let roots = [(dir.clone(), "api/".to_owned()), (other.clone(), "web/".to_owned())];
        let found = search(&roots, &Query { text: "foo".into(), ..Default::default() }).0;
        let paths: Vec<&str> = found.iter().map(|f| f.path.as_str()).collect();
        assert!(paths.starts_with(&["api/b.md"]) && paths.contains(&"api/sub/a.txt") && paths.last() == Some(&"web/c.txt"));
        let only = search(&roots, &Query { text: "foo".into(), include: "./web/**".into(), ..Default::default() }).0;
        assert_eq!(only.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["web/c.txt"]);
        assert_eq!(resolve(&roots, "web/c.txt"), Some(other.join("c.txt")));
        let _ = std::fs::remove_dir_all(&other);
        let mut editors = Editors::new();
        let any = Pattern::new("foo", false, false, false).unwrap();
        let edits = |buf: &crate::editor::Document| buf.replacements(&any, "bar", true, None);
        assert_eq!(editors.replace_in(&dir.join("sub/a.txt"), edits), Ok(2));
        assert_eq!(std::fs::read_to_string(dir.join("sub/a.txt")).unwrap(), "one bar\r\nBar two\r\n");
        std::fs::write(dir.join("latin.txt"), b"bar \xe9\n").unwrap();
        let (ctx, roots) = (egui::Context::default(), [(dir.clone(), String::new())]);
        let searched = Query { text: "bar".into(), ..Default::default() };
        let results = ["sub/a.txt", "latin.txt"].map(|p| FileHits { path: p.into(), hits: vec![], open: true }).into_iter().collect();
        let mut panel = FindPanel { query: searched.clone(), searched, with: "new".into(), results, ..Default::default() };
        panel.run_replace(None, &roots, &ctx);
        let mut cmds = vec![];
        panel.replace_step(Duration::ZERO, &roots, &mut editors, &mut cmds, &ctx);
        assert!(panel.replacing.is_some() && cmds.is_empty(), "one file for each step");
        panel.replace_step(Duration::ZERO, &roots, &mut editors, &mut cmds, &ctx);
        assert!(panel.replacing.is_none() && cmds == [Command::RefreshExplorer]);
        assert_eq!(std::fs::read_to_string(dir.join("sub/a.txt")).unwrap(), "one new\r\nnew two\r\n");
        assert_eq!(std::fs::read(dir.join("latin.txt")).unwrap(), b"bar \xe9\n", "a file that is not valid UTF-8 is left alone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn structural_search_reads_only_files_with_a_grammar_and_reports_patterns_that_do_not_parse() {
        let dir = std::env::temp_dir().join(format!("halo-find-ssr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rs"), "fn f() {\r\n    foo(1);\r\n    foo( 2, 3 );\r\n}\r\n").unwrap();
        std::fs::write(dir.join("b.py"), "foo(x)\n").unwrap();
        std::fs::write(dir.join("c.txt"), "foo(1)\n").unwrap();
        let roots = [(dir.clone(), String::new())];
        let query = |text: &str| Query { text: text.into(), structural: true, regex: true, ..Default::default() };
        let (found, errors) = search(&roots, &query("foo($$$A)"));
        let mut seen: Vec<(&str, Vec<usize>)> = found.iter().map(|f| (f.path.as_str(), f.hits.iter().map(|h| h.line).collect())).collect();
        seen.sort();
        assert_eq!((seen, errors), (vec![("a.rs", vec![2, 3]), ("b.py", vec![1])], vec![]));
        let (found, mut errors) = search(&roots, &query("fn ("));
        errors.sort();
        assert!(found.is_empty());
        assert_eq!(errors, ["The pattern is not valid Python code.", "The pattern is not valid Rust code."]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enter_in_the_search_field_starts_the_search_and_keeps_the_focus() {
        use eframe::egui::{Event, RawInput};
        let dir = std::env::temp_dir().join(format!("halo-find-enter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "one foo\n").unwrap();
        let (roots, ctx) = ([(dir.clone(), String::new())], egui::Context::default());
        let (mut panel, mut editors) = (FindPanel { focus: true, ..Default::default() }, Editors::new());
        let mut frame = |panel: &mut FindPanel, events| {
            ctx.run_ui(RawInput { events, ..Default::default() }, |ui| panel.ui(ui, &Theme::dark(), &roots, &mut editors, &mut vec![])).textures_delta.clear();
        };
        let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        frame(&mut panel, vec![]);
        frame(&mut panel, vec![Event::Text("foo".into())]);
        assert!(panel.rx.is_none() && panel.searched.text.is_empty());
        frame(&mut panel, vec![enter(true), enter(false)]);
        assert_eq!(panel.searched.text, "foo");
        frame(&mut panel, vec![Event::Text("d".into())]);
        assert_eq!(panel.query.text, "food");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lays_out_only_visible_result_rows_and_clicks_resolve_after_scrolling() {
        use eframe::egui::{Event, MouseWheelUnit, PointerButton, RawInput, Shape, TouchPhase};
        let hit = |n: usize| Hit { masked: None, line: n + 1, col: 1, text: format!("let value_{n} = {n};"), mark: (4, 11) };
        let mut panel = FindPanel::default();
        panel.query.text = "value".into();
        panel.results = (0..50).map(|i| FileHits { path: format!("src/f{i}.rs"), hits: (0..100).map(hit).collect(), open: true }).collect();
        let roots = [(PathBuf::from("root"), String::new())];
        let mut editors = Editors::new();
        let ctx = egui::Context::default();
        let mut cmds = vec![];
        let mut frame = |panel: &mut FindPanel, events: Vec<Event>, cmds: &mut Vec<Command>| {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 600.0))), events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| panel.ui(ui, &Theme::dark(), &roots, &mut editors, cmds));
            out.textures_delta.clear();
            out.shapes.iter().filter(|shape| matches!(shape.shape, Shape::Text(_))).count()
        };
        let painted = frame(&mut panel, vec![Event::PointerMoved(pos2(100.0, 300.0))], &mut cmds);
        assert!(painted > 0 && painted < 80, "{painted} text shapes");
        let wheel = Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(0.0, -1.0e6), modifiers: Default::default(), phase: TouchPhase::Move };
        frame(&mut panel, vec![wheel], &mut cmds);
        for _ in 0..5 {
            let painted = frame(&mut panel, vec![], &mut cmds);
            assert!(painted < 80, "{painted} text shapes");
        }
        let click = |pressed| Event::PointerButton { pos: pos2(100.0, 583.0), button: PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&mut panel, vec![Event::PointerMoved(pos2(100.0, 583.0))], &mut cmds);
        frame(&mut panel, vec![click(true)], &mut cmds);
        frame(&mut panel, vec![click(false)], &mut cmds);
        assert!(matches!(&cmds[..], [Command::OpenPath(path), Command::GoTo(100, 1)] if *path == PathBuf::from("root").join("src/f49.rs")), "{} commands", cmds.len());
    }
}
