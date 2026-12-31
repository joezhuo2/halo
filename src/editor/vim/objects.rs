use super::{Ctx, class};
use crate::editor::syntax;
use std::sync::LazyLock;

static TAG: LazyLock<fancy_regex::Regex> =
    LazyLock::new(|| fancy_regex::Regex::new(r#"<(/?)([A-Za-z][^\s/>]*)((?:"[^"]*"|'[^']*'|[^'">])*)>"#).unwrap());

pub(super) const NESTED: &str = "()b[]{}B<>t";

impl Ctx<'_> {
    pub(super) fn text_object(&mut self, head: usize, kind: char, inner: bool, k: usize) -> Option<(usize, usize, bool)> {
        let chars = |found: Option<(usize, usize)>| found.map(|(a, b)| (a, b, false));
        match kind {
            'w' | 'W' => chars(self.word_object(head, kind == 'W', inner, k)),
            'p' => self.paragraph_object(head, inner, k),
            '"' | '\'' | '`' => chars(self.quoted(head, kind, inner)),
            '(' | ')' | 'b' => self.bracketed(head, ('(', ')'), inner, k),
            '[' | ']' => self.bracketed(head, ('[', ']'), inner, k),
            '{' | '}' | 'B' => self.bracketed(head, ('{', '}'), inner, k),
            '<' | '>' => self.bracketed(head, ('<', '>'), inner, k),
            't' => chars(self.tag(head, inner, k)),
            _ => chars(syntax::target_of(kind).and_then(|target| self.object(head, target, inner))),
        }
    }

    fn word_object(&self, head: usize, big: bool, inner: bool, k: usize) -> Option<(usize, usize)> {
        let line = self.buf.line_of(head);
        let (start, end) = (self.buf.line_start(line), self.buf.line_end(line));
        if start == end {
            return Some((start, start));
        }
        let head = head.min(end - 1);
        let kind = |i: usize| class(self.ch(i), big);
        let run = |from: usize| (from..end).find(|&i| kind(i) != kind(from)).unwrap_or(end);
        let mut a = head;
        while a > start && kind(a - 1) == kind(head) {
            a -= 1;
        }
        let (mut b, mut trailing) = (head, false);
        for _ in 0..k {
            if b >= end {
                break;
            }
            let white = kind(b) == 0;
            b = run(b);
            if !inner {
                trailing = b < end && (white || kind(b) == 0);
                if trailing {
                    b = run(b);
                }
            }
        }
        if !inner && !trailing && kind(head) != 0 {
            let lead = (start..a).rev().find(|&i| kind(i) != 0);
            a = lead.map_or(a, |i| i + 1);
        }
        Some((a, b))
    }

    fn paragraph_object(&self, head: usize, inner: bool, k: usize) -> Option<(usize, usize, bool)> {
        let last = self.last_line();
        let blank = |line: usize| self.buf.indent_of(line) >= self.buf.line_len(line);
        let run = |from: usize| (from + 1..=last).find(|&l| blank(l) != blank(from)).map_or(last, |l| l - 1);
        let line = self.buf.line_of(head).min(last);
        let mut a = line;
        while a > 0 && blank(a - 1) == blank(line) {
            a -= 1;
        }
        let (mut b, mut both) = (run(line), true);
        for step in 1..if inner { k } else { k.saturating_mul(2) } {
            if b >= last {
                both = step % 2 == 0;
                break;
            }
            b = run(b + 1);
        }
        if !inner && !both {
            if blank(line) {
                return None;
            }
            while a > 0 && blank(a - 1) {
                a -= 1;
            }
        }
        Some((self.buf.line_start(a), self.after_line(b), true))
    }

    fn quoted(&self, head: usize, quote: char, inner: bool) -> Option<(usize, usize)> {
        let line = self.buf.line_of(head);
        let (start, end) = (self.buf.line_start(line), self.buf.line_end(line));
        let (mut marks, mut at) = (vec![], start);
        while at < end {
            match self.ch(at) {
                '\\' => at += 1,
                c if c == quote => marks.push(at),
                _ => {}
            }
            at += 1;
        }
        let (a, b) = marks.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).find(|p| p.1 >= head)?;
        if inner {
            return Some((a + 1, b));
        }
        let space = |i: usize| self.ch(i).is_whitespace();
        let after = (b + 1..end).find(|&i| !space(i)).unwrap_or(end);
        let before = (start..a).rev().find(|&i| !space(i)).map_or(a, |i| i + 1);
        Some(if after > b + 1 { (a, after) } else { (before, b + 1) })
    }

    fn bracketed(&self, head: usize, (open, close): (char, char), inner: bool, k: usize) -> Option<(usize, usize, bool)> {
        let len = self.buf.len();
        if len == 0 {
            return None;
        }
        let head = head.min(len - 1);
        let (mut depth, mut left, mut a) = (0, k, None);
        for (back, c) in self.buf.rope.chars_at(head + 1).reversed().enumerate() {
            if c == close && back > 0 {
                depth += 1;
            } else if c == open && depth > 0 {
                depth -= 1;
            } else if c == open {
                left -= 1;
                if left == 0 {
                    a = Some(head - back);
                    break;
                }
            }
        }
        let a = a?;
        depth = 0;
        let mut b = None;
        for (i, c) in self.buf.rope.chars_at(a).enumerate() {
            if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    b = Some(a + i);
                    break;
                }
            }
        }
        let b = b?;
        if !inner {
            return Some((a, b + 1, false));
        }
        let closing = self.buf.line_of(b);
        let below = self.ch(a + 1) == '\n';
        let alone = closing > self.buf.line_of(a) && self.first_nonblank(closing) == b;
        let from = if below { a + 2 } else { a + 1 };
        let to = match (alone, below) {
            (true, true) => self.buf.line_start(closing),
            (true, false) => self.buf.line_start(closing) - 1,
            _ => b,
        };
        Some(if from < to { (from, to, below && alone) } else { (a + 1, a + 1, false) })
    }

    fn tag(&self, head: usize, inner: bool, k: usize) -> Option<(usize, usize)> {
        let text = self.buf.rope.to_string();
        let at = self.buf.rope.char_to_byte(head.min(self.buf.len()));
        let (mut open, mut around) = (Vec::<(&str, usize, usize)>::new(), vec![]);
        for caps in TAG.captures_iter(&text).map_while(Result::ok) {
            let (Some(all), Some(name)) = (caps.get(0), caps.get(2)) else { continue };
            if caps.get(1).is_some_and(|m| m.as_str().is_empty()) {
                if !caps.get(3).is_some_and(|m| m.as_str().ends_with('/')) {
                    open.push((name.as_str(), all.start(), all.end()));
                }
            } else if let Some(i) = open.iter().rposition(|o| o.0 == name.as_str()) {
                let (_, start, body) = open[i];
                open.truncate(i);
                if start <= at && at < all.end() {
                    around.push(if inner { (body, all.start()) } else { (start, all.end()) });
                }
            }
        }
        let (a, b) = *around.get(k - 1)?;
        Some((self.buf.rope.byte_to_char(a), self.buf.rope.byte_to_char(b)))
    }
}
