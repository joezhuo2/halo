use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default, Clone, Copy, Debug, PartialEq)]
struct Tally {
    files: usize,
    lines: usize,
    blank: usize,
    spaces: usize,
    chars: usize,
    bytes: u64,
}

impl Tally {
    fn add(&mut self, other: &Tally) {
        self.files += other.files;
        self.lines += other.lines;
        self.blank += other.blank;
        self.spaces += other.spaces;
        self.chars += other.chars;
        self.bytes += other.bytes;
    }
}

fn tally(text: &str, bytes: u64) -> Tally {
    let mut t = Tally { files: 1, bytes, ..Tally::default() };
    for line in text.lines() {
        t.lines += 1;
        t.blank += line.trim().is_empty() as usize;
    }
    for c in text.chars() {
        t.chars += 1;
        t.spaces += (c == ' ' || c == '\t') as usize;
    }
    t
}

fn kind(rel: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!(".{}", ext.to_ascii_lowercase()),
        _ => name.to_owned(),
    }
}

fn n(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.1} KB", b as f64 / 1024.0),
        b => format!("{b} B"),
    }
}

pub fn summary(dir: &Path) -> String {
    let mut total = Tally::default();
    let mut kinds: BTreeMap<String, Tally> = BTreeMap::new();
    let mut largest: Vec<(usize, String)> = vec![];
    let mut skipped = 0;
    for rel in crate::search::list_files(dir) {
        let Ok(bytes) = std::fs::read(dir.join(&rel)) else {
            skipped += 1;
            continue;
        };
        if bytes[..bytes.len().min(8000)].contains(&0) {
            skipped += 1;
            continue;
        }
        let t = tally(&String::from_utf8_lossy(&bytes), bytes.len() as u64);
        total.add(&t);
        kinds.entry(kind(&rel)).or_default().add(&t);
        largest.push((t.lines, rel));
    }
    largest.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let name = dir.file_name().map_or_else(|| dir.to_string_lossy(), |n| n.to_string_lossy());
    let mut md = format!("# Line count: {name}\n\n`{}`\n\n", dir.display());
    md += "| | Count |\n|---|---:|\n";
    for (label, value) in [
        ("Files", n(total.files)),
        ("Lines", n(total.lines)),
        ("Code lines (not blank)", n(total.lines - total.blank)),
        ("Blank lines", n(total.blank)),
        ("Spaces and tabs", n(total.spaces)),
        ("Characters", n(total.chars)),
        ("Size", size(total.bytes)),
    ] {
        md += &format!("| {label} | {value} |\n");
    }
    if skipped > 0 {
        md += &format!("\n{} binary or unreadable files were skipped.\n", n(skipped));
    }
    if !kinds.is_empty() {
        md += "\n## By file type\n\n| Type | Files | Lines | Code | Blank | Share |\n|---|---:|---:|---:|---:|---:|\n";
        let mut rows: Vec<_> = kinds.into_iter().collect();
        rows.sort_by(|a, b| b.1.lines.cmp(&a.1.lines).then_with(|| a.0.cmp(&b.0)));
        for (kind, t) in rows {
            let share = if total.lines == 0 { 0.0 } else { t.lines as f64 * 100.0 / total.lines as f64 };
            md += &format!("| `{kind}` | {} | {} | {} | {} | {share:.1}% |\n", n(t.files), n(t.lines), n(t.lines - t.blank), n(t.blank));
        }
        md += "\n## Largest files\n\n| File | Lines |\n|---|---:|\n";
        for (lines, rel) in largest.iter().take(10) {
            md += &format!("| `{rel}` | {} |\n", n(*lines));
        }
    }
    md
}

pub fn write(dir: &Path) -> std::io::Result<PathBuf> {
    let name = dir.file_name().map_or_else(|| "folder".into(), |n| n.to_string_lossy().into_owned());
    let out = std::env::temp_dir().join("halo").join("line-count");
    std::fs::create_dir_all(&out)?;
    let file = out.join(format!("Line count - {name}.md"));
    std::fs::write(&file, summary(dir))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_lines_blanks_and_spaces_per_file_type() {
        assert_eq!(tally("a b\n\n\tc\n", 8), Tally { files: 1, lines: 3, blank: 1, spaces: 2, chars: 8, bytes: 8 });
        assert_eq!((kind("src/Main.RS"), kind("Makefile"), kind(".gitignore")), (".rs".into(), "Makefile".into(), ".gitignore".into()));
        assert_eq!((n(7), n(1234), n(1234567)), ("7".into(), "1,234".into(), "1,234,567".into()));
        let dir = std::env::temp_dir().join(format!("halo-line-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn a() {}\n\nfn b() {}\n").unwrap();
        std::fs::write(dir.join("b.md"), "# b\n").unwrap();
        std::fs::write(dir.join("c.bin"), [0u8, 1, 2]).unwrap();
        let md = summary(&dir);
        assert!(md.contains("| Files | 2 |") && md.contains("| Lines | 4 |") && md.contains("| Blank lines | 1 |"), "{md}");
        assert!(md.contains("| `.rs` | 1 | 3 | 2 | 1 | 75.0% |") && md.contains("1 binary or unreadable files were skipped."), "{md}");
        assert!(md.find("`src/a.rs`").unwrap() < md.find("`b.md`").unwrap(), "{md}");
        let _ = std::fs::remove_dir_all(dir);
    }
}
