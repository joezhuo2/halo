use crate::theme::Theme;
use eframe::egui::Color32;
use ropey::Rope;
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use syntect::highlighting::{
    Color, HighlightState, Highlighter as SynHighlighter, RangedHighlightIterator, ScopeSelectors, StyleModifier,
    Theme as SynTheme, ThemeItem, ThemeSettings,
};
use syntect::parsing::{ParseState, ScopeStack, ScopeStackOp, SyntaxReference, SyntaxSet};

const STEP: usize = 64;
const MAX_LINE: usize = 2000;
const MAX_FILE: usize = 5 * 1024 * 1024;

pub type Spans = Arc<Vec<(usize, Color32)>>;

pub struct Highlighter {
    syntax: Option<&'static SyntaxReference>,
    pub language: String,
    checkpoints: Vec<Arc<State>>,
    cache: HashMap<usize, Painted>,
    old: HashMap<usize, Painted>,
    lines: usize,
    spell: bool,
    key: Option<Key>,
}

type State = (ParseState, HighlightState);

struct Painted {
    before: Arc<State>,
    after: Arc<State>,
    text: Box<str>,
    spans: Spans,
    prose: Arc<Vec<Range<usize>>>,
}

type Key = ([Color32; 15], usize, u8);

pub const TODO_TAGS: [&str; 5] = ["TODO", "FIXME", "HACK", "XXX", "BUG"];
pub const KEYWORD: u8 = 254;
pub const STRUCK: u8 = 253;
static COMMENTS: AtomicU8 = AtomicU8::new(3);

pub fn comments(todo: bool, better: bool) {
    COMMENTS.store(u8::from(todo) | u8::from(better) << 1, Ordering::Relaxed);
}

fn key(theme: &Theme) -> Key {
    let s = &theme.syntax;
    (
        [
            theme.text, s.comment, s.string, s.number, s.constant, s.keyword, s.function, s.type_name, s.punctuation, theme.added, theme.deleted, theme.error,
            theme.warning, theme.accent, theme.text_dim,
        ],
        theme.tokens.id,
        COMMENTS.load(Ordering::Relaxed),
    )
}

fn styled(c: Color32, style: u8) -> Color32 {
    Color32::from_rgba_premultiplied(c.r(), c.g(), c.b(), style)
}

fn comment_spans(text: &str, mut stack: ScopeStack, ops: &[(usize, ScopeStackOp)]) -> Vec<(usize, usize, usize)> {
    static SELECTORS: OnceLock<(ScopeSelectors, ScopeSelectors)> = OnceLock::new();
    let (comment, marker) = SELECTORS.get_or_init(|| {
        (ScopeSelectors::from_str("comment").unwrap_or_default(), ScopeSelectors::from_str("punctuation.definition.comment").unwrap_or_default())
    });
    let mut out: Vec<(usize, usize, usize)> = vec![];
    let mut add = |from: usize, to: usize, stack: &ScopeStack| {
        if from >= to || comment.does_match(stack.as_slice()).is_none() {
            return;
        }
        let mark = marker.does_match(stack.as_slice()).is_some();
        match out.last_mut() {
            Some(last) if last.2 == from => {
                if mark && last.1 == from {
                    last.1 = to;
                }
                last.2 = to;
            }
            _ => out.push((from, if mark { to } else { from }, to)),
        }
    };
    let mut at = 0;
    for (pos, op) in ops {
        add(at, *pos, &stack);
        let _ = stack.apply(op);
        at = *pos;
    }
    add(at, text.len(), &stack);
    out
}

fn prose_spans(text: &str, mut stack: ScopeStack, ops: &[(usize, ScopeStackOp)], markdown: bool) -> Vec<Range<usize>> {
    static SELECTORS: OnceLock<[ScopeSelectors; 4]> = OnceLock::new();
    let [code, code_skip, md, md_skip] = SELECTORS.get_or_init(|| {
        let parse = |s: &str| ScopeSelectors::from_str(s).unwrap_or_default();
        [
            parse("comment, string"),
            parse("constant.character.escape, constant.other.placeholder, string.regexp, meta.interpolation, meta.template.expression, source.embedded"),
            parse("text.html.markdown"),
            parse("markup.raw, markup.underline, meta.tag, text.html.basic, source, comment.block.html, constant.character.escape, meta.link.reference.def, meta.link.inet, punctuation"),
        ]
    });
    let (keep, skip) = if markdown { (md, md_skip) } else { (code, code_skip) };
    let mut out: Vec<Range<usize>> = vec![];
    let mut add = |from: usize, to: usize, stack: &ScopeStack| {
        if from >= to || keep.does_match(stack.as_slice()).is_none() || skip.does_match(stack.as_slice()).is_some() {
            return;
        }
        match out.last_mut() {
            Some(last) if last.end == from => last.end = to,
            _ => out.push(from..to),
        }
    };
    let mut at = 0;
    for (pos, op) in ops {
        add(at, *pos, &stack);
        let _ = stack.apply(op);
        at = *pos;
    }
    add(at, text.len(), &stack);
    out
}

