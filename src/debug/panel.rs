use super::*;

pub(super) fn row(ui: &mut Ui, theme: &Theme, selected: bool) -> (Rect, Response) {
    let (r, resp) = ui::row(ui, theme, 22.0, Sense::click(), selected);
    (r, resp)
}

pub(super) fn pair(ui: &Ui, r: Rect, x: f32, theme: &Theme, name: &str, value: &str, value_color: Color32) {
    let font = FontId::proportional(ui::BODY);
    let max = r.right() - 12.0;
    let shown = ui::fit(ui, pos2(x, r.center().y), Align2::LEFT_CENTER, name, font.clone(), theme.text, max - x);
    if !value.is_empty() {
        let first = value.lines().next().unwrap_or_default();
        ui::fit(ui, pos2(shown.right() + 6.0, r.center().y), Align2::LEFT_CENTER, first, font, value_color, max - shown.right() - 6.0);
    }
}

fn more_row(ui: &mut Ui, theme: &Theme, x: f32, label: &str) -> Response {
    let (r, resp) = row(ui, theme, false);
    ui.painter().with_clip_rect(r).text(pos2(x, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(ui::BODY), theme.accent);
    ui::item(ui, &resp, ui::Role::Button, label, false);
    resp
}

pub fn hover_expression(line: &str, from: usize, to: usize) -> Option<String> {
    let line: Vec<char> = line.chars().collect();
    let name = |c: &char| c.is_alphanumeric() || matches!(c, '_' | '$');
    let mut at = from;
    loop {
        let before: String = line.get(at.saturating_sub(2)..at)?.iter().collect();
        let width = match before.as_str() {
            "->" | "::" | "?." => 2,
            ".." => 0,
            b if b.ends_with('.') => 1,
            _ => 0,
        };
        if width == 0 {
            return Some(line.get(at..to)?.iter().collect());
        }
        let mut owner = at - width;
        while owner > 0 && line[owner - 1] == ']' {
            let mut depth = 0;
            let open = line[..owner].iter().rposition(|c| {
                depth += match c { ']' => 1, '[' => -1, _ => 0 };
                depth == 0
            })?;
            let inside: String = line[open..owner].iter().collect();
            if inside.contains(['(', '=']) || inside.contains("++") || inside.contains("--") {
                return None;
            }
            owner = open;
        }
        at = owner - line[..owner].iter().rev().take_while(|c| name(c)).count();
        if at == owner {
            return None;
        }
    }
}

pub(super) fn inline_edit(ui: &mut Ui, text: &mut String, hint: &str) -> Option<bool> {
    let resp = ui.add(TextEdit::singleline(text).margin(crate::ui::FIELD).hint_text(hint).desired_width(f32::INFINITY));
    if resp.lost_focus() {
        return Some(!ui.input(|i| i.key_pressed(Key::Escape)));
    }
    if !resp.has_focus() {
        resp.request_focus();
    }
    None
}

enum TreeAction {
    Toggle(String),
    Edit(i64, String, String),
    Commit(i64, String, String),
    Cancel,
    Memory(String, String),
    Array(String),
    BreakOnChange(i64, String),
    More(i64, usize),
}

struct Tree<'a> {
    live: &'a Live,
    expanded: &'a HashSet<String>,
    editing: &'a mut Option<Editing>,
    settable: bool,
    action: &'a mut Option<TreeAction>,
    memory: bool,
}

