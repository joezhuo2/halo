use super::image_view::size_label;
use super::model_file::{self, Model};
use crate::theme::Theme;
use crate::ui;
use eframe::egui::{Align, Align2, CornerRadius, FontId, Layout, Rect, ScrollArea, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

const BAR: f32 = 40.0;
const ROW: f32 = 24.0;
const PAD: f32 = 12.0;
const TENSORS: [&str; 4] = ["Name", "Shape", "Type", "Size"];
const METADATA: [&str; 2] = ["Key", "Value"];

pub struct ModelView {
    rx: Option<Receiver<Result<Model, String>>>,
    model: Model,
    error: Option<String>,
    page: usize,
    filter: String,
    sort: [Option<(usize, bool)>; 2],
    order: Option<Vec<usize>>,
    menu: usize,
}

fn count_label(count: u64) -> String {
    let short = |unit: f64, name: &str| format!("{:.1} {name}", count as f64 / unit);
    match count {
        0..=999_999 => count.to_string(),
        1_000_000..=999_999_999 => short(1e6, "million"),
        1_000_000_000..=999_999_999_999 => short(1e9, "billion"),
        _ => short(1e12, "trillion"),
    }
}

fn one_line(text: &str) -> String {
    text.chars().take(400).map(|c| if c.is_control() { ' ' } else { c }).collect()
}

impl ModelView {
    pub fn open(path: PathBuf) -> Self {
        Self::load(path, crate::notifications::touch)
    }

    fn load(path: PathBuf, wake: impl FnOnce() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(model_file::open(&path));
            wake();
        });
        Self { rx: Some(rx), model: Model::default(), error: None, page: 0, filter: String::new(), sort: [None; 2], order: None, menu: 0 }
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn cell(&self, row: usize, column: usize) -> String {
        if self.page == 1 {
            let (key, value) = &self.model.metadata[row];
            return if column == 0 { key.clone() } else { value.clone() };
        }
        let tensor = &self.model.tensors[row];
        match column {
            0 => tensor.name.clone(),
            1 => tensor.shape_text(),
            2 => tensor.kind.clone(),
            _ => tensor.bytes.map_or("unknown".into(), size_label),
        }
    }

    fn arrange(&self) -> Vec<usize> {
        let query = self.filter.trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&query);
        let mut order: Vec<usize> = match self.page {
            1 => (0..self.model.metadata.len()).filter(|i| query.is_empty() || has(&self.model.metadata[*i].0) || has(&self.model.metadata[*i].1)).collect(),
            _ => (0..self.model.tensors.len()).filter(|i| query.is_empty() || has(&self.model.tensors[*i].name) || has(&self.model.tensors[*i].kind)).collect(),
        };
        if let Some((column, down)) = self.sort[self.page] {
            let (tensors, metadata) = (&self.model.tensors, &self.model.metadata);
            order.sort_by(|&a, &b| {
                let found = match (self.page, column) {
                    (1, 0) => metadata[a].0.cmp(&metadata[b].0),
                    (1, _) => metadata[a].1.cmp(&metadata[b].1),
                    (_, 0) => tensors[a].name.cmp(&tensors[b].name),
                    (_, 1) => tensors[a].count().cmp(&tensors[b].count()).then_with(|| tensors[a].shape.cmp(&tensors[b].shape)),
                    (_, 2) => tensors[a].kind.cmp(&tensors[b].kind),
                    _ => tensors[a].bytes.cmp(&tensors[b].bytes),
                };
                if down { found.reverse() } else { found }
            });
        }
        order
    }

    fn summary(&self) -> String {
        let tensors = &self.model.tensors;
        let sum = |of: fn(&model_file::Tensor) -> u64| tensors.iter().fold(0u64, |n, t| n.saturating_add(of(t)));
        format!("{}   {} tensors   {} parameters   {}", self.model.format, tensors.len(), count_label(sum(model_file::Tensor::count)), size_label(sum(|t| t.bytes.unwrap_or(0))))
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect) {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme.bg);
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(Ok(model)) => (self.model, self.rx) = (model, None),
                Ok(Err(e)) => (self.error, self.rx) = (Some(e), None),
                Err(TryRecvError::Disconnected) => (self.error, self.rx) = (Some("The file could not be read.".into()), None),
                Err(TryRecvError::Empty) => return ui::spinner(ui, rect.center(), 10.0, theme.text_dim),
            }
        }
        if self.error.is_some() {
            return ui.ctx().request_repaint();
        }
        let bar = Rect::from_min_size(rect.min, vec2(rect.width(), BAR));
        ui.painter().rect_filled(bar, CornerRadius::ZERO, theme.panel);
        let page = self.page;
        ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(vec2(4.0, 0.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui::tabs(ui, theme, ui.id().with("model_pages"), &["Tensors", "Metadata"], &mut self.page);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                let width = (ui.available_width() - 8.0).clamp(40.0, 220.0);
                if ui.add(TextEdit::singleline(&mut self.filter).margin(ui::FIELD).hint_text("Filter").desired_width(width)).changed() {
                    self.order = None;
                }
                let room = Rect::from_min_max(pos2(ui.min_rect().left().min(ui.max_rect().right()), bar.top()), bar.max);
                let left = ui.max_rect().left() + PAD;
                ui::fit(ui, pos2(left, bar.center().y), Align2::LEFT_CENTER, &self.summary(), FontId::proportional(ui::NOTE), theme.text_dim, room.left() - PAD - left);
            });
        });
        if page != self.page {
            self.order = None;
        }
        let mut top = bar.bottom();
        if let Some(note) = &self.model.note {
            let line = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), ROW));
            ui::fit(ui, line.left_center() + vec2(PAD, 0.0), Align2::LEFT_CENTER, note, FontId::proportional(ui::NOTE), theme.warning, line.width() - 2.0 * PAD);
            top = line.bottom();
        }
        if self.order.is_none() {
            self.order = Some(self.arrange());
        }
        self.table(ui, theme, rect.with_min_y(top));
    }

    fn table(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect) {
        let order = self.order.take().unwrap_or_default();
        let labels: &[&str] = if self.page == 1 { &METADATA } else { &TENSORS };
        let shares: &[f32] = if self.page == 1 { &[0.4, 0.6] } else { &[0.52, 0.22, 0.12, 0.14] };
        let font = FontId::proportional(ui::BODY);
        let edges: Vec<f32> = shares.iter().scan(rect.left() + PAD, |x, share| Some(std::mem::replace(x, *x + share * (rect.width() - 2.0 * PAD)))).collect();
        let width = |c: usize| edges.get(c + 1).map_or(rect.right() - PAD, |next| next - PAD) - edges[c];
        let head = Rect::from_min_size(rect.min, vec2(rect.width(), ROW + 4.0));
        ui.painter().rect_filled(head, CornerRadius::ZERO, theme.panel);
        ui.painter().hline(head.x_range(), head.bottom() - 0.5, Stroke::new(1.0, theme.border));
        let mut clicked = None;
        for (c, label) in labels.iter().enumerate() {
            let r = Rect::from_min_size(pos2(edges[c] - PAD / 2.0, head.top()), vec2(width(c) + PAD, head.height()));
            let resp = ui.interact(r, ui.id().with(("model_head", self.page, c)), Sense::click());
            ui::row_bg(ui, theme, r, resp.id, resp.hovered(), false);
            ui::item(ui, &resp, ui::Role::Button, label, false);
            let arrow = match self.sort[self.page] {
                Some((s, down)) if s == c => if down { " ↓" } else { " ↑" },
                _ => "",
            };
            ui::fit(ui, pos2(edges[c], r.center().y), Align2::LEFT_CENTER, &format!("{label}{arrow}"), font.clone(), theme.text_dim, width(c));
            if resp.on_hover_text("Sort by this column").clicked() {
                clicked = Some(c);
            }
        }
        let body = rect.with_min_y(head.bottom());
        if order.is_empty() {
            let what = if self.page == 1 { "metadata" } else { "tensors" };
            let text = if self.filter.trim().is_empty() { format!("The file has no {what}.") } else { format!("No {what} match the filter.") };
            ui.painter().text(body.center(), Align2::CENTER_CENTER, text, font.clone(), theme.text_dim);
        }
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().id_salt(("model_view", self.page)).auto_shrink(false).show_rows(ui, ROW, order.len(), |ui, range| {
                for &row in &order[range] {
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                    ui::row_bg(ui, theme, r, resp.id, resp.hovered(), false);
                    if resp.secondary_clicked() {
                        self.menu = row;
                    }
                    for (c, x) in edges.iter().enumerate() {
                        let color = if c == 0 { theme.text } else { theme.text_dim };
                        ui::fit(ui, pos2(*x, r.center().y), Align2::LEFT_CENTER, &one_line(&self.cell(row, c)), font.clone(), color, width(c));
                    }
                    resp.context_menu(|ui| {
                        ui::menu_pad(ui);
                        let row = self.menu;
                        let cut = self.page == 1 && self.model.metadata[row].1.len() as u64 > model_file::KEEP;
                        let (first, second) = match self.page {
                            1 if cut => ("Copy Key", "Copy Shortened Value"),
                            1 => ("Copy Key", "Copy Value"),
                            _ => ("Copy Name", "Copy Shape"),
                        };
                        for (c, label) in [first, second].into_iter().enumerate() {
                            if ui::menu_item(ui, label).clicked() {
                                ui.ctx().copy_text(self.cell(row, c));
                                ui.close();
                            }
                        }
                    });
                }
            });
        });
        self.order = Some(order);
        if let Some(c) = clicked {
            let sort = &mut self.sort[self.page];
            *sort = match *sort {
                Some((s, false)) if s == c => Some((c, true)),
                Some((s, true)) if s == c => None,
                _ => Some((c, false)),
            };
            self.order = None;
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Pos2};

    fn view() -> ModelView {
        let path = std::env::temp_dir().join(format!("halo-model-{}-{:?}.gguf", std::process::id(), std::thread::current().id()));
        std::fs::write(&path, model_file::tests::sample()).unwrap();
        let mut view = ModelView::open(path.clone());
        view.model = view.rx.take().unwrap().recv().unwrap().unwrap();
        let _ = std::fs::remove_file(path);
        view
    }

    #[test]
    fn filters_and_sorts_tensors_and_metadata() {
        let mut view = view();
        assert_eq!(view.arrange(), [0, 1]);
        view.sort[0] = Some((3, false));
        assert_eq!(view.arrange(), [1, 0]);
        view.sort[0] = Some((1, true));
        assert_eq!(view.arrange(), [0, 1]);
        view.filter = " q4_0".into();
        assert_eq!(view.arrange(), [0]);
        (view.page, view.filter) = (1, "TOKENIZER".into());
        assert_eq!(view.arrange(), [2, 3]);
        assert_eq!(view.summary(), format!("GGUF v3   2 tensors   2056 parameters   {}", size_label(1184)));
        assert_eq!(count_label(7_240_000_000), "7.2 billion");
    }

    #[test]
    fn asks_for_a_repaint_once_the_file_is_read() {
        let (woken, wait) = channel();
        let view = ModelView::load("halo-no-such-model.gguf".into(), move || woken.send(()).unwrap());
        wait.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        assert!(view.rx.unwrap().try_recv().unwrap().is_err());
    }

    #[test]
    fn draws_every_state() {
        let ctx = egui::Context::default();
        let theme = Theme::dark();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(700.0, 400.0));
        let mut view = view();
        for (page, filter) in [(0, ""), (1, ""), (1, "nothing")] {
            (view.page, view.filter, view.order) = (page, filter.into(), None);
            let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| view.ui(ui, &theme, rect));
            out.textures_delta.clear();
            assert_eq!(view.order.as_ref().unwrap().len(), [2, 4, 0][page + usize::from(!filter.is_empty())]);
        }
    }
}
