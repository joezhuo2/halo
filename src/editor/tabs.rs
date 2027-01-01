use super::*;

pub(super) enum TabAction {
    Activate(usize),
    Close(usize),
    Keep(usize),
    CloseOthers(usize),
    CloseAll,
    CloseRight(usize),
    CloseSaved,
    CopyPath(usize),
    CopyRelative(usize),
    Reveal(usize),
    Pin(usize),
    ReopenText(usize),
}

#[derive(Clone, Copy)]
pub(super) enum DropAt {
    Tab(usize, usize),
    Split(usize, layout::Dir),
}

pub(super) struct TabFace {
    name: std::sync::Arc<egui::Galley>,
    dirty: bool,
    pinned: bool,
    icon: &'static str,
    tint: Option<Color32>,
    close: u8,
    severity: Option<u8>,
}

impl TabFace {
    pub(super) fn width(&self) -> f32 {
        self.name.size().x + 66.0 + if self.severity.is_some() { 12.0 } else { 0.0 }
    }

    pub(super) fn close_rect(r: Rect) -> Rect {
        Rect::from_center_size(pos2(r.right() - 18.0, r.center().y), vec2(20.0, 20.0))
    }

    fn close_at(&self, r: Rect) -> Option<Rect> {
        match self.close {
            1 => Some(Rect::from_center_size(pos2(r.left() + 18.0, r.center().y), vec2(20.0, 20.0))),
            2 if !self.pinned => None,
            _ => Some(Self::close_rect(r)),
        }
    }

    pub(super) fn paint(&self, p: &egui::Painter, r: Rect, theme: &Theme, active: f32, hover: f32, close_hover: Option<f32>) {
        let shift = if self.close == 1 { 22.0 } else { 0.0 };
        if [icons::TERMINAL_WINDOW, icons::EYE].contains(&self.icon) || !crate::icon_theme::paint(p, pos2(r.left() + 21.0 + shift, r.center().y), 14.0, self.name.text(), crate::icon_theme::Kind::File, 1.0) {
            p.text(pos2(r.left() + 14.0 + shift, r.center().y), Align2::LEFT_CENTER, self.icon, FontId::proportional(ui::LARGE),
                self.tint.unwrap_or(ui::mix(theme.text_dim, theme.accent, active * 0.8)));
        }
        let text_pos = pos2(r.left() + 34.0 + shift, r.center().y - self.name.size().y / 2.0);
        let color = self.severity.map_or(ui::mix(theme.text_dim, theme.text, active.max(hover)), |s| intel::severity_color(theme, s));
        p.galley(text_pos, self.name.clone(), color);
        if let Some(severity) = self.severity {
            p.circle_filled(pos2(text_pos.x + self.name.size().x + 8.0, r.center().y), 3.0, intel::severity_color(theme, severity));
        }
        let close = self.close_at(r).unwrap_or_else(|| Self::close_rect(r));
        if self.close == 2 && !self.pinned {
            if self.dirty {
                p.circle_filled(close.center(), 4.0, ui::mix(theme.text_dim, theme.text, active));
            }
        } else if self.dirty && close_hover.is_none() {
            p.circle_filled(close.center(), 4.0, ui::mix(theme.text_dim, theme.text, active));
        } else if self.pinned || hover.max(active) > 0.0 {
            let ch = close_hover.unwrap_or_default();
            p.rect_filled(close, CornerRadius::same(4), ui::mix(Color32::TRANSPARENT, theme.hover, ch));
            let shown = if self.pinned { 1.0 } else { hover.max(active) };
            let icon = if self.pinned { icons::PUSH_PIN } else { icons::X };
            p.text(close.center(), Align2::CENTER_CENTER, icon, FontId::proportional(ui::NOTE),
                ui::with_alpha(ui::mix(theme.text_dim, theme.text, ch), shown));
        }
    }
}

pub(super) struct TabDrag {
    pub(super) group: usize,
    pub(super) doc: u64,
    pub(super) grab: egui::Vec2,
    pub(super) face: TabFace,
}

