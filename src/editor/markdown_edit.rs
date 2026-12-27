use super::buffer::{Document, Sel, column_width, is_word, merge_sels};
use super::markdown::slug;
use super::{After, Kind};
use crate::command::Command;
use eframe::egui;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::sync::mpsc::Receiver;

type Caret = ((usize, usize), (usize, usize));

#[derive(Clone, Copy, PartialEq, Debug)]
enum Marker {
    Bullet(char),
    Ordered(u64, char),
}

impl Marker {
    fn text(self) -> String {
        match self {
            Marker::Bullet(c) => c.to_string(),
            Marker::Ordered(n, d) => format!("{n}{d}"),
        }
    }
}

#[derive(Clone, Debug)]
struct Item {
    quote: String,
    ws: String,
    marker: Option<Marker>,
    gap: usize,
    task: bool,
    content: usize,
}

impl Item {
    fn width(&self) -> usize {
        self.ws.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum()
    }

    fn at(&self) -> usize {
        self.quote.len() + self.ws.len()
    }

    fn prefix(&self, ws: &str, marker: Option<Marker>) -> String {
        let Some(marker) = marker else { return self.quote.clone() };
        format!("{}{ws}{}{}{}", self.quote, marker.text(), " ".repeat(self.gap.max(1)), if self.task { "[ ] " } else { "" })
    }
}

fn spaces(s: &str) -> usize {
    s.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count()
}

fn item(line: &str) -> Option<Item> {
    let b = line.as_bytes();
    let mut i = 0;
    while b.get(i + spaces(&line[i..])) == Some(&b'>') {
        i += spaces(&line[i..]) + 1;
        if b.get(i) == Some(&b' ') {
            i += 1;
        }
    }
    let quote = &line[..i];
    let ws = spaces(&line[i..]);
    let rest = &line[i + ws..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (marker, len) = match rest.as_bytes().first() {
        Some(&c) if matches!(c, b'-' | b'*' | b'+') => (Marker::Bullet(c as char), 1),
        _ if (1..=9).contains(&digits) && rest[digits..].starts_with(['.', ')']) => (Marker::Ordered(rest[..digits].parse().ok()?, rest.as_bytes()[digits] as char), digits + 1),
        _ => return (!quote.is_empty()).then(|| Item { quote: quote.to_owned(), ws: String::new(), marker: None, gap: 0, task: false, content: i }),
    };
    let after = &rest[len..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return (!quote.is_empty()).then(|| Item { quote: quote.to_owned(), ws: String::new(), marker: None, gap: 0, task: false, content: i });
    }
    let gap = spaces(after).min(4);
    let mut content = i + ws + len + gap;
    let body = &line[content..];
    let task = ["[ ] ", "[x] ", "[X] "].iter().any(|t| body.starts_with(t)) || ["[ ]", "[x]", "[X]"].contains(&body);
    if task {
        content += body.len().min(4);
    }
    Some(Item { quote: quote.to_owned(), ws: line[i..i + ws].to_owned(), marker: Some(marker), gap, task, content })
}

fn col_of(line: &str, byte: usize) -> usize {
    line[..byte.min(line.len())].chars().count()
}

fn byte_of(line: &str, col: usize) -> usize {
    line.char_indices().nth(col).map_or(line.len(), |(b, _)| b)
}

fn fence_marker(line: &str) -> Option<(char, usize)> {
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3).then_some((c, n))
}

fn fenced<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<bool> {
    let mut open: Option<(char, usize)> = None;
    lines
        .map(|line| {
            let inside = open.is_some();
            match (open, fence_marker(line)) {
                (None, Some(f)) => open = Some(f),
                (Some((c, n)), Some((d, m))) if c == d && m >= n && line.trim().chars().all(|x| x == c) => open = None,
                _ => {}
            }
            inside || fence_marker(line).is_some()
        })
        .collect()
}

fn in_fence(buf: &Document, line: usize) -> bool {
    let lines: Vec<String> = (0..=line).map(|l| buf.line_text(l)).collect();
    fenced(lines.iter().map(String::as_str)).last().copied().unwrap_or(false)
}

fn in_block(line: &str) -> bool {
    item(line).is_some() || line.trim().is_empty() || line.starts_with([' ', '\t'])
}

fn block(buf: &Document, line: usize) -> (usize, usize) {
    let (mut first, mut last) = (line, line);
    while first > 0 && in_block(&buf.line_text(first - 1)) {
        first -= 1;
    }
    while last + 1 < buf.lines() && in_block(&buf.line_text(last + 1)) {
        last += 1;
    }
    while first < line && buf.line_text(first).trim().is_empty() {
        first += 1;
    }
    while last > line && buf.line_text(last).trim().is_empty() {
        last -= 1;
    }
    (first, last)
}

fn padded(n: u64, old: &str) -> String {
    let digits = old.bytes().take_while(u8::is_ascii_digit).count();
    format!("{n:0width$}", width = if old.starts_with('0') { digits } else { 0 })
}