impl Tree<'_> {
    fn show(&mut self, ui: &mut Ui, theme: &Theme, vars: &[Var], parent: i64, depth: usize, prefix: &str) {
        for var in vars {
            let path = format!("{prefix}/{}", var.name);
            let open = var.reference > 0 && self.expanded.contains(&path);
            if let Some(Editing::Value(reference, name, text)) = self.editing.as_mut()
                && *reference == parent
                && *name == var.name
            {
                ui.horizontal(|ui| {
                    ui.add_space(24.0 + depth as f32 * 12.0);
                    match inline_edit(ui, text, "New value") {
                        Some(true) => *self.action = Some(TreeAction::Commit(parent, var.name.clone(), text.clone())),
                        Some(false) => *self.action = Some(TreeAction::Cancel),
                        None => {}
                    }
                });
                continue;
            }
            let (r, resp) = row(ui, theme, false);
            let x = r.left() + 12.0 + depth as f32 * 12.0;
            ui::tree_item(ui, &resp, &format!("{} {}", var.name, var.value), false, depth, (var.reference > 0).then_some(open));
            if var.reference > 0 {
                ui::caret(ui.painter(), pos2(x + 4.0, r.center().y), ui::anim(ui, resp.id.with("open"), open), theme.text_dim);
            }
            let picking_data = parent != 0 && matches!(self.editing, Some(Editing::PickData(id)) if *id == self.live.id);
            let mut label = r;
            if picking_data { label.max.x -= 24.0; }
            if parent == 0 {
                pair(ui, label, x + 14.0, theme, &var.name, "", theme.text_dim);
            } else {
                pair(ui, label, x + 14.0, theme, &format!("{}:", var.name), &var.value, theme.text_dim);
            }
            let resp = match (parent, var.kind.is_empty()) {
                (0, _) => resp,
                (_, true) => resp.on_hover_text(&var.value),
                _ => resp.on_hover_text(format!("{}: {}", var.kind, var.value)),
            };
            if resp.clicked() && var.reference > 0 {
                *self.action = Some(TreeAction::Toggle(path.clone()));
            }
            if picking_data && ui::hover_button(ui, theme, r, 0, icons::PLUS, "Break on Value Change") {
                *self.action = Some(TreeAction::BreakOnChange(parent, var.name.clone()));
            }
            if parent != 0 {
                resp.context_menu(|ui| {
                    ui::menu_pad(ui);
                    if self.live.can("supportsDataBreakpoints") && ui::menu_item(ui, "Break on Value Change").clicked() {
                        *self.action = Some(TreeAction::BreakOnChange(parent, var.name.clone()));
                        ui.close();
                    }
                    if self.settable && ui::menu_item(ui, "Set Value").clicked() {
                        *self.action = Some(TreeAction::Edit(parent, var.name.clone(), var.value.clone()));
                        ui.close();
                    }
                    if ui::menu_item(ui, "Copy Value").clicked() {
                        ui.ctx().copy_text(var.value.clone());
                        ui.close();
                    }
                    let expression = var.expression.clone().or_else(|| (depth == 1).then(|| var.name.clone()));
                    if let Some(expression) = expression.filter(|_| var.reference > 0 || var.kind.trim_end().ends_with('*'))
                        && ui::menu_item(ui, "View as Table or Heatmap").clicked()
                    {
                        *self.action = Some(TreeAction::Array(expression));
                        ui.close();
                    }
                    if let Some(reference) = var.memory.as_ref().filter(|_| self.memory)
                        && ui::menu_item(ui, "View Binary Data").clicked()
                    {
                        *self.action = Some(TreeAction::Memory(reference.clone(), var.name.clone()));
                        ui.close();
                    }
                });
            }
            match self.live.children.get(&var.reference).filter(|_| open) {
                Some(found) => {
                    let shown = self.live.shown.get(&var.reference).copied().unwrap_or(ROWS).min(found.len());
                    self.show(ui, theme, &found[..shown], var.reference, depth + 1, &path);
                    let indexed = if var.indexed > ROWS { var.indexed } else { 0 };
                    if shown < found.len().max(indexed) {
                        let label = format!("Show More ({shown} of {})", found.len().max(indexed));
                        if more_row(ui, theme, x + 26.0, &label).clicked() {
                            *self.action = Some(TreeAction::More(var.reference, indexed));
                        }
                    }
                }
                None if open => ui::skeleton(ui, theme, 1),
                None => {}
            }
        }
    }
}