fn tag_at(text: &str, at: usize, tags: &[&str]) -> Option<usize> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    if text[..at].chars().next_back().is_some_and(word) {
        return None;
    }
    let tag = tags.iter().find(|t| text[at..].starts_with(**t) && !text[at + t.len()..].starts_with(word))?;
    let mut end = at + tag.len();
    if let Some(close) = text[end..].strip_prefix('(').and_then(|rest| rest.find([')', '\n']).filter(|i| rest.as_bytes()[*i] == b')')) {
        end += close + 2;
    }
    Some(end + usize::from(text[end..].starts_with(':')))
}

fn decorate(text: &str, spans: Vec<(usize, Color32)>, comments: &[(usize, usize, usize)], theme: &Theme, flags: u8) -> Vec<(usize, Color32)> {
    let mut paint: Vec<(usize, usize, Color32)> = vec![];
    for &(start, body, end) in comments {
        let end = start + text[start..end].trim_end().len();
        if end <= body {
            continue;
        }
        let mut t = body + text[body..end].len() - text[body..end].trim_start().len();
        if body == start && text[t..end].starts_with('*') && text[t + 1..end].starts_with(char::is_whitespace) {
            t += 1 + text[t + 1..end].len() - text[t + 1..end].trim_start().len();
        }
        if text[start..end].starts_with("////") {
            t = start + 2;
        }
        if flags & 2 != 0 && t < end {
            let rest = &text[t..end];
            let line = if rest.starts_with("//") {
                Some(styled(theme.text_dim, STRUCK))
            } else if rest.starts_with('!') {
                Some(theme.error)
            } else if rest.starts_with('?') {
                Some(theme.accent)
            } else if rest.starts_with('*') {
                Some(theme.added)
            } else {
                tag_at(text, t, &["TODO", "FIXME"]).map(|_| theme.warning)
            };
            paint.extend(line.map(|c| (t, end, c)));
        }
        if flags & 1 != 0 {
            let tags = [TODO_TAGS.as_slice(), &["NOTE"]].concat();
            let mut at = start;
            while let Some(found) = text.get(at..end).and_then(|rest| rest.find(|c: char| c.is_ascii_uppercase())).map(|i| at + i) {
                match tag_at(text, found, &tags) {
                    Some(stop) => {
                        let c = match &text[found..found + 3] {
                            "FIX" | "BUG" => theme.error,
                            "NOT" => theme.accent,
                            _ => theme.warning,
                        };
                        paint.push((found, stop.min(end), styled(c, KEYWORD)));
                        at = stop;
                    }
                    None => at = found + text[found..].find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(text.len() - found),
                }
            }
        }
    }
    if paint.is_empty() {
        return spans;
    }
    let mut colors: Vec<Color32> = spans.iter().flat_map(|&(len, c)| std::iter::repeat_n(c, len)).collect();
    colors.resize(text.len(), theme.text);
    for (from, to, c) in paint {
        colors[from..to].fill(c);
    }
    let mut out: Vec<(usize, Color32)> = vec![];
    for c in colors {
        match out.last_mut() {
            Some(last) if last.1 == c => last.0 += 1,
            _ => out.push((1, c)),
        }
    }
    out
}

pub fn languages() -> &'static [(String, String)] {
    static LIST: OnceLock<Vec<(String, String)>> = OnceLock::new();
    LIST.get_or_init(|| {
        let mut list: Vec<(String, String)> =
            syntaxes().syntaxes().iter().filter(|s| !s.hidden).map(|s| (s.name.clone(), s.file_extensions.join(", "))).collect();
        list.sort();
        list
    })
}

static CONFIG: OnceLock<(String, BTreeMap<String, String>)> = OnceLock::new();

pub fn configure(grammars: &str, associations: &BTreeMap<String, String>) {
    let _ = CONFIG.set((grammars.to_owned(), associations.clone()));
}

pub fn warm() {
    syntaxes();
}