fn renumber(lines: &mut [String], carets: &mut [Caret]) {
    let mut stack: Vec<(usize, Option<(u64, char)>)> = vec![];
    for (i, line) in lines.iter_mut().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let Some(it) = item(line) else {
            if !line.starts_with([' ', '\t']) {
                stack.clear();
            }
            continue;
        };
        let Some(marker) = it.marker else { continue };
        let w = it.width();
        while stack.last().is_some_and(|l| l.0 > w) {
            stack.pop();
        }
        if stack.last().is_none_or(|l| l.0 != w) {
            stack.push((w, None));
        }
        let level = stack.last_mut().unwrap();
        let Marker::Ordered(n, d) = marker else {
            level.1 = None;
            continue;
        };
        let want = match level.1 {
            Some((next, delim)) if delim == d => next,
            _ => n,
        };
        level.1 = Some((want + 1, d));
        if want != n {
            let at = it.at();
            let (old, new) = (line[at..].bytes().take_while(u8::is_ascii_digit).count(), padded(want, &line[at..]));
            line.replace_range(at..at + old, &new);
            let delta = new.len() as isize - old as isize;
            for c in carets.iter_mut().flat_map(|(a, h)| [a, h]).filter(|c| c.0 == i && c.1 > at) {
                c.1 = (c.1 as isize + delta).max(at as isize) as usize;
            }
        }
    }
}

fn replace_lines(buf: &mut Document, sels: &mut Vec<Sel>, first: usize, last: usize, text: &str) -> bool {
    let (start, end) = (buf.line_start(first), buf.line_end(last));
    let old: Vec<char> = buf.rope.slice(start..end).chars().collect();
    let new: Vec<char> = text.chars().collect();
    let pre = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suf = old[pre..].iter().rev().zip(new[pre..].iter().rev()).take_while(|(a, b)| a == b).count();
    let insert: String = new[pre..new.len() - suf].iter().collect();
    buf.apply(sels, vec![(start + pre, end - suf, insert)], Kind::Other, After::Map)
}

fn commit(buf: &mut Document, sels: &mut Vec<Sel>, first: usize, last: usize, lines: &[String], carets: &[Caret]) -> bool {
    let changed = replace_lines(buf, sels, first, last, &lines.join("\n"));
    let pos = |(l, c): (usize, usize)| buf.line_start(first + l) + c.min(buf.line_len(first + l));
    *sels = carets.iter().map(|&(a, h)| Sel::new(pos(a), pos(h))).collect();
    merge_sels(sels);
    if changed {
        buf.fix_after(sels);
    }
    true
}

fn region(buf: &Document, lines: impl Iterator<Item = usize>) -> (usize, usize) {
    lines.map(|l| block(buf, l)).fold((usize::MAX, 0), |(a, b), (c, d)| (a.min(c), b.max(d)))
}

pub fn enter(buf: &mut Document, sels: &mut Vec<Sel>) -> bool {
    let mut lines_at: Vec<usize> = sels.iter().map(|s| buf.line_of(s.head)).collect();
    if sels.iter().any(|s| buf.line_of(s.start()) != buf.line_of(s.end())) {
        return false;
    }
    for (s, &l) in sels.iter().zip(&lines_at) {
        let text = buf.line_text(l);
        let Some(it) = item(&text) else { return false };
        if s.start() - buf.line_start(l) < col_of(&text, it.content) {
            return false;
        }
    }
    lines_at.sort_unstable();
    if lines_at.windows(2).any(|w| w[0] == w[1]) || in_fence(buf, lines_at[0]) {
        return false;
    }
    let (first, last) = region(buf, lines_at.iter().copied());
    let mut lines: Vec<String> = (first..=last).map(|l| buf.line_text(l)).collect();
    let mut order: Vec<Sel> = sels.clone();
    order.sort_by_key(|s| std::cmp::Reverse(s.start()));
    let mut carets: Vec<Caret> = vec![];
    for s in order {
        let li = buf.line_of(s.start()) - first;
        let text = lines[li].clone();
        let it = item(&text).unwrap();
        let start = buf.line_start(first + li);
        let (bs, be) = (byte_of(&text, s.start() - start), byte_of(&text, s.end() - start));
        if text[it.content..].trim().is_empty() {
            let new = match it.marker {
                Some(_) if it.width() > 0 => {
                    let parent = lines[..li].iter().rev().filter_map(|l| item(l)).find(|p| p.marker.is_some() && p.quote == it.quote && p.width() < it.width());
                    match parent {
                        Some(p) => it.prefix(&p.ws, p.marker),
                        None => {
                            let ws = it.ws.strip_prefix('\t').map(str::to_owned).unwrap_or_else(|| it.ws[it.ws.len().min(spaces(&it.ws)).min(2)..].to_owned());
                            it.prefix(&ws, it.marker)
                        }
                    }
                }
                Some(_) => it.quote.clone(),
                None => String::new(),
            };
            carets.push(((li, new.chars().count()), (li, new.chars().count())));
            lines[li] = new;
            continue;
        }
        let next = match it.marker {
            Some(Marker::Ordered(n, d)) => Some(Marker::Ordered(n + 1, d)),
            m => m,
        };
        let mut prefix = it.prefix(&it.ws, next);
        if let Some(Marker::Ordered(n, _)) = next {
            prefix = prefix.replacen(&n.to_string(), &padded(n, &text[it.at()..]), 1);
        }
        let rest = text[be..].trim_start().to_owned();
        lines[li] = text[..bs].to_owned();
        for c in carets.iter_mut().flat_map(|(a, h)| [a, h]) {
            c.0 += 1;
        }
        let col = prefix.chars().count();
        lines.insert(li + 1, prefix + &rest);
        carets.push(((li + 1, col), (li + 1, col)));
    }
    renumber(&mut lines, &mut carets);
    commit(buf, sels, first, last, &lines, &carets)
}

