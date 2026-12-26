use super::buffer::{After, Document, Kind};
use super::highlight::Highlighter;
use super::{Editors, Sel};
use crate::command::Command;
use crate::settings::Settings;
use ropey::Rope;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const LIST: &str = include_str!("../../assets/en_US.txt");
const TERMS: &str = include_str!("../../assets/software-terms.txt");
const MAX_LINE: usize = 2000;
const MIN_LETTERS: usize = 4;
const MAX_SUGGESTIONS: usize = 5;
const MAX_WORD: usize = 32;
const PLAIN: [&str; 2] = ["txt", "text"];

type Marks = Arc<Vec<(usize, usize)>>;

static USER: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn user_path() -> PathBuf {
    crate::settings::dir().join("dictionary.txt")
}

pub fn prepare_user_file() -> PathBuf {
    let path = user_path();
    if !path.exists() {
        let made = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, ""));
        if let Err(error) = made {
            crate::ui::notify(format!("Could not create {}: {error}", path.display()));
        }
    }
    path
}

pub fn reload() {
    *USER.lock().unwrap() = None;
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

fn normal(word: &str) -> String {
    word.replace('\u{2019}', "'").to_lowercase()
}

fn read_user(path: &Path) -> HashSet<String> {
    match std::fs::read_to_string(path) {
        Ok(text) => text.lines().map(|line| normal(line.trim())).filter(|word| !word.is_empty()).collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => HashSet::new(),
        Err(error) => {
            crate::ui::notify(format!("Could not read {}: {error}", path.display()));
            HashSet::new()
        }
    }
}

fn user_has(word: &str) -> bool {
    USER.lock().unwrap().get_or_insert_with(|| read_user(&user_path())).contains(word)
}

pub fn add(word: &str) -> bool {
    let word = word.trim().replace('\u{2019}', "'");
    if word.is_empty() || !word.chars().all(|c| c.is_alphabetic() || c == '\'') {
        crate::ui::notify_info("Only a single word can be added to the dictionary.");
        return false;
    }
    let path = user_path();
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let lead = if existing.is_empty() || existing.ends_with('\n') { "" } else { "\n" };
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
        use std::io::Write;
        std::fs::OpenOptions::new().create(true).append(true).open(&path)?.write_all(format!("{lead}{word}\n").as_bytes())
    });
    if let Err(error) = written {
        crate::ui::notify(format!("Could not add {word} to {}: {error}", path.display()));
        return false;
    }
    USER.lock().unwrap().get_or_insert_with(|| read_user(&path)).insert(normal(&word));
    GENERATION.fetch_add(1, Ordering::Relaxed);
    true
}

pub fn remove(word: &str) -> bool {
    let path = user_path();
    let gone = normal(word);
    let text = match std::fs::read_to_string(&path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            crate::ui::notify(format!("Could not read {}: {error}", path.display()));
            return false;
        }
        text => text.unwrap_or_default(),
    };
    let kept: String = text.split_inclusive('\n').filter(|line| normal(line.trim()) != gone).collect();
    if kept.len() == text.len() {
        let why = if known(&gone) { "comes from Halo's built-in word list, not from your dictionary" } else { "is not in your dictionary" };
        crate::ui::notify_info(format!("\"{word}\" {why}."));
        return false;
    }
    if let Err(error) = std::fs::write(&path, kept) {
        crate::ui::notify(format!("Could not remove {word} from {}: {error}", path.display()));
        return false;
    }
    reload();
    true
}

fn lower_bound(list: &str, key: &str) -> usize {
    let bytes = list.as_bytes();
    let (mut lo, mut hi) = (0, bytes.len());
    while lo < hi {
        let mid = (lo + hi) / 2;
        let start = bytes[..mid].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let end = bytes[mid..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| mid + i);
        if &bytes[start..end] < key.as_bytes() {
            lo = end + 1;
        } else {
            hi = start;
        }
    }
    lo.min(bytes.len())
}

