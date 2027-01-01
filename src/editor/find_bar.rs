use super::*;

#[derive(Default)]
pub(super) struct Find {
    pub(super) open: bool,
    pub(super) replace: bool,
    pub(super) query: String,
    pub(super) with: String,
    pub(super) case: bool,
    pub(super) word: bool,
    pub(super) regex: bool,
    pub(super) preserve: bool,
    pub(super) scope: Option<(usize, usize)>,
    pub(super) error: Option<String>,
    pub(super) focus: bool,
    pub(super) matches: Vec<(usize, usize)>,
    pub(super) key: (u64, u64, String, [bool; 3], Option<(usize, usize)>),
    pub(super) history: Vec<String>,
    pub(super) at: Option<usize>,
}

impl Editors {
    pub(super) fn one_line_selection(&mut self) -> Option<String> {
        self.with_active(|buf, tab| {
            let s = tab.sels[0];
            (!s.is_empty() && buf.line_of(s.start()) == buf.line_of(s.end())).then(|| buf.text_of(s.start(), s.end()))
        })?
    }

    pub(super) fn open_find(&mut self, replace: bool) {
        if let Some(text) = self.one_line_selection() {
            self.find.query = text;
        }
        self.find.replace = replace || (self.find.open && self.find.replace);
        self.find.open = true;
        self.find.focus = true;
    }

    pub(super) fn refresh_matches(&mut self, doc_id: u64, buf: &Document, tab: &mut Tab) {
        let f = &mut self.find;
        let (key, flags) = (&f.key, [f.case, f.word, f.regex]);
        f.scope = f.scope.map(|(from, to)| (from.min(buf.len()), to.min(buf.len())));
        if key.0 == doc_id && key.1 == buf.version && key.2 == f.query && key.3 == flags && key.4 == f.scope {
            return;
        }
        let typed = key.2 != f.query || key.3 != flags;
        (f.matches, f.error) = match Pattern::new(&f.query, f.case, f.word, f.regex) {
            Ok(pattern) => (buf.find_all(&pattern, f.scope), None),
            Err(error) => (vec![], Some(error)),
        };
        f.key = (doc_id, buf.version, f.query.clone(), flags, f.scope);
        if typed && let Some(first) = tab.sels.first() {
            let from = first.start();
            if let Some(m) = f.matches.iter().find(|m| m.0 >= from).or(f.matches.first()) {
                tab.sels = vec![Sel::new(m.0, m.1)];
                tab.reveal = Some(m.0);
            }
        }
    }

    fn step_match(&mut self, tab: &mut Tab, forward: bool) {
        let matches = &self.find.matches;
        let Some(current) = tab.sels.first().copied() else { return };
        let on_match = matches.iter().any(|m| m.0 == current.start() && m.1 == current.end());
        let found = if forward {
            matches.iter().find(|m| if on_match { m.0 > current.start() } else { m.0 >= current.start() }).or(matches.first())
        } else {
            matches.iter().rev().find(|m| m.0 < current.start()).or(matches.last())
        };
        if let Some(m) = found {
            tab.sels = vec![Sel::new(m.0, m.1)];
            tab.reveal = Some(m.0);
        }
    }

