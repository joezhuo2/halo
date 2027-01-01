use super::*;

impl Remote {
    fn row_ui(&mut self, ui: &mut Ui, theme: &Theme, row: &Row, settings: &Settings, cmds: &mut Vec<Command>) {
        let x0 = 12.0 + row.depth as f32 * 14.0;
        if matches!(row.kind, Kind::Note | Kind::Problem) {
            let color = if row.kind == Kind::Problem { theme.error } else { theme.text_dim };
            egui::Frame::new().inner_margin(egui::Margin { left: (x0 as i32 + 8).min(120) as i8, right: 8, top: 3, bottom: 3 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                ui.add(egui::Label::new(RichText::new(&row.label).size(ui::NOTE).color(color)).wrap());
                if row.kind == Kind::Problem {
                    ui.horizontal(|ui| {
                        if ui.button("Reconnect").clicked() {
                            cmds.push(Command::RemoteAt(Op::Connect, row.node.clone()));
                        }
                        if ui.button("Open Terminal").on_hover_text("Run ssh in a terminal to accept a host key or fix the setup").clicked() {
                            cmds.push(Command::RemoteAt(Op::Terminal, row.node.clone()));
                        }
                    });
                }
            });
            return;
        }
        let selected = self.selected.as_ref() == Some(&row.node);
        let (r, resp) = ui::row(ui, theme, 22.0, Sense::click(), selected);
        ui::tree_item(ui, &resp, &format!("{}, {}", row.label, if row.detail.is_empty() { row.problem.unwrap_or_default() } else { &row.detail }), selected, row.depth, row.open);
        let painter = ui.painter().with_clip_rect(r);
        let x = r.left() + x0;
        if let Some(open) = row.open {
            ui::caret(&painter, pos2(x, r.center().y), ui::anim(ui, resp.id.with("open"), open), theme.text_dim);
        }
        let (icon, tint) = match row.kind {
            Kind::Host => (if proto::is_container(&row.node.host) { icons::CUBE } else { icons::DESKTOP_TOWER }, if self.info(&row.node.host).is_some() { theme.accent } else { theme.text_dim }),
            Kind::Dir => (if row.open == Some(true) { icons::FOLDER_OPEN } else { icons::FOLDER }, theme.text_dim),
            _ => crate::explorer::file_icon(&row.label, theme),
        };
        painter.text(pos2(x + 14.0, r.center().y), Align2::LEFT_CENTER, icon, FontId::proportional(ui::BODY), tint);
        let color = if row.problem.is_some() { theme.text_dim } else { theme.text };
        let max = r.right() - 10.0;
        let end = ui::fit(ui, pos2(x + 32.0, r.center().y), Align2::LEFT_CENTER, &row.label, FontId::proportional(ui::BODY), color, max - x - 32.0).right();
        ui::fit(ui, pos2(end + 8.0, r.center().y), Align2::LEFT_CENTER, &row.detail, FontId::proportional(ui::NOTE), theme.text_dim, max - end - 8.0);
        let tip = match (row.kind, row.problem) {
            (_, Some(why)) => format!("{} {why}, so it cannot be opened here.", row.label),
            (Kind::Host, _) => format!("{} ({})", row.label, row.detail),
            _ => format!("{}:{}", row.node.host, row.node.path),
        };
        let resp = resp.on_hover_text(tip);
        if resp.clicked() {
            self.selected = Some(row.node.clone());
            resp.request_focus();
            self.click(row, cmds);
        }
        let ops = self.ops(row, settings);
        resp.context_menu(|ui| {
            ui::menu_pad(ui);
            for op in ops {
                if ui::menu_item(ui, op.short()).clicked() {
                    cmds.push(Command::RemoteAt(op, row.node.clone()));
                    ui.close();
                }
            }
        });
    }