pub fn prime(path: &Path) {
    if let Some(syntax) = find_syntax(Some(path), "") {
        let _ = ParseState::new(syntax).parse_line("a\n", syntaxes());
    }
}

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(|| {
        let set = SyntaxSet::load_defaults_newlines();
        let Some(folder) = CONFIG.get().map(|c| Path::new(&c.0)).filter(|f| f.is_dir()) else { return set };
        let mut builder = set.into_builder();
        if let Err(error) = builder.add_from_folder(folder, true) {
            crate::ui::notify(format!("Could not load grammars from {}: {error}", folder.display()));
        }
        builder.build()
    })
}

fn color(c: Color32) -> Color {
    Color { r: c.r(), g: c.g(), b: c.b(), a: 255 }
}

fn build_theme(theme: &Theme) -> SynTheme {
    let item = |selector: &str, c: Color32| ThemeItem {
        scope: ScopeSelectors::from_str(selector).unwrap_or_default(),
        style: StyleModifier { foreground: Some(color(c)), background: None, font_style: None },
    };
    let s = &theme.syntax;
    let mut built = SynTheme {
        name: None,
        author: None,
        settings: ThemeSettings { foreground: Some(color(theme.text)), ..Default::default() },
        scopes: vec![
            item("comment, punctuation.definition.comment", s.comment),
            item("string, punctuation.definition.string", s.string),
            item("constant.numeric", s.number),
            item("constant.language, constant.character, constant.other, support.constant", s.constant),
            item("keyword, storage, entity.name.tag", s.keyword),
            item("entity.name.function, support.function, variable.function, entity.other.attribute-name", s.function),
            item(
                "entity.name.type, entity.name.class, entity.name.struct, entity.name.enum, support.type, support.class, storage.type, entity.other.inherited-class",
                s.type_name,
            ),
            item("punctuation, keyword.operator", s.punctuation),
            item("markup.heading, markup.bold", s.keyword),
            item("markup.raw, markup.inline.raw", s.string),
            item("meta.diff", s.keyword),
            item("markup.inserted", theme.added),
            item("markup.deleted", theme.deleted),
        ],
    };
    built.scopes.extend(theme.tokens.rules.iter().cloned());
    built
}

fn syn_theme(theme: &Theme) -> Arc<SynTheme> {
    static BUILT: Mutex<Option<(Key, Arc<SynTheme>)>> = Mutex::new(None);
    let mut built = BUILT.lock().unwrap();
    match &*built {
        Some((made_for, ready)) if *made_for == key(theme) => ready.clone(),
        _ => {
            let ready = Arc::new(build_theme(theme));
            *built = Some((key(theme), ready.clone()));
            ready
        }
    }
}

fn find_syntax(path: Option<&Path>, first_line: &str) -> Option<&'static SyntaxReference> {
    let set = syntaxes();
    let name = path.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    let alias = match ext.as_str() {
        "ts" | "tsx" | "jsx" | "mjs" | "cjs" => "js",
        "ino" | "h" | "hpp" | "hh" | "cc" | "cxx" | "cu" | "cuh" => "cpp",
        "jsonc" | "json5" => "json",
        "ps1" | "zsh" | "bashrc" | "env" => "sh",
        "htm" | "vue" | "svelte" => "html",
        "svg" | "csproj" | "xaml" => "xml",
        other => other,
    };
    let user = CONFIG.get().and_then(|c| c.1.get(&ext));
    user.and_then(|target| set.find_syntax_by_extension(target).or_else(|| set.find_syntax_by_name(target)))
        .or_else(|| set.find_syntax_by_extension(&name))
        .or_else(|| set.find_syntax_by_extension(&ext))
        .or_else(|| set.find_syntax_by_extension(alias))
        .or_else(|| set.find_syntax_by_first_line(first_line))
        .filter(|s| s.name != "Plain Text")
}

pub fn symbols(path: Option<&Path>, rope: &Rope) -> Vec<(usize, String)> {
    let first_line: String = rope.line(0).chars().take(200).collect();
    let Some(syntax) = find_syntax(path, &first_line).filter(|_| rope.len_bytes() <= MAX_FILE) else { return vec![] };
    let names = ScopeSelectors::from_str("entity.name - entity.name.tag").unwrap_or_default();
    let (mut parse, mut stack) = (ParseState::new(syntax), ScopeStack::new());
    let mut out = vec![];
    for (number, slice) in rope.lines().enumerate().filter(|(_, slice)| slice.len_bytes() <= MAX_LINE) {
        let text: std::borrow::Cow<str> = slice.into();
        let (mut at, mut name) = (0, String::new());
        for (pos, op) in parse.parse_line(&text, syntaxes()).unwrap_or_default() {
            if names.does_match(stack.as_slice()).is_some() {
                name.push_str(&text[at..pos]);
                name.push(' ');
            }
            let _ = stack.apply(&op);
            at = pos;
        }
        if !name.trim().is_empty() {
            out.push((number, name.split_whitespace().collect::<Vec<_>>().join(" ")));
        }
    }
    out
}