fn listed(list: &str, word: &str) -> bool {
    list[lower_bound(list, word)..].lines().next() == Some(word)
}

fn known(word: &str) -> bool {
    let has = |word: &str| listed(LIST, word) || listed(TERMS, word) || user_has(word);
    has(word) || word.strip_suffix("'s").is_some_and(has)
}

fn skipped(text: &str) -> Vec<Range<usize>> {
    let mut out = vec![];
    let ticks: Vec<usize> = text.match_indices('`').map(|(at, _)| at).collect();
    out.extend(ticks.as_chunks::<2>().0.iter().map(|pair| pair[0]..pair[1] + 1));
    let mut start = None;
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (start, c.is_whitespace()) {
            (None, false) => start = Some(at),
            (Some(from), true) => {
                start = None;
                let chunk = &text[from..at];
                let sides = |at: usize| chunk[..at].chars().next_back().is_some_and(char::is_alphanumeric) && chunk[at + 1..].chars().next().is_some_and(char::is_alphanumeric);
                let scheme = chunk.find("://").map(|i| chunk[..i].trim_end_matches(char::is_alphabetic).len());
                let url = scheme.or_else(|| chunk.find("www.")).or_else(|| chunk.find("mailto:"));
                let mail = chunk.match_indices('@').any(|(at, _)| sides(at));
                let slashes = chunk.matches(['/', '\\']).count();
                let path = slashes > 0 && (slashes > 1 || chunk.contains('.') || chunk.starts_with(['~', '.']));
                match url {
                    Some(url) => out.push(from + url..at),
                    None if mail || path => out.push(from..at),
                    None => {}
                }
            }
            _ => {}
        }
    }
    let mut from = 0;
    while let Some(open) = text[from..].find('{').map(|i| from + i) {
        let Some(close) = text[open..].find('}').map(|i| open + i).filter(|close| close - open <= 40 && !text[open..*close].contains(char::is_whitespace)) else {
            from = open + 1;
            continue;
        };
        out.push(open..close + 1);
        from = close + 1;
    }
    out
}

fn split(text: &str, raw: Range<usize>, out: &mut Vec<Range<usize>>) {
    let word = &text[raw.clone()];
    if word.chars().any(|c| c.is_ascii_digit()) {
        return;
    }
    let chars: Vec<(usize, char)> = word.char_indices().collect();
    let mut from = 0;
    for (i, &(at, c)) in chars.iter().enumerate().skip(1) {
        let before = chars[i - 1].1;
        let acronym = before.is_uppercase() && c.is_uppercase() && chars.get(i + 1).is_some_and(|next| next.1.is_lowercase());
        if (before.is_lowercase() && c.is_uppercase()) || acronym {
            out.push(raw.start + from..raw.start + at);
            from = at;
        }
    }
    out.push(raw.start + from..raw.end);
    out.retain(|piece| {
        let piece = &text[piece.clone()];
        piece.chars().filter(|c| c.is_alphabetic()).count() >= MIN_LETTERS && piece.chars().any(char::is_lowercase)
    });
}

pub fn tokens(text: &str) -> Vec<Range<usize>> {
    let skip = skipped(text);
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let (mut out, mut raw, mut i) = (vec![], None, 0);
    while i < chars.len() {
        let (at, c) = chars[i];
        i += 1;
        let ended = |raw: &mut Option<usize>, out: &mut Vec<Range<usize>>| {
            if let Some(from) = raw.take() {
                split(text, from..at, out);
            }
        };
        if skip.iter().any(|r| r.contains(&at)) {
            ended(&mut raw, &mut out);
        } else if c == '\\' {
            ended(&mut raw, &mut out);
            if let Some(&(_, letter)) = chars.get(i).filter(|e| e.1.is_alphabetic()) {
                i += 1;
                if matches!(letter, 'x' | 'u' | 'U') {
                    while chars.get(i).is_some_and(|e| e.1.is_ascii_hexdigit() || e.1 == '{' || e.1 == '}') {
                        i += 1;
                    }
                }
            }
        } else if c.is_alphanumeric() || (matches!(c, '\'' | '\u{2019}') && raw.is_some() && chars.get(i).is_some_and(|e| e.1.is_alphabetic())) {
            raw.get_or_insert(at);
        } else {
            ended(&mut raw, &mut out);
        }
    }
    if let Some(from) = raw {
        split(text, from..text.len(), &mut out);
    }
    out
}

