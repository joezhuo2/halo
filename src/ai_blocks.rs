use eframe::egui::Color32;

const BORDERS: [char; 7] = ['│', '┃', '▌', '▎', '▍', '▏', '║'];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub text: String,
    pub bg: Option<Color32>,
    pub colors: usize,
    pub wrapped: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub first: usize,
    pub last: usize,
    pub text: String,
}

fn bordered(text: &str) -> bool {
    text.trim_start().starts_with(BORDERS)
}

fn unbox(text: &str) -> &str {
    let text = match text.trim_start().strip_prefix(BORDERS) {
        Some(rest) => rest.strip_prefix(' ').unwrap_or(rest),
        None => text,
    };
    let text = text.trim_end();
    text.strip_suffix(BORDERS).unwrap_or(text).trim_end()
}

fn fence(text: &str) -> bool {
    unbox(text).trim_start().starts_with("```")
}

pub fn detect(rows: &[Row]) -> Vec<Block> {
    let mut out = vec![];
    let run = |from: usize, same: &dyn Fn(&Row) -> bool| {
        let mut to = from;
        while to + 1 < rows.len() && same(&rows[to + 1]) {
            to += 1;
        }
        to
    };
    let mut i = 0;
    while i < rows.len() {
        if fence(&rows[i].text)
            && let Some(end) = (i + 1..rows.len()).find(|&j| unbox(&rows[j].text).trim() == "```")
        {
            if end > i + 1 {
                out.push(Block { first: i + 1, last: end - 1, text: clean(&rows[i + 1..end]) });
            }
            i = end + 1;
            continue;
        }
        let end = match rows[i].bg {
            Some(bg) if !rows[i].text.trim().is_empty() => run(i, &|r| r.bg == Some(bg)),
            _ if bordered(&rows[i].text) => run(i, &|r| bordered(&r.text)),
            _ => i,
        };
        if end > i {
            let text = clean(&rows[i..=end]);
            if !text.trim().is_empty() {
                out.push(Block { first: i, last: end, text });
            }
        }
        i = end + 1;
    }
    out
}

fn number_gutter(lines: &[String]) -> Option<usize> {
    let mut column = None;
    let mut last = 0;
    for line in lines.iter().filter(|l| !l.trim().is_empty()) {
        let lead = line.len() - line.trim_start().len();
        let digits = line[lead..].bytes().take_while(u8::is_ascii_digit).count();
        let end = lead + digits;
        let number: usize = line[lead..end].parse().ok()?;
        if number < last || !line[end..].is_empty() && !line[end..].starts_with(' ') || column.is_some_and(|c| c != end) {
            return None;
        }
        (last, column) = (number, Some(end));
    }
    column
}

pub fn clean(rows: &[Row]) -> String {
    let mut lines: Vec<String> = vec![];
    let mut joined = false;
    for row in rows {
        let text = unbox(&row.text);
        match lines.last_mut() {
            Some(line) if joined => line.push_str(text),
            _ => lines.push(text.to_owned()),
        }
        joined = row.wrapped;
    }
    if let Some(column) = number_gutter(&lines) {
        for line in &mut lines {
            *line = line.get(column + 1..).unwrap_or_default().to_owned();
        }
        let marked = |l: &String| l.is_empty() || l.starts_with(['+', '-', ' ']);
        if lines.iter().all(marked) && lines.iter().any(|l| l.starts_with(['+', '-'])) {
            lines.retain(|l| !l.starts_with('-'));
            for line in &mut lines {
                *line = line.get(1..).unwrap_or_default().to_owned();
            }
        }
    }
    let indent = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let lines: Vec<&str> = lines.iter().map(|l| l.get(indent..).unwrap_or_default().trim_end()).collect();
    let first = lines.iter().position(|l| !l.is_empty()).unwrap_or(lines.len());
    let last = lines.iter().rposition(|l| !l.is_empty()).map_or(first, |i| i + 1);
    lines[first..last].join("\n")
}

fn unique(file: &[&str], block: &[&str]) -> Option<usize> {
    let mut found: Vec<usize> = (0..file.len()).filter(|&i| file[i].trim() == block[0].trim()).collect();
    let mut k = 1;
    while found.len() > 1 && k < block.len() {
        found.retain(|&i| file.get(i + k).is_some_and(|l| l.trim() == block[k].trim()));
        k += 1;
    }
    (found.len() == 1).then(|| found[0])
}

