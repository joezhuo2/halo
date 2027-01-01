use super::*;

fn bar(ui: &mut Ui, rect: Rect, color: Color32, layout: Layout, add: impl FnOnce(&mut Ui)) {
    ui.painter().rect_filled(rect, CornerRadius::ZERO, color);
    ui.scope_builder(UiBuilder::new().max_rect(rect.shrink2(vec2(10.0, 3.0))).layout(layout), add);
}

impl Editors {
    pub(super) fn bars(&mut self, ui: &mut Ui, theme: &Theme, (body, right): (Rect, f32), is_active: bool, (doc, tab): (&mut Doc, &mut Tab), pending: &mut Vec<Command>) {
        self.conflict_bar(ui, theme, (body, right), is_active, (doc, tab), pending);
        self.stale_bar(ui, theme, (body, right), is_active, (doc, tab));
        if is_active {
            self.banner_bar(ui, theme, body, right);
        }
    }

    fn conflict_bar(&mut self, ui: &mut Ui, theme: &Theme, (body, right): (Rect, f32), is_active: bool, (doc, tab): (&mut Doc, &mut Tab), pending: &mut Vec<Command>) {
        if doc.conflicts.0 != doc.buf.version {
            if !doc.buf.unchanged(doc.conflicts.0, Document::conflict_mark) {
                doc.conflicts.1 = doc.buf.conflicts();
            }
            doc.conflicts.0 = doc.buf.version;
        }
        if !doc.conflicts.1.is_empty() {
            let line = doc.buf.line_of(tab.sels.first().map_or(0, |s| s.head.min(doc.buf.len())));
            let index = doc.conflicts.1.iter().position(|c| c[3] >= line).unwrap_or(0);
            let bottom = body.bottom() - if is_active && self.banner.is_some() { 30.0 } else { 0.0 };
            let rect = Rect::from_min_max(pos2(body.left(), bottom - 30.0), pos2(right, bottom));
            let (mut take, mut next) = (None, false);
            bar(ui, rect, ui::mix(theme.raised, theme.accent, 0.15), Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new(format!("Conflict {} of {}", index + 1, doc.conflicts.1.len())).color(theme.text));
                for (label, choice) in [("Accept Current", Take::Current), ("Accept Incoming", Take::Incoming), ("Accept Both", Take::Both)] {
                    if ui.button(label).clicked() {
                        take = Some(choice);
                    }
                }
                next = ui.button("Next").clicked();
                if ui.button("Resolve in Merge Editor").clicked() {
                    pending.push(Command::MergeOpen);
                }
            });
            if let Some(take) = take {
                doc.buf.resolve(&mut tab.sels, doc.conflicts.1[index], take);
                tab.reveal = tab.sels.last().map(|s| s.head);
                self.want_focus = true;
            } else if next {
                let pos = doc.buf.line_start(doc.conflicts.1[(index + 1) % doc.conflicts.1.len()][0]);
                tab.sels = vec![Sel::caret(pos)];
                tab.reveal = Some(pos);
                self.want_focus = true;
            }
        }
    }

    fn stale_bar(&mut self, ui: &mut Ui, theme: &Theme, (body, right): (Rect, f32), is_active: bool, (doc, tab): (&mut Doc, &mut Tab)) {
        if doc.stale {
            let lower = usize::from(is_active && self.banner.is_some()) + usize::from(!doc.conflicts.1.is_empty());
            let bottom = body.bottom() - 30.0 * lower as f32;
            let rect = Rect::from_min_max(pos2(body.left(), bottom - 30.0), pos2(right, bottom));
            let mut choice = None;
            bar(ui, rect, ui::mix(theme.raised, theme.warning, 0.25), Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new("This file changed on disk.").color(theme.text));
                for (index, label) in ["Compare", "Use Disk Version", "Overwrite"].into_iter().enumerate() {
                    if ui.button(label).clicked() {
                        choice = Some(index);
                    }
                }
            });
            match (choice, doc.buf.path.clone()) {
                (Some(0), _) => self.disk_jobs.push((tab.doc, true)),
                (Some(1), Some(path)) => match doc.buf.load_again(&path) {
                    Ok(fresh) => {
                        doc.hl = Highlighter::new(Some(&path), &fresh.rope);
                        doc.max_cols = (0, 0);
                        doc.folds.clear();
                        doc.buf = fresh;
                        tab.sels = vec![Sel::caret(0)];
                        doc.stale = false;
                    }
                    Err(error) => self.banner = Some((error, None)),
                },
                (Some(2), Some(path)) => {
                    doc.buf.disk = buffer::disk_time(&path);
                    doc.stale = false;
                    self.disk_jobs.push((tab.doc, false));
                }
                _ => {}
            }
        }
    }

    fn banner_bar(&mut self, ui: &mut Ui, theme: &Theme, body: Rect, right: f32) {
        if let Some((message, since)) = self.banner.clone() {
            let left = since.map_or(f32::INFINITY, |since| 4.0 - since.elapsed().as_secs_f32());
            let t = ui::anim(ui, Id::new("editor_banner"), left > 0.0);
            if left.is_finite() && left > 0.0 {
                ui.ctx().request_repaint_after(Duration::from_secs_f32(left));
            } else if left <= 0.0 && t == 0.0 {
                self.banner = None;
            }
            let rect = Rect::from_min_max(pos2(body.left(), body.bottom() - 30.0), pos2(right, body.bottom()));
            bar(ui, rect, ui::with_alpha(ui::mix(theme.raised, theme.warning, 0.2), t), Layout::right_to_left(Align::Center), |ui| {
                ui.set_opacity(t);
                if ui::icon_button(ui, theme, icons::X, 22.0, false, "Dismiss").clicked() {
                    self.banner = None;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&message).color(theme.text)).truncate());
                });
            });
        }
    }
}