pub fn misspelled(text: &str, prose: &[Range<usize>]) -> Vec<(usize, usize)> {
    if text.len() > MAX_LINE || prose.is_empty() {
        return vec![];
    }
    tokens(text)
        .into_iter()
        .filter(|t| prose.iter().any(|p| p.start <= t.start && t.end <= p.end))
        .filter(|t| !known(&normal(&text[t.clone()])))
        .map(|t| (text[..t.start].chars().count(), text[..t.end].chars().count()))
        .collect()
}

fn distance(a: &[char], b: &[char]) -> usize {
    const LIMIT: usize = 2;
    let (n, m) = (a.len(), b.len());
    let mut d = [[0usize; MAX_WORD + 2]; MAX_WORD + 2];
    for (i, row) in d.iter_mut().enumerate().take(n + 1) {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate().take(m + 1) {
        *cell = j;
    }
    for i in 1..=n {
        let mut best = usize::MAX;
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut here = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                here = here.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = here;
            best = best.min(here);
        }
        if best > LIMIT {
            return LIMIT + 1;
        }
    }
    d[n][m]
}

pub fn suggest(word: &str) -> Vec<String> {
    let typed = normal(word);
    let letters: Vec<char> = typed.chars().collect();
    let Some(&first) = letters.first().filter(|_| letters.len() <= MAX_WORD) else { return vec![] };
    let key = |c: char| c.to_string();
    let from = lower_bound(LIST, &key(first));
    let to = char::from_u32(first as u32 + 1).map_or(LIST.len(), |next| lower_bound(LIST, &key(next)));
    let mut found: Vec<(usize, usize, String)> = vec![];
    let mut other = Vec::with_capacity(MAX_WORD);
    for candidate in LIST[from..to].lines() {
        other.clear();
        other.extend(candidate.chars());
        if other.len().abs_diff(letters.len()) > 2 || other.len() > MAX_WORD || candidate == typed {
            continue;
        }
        let d = distance(&letters, &other);
        if d <= 2 {
            found.push((d, other.len().abs_diff(letters.len()), candidate.to_owned()));
        }
    }
    if letters.len() > 1 {
        let mut swapped = letters.clone();
        swapped.swap(0, 1);
        let swapped: String = swapped.into_iter().collect();
        if swapped != typed && listed(LIST, &swapped) && !found.iter().any(|f| f.2 == swapped) {
            found.push((1, 0, swapped));
        }
    }
    let mut sorted = letters.clone();
    sorted.sort_unstable();
    let anagram = |w: &str| {
        let mut chars: Vec<char> = w.chars().collect();
        chars.sort_unstable();
        chars == sorted
    };
    found.sort_by_cached_key(|(d, diff, w)| (*d, *diff, !anagram(w), w.clone()));
    let capital = word.chars().next().is_some_and(char::is_uppercase);
    found
        .into_iter()
        .take(MAX_SUGGESTIONS)
        .map(|(.., w)| {
            let mut chars = w.chars();
            match chars.next() {
                Some(c) if capital => c.to_uppercase().chain(chars).collect(),
                _ => w,
            }
        })
        .collect()
}

fn hover_text(word: &str) -> String {
    let found = suggest(word);
    let tail = if found.is_empty() { "No suggestions.".to_owned() } else { format!("Suggestions: {}", found.iter().map(|s| format!("`{s}`")).collect::<Vec<_>>().join(", ")) };
    format!("Unknown word `{word}`.\n\n{tail}")
}

