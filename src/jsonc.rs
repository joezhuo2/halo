use serde_json::{Map, Value};
use std::ops::Range;

pub fn load(path: &std::path::Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} could not be read, so it was not changed: {e}", path.display())),
    }
}

pub fn write(path: &std::path::Path, text: &str) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("Could not write {}: {e}", path.display());
    let Some((dir, root)) = path.parent().and_then(|dir| Some((dir, dir.parent()?))) else { return Err(format!("{} has no folder.", path.display())) };
    std::fs::create_dir_all(dir).map_err(failed)?;
    if !path.exists() {
        let inside = dir.canonicalize().and_then(|dir| Ok(dir.starts_with(root.canonicalize()?))).map_err(failed)?;
        if !inside || path.symlink_metadata().is_ok() {
            return Err(format!("{} is a link to a place outside the folder, so it was not created.", path.display()));
        }
    }
    std::fs::write(path, text).map_err(failed)
}

pub fn list_start(text: &str, key: &str) -> Option<usize> {
    let open = skip(text, text.len() - text.trim_start_matches('\u{feff}').len());
    let found = members(text, text[open..].starts_with('{').then_some(open)?)?.0.into_iter().rfind(|m| m.key == key)?;
    text[found.value.start..].starts_with('[').then_some(found.value.start + 1)
}

pub fn parse(text: &str) -> Result<Value, String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                out.push(c);
                while let Some(s) = chars.next() {
                    out.push(s);
                    if s == '\\' {
                        out.extend(chars.next());
                    } else if s == '"' {
                        break;
                    }
                }
            }
            '/' if chars.peek() == Some(&'/') => while chars.next_if(|&n| n != '\n').is_some() {},
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = ' ';
                for n in chars.by_ref() {
                    if previous == '*' && n == '/' {
                        break;
                    }
                    previous = n;
                }
            }
            '}' | ']' => {
                let end = out.trim_end().len();
                if out[..end].ends_with(',') {
                    out.remove(end - 1);
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    serde_json::from_str(&out).map_err(|e| e.to_string())
}

struct Member {
    key: String,
    start: usize,
    value: Range<usize>,
    comma: Option<usize>,
}

fn skip(text: &str, mut at: usize) -> usize {
    loop {
        let rest = &text[at..];
        at += rest.len() - rest.trim_start().len();
        let rest = &text[at..];
        if rest.starts_with("//") {
            at += rest.find('\n').unwrap_or(rest.len());
        } else if let Some(body) = rest.strip_prefix("/*") {
            at += body.find("*/").map_or(rest.len(), |end| end + 4);
        } else {
            return at;
        }
    }
}

fn string_end(text: &str, at: usize) -> Option<usize> {
    let mut chars = text[at..].char_indices().skip(1);
    while let Some((offset, c)) = chars.next() {
        match c {
            '\\' => _ = chars.next(),
            '"' => return Some(at + offset + 1),
            _ => {}
        }
    }
    None
}

fn value_end(text: &str, mut at: usize) -> Option<usize> {
    let mut depth = 0;
    loop {
        match text[at..].chars().next()? {
            '"' => at = string_end(text, at)?,
            '{' | '[' => {
                depth += 1;
                at += 1;
            }
            '}' | ']' => {
                depth -= 1;
                at += 1;
            }
            ',' | ':' => at += 1,
            _ => at += text[at..].find(|c: char| c.is_whitespace() || ",:]}/".contains(c)).filter(|len| *len > 0)?,
        }
        if depth <= 0 {
            return Some(at);
        }
        at = skip(text, at);
    }
}

fn members(text: &str, open: usize) -> Option<(Vec<Member>, usize)> {
    let mut members = vec![];
    let mut at = skip(text, open + 1);
    while !text[at..].starts_with('}') {
        let start = at;
        if !text[start..].starts_with('"') {
            return None;
        }
        let end = string_end(text, start)?;
        let key = serde_json::from_str(&text[start..end]).ok()?;
        at = skip(text, end);
        at = skip(text, at + text[at..].starts_with(':').then_some(1)?);
        let value = at..value_end(text, at)?;
        at = skip(text, value.end);
        let comma = text[at..].starts_with(',').then_some(at);
        if comma.is_some() {
            at = skip(text, at + 1);
        }
        members.push(Member { key, start, value, comma });
    }
    Some((members, at))
}

fn indent_at(text: &str, at: usize) -> (&str, bool) {
    let line = &text[text[..at].rfind('\n').map_or(0, |n| n + 1)..at];
    let indent = &line[..line.len() - line.trim_start_matches([' ', '\t']).len()];
    (indent, indent.len() == line.len())
}

fn line_tail(text: &str, mut at: usize) -> usize {
    let mut end = at;
    loop {
        let rest = &text[at..];
        at += rest.len() - rest.trim_start_matches([' ', '\t']).len();
        let rest = &text[at..];
        if rest.starts_with("//") {
            return at + rest.split('\n').next().unwrap_or(rest).trim_end().len();
        }
        let Some(close) = rest.strip_prefix("/*").and_then(|r| r.find("*/")).filter(|n| !rest[..*n + 2].contains('\n')) else {
            return end;
        };
        at += close + 4;
        end = at;
    }
}

struct Style<'a> {
    unit: &'a str,
    newline: &'a str,
}

