use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, NamedColor, Processor, StdSyncHandler};
use crate::editor::Editors;
use crate::settings::{Settings, ShellProfile};
use crate::terminal::BottomPanel;
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub const MARKER: &str = "History restored";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Panel(usize, usize),
    Editor(usize, usize),
}

impl Default for Place {
    fn default() -> Self {
        Place::Panel(0, 0)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Saved {
    pub id: u64,
    pub place: Place,
    pub active: bool,
    pub profile: Option<ShellProfile>,
    pub launched: Option<String>,
    pub cwd: Option<PathBuf>,
    pub label: Option<String>,
    pub title: String,
    pub color: Option<usize>,
    pub recent: Vec<String>,
    pub text: String,
    pub host: Option<String>,
}

static ARMED: AtomicBool = AtomicBool::new(false);
static WRITTEN: Mutex<Option<HashMap<PathBuf, String>>> = Mutex::new(None);

fn base() -> PathBuf {
    crate::settings::dir().join("terminals")
}

pub fn folder_dir(base: &Path, folder: Option<&Path>) -> PathBuf {
    let hash = |f: &Path| f.to_string_lossy().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    base.join(folder.map_or("none".to_owned(), |f| format!("{:016x}", hash(f))))
}

pub fn collect(panel: &BottomPanel, editors: &Editors, limit: usize) -> Vec<Saved> {
    let mut all = panel.persisted(limit);
    for (g, t, active, terminal) in editors.terminal_tabs().into_iter().filter(|tab| panel.owns(tab.3)) {
        all.extend(terminal.persist(limit).map(|saved| Saved { place: Place::Editor(g, t), active, ..saved }));
    }
    all
}

pub fn write_all(dir: &Path, saved: &[Saved]) {
    let mut written = WRITTEN.lock().unwrap();
    let written = written.get_or_insert_default();
    if !saved.is_empty() && let Err(error) = std::fs::create_dir_all(dir) {
        return crate::output::log("Terminal", format!("Terminal sessions could not be saved in {}: {error}", dir.display()));
    }
    for (index, item) in saved.iter().enumerate() {
        let (path, text) = (dir.join(format!("{index}.json")), serde_json::to_string(item).unwrap_or_default());
        if written.get(&path) != Some(&text) {
            match crate::settings::replace(&path, &text) {
                Ok(()) => drop(written.insert(path, text)),
                Err(error) => crate::output::log("Terminal", format!("{} could not be written: {error}", path.display())),
            }
        }
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let index = entry.path().file_stem().and_then(|s| s.to_str()?.parse::<usize>().ok());
        if index.is_none_or(|i| i >= saved.len()) {
            written.remove(&entry.path());
            let _ = std::fs::remove_file(entry.path());
        }
    }
    if saved.is_empty() {
        let _ = std::fs::remove_dir(dir);
    }
}

pub fn save_in(base: &Path, panel: &BottomPanel, editors: &Editors, settings: &Settings, folder: Option<&Path>) {
    let saved = match settings.terminal_persistent_sessions {
        true => collect(panel, editors, settings.terminal_persistent_scrollback),
        false => vec![],
    };
    write_all(&folder_dir(base, folder), &saved);
}

pub fn read_all(dir: &Path) -> Vec<Saved> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json"));
    let mut all: Vec<Saved> = files.filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()).collect();
    all.sort_by_key(|s| s.place);
    all
}