fn list_tab(buf: &mut Document, sels: &mut Vec<Sel>, shift: bool, unit: &str) -> bool {
    let mut touched = vec![];
    for s in sels.iter() {
        let (a, b) = (buf.line_of(s.start()), buf.line_of(s.end()));
        for l in a..=b {
            let text = buf.line_text(l);
            match item(&text) {
                Some(it) if it.marker.is_some() => {
                    if a == b && s.end() - buf.line_start(l) > col_of(&text, it.content) {
                        return false;
                    }
                    touched.push(l);
                }
                _ if a != b && text.trim().is_empty() => {}
                _ => return false,
            }
        }
    }
    touched.sort_unstable();
    touched.dedup();
    if touched.is_empty() || in_fence(buf, touched[0]) {
        return false;
    }
    let (first, last) = region(buf, touched.iter().copied());
    let mut lines: Vec<String> = (first..=last).map(|l| buf.line_text(l)).collect();
    let rel = |p: usize| {
        let l = buf.line_of(p);
        (l - first, p - buf.line_start(l))
    };
    let mut carets: Vec<Caret> = sels.iter().map(|s| (rel(s.anchor), rel(s.head))).collect();
    for li in touched.into_iter().map(|l| l - first) {
        let it = item(&lines[li]).unwrap();
        let w = it.width();
        let ws = if shift {
            match lines[..li].iter().rev().filter_map(|l| item(l)).find(|p| p.marker.is_some() && p.quote == it.quote && p.width() < w) {
                Some(p) => p.ws,
                None if it.ws.starts_with('\t') => it.ws[1..].to_owned(),
                None => it.ws[spaces(&it.ws).min(unit.len().max(1))..].to_owned(),
            }
        } else {
            let sibling = lines[..li].iter().rev().filter_map(|l| item(l)).filter(|p| p.marker.is_some() && p.quote == it.quote).find(|p| p.width() <= w);
            match sibling.filter(|p| p.width() == w) {
                Some(p) => " ".repeat(col_of(&lines[li], 0) + p.width() + p.marker.unwrap().text().len() + p.gap.max(1)),
                None => format!("{}{unit}", it.ws),
            }
        };
        let marker = match it.marker {
            Some(Marker::Ordered(_, d)) => Some(Marker::Ordered(1, d)),
            m => m,
        };
        let (old_at, old_len) = (it.at(), lines[li].len());
        let body = lines[li][old_at..].trim_start_matches(|c| !matches!(c, ' ' | '\t')).to_owned();
        let mut new = format!("{}{ws}{}", it.quote, marker.unwrap().text());
        new.push_str(&body);
        let new_at = it.quote.len() + ws.len();
        let delta = new.len() as isize - old_len as isize;
        for c in carets.iter_mut().flat_map(|(a, h)| [a, h]).filter(|c| c.0 == li) {
            c.1 = if c.1 >= old_at { (c.1 as isize + delta).max(new_at as isize) as usize } else { c.1.min(new_at) };
        }
        lines[li] = new;
    }
    renumber(&mut lines, &mut carets);
    commit(buf, sels, first, last, &lines, &carets)
}

