use crate::command::{self, Binding};
use crate::theme::Theme;
use crate::ui;
use eframe::egui::{self, CornerRadius, FontId, Id, KeyboardShortcut, LayerId, Order, Rect, Stroke, StrokeKind, pos2, vec2};
use serde_json::{Map, Value};

const HOLD: f64 = 2.0;
const FADE: f64 = 0.35;
const KEYS: usize = 8;

#[derive(Default)]
pub struct Screencast {
    pub on: bool,
    keys: Vec<KeyboardShortcut>,
    command: Option<&'static str>,
    at: f64,
}

fn hit(shortcut: &KeyboardShortcut, pressed: &KeyboardShortcut) -> bool {
    shortcut.logical_key == pressed.logical_key && pressed.modifiers.matches_logically(shortcut.modifiers)
}

// the command a key press runs: the two-key chord it completes, else a single-key binding.
// Plain typing and cursor keys are bound too, so a single key only counts with Ctrl, Alt or as a function key.
fn label(bindings: &[Binding], context: &Map<String, Value>, before: Option<&KeyboardShortcut>, key: &KeyboardShortcut) -> Option<&'static str> {
    let live = || bindings.iter().filter(|b| b.active(context));
    let m = key.modifiers;
    let name = key.logical_key.name();
    let shortcut = m.ctrl || m.alt || m.command || m.mac_cmd || (name.len() > 1 && name.starts_with('F') && name[1..].bytes().all(|b| b.is_ascii_digit()));
    before
        .and_then(|first| live().find(|b| hit(&b.shortcut, first) && b.chord.as_ref().is_some_and(|c| hit(c, key))))
        .or_else(|| live().find(|b| shortcut && b.chord.is_none() && hit(&b.shortcut, key)))
        .map(|b| b.command.label())
}

impl Screencast {
    pub fn frame(&mut self, ctx: &egui::Context, theme: &Theme) {
        if !self.on {
            return;
        }
        let now = ctx.input(|i| i.time);
        let pressed: Vec<KeyboardShortcut> = ctx.input(|i| {
            let keys = i.events.iter().filter_map(|event| match event {
                egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some(KeyboardShortcut::new(*modifiers, *key)),
                _ => None,
            });
            keys.collect()
        });
        if !pressed.is_empty() {
            let (bindings, context) = (command::bindings(), command::context());
            for key in pressed {
                if now - self.at > HOLD {
                    self.keys.clear();
                }
                self.command = label(&bindings, &context, self.keys.last(), &key);
                self.keys.push(key);
                let extra = self.keys.len().saturating_sub(KEYS);
                self.keys.drain(..extra);
                self.at = now;
            }
        }
        let age = now - self.at;
        if self.keys.is_empty() || age > HOLD + FADE {
            self.keys.clear();
            return;
        }
        let wait = if age < HOLD { HOLD - age } else { 0.03 };
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        let alpha = (1.0 - (age - HOLD) / FADE).clamp(0.0, 1.0) as f32;
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::new("screencast")));
        let text = self.keys.iter().map(|k| ctx.format_shortcut(k)).collect::<Vec<_>>().join("   ");
        let keys = painter.layout_no_wrap(text, FontId::proportional(26.0), ui::with_alpha(theme.text, alpha));
        let command = self.command.map(|c| painter.layout_no_wrap(c.to_owned(), FontId::proportional(ui::LARGE), ui::with_alpha(theme.accent, alpha)));
        let (below, wide) = command.as_ref().map_or((0.0, 0.0), |c| (c.size().y + 6.0, c.size().x));
        let size = vec2(keys.size().x.max(wide) + 48.0, keys.size().y + below + 28.0);
        let screen = ctx.content_rect();
        let rect = Rect::from_center_size(pos2(screen.center().x, screen.bottom() - 96.0 - size.y / 2.0), size);
        painter.rect(rect, CornerRadius::same(10), ui::with_alpha(theme.raised, 0.94 * alpha), Stroke::new(1.0, ui::with_alpha(theme.accent, 0.6 * alpha)), StrokeKind::Inside);
        let top = rect.top() + 14.0;
        painter.galley(pos2(rect.center().x - keys.size().x / 2.0, top), keys.clone(), theme.text);
        if let Some(command) = command {
            painter.galley(pos2(rect.center().x - command.size().x / 2.0, top + keys.size().y + 6.0), command, theme.accent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use eframe::egui::{Event, Key, Modifiers, RawInput};

    fn press(ctx: &egui::Context, cast: &mut Screencast, time: f64, modifiers: Modifiers, key: Key) {
        // egui marks a press as a repeat while the key is still down, so each press comes with its release
        let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        let input = RawInput { time: Some(time), events: vec![event(true), event(false)], focused: true, ..Default::default() };
        ctx.run_ui(input, |ui| cast.frame(ui.ctx(), &Theme::dark())).textures_delta.clear();
    }

    #[test]
    fn shows_keys_and_the_command_they_run() {
        let ctx = egui::Context::default();
        let bindings = command::bindings();
        let of = |command: Command| bindings.iter().find(|b| b.command == command).cloned().unwrap();
        let (file, zen) = (of(Command::GoToFile), of(Command::ToggleZenMode));

        let mut cast = Screencast::default();
        press(&ctx, &mut cast, 1.0, file.shortcut.modifiers, file.shortcut.logical_key);
        assert!(cast.keys.is_empty(), "nothing is recorded while the mode is off");

        cast.on = true;
        press(&ctx, &mut cast, 1.0, file.shortcut.modifiers, file.shortcut.logical_key);
        assert_eq!((cast.keys.len(), cast.command), (1, Some(Command::GoToFile.label())));
        press(&ctx, &mut cast, 1.2, Modifiers::NONE, Key::A);
        assert_eq!((cast.keys.len(), cast.command), (2, None), "typing shows the key but no command");

        press(&ctx, &mut cast, 5.0, zen.shortcut.modifiers, zen.shortcut.logical_key);
        assert_eq!(cast.keys.len(), 1, "keys older than the hold time are dropped");
        let second = zen.chord.unwrap();
        press(&ctx, &mut cast, 5.3, second.modifiers, second.logical_key);
        assert_eq!((cast.keys.len(), cast.command), (2, Some(Command::ToggleZenMode.label())));

        ctx.run_ui(RawInput { time: Some(9.0), ..Default::default() }, |ui| cast.frame(ui.ctx(), &Theme::dark())).textures_delta.clear();
        assert!(cast.keys.is_empty(), "the overlay goes away on its own");
    }
}
