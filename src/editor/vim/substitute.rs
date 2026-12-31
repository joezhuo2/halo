use crate::editor::buffer::Document;

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Sub {
    pub pattern: String,
    pub with: String,
    pub global: bool,
    pub confirm: bool,
    pub count: bool,
    pub quiet: bool,
    ignore: Option<bool>,
}

pub fn literal(text: &str) -> String {
    let mut out = String::from("\\V");
    for c in text.chars() {
        if matches!(c, '\\' | '^' | '$') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

impl Sub {
    pub fn parse(args: &str, last: Option<&Self>, pattern: Option<&str>) -> Result<Self, String> {
        let mut rest = args.chars();
        let Some(delim) = rest.next() else {
            return last.cloned().map(|s| Self { global: false, confirm: false, count: false, quiet: false, ignore: None, ..s }).ok_or_else(|| "There is no earlier :s to repeat.".into());
        };
        let mut parts = vec![String::new()];
        while let Some(c) = rest.next() {
            let full = parts.len() == 2;
            let part = parts.last_mut().unwrap();
            match c {
                '\\' => match rest.next() {
                    Some(d) if d == delim => part.push(d),
                    Some(d) => part.extend(['\\', d]),
                    None => part.push('\\'),
                },
                c if c == delim && full => break,
                c if c == delim => parts.push(String::new()),
                c => part.push(c),
            }
        }
        let mut sub = Self { with: parts.get(1).cloned().unwrap_or_default(), pattern: parts.swap_remove(0), ..Self::default() };
        if sub.pattern.is_empty() {
            sub.pattern = pattern.ok_or("There is no earlier search pattern to use.")?.to_owned();
        }
        if sub.with.starts_with("\\=") {
            return Err("An expression (\\=) as the :s replacement is not supported.".into());
        }
        sub.with = tilde(&sub.with, last.map_or("", |s| &s.with));
        for (at, flag) in rest.as_str().trim().chars().enumerate() {
            match flag {
                '&' if at == 0 => {
                    if let Some(s) = last {
                        sub = Self { pattern: sub.pattern, with: sub.with, ..s.clone() };
                    }
                }
                'g' => sub.global = true,
                'c' => sub.confirm = true,
                'n' => sub.count = true,
                'e' => sub.quiet = true,
                'i' => sub.ignore = Some(true),
                'I' => sub.ignore = Some(false),
                c if c.is_ascii_digit() || c == ' ' => return Err("A line count after :s is not supported. Use a range, such as :.,+2s/a/b/.".into()),
                c => return Err(format!("The :s flag \"{c}\" is not supported. Use g, i, I, c, n, e or &.")),
            }
        }
        Ok(sub)
    }

    pub fn edits(&self, buf: &Document, (first, last): (usize, usize)) -> Result<Vec<(usize, usize, String)>, String> {
        let (source, ignore) = translate(&self.pattern)?;
        let flags = if self.ignore.or(ignore).unwrap_or(false) { "(?mi)" } else { "(?m)" };
        let re = fancy_regex::RegexBuilder::new(&format!("{flags}{source}")).backtrack_limit(1_000_000 + buf.rope.len_bytes() * 8).build().map_err(|e| format!("The pattern {} is not valid: {e}", self.pattern))?;
        let base = buf.line_start(first);
        let end = buf.line_end(last);
        let limit = buf.rope.char_to_byte(end) - buf.rope.char_to_byte(base);
        let last_line = buf.lines() - 1;
        let last_line = if last_line > 0 && buf.line_len(last_line) == 0 { last_line - 1 } else { last_line };
        let hay = buf.text_of(base, if self.pattern.contains("\\n") { buf.line_end(last_line).max(end) } else { end });
        let mut out = vec![];
        let (mut from, mut taken, mut line) = (0, None, None);
        let (mut byte, mut chars) = (0, base);
        let (mut seen, mut start) = (0, 0);
        while from <= limit {
            let found = re.captures_from_pos(&hay, from).map_err(|e| format!("The pattern {} is too slow to match: {e}", self.pattern))?;
            let Some(caps) = found else { break };
            let Some(m) = caps.get(0).filter(|m| m.start() <= limit) else { break };
            let (a, b) = (m.start(), m.end());
            if let Some(i) = hay[seen..a].rfind('\n') {
                start = seen + i + 1;
            }
            seen = a;
            let eol = |at: usize| hay[at..].find('\n').map_or(hay.len(), |i| at + i);
            let skip = a == b && (taken == Some(a) || (line == Some(start) && matches!(hay.as_bytes().get(a), None | Some(b'\n'))));
            if !skip {
                chars += hay[byte..a].chars().count();
                let to = chars + hay[a..b].chars().count();
                out.push((chars, to, expand(&self.with, &caps)));
                (byte, chars) = (b, to);
                (taken, line) = (Some(b), Some(start));
            }
            from = match skip || self.global {
                true if a == b => a + hay[a..].chars().next().map_or(1, char::len_utf8),
                true => b,
                false if b <= eol(a) + 1 => eol(a) + 1,
                false => eol(b) + 1,
            };
        }
        Ok(out)
    }
}

fn tilde(with: &str, last: &str) -> String {
    let (mut out, mut chars) = (String::new(), with.chars());
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(['\\'].into_iter().chain(chars.next())),
            '~' => out.push_str(last),
            c => out.push(c),
        }
    }
    out
}