pub(super) fn tab_slot(at: usize, pinned: bool, pinned_count: usize, len: usize) -> usize {
    if pinned { at.min(pinned_count) } else { at.clamp(pinned_count, len) }
}

pub(super) fn tab_layout(tabs: &[(f32, bool)], hidden: Option<usize>, incoming: Option<(f32, bool, f32)>) -> (Option<usize>, Vec<f32>, f32) {
    let mut lefts = Vec::with_capacity(tabs.len());
    let (mut width, mut original_x) = (0.0, 0.0);
    let (mut at, mut pins) = (0, 0);
    for (i, &(w, pinned)) in tabs.iter().enumerate() {
        lefts.push(width);
        if Some(i) != hidden {
            width += w;
            pins += usize::from(pinned);
            if incoming.is_some_and(|(_, _, x)| x > original_x + w * 0.5) {
                at += 1;
            }
        }
        original_x += w;
    }
    let gap = incoming.map(|(w, pinned, _)| {
        let slot = tab_slot(at, pinned, pins, tabs.len() - usize::from(hidden.is_some()));
        for (_, left) in lefts.iter_mut().enumerate().filter(|(i, _)| Some(*i) != hidden).skip(slot) {
            *left += w;
        }
        width += w;
        slot
    });
    (gap, lefts, width)
}

pub(super) fn tab_rows(tabs: &[(f32, bool)], lefts: &[f32], hidden: Option<usize>, wrap: f32) -> (Vec<(f32, usize)>, Vec<f32>) {
    let mut starts = vec![0.0];
    let spots = tabs.iter().zip(lefts).enumerate().map(|(i, (&(w, _), &left))| {
        let mut x = left - starts[starts.len() - 1];
        if Some(i) != hidden && x > 0.0 && x + w > wrap {
            starts.push(left);
            x = 0.0;
        }
        (x, starts.len() - 1)
    }).collect();
    (spots, starts)
}

impl Editors {
    pub(super) fn close_tab(&mut self, g: usize, t: usize) {
        let Some(group) = self.groups.get_mut(g) else { return };
        if t >= group.tabs.len() {
            return;
        }
        let doc = group.tabs.remove(t).doc;
        if group.active >= t && group.active > 0 {
            group.active -= 1;
        }
        if self.references(doc) == 0
            && let Some(terminal) = self.terminals.get(&doc)
        {
            terminal.kill();
        }
        self.drop_doc(doc);
        self.want_focus = true;
    }

    pub(super) fn close_unchanged(&mut self, g: usize, dirty: fn(&Doc) -> bool, keep: impl Fn(usize, &Tab) -> bool) {
        for t in (0..self.groups[g].tabs.len()).rev() {
            let tab = &self.groups[g].tabs[t];
            let doc = tab.doc;
            if !keep(t, tab) && (!self.docs.get(&doc).is_some_and(dirty) || self.references(doc) > 1) {
                self.close_tab(g, t);
            }
        }
    }

    pub(super) fn place_tab(&mut self, (sg, st): (usize, usize), tg: usize, at: usize) {
        let tab = self.groups[sg].tabs.remove(st);
        let source = &mut self.groups[sg];
        if source.active >= st && source.active > 0 {
            source.active -= 1;
        }
        let group = &mut self.groups[tg];
        group.tabs.retain(|t| t.doc != tab.doc || t.diff.is_some() != tab.diff.is_some() || t.md.is_some() != tab.md.is_some());
        let pinned = group.tabs.iter().filter(|t| t.pinned).count();
        let at = tab_slot(at, tab.pinned, pinned, group.tabs.len());
        group.tabs.insert(at, tab);
        group.active = at;
        group.used = true;
        self.active = tg;
        self.want_focus = true;
    }

    pub(super) fn drop_tab(&mut self, (sg, st): (usize, usize), at: DropAt) {
        if self.groups.get(sg).is_none_or(|group| st >= group.tabs.len()) {
            return;
        }
        match at {
            DropAt::Tab(g, index) => self.place_tab((sg, st), g, index),
            DropAt::Split(g, dir) => {
                let at = self.split_group(g, dir);
                self.place_tab((sg, st), at, 0);
            }
        }
    }

