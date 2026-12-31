use std::time::{Duration, Instant};

pub const QUIET: Duration = Duration::from_secs(3);
const WORK: Duration = Duration::from_secs(2);
const ECHO: Duration = Duration::from_secs(1);
const TAIL: usize = 24;
const QUESTIONS: [&str; 9] =
    ["do you want", "would you like to", "(y/n)", "[y/n]", "allow once", "allow execution", "enter to select", "enter to confirm", "waiting for your"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    Done,
    Answer,
    Ended,
}

impl Badge {
    pub fn text(self) -> &'static str {
        match self {
            Badge::Done => "finished",
            Badge::Answer => "needs your answer",
            Badge::Ended => "ended",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Signs {
    pub written: u64,
    pub bells: u64,
    pub typed: Option<Instant>,
    pub entered: bool,
    pub alive: bool,
}

#[derive(Default)]
pub struct Watch {
    written: u64,
    bells: u64,
    run: Option<(Instant, Instant)>,
    alive: bool,
}

impl Watch {
    pub fn working(&self) -> bool {
        self.run.is_some()
    }

    pub fn step(&mut self, now: Instant, signs: Signs, screen: impl FnOnce() -> String) -> Option<Badge> {
        let wrote = std::mem::replace(&mut self.written, signs.written) != signs.written;
        let rang = std::mem::replace(&mut self.bells, signs.bells) != signs.bells;
        let ended = std::mem::replace(&mut self.alive, signs.alive) && !signs.alive;
        if !signs.alive {
            self.run = None;
            return (ended && signs.entered).then_some(Badge::Ended);
        }
        if wrote && signs.entered {
            let echo = signs.typed.is_some_and(|t| now.saturating_duration_since(t) < ECHO);
            match &mut self.run {
                Some((_, last)) => *last = now,
                None if !echo => self.run = Some((now, now)),
                None => {}
            }
        }
        let (since, last) = self.run?;
        if !rang && now.saturating_duration_since(last) < QUIET {
            return None;
        }
        self.run = None;
        (rang || last.saturating_duration_since(since) >= WORK).then(|| if asks(&screen()) { Badge::Answer } else { Badge::Done })
    }
}

pub fn asks(screen: &str) -> bool {
    let lines: Vec<&str> = screen.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(TAIL)..].iter().any(|line| {
        let text = line.trim_matches(|c: char| c.is_whitespace() || "│┃║|".contains(c));
        let choice = text.strip_prefix(['❯', '›', '●', '▸']).map(str::trim_start).and_then(|rest| rest.split_once('.'));
        let lower = text.to_lowercase();
        choice.is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) || QUESTIONS.iter().any(|q| lower.contains(q))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    fn drive(watch: &mut Watch, start: Instant, from: u64, to: u64, signs: &mut Signs, writes: bool) -> Vec<(u64, Badge)> {
        (from..to).step_by(500).filter_map(|ms| {
            signs.written += writes as u64;
            watch.step(at(start, ms), *signs, String::new).map(|b| (ms, b))
        }).collect()
    }

    #[test]
    fn tells_when_work_stops_but_not_for_typing_starting_or_short_redraws() {
        let start = Instant::now();
        let mut watch = Watch::default();
        let mut signs = Signs { written: 0, bells: 0, typed: None, entered: false, alive: true };
        assert!(drive(&mut watch, start, 0, 6000, &mut signs, true).is_empty());
        assert!(drive(&mut watch, start, 6000, 12_000, &mut signs, false).is_empty());

        (signs.entered, signs.typed) = (true, Some(at(start, 12_000)));
        assert!(drive(&mut watch, start, 12_000, 20_000, &mut signs, true).is_empty() && watch.working());
        assert_eq!(drive(&mut watch, start, 20_000, 30_000, &mut signs, false), [(22_500, Badge::Done)]);
        assert!(drive(&mut watch, start, 30_000, 31_000, &mut signs, true).is_empty());
        assert!(drive(&mut watch, start, 31_000, 40_000, &mut signs, false).is_empty());

        for ms in (40_000..46_000).step_by(500) {
            signs.typed = Some(at(start, ms));
            assert!(drive(&mut watch, start, ms, ms + 1, &mut signs, true).is_empty());
        }
        assert!(drive(&mut watch, start, 46_000, 52_000, &mut signs, false).is_empty());
    }

    #[test]
    fn a_bell_and_an_exit_tell_at_once() {
        let start = Instant::now();
        let mut watch = Watch::default();
        let mut signs = Signs { written: 1, bells: 0, typed: None, entered: true, alive: true };
        assert_eq!(watch.step(start, signs, String::new), None);
        (signs.bells, signs.written) = (1, 2);
        assert_eq!(watch.step(at(start, 200), signs, || "Do you want to proceed?\n❯ 1. Yes".into()), Some(Badge::Answer));
        assert_eq!(watch.step(at(start, 9000), signs, String::new), None);
        signs.alive = false;
        assert_eq!(watch.step(at(start, 9100), signs, String::new), Some(Badge::Ended));
        assert_eq!(watch.step(at(start, 9200), signs, String::new), None);
    }

    #[test]
    fn reads_questions_from_the_end_of_the_screen() {
        assert!(asks("Edit file\n│ ❯ 1. Yes      │\n│   2. No       │\n"));
        assert!(asks("› 1. Yes, proceed (y)\n  2. No\n\n"));
        assert!(asks("Continue? [Y/n]"));
        assert!(!asks("Done. Renamed 3 files.\n❯ \n"));
        assert!(!asks("❯ version 1.2 is out"));
        assert!(!asks(&format!("Do you want this?\n{}", "line\n".repeat(30))));
    }
}
