use super::*;

impl Explorer {
    fn menu(&self, ui: &mut Ui, path: Option<&Path>, action: &mut Option<Action>) {
        ui.set_min_width(190.0);
        ui::menu_pad(ui);
        let dir = self.dir_for_new(path);
        if ui::menu_item(ui, "New File...").clicked() {
            *action = Some(Action::New(EditKind::NewFile, dir.clone()));
            ui.close();
        }
        if ui::menu_item(ui, "New Folder...").clicked() {
            *action = Some(Action::New(EditKind::NewFolder, dir.clone()));
            ui.close();
        }
        ui.separator();
        if ui::menu_item(ui, "Open in Integrated Terminal").clicked() {
            *action = Some(Action::Compare(Command::OpenInTerminal(Some(dir.clone()))));
            ui.close();
        }
        if ui::menu_item(ui, "Find in Folder...").clicked() {
            *action = Some(Action::Compare(Command::FindInFolder(Some(dir.clone()))));
            ui.close();
        }
        if ui::menu_item(ui, "Count Lines").clicked() {
            *action = Some(Action::Compare(Command::CountLines(Some(dir.clone()))));
            ui.close();
        }
        if let Some(path) = path {
            ui.separator();
            let at = Some(path.to_path_buf());
            for cmd in [Command::CopyPermalink(at.clone()), Command::CopyFileLink(at.clone()), Command::OpenFileOnGitHub(at)] {
                if ui::menu_item(ui, cmd.label()).clicked() {
                    *action = Some(Action::Compare(cmd));
                    ui.close();
                }
            }
        }
        if let Some(root) = path.filter(|p| self.is_root(p)) {
            ui.separator();
            if self.clipboard.is_some() && ui::menu_item(ui, "Paste").clicked() {
                *action = Some(Action::Paste(dir));
                ui.close();
            }
            if ui::menu_item(ui, "Add Folder to Workspace...").clicked() {
                *action = Some(Action::Compare(Command::AddFolderToWorkspace));
                ui.close();
            }
            if ui::menu_item(ui, "Remove Folder from Workspace").clicked() {
                *action = Some(Action::Compare(Command::RemoveWorkspaceFolder(root.to_path_buf())));
                ui.close();
            }
            if ui::menu_item(ui, "Copy Path").clicked() {
                *action = Some(Action::Copy(root.to_string_lossy().into_owned()));
                ui.close();
            }
            if ui::menu_item(ui, "Reveal in File Explorer").clicked() {
                *action = Some(Action::Reveal(root.to_path_buf()));
                ui.close();
            }
            if ui::menu_item(ui, "Open with Live Server").clicked() {
                *action = Some(Action::Compare(Command::OpenWithLiveServerAt(root.to_path_buf())));
                ui.close();
            }
            return;
        }
        let many = path.is_some_and(|p| self.sel.is_multiple() && self.sel.contains(p));
        let targets: Vec<PathBuf> = match path {
            Some(_) if many => self.sel.paths.clone(),
            Some(p) => vec![p.to_path_buf()],
            None => vec![dir.clone()],
        };
        if let Some(path) = path {
            ui.separator();
            if !many && !self.known_dir(path) {
                if ui::menu_item(ui, "Select for Compare").clicked() {
                    *action = Some(Action::Compare(Command::SelectComparePath(path.to_owned())));
                    ui.close();
                }
                if self.compare.as_deref().is_some_and(|p| p != path) && ui::menu_item(ui, "Compare with Selected").clicked() {
                    *action = Some(Action::Compare(Command::ComparePath(path.to_owned())));
                    ui.close();
                }
                ui.separator();
            }
            if ui::menu_item(ui, "Cut").clicked() {
                *action = Some(Action::Clip(true));
                ui.close();
            }
            if ui::menu_item(ui, "Copy").clicked() {
                *action = Some(Action::Clip(false));
                ui.close();
            }
        }
        if self.clipboard.is_some() && ui::menu_item(ui, "Paste").clicked() {
            *action = Some(Action::Paste(dir));
            ui.close();
        }
        if let Some(path) = path {
            ui.separator();
            if !many && ui::menu_item(ui, "Rename...").clicked() {
                *action = Some(Action::Rename(path.to_path_buf()));
                ui.close();
            }
            let label = if many { format!("Delete {} Items", targets.len()) } else { "Delete".to_owned() };
            if ui::menu_item(ui, &label).clicked() {
                *action = Some(Action::Delete(targets.clone()));
                ui.close();
            }
        }
        ui.separator();
        if path.is_some() && ui::menu_item(ui, "Add to Chat").clicked() {
            *action = Some(Action::Compare(Command::AiAddPathsToChat(targets.clone())));
            ui.close();
        }
        if ui::menu_item(ui, "Copy Path").clicked() {
            let text = targets.iter().map(|t| t.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n");
            *action = Some(Action::Copy(text));
            ui.close();
        }
        if ui::menu_item(ui, "Copy Relative Path").clicked() {
            let rel = |t: &PathBuf| self.root_of(t).and_then(|r| t.strip_prefix(r).ok()).unwrap_or(t).to_string_lossy().replace('\\', "/");
            *action = Some(Action::Copy(targets.iter().map(rel).collect::<Vec<_>>().join("\n")));
            ui.close();
        }
        if ui::menu_item(ui, "Reveal in File Explorer").clicked() {
            *action = Some(Action::Reveal(targets[0].clone()));
            ui.close();
        }
        if let Some(path) = path.filter(|p| !many && (self.known_dir(p) || crate::live_server::is_html(p)))
            && ui::menu_item(ui, "Open with Live Server").clicked()
        {
            *action = Some(Action::Compare(Command::OpenWithLiveServerAt(path.to_path_buf())));
            ui.close();
        }
    }

    fn keyboard(&mut self, ui: &Ui, action: &mut Option<Action>) {
        let (cut, copy, paste, typed) = ui.input_mut(|i| {
            let mut found = (false, false, false, String::new());
            i.events.retain(|e| match e {
                egui::Event::Cut => {
                    found.0 = true;
                    false
                }
                egui::Event::Copy => {
                    found.1 = true;
                    false
                }
                egui::Event::Paste(_) => {
                    found.2 = true;
                    false
                }
                egui::Event::Text(t) if !t.chars().any(char::is_control) => {
                    found.3.push_str(t);
                    false
                }
                _ => true,
            });
            found
        });
        if !typed.trim().is_empty() {
            self.filter.open = true;
            self.filter.focus = true;
            self.filter.text.push_str(&typed);
            self.dirty = true;
        }
        let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
        if cut {
            *action = Some(Action::Clip(true));
        } else if copy {
            *action = Some(Action::Clip(false));
        } else if paste {
            *action = Some(Action::Paste(self.dir_for_new(self.sel.cursor.as_deref())));
        }
        if pressed(Modifiers::NONE, Key::Escape) {
            if self.filter.open {
                *action = Some(Action::CloseFilter);
            } else {
                self.clipboard = None;
            }
        }
        if self.filter.open && pressed(Modifiers::SHIFT, Key::F3) {
            *action = Some(Action::Match(false));
        } else if self.filter.open && pressed(Modifiers::NONE, Key::F3) {
            *action = Some(Action::Match(true));
        }
        let index = self.sel.cursor.as_deref().and_then(|c| self.row_of(c));
        let step = |i: Option<usize>, down: bool| match (i, down) {
            (None, _) => 0,
            (Some(i), true) => (i + 1).min(self.rows.len().saturating_sub(1)),
            (Some(i), false) => i.saturating_sub(1),
        };
        let at = |i: usize| self.rows.get(i).map(|r| r.path.clone());
        let moved = if pressed(Modifiers::COMMAND, Key::A) {
            *action = Some(Action::SelectAll);
            None
        } else if pressed(Modifiers::SHIFT, Key::ArrowDown) {
            let to = at(step(index, true));
            *action = to.clone().map(Action::Extend);
            to
        } else if pressed(Modifiers::SHIFT, Key::ArrowUp) {
            let to = at(step(index, false));
            *action = to.clone().map(Action::Extend);
            to
        } else if pressed(Modifiers::NONE, Key::ArrowDown) {
            let to = at(step(index, true));
            *action = to.clone().map(Action::Select);
            to
        } else if pressed(Modifiers::NONE, Key::ArrowUp) {
            let to = at(step(index, false));
            *action = to.clone().map(Action::Select);
            to
        } else {
            None
        };
        if moved.is_some() {
            self.scroll_to = moved;
        } else if let (Some(i), Some(cursor)) = (index, self.sel.cursor.clone()) {
            let row = self.rows[i].clone();
            let open = self.opened(&row);
            let folds = row.is_dir || !row.kids.is_empty();
            if pressed(Modifiers::NONE, Key::ArrowRight) && folds {
                *action = match open {
                    true => at(i + 1).filter(|_| self.rows[i + 1].depth > row.depth).map(Action::Select),
                    false => Some(Action::Toggle(row.path)),
                };
            } else if pressed(Modifiers::NONE, Key::ArrowLeft) {
                *action = if folds && open && cursor == row.path && !self.filtering() {
                    Some(Action::Toggle(row.path))
                } else if let Some(owner) = self.rows[..i].iter().rev().find(|r| r.depth < row.depth).filter(|r| !r.is_dir && cursor == row.path) {
                    Some(Action::Select(owner.path.clone()))
                } else {
                    cursor.parent().filter(|p| self.row_of(p).is_some()).map(|p| Action::Select(p.to_path_buf()))
                };
            } else if pressed(Modifiers::NONE, Key::Enter) {
                *action = Some(if row.is_dir { Action::Toggle(row.path) } else { Action::Open(row.path) });
            } else if pressed(Modifiers::NONE, Key::F2) {
                *action = Some(Action::Rename(cursor));
            } else if pressed(Modifiers::SHIFT | Modifiers::ALT, Key::F) {
                *action = Some(Action::Compare(Command::FindInFolder(Some(self.dir_for_new(Some(&cursor))))));
            } else if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
                let paths = if self.sel.paths.is_empty() { vec![cursor] } else { self.sel.paths.clone() };
                *action = Some(Action::Delete(paths));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        git: &Git,
        active: Option<&Path>,
        settings: &Settings,
        tabs: &[Vec<OpenTab>],
        cmds: &mut Vec<Command>,
        others: &[(bool, Option<f32>)],
        sizes: &mut [Option<f32>],
        mut more: impl FnMut(&mut Ui, usize, &mut Vec<Command>),
    ) {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui::section_header(ui, theme, "Explorer");
        let stack = Id::new("explorer_stack");
        let Some(root) = self.root.clone().or_else(|| self.roots.first().map(|(r, _)| r.clone())) else {
            ui::stack(ui, theme, stack, &[&[(true, None)][..], others].concat(), &mut sizes[1..], |ui, i| match i {
                0 => {
                    ui.vertical_centered(|ui| {
                        ui.add_space(16.0);
                        ui.label(RichText::new("You have not opened a folder yet.").color(theme.text_dim));
                        ui.add_space(8.0);
                        if ui.button(RichText::new("Open Folder").color(theme.accent)).clicked() {
                            cmds.push(Command::OpenFolder);
                        }
                    });
                }
                _ => more(ui, i - 1, cmds),
            });
            return;
        };

        self.confirm_drag = settings.confirm_drag_and_drop;
        self.confirm = settings.confirm_delete;
        if self.exclude != settings.files_exclude || self.compact != settings.compact_folders || self.sort != settings.explorer_sort {
            self.exclude = settings.files_exclude.clone();
            self.compact = settings.compact_folders;
            self.sort = settings.explorer_sort.clone();
            self.stamps.clear();
            self.refresh();
        }
        if (self.nest, self.nest_expand, &self.patterns) != (settings.file_nesting, settings.file_nesting_expand, &settings.file_nesting_patterns) {
            (self.nest, self.nest_expand, self.patterns) = (settings.file_nesting, settings.file_nesting_expand, settings.file_nesting_patterns.clone());
            self.dirty = true;
        }
        self.poll(cmds);
        self.poll_scan(ui.ctx());
        self.poll_fetches();
        if active != self.last_active.as_deref() {
            self.last_active = active.map(Path::to_path_buf);
            if let Some(active) = active {
                self.reveal_active(active);
            }
        }
        self.seek(ui.ctx());
        if self.dirty {
            self.build();
        }
        if let Some(dir) = self.opened.take_if(|dir| self.children.contains_key(dir)) {
            self.animate(Some(dir), true, ui.input(|i| i.time), vec![]);
        }
        self.fetch(ui.ctx());

        let mut action = None;
        let groups = tabs.iter().filter(|g| !g.is_empty()).count();
        let folders = |group: &Vec<OpenTab>| group.iter().map(|tab| panels::open_dir(&root, tab)).filter(|dir| !dir.is_empty()).collect::<HashSet<_>>().len();
        let folders: usize = tabs.iter().filter(|_| settings.open_editors_tree && self.open_editors).map(folders).sum();
        let lines = tabs.iter().map(Vec::len).sum::<usize>() + folders + if groups > 1 { groups } else { 0 };
        let open = ((lines as f32).min(OPEN_ROWS) * ROW).min(ui.available_height() * 0.5);
        let panes = [&[(self.open_editors, Some(open)), (!self.collapsed, None)][..], others].concat();
        ui::stack(ui, theme, stack, &panes, sizes, |ui, i| match i {
            0 => self.open_editors(ui, theme, &root, tabs, settings.open_editors_tree, cmds),
            1 => {
                self.header(ui, theme, &root, &mut action);
                self.tree(ui, theme, git, active, &root, &mut action, cmds);
                if let Some(action) = action.take() {
                    self.apply(action, ui, cmds);
                    ui.ctx().request_repaint();
                }
                self.overlays(ui, theme);
            }
            _ => more(ui, i - 2, cmds),
        });
    }

    fn header(&mut self, ui: &mut Ui, theme: &Theme, root: &Path, action: &mut Option<Action>) {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
        let hover = ui.rect_contains_pointer(rect);
        let h = ui::anim(ui, resp.id.with("hover"), hover);
        let open = ui::anim(ui, resp.id.with("open"), !self.collapsed);
        let painter = ui.painter().with_clip_rect(rect);
        painter.rect_filled(rect, 0, ui::mix(theme.panel, theme.bar, 0.5 + 0.5 * h));
        painter.hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0, theme.border));
        ui::caret(&painter, pos2(rect.left() + 12.0, rect.center().y), open, theme.text);
        let folder = self.title.clone().unwrap_or_else(|| file_name(root));
        let kind = if self.collapsed { crate::icon_theme::Kind::Root } else { crate::icon_theme::Kind::RootOpen };
        let icon = crate::icon_theme::paint(&painter, pos2(rect.left() + 32.0, rect.center().y), 14.0, &folder, kind, 1.0);
        let name = folder.to_uppercase();
        let x = rect.left() + if icon { 44.0 } else { 24.0 };
        let max = rect.right() - if h > 0.0 { 98.0 } else { 12.0 };
        ui::fit(ui, pos2(x, rect.center().y), Align2::LEFT_CENTER, &name, FontId::proportional(ui::NOTE), theme.text, max - x);
        if resp.clicked() {
            self.collapsed ^= true;
        }
        if h > 0.0 {
            let dir = self.dir_for_new(self.sel.cursor.as_deref());
            ui.scope_builder(UiBuilder::new().max_rect(rect.shrink2(vec2(6.0, 1.0))).layout(Layout::right_to_left(Align::Center)), |ui| {
                ui.set_opacity(h);
                ui.spacing_mut().item_spacing.x = 0.0;
                if ui::icon_button(ui, theme, icons::ARROWS_IN_LINE_VERTICAL, 22.0, false, "Collapse All").clicked() {
                    *action = Some(Action::CollapseAll);
                }
                if ui::icon_button(ui, theme, icons::ARROWS_CLOCKWISE, 22.0, false, "Refresh").clicked() {
                    *action = Some(Action::Refresh);
                }
                if ui::icon_button(ui, theme, icons::FOLDER_PLUS, 22.0, false, "New Folder").clicked() {
                    *action = Some(Action::New(EditKind::NewFolder, dir.clone()));
                }
                if ui::icon_button(ui, theme, icons::FILE_PLUS, 22.0, false, "New File").clicked() {
                    *action = Some(Action::New(EditKind::NewFile, dir));
                }
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tree(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        git: &Git,
        active: Option<&Path>,
        root: &Path,
        action: &mut Option<Action>,
        cmds: &mut Vec<Command>,
    ) {
        let mut area = ui.available_rect_before_wrap();
        if self.error.is_some() {
            area.max.y -= 30.0;
        }
        let tree_id = Id::new("explorer_tree");
        let now = ui.input(|i| i.time);
        if self.animation.as_ref().is_some_and(|a| now - a.start >= FOLDER_TIME) {
            self.animation = None;
        }
        let reveal = ui::reveal(ui, tree_id.with("reveal"), !self.collapsed);
        if reveal < 1.0 {
            let count = self.animation.as_ref().map_or(0, |a| a.outgoing.len()).max(self.rows.len());
            area.set_height(area.height().min(count as f32 * ROW) * reveal);
        }
        if area.height() <= 0.0 {
            self.focused = false;
            return;
        }
        self.drop_area = (!self.collapsed).then(|| (ui.ctx().viewport_id(), ui.ctx().cumulative_frame_nr(), area));
        let incoming = ui.input(|i| !i.raw.dropped_files.is_empty());
        let dropped_at = if incoming { crate::windows::cursor_pos(ui.ctx()) } else { None };
        let pointer = dropped_at.or_else(|| ui.ctx().pointer_latest_pos()).filter(|p| area.contains(*p) && !self.collapsed);
        let files: Vec<PathBuf> = match pointer {
            Some(_) => ui.input_mut(|i| std::mem::take(&mut i.raw.dropped_files)).into_iter().map(|f| f.path().to_path_buf()).collect(),
            None => vec![],
        };
        let bg = ui.interact(area, tree_id, if self.collapsed { Sense::hover() } else { Sense::click() });
        if std::mem::take(&mut self.focus_tree) {
            bg.request_focus();
        }
        self.focused = !self.collapsed && bg.has_focus();
        if bg.clicked() {
            bg.request_focus();
            self.sel.clear();
        }
        if !self.collapsed {
            bg.context_menu(|ui| self.menu(ui, None, action));
        }
        let dragging = self.drag.is_some();
        if dragging && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.drag = None;
        }
        if self.focused && self.edit.is_none() {
            let escape = self.filter.open || matches!(self.clipboard, Some((_, true)));
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(tree_id, egui::EventFilter { vertical_arrows: true, horizontal_arrows: true, escape, ..Default::default() });
            });
            self.keyboard(ui, action);
        }

        let animation = self.animation.take();
        let closing = animation.as_ref().is_some_and(|a| !a.outgoing.is_empty());
        let live = std::mem::take(&mut self.rows);
        let rows = if let Some(a) = &animation && closing { &a.outgoing } else { &live };
        let full = [(0..rows.len(), false)];
        let spans = animation.as_ref().map_or(full.as_slice(), |a| a.spans.as_slice());
        let progress = animation.as_ref().map_or(1.0, |a| a.progress(now));
        let mut scroll_to = None;
        if let Some(path) = self.scroll_to.take().filter(|_| !self.collapsed) {
            scroll_to = rows.iter().position(|r| r.holds(&path));
            self.scroll_to = Some(path).filter(|path| scroll_to.is_none() && self.waiting(path));
        }
        if rows.is_empty() && self.root.as_ref().is_some_and(|root| self.loading.contains(root)) {
            let mut child = ui.new_child(UiBuilder::new().max_rect(area));
            child.shrink_clip_rect(area);
            ui::skeleton(&mut child, theme, 8);
        }
        let cut: Vec<PathBuf> = self.clipboard.as_ref().filter(|(_, cut)| *cut).map(|(p, _)| p.clone()).unwrap_or_default();
        let mut commit = false;
        let mut cancel = self.edit.as_ref().is_some_and(|edit| !edit.focus);
        let mut over_row = false;
        let mut over_dir: Option<PathBuf> = None;
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            ui.shrink_clip_rect(area);
            ScrollArea::vertical().min_scrolled_height(0.0).auto_shrink(false).show_viewport(ui, |ui, viewport| {
                let origin = ui.max_rect().min;
                let width = ui.available_width();
                let mut bottom = 0.0;
                for (span, moving) in spans {
                    let fade = if *moving { progress } else { 1.0 };
                    let top = bottom;
                    bottom += span.len() as f32 * ROW * fade;
                    if *moving && top <= viewport.max.y && ui.is_rect_visible(area) {
                        ui.ctx().request_repaint();
                    }
                    if let Some(i) = scroll_to.filter(|i| span.contains(i)) {
                        let y = (top + (i - span.start) as f32 * ROW).min((bottom - ROW).max(top));
                        ui.scroll_to_rect(Rect::from_min_size(origin + vec2(0.0, y), vec2(10.0, ROW)), None);
                    }
                    if top >= viewport.max.y || bottom <= viewport.min.y || fade <= 0.0 {
                        continue;
                    }
                    let first = ((viewport.min.y - top) / ROW).floor().max(0.0) as usize;
                    let end = ((viewport.max.y.min(bottom) - top) / ROW).ceil() as usize;
                    for offset in first..end.min(span.len()) {
                        let row = &rows[span.start + offset];
                        let y = top + offset as f32 * ROW;
                        let rect = Rect::from_min_size(origin + vec2(0.0, y), vec2(width, ROW.min(bottom - y)));
                        let id = Id::new(("explorer_row", &row.path));
                        let interactive = !(self.collapsed || closing && *moving);
                        let resp = ui.interact(rect, id, if interactive { Sense::click_and_drag() } else { Sense::hover() });
                        let selected = self.sel.contains(&row.path) || row.chain.iter().any(|p| self.sel.contains(p));
                        let is_active = active == Some(row.path.as_path());
                        ui::row_bg(ui, theme, rect, id, resp.hovered(), selected || is_active);
                        ui::tree_item(ui, &resp, &row.name, selected, row.depth, match row.is_dir {
                            true => Some(self.is_open(&row.path)),
                            false => (!row.kids.is_empty()).then(|| self.opened(row)),
                        });
                        let under = interactive && pointer.is_some_and(|p| rect.contains(p));
                        let root_file = self.root.is_some() && row.depth == 0 && !row.is_dir;
                        over_row |= under && !(dragging && root_file);
                        if under && !row.is_dir && !files.is_empty() {
                            over_dir = Some(self.dir_for_new(Some(&row.path)));
                        }
                        if under && row.is_dir && !files.is_empty() {
                            over_dir = Some(row.path.clone());
                        }
                        if under && row.is_dir && dragging {
                            over_dir = Some(row.path.clone());
                            ui.painter().rect_filled(rect, 0, ui::with_alpha(theme.accent, 0.18));
                            ui.painter().rect_stroke(rect, 0, Stroke::new(1.0, theme.accent), egui::StrokeKind::Inside);
                        }

                        let painter = ui.painter().with_clip_rect(rect.with_max_x(rect.right() - 8.0));
                        for level in 0..row.depth {
                            let x = rect.left() + 13.0 + level as f32 * INDENT;
                            painter.vline(x, rect.y_range(), Stroke::new(1.0, ui::with_alpha(theme.border, 0.7 * fade)));
                        }
                        let x = rect.left() + 12.0 + row.depth as f32 * INDENT - (1.0 - fade) * 6.0;
                        let y = rect.center().y;
                        let open = self.opened(row);
                        let state = match open || row.kids.is_empty() {
                            true => git.state(&row.path),
                            false => strongest(git.state(&row.path), row.kids.iter().filter_map(|p| git.state(p))),
                        };
                        let dimmed = if cut.iter().any(|c| row.path.starts_with(c)) { 0.45 } else { 1.0 };
                        let color = ui::with_alpha(state_color(theme, state), fade * dimmed);
                        let severity = row.kids.iter().filter(|_| !open).chain([&row.path]).filter_map(|p| crate::lsp::worst(&self.problems, p)).min();
                        let tint = ui::with_alpha(name_color(theme, severity, state), fade * dimmed);
                        let dim = ui::with_alpha(theme.text_dim, fade * dimmed);
                        if row.is_dir || !row.kids.is_empty() {
                            let busy = ui::anim(ui, id.with("loading"), open && self.loading.contains(&row.path) && !self.children.contains_key(&row.path));
                            ui::caret(&painter, pos2(x, y), ui::anim(ui, id.with("caret"), open), ui::with_alpha(dim, 1.0 - busy));
                            if busy > 0.0 {
                                ui::spinner(ui, pos2(x, y), 4.0, ui::with_alpha(theme.text_dim, busy * fade * dimmed));
                            }
                        }
                        let (icon, icon_color) = match (row.is_dir, open) {
                            (true, true) => (icons::FOLDER_OPEN, ui::with_alpha(theme.accent, fade * 0.85 * dimmed)),
                            (true, false) => (icons::FOLDER, ui::with_alpha(theme.accent, fade * 0.85 * dimmed)),
                            _ => file_icon(&row.name, theme),
                        };
                        let icon_color = if row.is_dir { icon_color } else { ui::with_alpha(icon_color, fade * dimmed) };
                        let kind = match (row.is_dir, open) {
                            _ if row.depth == 0 && self.root.is_none() => match open {
                                true => crate::icon_theme::Kind::RootOpen,
                                false => crate::icon_theme::Kind::Root,
                            },
                            (true, true) => crate::icon_theme::Kind::FolderOpen,
                            (true, false) => crate::icon_theme::Kind::Folder,
                            _ => crate::icon_theme::Kind::File,
                        };
                        if !crate::icon_theme::paint(&painter, pos2(x + 17.0, y), 16.0, &row.name, kind, fade * dimmed) {
                            painter.text(pos2(x + 10.0, y), Align2::LEFT_CENTER, icon, FontId::proportional(ui::LARGE), icon_color);
                        }

                        if row.editing && interactive {
                            if let Some(edit) = &mut self.edit {
                                let field = Rect::from_min_max(pos2(x + 30.0, rect.top() + 1.0), pos2(rect.right() - 6.0, rect.bottom() - 1.0));
                                let out = ui.put(
                                    field,
                                    egui::TextEdit::singleline(&mut edit.text)
                                        .id(Id::new("explorer_edit"))
                                        .font(FontId::proportional(ui::BODY))
                                        .margin(egui::Margin::symmetric(4, 1)),
                                );
                                cancel = !edit.focus && !out.has_focus();
                                if edit.focus {
                                    out.request_focus();
                                    edit.focus = false;
                                } else if out.lost_focus() {
                                    commit = ui.input(|i| i.key_pressed(Key::Enter));
                                }
                            }
                            continue;
                        }

                        let badge = state_badge(state);
                        let left = x + 31.0;
                        let galley = ui::elide(ui, &row.name, FontId::proportional(ui::BODY), tint, rect.right() - if badge.is_empty() { 12.0 } else { 26.0 } - left);
                        let at = |index: usize| left + galley.pos_from_cursor(CCursor::new(index)).min.x;
                        let mut spans_x: Vec<(f32, f32)> = vec![];
                        let mut start = 0;
                        for part in row.chain.iter().map(|p| file_name(p).chars().count()) {
                            spans_x.push((at(start), at(start + part)));
                            start += part + 1;
                        }
                        for (p, (a, b)) in row.chain.iter().zip(&spans_x) {
                            if self.sel.cursor.as_ref() == Some(p) && *p != row.path {
                                let mark = Rect::from_min_max(pos2(*a - 2.0, y - 8.0), pos2(*b + 2.0, y + 8.0));
                                painter.rect_filled(mark, 3, ui::with_alpha(theme.accent, 0.25 * fade));
                            }
                        }
                        for &index in &row.hits {
                            let mark = Rect::from_min_max(pos2(at(index), y - 8.0), pos2(at(index + 1), y + 8.0));
                            painter.rect_filled(mark, 2, ui::with_alpha(theme.accent, 0.35 * fade));
                        }
                        let name = Rect::from_min_size(pos2(left, y - galley.size().y / 2.0), galley.size());
                        if interactive {
                            ui::elided_tip(ui, name, &galley, &row.name);
                        }
                        painter.galley(name.min, galley, tint);
                        if row.is_dir && !badge.is_empty() {
                            painter.circle_filled(pos2(rect.right() - 14.0, y), 3.0, ui::with_alpha(color, 0.8));
                        } else if !badge.is_empty() {
                            painter.text(pos2(rect.right() - 14.0, y), Align2::CENTER_CENTER, badge, FontId::proportional(ui::NOTE), color);
                        }

                        if !interactive { continue; }
                        let hit = |px: Option<Pos2>| -> PathBuf {
                            let Some(px) = px else { return row.path.clone() };
                            row.chain.iter().zip(&spans_x).find(|(_, (_, b))| px.x <= *b + 4.0).map_or(row.path.clone(), |(p, _)| p.clone())
                        };
                        if resp.drag_started() {
                            bg.request_focus();
                            let hit = hit(resp.interact_pointer_pos());
                            if !self.sel.contains(&hit) {
                                self.sel.set(hit);
                            }
                            self.drag = Some(ops::top_level(&self.sel.paths));
                        }
                        if resp.double_clicked() && !row.is_dir {
                            cmds.push(Command::KeepEditor);
                        }
                        if resp.clicked() {
                            bg.request_focus();
                            let hit = hit(resp.interact_pointer_pos());
                            let modifiers = ui.input(|i| i.modifiers);
                            *action = Some(if modifiers.command {
                                Action::Pick(hit)
                            } else if modifiers.shift {
                                Action::Extend(hit)
                            } else if hit != row.path {
                                Action::Select(hit)
                            } else if row.is_dir || !row.kids.is_empty() && resp.interact_pointer_pos().is_some_and(|p| p.x < x + 8.0) {
                                Action::Toggle(row.path.clone())
                            } else {
                                Action::Open(row.path.clone())
                            });
                        }
                        if resp.secondary_clicked() {
                            let hit = hit(resp.interact_pointer_pos());
                            if !self.sel.contains(&hit) {
                                self.sel.set(hit);
                            }
                        }
                        resp.context_menu(|ui| {
                            let target = self.sel.cursor.clone().filter(|c| row.chain.contains(c)).unwrap_or_else(|| row.path.clone());
                            self.menu(ui, Some(&target), action)
                        });
                    }
                }
                ui.set_min_height(bottom);
            });
        });
        self.rows = live;
        self.animation = animation;
        if commit {
            self.commit_edit(cmds);
        } else if cancel {
            self.edit = None;
            self.error = None;
            self.dirty = true;
        }
        if self.filter.open && !self.collapsed {
            self.filter_box(ui, theme, area, action);
        }
        if !files.is_empty() {
            *action = Some(Action::Import(files, over_dir.clone().unwrap_or_else(|| root.to_path_buf())));
        }
        self.drag_state(ui, theme, area, pointer, over_row, over_dir, action);
    }
}