    pub(super) fn request_close(&mut self, g: usize, t: usize) {
        let Some(doc) = self.groups.get(g).and_then(|group| group.tabs.get(t)).map(|tab| tab.doc) else { return };
        let dirty = self.docs.get(&doc).is_some_and(Doc::dirty);
        if dirty && self.references(doc) == 1 {
            self.closing = Some((g, t));
        } else {
            self.close_tab(g, t);
        }
    }

    pub(super) fn close_right(&mut self, g: usize, t: usize) {
        for i in (t + 1..self.groups[g].tabs.len()).rev() {
            let tab = &self.groups[g].tabs[i];
            if !tab.pinned && (!self.docs.get(&tab.doc).is_some_and(Doc::dirty) || self.references(tab.doc) > 1) {
                self.close_tab(g, i);
            }
        }
        if self.closing.is_none() {
            self.closing = (t + 1..self.groups[g].tabs.len()).find(|i| !self.groups[g].tabs[*i].pinned).map(|i| (g, i));
        }
    }

    pub(super) fn close_saved(&mut self, g: usize) {
        for i in (0..self.groups[g].tabs.len()).rev() {
            let tab = &self.groups[g].tabs[i];
            if !tab.pinned && !self.docs.get(&tab.doc).is_some_and(Doc::dirty) {
                self.close_tab(g, i);
            }
        }
    }

    pub(super) fn copy_path(&self, g: usize, t: usize, relative: bool, ctx: &egui::Context) {
        let Some(path) = self.docs.get(&self.groups[g].tabs[t].doc).and_then(|doc| doc.buf.path.as_ref()) else { return };
        let workspace = crate::workspace::current();
        let inside = workspace.owner_path(path).and_then(|root| path.strip_prefix(&root).ok().map(|p| p.to_string_lossy().replace('\\', "/")));
        ctx.copy_text(inside.filter(|_| relative).unwrap_or_else(|| path.to_string_lossy().into_owned()));
    }