pub fn clean(base: &Path, age: Duration) {
    for dir in std::fs::read_dir(base).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let newest = std::fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()?.modified().ok()).max();
        if newest.is_none_or(|time| time.elapsed().is_ok_and(|elapsed| elapsed > age)) {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

pub fn keep_alive(settings: &Settings) -> Option<usize> {
    (settings.terminal_keep_alive && settings.terminal_persistent_sessions).then_some(settings.terminal_persistent_scrollback)
}

pub fn restore_in(base: &Path, panel: &mut BottomPanel, editors: &mut Editors, settings: &Settings, folder: Option<&Path>, ctx: &egui::Context) {
    ARMED.store(true, Ordering::Relaxed);
    clean(base, Duration::from_secs(30 * 86400));
    let dir = folder_dir(base, folder);
    let mut saved = if settings.terminal_persistent_sessions { read_all(&dir) } else { vec![] };
    let kept: Vec<&str> = saved.iter().filter(|_| keep_alive(settings).is_some()).filter_map(|s| s.host.as_deref()).collect();
    crate::termhost::reap(&dir.join("hosts"), &kept);
    panel.hosts = Some(dir.join("hosts"));
    if !settings.terminal_persistent_sessions {
        return;
    }
    let here: Vec<u64> = panel.terminals_of_folder().chain(editors.terminal_tabs().iter().filter(|tab| panel.owns(tab.3)).map(|tab| tab.3.id)).collect();
    saved.retain(|s| !here.contains(&s.id));
    for (place, active, terminal) in panel.revive(&saved, settings, folder, ctx) {
        if let Place::Editor(g, t) = place {
            editors.insert_terminal((g, t), active, terminal);
        }
    }
}

pub fn restore(panel: &mut BottomPanel, editors: &mut Editors, settings: &Settings, folder: Option<&Path>, ctx: &egui::Context) {
    restore_in(&base(), panel, editors, settings, folder, ctx);
}

pub fn save(panel: &BottomPanel, editors: &Editors, settings: &Settings, folder: Option<&Path>) {
    if ARMED.load(Ordering::Relaxed) {
        save_in(&base(), panel, editors, settings, folder);
    }
}

const STYLES: [(Flags, u8); 7] =
    [(Flags::BOLD, 1), (Flags::DIM, 2), (Flags::ITALIC, 3), (Flags::UNDERLINE, 4), (Flags::INVERSE, 7), (Flags::HIDDEN, 8), (Flags::STRIKEOUT, 9)];

fn push_color(out: &mut String, color: Color, base: u8) {
    match color {
        Color::Named(name) if (name as usize) < 8 => *out += &format!(";{}", base + name as u8),
        Color::Named(name) if (name as usize) < 16 => *out += &format!(";{}", base + 52 + name as u8),
        Color::Indexed(i) => *out += &format!(";{};5;{i}", base + 8),
        Color::Spec(rgb) => *out += &format!(";{};2;{};{};{}", base + 8, rgb.r, rgb.g, rgb.b),
        Color::Named(_) => {}
    }
}

fn style(cell: &Cell) -> (Color, Color, Flags) {
    let mask = STYLES.iter().fold(Flags::empty(), |all, (flag, _)| all | *flag);
    (cell.fg, cell.bg, cell.flags & mask)
}

fn sgr((fg, bg, flags): (Color, Color, Flags)) -> String {
    let mut out = "\x1b[0".to_owned();
    for (_, code) in STYLES.iter().filter(|(flag, _)| flags.contains(*flag)) {
        out += &format!(";{code}");
    }
    push_color(&mut out, fg, 30);
    push_color(&mut out, bg, 40);
    out + "m"
}

fn blank(cell: &Cell) -> bool {
    matches!(cell.c, ' ' | '\t') && cell.bg == Color::Named(NamedColor::Background) && !cell.flags.intersects(Flags::INVERSE | Flags::ALL_UNDERLINES | Flags::STRIKEOUT)
}

pub fn serialize<T: EventListener>(term: &mut Term<T>, limit: usize) -> String {
    if term.mode().contains(TermMode::ALT_SCREEN) {
        let (alt, selection) = (term.grid().clone(), term.selection.take());
        term.swap_alt();
        let text = serialize(term, limit);
        term.swap_alt();
        *term.grid_mut() = alt;
        term.selection = selection;
        return text;
    }
    let (top, last, grid) = (term.topmost_line().0, term.last_column().0, term.grid());
    let empty = |line: i32| (0..=last).all(|c| blank(&grid[Line(line)][Column(c)]));
    let mut bottom = term.bottommost_line().0;
    while bottom >= top && empty(bottom) {
        bottom -= 1;
    }
    let mut first = top.max(bottom + 1 - limit as i32);
    while first <= bottom && empty(first) {
        first += 1;
    }
    lines(term, first, bottom, true)
}

pub fn lines<T: EventListener>(term: &Term<T>, first: i32, bottom: i32, newline: bool) -> String {
    let (last, grid) = (term.last_column().0, term.grid());
    let plain = (Color::Named(NamedColor::Foreground), Color::Named(NamedColor::Background), Flags::empty());
    let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
    let (mut out, mut current) = (String::new(), plain);
    for line in first..=bottom {
        let row = &grid[Line(line)];
        let wrapped = line < bottom && row[Column(last)].flags.contains(Flags::WRAPLINE);
        let end = if wrapped { last + 1 } else { (0..=last).rev().find(|&c| !blank(&row[Column(c)])).map_or(0, |c| c + 1) };
        for cell in (0..end).map(|c| &row[Column(c)]).filter(|cell| !cell.flags.intersects(spacer)) {
            if style(cell) != current {
                current = style(cell);
                out += &sgr(current);
            }
            out.push(if cell.c == '\t' { ' ' } else { cell.c });
            out.extend(cell.zerowidth().into_iter().flatten());
        }
        if !wrapped && (newline || line < bottom) {
            out += "\r\n";
        }
    }
    if current != plain {
        out += "\x1b[0m";
    }
    out
}

pub fn print<T: EventListener>(term: &mut Term<T>, text: &str) {
    Processor::<StdSyncHandler>::default().advance(term, text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::index::{Point, Side};
    use alacritty_terminal::selection::{Selection, SelectionType};
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Rgb;

    struct Size(usize, usize);

    impl Dimensions for Size {
        fn total_lines(&self) -> usize {
            self.0
        }

        fn screen_lines(&self) -> usize {
            self.0
        }

        fn columns(&self) -> usize {
            self.1
        }
    }

    fn term(text: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config { scrolling_history: 200, ..Default::default() }, &Size(5, 10), VoidListener);
        print(&mut term, text);
        term
    }

    fn find(term: &Term<VoidListener>, c: char) -> Cell {
        let (top, bottom) = (term.topmost_line().0, term.bottommost_line().0);
        let cells = (top..=bottom).flat_map(|l| (0..term.columns()).map(move |col| (l, col)));
        cells.map(|(l, col)| term.grid()[Line(l)][Column(col)].clone()).find(|cell| cell.c == c).unwrap()
    }

    #[test]
    fn a_tab_keeps_the_columns_after_it() {
        let mut original = term("a\tb\r\n\x1b[2;1Hxx\x1b[2;1H\ty\r\nend\t\r\n");
        assert_eq!(serialize(&mut original, 1000), "a       b\r\nxx      y\r\nend\r\n");
    }

    #[test]
    fn keeps_colours_wide_characters_and_wrapped_lines() {
        let mut original = term("\x1b[31mred\x1b[0m plain\r\n\x1b[1;38;5;200mX\x1b[48;2;1;2;3m漢字\x1b[0mq\u{301}\r\nabcdefghijKLM\r\n\x1b[7m zz \x1b[0m\r\n1\r\n2\r\n3\r\n");
        let text = serialize(&mut original, 1000);
        assert!(text.starts_with("\x1b[0;31mred\x1b[0m plain\r\n"), "{text:?}");
        assert!(text.contains("abcdefghijKLM\r\n"));
        let mut restored = term(&text);
        assert_eq!(serialize(&mut restored, 1000), text);
        let wide = find(&restored, '漢');
        assert!(wide.flags.contains(Flags::WIDE_CHAR | Flags::BOLD));
        assert_eq!((wide.fg, wide.bg), (Color::Indexed(200), Color::Spec(Rgb { r: 1, g: 2, b: 3 })));
        assert_eq!(find(&restored, 'q').zerowidth(), Some(&['\u{301}'][..]));
        assert!(find(&restored, 'z').flags.contains(Flags::INVERSE));
        assert_eq!(find(&restored, 'r').fg, Color::Named(NamedColor::Red));
    }

    #[test]
    fn trims_to_the_scrollback_setting_and_skips_the_alternate_screen() {
        let lines: String = (0..50).map(|i| format!("line {i}\r\n")).collect();
        let mut long = term(&lines);
        let text = serialize(&mut long, 10);
        assert_eq!(text.lines().count(), 10);
        assert!(text.starts_with("line 40\r\n") && text.ends_with("line 49\r\n"));
        let mut full = term("normal\r\n\x1b[?1049hfullscreen");
        let text = serialize(&mut full, 1000);
        assert_eq!(text, "normal\r\n");
        assert!(full.mode().contains(TermMode::ALT_SCREEN));
        assert_eq!(find(&full, 'f').c, 'f');
        let (from, to) = ((Line(1), Column(0)), (Line(1), Column(3)));
        full.selection = Some(Selection::new(SelectionType::Simple, Point::new(from.0, from.1), Side::Left));
        full.selection.as_mut().unwrap().update(Point::new(to.0, to.1), Side::Right);
        serialize(&mut full, 1000);
        assert_eq!(full.selection_to_string().as_deref(), Some("full"));
        assert_eq!(serialize(&mut term(""), 1000), "");
    }

    #[test]
    fn writes_one_file_per_terminal_and_removes_the_rest() {
        let base = std::env::temp_dir().join(format!("halo-persist-write-{}", std::process::id()));
        let dir = folder_dir(&base, Some(Path::new(r"C:\work\halo")));
        assert_eq!(dir, folder_dir(&base, Some(Path::new(r"C:\work\halo"))));
        assert_ne!(dir, folder_dir(&base, None));
        let item = |text: &str, place| Saved { text: text.into(), place, ..Default::default() };
        write_all(&dir, &[item("a", Place::Panel(0, 0)), item("b", Place::Editor(1, 2))]);
        let back: Saved = serde_json::from_str(&std::fs::read_to_string(dir.join("1.json")).unwrap()).unwrap();
        assert_eq!((back.text.as_str(), back.place), ("b", Place::Editor(1, 2)));
        let before = std::fs::File::open(dir.join("0.json")).unwrap();
        write_all(&dir, &[item("c", Place::Panel(0, 0))]);
        assert!(std::io::read_to_string(before).unwrap().contains("\"a\""), "the old file stays whole until the new one is complete");
        assert!(!dir.join("1.json").exists() && std::fs::read_to_string(dir.join("0.json")).unwrap().contains("\"c\""));
        write_all(&dir, &[]);
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn removes_workspaces_not_opened_for_30_days() {
        let base = std::env::temp_dir().join(format!("halo-persist-clean-{}", std::process::id()));
        let (fresh, stale, empty) = (base.join("fresh"), base.join("stale"), base.join("empty"));
        for dir in [&fresh, &stale, &empty] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(fresh.join("0.json"), "{}").unwrap();
        std::fs::write(stale.join("0.json"), "{}").unwrap();
        let old = std::time::SystemTime::now() - Duration::from_secs(31 * 86400);
        std::fs::File::options().write(true).open(stale.join("0.json")).unwrap().set_modified(old).unwrap();
        clean(&base, Duration::from_secs(30 * 86400));
        assert!(fresh.join("0.json").exists() && !stale.exists() && !empty.exists());
        let _ = std::fs::remove_dir_all(base);
    }
}