impl Highlighter {
    pub fn new(path: Option<&Path>, rope: &Rope) -> Self {
        let first_line: String = rope.line(0).chars().take(200).collect();
        let syntax = if rope.len_bytes() > MAX_FILE { None } else { find_syntax(path, &first_line) };
        Self {
            syntax,
            language: syntax.map_or("Plain Text", |s| s.name.as_str()).to_owned(),
            checkpoints: vec![],
            cache: HashMap::new(),
            old: HashMap::new(),
            lines: 0,
            spell: false,
            key: None,
        }
    }

    pub fn named(name: &str, rope: &Rope) -> Self {
        let syntax = syntaxes().find_syntax_by_name(name).filter(|s| s.name != "Plain Text" && rope.len_bytes() <= MAX_FILE);
        Self { syntax, ..Self::new(None, &Rope::new()) }.labelled()
    }

    pub fn fenced(token: &str, rope: &Rope) -> Self {
        let set = syntaxes();
        let syntax = set.find_syntax_by_token(token).filter(|s| s.name != "Plain Text" && rope.len_bytes() <= MAX_FILE);
        Self { syntax, ..Self::new(None, &Rope::new()) }.labelled()
    }

    fn labelled(mut self) -> Self {
        self.language = self.syntax.map_or("Plain Text", |s| s.name.as_str()).to_owned();
        self
    }

    pub fn invalidate(&mut self, line: usize) {
        self.checkpoints.truncate(line / STEP + 1);
        self.old.extend(self.cache.extract_if(|l, _| *l >= line));
    }

    fn clear(&mut self) {
        self.cache.clear();
        self.old.clear();
    }

    pub fn set_spell(&mut self, on: bool) {
        if std::mem::replace(&mut self.spell, on) != on {
            self.clear();
        }
    }

    pub fn prose(&self, line: usize) -> Option<&Arc<Vec<Range<usize>>>> {
        self.cache.get(&line).filter(|_| self.spell).map(|l| &l.prose)
    }

    pub fn get(&self, line: usize) -> Option<&Spans> {
        self.cache.get(&line).map(|l| &l.spans)
    }