pub fn anchor(file: &str, block: &str) -> Option<(usize, usize)> {
    let file: Vec<&str> = file.lines().collect();
    let block: Vec<&str> = block.lines().collect();
    if block.iter().all(|l| l.trim().is_empty()) {
        return None;
    }
    let start = unique(&file, &block)?;
    let file_back: Vec<&str> = file[start..].iter().rev().copied().collect();
    let block_back: Vec<&str> = block.iter().rev().copied().collect();
    Some((start, file.len() - 1 - unique(&file_back, &block_back)?))
}

pub fn reindent(block: &str, target: &str) -> String {
    let indent = |l: &str| l[..l.len() - l.trim_start().len()].to_owned();
    let have = indent(block.lines().next().unwrap_or_default());
    let want = indent(target);
    let Some(pad) = want.strip_prefix(&have).filter(|p| !p.is_empty()) else { return block.to_owned() };
    block.lines().map(|l| if l.is_empty() { String::new() } else { format!("{pad}{l}") }).collect::<Vec<_>>().join("\n")
}

pub fn is_patch(text: &str) -> bool {
    let has = |p: &str| text.lines().any(|l| l.starts_with(p));
    has("@@ ") && has("--- ") && has("+++ ")
}

pub fn patch_path(patch: &str) -> Option<String> {
    let name = |prefix: &str| {
        let line = patch.lines().find(|l| l.starts_with(prefix))?;
        let path = line[prefix.len()..].split('\t').next()?.trim();
        (path != "/dev/null").then(|| path.strip_prefix("a/").or(path.strip_prefix("b/")).unwrap_or(path).to_owned())
    };
    name("+++ ").or_else(|| name("--- "))
}