    fn click(&mut self, row: &Row, cmds: &mut Vec<Command>) {
        let host = row.node.host.clone();
        match row.kind {
            Kind::Host if self.info(&host).is_some() => self.link_mut(&host).into_iter().for_each(|l| l.expanded ^= true),
            Kind::Host if self.link(&host).is_some_and(|l| l.state == State::Connecting) => {}
            Kind::Host => cmds.push(Command::RemoteAt(Op::Connect, row.node.clone())),
            Kind::Dir if row.open.is_some() => {
                let path = row.node.path.clone();
                let Some(link) = self.link_mut(&host) else { return };
                if !link.open.remove(&path) {
                    link.open.insert(path.clone());
                    if !link.dirs.contains_key(&path) {
                        self.list(&host, &path);
                    }
                }
            }
            Kind::File if row.problem.is_none() => cmds.push(Command::RemoteAt(Op::Open, row.node.clone())),
            _ => {}
        }
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, theme: &Theme, settings: &Settings, cmds: &mut Vec<Command>) {
        self.load_config();
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ui::section_header(ui, theme, "Remote");
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            for (icon, op) in [(icons::PLUS, Op::Connect), (icons::FOLDER_OPEN, Op::OpenFolder), (icons::ARROWS_CLOCKWISE, Op::Refresh)] {
                if ui::icon_button(ui, theme, icon, 22.0, false, op.short()).clicked() {
                    cmds.push(Command::Remote(op));
                }
            }
        });
        if !self.ready().is_empty() || self.search.is_some() {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let width = ui.available_width() - if self.search.is_some() { 28.0 } else { 0.0 };
                    let edit = ui.add(TextEdit::singleline(&mut self.query).hint_text("Search on host (Enter)").desired_width(width).margin(ui::FIELD));
                    if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        cmds.push(Command::Remote(Op::Search));
                    }
                    if self.search.is_some() && ui::icon_button(ui, theme, icons::STOP, 22.0, false, "Cancel Search").clicked() {
                        self.cancel_search();
                    }
                });
            });
        }
        let rows = self.rows(settings);
        if rows.is_empty() {
            crate::app::note(ui, theme, "No hosts yet. Connect to one with user@host, add Host entries to ~/.ssh/config, or attach to a running container with Remote: Attach to Running Container.");
        }
        ScrollArea::vertical().id_salt("remote").auto_shrink(false).show(ui, |ui| {
            for row in &rows {
                let place = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 22.0));
                if !matches!(row.kind, Kind::Note | Kind::Problem) && !ui.is_rect_visible(place) {
                    ui.add_space(place.height());
                    ui.skip_ahead_auto_ids(1);
                    continue;
                }
                self.row_ui(ui, theme, row, settings, cmds);
            }
            self.hits_ui(ui, theme, cmds);
        });
    }

    fn hits_ui(&mut self, ui: &mut Ui, theme: &Theme, cmds: &mut Vec<Command>) {
        if self.search.is_none() && self.hits.is_empty() && self.hits_note.is_none() {
            return;
        }
        let (host, dir) = self.hits_at.clone();
        ui.add_space(6.0);
        ui::section_header(ui, theme, if self.search.is_some() { "Searching..." } else { "Search results" });
        for (index, hit) in self.hits.iter().enumerate() {
            let (r, resp) = ui::row(ui, theme, 22.0, Sense::click(), false);
            ui::list_item(ui, &resp, &format!("{} line {}: {}", hit.path, hit.line, hit.text), false, (index, self.hits.len()));
            let shown = hit.path.strip_prefix(&dir).unwrap_or(&hit.path).trim_start_matches('/');
            let end = ui::fit(ui, pos2(r.left() + 14.0, r.center().y), Align2::LEFT_CENTER, &format!("{shown}:{}", hit.line), FontId::proportional(ui::NOTE), theme.accent, r.width() * 0.5).right();
            ui::fit(ui, pos2(end + 8.0, r.center().y), Align2::LEFT_CENTER, &hit.text, FontId::proportional(ui::NOTE), theme.text, r.right() - end - 16.0);
            if resp.on_hover_text(format!("{host}:{}", hit.path)).clicked() {
                cmds.push(Command::RemoteAt(Op::Open, Node { host: host.clone(), path: hit.path.clone(), dir: false, line: hit.line }));
            }
        }
        if let Some(note) = &self.hits_note {
            crate::app::note(ui, theme, note);
        }
    }

    pub(super) fn dialog_ui(&mut self, ctx: &egui::Context, theme: &Theme) -> Option<Answer> {
        let dialog = self.dialog.as_mut()?;
        let mut choice = None;
        let modal = ui::modal(ctx, "remote_dialog", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(380.0);
            match dialog {
                Dialog::Input { ask, title, text, local } => {
                    ui.heading(title.as_str());
                    if matches!(ask, Ask::Connect) {
                        ui.label("Halo runs your ssh client with your keys, agent and ~/.ssh/config. It never asks for or stores a password.");
                    }
                    ui.add_space(6.0);
                    let hint = match ask {
                        Ask::Connect => "user@host or user@host:port",
                        Ask::Forward(_) => "Remote port",
                        _ => "",
                    };
                    let edit = ui.add(TextEdit::singleline(text).hint_text(hint).margin(ui::FIELD).desired_width(f32::INFINITY));
                    if ui.memory(|m| m.focused().is_none()) {
                        edit.request_focus();
                    }
                    if matches!(ask, Ask::Forward(_)) {
                        ui.add_space(6.0);
                        ui.add(TextEdit::singleline(local).hint_text("Local port (same as remote when empty)").margin(ui::FIELD).desired_width(f32::INFINITY));
                    }
                    let valid = check(ask, text, local);
                    if let (Err(error), false) = (&valid, text.trim().is_empty()) {
                        ui.add_space(4.0);
                        ui.colored_label(theme.error, error);
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if keys.primary(ui, "OK", valid.is_ok()) {
                            choice = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(false);
                        }
                    });
                }
                Dialog::Confirm { title, text, button, .. } | Dialog::Share { title, text, button, .. } => {
                    ui.heading(title.as_str());
                    ui.add(egui::Label::new(text.as_str()).wrap());
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if keys.primary(ui, button.as_str(), true) {
                            choice = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(false);
                        }
                    });
                }
            }
        });
        let ok = choice.or(modal.should_close().then_some(false))?;
        let dialog = self.dialog.take()?;
        match (ok, dialog) {
            (false, dialog) => saves(&dialog).map(|local| Answer::Keep(local.to_path_buf())),
            (true, Dialog::Input { ask, text, local, .. }) => Some(Answer::Input(ask, text.trim().to_owned(), local.trim().to_owned())),
            (true, Dialog::Confirm { host, job, reconnect, .. }) => Some(Answer::Confirm(host, job, reconnect)),
            (true, Dialog::Share { port, client, .. }) => Some(Answer::Share(port, client)),
        }
    }
}