    pub fn ensure(&mut self, rope: &Rope, lines: Range<usize>, theme: &Theme, budget: Duration) -> bool {
        let Some(syntax) = self.syntax else { return true };
        if self.key != Some(key(theme)) {
            self.checkpoints.clear();
            self.clear();
            self.key = Some(key(theme));
        }
        let end = lines.end.min(rope.len_lines());
        let missing = |l: &usize| !self.cache.contains_key(l);
        let Some((first, last)) = (lines.start..end).find(missing).zip((lines.start..end).rfind(missing)) else {
            if self.old.is_empty() {
                self.lines = rope.len_lines();
            }
            return true;
        };
        let set = syntaxes();
        let colors = syn_theme(theme);
        let highlighter = SynHighlighter::new(&colors);
        if self.checkpoints.is_empty() {
            self.checkpoints.push(Arc::new((ParseState::new(syntax), HighlightState::new(&highlighter, ScopeStack::new()))));
        }
        let index = (first / STEP).min(self.checkpoints.len() - 1);
        let (keep, shift) = (first / STEP * STEP, self.lines as isize - rope.len_lines() as isize);
        let mut now = self.checkpoints[index].clone();
        let started = Instant::now();
        for line in index * STEP..=last {
            if line.is_multiple_of(STEP) && line / STEP >= self.checkpoints.len() {
                self.checkpoints.push(now.clone());
                if started.elapsed() > budget {
                    return false;
                }
            }
            if let Some(painted) = self.cache.get(&line) {
                now = painted.after.clone();
                continue;
            }
            let slice = rope.line(line);
            let same = line.checked_add_signed(shift).and_then(|l| self.old.remove(&l)).filter(|o| o.before == now && slice == *o.text);
            if let Some(painted) = same {
                now = painted.after.clone();
                self.cache.insert(line, painted);
                continue;
            }
            let before = (line >= keep).then(|| now.clone());
            let (parse, state) = Arc::make_mut(&mut now);
            let mut kept = Box::default();
            let mut spans: Vec<(usize, Color32)> = vec![];
            let mut prose = vec![];
            if slice.len_bytes() <= MAX_LINE {
                let text: std::borrow::Cow<str> = slice.into();
                let ops = parse.parse_line(&text, set).unwrap_or_default();
                if self.spell {
                    prose = prose_spans(&text, state.path.clone(), &ops, syntax.name == "Markdown");
                }
                let flags = self.key.map_or(0, |k| k.2);
                let comments = if flags != 0 { comment_spans(&text, state.path.clone(), &ops) } else { vec![] };
                for (style, _, range) in RangedHighlightIterator::new(state, &ops, &text, &highlighter) {
                    let c = style.foreground;
                    let c = Color32::from_rgb(c.r, c.g, c.b);
                    match spans.last_mut() {
                        Some(last) if last.1 == c => last.0 += range.len(),
                        _ => spans.push((range.len(), c)),
                    }
                }
                if !comments.is_empty() {
                    spans = decorate(&text, spans, &comments, theme, flags);
                }
                if before.is_some() {
                    kept = text.into();
                }
            }
            if let Some(before) = before {
                if now == before {
                    now = before.clone();
                }
                self.cache.insert(line, Painted { before, after: now.clone(), text: kept, spans: Arc::new(spans), prose: Arc::new(prose) });
            }
        }
        self.old.clear();
        self.lines = rope.len_lines();
        if self.cache.len() > 3000 {
            let (low, high) = (lines.start.saturating_sub(300), end + 300);
            self.cache.retain(|l, _| *l >= low && *l < high);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prime_accepts_any_path() {
        for name in ["README.md", "no-extension", "", "dir/"] {
            prime(Path::new(name));
        }
    }

    fn painted(name: &str, text: &str) -> Vec<Vec<(String, Color32)>> {
        let rope = Rope::from_str(text);
        let mut h = Highlighter::new(Some(Path::new(name)), &rope);
        assert!(h.ensure(&rope, 0..rope.len_lines(), &Theme::dark(), Duration::MAX));
        (0..rope.len_lines().saturating_sub(1))
            .map(|line| {
                let (text, mut at) = (rope.line(line).to_string(), 0);
                let mut cut = |&(len, c): &(usize, Color32)| {
                    at += len;
                    (text[at - len..at].trim().to_owned(), c)
                };
                h.get(line).unwrap().iter().map(&mut cut).collect()
            })
            .collect()
    }

    #[test]
    fn colors_comment_tags_and_better_comments_only_inside_comments() {
        let t = Theme::dark();
        let has = |line: &[(String, Color32)], text: &str, c: Color32| line.iter().any(|s| s.0 == text && s.1 == c);
        let rs = painted("a.rs", "let a = 1; // TODO(joe): fix\n// ! alert here\n// ? why\n// * look\n//// old code\nlet TODO = \"TODO\"; // TODOS later\n/* FIXME: one\n * ! two\n */\n");
        assert!(has(&rs[0], "TODO(joe):", styled(t.warning, KEYWORD)), "{:?}", rs[0]);
        assert!(has(&rs[1], "! alert here", t.error), "{:?}", rs[1]);
        assert!(has(&rs[2], "? why", t.accent));
        assert!(has(&rs[3], "* look", t.added));
        assert!(has(&rs[4], "// old code", styled(t.text_dim, STRUCK)), "{:?}", rs[4]);
        assert!(rs[5].iter().all(|s| s.1.a() == 255), "{:?}", rs[5]);
        assert!(has(&rs[6], "FIXME:", styled(t.error, KEYWORD)), "{:?}", rs[6]);
        assert!(has(&rs[7], "! two", t.error), "{:?}", rs[7]);
        let py = painted("a.py", "x = 'NOTE' # NOTE: keep\n# ! careful\n");
        assert!(has(&py[0], "NOTE:", styled(t.accent, KEYWORD)), "{:?}", py[0]);
        assert!(!has(&py[0], "NOTE", styled(t.accent, KEYWORD)));
        assert!(has(&py[1], "! careful", t.error), "{:?}", py[1]);
        comments(false, false);
        let plain = painted("a.rs", "// TODO: x\n// ! y\n");
        comments(true, true);
        assert!(plain.iter().flatten().all(|s| s.1 == t.syntax.comment), "{plain:?}");
    }

    #[test]
    fn edits_leave_the_same_colors_as_a_fresh_highlight() {
        let theme = Theme::dark();
        let body = "fn a(x: &str) -> u32 {\n    // note TODO\n    let s = \"one\";\n    /* two\n    three */ let y = 'c';\n    r#\"raw\n    text\"#;\n}\n\n";
        let mut rope = Rope::from_str(&body.repeat(40));
        let mut h = Highlighter::new(Some(Path::new("a.rs")), &rope);
        h.set_spell(true);
        let check = |h: &mut Highlighter, rope: &Rope, lines: Range<usize>, what: &str| {
            assert!(h.ensure(rope, lines.clone(), &theme, Duration::MAX));
            let mut fresh = Highlighter::new(Some(Path::new("a.rs")), rope);
            fresh.set_spell(true);
            assert!(fresh.ensure(rope, 0..rope.len_lines(), &theme, Duration::MAX));
            for l in lines {
                assert_eq!(h.get(l), fresh.get(l), "{what}: line {l}");
                assert_eq!(h.prose(l), fresh.prose(l), "{what}: line {l}");
            }
        };
        check(&mut h, &rope, 100..160, "first view");
        check(&mut h, &rope, 90..150, "scrolled up");
        check(&mut h, &rope, 170..230, "scrolled down");
        for (line, text) in [(120, "x"), (110, "/*"), (112, "*/"), (111, "\n\n"), (175, "\""), (175, "\""), (100, "r#\""), (5, "/* "), (180, "\n")] {
            rope.insert(rope.line_to_char(line), text);
            h.invalidate(line);
            check(&mut h, &rope, 100..160, text);
            check(&mut h, &rope, 160..200, text);
        }
        for line in [111, 150, 6] {
            rope.remove(rope.line_to_char(line)..rope.line_to_char(line + 2));
            h.invalidate(line);
            check(&mut h, &rope, 100..160, "removed");
        }
        rope.insert(rope.line_to_char(150), "a\n");
        h.invalidate(150);
        rope.insert(rope.line_to_char(105), "b\n");
        h.invalidate(105);
        check(&mut h, &rope, 100..160, "two edits between frames");
    }

    #[test]
    fn cuda_files_get_cpp_colors() {
        for name in ["k.cu", "k.cuh"] {
            assert_eq!(Highlighter::new(Some(Path::new(name)), &Rope::from_str("int x;\n")).language, "C++");
        }
        let cu = painted("k.cu", "static_cast<int>(x);\n");
        assert!(cu[0].iter().any(|s| s.0.starts_with("static_cast") && s.1 != Theme::dark().text), "{cu:?}");
    }

    #[test]
    fn highlights_invalidates_and_respects_budget() {
        let theme = Theme::dark();
        let mut text = String::from("// note\nfn main() { let x = \"s\"; }\n");
        for i in 0..50_000 {
            text.push_str(&format!("let v{i} = {i};\n"));
        }
        let mut rope = Rope::from_str(&text);
        let mut h = Highlighter::new(Some(Path::new("a.rs")), &rope);
        assert_eq!(h.language, "Rust");
        assert!(h.ensure(&rope, 0..40, &theme, Duration::from_millis(500)));
        let comment = h.get(0).unwrap().clone();
        assert_eq!(comment[0].1, theme.syntax.comment);
        assert!(h.get(1).unwrap().iter().any(|s| s.1 == theme.syntax.string));

        rope.insert(0, "/* ");
        h.invalidate(0);
        assert!(h.get(1).is_none());
        assert!(h.ensure(&rope, 0..40, &theme, Duration::from_millis(500)));
        assert!(h.get(1).unwrap().iter().all(|s| s.1 == theme.syntax.comment));

        let started = Instant::now();
        let done = h.ensure(&rope, 49_000..49_040, &theme, Duration::from_millis(5));
        assert!(!done && started.elapsed() < Duration::from_millis(400));
        let mut rounds = 0;
        while !h.ensure(&rope, 49_000..49_040, &theme, Duration::from_millis(50)) {
            rounds += 1;
            assert!(rounds < 2000);
        }
        assert!(h.get(49_010).is_some());

        let found = symbols(Some(Path::new("a.rs")), &Rope::from_str("struct Foo;

fn bar() {
    baz();
}
"));
        assert_eq!(found, vec![(0, "Foo".to_owned()), (2, "bar".to_owned())]);

        let plain = Highlighter::new(Some(Path::new("notes.unknownext")), &Rope::from_str("hello"));
        assert_eq!(plain.language, "Plain Text");
    }
}