impl Style<'_> {
    fn write(&self, value: &Value, indent: &str, flat: bool) -> Option<String> {
        if flat {
            return serde_json::to_string(value).ok();
        }
        let mut out = vec![];
        let format = serde_json::ser::PrettyFormatter::with_indent(self.unit.as_bytes());
        serde::Serialize::serialize(value, &mut serde_json::Serializer::with_formatter(&mut out, format)).ok()?;
        Some(String::from_utf8(out).ok()?.replace('\n', &format!("{}{indent}", self.newline)))
    }
}

fn edits(text: &str, open: usize, old: &Map<String, Value>, new: &Map<String, Value>, style: &Style, out: &mut Vec<(Range<usize>, String)>) -> Option<()> {
    let (members, close) = members(text, open)?;
    let lines = members.is_empty() || text[open..close].contains('\n');
    let outer = indent_at(text, close);
    let outer = if outer.1 { outer.0 } else { indent_at(text, open).0 };
    let inner = members.iter().map(|m| indent_at(text, m.start)).find(|i| i.1).map_or_else(|| format!("{outer}{}", style.unit), |i| i.0.to_owned());
    for (index, m) in members.iter().enumerate() {
        let Some(value) = new.get(&m.key) else {
            let after = m.comma.map_or(m.value.end, |comma| comma + 1);
            let line_end = after + text[after..].find('\n').map_or(text.len() - after, |n| n + 1);
            let joined = m.comma.is_none_or(|comma| text[m.value.end..comma].trim().is_empty());
            if joined && indent_at(text, m.start).1 && text[after..line_end].trim().is_empty() {
                out.push((m.start - indent_at(text, m.start).0.len()..line_end, String::new()));
            } else if joined {
                let spaces = text[after..].len() - text[after..].trim_start_matches([' ', '\t']).len();
                let last = text[after + spaces..].starts_with('}') && index.checked_sub(1).is_some_and(|i| new.contains_key(&members[i].key));
                let start = if last { text[..m.start].trim_end_matches([' ', '\t']).len() } else { m.start };
                out.push((start..after + spaces, String::new()));
            } else {
                out.push((m.start..m.value.end, String::new()));
                out.extend(m.comma.map(|comma| (comma..comma + 1, String::new())));
            }
            continue;
        };
        let before = old.get(&m.key)?;
        if before == value || members[index + 1..].iter().any(|later| later.key == m.key) {
            continue;
        }
        match (before, value) {
            (Value::Object(before), Value::Object(value)) => edits(text, m.value.start, before, value, style, out)?,
            _ => {
                let flat = !lines || value.is_array() && before.as_array().is_some_and(|a| !a.is_empty()) && !text[m.value.clone()].contains('\n');
                out.push((m.value.clone(), style.write(value, &inner, flat)?));
            }
        }
    }
    let kept = members.iter().rfind(|m| new.contains_key(&m.key));
    let trailing = members.last().is_some_and(|m| m.comma.is_some());
    let added: Vec<(&String, &Value)> = new.iter().filter(|(key, _)| !members.iter().any(|m| m.key == **key)).collect();
    if added.is_empty() {
        if let Some(comma) = kept.and_then(|m| m.comma).filter(|_| !trailing) {
            out.push((comma..comma + 1, String::new()));
        }
        return Some(());
    }
    if let Some(m) = kept.filter(|m| m.comma.is_none()) {
        out.push((m.value.end..m.value.end, ",".into()));
    }
    let at = line_tail(text, kept.map_or(open + 1, |m| m.comma.map_or(m.value.end, |comma| comma + 1)));
    let mut fresh = String::new();
    for (index, (key, value)) in added.iter().enumerate() {
        match (lines, index == 0 && kept.is_none()) {
            (true, _) => fresh.push_str(&format!("{}{inner}", style.newline)),
            (false, false) => fresh.push(' '),
            (false, true) => {}
        }
        fresh.push_str(&format!("{}: {}", serde_json::to_string(key).ok()?, style.write(value, &inner, !lines)?));
        if trailing || index + 1 < added.len() {
            fresh.push(',');
        }
    }
    if lines && !text[at..close].contains('\n') {
        fresh.push_str(&format!("{}{outer}", style.newline));
    }
    out.push((at..at, fresh));
    Some(())
}