fn front_matter_end(rope: &Rope) -> Option<usize> {
    let is = |line: usize, marks: &[&str]| rope.get_line(line).is_some_and(|l| marks.contains(&l.to_string().trim_end()));
    if !is(0, &["---"]) {
        return None;
    }
    (1..rope.len_lines().min(200)).find(|line| is(*line, &["---", "..."]))
}

pub fn plain(language: &str, path: Option<&Path>) -> bool {
    language == "Plain Text" && path.is_none_or(|p| p.extension().is_none_or(|e| PLAIN.iter().any(|x| e.eq_ignore_ascii_case(x))))
}

#[derive(Default)]
pub struct Cache {
    key: (u64, u64),
    lines: HashMap<usize, Marks>,
}

impl Cache {
    pub fn ensure(&mut self, buf: &Document, hl: &Highlighter, lines: Range<usize>, plain: bool) {
        let key = (buf.version, GENERATION.load(Ordering::Relaxed));
        if std::mem::replace(&mut self.key, key) != key {
            self.lines.clear();
        }
        let end = lines.end.min(buf.lines());
        let missing: Vec<usize> = (lines.start..end).filter(|l| !self.lines.contains_key(l)).collect();
        let front = (hl.language == "Markdown" && !missing.is_empty()).then(|| front_matter_end(&buf.rope)).flatten();
        for line in missing {
            let text = buf.line_text(line);
            let prose = match (plain, hl.prose(line)) {
                _ if front.is_some_and(|last| line <= last) => Some(vec![]),
                (true, _) => Some(std::iter::once(0..text.len()).collect()),
                (false, found) => found.map(|ranges| ranges.to_vec()),
            };
            if let Some(prose) = prose {
                self.lines.insert(line, Arc::new(misspelled(&text, &prose)));
            }
        }
        if self.lines.len() > 400 {
            self.lines.retain(|l, _| (lines.start.saturating_sub(100)..end + 100).contains(l));
        }
    }

    pub fn get(&self, line: usize) -> &[(usize, usize)] {
        self.lines.get(&line).map_or(&[], |marks| marks.as_slice())
    }

    pub fn at(&self, line: usize, column: usize) -> Option<(usize, usize)> {
        self.get(line).iter().copied().find(|(a, b)| *a <= column && column < *b)
    }

    pub fn touching(&self, line: usize, column: usize) -> Option<(usize, usize)> {
        self.get(line).iter().copied().find(|(a, b)| *a <= column && column <= *b)
    }

    pub fn hover(&self, buf: &Document, pos: usize) -> Option<(usize, usize)> {
        let line = buf.line_of(pos);
        let start = buf.line_start(line);
        self.at(line, pos - start).map(|(a, b)| (start + a, start + b))
    }
}

pub fn hover_block(buf: &Document, range: (usize, usize)) -> (u8, String) {
    (0, hover_text(&buf.text_of(range.0, range.1)))
}

impl Editors {
    pub(super) fn spell_exec(&mut self, cmd: &Command, settings: &Settings) -> bool {
        if !matches!(cmd, Command::QuickFix | Command::AddWordToDictionary | Command::RemoveWordFromDictionary) {
            return false;
        }
        let Some((g, t)) = self.active_tab() else { return false };
        let tab = &self.groups[g].tabs[t];
        let Some(doc) = self.docs.get(&tab.doc).filter(|d| d.content.is_text()) else { return false };
        match cmd {
            Command::QuickFix if settings.of(doc.buf.path.as_deref()).spell_check => self.spell_fix(g, t),
            Command::AddWordToDictionary | Command::RemoveWordFromDictionary => {
                let word = tab.sels.first().map(|sel| under_cursor(&doc.buf, sel)).unwrap_or_default();
                match cmd {
                    _ if word.is_empty() => crate::ui::notify_info("Put the cursor on a word first."),
                    Command::AddWordToDictionary => drop(add(&word)),
                    _ => drop(remove(&word)),
                }
                true
            }
            _ => false,
        }
    }