fn pipes(line: &str) -> Vec<usize> {
    let b = line.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'|' => out.push(i),
            b'`' => {
                let n = b[i..].iter().take_while(|c| **c == b'`').count();
                let mut j = i + n;
                let close = loop {
                    let Some(k) = b[j..].iter().position(|c| *c == b'`').map(|k| k + j) else { break None };
                    let m = b[k..].iter().take_while(|c| **c == b'`').count();
                    if m == n {
                        break Some(k + m);
                    }
                    j = k + m;
                };
                i = close.unwrap_or(i + n);
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn cells(line: &str) -> Vec<(usize, usize)> {
    let mut p = pipes(line);
    let lead = spaces(line);
    let end = line.trim_end().len();
    let start = if p.first() == Some(&lead) {
        p.remove(0);
        lead + 1
    } else {
        lead
    };
    let stop = if !p.is_empty() && p.last() == Some(&(end.max(1) - 1)) { p.pop().unwrap() } else { end.max(start) };
    let mut bounds = vec![start];
    for x in p {
        bounds.push(x);
        bounds.push(x + 1);
    }
    bounds.push(stop);
    bounds.chunks(2).map(|c| (c[0], c[1].max(c[0]))).collect()
}

fn cell_texts(line: &str) -> Vec<&str> {
    cells(line).into_iter().map(|(a, b)| line[a..b].trim()).collect()
}

fn is_delim(line: &str) -> bool {
    line.contains('|') && line.contains('-') && cell_texts(line).iter().all(|c| {
        let c = c.strip_prefix(':').unwrap_or(c);
        let c = c.strip_suffix(':').unwrap_or(c);
        !c.is_empty() && c.bytes().all(|b| b == b'-')
    })
}

fn width(text: &str) -> usize {
    text.chars().map(column_width).sum()
}

fn format_table(lines: &[String]) -> Vec<String> {
    let indent = &lines[0][..spaces(&lines[0])];
    let rows: Vec<Vec<&str>> = lines.iter().map(|l| cell_texts(l)).collect();
    let n = rows.iter().map(Vec::len).max().unwrap_or(1);
    let aligns: Vec<(bool, bool)> = (0..n).map(|c| rows[1].get(c).map_or((false, false), |t| (t.starts_with(':'), t.len() > 1 && t.ends_with(':')))).collect();
    let widths: Vec<usize> = (0..n).map(|c| rows.iter().enumerate().filter(|(r, _)| *r != 1).map(|(_, row)| row.get(c).map_or(0, |t| width(t))).max().unwrap_or(0).max(3)).collect();
    rows.iter()
        .enumerate()
        .map(|(r, row)| {
            let cells: Vec<String> = (0..n)
                .map(|c| {
                    let (w, (left, right)) = (widths[c], aligns[c]);
                    if r == 1 {
                        return format!("{}{}{}", if left { ":" } else { "-" }, "-".repeat(w - 2), if right { ":" } else { "-" });
                    }
                    let text = row.get(c).copied().unwrap_or("");
                    let pad = w - width(text);
                    let before = match (left, right) {
                        (true, true) => pad / 2,
                        (false, true) => pad,
                        _ => 0,
                    };
                    format!("{}{text}{}", " ".repeat(before), " ".repeat(pad - before))
                })
                .collect();
            format!("{indent}| {} |", cells.join(" | "))
        })
        .collect()
}

fn tables(lines: &[&str]) -> Vec<(usize, usize)> {
    let fence = fenced(lines.iter().copied());
    let mut out = vec![];
    let mut i = 0;
    while i + 1 < lines.len() {
        if fence[i] || fence[i + 1] || !lines[i].contains('|') || !is_delim(lines[i + 1]) {
            i += 1;
            continue;
        }
        let mut j = i + 2;
        while j < lines.len() && !fence[j] && lines[j].contains('|') && !lines[j].trim().is_empty() {
            j += 1;
        }
        out.push((i, j - 1));
        i = j;
    }
    out
}

fn doc_lines(buf: &Document) -> Vec<String> {
    (0..buf.lines()).map(|l| buf.line_text(l)).collect()
}

fn table_at(buf: &Document, line: usize) -> Option<(usize, usize, Vec<String>)> {
    let all = doc_lines(buf);
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    let (a, b) = tables(&refs).into_iter().find(|t| t.0 <= line && line <= t.1)?;
    Some((a, b, all[a..=b].to_vec()))
}

fn content(line: &str, cell: usize) -> (usize, usize) {
    let all = cells(line);
    let (a, b) = all[cell.min(all.len() - 1)];
    let text = &line[a..b];
    let lead = text.len() - text.trim_start().len();
    if text.trim().is_empty() {
        let at = (a + 1).min(b);
        return (at, at);
    }
    (a + lead, a + lead + text.trim().len())
}

fn cell_index(line: &str, byte: usize) -> usize {
    let all = cells(line);
    all.iter().position(|c| byte <= c.1).unwrap_or(all.len().saturating_sub(1))
}

pub fn format_table_at(buf: &mut Document, sels: &mut Vec<Sel>) -> bool {
    let Some(head) = sels.first().map(|s| s.head) else { return false };
    let line = buf.line_of(head);
    let Some((a, b, old)) = table_at(buf, line) else { return false };
    let text = &old[line - a];
    let at = byte_of(text, head - buf.line_start(line));
    let cell = cell_index(text, at);
    let (start, end) = content(text, cell);
    let offset = at.clamp(start, end) - start;
    let new = format_table(&old);
    let (s, e) = content(&new[line - a], cell);
    let col = col_of(&new[line - a], (s + offset).min(e));
    commit(buf, sels, a, b, &new, &[((line - a, col), (line - a, col))])
}

fn table_tab(buf: &mut Document, sels: &mut Vec<Sel>, back: bool) -> bool {
    let [sel] = sels[..] else { return false };
    let line = buf.line_of(sel.head);
    if buf.line_of(sel.anchor) != line || !buf.line_text(line).contains('|') {
        return false;
    }
    let Some((a, b, old)) = table_at(buf, line) else { return false };
    let row = line - a;
    let cell = cell_index(&old[row], byte_of(&old[row], sel.head - buf.line_start(line)));
    let mut new = format_table(&old);
    let n = cells(&new[0]).len();
    let (mut r, mut c) = (row, cell as isize + if back { -1 } else { 1 });
    if c < 0 {
        if r == 0 {
            c = 0;
        } else {
            r = if r == 2 { 0 } else { r - 1 };
            c = n as isize - 1;
        }
    } else if c as usize >= n {
        c = 0;
        r = if r == 0 { 2 } else { r + 1 };
        if r >= new.len() {
            new.push(format!("{}|{}", &new[0][..spaces(&new[0])], " |".repeat(n)));
            new = format_table(&new);
        }
    }
    let (s, e) = content(&new[r], c as usize);
    let (s, e) = (col_of(&new[r], s), col_of(&new[r], e));
    commit(buf, sels, a, b, &new, &[((r, s), (r, e))])
}

pub fn tab(buf: &mut Document, sels: &mut Vec<Sel>, shift: bool, unit: &str, lists: bool) -> bool {
    (lists && list_tab(buf, sels, shift, unit)) || table_tab(buf, sels, shift)
}

pub fn format_tables(buf: &mut Document, sels: &mut Vec<Sel>, within: Option<(usize, usize)>) -> bool {
    let all = doc_lines(buf);
    let refs: Vec<&str> = all.iter().map(String::as_str).collect();
    let range = within.map(|(s, e)| (buf.line_of(s), buf.line_of(e)));
    let mut edits = vec![];
    for (a, b) in tables(&refs).into_iter().filter(|t| range.is_none_or(|r| t.0 <= r.1 && r.0 <= t.1)) {
        let text = format_table(&all[a..=b]).join("\n");
        edits.push((buf.line_start(a), buf.line_end(b), text));
    }
    buf.apply(sels, edits, Kind::Other, After::Map)
}

fn marker_run(buf: &Document, pos: usize, forward: bool, c: char) -> usize {
    let len = buf.len();
    let mut n = 0;
    while n < 3 {
        let at = if forward { pos + n } else { pos.wrapping_sub(n + 1) };
        if at >= len || buf.rope.char(at) != c {
            break;
        }
        n += 1;
    }
    n
}

fn marked(marker: &str, run: usize) -> bool {
    match marker {
        "*" => run == 1 || run >= 3,
        "**" => run >= 2,
        m => run >= m.chars().count(),
    }
}

fn toggle_one(buf: &Document, sel: Sel, marker: &str) -> (Vec<(usize, usize, String)>, isize, isize, isize) {
    let n = marker.chars().count();
    let c = marker.chars().next().unwrap();
    let edge = |a: usize, b: usize| marked(marker, marker_run(buf, a, false, c).min(marker_run(buf, b, true, c)));
    let wrap = |a: usize, b: usize| (vec![(a, a, marker.to_owned()), (b, b, marker.to_owned())], n as isize, n as isize, 2 * n as isize);
    let unwrap = |a: usize, b: usize| (vec![(a - n, a, String::new()), (b, b + n, String::new())], -(n as isize), -(n as isize), -2 * n as isize);
    if !sel.is_empty() {
        let (a, b) = (sel.start(), sel.end());
        if b - a >= 2 * n && marked(marker, marker_run(buf, a, true, c).min(marker_run(buf, b, false, c))) {
            return (vec![(a, a + n, String::new()), (b - n, b, String::new())], 0, -2 * n as isize, -2 * n as isize);
        }
        return if a >= n && edge(a, b) { unwrap(a, b) } else { wrap(a, b) };
    }
    let head = sel.head;
    let (mut a, mut b) = (head, head);
    while a > 0 && is_word(buf.rope.char(a - 1)) {
        a -= 1;
    }
    while b < buf.len() && is_word(buf.rope.char(b)) {
        b += 1;
    }
    if a == b {
        let pair = head >= n && buf.text_of(head - n, head) == marker && buf.text_of(head, head + n) == marker;
        return if pair { (vec![(head - n, head + n, String::new())], -(n as isize), -(n as isize), -2 * n as isize) } else { (vec![(head, head, marker.repeat(2))], n as isize, n as isize, 2 * n as isize) };
    }
    if a >= n && edge(a, b) { unwrap(a, b) } else { wrap(a, b) }
}

pub fn toggle(buf: &mut Document, sels: &mut Vec<Sel>, marker: &str) -> bool {
    let mut order: Vec<Sel> = sels.clone();
    order.sort_by_key(|s| s.start());
    let (mut edits, mut after, mut shift) = (vec![], vec![], 0isize);
    for s in order {
        let (e, start_delta, end_delta, total) = toggle_one(buf, s, marker);
        let at = |p: usize, d: isize| (p as isize + shift + d).max(0) as usize;
        let (lo, hi) = (at(s.start(), start_delta), at(s.end(), end_delta));
        after.push(if s.head < s.anchor { Sel::new(hi, lo) } else { Sel::new(lo, hi) });
        edits.extend(e);
        shift += total;
    }
    if !buf.apply(sels, edits, Kind::Other, After::Map) {
        return false;
    }
    *sels = after;
    merge_sels(sels);
    buf.fix_after(sels);
    true
}

struct Heading {
    level: usize,
    title: String,
    line: usize,
    slug: String,
    omit: bool,
}

fn headings(text: &str) -> Vec<Heading> {
    let starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|m| m.0 + 1)).collect();
    let line_of = |at: usize| starts.partition_point(|s| *s <= at) - 1;
    let lines: Vec<&str> = text.split('\n').collect();
    let omit = |s: &str| s.contains("<!-- omit in toc -->") || s.contains("<!-- omit from toc -->");
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let (mut out, mut seen, mut open) = (vec![], std::collections::HashMap::new(), None::<(usize, String, usize, bool)>);
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                let line = line_of(range.start);
                let skip = omit(&text[range.clone()]) || line.checked_sub(1).is_some_and(|l| omit(lines[l].trim()) && lines[l].trim().starts_with("<!--"));
                open = Some((level as usize, String::new(), line, skip));
            }
            Event::Text(part) | Event::Code(part) => open.iter_mut().for_each(|h| h.1.push_str(&part)),
            Event::End(TagEnd::Heading(_)) => {
                let Some((level, title, line, omit)) = open.take() else { continue };
                let base = slug(&title);
                let count = seen.entry(base.clone()).or_insert(0);
                let slug = if *count == 0 { base } else { format!("{base}-{count}") };
                *count += 1;
                out.push(Heading { level, title: title.trim().to_owned(), line, slug, omit });
            }
            _ => {}
        }
    }
    out
}

