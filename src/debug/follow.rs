use super::*;
use crate::editor::Document;
use ropey::Rope;

fn lines_after(old: &Rope, new: &Rope, mapped: impl Fn(usize) -> Option<usize>, lines: &[usize]) -> Vec<usize> {
    let last = new.len_lines() - 1;
    let mut compared = None;
    let of = |&line: &usize| {
        if line >= old.len_lines() {
            return line.min(last);
        }
        let code = old.line_to_char(line) + old.line(line).chars().position(|c| !c.is_whitespace()).unwrap_or(0);
        if let (Some(at), Some(_)) = (mapped(code), mapped((code + 1).min(old.len_chars()))) {
            return new.char_to_line(at.min(new.len_chars()));
        }
        let hunks = compared.get_or_insert_with(|| crate::editor::diff::lines_with(&old.to_string(), &new.to_string(), true));
        let Some(hunk) = hunks.iter().take_while(|h| h.left.start <= line).last() else { return line.min(last) };
        if !hunk.left.contains(&line) {
            return (line - hunk.left.end + hunk.right.end).min(last);
        }
        let text = old.line(line).to_string();
        let moved = hunks.iter().flat_map(|h| h.right.clone()).filter(|&l| new.line(l).to_string().trim() == text.trim()).min_by_key(|l| l.abs_diff(line));
        let place = hunk.right.start + (line - hunk.left.start).min(hunk.right.len().saturating_sub(1));
        moved.filter(|_| text.contains(char::is_alphanumeric)).unwrap_or(place).min(last)
    };
    lines.iter().map(of).collect()
}

impl Marks {
    pub fn follow(&mut self, doc: u64, buf: &Document) {
        let Some(path) = buf.path.as_deref().filter(|_| self.texts.get(&doc).is_none_or(|t| t.0 != buf.version)) else { return };
        let Some((version, old)) = self.texts.insert(doc, (buf.version, buf.rope.clone())) else { return };
        let lines: Vec<usize> = self.of(path).iter().map(|b| b.line).collect();
        if lines.is_empty() {
            return;
        }
        let moved = lines_after(&old, &buf.rope, |at| buf.mapped(version, at), &lines);
        if moved != lines {
            self.list(path).iter_mut().zip(moved).for_each(|(b, line)| b.line = line);
            self.tidy();
        }
    }

    pub fn forget(&mut self, doc: u64) {
        self.texts.remove(&doc);
    }

    pub fn discard(&mut self, doc: u64, buf: &Document) {
        if let Some(path) = buf.path.as_deref().filter(|p| buf.is_dirty() && !self.of(p).is_empty()) {
            self.follow(doc, buf);
            if let Ok(saved) = buf.load_again(path) {
                self.follow(doc, &saved);
            }
        }
        self.forget(doc);
    }

    pub fn path_changed(&mut self, old: &Path, new: &Path) {
        let (moved, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.files).into_iter().partition(|f| f.0.starts_with(old));
        self.files = kept;
        for (path, list) in moved {
            let rest = path.strip_prefix(old).unwrap_or(Path::new(""));
            let to = if rest.as_os_str().is_empty() { new.to_path_buf() } else { new.join(rest) };
            *self.list(&to) = list;
            self.changed.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(old: &str, new: &str, lines: &[usize]) -> Vec<usize> {
        lines_after(&Rope::from_str(old), &Rope::from_str(new), |_| None, lines)
    }

    #[test]
    fn lines_follow_a_changed_text() {
        assert_eq!(after("a\nb\nc\n", "x\ny\na\nb\nc\n", &[0, 2]), [2, 4]);
        assert_eq!(after("a\nb\nc\nd\n", "a\nd\n", &[1, 3]), [1, 1]);
        assert_eq!(after("one();\ntwo();\nthree();\n", "two();\none();\nthree();\n", &[0, 1, 2]), [1, 0, 2]);
        assert_eq!(after("if x{\n  go(1);\n}\n", "if x {\n    go( 1 );\n}\n", &[0, 1]), [0, 1]);
        assert_eq!(after("if x {\ngo();\nstop();\n}\n", "if x {\n    go();\n    stop();\n}\n", &[1, 2]), [1, 2]);
        assert_eq!(after("a\nb\nc", "", &[0, 2, 9]), [0, 0, 0]);
    }

    #[test]
    fn breakpoints_keep_their_statement_through_edits_reloads_and_renames() {
        use crate::editor::Document;
        let dir = std::env::temp_dir().join(format!("halo-follow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let path = dir.join("src").join("a.rs");
        std::fs::write(&path, "fn a() {\n    one();\n    two();\n    three();\n}\n").unwrap();
        let mut buf = Document::load(&path).unwrap();
        let mut marks = Marks::default();
        marks.toggle(&path, 1);
        marks.toggle(&path, 3);
        marks.follow(1, &buf);
        let held = |marks: &Marks, buf: &Document, path: &Path| marks.of(path).iter().map(|b| buf.rope.line(b.line).to_string().trim().to_owned()).collect::<Vec<_>>();
        let insert = |buf: &mut Document, spots: &[usize], text: &str| {
            let mut sels = spots.iter().map(|at| crate::editor::Sel::caret(*at)).collect();
            buf.insert_text(&mut sels, text);
        };
        let start = buf.rope.line_to_char(1);
        insert(&mut buf, &[start], "\n");
        marks.follow(1, &buf);
        assert_eq!((held(&marks, &buf, &path), marks.of(&path)[0].line), (vec!["one();".to_owned(), "three();".to_owned()], 2));
        let spots = [1, 2, 3, 4].map(|line| buf.rope.line_to_char(line));
        insert(&mut buf, &spots, "    pad();\n");
        marks.follow(1, &buf);
        assert_eq!(held(&marks, &buf, &path), ["one();", "three();"]);
        let mut sels = vec![crate::editor::Sel::caret(buf.rope.line_to_char(marks.of(&path)[1].line))];
        assert!(buf.move_lines(&mut sels, false));
        marks.follow(1, &buf);
        assert_eq!(held(&marks, &buf, &path), ["one();", "three();"]);
        assert!(marks.changed.iter().any(|c| same(c, &path)));

        marks.discard(1, &buf);
        assert!(marks.texts.is_empty());
        assert_eq!(marks.of(&path).iter().map(|b| b.line).collect::<Vec<_>>(), [1, 3]);

        let buf = Document::load(&path).unwrap();
        marks.follow(2, &buf);
        std::fs::write(&path, "use b;\n\nfn a() {\n    one();\n    new();\n    two();\n    three();\n}\n").unwrap();
        let buf = buf.load_again(&path).unwrap();
        marks.follow(2, &buf);
        assert_eq!(marks.of(&path).iter().map(|b| b.line).collect::<Vec<_>>(), [3, 6]);

        marks.changed.clear();
        marks.path_changed(&dir.join("src"), &dir.join("lib"));
        let moved = dir.join("lib").join("a.rs");
        assert!(marks.of(&path).is_empty() && marks.of(&moved).len() == 2);
        assert!([&path, &moved].into_iter().all(|p| marks.changed.contains(p)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
