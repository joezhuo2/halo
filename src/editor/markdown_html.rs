use super::markdown::{Block, Item, Kind, Len, MAX_DEPTH, Span, Style, plain, slug};
use eframe::egui::{Align, Color32};
use pulldown_cmark::Alignment;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Open(String, Vec<(String, String)>),
    Close(String),
    Text(String),
}

const SKIP: [&str; 7] = ["script", "style", "iframe", "object", "noscript", "template", "textarea"];
const BLOCK: [&str; 30] = ["p", "div", "center", "h1", "h2", "h3", "h4", "h5", "h6", "blockquote", "pre", "ul", "ol", "li", "table", "tr", "th", "td", "details", "summary", "section", "article", "header", "footer", "nav", "main", "figure", "figcaption", "dl", "dd"];

fn tag(rest: &str) -> Option<(Tok, usize)> {
    let b = rest.as_bytes();
    let close = b.get(1) == Some(&b'/');
    let start = 1 + close as usize;
    if !b.get(start)?.is_ascii_alphabetic() {
        return None;
    }
    let mut i = start;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-') {
        i += 1;
    }
    let name = rest[start..i].to_ascii_lowercase();
    let mut attrs = vec![];
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        match b.get(i)? {
            b'>' => break,
            _ => {
                let from = i;
                while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/') {
                    i += 1;
                }
                let key = rest[from..i].to_ascii_lowercase();
                while i < b.len() && b[i].is_ascii_whitespace() {
                    i += 1;
                }
                let mut value = String::new();
                if b.get(i) == Some(&b'=') {
                    i += 1;
                    while i < b.len() && b[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    match b.get(i)? {
                        q @ (b'"' | b'\'') => {
                            let end = i + 1 + rest[i + 1..].find(*q as char)?;
                            value = decode(&rest[i + 1..end]);
                            i = end + 1;
                        }
                        _ => {
                            let from = i;
                            while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                                i += 1;
                            }
                            value = decode(&rest[from..i]);
                        }
                    }
                }
                if !key.is_empty() {
                    attrs.push((key, value));
                }
            }
        }
    }
    Some((if close { Tok::Close(name) } else { Tok::Open(name, attrs) }, i + 1))
}

pub fn tokens(s: &str) -> Vec<(usize, Tok)> {
    let (mut out, mut i, mut text) = (vec![], 0, 0);
    let push_text = |out: &mut Vec<(usize, Tok)>, from: usize, to: usize| {
        if to > from {
            out.push((from, Tok::Text(s[from..to].to_owned())));
        }
    };
    while let Some(at) = s[i..].find('<').map(|at| i + at) {
        let rest = &s[at..];
        let skip = if let Some(body) = rest.strip_prefix("<!--") {
            Some(body.find("-->").map_or(s.len(), |e| at + 4 + e + 3))
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            rest.find('>').map(|e| at + e + 1)
        } else {
            None
        };
        if let Some(end) = skip {
            push_text(&mut out, text, at);
            (i, text) = (end, end);
            continue;
        }
        match tag(rest) {
            Some((tok, len)) => {
                push_text(&mut out, text, at);
                i = at + len;
                if let Tok::Open(name, _) = &tok
                    && ["script", "style", "textarea"].contains(&name.as_str())
                {
                    i = s[i..].to_ascii_lowercase().find(&format!("</{name}")).map_or(s.len(), |e| i + e);
                }
                out.push((at, tok));
                text = i;
            }
            None => i = at + 1,
        }
    }
    push_text(&mut out, text, s.len());
    out
}

pub fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest[1..].find(';').filter(|e| *e <= 10).map(|e| &rest[1..1 + e]);
        let ch = entity.and_then(|e| match e.strip_prefix('#') {
            Some(n) => match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => n.parse().ok(),
            }
            .and_then(char::from_u32),
            None => named(e),
        });
        match (ch, entity) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e.len() + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn named(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "hellip" => '…',
        "mdash" => '—',
        "ndash" => '–',
        "laquo" => '«',
        "raquo" => '»',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "middot" => '·',
        "bull" => '•',
        "times" => '×',
        "divide" => '÷',
        "deg" => '°',
        "plusmn" => '±',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "harr" => '↔',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "cent" => '¢',
        "sect" => '§',
        "para" => '¶',
        "check" => '✓',
        "star" => '☆',
        "hearts" => '♥',
        "ensp" => '\u{2002}',
        "emsp" => '\u{2003}',
        "thinsp" => '\u{2009}',
        "zwj" => '\u{200d}',
        "zwnj" => '\u{200c}',
        _ => return None,
    })
}

