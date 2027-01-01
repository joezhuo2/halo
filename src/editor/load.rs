use super::buffer::{Document, HUGE, Sel};
use super::highlight::Highlighter;
use super::image_view::{self, ImageView};
use super::stream_view::StreamView;
use super::hex_view::HexView;
use super::intel::from_lsp;
use super::model_view::ModelView;
use super::{Doc, Editors, Tab};
use crate::settings::Settings;
use crate::theme::Theme;
use crate::ui;
use eframe::egui::{self, Align, CornerRadius, Layout, Rect, RichText, Ui, UiBuilder, vec2};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

pub enum Place {
    Goto(usize, usize),
    Lsp((usize, usize)),
}

pub enum Content {
    Text,
    Deferred,
    Loading { rx: Receiver<Loaded>, at: Option<Place> },
    Binary,
    Stream(Box<StreamView>),
    Hex(Box<HexView>),
    Image(Box<ImageView>),
    Model(Box<ModelView>),
    Array(Box<crate::debug::ArrayView>),
    Multi(Box<super::multi_diff::MultiDiff>),
    History(Box<super::history_view::HistoryView>),
    Procs(Box<super::process_view::ProcessView>),
    Remote(Box<super::remote_view::RemoteView>),
}

impl Content {
    pub fn is_text(&self) -> bool {
        matches!(self, Content::Text)
    }
}

pub enum Loaded {
    Doc(Box<Document>),
    Binary,
    Huge,
    Failed(String),
}

pub fn spawn(path: PathBuf, force: bool) -> Receiver<Loaded> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(read(&path, force));
    });
    rx
}

fn read(path: &Path, force: bool) -> Loaded {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    let size = match std::fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(e) => return Loaded::Failed(format!("Cannot open {name}: {e}")),
    };
    if size > HUGE && !force {
        return Loaded::Huge;
    }
    match std::fs::read(path) {
        Ok(bytes) => Document::from_bytes(path, &bytes, None, force).map_or(Loaded::Binary, |doc| Loaded::Doc(Box::new(doc))),
        Err(e) => Loaded::Failed(format!("Cannot open {name}: {e}")),
    }
}

fn pending(path: &Path) -> Content {
    if super::model_file::is_model(path) {
        return Content::Model(Box::new(ModelView::open(path.to_path_buf())));
    }
    match image_view::is_image(path) {
        true => Content::Image(Box::new(ImageView::open(path.to_path_buf()))),
        false => Content::Loading { rx: spawn(path.to_path_buf(), false), at: None },
    }
}

fn stream(doc: &mut Doc, ctx: &egui::Context) -> bool {
    let Some(path) = doc.buf.path.clone().filter(|_| !doc.buf.is_dirty() && matches!(doc.content, Content::Text)) else { return false };
    let mut buf = Document::from_text("", doc.buf.title.clone());
    (buf.path, buf.read_only) = (Some(path.clone()), true);
    (doc.buf, doc.content) = (buf, Content::Stream(Box::new(StreamView::open(path, ctx))));
    doc.hl = Highlighter::new(None, &doc.buf.rope);
    true
}

fn notice_page(ui: &mut Ui, theme: &Theme, rect: Rect, text: &str, buttons: &[&str]) -> Option<usize> {
    ui.painter().rect_filled(rect, CornerRadius::ZERO, theme.bg);
    let mut clicked = None;
    let area = Rect::from_center_size(rect.center(), vec2(rect.width().min(520.0), 140.0));
    ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(text).color(theme.text_dim));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - buttons.iter().map(|b| b.len() as f32 * 7.5 + 24.0).sum::<f32>()).max(0.0) / 2.0);
                for (i, button) in buttons.iter().enumerate() {
                    if ui.button(*button).clicked() {
                        clicked = Some(i);
                    }
                }
            });
        });
    });
    clicked
}

impl Editors {
    fn placeholder(&mut self, path: &Path, content: Content) -> u64 {
        let title = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        let mut buf = Document::from_text("", title);
        buf.path = Some(path.to_path_buf());
        buf.read_only = true;
        if self.held.contains_key(path) {
            buf.mark_dirty();
        }
        let id = self.insert_doc(buf);
        if let Some(doc) = self.docs.get_mut(&id) {
            doc.content = content;
        }
        id
    }