    fn spell_fix(&mut self, g: usize, t: usize) -> bool {
        let tab = &self.groups[g].tabs[t];
        let Some(doc) = self.docs.get(&tab.doc) else { return false };
        let buf = &doc.buf;
        let found = |pos: usize| {
            let line = buf.line_of(pos);
            let start = buf.line_start(line);
            doc.spell.touching(line, pos.saturating_sub(start)).map(|(a, b)| (start + a, start + b))
        };
        let Some(first) = tab.sels.first().and_then(|s| found(s.head)) else { return false };
        let word = buf.text_of(first.0, first.1);
        let mut ranges: Vec<(usize, usize)> = tab.sels.iter().filter_map(|s| found(s.head)).filter(|r| buf.text_of(r.0, r.1) == word).collect();
        ranges.sort_unstable();
        ranges.dedup();
        let mut items: Vec<(String, Value)> = suggest(&word)
            .into_iter()
            .map(|s| (format!("Change to \"{s}\""), json!({"halo.spell": "replace", "word": s, "ranges": ranges, "version": buf.version})))
            .collect();
        items.push(("Add to dictionary".into(), json!({"halo.spell": "add", "word": word})));
        let id = tab.doc;
        self.intel.show_actions(id, items);
        self.want_focus = true;
        true
    }

    pub(super) fn run_spell(&mut self, id: u64, action: &Value) {
        let word = action["word"].as_str().unwrap_or_default();
        if action["halo.spell"] == "add" {
            add(word);
            return;
        }
        let Some(doc) = self.docs.get_mut(&id).filter(|d| action["version"].as_u64() == Some(d.buf.version)) else { return };
        let edits = action["ranges"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| Some((r[0].as_u64()? as usize, r[1].as_u64()? as usize)))
            .filter(|r| r.0 <= r.1 && r.1 <= doc.buf.len())
            .map(|r| (r.0, r.1, word.to_owned()))
            .collect();
        match self.groups.iter_mut().flat_map(|group| &mut group.tabs).find(|tab| tab.doc == id) {
            Some(tab) => doc.buf.apply(&mut tab.sels, edits, Kind::Other, After::Map),
            None => doc.buf.apply(&mut vec![super::Sel::caret(0)], edits, Kind::Other, After::Map),
        };
    }
}

fn under_cursor(buf: &Document, sel: &Sel) -> String {
    let line = buf.line_of(sel.head);
    let text = if buf.line_len(line) > MAX_LINE { String::new() } else { buf.line_text(line) };
    let column = sel.head - buf.line_start(line);
    let byte = text.char_indices().nth(column).map_or(text.len(), |c| c.0);
    let part = tokens(&text).into_iter().find(|r| sel.is_empty() && r.start <= byte && byte <= r.end);
    let word = part.map(|r| text[r].to_owned()).unwrap_or_else(|| {
        let (a, b) = if sel.is_empty() { buf.word_at(sel.head) } else { (sel.start(), sel.end()) };
        buf.text_of(a, b)
    });
    word.trim_matches(|c: char| !c.is_alphabetic()).to_owned()
}