fn attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|a| a.0 == key).map(|a| a.1.as_str())
}

fn css<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attr(attrs, "style")?.split(';').filter_map(|d| d.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim())
}

pub fn color(text: &str) -> Option<Color32> {
    let text = text.trim().to_ascii_lowercase();
    if let Some(hex) = text.strip_prefix('#') {
        let v = u32::from_str_radix(hex, 16).ok()?;
        return match hex.len() {
            3 => Some(Color32::from_rgb(((v >> 8) & 15) as u8 * 17, ((v >> 4) & 15) as u8 * 17, (v & 15) as u8 * 17)),
            6 => Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)),
            _ => None,
        };
    }
    if let Some(args) = text.strip_prefix("rgb(").or_else(|| text.strip_prefix("rgba(")) {
        let n: Vec<u8> = args.trim_end_matches(')').split(',').take(3).filter_map(|n| n.trim().parse().ok()).collect();
        return (n.len() == 3).then(|| Color32::from_rgb(n[0], n[1], n[2]));
    }
    Some(match text.as_str() {
        "red" => Color32::from_rgb(0xe0, 0x40, 0x40),
        "green" => Color32::from_rgb(0x30, 0xa0, 0x40),
        "blue" => Color32::from_rgb(0x40, 0x70, 0xe0),
        "orange" => Color32::from_rgb(0xf0, 0x90, 0x20),
        "yellow" => Color32::from_rgb(0xe0, 0xc0, 0x20),
        "purple" | "violet" => Color32::from_rgb(0xa0, 0x50, 0xd0),
        "magenta" | "fuchsia" => Color32::from_rgb(0xd0, 0x40, 0xc0),
        "cyan" | "aqua" => Color32::from_rgb(0x20, 0xb0, 0xc0),
        "teal" => Color32::from_rgb(0x20, 0x90, 0x90),
        "brown" => Color32::from_rgb(0x99, 0x60, 0x30),
        "pink" => Color32::from_rgb(0xf0, 0x80, 0xb0),
        "gray" | "grey" => Color32::GRAY,
        "black" => Color32::BLACK,
        "white" => Color32::WHITE,
        _ => return None,
    })
}

fn align(name: &str, attrs: &[(String, String)]) -> Option<Align> {
    match attr(attrs, "align").or_else(|| css(attrs, "text-align")).map(str::to_ascii_lowercase).as_deref() {
        Some("center" | "middle") => Some(Align::Center),
        Some("right") => Some(Align::Max),
        Some("left") => Some(Align::Min),
        _ => (name == "center").then_some(Align::Center),
    }
}

fn len(text: &str) -> Option<Len> {
    let text = text.trim();
    match text.strip_suffix('%') {
        Some(pct) => pct.trim().parse().ok().map(Len::Pct),
        None => text.trim_end_matches("px").trim().parse().ok().filter(|v: &f32| *v > 0.0).map(Len::Px),
    }
}

pub fn image(attrs: &[(String, String)], link: Option<String>) -> Span {
    let get = |k: &str| attr(attrs, k).or_else(|| css(attrs, k)).and_then(len);
    Span::Image { url: attr(attrs, "src").unwrap_or_default().to_owned(), alt: attr(attrs, "alt").unwrap_or_default().to_owned(), link, size: [get("width"), get("height")], align: align("img", attrs).filter(|a| *a != Align::Min) }
}

#[derive(Default)]
pub struct Inline {
    stack: Vec<(String, Style)>,
    skip: Option<String>,
}

impl Inline {
    pub fn style(&self, base: &Style) -> Style {
        self.stack.last().map_or_else(|| base.clone(), |s| s.1.clone())
    }

    pub fn skipping(&self) -> bool {
        self.skip.is_some()
    }