    pub(super) fn insert_pending(&mut self, path: &Path) -> u64 {
        self.placeholder(path, pending(path))
    }

    pub(super) fn insert_deferred(&mut self, path: &Path) -> u64 {
        self.placeholder(path, Content::Deferred)
    }

    fn wake(&mut self, id: u64) {
        if let Some(doc) = self.docs.get_mut(&id).filter(|d| matches!(d.content, Content::Deferred))
            && let Some(path) = doc.buf.path.as_deref()
        {
            doc.content = pending(path);
        }
    }

    pub(super) fn poll_loads(&mut self, ctx: &egui::Context) {
        let waiting: Vec<u64> = self.docs.iter().filter(|(_, d)| matches!(d.content, Content::Loading { .. })).map(|(id, _)| *id).collect();
        for id in waiting {
            let Some(Content::Loading { rx, .. }) = self.docs.get(&id).map(|d| &d.content) else { continue };
            let loaded = match rx.try_recv() {
                Ok(loaded) => loaded,
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(30));
                    continue;
                }
                Err(TryRecvError::Disconnected) => Loaded::Failed("The file could not be read.".into()),
            };
            match loaded {
                Loaded::Doc(buf) => self.arrive(id, *buf),
                Loaded::Binary => self.docs.get_mut(&id).iter_mut().for_each(|d| d.content = Content::Binary),
                Loaded::Huge => self.docs.get_mut(&id).iter_mut().for_each(|d| d.content = Content::Stream(Box::new(StreamView::open(d.buf.path.clone().unwrap_or_default(), ctx)))),
                Loaded::Failed(error) => {
                    let tabs: Vec<_> = (0..self.groups.len()).flat_map(|g| (0..self.groups[g].tabs.len()).rev().map(move |t| (g, t))).collect();
                    let tabs: Vec<_> = tabs.into_iter().filter(|(g, t)| self.groups[*g].tabs[*t].doc == id).collect();
                    for (g, t) in tabs {
                        self.close_tab(g, t);
                    }
                    match self.is_empty() {
                        true => ui::notify(error),
                        false => self.banner = Some((error, None)),
                    }
                }
            }
        }
    }

    fn arrive(&mut self, id: u64, mut buf: Document) {
        buf.large = buf.rope.len_bytes() as u64 > self.large_bytes;
        if self.config.persistent_undo && !buf.large {
            buf.read_undo();
        }
        if !self.config.of(buf.path.as_deref()).detect_indentation {
            buf.indent = buf.editorconfig.indent(None);
        }
        if let Some(saved) = buf.path.as_ref().and_then(|path| self.held.get_mut(path)) {
            *saved = Some(buf.version);
            buf.mark_dirty();
        }
        let note = buf.note.clone();
        let Some(doc) = self.docs.get_mut(&id) else { return };
        let at = match std::mem::replace(&mut doc.content, Content::Text) {
            Content::Loading { at, .. } => at,
            _ => None,
        };
        let caret = at.map(|place| match place {
            Place::Goto(line, column) => {
                let line = line.min(buf.lines() - 1);
                buf.line_start(line) + column.min(buf.line_len(line))
            }
            Place::Lsp(pos) => from_lsp(&buf, pos),
        });
        doc.hl = Highlighter::new(buf.path.as_deref().filter(|_| !buf.large), &buf.rope);
        doc.buf = buf;
        if let Some(note) = note {
            self.banner = Some((note, None));
        }
        if let Some(pos) = caret {
            for tab in self.groups.iter_mut().flat_map(|g| &mut g.tabs).filter(|t| t.doc == id && t.diff.is_none()) {
                tab.sels = vec![Sel::caret(pos)];
                tab.reveal = Some(pos);
            }
        }
    }

    pub(super) fn load_now(&mut self, id: u64) {
        self.wake(id);
        let path = self.docs.get(&id).filter(|d| matches!(d.content, Content::Loading { .. })).and_then(|d| d.buf.path.clone());
        if let Some(buf) = path.and_then(|path| Document::load(&path).ok()) {
            self.arrive(id, buf);
        }
    }

    pub fn loading(&self, path: &Path) -> bool {
        self.find_doc(path).is_some_and(|id| matches!(self.docs[&id].content, Content::Loading { .. }))
    }

    pub fn reread(&mut self, path: &Path) {
        let Some(doc) = self.find_doc(path).and_then(|id| self.docs.get_mut(&id)) else { return };
        match &doc.content {
            Content::Deferred | Content::Loading { .. } => {}
            Content::Text if !doc.buf.large => drop(self.reload(false)),
            Content::Hex(_) => doc.content = Content::Hex(Box::new(HexView::open(path.to_path_buf()))),
            _ => doc.content = Content::Deferred,
        }
    }

    pub(super) fn pend_place(&mut self, place: Place) -> bool {
        let Some((g, t)) = self.active_tab() else { return false };
        self.wake(self.groups[g].tabs[t].doc);
        match self.docs.get_mut(&self.groups[g].tabs[t].doc) {
            Some(Doc { content: Content::Loading { at, .. }, .. }) => {
                *at = Some(place);
                true
            }
            _ => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn special(&mut self, ui: &mut Ui, g: usize, body: &mut Rect, theme: &Theme, settings: &Settings, doc: &mut Doc, tab: &mut Tab) -> bool {
        if let (Some(md), Content::Text) = (tab.md.as_mut(), &doc.content) {
            let out = md.ui(ui, theme, *body, &doc.buf, doc.top, settings.font_size + 1.0);
            self.previews.extend(out.into_iter().map(|out| (g, tab.doc, out)));
            return true;
        }
        if let (Some(table), Content::Text) = (tab.table.as_mut(), &doc.content) {
            table.ui(ui, theme, *body, &doc.buf, settings.font_size);
            return true;
        }
        if doc.content.is_text() && self.assembly_ui(ui, g, body, theme, doc, tab) {
            return true;
        }
        let force = |doc: &mut Doc| {
            if let Some(path) = doc.buf.path.clone() {
                doc.content = Content::Loading { rx: spawn(path, true), at: None };
            }
        };
        let mut to_stream = false;
        match &mut doc.content {
            Content::Text => {
                if doc.buf.large {
                    let bar = Rect::from_min_size(body.min, vec2(body.width(), 26.0));
                    body.min.y = bar.bottom();
                    ui.painter().rect_filled(bar, CornerRadius::ZERO, theme.panel);
                    ui.scope_builder(UiBuilder::new().max_rect(bar).layout(Layout::left_to_right(Align::Center)), |ui| {
                        ui.add_space(10.0);
                        ui.label(RichText::new("Large file: highlighting, language features, minimap, git changes, blame, word wrap and local history are off.").size(ui::NOTE).color(theme.text_dim));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(6.0);
                            if ui.small_button("Enable Anyway").clicked() {
                                doc.buf.large = false;
                                doc.hl = Highlighter::new(doc.buf.path.as_deref(), &doc.buf.rope);
                            }
                            if !doc.buf.is_dirty() && ui.small_button("Log Viewer").on_hover_text("Stream the file from disk, with search and follow").clicked() {
                                to_stream = true;
                            }
                        });
                    });
                }
                to_stream && stream(doc, ui.ctx())
            }
            Content::Deferred | Content::Loading { .. } => {
                if matches!(doc.content, Content::Deferred)
                    && let Some(path) = doc.buf.path.as_deref()
                {
                    doc.content = pending(path);
                }
                ui.painter().rect_filled(*body, CornerRadius::ZERO, theme.bg);
                ui::spinner(ui, body.center(), 10.0, theme.text_dim);
                true
            }
            Content::Binary => {
                let text = "The file is not displayed in the text editor because it is either binary or uses an unsupported text encoding.";
                match notice_page(ui, theme, *body, text, &["Open Anyway", "Open in Hex Editor"]) {
                    Some(0) => force(doc),
                    Some(_) => doc.content = Content::Hex(Box::new(HexView::open(doc.buf.path.clone().unwrap_or_default()))),
                    None => {}
                }
                true
            }
            Content::Hex(view) => {
                if view.ui(ui, theme, *body, settings.font_size) {
                    force(doc);
                }
                true
            }
            Content::Stream(view) => {
                if view.ui(ui, theme, *body, settings.font_size) {
                    force(doc);
                }
                true
            }
            Content::Image(view) => {
                view.ui(ui, theme, *body, &format!("{}:{}", doc.buf.title, tab.doc));
                true
            }
            Content::Model(view) => {
                match view.error().map(|e| format!("The model file cannot be shown. {e}")) {
                    None => view.ui(ui, theme, *body),
                    Some(text) => {
                        let path = doc.buf.path.clone().unwrap_or_default();
                        match notice_page(ui, theme, *body, &text, &["Try Again", "Open in Hex Editor"]) {
                            Some(0) => doc.content = pending(&path),
                            Some(_) => doc.content = Content::Hex(Box::new(HexView::open(path))),
                            None => {}
                        }
                    }
                }
                true
            }
            Content::Array(view) => {
                view.ui(ui, theme, *body);
                doc.buf.title = view.title();
                true
            }
            Content::Multi(_) | Content::History(_) | Content::Remote(_) => true,
            Content::Procs(view) => {
                view.ui(ui, theme, *body, settings.font_size);
                true
            }
        }
    }

    pub fn stream_active(&mut self, ctx: &egui::Context) -> bool {
        let Some((g, t)) = self.active_tab() else { return false };
        self.docs.get_mut(&self.groups[g].tabs[t].doc).is_some_and(|doc| stream(doc, ctx))
    }

    pub fn hex_active(&mut self) -> bool {
        let Some((g, t)) = self.active_tab() else { return false };
        let Some(doc) = self.docs.get_mut(&self.groups[g].tabs[t].doc) else { return false };
        let Some(path) = doc.buf.path.clone().filter(|_| !doc.buf.is_dirty()) else { return false };
        let mut buf = Document::from_text("", doc.buf.title.clone());
        (buf.path, buf.read_only) = (Some(path.clone()), true);
        (doc.buf, doc.content) = (buf, Content::Hex(Box::new(HexView::open(path))));
        doc.hl = Highlighter::new(None, &doc.buf.rope);
        self.groups[g].tabs[t].table = None;
        true
    }

    pub fn toggle_table(&mut self) -> bool {
        let Some((g, t)) = self.active_tab() else { return false };
        let tab = &mut self.groups[g].tabs[t];
        tab.table = match tab.table.take() {
            Some(_) => None,
            None => Some(Box::default()),
        };
        self.want_focus = tab.table.is_none();
        true
    }

    pub fn image_status(&self) -> Option<String> {
        let (g, t) = self.active_tab()?;
        match &self.docs.get(&self.groups[g].tabs[t].doc)?.content {
            Content::Image(view) => view.status(),
            _ => None,
        }
    }

    pub fn image_zoom(&mut self, by: Option<f32>) -> bool {
        let Some((g, t)) = self.active_tab() else { return false };
        match self.docs.get_mut(&self.groups[g].tabs[t].doc).map(|d| &mut d.content) {
            Some(Content::Image(view)) if view.ready() => {
                view.step(by);
                true
            }
            _ => false,
        }
    }

    pub(super) fn reopen_text(&mut self, id: u64) {
        if self.docs.get_mut(&id).is_some_and(super::notebook_view::swap) {
            return;
        }
        if let Some(doc) = self.docs.get_mut(&id)
            && matches!(doc.content, Content::Image(_))
            && let Some(path) = doc.buf.path.clone()
        {
            doc.content = Content::Loading { rx: spawn(path, false), at: None };
        }
    }

    #[cfg(test)]
    pub fn finish_loads(&mut self) {
        let ctx = egui::Context::default();
        for _ in 0..500 {
            self.poll_loads(&ctx);
            if !self.docs.values().any(|d| matches!(d.content, Content::Loading { .. })) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("loads did not finish");
    }
}