fn levels(spec: &str) -> (usize, usize) {
    let parse = |s: &str| s.trim().parse::<usize>().ok().filter(|n| (1..=6).contains(n));
    match spec.split_once("..") {
        Some((a, b)) => (parse(a).unwrap_or(1), parse(b).unwrap_or(6)),
        None => parse(spec).map_or((1, 6), |n| (n, n)),
    }
}

fn toc(text: &str, at: usize, spec: &str) -> Vec<String> {
    let (low, high) = levels(spec);
    let all = headings(text);
    let title = all.first().filter(|h| h.level == 1 && h.line < at).map(|h| h.line);
    let kept: Vec<&Heading> = all.iter().filter(|h| !h.omit && Some(h.line) != title && (low..=high).contains(&h.level)).collect();
    let top = kept.iter().map(|h| h.level).min().unwrap_or(1);
    kept.iter().map(|h| format!("{}- [{}](#{})", "  ".repeat(h.level - top), h.title.replace('[', "\\[").replace(']', "\\]"), h.slug)).collect()
}

fn is_toc_line(line: &str) -> bool {
    item(line).is_some_and(|it| {
        let body = line[it.content..].trim();
        it.marker.is_some() && it.quote.is_empty() && body.starts_with('[') && body.ends_with(')') && body.contains("](#")
    })
}