pub fn gutter_menu(ui: &mut Ui, list: &[Breakpoint], line: usize) -> Option<Gutter> {
    ui::menu_pad(ui);
    ui.set_min_width(220.0);
    let found = list.iter().find(|b| b.line == line);
    let items: Vec<(&str, Gutter)> = match found {
        Some(b) => vec![
            ("Edit Condition...", Gutter::Ask(line, if b.hit.is_empty() || !b.condition.is_empty() { Ask::Condition } else { Ask::Hit })),
            ("Edit Log Message...", Gutter::Ask(line, Ask::Log)),
            (if b.enabled { "Disable Breakpoint" } else { "Enable Breakpoint" }, Gutter::Enable(line, !b.enabled)),
            ("Remove Breakpoint", Gutter::Remove(line)),
        ],
        None => vec![
            ("Add Breakpoint", Gutter::Toggle(line)),
            ("Add Conditional Breakpoint...", Gutter::Ask(line, Ask::Condition)),
            ("Add Logpoint...", Gutter::Ask(line, Ask::Log)),
        ],
    };
    let mut picked = None;
    for (label, action) in items {
        if ui::menu_item(ui, label).clicked() {
            picked = Some(action);
            ui.close();
        }
    }
    picked
}

#[allow(clippy::too_many_arguments)]
pub fn paint_gutter(painter: &egui::Painter, theme: &Theme, list: &[Breakpoint], live: bool, stopped: bool, line: usize, center: Pos2, radius: f32, hovered: bool) {
    match list.iter().find(|b| b.line == line) {
        Some(b) => {
            let color = if b.enabled { theme.error } else { theme.text_dim };
            let hollow = live && b.enabled && !b.verified;
            let (fill, stroke) = if hollow { (Color32::TRANSPARENT, Stroke::new(1.5, color)) } else { (color, Stroke::NONE) };
            if !b.log.is_empty() {
                let r = radius * 1.15;
                let points = vec![center + vec2(0.0, -r), center + vec2(r, 0.0), center + vec2(0.0, r), center + vec2(-r, 0.0)];
                painter.add(egui::Shape::convex_polygon(points, fill, stroke));
            } else {
                painter.circle(center, radius, fill, stroke);
                if !b.condition.is_empty() || !b.hit.is_empty() {
                    let mark = if hollow { color } else { theme.bg };
                    for dy in [-radius * 0.3, radius * 0.3] {
                        painter.hline(center.x - radius * 0.5..=center.x + radius * 0.5, center.y + dy, Stroke::new(1.2, mark));
                    }
                }
            }
        }
        None if hovered => {
            painter.circle_filled(center, radius, ui::with_alpha(theme.error, 0.35));
        }
        None => {}
    }
    if stopped {
        let (w, h) = (radius * 1.1, radius * 1.1);
        let points = vec![center + vec2(-w, -h * 0.55), center + vec2(0.0, -h * 0.55), center + vec2(w, 0.0), center + vec2(0.0, h * 0.55), center + vec2(-w, h * 0.55)];
        painter.add(egui::Shape::convex_polygon(points, theme.warning, Stroke::new(1.0, theme.bg)));
    }
}

pub fn hover_ui(ctx: &egui::Context, theme: &Theme, marks: &mut Marks, owner: (usize, u64), word: Option<String>, now: f64) {
    if marks.stopped.is_none() {
        return;
    }
    let inside = |shown: Rect| ctx.pointer_latest_pos().is_some_and(|pos| shown.expand(18.0).contains(pos));
    match (&marks.hover, &word) {
        (Some(hover), _) if hover.shown.is_some_and(inside) => {
            if hover.owner != owner {
                return;
            }
        }
        (Some(hover), Some(word)) if hover.word == *word && hover.owner == owner => {}
        (Some(hover), None) if hover.owner != owner => return,
        (None, None) => return,
        _ => {
            marks.hover = word.map(|word| Hover { owner, word, since: now, asked: false, value: None, container: false, shown: None });
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        }
    }
    let Some(Hover { word, value: Some(value), container, shown, .. }) = &mut marks.hover else { return };
    let Some(pos) = ctx.pointer_latest_pos() else { return };
    let (order, pos) = match (*container, *shown) {
        (true, Some(shown)) => (egui::Order::Foreground, shown.min),
        (true, None) => (egui::Order::Foreground, pos + vec2(10.0, 16.0)),
        _ => (egui::Order::Tooltip, pos + vec2(10.0, 16.0)),
    };
    let mut open = false;
    let area = egui::Area::new(Id::new("debug_hover")).order(order).fixed_pos(pos).show(ctx, |ui| {
        egui::Frame::popup(&ctx.global_style()).inner_margin(8.0).show(ui, |ui| {
            ui.set_max_width(520.0);
            let text = format!("{word} = {value}");
            ui.add(egui::Label::new(RichText::new(text).font(FontId::monospace(12.5)).color(theme.text)).wrap());
            open = *container && ui.button("View as Table or Heatmap").clicked();
        });
    });
    *shown = container.then_some(area.response.rect);
    if open {
        marks.array = Some(word.clone());
        marks.hover = None;
    }
}