#[cfg(test)]
mod tests {
    use super::super::Command;
    use super::*;
    use crate::git::Git;
    use crate::settings::Settings;

    fn frame(ctx: &egui::Context, editors: &mut Editors) {
        let (theme, git, settings) = (Theme::dark(), Git::new(), Settings::default());
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 600.0))), focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &theme, &settings, &git, &mut vec![]));
        out.textures_delta.clear();
    }

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn content(editors: &Editors) -> &Content {
        &editors.docs.values().next().unwrap().content
    }

    #[test]
    fn binary_files_show_a_notice_and_never_save_until_opened_anyway() {
        let dir = dir("binary");
        let path = dir.join("data.bin");
        std::fs::write(&path, [b'M', b'Z', 0, 1, 2, 3, 0, 0, b'x']).unwrap();
        let (ctx, settings) = (egui::Context::default(), Settings::default());
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        assert!(matches!(content(&editors), Content::Binary));
        frame(&ctx, &mut editors);
        editors.exec(&Command::Save, &settings, &ctx);
        assert!(!editors.save_doc(*editors.docs.keys().next().unwrap(), true));
        assert_eq!(std::fs::read(&path).unwrap(), [b'M', b'Z', 0, 1, 2, 3, 0, 0, b'x']);
        let id = *editors.docs.keys().next().unwrap();
        editors.docs.get_mut(&id).unwrap().content = Content::Loading { rx: spawn(path.clone(), true), at: None };
        editors.finish_loads();
        assert!(content(&editors).is_text() && editors.docs[&id].buf.len() == 9);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn closing_all_editors_asks_about_unsaved_hex_edits() {
        let dir = dir("hex-close");
        let path = dir.join("a.txt");
        std::fs::write(&path, "abc").unwrap();
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        assert!(editors.hex_active());
        let Content::Hex(hex) = &mut editors.docs.values_mut().next().unwrap().content else { panic!() };
        hex.dirty = true;
        editors.close_all_tabs();
        assert!(editors.closing.is_some() && editors.docs.len() == 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_waiting_for_its_upload_opens_unsaved_and_saves_again() {
        let dir = dir("held");
        let (text, binary) = (dir.join("a.txt"), dir.join("b.bin"));
        std::fs::write(&text, "one").unwrap();
        std::fs::write(&binary, [b'M', 0, 1]).unwrap();
        let mut editors = Editors::new();
        for path in [&text, &binary] {
            editors.held.insert(path.clone(), None);
            editors.open_restored(path);
            let id = editors.find_doc(path).unwrap();
            assert!(editors.any_dirty() && editors.only_held());
            assert!(editors.save_doc(id, false), "a tab that was never shown still saves");
            assert_eq!(editors.take_saved_files(), std::slice::from_ref(path));
            editors.hold(path);
            assert!(editors.any_dirty());
            editors.release(path);
            assert!(!editors.any_dirty());
        }
        let id = editors.find_doc(&text).unwrap();
        assert!(editors.save_doc(id, false));
        editors.hold(&text);
        editors.docs.get_mut(&id).unwrap().buf.replace(&mut vec![Sel::caret(0)], vec![(0, 0, "x".into())]);
        editors.release(&text);
        assert!(editors.any_dirty(), "text typed during the upload stays unsaved");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_as_does_not_start_in_the_hidden_cache() {
        let (root, local, mut editors) = (Path::new("C:/work"), PathBuf::from("C:/cache/a.txt"), Editors::new());
        assert_eq!(super::super::saving::save_dir(Some(&local), &editors.remote, Some(root)), Some(Path::new("C:/cache")));
        editors.remote.insert(local.clone(), "box:/a.txt".into());
        assert_eq!(super::super::saving::save_dir(Some(&local), &editors.remote, Some(root)), Some(root));
        assert_eq!(super::super::saving::save_dir(None, &editors.remote, Some(root)), None);
    }

    #[test]
    fn a_hex_save_is_reported_like_a_text_save_and_waits_for_its_upload() {
        let dir = dir("hex-save");
        let path = dir.join("a.txt");
        std::fs::write(&path, "abc").unwrap();
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        let id = editors.find_doc(&path).unwrap();
        assert!(editors.hex_active());
        for (digit, text) in [('5', "Qbc"), ('6', "Vbc")] {
            for _ in 0..500 {
                frame(&ctx, &mut editors);
                let Content::Hex(hex) = &editors.docs[&id].content else { panic!() };
                if !hex.bytes.is_empty() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let Content::Hex(hex) = &mut editors.docs.get_mut(&id).unwrap().content else { panic!() };
            assert!(hex.put(digit));
            assert!(editors.save_doc(id, false));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
            assert_eq!(editors.take_saved_files(), std::slice::from_ref(&path), "an upload starts from the list of saved files");
            editors.hold(&path);
            assert!(editors.any_dirty() && editors.hex_dirty(), "the tab stays unsaved until the upload ends");
            editors.release(&path);
            assert!(!editors.any_dirty());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn files_load_in_the_background_and_keep_a_pending_jump() {
        let dir = dir("pending");
        let path = dir.join("a.txt");
        std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
        let (ctx, settings) = (egui::Context::default(), Settings::default());
        let mut editors = Editors::new();
        editors.open(&path);
        assert!(matches!(content(&editors), Content::Loading { .. }));
        frame(&ctx, &mut editors);
        editors.exec(&Command::GoTo(3, 2), &settings, &ctx);
        editors.finish_loads();
        assert_eq!(editors.groups[0].tabs[0].sels[0].head, 9);
        assert_eq!(editors.docs.values().next().unwrap().buf.rope.to_string(), "one\ntwo\nthree\n");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_file_closes_its_tab_with_an_error() {
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        editors.open(&std::env::temp_dir().join("halo-missing-file.txt"));
        for _ in 0..200 {
            frame(&ctx, &mut editors);
            if editors.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(editors.is_empty() && editors.docs.is_empty() && editors.banner.is_none());
    }

    #[test]
    fn large_files_turn_the_heavy_features_off_until_enabled() {
        let dir = dir("large");
        let path = dir.join("big.rs");
        std::fs::write(&path, "fn main() {}\n".repeat(50)).unwrap();
        let (ctx, mut editors) = (egui::Context::default(), Editors::new());
        editors.large_bytes = 100;
        editors.open(&path);
        editors.finish_loads();
        let doc = editors.docs.values_mut().next().unwrap();
        assert!(doc.buf.large && !doc.buf.read_only && doc.hl.language == "Plain Text");
        frame(&ctx, &mut editors);
        assert!(editors.docs.values().next().unwrap().lang.synced == 0);
        editors.docs.values_mut().next().unwrap().buf.large = false;
        let small = dir.join("small.rs");
        std::fs::write(&small, "fn a() {}\n").unwrap();
        editors.open(&small);
        editors.finish_loads();
        let id = editors.find_doc(&small).unwrap();
        assert!(!editors.docs[&id].buf.large && editors.docs[&id].hl.language != "Plain Text");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn images_open_as_image_tabs_and_zoom() {
        let dir = dir("image");
        let path = dir.join("a.png");
        image::RgbaImage::from_pixel(20, 10, image::Rgba([1, 2, 3, 255])).save(&path).unwrap();
        let (ctx, mut editors) = (egui::Context::default(), Editors::new());
        editors.open(&path);
        for _ in 0..400 {
            frame(&ctx, &mut editors);
            if editors.image_status().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(editors.image_status().unwrap().starts_with("20 x 10"));
        assert!(editors.image_zoom(Some(2.0)));
        frame(&ctx, &mut editors);
        assert!(editors.image_status().unwrap().ends_with("200%"), "{:?}", editors.image_status());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn restored_tabs_load_when_first_shown_or_edited() {
        let dir = dir("deferred");
        let paths: Vec<PathBuf> = ["a.txt", "b.txt", "c.txt"].iter().map(|n| dir.join(n)).collect();
        for path in &paths {
            std::fs::write(path, "alpha beta\n").unwrap();
        }
        let ctx = egui::Context::default();
        let mut editors = Editors::new();
        paths.iter().for_each(|p| editors.open_restored(p));
        let deferred = |editors: &Editors, p: &Path| matches!(editors.docs[&editors.find_doc(p).unwrap()].content, Content::Deferred);
        assert!(paths.iter().all(|p| deferred(&editors, p)));
        frame(&ctx, &mut editors);
        editors.finish_loads();
        assert!(!deferred(&editors, &paths[2]) && deferred(&editors, &paths[0]) && deferred(&editors, &paths[1]));
        let beta = crate::editor::Pattern::new("beta", false, false, false).unwrap();
        assert_eq!(editors.replace_in(&paths[0], |buf| buf.find_all(&beta, None).into_iter().map(|(a, b)| (a, b, "gamma".to_owned())).collect()), Ok(1));
        assert_eq!(std::fs::read_to_string(&paths[0]).unwrap(), "alpha gamma\n");
        editors.show_tab(0, 1);
        frame(&ctx, &mut editors);
        editors.finish_loads();
        assert_eq!(editors.docs[&editors.find_doc(&paths[1]).unwrap()].buf.rope.to_string(), "alpha beta\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