impl Halo {
    pub(crate) fn remote_view(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        self.remote.ui(ui, &theme, &self.settings, &mut self.cmds);
    }

    pub(crate) fn remote_ports(&mut self, ui: &mut Ui, rect: Rect) -> Rect {
        let rows = self.remote.forwards.len() + self.remote.tunnels.items.len();
        let height = (52.0 + 22.0 * rows as f32).min(rect.height());
        let top = Rect::from_min_size(rect.min, vec2(rect.width(), height));
        let theme = self.theme.clone();
        ui.scope_builder(UiBuilder::new().max_rect(top.shrink2(vec2(14.0, 0.0))), |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            ui.painter().text(pos2(head.left(), head.center().y), Align2::LEFT_CENTER, "SSH PORT FORWARDS", FontId::proportional(ui::SMALL), theme.text_dim);
            if ui::hover_button(ui, &theme, head, 0, icons::PLUS, "Forward a Port...") {
                self.cmds.push(Command::Remote(Op::Forward));
            }
            for f in &self.remote.forwards {
                let (r, resp) = ui::row(ui, &theme, 22.0, Sense::hover(), false);
                let label = format!("127.0.0.1:{}  {}  {}:{}", f.local, icons::ARROW_RIGHT, f.host, f.remote);
                ui::item(ui, &resp, ui::Role::ListItem, &format!("Local port {} forwards to port {} on {}", f.local, f.remote, f.host), false);
                ui::fit(ui, pos2(r.left(), r.center().y), Align2::LEFT_CENTER, &label, FontId::proportional(ui::BODY), theme.text, r.width() - 40.0);
                if ui::hover_button(ui, &theme, r, 0, icons::X, "Stop Forwarding") {
                    self.cmds.push(Command::RemoteAt(Op::StopForward, Node { host: f.host.clone(), line: f.id as usize, ..Default::default() }));
                }
            }
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            ui.painter().text(pos2(head.left(), head.center().y), Align2::LEFT_CENTER, "PUBLIC TUNNELS", FontId::proportional(ui::SMALL), theme.text_dim);
            if ui::hover_button(ui, &theme, head, 0, icons::PLUS, "Share a Port Publicly...") {
                self.cmds.push(Command::Remote(Op::Share));
            }
            for t in &self.remote.tunnels.items {
                let (r, resp) = ui::row(ui, &theme, 22.0, Sense::hover(), false);
                let (label, name) = match &t.url {
                    Some(url) => (format!("{url}  {}  localhost:{}", icons::ARROW_LEFT, t.port), format!("Port {} is public at {url}", t.port)),
                    None => (format!("Starting {} for port {}...", t.client.program(), t.port), format!("Starting a tunnel for port {}", t.port)),
                };
                ui::item(ui, &resp, ui::Role::ListItem, &name, false);
                let room = r.width() - if t.url.is_some() { 90.0 } else { 40.0 };
                ui::fit(ui, pos2(r.left(), r.center().y), Align2::LEFT_CENTER, &label, FontId::proportional(ui::BODY), theme.text, room);
                if ui::hover_button(ui, &theme, r, 0, icons::X, "Stop Sharing") {
                    self.cmds.push(Command::RemoteAt(Op::StopShare, Node { line: t.id as usize, ..Default::default() }));
                }
                if let Some(url) = &t.url {
                    if ui::hover_button(ui, &theme, r, 1, icons::ARROW_SQUARE_OUT, "Open in Browser") {
                        ui::open_url(url);
                    }
                    if ui::hover_button(ui, &theme, r, 2, icons::COPY, "Copy Address") {
                        ui.ctx().copy_text(url.clone());
                    }
                }
            }
        });
        Rect::from_min_max(pos2(rect.left(), rect.top() + height), rect.max)
    }
}
