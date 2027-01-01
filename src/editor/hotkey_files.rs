use super::Editors;
use crate::command::{self, Command};
use crate::theme::Theme;
use crate::ui::{self, icons};
use crate::util::file_name;
use eframe::egui::{self, Align2, EventFilter, FontId, Id, Key, Modifiers, Rect, Sense, Ui, pos2, vec2};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const SLOTS: usize = 9;
const ROW: f32 = 32.0;
const BUTTON: f32 = 24.0;

pub type Saved = BTreeMap<PathBuf, Vec<PathBuf>>;

#[derive(Default)]
pub struct HotkeyFiles {
    files: Vec<PathBuf>,
    folder: PathBuf,
    open: Option<usize>,
}

enum Act {
    Open(usize),
    Move(usize, usize),
    Remove(usize),
    Pin(PathBuf),
}

impl HotkeyFiles {
    pub fn store(&self, saved: &mut Saved) {
        match self.files.is_empty() {
            true => saved.remove(&self.folder),
            false => saved.insert(self.folder.clone(), self.files.clone()),
        };
    }

    pub fn restore(&mut self, saved: &Saved, folder: Option<PathBuf>) {
        self.folder = folder.unwrap_or_default();
        self.files = saved.get(&self.folder).cloned().unwrap_or_default();
        self.files.truncate(SLOTS);
        self.open = None;
    }

    pub fn path_changed(&mut self, old: &Path, new: Option<&Path>) {
        self.files.retain_mut(|file| {
            let Ok(rest) = file.strip_prefix(old) else { return true };
            let Some(new) = new else { return false };
            *file = if rest.as_os_str().is_empty() { new.to_path_buf() } else { new.join(rest) };
            true
        });
    }

    fn pin(&mut self, path: &Path) -> Result<(usize, bool), String> {
        if let Some(at) = self.files.iter().position(|f| f == path) {
            return Ok((at, false));
        }
        if self.files.len() >= SLOTS {
            return Err(format!("All {SLOTS} file hotkeys are in use. Remove a file with File Hotkeys: Edit List... first."));
        }
        self.files.push(path.to_path_buf());
        Ok((self.files.len() - 1, true))
    }

    fn shift(&mut self, from: usize, to: usize) {
        if from < self.files.len() && to < self.files.len() {
            let file = self.files.remove(from);
            self.files.insert(to, file);
            self.open = self.open.map(|_| to);
        }
    }
}

fn key(ctx: &egui::Context, slot: usize) -> String {
    command::shortcut_text(ctx, &Command::OpenHotkeyFile(slot as u8 + 1)).unwrap_or_else(|| format!("{}", slot + 1))
}

impl Editors {
    pub(super) fn hotkey_exec(&mut self, cmd: &Command, ctx: &egui::Context) -> bool {
        match cmd {
            Command::PinFileToHotkey => match self.active_path() {
                Some(path) => self.pin_to_hotkey(&path, ctx),
                None => ui::notify_info("Open a saved file to pin it to a hotkey."),
            },
            Command::EditHotkeyFiles => self.hotkey_files.open = Some(0),
            Command::OpenHotkeyFile(slot) => self.open_hotkey_file(usize::from(*slot).saturating_sub(1), ctx),
            _ => return false,
        }
        true
    }

    fn pin_to_hotkey(&mut self, path: &Path, ctx: &egui::Context) {
        match self.hotkey_files.pin(path) {
            Ok((slot, fresh)) => ui::notify_info(format!("{} is {} {}.", file_name(path), if fresh { "now on" } else { "already on" }, key(ctx, slot))),
            Err(message) => ui::notify(message),
        }
    }

    fn open_hotkey_file(&mut self, slot: usize, ctx: &egui::Context) {
        let Some(path) = self.hotkey_files.files.get(slot).cloned() else {
            return ui::notify_info(format!("No file is on {} yet. File Hotkeys: Pin Current File adds one.", key(ctx, slot)));
        };
        if self.find_doc(&path).is_none() && !path.is_file() {
            return ui::notify(format!("{} was not found. Remove it with File Hotkeys: Edit List...", path.display()));
        }
        if self.active_path().as_deref() != Some(&path) {
            self.remember();
        }
        self.open_kept(&path);
        self.want_focus = true;
    }