fn find_toc(lines: &[&str]) -> Option<(usize, usize)> {
    let fence = fenced(lines.iter().copied());
    let first = (0..lines.len()).find(|&i| !fence[i] && is_toc_line(lines[i]))?;
    let last = (first..lines.len()).take_while(|&i| !fence[i] && is_toc_line(lines[i])).last()?;
    Some((first, last))
}

pub fn create_toc(buf: &mut Document, sels: &mut Vec<Sel>, spec: &str) -> bool {
    let Some(sel) = sels.first().copied() else { return false };
    let lines = toc(&buf.rope.to_string(), buf.line_of(sel.start()), spec);
    if lines.is_empty() {
        crate::ui::notify_info("There are no headings for a table of contents.");
        return false;
    }
    *sels = vec![sel];
    buf.apply(sels, vec![(sel.start(), sel.end(), lines.join("\n"))], Kind::Other, After::Carets)
}

pub fn update_toc(buf: &mut Document, sels: &mut Vec<Sel>, spec: &str) -> bool {
    let text = buf.rope.to_string();
    let lines: Vec<&str> = text.split('\n').collect();
    let Some((first, last)) = find_toc(&lines) else { return false };
    let new = toc(&text, first, spec);
    !new.is_empty() && replace_lines(buf, sels, first, last, &new.join("\n"))
}

pub const COMMANDS: [Command; 7] = [
    Command::MarkdownToggleBold,
    Command::MarkdownToggleItalic,
    Command::MarkdownToggleStrikethrough,
    Command::MarkdownToggleCodeSpan,
    Command::MarkdownFormatTable,
    Command::MarkdownCreateToc,
    Command::MarkdownUpdateToc,
];

pub fn exec(cmd: &Command, buf: &mut Document, sels: &mut Vec<Sel>, spec: &str) -> bool {
    match cmd {
        Command::MarkdownToggleBold => toggle(buf, sels, "**"),
        Command::MarkdownToggleItalic => toggle(buf, sels, "*"),
        Command::MarkdownToggleStrikethrough => toggle(buf, sels, "~~"),
        Command::MarkdownToggleCodeSpan => toggle(buf, sels, "`"),
        Command::MarkdownFormatTable => format_table_at(buf, sels),
        Command::MarkdownCreateToc => create_toc(buf, sels, spec),
        Command::MarkdownUpdateToc => update_toc(buf, sels, spec),
        _ => false,
    }
}

fn cjk(c: char) -> bool {
    matches!(c as u32, 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0x20000..=0x2FFFF)
}