pub fn merge(text: &str, new: &Map<String, Value>) -> Option<String> {
    let Ok(Value::Object(old)) = parse(text) else { return None };
    let open = skip(text, text.len() - text.trim_start_matches('\u{feff}').len());
    if !text[open..].starts_with('{') {
        return None;
    }
    let first = members(text, open)?.0.first().map(|m| indent_at(text, m.start)).filter(|i| i.1 && !i.0.is_empty());
    let style = Style { unit: first.map_or("  ", |i| i.0), newline: if text.contains("\r\n") { "\r\n" } else { "\n" } };
    let mut changes = vec![];
    edits(text, open, &old, new, &style, &mut changes)?;
    changes.sort_by_key(|(range, _)| (range.start, range.end));
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for (range, fresh) in changes {
        out.push_str(text.get(at..range.start)?);
        out.push_str(&fresh);
        at = range.end;
    }
    out.push_str(&text[at..]);
    parse(&out).is_ok_and(|v| v.as_object() == Some(new)).then_some(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn strips_comments_and_trailing_commas_outside_strings() {
        assert_eq!(super::parse(r#"{"a": "x\"//y", "b": [1, 2 , ] }"#).unwrap(), json!({"a": "x\"//y", "b": [1, 2]}));
        assert_eq!(super::parse("\u{feff}{ // c\n \"a\": 1, /* b */ \"c\": \"/*\", // d\n }").unwrap(), json!({"a": 1, "c": "/*"}));
        assert!(super::parse("{ not json").is_err());
    }

    fn merged(text: &str, new: serde_json::Value) -> String {
        super::merge(text, new.as_object().unwrap()).unwrap_or_else(|| panic!("no merge for {text:?} and {new}"))
    }

    #[test]
    fn a_merge_touches_only_what_changed() {
        let text = "\u{feff}// top\r\n{\r\n    // \"b\": 9,\r\n    \"b\": 1, // one\r\n    \"s\": \"\\\"b\\\": 2 // no\",\r\n    /* a */ \"a\": {\"x\": 1, \"y\": [1, 2]},\r\n    \"last\": true,\r\n}";
        let s = "\"b\": 2 // no";
        assert_eq!(merged(text, json!({"b": 1, "s": s, "a": {"x": 1, "y": [1, 2]}, "last": true})), text);
        assert_eq!(merged(text, json!({"b": 5, "s": s, "a": {"x": 2, "y": [1, 2, 3]}, "last": true})), text.replace("\"b\": 1, // one", "\"b\": 5, // one").replace("{\"x\": 1, \"y\": [1, 2]}", "{\"x\": 2, \"y\": [1,2,3]}"));
        assert_eq!(
            merged(text, json!({"b": 1, "s": s, "a": {"x": 1, "z": {"k": 1}}, "last": true, "new": {"n": [1]}})),
            text.replace("\"y\": [1, 2]}", "\"z\": {\"k\":1}}").replace("true,\r\n", "true,\r\n    \"new\": {\r\n        \"n\": [\r\n            1\r\n        ]\r\n    },\r\n")
        );
        assert_eq!(merged(text, json!({"s": s, "a": {"x": 1, "y": [1, 2]}})), text.replace("\"b\": 1, // one", "// one").replace("    \"last\": true,\r\n", ""));
    }

    #[test]
    fn finds_a_top_level_list_past_comments_and_nested_lists() {
        let text = "\u{feff}{ // \"configurations\": [\n \"compounds\": [{\"configurations\": [\"a\"]}],\n \"configurations\": [ {} ] }";
        assert_eq!(&text[super::list_start(text, "configurations").unwrap()..], " {} ] }");
        for none in ["{}", "[]", "", "{\"configurations\": {}}", "{\"x\": {\"configurations\": []}}"] {
            assert_eq!(super::list_start(none, "configurations"), None);
        }
    }

    #[test]
    fn a_new_file_is_not_written_through_a_link_that_leaves_the_folder() {
        let base = std::env::temp_dir().join(format!("halo-jsonc-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, outside) = (base.join("root"), base.join("outside"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(root.join(".vscode")).arg(&outside).output().unwrap().status.success());
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join(".vscode")).unwrap();
        let path = root.join(".vscode").join("launch.json");
        let blocked = std::fs::read_dir(root.join(".vscode")).is_err();
        let refused = super::write(&path, "{}").unwrap_err();
        assert!(blocked || refused.contains("outside the folder"), "{refused}");
        assert!(!outside.join("launch.json").exists());
        std::fs::write(outside.join("launch.json"), "{ }").unwrap();
        assert!(blocked || super::write(&path, "{}").is_ok());
        #[cfg(unix)]
        {
            std::fs::create_dir_all(root.join("x")).unwrap();
            std::os::unix::fs::symlink(outside.join("gone.json"), root.join("x/launch.json")).unwrap();
            assert!(super::write(&root.join("x/launch.json"), "{}").is_err() && !outside.join("gone.json").exists());
        }
        let _ = std::fs::remove_dir(root.join(".vscode"));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&root).unwrap();
        super::write(&path, "{}").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{}");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_merge_adds_and_removes_the_last_key_without_breaking_commas() {
        let text = "{\n\t\"a\": 1, // a\n\t\"b\": 2 // b\n}\n";
        assert_eq!(merged(text, json!({"a": 1, "b": 2, "c": 3})), "{\n\t\"a\": 1, // a\n\t\"b\": 2, // b\n\t\"c\": 3\n}\n");
        assert_eq!(merged(text, json!({"a": 1})), "{\n\t\"a\": 1 // a\n\t// b\n}\n");
        assert_eq!(merged(text, json!({"a": 1, "c": 3})), "{\n\t\"a\": 1, // a\n\t\"c\": 3\n\t// b\n}\n");
        assert_eq!(merged("{\"a\": 1, \"b\": 2}", json!({"a": 1, "c": [3]})), "{\"a\": 1, \"c\": [3]}");
        assert_eq!(merged("{\"a\": 1}", json!({"a": 1, "c": 3})), "{\"a\": 1, \"c\": 3}");
        assert_eq!(merged("{\"a\": 1, \"a\": 2}", json!({"a": 3})), "{\"a\": 1, \"a\": 3}");
        assert_eq!(merged("{\"a\": 1, \"a\": 2}", json!({})), "{}");
        assert_eq!(merged("{}", json!({"a": 1})), "{\n  \"a\": 1\n}");
        assert_eq!(merged("{\n  // \"a\": 2\n}\n", json!({"a": 1})), "{\n  \"a\": 1\n  // \"a\": 2\n}\n");
        assert_eq!(merged("{\n  \"o\": {}\n}", json!({"o": {"x": 1}})), "{\n  \"o\": {\n    \"x\": 1\n  }\n}");
        assert_eq!(merged("{\"a\": 1 /* \u{2026}*/}", json!({"a": 1, "b": 2})), "{\"a\": 1, /* \u{2026}*/ \"b\": 2}");
        assert_eq!(super::merge("", json!({"a": 1}).as_object().unwrap()), None);
        assert_eq!(super::merge("[1]", json!({"a": 1}).as_object().unwrap()), None);
    }

    #[test]
    fn a_merge_reaches_the_wanted_value_for_every_small_edit() {
        let gaps = ["", " ", "\n  ", "\r\n\t", " // }, \"k\": 1\n", " /* , { */ "];
        let values = [json!(1), json!("a,}\\\"/*"), json!([1, {"x": 2}]), json!({"x": {"y": 1}, "z": 2}), json!(null)];
        for (g, gap) in gaps.iter().enumerate() {
            for (h, other) in gaps.iter().enumerate() {
                for trailing in ["", ","] {
                    let (one, two) = (&values[g % 5], &values[(g + h) % 5]);
                    let text = format!("{gap}{{{other}\"a\"{gap}:{other}{one}{gap},{other}\"b\"{other}:{gap}{two}{other}{trailing}{gap}}}{other}");
                    let old = super::parse(&text).unwrap();
                    for (key, value) in ["a", "b", "c"].into_iter().flat_map(|k| values.iter().map(move |v| (k, v))) {
                        let mut new = old.clone();
                        new[key] = value.clone();
                        merged(&text, new.clone());
                        for gone in ["a", "b"] {
                            let mut less = new.clone();
                            less.as_object_mut().unwrap().remove(gone);
                            merged(&text, less);
                        }
                    }
                    merged(&text, json!({}));
                }
            }
        }
    }
}