    pub(super) fn find_ui(&mut self, ui: &mut Ui, area: Rect, t: f32, theme: &Theme, buf: &mut Document, tab: &mut Tab) {
        let rows = if self.find.replace { 2.0 } else { 1.0 };
        let size = vec2(500.0f32.min(area.width() - 30.0), 10.0 + rows * 31.0);
        let rect = Rect::from_min_size(pos2(area.right() - size.x - 22.0, area.top() - (1.0 - t) * size.y), size);
        let corners = CornerRadius { nw: 0, ne: 0, sw: 6, se: 6 };
        ui.painter().with_clip_rect(area).rect(rect, corners, theme.raised, Stroke::new(1.0, theme.border), StrokeKind::Inside);
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let shift = ui.input(|i| i.modifiers.shift);
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        let tab_key = ui.input(|i| i.key_pressed(Key::Tab));
        let (query_id, with_id, mut to_replace) = (Id::new("editor_find_query"), Id::new("editor_find_with"), false);
        let (mut step, mut close, mut replace_one, mut replace_all) = (0, false, false, false);
        let current = tab.sels.first().and_then(|s| self.find.matches.iter().position(|m| m.0 == s.start() && m.1 == s.end()));
        ui.scope_builder(UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 5.0))), |ui| {
            ui.set_clip_rect(area);
            ui.set_opacity(t);
            ui.spacing_mut().item_spacing = vec2(2.0, 4.0);
            ui.horizontal(|ui| {
                let caret = if self.find.replace { icons::CARET_DOWN } else { icons::CARET_RIGHT };
                if ui::icon_button(ui, theme, caret, 22.0, false, "Toggle Replace").clicked() {
                    self.find.replace ^= true;
                }
                ui::recall(ui, query_id, &self.find.history, &mut self.find.at, &mut self.find.query);
                let field = ui.add(TextEdit::singleline(&mut self.find.query).id(query_id).margin(ui::FIELD).desired_width(170.0).hint_text("Find"));
                if self.find.focus {
                    field.request_focus();
                    self.find.focus = false;
                }
                if field.has_focus() {
                    self.focused = true;
                }
                if field.lost_focus() {
                    if enter {
                        step = if shift { -1 } else { 1 };
                        field.request_focus();
                    } else if escape {
                        close = true;
                    } else if tab_key && !shift && self.find.replace {
                        to_replace = true;
                    }
                }
                ui.add_space(4.0);
                let (label, color) = ui::match_count(theme, self.find.query.is_empty(), self.find.error.is_some(), self.find.matches.len(), current);
                crate::a11y::watch("find", &label);
                ui.label(RichText::new(label).size(ui::NOTE).color(color)).on_hover_text(self.find.error.clone().unwrap_or_default());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui::icon_button(ui, theme, icons::X, 22.0, false, "Close (Escape)").clicked() {
                        close = true;
                    }
                    if ui::icon_button(ui, theme, icons::ARROW_DOWN, 22.0, false, "Next Match (Enter)").clicked() {
                        step = 1;
                    }
                    if ui::icon_button(ui, theme, icons::ARROW_UP, 22.0, false, "Previous Match (Shift+Enter)").clicked() {
                        step = -1;
                    }
                    if ui::icon_button(ui, theme, icons::SELECTION, 22.0, self.find.scope.is_some(), "Find in Selection").clicked() {
                        let selected = tab.sels.first().filter(|s| !s.is_empty()).map(|s| (s.start(), s.end()));
                        self.find.scope = if self.find.scope.is_some() { None } else { selected };
                    }
                    if ui::icon_button(ui, theme, icons::ASTERISK, 22.0, self.find.regex, "Use Regular Expression").clicked() {
                        self.find.regex ^= true;
                    }
                    if ui::icon_button(ui, theme, icons::TEXT_UNDERLINE, 22.0, self.find.word, "Match Whole Word").clicked() {
                        self.find.word ^= true;
                    }
                    if ui::icon_button(ui, theme, icons::TEXT_AA, 22.0, self.find.case, "Match Case").clicked() {
                        self.find.case ^= true;
                    }
                });
            });
            if self.find.replace {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    let field = ui.add(TextEdit::singleline(&mut self.find.with).id(with_id).margin(ui::FIELD).desired_width(170.0).hint_text("Replace"));
                    if field.has_focus() {
                        self.focused = true;
                    }
                    if field.lost_focus() && enter {
                        replace_one = true;
                        field.request_focus();
                    } else if field.lost_focus() && escape {
                        close = true;
                    }
                    ui.add_space(4.0);
                    if ui::icon_button(ui, theme, icons::SWAP, 22.0, false, "Replace (Enter)").clicked() {
                        replace_one = true;
                    }
                    if ui::icon_button(ui, theme, icons::ARROWS_CLOCKWISE, 22.0, false, "Replace All").clicked() {
                        replace_all = true;
                    }
                    if ui::icon_button(ui, theme, icons::TEXT_T, 22.0, self.find.preserve, "Preserve Case").clicked() {
                        self.find.preserve ^= true;
                    }
                });
            }
        });
        if to_replace {
            ui.memory_mut(|m| m.request_focus(with_id));
        }
        let f = &mut self.find;
        if (step != 0 || close || replace_one || replace_all) && !f.query.is_empty() {
            f.history.retain(|h| *h != f.query);
            f.history.push(f.query.clone());
            f.at = None;
        }
        let within = match (replace_all, replace_one, current) {
            (true, ..) if !f.matches.is_empty() => Some(f.scope),
            (false, true, Some(index)) => Some(Some(f.matches[index])),
            _ => None,
        };
        if let Some((within, pattern)) = within.zip(Pattern::new(&f.query, f.case, f.word, f.regex).ok()) {
            let before = buf.len();
            let edits = buf.replacements(&pattern, &f.with, f.preserve, within);
            match replace_all {
                true => buf.replace(&mut tab.sels, edits),
                false => buf.apply(&mut tab.sels, edits, Kind::Other, After::Carets),
            };
            tab.sels.truncate(1);
            f.scope = f.scope.map(|(from, to)| (from, (to + buf.len()).saturating_sub(before)));
            f.matches = buf.find_all(&pattern, f.scope);
            f.key.1 = buf.version;
            f.key.4 = f.scope;
        }
        if replace_one {
            self.step_match(tab, true);
        } else if step != 0 {
            self.step_match(tab, step > 0);
        }
        if close {
            self.find.open = false;
            self.find.scope = None;
            self.want_focus = true;
        }
    }
}