impl Debug {
    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, env: &mut Env) {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let now = ui.input(|i| i.time);
        self.reload(env.workspace, env.folder, now, false);
        ui::section_header(ui, theme, "Run and Debug");
        if env.folder.is_none() {
            return note(ui, theme, "Open a folder to debug its programs.");
        }
        egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 4)).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
            if self.untrusted {
                ui.label(RichText::new("This folder is not trusted, so its launch.json is not used. F5 runs the active file.").size(ui::NOTE).color(theme.text_dim));
                if ui.button(RichText::new("Manage Workspace Trust").color(theme.accent)).clicked() {
                    env.cmds.push(Command::ManageWorkspaceTrust);
                }
                return;
            }
            if !self.present {
                ui.label(RichText::new("No launch.json in this folder. F5 runs the active file.").size(ui::NOTE).color(theme.text_dim));
                if ui.button(RichText::new("Create a launch.json File").color(theme.accent)).clicked() {
                    env.cmds.push(Command::AddConfiguration);
                }
                return;
            }
            if let Some(error) = &self.error {
                ui.add(egui::Label::new(RichText::new(error).size(ui::NOTE).color(theme.error)).wrap());
            }
            ui.horizontal(|ui| {
                if ui::icon_button(ui, theme, icons::PLAY, 24.0, false, "Start Debugging (F5)").clicked() {
                    env.cmds.push(Command::StartDebuggingWith(self.selected.clone()));
                }
                let width = (ui.available_width() - 30.0).max(60.0);
                egui::ComboBox::from_id_salt("debug_config").selected_text(&self.selected).width(width).show_ui(ui, |ui| {
                    for config in &self.configs {
                        ui.selectable_value(&mut self.selected, config.name.clone(), &config.name);
                    }
                    if !self.compounds.is_empty() {
                        ui.separator();
                    }
                    for compound in &self.compounds {
                        ui.selectable_value(&mut self.selected, compound.name.clone(), &compound.name);
                    }
                    ui.separator();
                    if ui.button("Add Configuration...").clicked() {
                        env.cmds.push(Command::AddConfiguration);
                    }
                });
                if ui::icon_button(ui, theme, icons::PENCIL_SIMPLE, 24.0, false, "Edit Configuration in a Form").clicked() {
                    env.cmds.push(Command::EditLaunchForm);
                }
                if ui::icon_button(ui, theme, icons::GEAR, 24.0, false, "Open launch.json").clicked()
                    && let Some(folder) = env.folder
                {
                    env.cmds.push(Command::OpenPath(self.source().unwrap_or_else(|| launch_path(folder))));
                }
            });
        });
        ScrollArea::vertical().id_salt("debug_view").auto_shrink(false).show(ui, |ui| {
            ui::section(ui, theme, "VARIABLES", &mut self.open[0]);
            if self.open[0] {
                self.variables(ui, theme);
            }
            ui::section(ui, theme, "WATCH", &mut self.open[1]);
            if self.open[1] {
                self.watch_ui(ui, theme);
            }
            ui::section(ui, theme, "CALL STACK", &mut self.open[2]);
            if self.open[2] {
                self.stack_ui(ui, theme, env);
            }
            let rect = ui::section(ui, theme, "BREAKPOINTS", &mut self.open[3]).rect;
            if self.breakpoint_commands(true).allows(&Command::AddFunctionBreakpoint)
                && ui::hover_button(ui, theme, rect, 1, icons::PLUS, "Add Function Breakpoint")
            {
                env.cmds.push(Command::AddFunctionBreakpoint);
            }
            if self.breakpoint_count(env.marks) > 0 {
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(pos2(rect.right() - 14.0, rect.center().y), vec2(20.0, 20.0))));
                if ui::icon_button(&mut child, theme, icons::X_SQUARE, 20.0, false, "Remove All Breakpoints").clicked() {
                    self.confirm_clear = true;
                }
            }
            if self.open[3] {
                self.breakpoints_ui(ui, theme, env);
            }
        });
    }

    pub(super) fn source(&self) -> Option<PathBuf> {
        let config = self.configs.iter().find(|c| c.name == self.selected).map(|c| &c.source);
        let compound = || self.compounds.iter().find(|c| c.name == self.selected).map(|c| &c.source);
        config.or_else(compound).or(self.fallback.as_ref()).cloned()
    }

    fn variables(&mut self, ui: &mut Ui, theme: &Theme) {
        let Some(live) = self.live.get(self.focus).filter(|l| l.state == State::Stopped) else {
            return note(ui, theme, if self.active() { "Variables show while the program is paused." } else { "Not debugging." });
        };
        if live.scopes.is_empty() {
            return ui::skeleton(ui, theme, 3);
        }
        if matches!(self.editing, Some(Editing::PickData(id)) if id == live.id) {
            ui.horizontal(|ui| {
                ui.label("Choose + beside a variable.");
                if ui.button("Cancel").clicked() { self.editing = None; }
            });
        }
        let mut action = None;
        let mut editing = self.editing.take();
        let memory = live.can("supportsReadMemoryRequest");
        let mut tree = Tree { live, expanded: &self.expanded, editing: &mut editing, settable: live.can("supportsSetVariable"), action: &mut action, memory };
        tree.show(ui, theme, &live.scopes, 0, 0, "");
        self.editing = editing;
        match action {
            Some(TreeAction::Toggle(path)) => {
                toggle(&mut self.expanded, path);
            }
            Some(TreeAction::BreakOnChange(reference, name)) => {
                self.editing = None;
                self.live[self.focus].data_info(reference, name);
            }
            Some(TreeAction::Edit(reference, name, value)) => self.editing = Some(Editing::Value(reference, name, value)),
            Some(TreeAction::Cancel) => self.editing = None,
            Some(TreeAction::Memory(reference, name)) => {
                if let Some(live) = self.live.get_mut(self.focus) {
                    self.views.open_memory(live, reference, name);
                }
            }
            Some(TreeAction::More(reference, indexed)) => self.live[self.focus].show_more(reference, indexed),
            Some(TreeAction::Array(expression)) => self.views.arrays.push(expression),
            Some(TreeAction::Commit(reference, name, value)) => {
                self.editing = None;
                if let Some(live) = self.live.get_mut(self.focus) {
                    live.ask("setVariable", json!({"variablesReference": reference, "name": name, "value": value}), Want::SetVariable(reference, name));
                }
            }
            None => {}
        }
    }

    fn watch_ui(&mut self, ui: &mut Ui, theme: &Theme) {
        let mut remove = None;
        let mut commit = None;
        let adding = matches!(self.editing, Some(Editing::Watch(None, _)));
        for (index, expression) in self.watches.iter().enumerate() {
            if let Some(Editing::Watch(Some(at), text)) = self.editing.as_mut().filter(|e| matches!(e, Editing::Watch(Some(at), _) if *at == index)) {
                let at = *at;
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    commit = inline_edit(ui, text, "Expression to watch").map(|ok| (Some(at), ok.then(|| text.clone())));
                });
                continue;
            }
            let (r, resp) = row(ui, theme, false);
            let value = self.live.get(self.focus).and_then(|l| l.watch.get(expression));
            ui::item(ui, &resp, ui::Role::ListItem, expression, false);
            let (shown, color) = match value {
                Some(Ok(value)) => (value.clone(), theme.text_dim),
                Some(Err(error)) => (error.clone(), theme.error),
                None => (String::from(if self.paused() { "..." } else { "not available" }), theme.text_dim),
            };
            pair(ui, r, r.left() + 26.0, theme, &format!("{expression}:"), &shown, color);
            if resp.hovered() || ui.rect_contains_pointer(r) {
                if ui::hover_button(ui, theme, r, 0, icons::X, "Remove Expression") {
                    remove = Some(index);
                }
                if ui::hover_button(ui, theme, r, 1, icons::PENCIL_SIMPLE, "Edit Expression") {
                    self.editing = Some(Editing::Watch(Some(index), expression.clone()));
                }
                if matches!(value, Some(Ok(_))) && ui::hover_button(ui, theme, r, 2, icons::TABLE, "View as Table or Heatmap") {
                    self.views.arrays.push(expression.clone());
                }
            }
            if resp.double_clicked() {
                self.editing = Some(Editing::Watch(Some(index), expression.clone()));
            }
        }
        if let Some(Editing::Watch(None, text)) = self.editing.as_mut() {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                commit = inline_edit(ui, text, "Expression to watch").map(|ok| (None, ok.then(|| text.clone())));
            });
        } else {
            let (r, resp) = row(ui, theme, false);
            ui.painter().with_clip_rect(r).text(pos2(r.left() + 26.0, r.center().y), Align2::LEFT_CENTER, format!("{}  Add Expression", icons::PLUS), FontId::proportional(ui::BODY), theme.text_dim);
            ui::item(ui, &resp, ui::Role::Button, "Add Expression", false);
            if resp.clicked() && !adding {
                self.editing = Some(Editing::Watch(None, String::new()));
            }
        }
        if let Some((at, text)) = commit {
            self.editing = None;
            match (at, text.filter(|t| !t.trim().is_empty())) {
                (Some(at), Some(text)) => self.watches[at] = text,
                (None, Some(text)) => self.watches.push(text),
                _ => {}
            }
            for live in &mut self.live {
                live.watch_all(&self.watches);
            }
        }
        if let Some(index) = remove {
            self.watches.remove(index);
        }
    }

    fn stack_ui(&mut self, ui: &mut Ui, theme: &Theme, env: &mut Env) {
        if self.live.is_empty() {
            return note(ui, theme, "Not debugging.");
        }
        let multi = self.live.len() > 1;
        let (depth, indent) = (multi as usize, if multi { 14.0 } else { 0.0 });
        let (mut pick, mut disassemble) = (None, false);
        let (mut switch, mut more) = (None, None);
        for (session, live) in self.live.iter().enumerate() {
            let can_disassemble = live.can("supportsDisassembleRequest");
            if multi {
                let (r, resp) = row(ui, theme, false);
                let focused = session == self.focus;
                ui::tree_item(ui, &resp, &format!("{} {}", live.config.name, live.shown_state()), focused, 0, Some(true));
                pair(ui, r, r.left() + 12.0, theme, &format!("{} {}", icons::BUG, live.config.name), live.shown_state(), if focused { theme.accent } else { theme.text_dim });
                if resp.clicked() {
                    pick = Some((session, None));
                }
            }
            if live.threads.is_empty() {
                note(ui, theme, if live.state == State::Stopped { "Loading threads..." } else { "Running." });
                continue;
            }
            for (id, name) in &live.threads {
                let (r, thread) = row(ui, theme, false);
                let current = live.thread == Some(*id) && live.state == State::Stopped;
                ui::tree_item(ui, &thread, name, current, depth, Some(current));
                let state = if current { format!("Paused on {}", live.reason) } else { String::from(if live.state == State::Stopped { "Paused" } else { "Running" }) };
                pair(ui, r, r.left() + 12.0 + indent, theme, &format!("{} {name}", icons::STACK), &state, theme.text_dim);
                if thread.clicked() {
                    match current || live.state != State::Stopped {
                        true => pick = Some((session, None)),
                        false => switch = Some((session, *id)),
                    }
                }
                if !current {
                    continue;
                }
                for (index, frame) in live.frames.iter().enumerate() {
                    let selected = index == live.frame && session == self.focus;
                    let (r, resp) = row(ui, theme, selected);
                    let place = frame.path.as_deref().map(|p| format!("{}:{}", p.file_name().unwrap_or_default().to_string_lossy(), frame.line)).unwrap_or_else(|| "unknown source".into());
                    ui::tree_item(ui, &resp, &format!("{} {place}", frame.name), selected, depth + 1, None);
                    pair(ui, r, r.left() + 26.0 + indent, theme, &frame.name, &place, theme.text_dim);
                    if resp.clicked() {
                        pick = Some((session, Some(index)));
                    }
                    if can_disassemble && frame.ip.is_some() {
                        resp.context_menu(|ui| {
                            ui::menu_pad(ui);
                            if ui::menu_item(ui, "Open Disassembly View").clicked() {
                                (pick, disassemble) = (Some((session, Some(index))), true);
                                ui.close();
                            }
                        });
                    }
                }
                if live.more_frames && more_row(ui, theme, r.left() + 26.0 + indent, "Load More Stack Frames").clicked() {
                    more = Some((session, *id));
                }
            }
        }
        if let Some((session, thread)) = switch {
            self.focus = session;
            self.live[session].pick_thread(thread);
            self.live[session].focus_marks(env.marks);
        }
        if let Some((session, thread)) = more {
            self.live[session].stack(thread);
        }
        match pick {
            Some((session, Some(index))) => {
                self.focus = session;
                self.live[session].select(index, &self.watches, env.marks, env.cmds);
            }
            Some((session, None)) => self.focus_on(session, env.marks, env.cmds),
            None => {}
        }
        if disassemble {
            self.views.open_disassembly(self.live.get(self.focus));
        }
    }

    fn breakpoints_ui(&mut self, ui: &mut Ui, theme: &Theme, env: &mut Env) {
        let mut send_filters = false;
        for filter in &mut self.filters {
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                if ui::checkbox(ui, theme, &mut filter.2, &filter.1).changed() {
                    self.chosen.insert(filter.0.clone(), filter.2);
                    send_filters = true;
                }
            });
            ui.add_space(4.0);
        }
        if send_filters {
            self.live.iter_mut().filter(|l| l.configured).for_each(|l| l.send_filters(&self.filters));
        }
        self.additional_breakpoints_ui(ui, theme, env.marks);
        if self.breakpoint_count(env.marks) == 0 && self.filters.is_empty() && !matches!(self.editing, Some(Editing::FunctionName(_))) {
            return note(ui, theme, "Click left of a line number or press F9 to add a breakpoint.");
        }
        let mut action = None;
        for (path, list) in &env.marks.files {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            for b in list {
                let (r, resp) = row(ui, theme, false);
                let mut on = b.enabled;
                ui::item(ui, &resp, ui::Role::ListItem, &format!("{name}:{}", b.line + 1), false);
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(pos2(r.left() + 12.0, r.top() + 3.0), vec2(16.0, 16.0))));
                if ui::checkbox(&mut child, theme, &mut on, "").changed() {
                    action = Some((path.clone(), Gutter::Enable(b.line, on)));
                }
                let detail = [&b.condition, &b.hit, &b.log].into_iter().filter(|t| !t.is_empty()).cloned().collect::<Vec<_>>().join("  ");
                pair(ui, r, r.left() + 36.0, theme, &format!("{name}:{}", b.line + 1), &detail, theme.text_dim);
                let resp = resp.on_hover_text(path.to_string_lossy());
                if (resp.hovered() || ui.rect_contains_pointer(r)) && ui::hover_button(ui, theme, r, 0, icons::X, "Remove Breakpoint") {
                    action = Some((path.clone(), Gutter::Remove(b.line)));
                } else if resp.clicked() {
                    env.cmds.extend([Command::OpenPath(path.clone()), Command::GoTo(b.line + 1, 1)]);
                }
                resp.context_menu(|ui| {
                    if let Some(picked) = gutter_menu(ui, list, b.line) {
                        action = Some((path.clone(), picked));
                    }
                });
            }
        }
        if let Some((path, action)) = action {
            env.marks.apply(&path, action);
        }
    }

    pub fn toolbar(&mut self, ctx: &egui::Context, theme: &Theme, top: f32, marks: &mut Marks, cmds: &mut Vec<Command>) {
        if self.live.is_empty() {
            return;
        }
        let stopped = self.paused();
        let mut focus = self.focus;
        egui::Area::new(Id::new("debug_toolbar")).order(egui::Order::Foreground).anchor(Align2::CENTER_TOP, vec2(0.0, top)).show(ctx, |ui| {
            ui.set_opacity(ui::fade_in(ui, Id::new("debug_toolbar_fade")));
            egui::Frame::popup(&ctx.global_style()).inner_margin(egui::Margin::symmetric(6, 3)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if self.live.len() > 1 {
                        egui::ComboBox::from_id_salt("debug_session").selected_text(&self.live[focus].config.name).width(130.0).show_ui(ui, |ui| {
                            for (index, live) in self.live.iter().enumerate() {
                                ui.selectable_value(&mut focus, index, format!("{} ({})", live.config.name, live.shown_state()));
                            }
                        });
                    }
                    let (icon, cmd, tip) = if stopped { (icons::PLAY, Command::StartDebugging, "Continue (F5)") } else { (icons::PAUSE, Command::PauseDebugging, "Pause (F6)") };
                    let buttons = [
                        (icon, cmd, tip, true),
                        (icons::ARROW_U_UP_RIGHT, Command::StepOver, "Step Over (F10)", stopped),
                        (icons::ARROW_LINE_DOWN, Command::StepInto, "Step Into (F11)", stopped),
                        (icons::ARROW_LINE_UP, Command::StepOut, "Step Out (Shift+F11)", stopped),
                        (icons::ARROW_CLOCKWISE, Command::RestartDebugging, "Restart (Ctrl+Shift+F5)", true),
                        (icons::STOP, Command::StopDebugging, "Stop (Shift+F5)", true),
                    ];
                    for (icon, cmd, tip, enabled) in buttons {
                        let resp = ui.add_enabled_ui(enabled, |ui| ui::icon_button(ui, theme, icon, 26.0, false, tip)).inner;
                        if resp.clicked() && enabled {
                            cmds.push(cmd);
                        }
                    }
                });
            });
        });
        if focus != self.focus {
            self.focus_on(focus, marks, cmds);
        }
    }

    pub fn dialogs(&mut self, ctx: &egui::Context, theme: &Theme, env: &mut Env) {
        self.ask_inputs(theme, env);
        if let Some((path, line, ask)) = env.marks.ask.take() {
            let found = env.marks.of(&path).iter().find(|b| b.line == line).cloned().unwrap_or_default();
            self.dialog = Some(Dialog { path, line, ask, texts: [found.condition, found.hit, found.log], focus: true });
        }
        if let Some(dialog) = &mut self.dialog {
            let mut done = None;
            let modal = ui::modal(ctx, "breakpoint_dialog", ui::Enter::Primary, |ui, keys| {
                ui::outline(ui);
                ui.set_width(380.0);
                ui.heading(format!("Breakpoint on line {}", dialog.line + 1));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for (ask, label) in [(Ask::Condition, "Expression"), (Ask::Hit, "Hit Count"), (Ask::Log, "Log Message")] {
                        if ui.selectable_label(dialog.ask == ask, label).clicked() {
                            dialog.ask = ask;
                            dialog.focus = true;
                        }
                    }
                });
                ui.add_space(6.0);
                let (index, hint) = match dialog.ask {
                    Ask::Condition => (0, "Break when the expression is true, for example i > 10"),
                    Ask::Hit => (1, "Break when the hit count matches, for example >= 5"),
                    Ask::Log => (2, "Message to log, with {expression} in braces"),
                };
                let resp = ui.add(TextEdit::singleline(&mut dialog.texts[index]).margin(crate::ui::FIELD).hint_text(hint).desired_width(f32::INFINITY));
                if std::mem::take(&mut dialog.focus) {
                    resp.request_focus();
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if keys.primary(ui, "OK", true) {
                        done = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        done = Some(false);
                    }
                });
            });
            if modal.should_close() {
                done = done.or(Some(false));
            }
            match done {
                Some(true) => {
                    let dialog = self.dialog.take().unwrap();
                    env.marks.set(&dialog.path, dialog.line, dialog.texts);
                }
                Some(false) => self.dialog = None,
                None => {}
            }
        }
        self.confirm_breakpoint_removal(ctx, env.marks);
        self.views.dialog(ctx, self.live.get_mut(self.focus));
    }
}