pub fn count(text: impl Iterator<Item = char>) -> (usize, usize) {
    let (mut words, mut chars, mut inside) = (0, 0, false);
    for c in text {
        if !matches!(c, '\n' | '\r') {
            chars += 1;
        }
        if cjk(c) {
            words += 1;
            inside = false;
        } else if c.is_whitespace() {
            inside = false;
        } else if !inside {
            words += 1;
            inside = true;
        }
    }
    (words, chars)
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Count {
    pub words: usize,
    pub chars: usize,
    pub selected: Option<(usize, usize)>,
}

fn count_all(rope: &ropey::Rope, ranges: &[(usize, usize)]) -> Count {
    let (words, chars) = count(rope.chars());
    let selected = (!ranges.is_empty()).then(|| ranges.iter().map(|&(a, b)| count(rope.slice(a..b).chars())).fold((0, 0), |x, y| (x.0 + y.0, x.1 + y.1)));
    Count { words, chars, selected }
}

type Key = (u64, u64, Vec<(usize, usize)>);

#[derive(Default)]
pub struct Words {
    key: Option<Key>,
    at: f64,
    rx: Option<Receiver<(u64, Count)>>,
    shown: Option<(u64, Count)>,
}

impl Words {
    pub fn update(&mut self, doc: u64, buf: &Document, sels: &[Sel], now: f64, ctx: &egui::Context) -> Option<Count> {
        if let Some(got) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.shown = Some(got);
            self.rx = None;
        }
        let ranges: Vec<(usize, usize)> = sels.iter().filter(|s| !s.is_empty()).map(|s| (s.start().min(buf.len()), s.end().min(buf.len()))).collect();
        let key = (doc, buf.version, ranges);
        if self.key.as_ref() != Some(&key) && self.rx.is_none() {
            let wait = 0.3 - (now - self.at);
            if wait <= 0.0 || self.shown.is_none_or(|s| s.0 != doc) {
                let (tx, rx) = std::sync::mpsc::channel();
                let (rope, ranges, ctx) = (buf.rope.clone(), key.2.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let _ = tx.send((doc, count_all(&rope, &ranges)));
                    ctx.request_repaint();
                });
                (self.key, self.at, self.rx) = (Some(key), now, Some(rx));
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
            }
        }
        self.shown.filter(|s| s.0 == doc).map(|s| s.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> (Document, Vec<Sel>) {
        let at = text.find('^').unwrap();
        let pos = text[..at].chars().count();
        (Document::from_text(&text.replacen('^', "", 1), "t.md".into()), vec![Sel::caret(pos)])
    }

    fn shown(buf: &Document, sels: &[Sel]) -> String {
        let mut text = buf.rope.to_string();
        let mut marks: Vec<(usize, char)> = sels.iter().flat_map(|s| if s.is_empty() { vec![(s.head, '^')] } else { vec![(s.start(), '['), (s.end(), ']')] }).collect();
        marks.sort_by_key(|m| std::cmp::Reverse(m.0));
        for (pos, c) in marks {
            let byte = text.char_indices().nth(pos).map_or(text.len(), |(b, _)| b);
            text.insert(byte, c);
        }
        text
    }

    fn run(text: &str, f: impl Fn(&mut Document, &mut Vec<Sel>) -> bool) -> String {
        let (mut buf, mut sels) = doc(text);
        f(&mut buf, &mut sels);
        shown(&buf, &sels)
    }

    fn enter_on(text: &str) -> String {
        run(text, enter)
    }

    fn tab_on(text: &str, shift: bool) -> String {
        run(text, |b, s| tab(b, s, shift, "  ", true))
    }

    #[test]
    fn enter_continues_every_marker() {
        assert_eq!(enter_on("- one^"), "- one\n- ^");
        assert_eq!(enter_on("* one^"), "* one\n* ^");
        assert_eq!(enter_on("+ one^"), "+ one\n+ ^");
        assert_eq!(enter_on("1. one^"), "1. one\n2. ^");
        assert_eq!(enter_on("1) one^"), "1) one\n2) ^");
        assert_eq!(enter_on("- [x] done^"), "- [x] done\n- [ ] ^");
        assert_eq!(enter_on("- [ ] todo^"), "- [ ] todo\n- [ ] ^");
        assert_eq!(enter_on("> quoted^"), "> quoted\n> ^");
        assert_eq!(enter_on("> - in quote^"), "> - in quote\n> - ^");
        assert_eq!(enter_on("- split^ here"), "- split\n- ^here");
        assert_eq!(enter_on("plain^"), "plain^");
        assert_eq!(enter_on("```\n- code^\n```"), "```\n- code^\n```");
        let (mut buf, mut sels) = doc("x^");
        assert!(!enter(&mut buf, &mut sels));
    }

    #[test]
    fn enter_renumbers_following_items() {
        assert_eq!(enter_on("1. a^\n2. b\n3. c"), "1. a\n2. ^\n3. b\n4. c");
        assert_eq!(enter_on("01. a^\n02. b\n03. c"), "01. a\n02. ^\n03. b\n04. c");
        assert_eq!(enter_on("08. a^\n09. b"), "08. a\n09. ^\n10. b");
        assert_eq!(enter_on("9. a^\n10. b"), "9. a\n10. ^\n11. b");
    }

    #[test]
    fn enter_on_an_empty_item_ends_or_outdents_the_list() {
        assert_eq!(enter_on("- a\n- ^"), "- a\n^");
        assert_eq!(enter_on("> ^"), "^");
        assert_eq!(enter_on("> - a\n> - ^"), "> - a\n> ^");
        assert_eq!(enter_on("- a\n  - b\n  - ^"), "- a\n  - b\n- ^");
        assert_eq!(enter_on("1. a\n   - b\n   - ^\n2. c"), "1. a\n   - b\n2. ^\n3. c");
    }

    #[test]
    fn enter_is_one_undo_step_and_handles_two_cursors() {
        let (mut buf, mut sels) = doc("- a^\n- b");
        sels.push(Sel::caret(buf.len()));
        assert!(enter(&mut buf, &mut sels));
        assert_eq!(shown(&buf, &sels), "- a\n- ^\n- b\n- ^");
        buf.undo(&mut sels);
        assert_eq!(buf.rope.to_string(), "- a\n- b");
    }

    #[test]
    fn tab_indents_and_outdents_items() {
        assert_eq!(tab_on("- a\n- ^", false), "- a\n  - ^");
        assert_eq!(tab_on("1. a\n2. ^b\n3. c", false), "1. a\n   1. ^b\n2. c");
        assert_eq!(tab_on("1. a\n   1. ^b\n2. c", true), "1. a\n2. ^b\n3. c");
        assert_eq!(tab_on("- a\n- b^c", false), "- a\n- b^c");
    }

    #[test]
    fn toggles_bold_and_italic() {
        let bold = |t: &str| run(t, |b, s| toggle(b, s, "**"));
        let italic = |t: &str| run(t, |b, s| toggle(b, s, "*"));
        assert_eq!(bold("say he^llo now"), "say **he^llo** now");
        assert_eq!(bold("say **he^llo** now"), "say he^llo now");
        assert_eq!(bold("a ^ b"), "a **^** b");
        assert_eq!(bold("a **^** b"), "a ^ b");
        assert_eq!(italic("**he^llo**"), "***he^llo***");
        assert_eq!(italic("***he^llo***"), "**he^llo**");
        assert_eq!(italic("*he^llo*"), "he^llo");
        let (mut buf, mut sels) = doc("^two words here");
        sels[0] = Sel::new(0, 9);
        toggle(&mut buf, &mut sels, "**");
        assert_eq!(shown(&buf, &sels), "**[two words]** here");
        toggle(&mut buf, &mut sels, "**");
        assert_eq!(shown(&buf, &sels), "[two words] here");
        let (mut buf, mut sels) = doc("^**two words** here");
        sels[0] = Sel::new(0, 13);
        toggle(&mut buf, &mut sels, "**");
        assert_eq!(shown(&buf, &sels), "[two words] here");
        let (mut buf, mut sels) = doc("^a b");
        sels.push(Sel::caret(2));
        toggle(&mut buf, &mut sels, "`");
        assert_eq!(shown(&buf, &sels), "`^a` `^b`");
        buf.undo(&mut sels);
        assert_eq!(buf.rope.to_string(), "a b");
    }

    #[test]
    fn formats_tables_with_alignment_wide_characters_and_pipes() {
        let lines: Vec<String> = ["|a|b|c|", "|:-|:-:|-:|", "|中文|`x|y`|1|", "|long text|\\||22|"].iter().map(|s| s.to_string()).collect();
        let want = [format!("| a{}|   b   |   c |", " ".repeat(9)), "| :-------- | :---: | --: |".into(), format!("| 中文{}| `x|y` |   1 |", " ".repeat(6)), "| long text |  \\|   |  22 |".into()];
        assert_eq!(format_table(&lines), want);
        let doc_text = "x\n\n|a|b|\n|-|-|\n|1|2|\n\n```\n|a|b|\n|-|-|\n```^";
        assert_eq!(run(doc_text, |b, s| format_tables(b, s, None)), "x\n\n| a   | b   |\n| --- | --- |\n| 1   | 2   |\n\n```\n|a|b|\n|-|-|\n```^");
        assert_eq!(run("^|a|b|\n|-|-|\n|1|2|", format_table_at), "| ^a   | b   |\n| --- | --- |\n| 1   | 2   |");
    }

    #[test]
    fn tab_moves_between_table_cells_and_adds_a_row() {
        assert_eq!(tab_on("^|a|b|\n|-|-|\n|1|2|", false), "| a   | [b]   |\n| --- | --- |\n| 1   | 2   |");
        assert_eq!(tab_on("^|a|b|\n|-|-|\n|1|2|", true), "| [a]   | b   |\n| --- | --- |\n| 1   | 2   |");
        assert_eq!(tab_on("|a|b|\n|-|-|\n|1|^2|", true), "| a   | b   |\n| --- | --- |\n| [1]   | 2   |");
        assert_eq!(tab_on("|a|b|\n|-|-|\n|1|2^|", false), "| a   | b   |\n| --- | --- |\n| 1   | 2   |\n| ^    |     |");
    }

    #[test]
    fn creates_and_updates_the_table_of_contents() {
        let text = "# Title\n\n^\n\n## Intro\n```\n# not a heading\n```\n## Intro\n### Deep `code`\n## Skip <!-- omit in toc -->\n";
        let made = run(text, |b, s| create_toc(b, s, "1..6"));
        assert_eq!(made, "# Title\n\n- [Intro](#intro)\n- [Intro](#intro-1)\n  - [Deep code](#deep-code)^\n\n## Intro\n```\n# not a heading\n```\n## Intro\n### Deep `code`\n## Skip <!-- omit in toc -->\n");
        let stale = "# Title\n\n- [Old](#old)\n- [Gone](#gone)\n\n## New^\n## New\n";
        assert_eq!(run(stale, |b, s| update_toc(b, s, "2..6")), "# Title\n\n- [New](#new)\n- [New](#new-1)\n\n## New^\n## New\n");
        assert_eq!(run("- [link](https://x)\n# A^", |b, s| update_toc(b, s, "1..6")), "- [link](https://x)\n# A^");
        assert_eq!(levels("2..3"), (2, 3));
        assert_eq!(levels("junk"), (1, 6));
    }

    #[test]
    fn counts_words_with_cjk_and_selection() {
        assert_eq!(count("hello  world\nfoo".chars()), (3, 15));
        assert_eq!(count("中文字 and 日本".chars()), (6, 10));
        let rope = ropey::Rope::from_str("one two three");
        assert_eq!(count_all(&rope, &[(0, 7)]), Count { words: 3, chars: 13, selected: Some((2, 7)) });
        assert_eq!(count_all(&rope, &[]).selected, None);
    }
}
