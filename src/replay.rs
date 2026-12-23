use eframe::egui::{pos2, vec2, Context, Event, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, TouchPhase};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq)]
pub enum Step {
    Move(Pos2),
    Button(PointerButton, bool),
    Wheel(f32),
    Key(Key, Modifiers),
    Mods(Modifiers),
    Text(String),
    Run(String),
}

pub struct Replay {
    steps: VecDeque<(Duration, Step)>,
    start: Option<Instant>,
    base: Option<f64>,
    pos: Pos2,
    mods: Modifiers,
}

fn mods(words: &[&str]) -> Modifiers {
    let has = |name| words.contains(&name);
    Modifiers { alt: has("alt"), ctrl: has("ctrl"), shift: has("shift"), mac_cmd: false, command: has("ctrl") }
}

pub fn parse(text: &str) -> VecDeque<(Duration, Step)> {
    let mut at = Duration::ZERO;
    let mut steps = VecDeque::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(wait) = words.first().and_then(|w| w.parse().ok()) else { continue };
        let num = |i: usize| words.get(i).and_then(|w| w.parse::<f32>().ok());
        let step = match (words.get(1).copied(), num(2), num(3)) {
            (Some("move"), Some(x), Some(y)) => Step::Move(pos2(x, y)),
            (Some("down"), ..) => Step::Button(PointerButton::Primary, true),
            (Some("up"), ..) => Step::Button(PointerButton::Primary, false),
            (Some("rdown"), ..) => Step::Button(PointerButton::Secondary, true),
            (Some("rup"), ..) => Step::Button(PointerButton::Secondary, false),
            (Some("wheel"), Some(y), _) => Step::Wheel(y),
            (Some("mods"), ..) => Step::Mods(mods(&words[2..])),
            (Some("text"), ..) => Step::Text(line.split_once("text ").map_or(String::new(), |(_, rest)| rest.to_owned())),
            (Some("run"), ..) if words.len() > 2 => Step::Run(words[2].to_owned()),
            (Some("key"), ..) => match words.get(2).and_then(|name| Key::from_name(name)) {
                Some(key) => Step::Key(key, mods(&words[3..])),
                None => continue,
            },
            _ => continue,
        };
        at += Duration::from_millis(wait);
        steps.push_back((at, step));
    }
    steps
}

impl Replay {
    pub fn load() -> Option<Self> {
        std::env::var_os("HALO_COMMANDS")?;
        let text = std::fs::read_to_string(std::env::var_os("HALO_EVENTS")?).ok()?;
        Some(Self { steps: parse(&text), start: None, base: None, pos: Pos2::ZERO, mods: Modifiers::NONE })
    }

    pub fn feed(&mut self, ctx: &Context, input: &mut RawInput) -> Vec<String> {
        let elapsed = self.start.get_or_insert_with(Instant::now).elapsed();
        let base = *self.base.get_or_insert(input.time.unwrap_or(0.0));
        let mut run = vec![];
        let mut clock = self.steps.front().map_or(elapsed, |(at, _)| elapsed.min(*at));
        while self.steps.front().is_some_and(|(at, _)| *at <= elapsed) {
            let Some((at, step)) = self.steps.pop_front() else { break };
            clock = at;
            let modifiers = self.mods;
            match step {
                Step::Move(pos) => {
                    self.pos = pos;
                    input.events.push(Event::PointerMoved(pos));
                }
                Step::Button(button, pressed) => {
                    input.events.push(Event::PointerButton { pos: self.pos, button, pressed, modifiers });
                    break;
                }
                Step::Wheel(y) => input.events.push(Event::MouseWheel { unit: MouseWheelUnit::Line, delta: vec2(0.0, y), phase: TouchPhase::Move, modifiers }),
                Step::Mods(held) => {
                    self.mods = held;
                    input.events.push(Event::ModifiersChanged(held));
                }
                Step::Text(text) => input.events.push(Event::Text(text)),
                Step::Run(id) => run.push(id),
                Step::Key(key, modifiers) => {
                    input.events.push(Event::ModifiersChanged(modifiers));
                    for pressed in [true, false] {
                        input.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
                    }
                    input.events.push(Event::ModifiersChanged(self.mods));
                    break;
                }
            }
        }
        input.time = Some(base + clock.as_secs_f64());
        if let Some((at, _)) = self.steps.front() {
            ctx.request_repaint_after(at.saturating_sub(elapsed));
        }
        run
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_becomes_timed_steps_and_bad_lines_are_skipped() {
        let steps = parse("100 move 10 20.5\n50 down\n0 up\nnonsense\n5 key K ctrl shift\n5 key Nope\n10 text a b\n1 run showHover\n1 wheel -3\n1 mods ctrl");
        let ms = |n| Duration::from_millis(n);
        let ctrl_shift = Modifiers { ctrl: true, command: true, shift: true, ..Default::default() };
        assert_eq!(steps[0], (ms(100), Step::Move(pos2(10.0, 20.5))));
        assert_eq!((&steps[1], &steps[2]), (&(ms(150), Step::Button(PointerButton::Primary, true)), &(ms(150), Step::Button(PointerButton::Primary, false))));
        assert_eq!(steps[3], (ms(155), Step::Key(Key::K, ctrl_shift)));
        assert_eq!(steps[4], (ms(165), Step::Text("a b".into())));
        assert_eq!(steps[5], (ms(166), Step::Run("showHover".into())));
        assert_eq!(steps[6], (ms(167), Step::Wheel(-3.0)));
        assert_eq!(steps[7], (ms(168), Step::Mods(Modifiers { ctrl: true, command: true, ..Default::default() })));
        assert_eq!(steps.len(), 8);
    }

    #[test]
    fn due_steps_become_events_and_later_ones_wait() {
        let ctx = Context::default();
        let mut replay = Replay { steps: parse("0 move 5 6\n200 down\n0 run toggleAi\n50 up\n60000 down"), start: Instant::now().checked_sub(Duration::from_secs(1)), base: None, pos: Pos2::ZERO, mods: Modifiers::NONE };
        let mut input = RawInput { time: Some(7.0), ..Default::default() };
        assert!(replay.feed(&ctx, &mut input).is_empty());
        assert!(matches!(input.events[..], [Event::PointerMoved(p), Event::PointerButton { pos, pressed: true, .. }] if p == pos2(5.0, 6.0) && pos == p));
        assert_eq!((replay.steps.len(), input.time), (3, Some(7.2)));
        let mut next = RawInput { time: Some(99.0), ..Default::default() };
        assert_eq!(replay.feed(&ctx, &mut next), ["toggleAi"]);
        assert!(matches!(next.events[..], [Event::PointerButton { pressed: false, .. }]));
        assert_eq!((replay.steps.len(), next.time), (1, Some(7.25)));
    }
}