    pub fn tag(&mut self, tok: &Tok, base: &Style, out: &mut Vec<Span>) -> bool {
        if let Some(skip) = &self.skip {
            if matches!(tok, Tok::Close(name) if name == skip) {
                self.skip = None;
            }
            return true;
        }
        let style = self.style(base);
        match tok {
            Tok::Open(name, _) if SKIP.contains(&name.as_str()) => self.skip = Some(name.clone()),
            Tok::Open(name, _) if ["embed", "wbr", "source", "picture", "input", "param"].contains(&name.as_str()) => {}
            Tok::Open(name, _) if name == "br" => out.push(Span::Break(true)),
            Tok::Open(name, attrs) if name == "img" => out.push(image(attrs, style.link.clone())),
            Tok::Open(name, attrs) => {
                let mut next = style.clone();
                match name.as_str() {
                    "b" | "strong" => next.bold = true,
                    "i" | "em" | "cite" | "var" | "dfn" => next.italic = true,
                    "u" | "ins" => next.underline = true,
                    "s" | "del" | "strike" => next.strike = true,
                    "code" | "tt" | "samp" => next.code = true,
                    "kbd" => next.kbd = true,
                    "mark" => next.mark = true,
                    "sub" => next.sub = true,
                    "sup" => next.sup = true,
                    "small" => next.small = true,
                    "span" | "font" | "abbr" | "q" | "label" | "time" | "big" => {}
                    "a" => {
                        if let Some(id) = attr(attrs, "name").or_else(|| attr(attrs, "id")) {
                            out.push(Span::Anchor(slug(id)));
                        }
                        if let Some(href) = attr(attrs, "href") {
                            next.link = Some(href.to_owned());
                        }
                    }
                    _ => return false,
                }
                if let Some(c) = attr(attrs, "color").or_else(|| css(attrs, "color")).and_then(color) {
                    next.color = Some(c);
                }
                if let Some(c) = css(attrs, "background-color").or_else(|| css(attrs, "background")).and_then(color) {
                    next.bg = Some(c);
                }
                self.stack.push((name.clone(), next));
            }
            Tok::Close(name) => match self.stack.iter().rposition(|s| &s.0 == name) {
                Some(at) => self.stack.truncate(at),
                None => return false,
            },
            Tok::Text(_) => return false,
        }
        true
    }
}

type Cell = (bool, Alignment, Vec<Span>);

#[derive(Default)]
struct Frame {
    tag: String,
    attrs: Vec<(String, String)>,
    line: usize,
    blocks: Vec<Block>,
    spans: Vec<Span>,
    span_line: usize,
    inline: Inline,
    raw: String,
    head: bool,
    rows: Vec<(bool, Vec<Cell>)>,
    cells: Vec<Cell>,
    items: Vec<Item>,
    summary: Option<Vec<Span>>,
}

impl Frame {
    fn flush(&mut self) {
        let mut spans = std::mem::take(&mut self.spans);
        while matches!(spans.first(), Some(Span::Break(_))) {
            spans.remove(0);
        }
        if let Some(Span::Text(t, _)) = spans.first_mut() {
            *t = t.trim_start().to_owned();
        }
        if let Some(Span::Text(t, _)) = spans.last_mut() {
            *t = t.trim_end().to_owned();
        }
        spans.retain(|s| !matches!(s, Span::Text(t, _) if t.is_empty()));
        if !spans.is_empty() {
            self.blocks.push(Block { line: self.span_line, kind: Kind::Para(spans) });
        }
    }

}

fn flatten(spans: &mut Vec<Span>, blocks: &[Block]) {
    for block in blocks {
        match &block.kind {
            Kind::Para(s) | Kind::Heading(_, _, s) => {
                if !spans.is_empty() {
                    spans.push(Span::Break(true));
                }
                spans.extend(s.iter().cloned());
            }
            Kind::Align(_, inner) | Kind::Quote(inner) | Kind::Details(_, _, inner) => flatten(spans, inner),
            _ => {}
        }
    }
}

#[derive(Default)]
pub struct Tree {
    stack: Vec<Frame>,
    skip: Option<String>,
    base: usize,
    over: usize,
}

impl Tree {
    pub fn new(base: usize) -> Self {
        Tree { base, ..Default::default() }
    }