pub fn apply_patch(text: &str, patch: &str) -> Result<String, String> {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut hunks: Vec<(usize, Vec<String>, Vec<String>)> = vec![];
    for line in patch.lines() {
        if let Some(head) = line.strip_prefix("@@ -") {
            let start = head.split([',', ' ']).next().and_then(|n| n.parse::<usize>().ok()).ok_or("The diff has a broken hunk header.")?;
            hunks.push((start.saturating_sub(1), vec![], vec![]));
            continue;
        }
        let Some((_, old, new)) = hunks.last_mut() else { continue };
        match line.chars().next() {
            Some(' ') | None => {
                old.push(line.get(1..).unwrap_or_default().to_owned());
                new.push(line.get(1..).unwrap_or_default().to_owned());
            }
            Some('-') if !line.starts_with("--- ") => old.push(line[1..].to_owned()),
            Some('+') if !line.starts_with("+++ ") => new.push(line[1..].to_owned()),
            _ => {}
        }
    }
    if hunks.is_empty() {
        return Err("The diff has no hunks.".into());
    }
    let mut shift: isize = 0;
    for (start, old, new) in hunks {
        let fits = |at: usize, eq: &dyn Fn(&str, &str) -> bool| at + old.len() <= lines.len() && old.iter().zip(&lines[at..]).all(|(a, b)| eq(a, b));
        let hint = (start as isize + shift).max(0) as usize;
        let exact = |a: &str, b: &str| a == b;
        let loose = |a: &str, b: &str| a.trim_end() == b.trim_end();
        let at = [&exact as &dyn Fn(&str, &str) -> bool, &loose].into_iter().find_map(|eq| {
            if fits(hint, eq) {
                return Some(hint);
            }
            let all: Vec<usize> = (0..=lines.len().saturating_sub(old.len())).filter(|&i| fits(i, eq)).collect();
            (all.len() == 1).then(|| all[0])
        });
        let at = at.ok_or("The diff does not match the file.")?;
        shift += new.len() as isize - old.len() as isize + at as isize - hint as isize;
        lines.splice(at..at + old.len(), new);
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') || text.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lines: &[&str]) -> Vec<Row> {
        lines.iter().map(|l| Row { text: l.to_string(), ..Default::default() }).collect()
    }

    #[test]
    fn finds_fenced_blocks_and_joins_soft_wraps() {
        let mut grid = rows(&["Here you go:", "", "```rust", "fn sum(a: i32, b: i32) -> i32 {", "    a + b", "}", "```", "Done."]);
        assert_eq!(detect(&grid), [Block { first: 3, last: 5, text: "fn sum(a: i32, b: i32) -> i32 {\n    a + b\n}".into() }]);
        grid[4].wrapped = true;
        grid.insert(5, Row { text: " // carried".into(), ..Default::default() });
        assert_eq!(detect(&grid)[0].text, "fn sum(a: i32, b: i32) -> i32 {\n    a + b // carried\n}");
        assert!(detect(&rows(&["```", "```"])).is_empty());
        assert!(detect(&rows(&["```rust", "never closed"])).is_empty());
    }

    #[test]
    fn finds_shaded_and_boxed_blocks_and_strips_gutters() {
        let shade = Some(Color32::from_rgb(30, 30, 40));
        let mut grid = rows(&["Text", "  let a = 1;  ", "  let b = 2;", "after", "one shaded line"]);
        grid[1].bg = shade;
        grid[2].bg = shade;
        grid[4].bg = shade;
        assert_eq!(detect(&grid), [Block { first: 1, last: 2, text: "let a = 1;\nlet b = 2;".into() }]);

        let boxed = rows(&["╭──────────╮", "│ fn f() { │", "│     g(); │", "│ }        │", "╰──────────╯"]);
        assert_eq!(detect(&boxed), [Block { first: 1, last: 3, text: "fn f() {\n    g();\n}".into() }]);

        let numbered = rows(&["   9 fn f() {", "  10     g();", "  11 }"]);
        assert_eq!(clean(&numbered), "fn f() {\n    g();\n}");
        let diff = rows(&["  12 -    old();", "  12 +    new();", "  13      keep();"]);
        assert_eq!(clean(&diff), "new();\nkeep();");
        let data = rows(&["3 apples", "1 pear"]);
        assert_eq!(clean(&data), "3 apples\n1 pear");
    }

    #[test]
    fn anchors_unique_runs_and_reindents() {
        let file = "fn a() {\n    one();\n}\n\nfn b() {\n    one();\n    two();\n}\n";
        assert_eq!(anchor(file, "fn b() {\n    one();\n    three();\n}"), Some((4, 7)));
        assert_eq!(anchor(file, "fn zzz() {}"), None);
        assert_eq!(anchor(file, "    one();\n}"), Some((1, 2)));
        assert_eq!(anchor(file, "    one();"), None);
        assert_eq!(anchor(file, "fn a() {\n    new();\n}"), None);
        assert_eq!(anchor(file, "    one();\n    two();\n}"), Some((5, 7)));
        assert_eq!(reindent("one();\ntwo();", "    one();"), "    one();\n    two();");
        assert_eq!(reindent("one();", "one();"), "one();");
    }

    #[test]
    fn applies_unified_diffs() {
        let patch = "--- a/src/app.rs\n+++ b/src/app.rs\n@@ -1,3 +1,3 @@\n-fn add(a: i32, b: i32) -> i32 {\n+fn sum(a: i32, b: i32) -> i32 {\n     a + b\n }\n";
        assert!(is_patch(patch) && !is_patch("fn x() {}"));
        assert_eq!(patch_path(patch).as_deref(), Some("src/app.rs"));
        let text = "fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n";
        assert_eq!(apply_patch(text, patch).unwrap(), "fn sum(a: i32, b: i32) -> i32 {\n    a + b\n}\n");
        let moved = format!("// header\n\n{text}");
        assert_eq!(apply_patch(&moved, patch).unwrap(), format!("// header\n\n{}", "fn sum(a: i32, b: i32) -> i32 {\n    a + b\n}\n"));
        assert!(apply_patch("other\n", patch).is_err());
        assert!(apply_patch(text, "--- a/x\n+++ b/x\n").is_err());
        let added = "--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1 @@\n+hello\n";
        assert_eq!(patch_path(added).as_deref(), Some("new.txt"));
        assert_eq!(apply_patch("", added).unwrap(), "hello\n");
    }
}