    pub(super) fn hotkey_dialog(&mut self, ui: &Ui, theme: &Theme) {
        let Some(picked) = self.hotkey_files.open else { return };
        let count = self.hotkey_files.files.len();
        let mut picked = picked.min(count.saturating_sub(1));
        let current = self.active_path();
        let folder = self.hotkey_files.folder.clone();
        let (mut act, mut done) = (None, false);
        let modal = ui::modal(ui.ctx(), "hotkey_files", ui::Enter::Widget, |ui, _| {
            ui::outline(ui);
            ui.set_width(440.0);
            ui.heading("File hotkeys");
            ui.add_space(8.0);
            let list = Id::new("hotkey_files_list");
            if count == 0 {
                ui.label(egui::RichText::new("No files are pinned in this folder yet.").color(theme.text_dim));
            } else {
                let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW * count as f32), Sense::hover());
                ui.interact(area, list, Sense::focusable_noninteractive());
                if ui.memory(|m| m.focused().is_none()) {
                    ui.memory_mut(|m| m.request_focus(list));
                }
                if ui.memory(|m| m.has_focus(list)) {
                    ui.memory_mut(|m| m.set_focus_lock_filter(list, EventFilter { vertical_arrows: true, ..Default::default() }));
                    let pressed = |m, k| ui.input_mut(|i| i.consume_key(m, k));
                    if pressed(Modifiers::ALT, Key::ArrowUp) && picked > 0 {
                        act = Some(Act::Move(picked, picked - 1));
                    } else if pressed(Modifiers::ALT, Key::ArrowDown) && picked + 1 < count {
                        act = Some(Act::Move(picked, picked + 1));
                    } else if pressed(Modifiers::NONE, Key::ArrowUp) {
                        picked = picked.saturating_sub(1);
                    } else if pressed(Modifiers::NONE, Key::ArrowDown) {
                        picked = (picked + 1).min(count - 1);
                    } else if pressed(Modifiers::NONE, Key::Delete) {
                        act = Some(Act::Remove(picked));
                    } else if pressed(Modifiers::NONE, Key::Enter) {
                        act = Some(Act::Open(picked));
                    }
                }
                for (slot, path) in self.hotkey_files.files.iter().enumerate() {
                    let row = Rect::from_min_size(area.min + vec2(0.0, slot as f32 * ROW), vec2(area.width(), ROW));
                    let label = file_name(path);
                    let resp = ui.interact(row, list.with(slot), Sense::click());
                    ui::list_item(ui, &resp, &label, slot == picked, (slot, count));
                    ui::row_bg(ui, theme, row, resp.id, resp.hovered() || ui.rect_contains_pointer(row), slot == picked);
                    if resp.clicked() {
                        act = Some(Act::Open(slot));
                    }
                    let keys = ui::fit(ui, pos2(row.left() + 12.0, row.center().y), Align2::LEFT_CENTER, &key(ui.ctx(), slot), FontId::proportional(ui::NOTE), theme.text_dim, 72.0);
                    let left = keys.right().max(row.left() + 56.0) + 12.0;
                    let buttons = row.right() - 12.0 - BUTTON * 3.0;
                    let drawn = ui::fit(ui, pos2(left, row.center().y), Align2::LEFT_CENTER, &label, FontId::proportional(ui::BODY), theme.text, (buttons - left - 12.0) * 0.65);
                    let dir = path.parent().unwrap_or(path);
                    let dir = dir.strip_prefix(&folder).unwrap_or(dir).to_string_lossy();
                    ui::fit(ui, pos2(drawn.right() + 8.0, row.center().y), Align2::LEFT_CENTER, &dir, FontId::proportional(ui::NOTE), theme.text_dim, buttons - drawn.right() - 20.0);
                    let actions = [
                        (icons::ARROW_UP, "Move up", slot > 0, Act::Move(slot, slot.saturating_sub(1))),
                        (icons::ARROW_DOWN, "Move down", slot + 1 < count, Act::Move(slot, slot + 1)),
                        (icons::X, "Remove from hotkeys", true, Act::Remove(slot)),
                    ];
                    let place = Rect::from_min_size(pos2(buttons, row.center().y - BUTTON / 2.0), vec2(BUTTON * 3.0, BUTTON));
                    let mut inner = ui.new_child(egui::UiBuilder::new().id_salt(("hotkey_row", slot)).max_rect(place).layout(egui::Layout::left_to_right(egui::Align::Center)));
                    inner.spacing_mut().item_spacing.x = 0.0;
                    for (icon, tip, on, what) in actions {
                        let button = inner.add_enabled_ui(on, |ui| ui::icon_button(ui, theme, icon, BUTTON, false, tip)).inner;
                        if button.clicked() {
                            act = Some(what);
                        }
                    }
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let free = current.as_ref().filter(|p| count < SLOTS && !self.hotkey_files.files.contains(p));
                if ui.add_enabled(free.is_some(), egui::Button::new("Pin current file")).clicked() {
                    act = free.cloned().map(Act::Pin);
                }
                done = ui.button("Close").clicked();
            });
        });
        done |= modal.should_close();
        self.hotkey_files.open = Some(picked);
        match act {
            Some(Act::Move(from, to)) => self.hotkey_files.shift(from, to),
            Some(Act::Remove(slot)) => drop(self.hotkey_files.files.remove(slot)),
            Some(Act::Pin(path)) => self.hotkey_files.files.push(path),
            Some(Act::Open(slot)) => {
                self.open_hotkey_file(slot, ui.ctx());
                done = true;
            }
            None => {}
        }
        if done {
            self.hotkey_files.open = None;
            self.want_focus = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn files_are_pinned_opened_reordered_and_kept_per_folder() {
        let dir = std::env::temp_dir().join(format!("halo_hotkeys_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [a, b, gone] = ["a.txt", "b.txt", "gone.txt"].map(|f| dir.join(f));
        std::fs::write(&a, "x").unwrap();
        std::fs::write(&b, "x").unwrap();
        let (ctx, settings) = (egui::Context::default(), Settings::default());
        let mut editors = Editors::new();
        let mut saved = Saved::new();
        editors.hotkey_files.restore(&saved, Some(dir.clone()));
        editors.exec(&Command::PinFileToHotkey, &settings, &ctx);
        assert!(editors.hotkey_files.files.is_empty());
        for path in [&a, &b, &a] {
            editors.open_kept(path);
            editors.exec(&Command::PinFileToHotkey, &settings, &ctx);
        }
        assert_eq!(editors.hotkey_files.files, [a.clone(), b.clone()]);
        editors.exec(&Command::OpenHotkeyFile(2), &settings, &ctx);
        assert_eq!(editors.active_path(), Some(b.clone()));
        editors.hotkey_files.shift(1, 0);
        editors.exec(&Command::OpenHotkeyFile(2), &settings, &ctx);
        assert_eq!(editors.active_path(), Some(a.clone()));
        editors.exec(&Command::OpenHotkeyFile(9), &settings, &ctx);
        assert_eq!(editors.active_path(), Some(a.clone()));
        editors.hotkey_files.path_changed(&a, Some(&gone));
        editors.exec(&Command::OpenHotkeyFile(2), &settings, &ctx);
        assert_eq!(editors.open_paths().len(), 2);
        editors.hotkey_files.store(&mut saved);
        editors.hotkey_files.restore(&saved, None);
        assert!(editors.hotkey_files.files.is_empty());
        editors.hotkey_files.restore(&saved, Some(dir.clone()));
        assert_eq!(editors.hotkey_files.files, [b.clone(), gone]);
        editors.hotkey_files.path_changed(&dir, None);
        editors.hotkey_files.store(&mut saved);
        assert!(saved.is_empty());
        for i in 0..SLOTS {
            editors.hotkey_files.pin(&dir.join(i.to_string())).unwrap();
        }
        assert!(editors.hotkey_files.pin(&a).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