    pub(super) fn tab_strip(&mut self, ui: &mut Ui, g: usize, strip: Rect, theme: &Theme, pending: &mut Vec<Command>) -> Rect {
        let severities = self.severities();
        let group = &self.groups[g];
        let active = group.active;
        let active_group = g == self.active;
        let mut action = None;
        let last = self.grid.corner == Some(g);
        let floating = self.win_of(g) != 0;
        let locked = group.locked;
        let md = group.tabs.get(active).is_some_and(|t| t.md.is_none() && self.docs.get(&t.doc).is_some_and(|d| d.buf.path.as_deref().is_some_and(markdown::is_markdown)));
        let tools: Vec<Command> = crate::menus::resolve("editor.toolbar", &self.config.menus).into_iter().filter_map(|e| match e {
            crate::menus::Entry::Cmd(Command::MarkdownPreview) if !md => None,
            crate::menus::Entry::Cmd(Command::ToggleAi) if !last => None,
            crate::menus::Entry::Cmd(cmd) => Some(cmd),
            _ => None,
        }).collect();
        let right = strip.right() - 8.0 - 26.0 * tools.len() as f32 - if locked { 26.0 } else { 0.0 };
        let faces: Vec<_> = group.tabs.iter().map(|tab| {
            let terminal = self.terminals.get(&tab.doc);
            let (title, dirty) = match (terminal, self.docs.get(&tab.doc)) {
                (Some(terminal), _) => (terminal.title(), false),
                (_, Some(doc)) => {
                    let title = match (&tab.diff, &tab.merge) {
                        (Some(d), _) => d.title.clone(),
                        (_, Some(m)) => m.title.clone(),
                        _ if tab.md.is_some() => format!("Preview {}", doc.buf.title),
                        _ => doc.buf.path.as_ref().and_then(|p| self.remote.get(p)).cloned().unwrap_or_else(|| doc.buf.title.clone()),
                    };
                    (title, doc.dirty() && tab.md.is_none())
                }
                _ => (String::new(), false),
            };
            let mut name = LayoutJob::simple_singleline(title, FontId::proportional(ui::BODY), Color32::PLACEHOLDER);
            name.sections[0].format.italics = tab.preview && !dirty;
            let (icon, tint) = match terminal {
                Some(terminal) => (icons::TERMINAL_WINDOW, Some(terminal.tint(theme)).filter(|c| *c != theme.text_dim)),
                None => {
                    let (icon, color) = crate::explorer::file_icon(self.docs.get(&tab.doc).map_or("", |d| d.buf.title.as_str()), theme);
                    (if tab.md.is_some() { icons::EYE } else { icon }, Some(color).filter(|c| *c != theme.text_dim))
                }
            };
            let close = match self.config.tab_close_button.as_str() {
                "left" => 1,
                "off" => 2,
                _ => 0,
            };
            let severity = self.docs.get(&tab.doc).and_then(|d| d.buf.path.as_deref()).and_then(|p| lsp::worst(&severities, p));
            TabFace { name: ui.painter().layout_job(name), dirty, pinned: tab.pinned, icon, tint, close, severity }
        }).collect();
        let widths: Vec<_> = faces.iter().map(|f| (f.width(), f.pinned)).collect();
        let wrap = if self.config.wrap_tabs { right - strip.left() } else { f32::INFINITY };
        let rows = tab_rows(&widths, &tab_layout(&widths, None, None).1, None, wrap).1.len();
        let area = Rect::from_min_size(strip.min, vec2(strip.width(), rows as f32 * TAB_H));
        ui::bar_bg(ui.painter(), theme, area);
        let tabs_rect = Rect::from_min_max(area.min, pos2(right, area.bottom()));
        let maximize = ui.interact(tabs_rect, Id::new(("editor_strip", g)), Sense::click()).double_clicked();
        ui.scope_builder(UiBuilder::new().max_rect(tabs_rect), |ui| {
            let tabs = |ui: &mut Ui| {
                let pos = ui.ctx().pointer_latest_pos().filter(|p| area.contains(*p));
                let hidden = self.drag.as_ref().filter(|d| g == d.group || pos.is_some())
                    .and_then(|d| group.tabs.iter().position(|t| t.doc == d.doc));
                let (_, starts) = tab_rows(&widths, &tab_layout(&widths, hidden, None).1, hidden, wrap);
                let incoming = self.drag.as_ref().zip(pos).map(|(d, p)| {
                    let row = (((p.y - area.top()) / TAB_H).max(0.0) as usize).min(starts.len() - 1);
                    let end = starts.get(row + 1).copied().unwrap_or(f32::INFINITY);
                    let x = if p.x < tabs_rect.right() { (starts[row] + p.x - ui.cursor().left()).min(end) } else { end };
                    (d.face.width(), d.face.pinned, x)
                });
                let (gap, lefts, width) = tab_layout(&widths, hidden, incoming);
                let (spots, _) = tab_rows(&widths, &lefts, hidden, wrap);
                if let Some(slot) = gap {
                    self.drop = Some(DropAt::Tab(g, slot));
                }
                let height = spots.iter().map(|s| s.1 + 1).max().unwrap_or(1) as f32 * TAB_H;
                let (_, row) = ui.allocate_space(vec2(width.min(wrap), height));
                for (t, (face, (left, line))) in faces.into_iter().zip(spots).enumerate() {
                    if Some(t) == hidden {
                        continue;
                    }
                    let tab = &group.tabs[t];
                    let id = Id::new(("editor_tab", g, tab.doc));
                    // a diff, merge or preview tab shares its file's document, so it needs its own id
                    let id = match (&tab.diff, &tab.merge, &tab.md) {
                        (Some(diff), ..) => id.with(&diff.title),
                        (_, Some(_), _) => id.with("merge"),
                        (.., Some(_)) => id.with("markdown"),
                        _ => id,
                    };
                    let duration = if self.drag.is_some() && !crate::a11y::reduced() { ui::ANIM } else { 0.0 };
                    let x = ui.ctx().animate_value_with_time(id.with("left"), left, duration);
                    let r = Rect::from_min_size(row.min + vec2(x, line as f32 * TAB_H), vec2(face.width(), TAB_H));
                    let resp = ui.interact(r, id, Sense::click_and_drag());
                    let problems = match face.severity {
                        Some(1) => ", contains errors",
                        Some(_) => ", contains warnings",
                        None => "",
                    };
                    ui::item(ui, &resp, ui::Role::Tab, &format!("{}{}{problems}", face.name.text(), if face.dirty { ", modified" } else { "" }), t == active);
                    if resp.drag_started_by(PointerButton::Primary)
                        && let Some(press) = ui.input(|i| i.pointer.press_origin())
                    {
                        self.drag = Some(TabDrag { group: g, doc: tab.doc, grab: press - r.min, face });
                        ui.ctx().request_discard("tab drag started");
                        continue;
                    }
                    let pinned = face.pinned;
                    let a = ui::anim(ui, id.with("active"), t == active);
                    let h = ui::anim(ui, id.with("hover"), resp.hovered());
                    let over_close = resp.hovered() && face.close_at(r).is_some_and(|c| ui.rect_contains_pointer(c));
                    let ch = ui::anim(ui, id.with("close"), over_close);
                    let p = ui.painter();
                    p.rect_filled(r, CornerRadius::ZERO, ui::mix(ui::mix(theme.panel, theme.hover, h * 0.5), theme.bg, a));
                    p.vline(r.right() - 0.5, r.y_range(), Stroke::new(1.0, theme.border));
                    ui::focus_ring(ui, theme, r, id);
                    if a > 0.0 {
                        let line = Rect::from_min_max(r.min, pos2(r.right() - 1.0, r.top() + 2.0));
                        let color = if active_group { theme.accent } else { theme.text_dim };
                        p.rect_filled(line, CornerRadius::ZERO, ui::with_alpha(color, a));
                    }
                    match self.renaming.as_mut().filter(|rename| rename.0 == tab.doc) {
                        Some((_, text, focus)) => {
                            let field = ui.put(r.shrink2(vec2(6.0, 5.0)), TextEdit::singleline(text).margin(ui::FIELD));
                            if std::mem::take(focus) {
                                field.request_focus();
                            }
                            if field.lost_focus() {
                                if let Some(terminal) = self.terminals.get_mut(&tab.doc).filter(|_| !ui.input(|i| i.key_pressed(Key::Escape))) {
                                    terminal.label = Some(text.trim().to_owned()).filter(|t| !t.is_empty());
                                }
                                self.renaming = None;
                                self.want_focus = true;
                            }
                        }
                        None => face.paint(p, r, theme, a, h, over_close.then_some(ch)),
                    }
                    if resp.clicked() {
                        action = Some(match (over_close, pinned) {
                            (true, true) => TabAction::Pin(t),
                            (true, false) => TabAction::Close(t),
                            _ => TabAction::Activate(t),
                        });
                    }
                    if resp.double_clicked() && !over_close {
                        action = Some(TabAction::Keep(t));
                    }
                    if resp.middle_clicked() && !pinned {
                        action = Some(TabAction::Close(t));
                    }
                    let svg = self.docs.get(&tab.doc).is_some_and(|d| {
                        matches!(d.content, Content::Image(_)) && d.buf.path.as_deref().and_then(Path::extension).is_some_and(|e| e.eq_ignore_ascii_case("svg"))
                    });
                    let swap = self.docs.get(&tab.doc).and_then(|d| notebook_view::swap_label(d, svg));
                    let workspace = crate::workspace::current();
                    let shown = |p: &PathBuf| workspace.relative(p).filter(|_| workspace.folders.len() > 1).unwrap_or_else(|| p.to_string_lossy().into_owned());
                    let tip = match (self.terminals.get(&tab.doc), self.docs.get(&tab.doc)) {
                        (Some(terminal), _) => terminal.cwd().map_or_else(|| terminal.title(), |dir| dir.display().to_string()),
                        (_, Some(doc)) => doc.buf.path.as_ref().map(|p| self.remote.get(p).cloned().unwrap_or_else(|| shown(p))).unwrap_or_else(|| doc.buf.title.clone()),
                        _ => String::new(),
                    };
                    let (preview, has_path) = (tab.preview, self.docs.get(&tab.doc).is_some_and(|d| d.buf.path.is_some()));
                    resp.on_hover_text(tip).context_menu(|ui| {
                        ui.set_min_width(160.0);
                        ui::menu_pad(ui);
                        let mut items = vec![
                            (if pinned { "Unpin" } else { "Pin" }, TabAction::Pin(t)),
                            ("Close", TabAction::Close(t)),
                            ("Close Others", TabAction::CloseOthers(t)),
                            ("Close to the Right", TabAction::CloseRight(t)),
                            ("Close Saved", TabAction::CloseSaved),
                            ("Close All", TabAction::CloseAll),
                        ];
                        if preview {
                            items.push(("Keep Open", TabAction::Keep(t)));
                        }
                        if has_path {
                            items.extend([("Copy Path", TabAction::CopyPath(t)), ("Copy Relative Path", TabAction::CopyRelative(t)), ("Reveal in Explorer", TabAction::Reveal(t))]);
                        }
                        for (label, choice) in items {
                            if ui::menu_item(ui, label).clicked() {
                                action = Some(choice);
                                ui.close();
                            }
                        }
                        if let Some(label) = swap
                            && ui::menu_item(ui, label).clicked()
                        {
                            action = Some(TabAction::ReopenText(t));
                            ui.close();
                        }
                        if let Some(at) = self.docs.get(&tab.doc).and_then(|d| d.buf.path.clone()) {
                            ui.separator();
                            for cmd in [Command::CopyPermalink(Some(at.clone())), Command::CopyFileLink(Some(at.clone())), Command::OpenFileOnGitHub(Some(at))] {
                                if ui::menu_item(ui, cmd.label()).clicked() {
                                    pending.push(cmd);
                                    ui.close();
                                }
                            }
                        }
                        ui.separator();
                        let moves = [Command::MoveEditorToNewWindow, Command::CopyEditorToNewWindow, Command::MoveEditorToMainWindow];
                        for cmd in moves.into_iter().take(if floating { 3 } else { 2 }) {
                            if ui::menu_item(ui, cmd.label()).clicked() {
                                action = Some(TabAction::Activate(t));
                                pending.push(cmd);
                                ui.close();
                            }
                        }
                        if ui::menu_item(ui, if locked { "Unlock Group" } else { "Lock Group" }).clicked() {
                            action = Some(TabAction::Activate(t));
                            pending.push(Command::ToggleEditorGroupLock);
                            ui.close();
                        }
                        if self.docs.get(&tab.doc).is_some_and(|d| d.content.is_text()) && ui::menu_item(ui, "Add File to Chat").clicked() {
                            action = Some(TabAction::Activate(t));
                            pending.push(Command::AiAddFileToChat);
                            ui.close();
                        }
                        if let Some(terminal) = self.terminals.get_mut(&tab.doc) {
                            ui.separator();
                            if ui::menu_item(ui, "Rename...").clicked() {
                                self.renaming = Some((tab.doc, terminal.title(), true));
                            }
                            ui.menu_button("Change Color", |ui| {
                                for (color, name) in crate::terminal::color_names() {
                                    if ui::menu_item(ui, name).clicked() {
                                        terminal.color = color;
                                    }
                                }
                            });
                            if ui::menu_item(ui, "Move Terminal into Panel").clicked() {
                                action = Some(TabAction::Activate(t));
                                pending.push(Command::MoveTerminalToPanel);
                            }
                        }
                    });
                }
            };
            match wrap.is_finite() {
                true => tabs(ui),
                false => {
                    ScrollArea::horizontal().id_salt(("editor_tabs", g)).scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden).show(ui, tabs);
                }
            }
        });
        for (i, cmd) in tools.iter().enumerate() {
            let at = Rect::from_center_size(pos2(strip.right() - 17.0 - 26.0 * (tools.len() - 1 - i) as f32, strip.center().y), vec2(24.0, 24.0));
            let (icon, on, tip) = match cmd {
                Command::ToggleAi => (icons::ROBOT, self.ai_open, "Toggle AI Panel".to_owned()),
                Command::MarkdownPreview => (icons::EYE, false, "Open Markdown Preview".to_owned()),
                Command::SplitEditor => (icons::SQUARE_SPLIT_HORIZONTAL, false, "Split Editor Right, Alt+click to split down".to_owned()),
                Command::SplitEditorDown => (icons::SQUARE_SPLIT_VERTICAL, false, cmd.label().to_string()),
                Command::ToggleMinimap => (icons::MAP_TRIFOLD, false, cmd.label().to_string()),
                Command::CloseAllEditors | Command::CloseEditor => (icons::X, false, cmd.label().to_string()),
                Command::SaveAll | Command::Save => (icons::FLOPPY_DISK, false, cmd.label().to_string()),
                _ => (icons::LIGHTNING, false, cmd.label().to_string()),
            };
            let keys = command::shortcut_text(ui.ctx(), cmd).map(|k| format!(" ({k})")).unwrap_or_default();
            ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
                if ui::icon_button(ui, theme, icon, 24.0, on, &format!("{tip}{keys}")).clicked() {
                    self.active = g;
                    let split_down = *cmd == Command::SplitEditor && ui.input(|i| i.modifiers.alt);
                    pending.push(if split_down { Command::SplitEditorDown } else { cmd.clone() });
                }
            });
        }
        if locked {
            let lock = Rect::from_center_size(pos2(right + 17.0, strip.center().y), vec2(24.0, 24.0));
            ui.scope_builder(UiBuilder::new().max_rect(lock), |ui| {
                if ui::icon_button(ui, theme, icons::LOCK, 24.0, true, "Unlock Group").clicked() {
                    self.active = g;
                    pending.push(Command::ToggleEditorGroupLock);
                }
            });
        }
        if maximize {
            self.active = g;
            pending.push(Command::ToggleMaximizeGroup);
        }
        match action {
            Some(TabAction::Activate(t)) => {
                self.groups[g].active = t;
                self.active = g;
                self.want_focus = true;
            }
            Some(TabAction::Close(t)) => self.request_close(g, t),
            Some(TabAction::Keep(t)) => {
                self.groups[g].tabs[t].preview = false;
                self.groups[g].active = t;
                self.active = g;
                self.want_focus = true;
            }
            Some(TabAction::CloseOthers(keep)) => self.close_unchanged(g, Doc::dirty, |t, tab| t == keep || tab.pinned),
            Some(TabAction::CloseAll) => self.close_unchanged(g, Doc::dirty, |_, tab| tab.pinned),
            Some(TabAction::Pin(t)) => {
                let tab = &mut self.groups[g].tabs[t];
                tab.preview = false;
                tab.pinned ^= true;
                let at = if tab.pinned { usize::MAX } else { 0 };
                self.place_tab((g, t), g, at);
            }
            Some(TabAction::CloseRight(t)) => self.close_right(g, t),
            Some(TabAction::CloseSaved) => self.close_saved(g),
            Some(TabAction::ReopenText(t)) => self.reopen_text(self.groups[g].tabs[t].doc),
            Some(TabAction::CopyPath(t)) => self.copy_path(g, t, false, ui.ctx()),
            Some(TabAction::CopyRelative(t)) => self.copy_path(g, t, true, ui.ctx()),
            Some(TabAction::Reveal(t)) => {
                (self.groups[g].active, self.active) = (t, g);
                pending.push(Command::RevealActiveFile);
            }
            None => {}
        }
        area
    }
}