    pub fn depth(&self) -> usize {
        self.base + self.stack.len().saturating_sub(1)
    }

    fn top(&mut self) -> &mut Frame {
        if self.stack.is_empty() {
            self.stack.push(Frame::default());
        }
        self.stack.last_mut().unwrap()
    }

    pub fn push(&mut self, block: Block) {
        let top = self.top();
        top.flush();
        top.blocks.push(block);
    }

    fn find(&self, tags: &[&str], stop: &[&str]) -> Option<usize> {
        for (n, frame) in self.stack.iter().enumerate().skip(1).rev() {
            if tags.contains(&frame.tag.as_str()) {
                return Some(n);
            }
            if stop.contains(&frame.tag.as_str()) {
                return None;
            }
        }
        None
    }

    fn close_to(&mut self, at: usize) {
        while self.stack.len() > at.max(1) {
            self.close();
        }
    }

    fn close(&mut self) {
        let Some(mut frame) = self.stack.pop() else { return };
        frame.flush();
        let line = frame.line;
        let tag = frame.tag.clone();
        let align = align(&tag, &frame.attrs);
        let mut out = vec![];
        match tag.as_str() {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let level = tag.as_bytes()[1] - b'0';
                let id = attr(&frame.attrs, "id").map(slug);
                let mut blocks = frame.blocks;
                let mut spans = match blocks.first().map(|b| &b.kind) {
                    Some(Kind::Para(_)) => match blocks.remove(0).kind {
                        Kind::Para(s) => s,
                        _ => unreachable!(),
                    },
                    _ => vec![],
                };
                if let Some(id) = id {
                    spans.insert(0, Span::Anchor(id));
                }
                let heading = Block { line, kind: Kind::Heading(level, slug(&plain(&spans)), spans) };
                out.push(match align {
                    Some(a) if a != Align::Min => Block { line, kind: Kind::Align(a, vec![heading]) },
                    _ => heading,
                });
                out.extend(blocks);
            }
            "blockquote" => out.push(Block { line, kind: Kind::Quote(frame.blocks) }),
            "pre" => {
                let raw = frame.raw.strip_prefix('\n').unwrap_or(&frame.raw).to_owned();
                let code = if raw.ends_with('\n') { raw } else { raw + "\n" };
                out.push(Block { line, kind: Kind::Code(String::new(), code) });
            }
            "ul" | "ol" => {
                let start = (tag == "ol").then(|| attr(&frame.attrs, "start").and_then(|s| s.trim().parse().ok()).unwrap_or(1));
                let mut items = std::mem::take(&mut frame.items);
                if !frame.blocks.is_empty() {
                    items.push(Item { task: None, blocks: frame.blocks });
                }
                if !items.is_empty() {
                    out.push(Block { line, kind: Kind::List(start, items) });
                }
            }
            "li" if self.stack.last().is_some_and(|p| p.tag == "ul" || p.tag == "ol") => {
                self.top().items.push(Item { task: None, blocks: frame.blocks });
                return;
            }
            "td" | "th" => {
                let mut spans = vec![];
                flatten(&mut spans, &frame.blocks);
                let a = match align {
                    Some(Align::Center) => Alignment::Center,
                    Some(Align::Max) => Alignment::Right,
                    Some(Align::Min) => Alignment::Left,
                    None => Alignment::None,
                };
                if let Some(tr) = self.find(&["tr"], &["table"]) {
                    self.stack[tr].cells.push((tag == "th", a, spans));
                }
                return;
            }
            "tr" => {
                if let Some(table) = self.find(&["table"], &[]) {
                    let head = self.stack[table].head || (!frame.cells.is_empty() && frame.cells.iter().all(|c| c.0));
                    self.stack[table].rows.push((head, frame.cells));
                }
                return;
            }
            "table" => {
                let (mut head, mut rows) = (vec![], vec![]);
                let columns = frame.rows.iter().map(|r| r.1.len()).max().unwrap_or(0);
                let mut aligns = vec![Alignment::None; columns];
                for (n, (is_head, cells)) in frame.rows.into_iter().enumerate() {
                    for (c, cell) in cells.iter().enumerate() {
                        if aligns[c] == Alignment::None {
                            aligns[c] = cell.1;
                        }
                    }
                    let cells: Vec<Vec<Span>> = cells.into_iter().map(|c| c.2).collect();
                    if is_head && n == 0 {
                        head = cells;
                    } else {
                        rows.push(cells);
                    }
                }
                if columns > 0 {
                    out.push(Block { line, kind: Kind::Table(aligns, head, rows) });
                }
                out.extend(frame.blocks);
            }
            "summary" => {
                let mut spans = vec![];
                flatten(&mut spans, &frame.blocks);
                match self.find(&["details"], &[]) {
                    Some(d) if self.stack[d].summary.is_none() => self.stack[d].summary = Some(spans),
                    _ => out.push(Block { line, kind: Kind::Para(spans) }),
                }
            }
            "details" => {
                let summary = frame.summary.take().filter(|s| !s.is_empty()).unwrap_or_else(|| vec![Span::Text("Details".into(), Style::default())]);
                out.push(Block { line, kind: Kind::Details(attr(&frame.attrs, "open").is_some(), summary, frame.blocks) });
            }
            _ => match align {
                Some(a) if a != Align::Min => out.push(Block { line, kind: Kind::Align(a, frame.blocks) }),
                _ => out.extend(frame.blocks),
            },
        }
        let parent = self.top();
        parent.flush();
        parent.blocks.extend(out);
    }

    fn open(&mut self, name: &str, attrs: Vec<(String, String)>, line: usize) {
        self.top();
        let implied: &[(&str, &[&str], &[&str])] = &[("li", &["li"], &["ul", "ol"]), ("tr", &["tr"], &["table"]), ("td", &["td", "th"], &["tr", "table"]), ("th", &["td", "th"], &["tr", "table"]), ("p", &["p"], &["div", "li", "td", "th", "blockquote", "details"])];
        if let Some((_, tags, stop)) = implied.iter().find(|i| i.0 == name)
            && let Some(at) = self.find(tags, stop)
        {
            self.close_to(at);
        }
        if self.stack.len() > 1 && self.top().tag == "p" {
            self.close();
        }
        if name == "summary" || name == "details" || name == "table" {
            self.top().flush();
        }
        self.stack.push(Frame { tag: name.to_owned(), attrs, line, span_line: line, ..Frame::default() });
    }

    pub fn html(&mut self, html: &str, line: usize) {
        let mut lines = line;
        let mut last = 0;
        for (at, tok) in tokens(html) {
            lines += html[last..at].matches('\n').count();
            last = at;
            if let Some(skip) = &self.skip {
                if matches!(&tok, Tok::Close(n) if n == skip) {
                    self.skip = None;
                }
                continue;
            }
            match &tok {
                Tok::Open(name, _) if SKIP.contains(&name.as_str()) => self.skip = Some(name.clone()),
                Tok::Open(name, _) if name == "hr" => self.push(Block { line: lines, kind: Kind::Rule }),
                Tok::Open(name, _) if BLOCK.contains(&name.as_str()) && self.depth() >= MAX_DEPTH => {
                    self.top().flush();
                    self.over += 1;
                }
                Tok::Close(name) if BLOCK.contains(&name.as_str()) && self.over > 0 => {
                    self.top().flush();
                    self.over -= 1;
                }
                Tok::Open(name, attrs) if BLOCK.contains(&name.as_str()) => self.open(name, attrs.clone(), lines),
                Tok::Open(name, _) if name == "thead" => self.set_head(true),
                Tok::Close(name) if name == "thead" => self.set_head(false),
                Tok::Close(name) if BLOCK.contains(&name.as_str()) => {
                    if let Some(at) = self.find(&[name.as_str()], &[]) {
                        self.close_to(at);
                    }
                }
                Tok::Text(text) => {
                    let top = self.top();
                    if top.tag == "pre" {
                        top.raw.push_str(&decode(text));
                    } else if !top.inline.skipping() {
                        let collapsed = decode(&text.split_whitespace().collect::<Vec<_>>().join(" "));
                        let collapsed = match (text.starts_with(char::is_whitespace), text.ends_with(char::is_whitespace), collapsed.is_empty()) {
                            (_, _, true) => " ".to_owned(),
                            (a, b, _) => format!("{}{collapsed}{}", if a { " " } else { "" }, if b { " " } else { "" }),
                        };
                        if top.spans.is_empty() {
                            top.span_line = lines;
                        }
                        let style = top.inline.style(&Style::default());
                        top.spans.push(Span::Text(collapsed, style));
                    }
                }
                tok => {
                    let top = self.top();
                    if top.tag == "pre" {
                        if matches!(tok, Tok::Open(n, _) if n == "br") {
                            top.raw.push('\n');
                        }
                        continue;
                    }
                    if top.spans.is_empty() {
                        top.span_line = lines;
                    }
                    let mut spans = std::mem::take(&mut top.spans);
                    top.inline.tag(tok, &Style::default(), &mut spans);
                    top.spans = spans;
                }
            }
        }
    }

    fn set_head(&mut self, head: bool) {
        if let Some(t) = self.find(&["table"], &[]) {
            self.stack[t].head = head;
        }
    }

    pub fn finish(mut self) -> Vec<Block> {
        self.close_to(1);
        let mut root = self.stack.pop().unwrap_or_default();
        root.flush();
        root.blocks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::markdown::parse;

    #[test]
    fn tokenizes_malformed_html_without_losing_text() {
        let toks = tokens("a <b class=x id='y' disabled>bold <i>it</b> < not a tag <img src=\"p.png\"/> <!-- gone --> tail <unclosed");
        assert_eq!(toks[0].1, Tok::Text("a ".into()));
        assert_eq!(toks[1].1, Tok::Open("b".into(), vec![("class".into(), "x".into()), ("id".into(), "y".into()), ("disabled".into(), String::new())]));
        assert!(toks.iter().any(|t| t.1 == Tok::Open("img".into(), vec![("src".into(), "p.png".into())])));
        assert!(toks.iter().all(|t| !matches!(&t.1, Tok::Text(x) if x.contains("gone"))));
        assert!(matches!(&toks.last().unwrap().1, Tok::Text(x) if x.ends_with("tail <unclosed")));
        assert!(toks.iter().any(|t| matches!(&t.1, Tok::Text(x) if x.contains("< not a tag"))));
        assert_eq!(tokens("<script>if (a < b) { alert('</b>') }</script>after").iter().map(|t| t.1.clone()).collect::<Vec<_>>(), [Tok::Open("script".into(), vec![]), Tok::Close("script".into()), Tok::Text("after".into())]);
        for junk in ["<", "<a", "<a href=", "<a href=\"x", "</", "<!--", "<!", "<1>", "<<<>>>", "<a b=c d='e"] {
            tokens(junk);
            parse(junk);
        }
    }

    #[test]
    fn decodes_entities() {
        assert_eq!(decode("a &amp; b &lt;c&gt; &#x27;q&#39; &nbsp;&copy; &bogus; & alone &#xZZ;"), "a & b <c> 'q' \u{a0}© &bogus; & alone &#xZZ;");
    }

    #[test]
    fn centres_image_paragraphs_and_badge_rows() {
        let blocks = parse("<p align=\"center\">\n  <img src=\"logo.png\" width=\"120\" alt=\"Logo\">\n</p>\n\n<div align=\"center\">\n\n# Title\n\n</div>\n");
        let Kind::Align(Align::Center, inner) = &blocks[0].kind else { panic!("{blocks:?}") };
        let Kind::Para(spans) = &inner[0].kind else { panic!("{inner:?}") };
        assert_eq!(spans, &[Span::Image { url: "logo.png".into(), alt: "Logo".into(), link: None, size: [Some(Len::Px(120.0)), None], align: None }]);
        let Kind::Align(Align::Center, inner) = &blocks[1].kind else { panic!("{blocks:?}") };
        assert!(matches!(&inner[0].kind, Kind::Heading(1, a, _) if a == "title"));
        assert_eq!(blocks[1].line, 4);
    }

    #[test]
    fn details_hold_markdown_and_honour_open() {
        let blocks = parse("<details>\n<summary>More <b>info</b></summary>\n\nSome **markdown**\n\n</details>\n\n<details open><summary>B</summary>x</details>\n");
        let Kind::Details(false, summary, inner) = &blocks[0].kind else { panic!("{blocks:?}") };
        assert_eq!(plain(summary), "More info");
        assert!(matches!(&summary[1], Span::Text(t, s) if t == "info" && s.bold));
        assert!(matches!(&inner[0].kind, Kind::Para(s) if s.iter().any(|s| matches!(s, Span::Text(t, st) if t == "markdown" && st.bold))));
        assert!(matches!(&blocks[1].kind, Kind::Details(true, s, inner) if plain(s) == "B" && inner.len() == 1));
    }

    #[test]
    fn nests_inline_tags_and_mixes_them_with_markdown() {
        let Kind::Para(spans) = &parse("Press <kbd>Ctrl</kbd>+<kbd>C</kbd>, <b>bold <i>both</i></b> **md <u>under</u>** H<sub>2</sub>O x<sup>2</sup> <mark>hi</mark> <small>s</small><br>next <span style=\"color: red\">red</span> <a href=\"https://x.y\">link</a> <a name=\"here\"></a>\n")[0].kind else { panic!() };
        let find = |text: &str| spans.iter().find_map(|s| match s { Span::Text(t, st) if t == text => Some(st.clone()), _ => None }).unwrap_or_else(|| panic!("{text} in {spans:?}"));
        assert!(find("Ctrl").kbd && find("C").kbd && !find("+").kbd);
        assert!(find("both").bold && find("both").italic && find("bold ").bold && !find("bold ").italic);
        assert!(find("under").bold && find("under").underline);
        assert!(find("2").sub || find("2").sup);
        assert!(find("hi").mark && find("s").small && find("red").color.is_some());
        assert_eq!(find("link").link.as_deref(), Some("https://x.y"));
        assert!(spans.contains(&Span::Break(true)) && spans.contains(&Span::Anchor("here".into())));
    }

    #[test]
    fn drops_scripts_comments_and_unknown_tags_but_keeps_their_text() {
        let blocks = parse("<div>\n<script>alert(1)</script><style>p{}</style><!-- hidden --><blink onclick=\"x()\">kept</blink> &amp; more<iframe src=\"x\">inner</iframe>\n</div>\n\nText <script>bad()</script>after\n");
        let all = format!("{blocks:?}");
        assert!(!all.contains("alert") && !all.contains("hidden") && !all.contains("p{}") && !all.contains("inner") && !all.contains("bad()") && !all.contains("onclick"), "{all}");
        assert!(matches!(&blocks[0].kind, Kind::Para(s) if plain(s) == "kept & more"));
        assert!(matches!(&blocks[1].kind, Kind::Para(s) if plain(s) == "Text after"));
    }

    #[test]
    fn maps_block_tags_lists_tables_and_pre() {
        let blocks = parse("<h2 align=\"center\">Hi</h2>\n<hr>\n<blockquote>q</blockquote>\n<ul><li>a<li>b</ul>\n<ol start=3><li>c</li></ol>\n<table><tr><th>A</th><th align=\"right\">B</th></tr><tr><td>1</td><td>2</td></tr></table>\n<pre>  x &lt; y\n  z</pre>\n<p>unclosed <b>bold\n");
        let kinds: Vec<&Kind> = blocks.iter().map(|b| &b.kind).collect();
        assert!(matches!(kinds[0], Kind::Align(Align::Center, h) if matches!(&h[0].kind, Kind::Heading(2, a, _) if a == "hi")), "{kinds:?}");
        assert_eq!(kinds[1], &Kind::Rule);
        assert!(matches!(kinds[2], Kind::Quote(q) if q.len() == 1));
        assert!(matches!(kinds[3], Kind::List(None, items) if items.len() == 2));
        assert!(matches!(kinds[4], Kind::List(Some(3), items) if items.len() == 1));
        let Kind::Table(aligns, head, rows) = kinds[5] else { panic!("{kinds:?}") };
        assert_eq!((aligns.as_slice(), plain(&head[1]), plain(&rows[0][1])), ([Alignment::None, Alignment::Right].as_slice(), "B".to_owned(), "2".to_owned()));
        assert_eq!(kinds[6], &Kind::Code(String::new(), "  x < y\n  z\n".into()));
        assert!(matches!(kinds[7], Kind::Para(s) if plain(s) == "unclosed bold"));
    }
}