fn expand(with: &str, caps: &fancy_regex::Captures) -> String {
    let (mut out, mut once, mut all) = (String::new(), None, None);
    let mut put = |text: &str, once: &mut Option<bool>, all: Option<bool>| {
        for c in text.chars() {
            match once.take().or(all) {
                Some(true) => out.extend(c.to_uppercase()),
                Some(false) => out.extend(c.to_lowercase()),
                None => out.push(c),
            }
        }
    };
    let group = |i: usize| caps.get(i).map_or("", |m| m.as_str());
    let mut chars = with.chars();
    while let Some(c) = chars.next() {
        match c {
            '&' => put(group(0), &mut once, all),
            '\\' => match chars.next() {
                Some(d) if d.is_ascii_digit() => put(group(d as usize - '0' as usize), &mut once, all),
                Some('r' | 'n') => put("\n", &mut once, all),
                Some('t') => put("\t", &mut once, all),
                Some('u') => once = Some(true),
                Some('l') => once = Some(false),
                Some('U') => all = Some(true),
                Some('L') => all = Some(false),
                Some('e' | 'E') => (once, all) = (None, None),
                Some(d) => put(d.encode_utf8(&mut [0; 4]), &mut once, all),
                None => put("\\", &mut once, all),
            },
            c => put(c.encode_utf8(&mut [0; 4]), &mut once, all),
        }
    }
    out
}

fn set(rest: &[char]) -> Option<(String, usize)> {
    let negated = rest.first() == Some(&'^');
    let (mut out, mut i) = (String::from(if negated { "[^" } else { "[" }), usize::from(negated));
    if rest.get(i) == Some(&']') {
        out.push_str("\\]");
        i += 1;
    }
    loop {
        let c = *rest.get(i)?;
        i += 1;
        match c {
            ']' => {
                out.push_str(if negated { "\\n]" } else { "]" });
                return Some((out, i));
            }
            '\\' => match *rest.get(i)? {
                d @ ('n' | 't' | 'r' | '\\' | ']' | '^' | '-') => {
                    out.extend(['\\', d]);
                    i += 1;
                }
                _ => out.push_str("\\\\"),
            },
            '[' if rest.get(i) == Some(&':') => {
                let end = (i..rest.len()).find(|&e| rest[e] == ']')?;
                out.push('[');
                out.extend(&rest[i..=end]);
                i = end + 1;
            }
            '[' | '&' | '~' => out.extend(['\\', c]),
            c => out.push(c),
        }
    }
}