pub(super) fn menu_entry(buf: &Document, cache: &Cache, sel: &Sel) -> Option<(Command, String)> {
    let word = under_cursor(buf, sel);
    let line = buf.line_of(sel.start());
    if !word.is_empty() && user_has(&normal(&word)) {
        return Some((Command::RemoveWordFromDictionary, format!("Remove \"{word}\" from Dictionary")));
    }
    cache.touching(line, sel.start() - buf.line_start(line))?;
    Some((Command::AddWordToDictionary, format!("Add \"{word}\" to Dictionary")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    fn bad(text: &str) -> Vec<String> {
        misspelled(text, std::slice::from_ref(&(0..text.len()))).into_iter().map(|(a, b)| text.chars().skip(a).take(b - a).collect()).collect()
    }

    fn words(text: &str) -> Vec<&str> {
        tokens(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn splits_camel_snake_and_kebab_case_and_skips_what_is_not_prose() {
        assert_eq!(words("parseHttpRequest parse_http_request parse-http-request"), ["parse", "Http", "Request", "parse", "http", "request", "parse", "http", "request"]);
        assert_eq!(words("HTMLParser getXMLData"), ["Parser", "Data"]);
        assert!(words("see https://example.com/some/path and mail@example.org or src/editor/mod.rs ./relative ~/home C:\\Users\\Joe").is_empty());
        assert_eq!(words("[texts](https://example.com/a) and (www.example.com)"), ["texts"]);
        assert_eq!(words("abc ABCDEF NASA texts2 v2beta item_7 deadbeef0 0x1F4A"), ["item"]);
        assert_eq!(words("line\\nbreak and \\u{1F600} \\x41 tab\\there"), ["line", "break", "here"]);
        assert_eq!(words("format {name} and {} and %s %d {0:>5} done"), ["format", "done"]);
        assert_eq!(words("call `some_ident` now"), ["call"]);
        assert_eq!(words("don't Joe's dogs' it\u{2019}s"), ["don't", "Joe's", "dogs"]);
    }

    #[test]
    fn looks_words_up_in_the_embedded_list_including_its_ends() {
        let first = LIST.lines().next().unwrap();
        let last = LIST.lines().last().unwrap();
        assert!(listed(LIST, first) && listed(LIST, last), "{first} {last}");
        assert!(!listed(LIST, "") && !listed(LIST, "zzzzzz") && !listed(LIST, "aaaaaaaaaaaa"));
        let tiny = "alpha\nbeta\ngamma\n";
        assert!(["alpha", "beta", "gamma"].iter().all(|w| listed(tiny, w)));
        assert!(["alph", "alphas", "betb", "gammb", "", "a", "z"].iter().all(|w| !listed(tiny, w)));
        assert!(known("hello") && known("walked") && known("john's") && known("don't") && !known("recieve") && !known("hellx"));
        assert!(known("london") && known("config"));
        assert!(TERMS.lines().all(|w| listed(TERMS, w)) && known("mutex") && known("serde") && known("structs"));
    }

    #[test]
    fn flags_unknown_words_and_ignores_short_caps_digits_and_possessives() {
        assert_eq!(bad("This sentense has a mispelled wrod and teh cat's toy"), ["sentense", "mispelled", "wrod"]);
        assert_eq!(bad("Londn NASA ok id x86 recieve2 the-quick brown_foxx"), ["Londn", "foxx"]);
        assert_eq!(bad("camelCasedWordz and snake_cased_wordz"), ["Wordz", "wordz"]);
        assert_eq!(misspelled("wrod wrod", std::slice::from_ref(&(5..9))), [(5, 9)]);
        assert_eq!(misspelled("éééé wrod", std::slice::from_ref(&(0..20))), [(0, 4), (5, 9)]);
    }

    #[test]
    fn suggests_close_words_ranked_and_fast() {
        let started = std::time::Instant::now();
        let first = suggest("recieve");
        let all: Vec<Vec<String>> = ["wrod", "teh", "mispelled", "sentense", "Sentense"].iter().map(|w| suggest(w)).collect();
        assert!(started.elapsed() < std::time::Duration::from_millis(50 * 6), "{:?}", started.elapsed());
        assert_eq!(first.first().map(String::as_str), Some("receive"));
        assert!(all[0].contains(&"word".to_owned()) && all[0].len() <= MAX_SUGGESTIONS);
        assert_eq!(all[1].first().map(String::as_str), Some("the"));
        assert_eq!(all[2].first().map(String::as_str), Some("misspelled"));
        assert_eq!(all[3].first().map(String::as_str), Some("sentence"));
        assert!(all[4].iter().all(|s| s.starts_with(|c: char| c.is_uppercase())) && all[4].first().map(String::as_str) == Some("Sentence"));
        assert!(suggest("").is_empty() && suggest(&"x".repeat(60)).is_empty());
    }

    #[test]
    fn user_dictionary_is_read_appended_and_changes_the_generation() {
        let before = GENERATION.load(Ordering::Relaxed);
        assert!(add("Zzqxwordle") && add("zzqxsecondish"));
        assert!(GENERATION.load(Ordering::Relaxed) >= before + 2);
        assert!(known("zzqxwordle") && known("zzqxsecondish") && known("zzqxwordle's"));
        assert!(bad("Zzqxwordle zzqxsecondish").is_empty());
        let text = std::fs::read_to_string(user_path()).unwrap();
        assert!(text.lines().any(|l| l == "Zzqxwordle") && text.ends_with("zzqxsecondish\n"));
        std::fs::write(user_path(), "zzqxthirdly").unwrap();
        reload();
        assert!(known("zzqxthirdly") && !known("zzqxwordle"));
        assert!(add("zzqxfourthly"));
        assert_eq!(std::fs::read_to_string(user_path()).unwrap(), "zzqxthirdly\nzzqxfourthly\n");
        std::fs::write(user_path(), "zzqxthirdly\r\nZzqxfourthly\r\nzzqxfourthly\nzzqxlast").unwrap();
        reload();
        assert!(remove("Zzqxfourthly") && !known("zzqxfourthly") && known("zzqxthirdly"));
        assert_eq!(std::fs::read_to_string(user_path()).unwrap(), "zzqxthirdly\r\nzzqxlast");
        assert!(!remove("zzqxfourthly") && !remove("hello") && known("hello"));

        let buf = Document::from_text("let aZzqxlast = zzqxnope;\n", "t".into());
        assert_eq!(under_cursor(&buf, &Sel::caret(7)), "Zzqxlast");
        assert_eq!(menu_entry(&buf, &Cache::default(), &Sel::caret(7)).map(|e| e.0), Some(Command::RemoveWordFromDictionary));
        assert_eq!(menu_entry(&buf, &Cache::default(), &Sel::caret(18)), None);
        let flagged = Cache { lines: HashMap::from([(0, Arc::new(vec![(16, 24)]))]), ..Default::default() };
        assert_eq!(menu_entry(&buf, &flagged, &Sel::caret(18)), Some((Command::AddWordToDictionary, "Add \"zzqxnope\" to Dictionary".into())));
        std::fs::remove_file(user_path()).unwrap();
        reload();
        assert!(!add("two words") && !add("") && !add("no1"));
    }

    fn checked(name: &str, text: &str) -> Vec<(usize, Vec<String>)> {
        let rope = Rope::from_str(text);
        let mut hl = Highlighter::new(Some(Path::new(name)), &rope);
        hl.set_spell(true);
        assert!(hl.ensure(&rope, 0..rope.len_lines(), &crate::theme::Theme::dark(), std::time::Duration::MAX));
        let buf = Document::from_text(text, name.into());
        let mut cache = Cache::default();
        cache.ensure(&buf, &hl, 0..buf.lines(), plain(&hl.language, Some(Path::new(name))));
        (0..buf.lines())
            .filter(|l| !cache.get(*l).is_empty())
            .map(|l| (l, cache.get(l).iter().map(|(a, b)| buf.line_text(l).chars().skip(*a).take(b - a).collect()).collect()))
            .collect()
    }

    #[test]
    fn markdown_skips_code_links_html_and_front_matter() {
        let text = "---\ntitle: Fronty matterz\n---\n# A headin wrod\nSome prosee with `codee span` and [link texxt](http://exampel.com/pathh) end.\n\n```rust\nlet bogusname = \"fencedd\";\n```\n\n<div clas=\"qwerty\">html wordz</div>\n\n    indentedd code\n\nLast linee here.\n";
        let found = checked("a.md", text);
        let lines: Vec<usize> = found.iter().map(|f| f.0).collect();
        assert!(found.contains(&(3, vec!["headin".into(), "wrod".into()])), "{found:?}");
        assert!(found.contains(&(4, vec!["prosee".into(), "texxt".into()])), "{found:?}");
        assert!(found.contains(&(10, vec!["wordz".into()])), "{found:?}");
        assert!(found.contains(&(14, vec!["linee".into()])), "{found:?}");
        assert!(lines.iter().all(|l| ![0, 1, 2, 6, 7, 8, 12].contains(l)), "{found:?}");
    }

    #[test]
    fn code_files_check_only_comments_and_strings() {
        let text = "fn mispeled_name() {\n    let valuee = \"a strng with typpo\\n and wrod\"; // a commnt here\n    /* block\n       commentt */\n    let raw = r\"raw strnig\";\n}\n";
        let found = checked("a.rs", text);
        assert_eq!(
            found,
            vec![
                (1, vec!["strng".into(), "typpo".into(), "wrod".into(), "commnt".into()]),
                (3, vec!["commentt".into()]),
                (4, vec!["strnig".into()]),
            ],
            "{found:?}"
        );
    }

    #[test]
    fn plain_text_is_checked_whole_and_other_unknown_files_are_not() {
        assert_eq!(checked("notes.txt", "A plain sentense.\nfn mispeled() {}\n"), vec![(0, vec!["sentense".into()]), (1, vec!["mispeled".into()])]);
        assert!(plain("Plain Text", None) && !plain("Plain Text", Some(Path::new("Makefile.lock"))) && !plain("Rust", Some(Path::new("a.txt"))));
    }

    #[test]
    fn a_misspelling_is_not_a_problem_and_quick_fix_offers_suggestions_and_replaces_every_cursor() {
        let (ctx, settings) = (egui::Context::default(), Settings::default());
        let mut editors = Editors::new();
        editors.exec(&Command::NewFile, &settings, &ctx);
        let frame = |editors: &mut Editors, events: Vec<egui::Event>, t: f64| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))), events, focused: true, time: Some(t), ..Default::default() };
            ctx.run_ui(input, |ui| editors.ui(ui, &crate::theme::Theme::dark(), &settings, &crate::git::Git::new(), &mut vec![])).textures_delta.clear();
        };
        frame(&mut editors, vec![], 1.0);
        frame(&mut editors, vec![], 1.0);
        frame(&mut editors, vec![egui::Event::Paste("a wrod here\nand wrod there\n".into())], 1.0);
        frame(&mut editors, vec![], 1.5);
        let id = editors.groups[0].tabs[0].doc;
        assert_eq!(editors.docs[&id].spell.get(0), &[(2, 6)]);
        assert_eq!(editors.docs[&id].spell.get(1), &[(4, 8)]);
        assert_eq!(editors.lsp.counts(), (0, 0));
        assert_eq!(hover_block(&editors.docs[&id].buf, (2, 6)).1.lines().next(), Some("Unknown word `wrod`."));
        assert!(hover_block(&editors.docs[&id].buf, (2, 6)).1.contains("`word`"));

        editors.groups[0].tabs[0].sels = vec![Sel::caret(4), Sel::caret(17)];
        assert!(editors.spell_exec(&Command::QuickFix, &settings));
        let items = editors.intel.action_items().map(|a| a.iter().map(|i| i.0.clone()).collect::<Vec<_>>()).unwrap();
        assert!(items.len() >= 2 && items.len() <= MAX_SUGGESTIONS + 1 && items.contains(&"Change to \"word\"".to_owned()) && items.last().unwrap() == "Add to dictionary", "{items:?}");
        let pick = editors.intel.action_items().unwrap().iter().find(|i| i.0 == "Change to \"word\"").unwrap().1.clone();
        editors.run_spell(id, &pick);
        assert_eq!(editors.docs[&id].buf.text_of(0, editors.docs[&id].buf.len()), "a word here\nand word there\n");
        let buf = &mut editors.docs.get_mut(&id).unwrap().buf;
        let tab = &mut editors.groups[0].tabs[0];
        assert!(buf.undo(&mut tab.sels));
        assert_eq!(buf.text_of(0, buf.len()), "a wrod here\nand wrod there\n");

        editors.groups[0].tabs[0].sels = vec![Sel::caret(0)];
        frame(&mut editors, vec![], 2.0);
        assert!(!editors.spell_exec(&Command::QuickFix, &settings));
    }
}