pub fn translate(vim: &str) -> Result<(String, Option<bool>), String> {
    let chars: Vec<char> = vim.chars().collect();
    let (mut out, mut ignore, mut mode) = (String::new(), None, 'm');
    let (mut fresh, mut atom, mut i) = (true, false, 0);
    let unsupported = |what: &str| Err(format!("{what} is not supported in a :s pattern."));
    while i < chars.len() {
        let mut c = chars[i];
        i += 1;
        let escaped = c == '\\';
        if escaped {
            c = *chars.get(i).ok_or("The :s pattern ends with a single backslash.")?;
            i += 1;
        }
        if escaped && c.is_ascii_alphanumeric() || escaped && c == '_' {
            let piece = match c {
                'v' | 'm' | 'M' | 'V' => {
                    mode = c;
                    continue;
                }
                'c' | 'C' => {
                    ignore = Some(c == 'c');
                    continue;
                }
                'd' => "[0-9]",
                'D' => "[^0-9\\n]",
                'w' => "[0-9A-Za-z_]",
                'W' => "[^0-9A-Za-z_\\n]",
                's' => "[ \\t]",
                'S' => "[^ \\t\\n]",
                'a' => "[A-Za-z]",
                'l' => "[a-z]",
                'u' => "[A-Z]",
                'x' => "[0-9A-Fa-f]",
                'h' => "[A-Za-z_]",
                'n' => "\\n",
                't' => "\\t",
                'r' => "\\r",
                '1'..='9' => &format!("(?:\\{c})"),
                'z' | '_' => return unsupported(&format!("\\{c}{}", chars.get(i).copied().unwrap_or_default())),
                _ => return unsupported(&format!("\\{c}")),
            };
            out.push_str(piece);
            (fresh, atom) = (false, true);
            continue;
        }
        let very = mode == 'v';
        let ends = || matches!(chars[i..], [] | ['\\', '|' | ')' | 'n', ..]);
        let special = match c {
            '(' | ')' | '|' | '+' | '?' | '=' | '{' | '<' | '>' | '@' | '%' | '&' => very != escaped,
            '*' | '.' | '[' | '~' => matches!(mode, 'v' | 'm') != escaped,
            '^' => !escaped && (very || fresh),
            '$' => !escaped && (very || ends()),
            _ => false,
        };
        if !special || (c == '*' && !atom) {
            out.push_str(&fancy_regex::escape(c.encode_utf8(&mut [0; 4])));
            (fresh, atom) = (false, true);
            continue;
        }
        let mut next = (false, true);
        match c {
            '(' | '|' => {
                out.push(c);
                next = (true, false);
            }
            '%' if chars.get(i) == Some(&'(') => {
                i += 1;
                out.push_str("(?:");
                next = (true, false);
            }
            '^' | '$' => {
                out.push(c);
                next = (false, false);
            }
            ')' | '+' | '*' | '.' => out.push(c),
            '?' | '=' => out.push('?'),
            '<' => out.push_str("\\b(?=\\w)"),
            '>' => out.push_str("\\b(?<=\\w)"),
            '[' => match set(&chars[i..]) {
                Some((text, used)) => {
                    out.push_str(&text);
                    i += used;
                }
                None => out.push_str("\\["),
            },
            '{' => {
                let end = (i..chars.len()).find(|&e| chars[e] == '}').ok_or("The :s pattern has a { without a }.")?;
                let body: String = chars[i..end].iter().collect();
                i = end + 1;
                let body = body.strip_suffix('\\').unwrap_or(&body);
                let (body, lazy) = body.strip_prefix('-').map_or((body, ""), |b| (b, "?"));
                if !body.chars().all(|c| c.is_ascii_digit() || c == ',') {
                    return unsupported(&format!("\\{{{body}}}"));
                }
                match body {
                    "" | "," => out.push('*'),
                    _ if body.starts_with(',') => out.push_str(&format!("{{0{body}}}")),
                    _ => out.push_str(&format!("{{{body}}}")),
                }
                out.push_str(lazy);
            }
            '~' => return unsupported("~"),
            _ => return unsupported(&format!("\\{c}")),
        }
        (fresh, atom) = next;
    }
    Ok((out, ignore))
}
