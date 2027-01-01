use super::*;

#[test]
fn a_reversed_edit_replaces_the_same_text() {
    let mut buf = Document::from_text("one two", String::new());
    assert!(buf.apply(&mut vec![Sel::caret(0)], vec![(3, 0, "1".into()), (7, 4, "2".into())], Kind::Other, After::Map));
    assert_eq!(buf.rope.to_string(), "1 2");
}

#[test]
fn what_an_edit_leaves_known_matches_a_full_scan() {
    let mut seed = 9u64;
    let mut next = |limit: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % limit
    };
    let naive = |buf: &Document, from: usize| {
        let blank = |l: usize| buf.indent_of(l) >= buf.line_len(l);
        let mut indent = (from..buf.lines().min(from + 40)).find(|l| !blank(*l)).map_or(0, |l| buf.indent_of(l));
        let mut chain = vec![];
        for l in (0..from).rev().filter(|l| !blank(*l)) {
            if buf.indent_of(l) < indent {
                indent = buf.indent_of(l);
                chain.push(l);
            }
        }
        chain.reverse();
        chain.truncate(5);
        chain
    };
    let body = "fn a() {\n    if (b) {\n\tc[1]();\n        // d\n    }\n\n}\n<<<<<<< x\n=======\n    e\n>>>>>>> y";
    let (mut kept, mut edits) = (0, 0);
    for _ in 0..40 {
        let mut buf = Document::from_text(&body.repeat(3), String::new());
        let mut sels = vec![Sel::caret(0)];
        let (mut seen, mut depths, mut widest, mut marks) = (0, vec![], 0, vec![]);
        for step in 0..40 {
            widest = buf.widest(seen, widest);
            buf.nest(seen, &mut depths);
            if !buf.unchanged(seen, Document::conflict_mark) {
                marks = buf.conflicts();
            }
            kept += usize::from(buf.touched(seen).is_some());
            seen = buf.version;
            let text = buf.rope.to_string();
            assert_eq!(widest, text.split('\n').map(|l| l.chars().count()).max().unwrap(), "step {step}\n{text}");
            let (mut fresh, from) = (vec![], next(buf.lines()));
            buf.nest(u64::MAX, &mut fresh);
            assert_eq!(depths, fresh, "step {step}\n{text}");
            assert_eq!(marks, buf.conflicts(), "step {step}\n{text}");
            assert_eq!(buf.scopes(from), naive(&buf, from), "line {from}\n{text}");
            for _ in 0..next(3) {
                let count = 1 + next(2);
                let list = (0..count).map(|_| {
                    let at = next(buf.len());
                    let to = (at + [0, 0, 1, 9][next(4)]).min(buf.len());
                    (at, to, ["x", "(", "}", "=", "\n", "", " ", "long text", "()"][next(9)].to_owned())
                });
                let list = list.collect();
                edits += 1;
                match next(8) {
                    0 => drop(buf.undo(&mut sels)),
                    _ => drop(buf.apply(&mut sels, list, Kind::Other, After::Carets)),
                }
            }
        }
    }
    assert!(kept > 600 && edits > 1000, "{kept} of 1600 after {edits} edits");
}

fn doc(text: &str) -> Document {
    Document::from_text(text, "t".into())
}

#[test]
fn maps_a_position_across_later_edits() {
    let mut d = doc("ab\ncd\nef\n");
    let start = d.version;
    d.apply(&mut vec![], vec![(0, 0, "x\n".into()), (7, 7, "!".into())], Kind::Other, After::Map);
    d.apply(&mut vec![], vec![(2, 4, "".into())], Kind::Other, After::Map);
    assert_eq!(d.mapped(start, 3), Some(3));
    assert_eq!(d.mapped(start, 1), None);
    let mid = d.version;
    d.apply(&mut vec![], vec![(0, d.len(), "new".into())], Kind::Other, After::Map);
    assert_eq!(d.mapped(mid, 3), None);
    d.undo(&mut vec![]);
    assert_eq!(d.mapped(mid, 3), None);
}

#[test]
fn multi_cursor_typing_and_undo_redo() {
    let mut d = doc("ab\ncd\nef");
    let mut sels = vec![Sel::caret(0), Sel::caret(3), Sel::caret(6)];
    d.insert_text(&mut sels, "x");
    d.insert_text(&mut sels, "y");
    assert_eq!(d.rope.to_string(), "xyab\nxycd\nxyef");
    assert_eq!(sels.iter().map(|s| s.head).collect::<Vec<_>>(), [2, 7, 12]);
    assert!(d.is_dirty());
    d.undo(&mut sels);
    assert_eq!(d.rope.to_string(), "ab\ncd\nef");
    assert!(!d.is_dirty());
    assert_eq!(sels.len(), 3);
    d.redo(&mut sels);
    assert_eq!(d.rope.to_string(), "xyab\nxycd\nxyef");
    d.backspace(&mut sels, false, true);
    assert_eq!(d.rope.to_string(), "xab\nxcd\nxef");
}

#[test]
fn virtual_space_moves_past_line_ends_and_pads_when_typing() {
    let mut d = doc("abcdef
ab
");
    d.virtual_space = true;
    let mut sels = vec![Sel::caret(6)];
    d.move_sels(&mut sels, Motion::Right, false);
    d.move_sels(&mut sels, Motion::Right, false);
    assert_eq!((sels[0].head, sels[0].virt), (6, 2));
    d.move_sels(&mut sels, Motion::Down, false);
    assert_eq!((sels[0].head, sels[0].virt), (9, 6));
    d.move_sels(&mut sels, Motion::Left, false);
    d.insert_text(&mut sels, "x");
    assert_eq!(d.rope.to_string(), "abcdef
abx
");
    d.undo(&mut sels);
    sels = vec![Sel { virt: 5, ..Sel::caret(9) }];
    assert!(d.fill_virtual(&mut sels, Some(4)));
    d.insert_text(&mut sels, "x");
    assert_eq!(d.rope.to_string(), "abcdef
ab	   x
");
    d.undo(&mut sels);
    assert_eq!(d.rope.to_string(), "abcdef
ab
");
    let mut both = d.box_sels((5, 0), (9, 3));
    assert!(d.fill_virtual(&mut both, None));
    d.insert_text(&mut both, "x");
    assert_eq!(d.rope.to_string(), "abcdexf\r\nab   x\r\n".replace('\r', ""));
    d.undo(&mut both);
    let col = d.box_sels((3, 0), (9, 3));
    assert_eq!(col.iter().map(|s| (s.anchor, s.head, s.virt)).collect::<Vec<_>>(), [(3, 5, 0), (9, 9, 3)]);
    d.virtual_space = false;
    sels = vec![Sel::caret(6)];
    d.move_sels(&mut sels, Motion::Right, false);
    assert_eq!((sels[0].head, sels[0].virt), (7, 0));
}

#[test]
fn undo_tree_keeps_branches_and_survives_a_round_trip() {
    let mut d = doc("a");
    let mut sels = vec![Sel::caret(1)];
    d.insert_text(&mut sels, "\nb");
    d.insert_text(&mut sels, "\nc");
    d.undo(&mut sels);
    d.insert_text(&mut sels, "\nd");
    assert_eq!(d.rope.to_string(), "a\nb\nd");
    let states = d.undo_states();
    assert_eq!(states.len(), 4);
    let lost = states.iter().find(|s| s.label.contains('c')).unwrap().id;
    assert!(d.undo_goto(lost, &mut sels));
    assert_eq!(d.rope.to_string(), "a\nb\nc");
    d.redo(&mut sels);
    assert_eq!(d.rope.to_string(), "a\nb\nc");
    d.undo(&mut sels);
    d.redo(&mut sels);
    assert_eq!(d.rope.to_string(), "a\nb\nc");
    d.mark_clean();
    let saved = d.undo_json();
    let mut fresh = doc("a\nb\nc");
    assert!(fresh.restore_undo(&saved));
    assert!(!fresh.is_dirty());
    fresh.undo(&mut sels);
    fresh.undo(&mut sels);
    assert_eq!(fresh.rope.to_string(), "a");
    assert!(fresh.is_dirty());
    fresh.redo(&mut sels);
    fresh.redo(&mut sels);
    assert!(!fresh.is_dirty());
    assert!(!doc("changed").restore_undo(&saved));
}

#[test]
fn word_parts_move_in_both_directions() {
    let parts = ["foo", "Bar", "Baz", " ", "Pascal", "Case", " ", "HTTP", "Server", "_", "one", "-", "two", "42", "λ", "::", "\n", "\n", "X"];
    let d = doc(&parts.concat());
    let mut start = 0;
    for part in parts {
        let end = start + part.chars().count();
        for at in start..end { assert_eq!(d.word_part(at, true), end); }
        for at in start + 1..=end { assert_eq!(d.word_part(at, false), start); }
        start = end;
    }
    assert_eq!(d.word_part(0, false), 0);
    assert_eq!(d.word_part(start, true), start);
}

#[test]
fn deletes_word_parts_as_one_undo_step() {
    let mut d = doc("oneTwo threeFour");
    let initial = vec![Sel::caret(0), Sel::caret(6), Sel::caret(16)];
    let mut sels = initial.clone();
    d.delete_word_part(&mut sels, false);
    assert_eq!(d.rope.to_string(), "one three");
    assert_eq!(sels.iter().map(|s| s.head).collect::<Vec<_>>(), [0, 3, 9]);
    d.undo(&mut sels);
    assert!(same(&sels, &initial));
    d.move_sels(&mut sels, Motion::WordPartLeft, true);
    d.delete_word_part(&mut sels, true);
    assert_eq!(d.rope.to_string(), " three");
}

#[test]
fn word_backspace_deletes_left_of_caret() {
    let mut d = doc("one two three");
    let mut sels = vec![Sel::caret(7)];
    d.backspace(&mut sels, true, true);
    assert_eq!(d.rope.to_string(), "one  three");
    assert_eq!(sels[0].head, 4);
}

#[test]
fn selections_merge_and_replace() {
    let mut sels = vec![Sel::new(0, 4), Sel::new(2, 6), Sel::caret(6), Sel::caret(9)];
    merge_sels(&mut sels);
    assert_eq!(sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>(), [(0, 6), (9, 9)]);
    let mut d = doc("hello world");
    let mut sels = vec![Sel::new(0, 5)];
    d.insert_text(&mut sels, "bye");
    assert_eq!(d.rope.to_string(), "bye world");
    assert_eq!(sels[0].head, 3);
}

#[test]
fn indent_outdent_comment_and_newline() {
    let mut d = doc("fn a() {\n    b();\n}\n");
    let mut sels = vec![Sel::new(0, 19)];
    d.indent(&mut sels, "    ");
    assert_eq!(d.rope.to_string(), "    fn a() {\n        b();\n    }\n");
    d.outdent(&mut sels, 4);
    assert_eq!(d.rope.to_string(), "fn a() {\n    b();\n}\n");
    d.toggle_comment(&mut sels, "//", None);
    assert_eq!(d.rope.to_string(), "// fn a() {\n//     b();\n// }\n");
    d.toggle_comment(&mut sels, "//", None);
    assert_eq!(d.rope.to_string(), "fn a() {\n    b();\n}\n");

    let mut h = doc("<p>");
    let mut sels = vec![Sel::caret(1)];
    h.toggle_comment(&mut sels, "<!--", Some("-->"));
    assert_eq!(h.rope.to_string(), "<!-- <p> -->");
    h.toggle_comment(&mut sels, "<!--", Some("-->"));
    assert_eq!(h.rope.to_string(), "<p>");

    let mut n = doc("    if x {}");
    let mut sels = vec![Sel::caret(10)];
    n.newline(&mut sels, "    ", "full");
    assert_eq!(n.rope.to_string(), "    if x {\n        \n    }");
    assert_eq!(sels[0].head, 19);
    let mut k = doc("    if x {}");
    let mut sels = vec![Sel::caret(10)];
    k.newline(&mut sels, "    ", "keep");
    assert_eq!(k.rope.to_string(), "    if x {\n    }");
    let mut sels = vec![Sel::caret(10)];
    let mut none = doc("    if x {}");
    none.newline(&mut sels, "    ", "none");
    assert_eq!((none.rope.to_string().as_str(), sels[0].head), ("    if x {\n}", 11));
}

#[test]
fn motions_words_find_and_brackets() {
    let d = doc("let foo_bar = (baz + 1);\nnext");
    assert_eq!(d.word_right(0), 3);
    assert_eq!(d.word_right(3), 11);
    assert_eq!(d.word_left(11), 4);
    assert_eq!(d.word_at(6), (4, 11));
    assert_eq!(d.matching_bracket(14), Some((14, 22)));
    assert_eq!(d.matching_bracket(23), Some((14, 22)));
    let mut sels = vec![Sel::caret(20)];
    d.move_sels(&mut sels, Motion::Down, false);
    assert_eq!(sels[0].head, 29);
    d.move_sels(&mut sels, Motion::Up, false);
    assert_eq!(sels[0].head, 20);
    d.move_sels(&mut sels, Motion::Home, true);
    assert_eq!((sels[0].anchor, sels[0].head), (20, 0));

    let f = doc("Foo foo food\nfoo");
    let find = |text: &str, case, word, regex, within| f.find_all(&Pattern::new(text, case, word, regex).unwrap(), within);
    assert_eq!(find("foo", false, false, false, None).len(), 4);
    assert_eq!(find("foo", true, true, false, None), vec![(4, 7), (13, 16)]);
    assert_eq!(find("fo+d?$", true, false, true, None), vec![(8, 12), (13, 16)]);
    assert_eq!(find("foo", false, false, false, Some((3, 12))), vec![(4, 7), (8, 11)]);
    assert_eq!(find("o.o", true, false, false, None), vec![]);
    assert!(Pattern::new("(", true, false, true).is_err());
    let swap = Pattern::new(r"(\w+)=(\w+)", true, false, true).unwrap();
    let replaced = |pattern: &Pattern, text: &str, with: &str, preserve| doc(text).replacements(pattern, with, preserve, None).remove(0).2;
    assert_eq!(replaced(&swap, "a=b", "$2=$1", false), "b=a");
    assert_eq!(replaced(&swap, "a=b", "$2Id $1_x ${1}é $$1", false), "bId a_x aé $1");
    let around = Pattern::new(r"(?<=é)(foo)(?=bar)", true, false, true).unwrap();
    let d = doc("éfoobar foo éfoobar");
    assert_eq!(d.replacements(&around, "${1}X", false, None), [(1, 4, "fooX".to_owned()), (13, 16, "fooX".to_owned())]);
    assert_eq!(d.replacements(&around, "$1X", false, Some((13, 16))), [(13, 16, "fooX".to_owned())]);
    let plain = Pattern::new("foo", false, false, false).unwrap();
    assert_eq!(["foo", "Foo", "FOO"].map(|found| replaced(&plain, found, "bar", true)), ["bar", "Bar", "BAR"]);
    assert_eq!(replaced(&plain, "Foo", "$1", false), "$1");
    let mut sels = vec![Sel::caret(5)];
    f.select_next_occurrence(&mut sels, false);
    f.select_next_occurrence(&mut sels, false);
    f.select_next_occurrence(&mut sels, false);
    assert_eq!(sels.iter().map(|s| s.start()).collect::<Vec<_>>(), [4, 8, 13]);
    let mut sels = vec![Sel::new(4, 7), Sel::new(8, 11)];
    f.select_next_occurrence(&mut sels, true);
    assert_eq!(sels.iter().map(|s| s.start()).collect::<Vec<_>>(), [4, 13]);
    let mut sels = vec![Sel::new(13, 16)];
    f.select_next_occurrence(&mut sels, true);
    assert_eq!(sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>(), [(4, 7)]);
}

#[test]
fn replaces_every_match_past_the_highlight_limit_as_one_edit() {
    let mut d = doc(&"é a\n".repeat(30_000));
    let pattern = Pattern::new("a", true, false, false).unwrap();
    assert_eq!(d.find_all(&pattern, None).len(), 20_000);
    let edits = d.replacements(&pattern, "bcd", false, None);
    assert_eq!(edits.len(), 30_000);
    let mut sels = vec![Sel::caret(4 * 25_000 + 1)];
    assert!(d.replace(&mut sels, edits));
    assert_eq!(d.rope.to_string(), "é bcd\n".repeat(30_000));
    assert_eq!((sels.len(), sels[0].head), (1, 6 * 25_000 + 1));
    assert_eq!(d.nodes[d.cur].t.changes.len(), 1);
    d.undo(&mut sels);
    assert_eq!((d.rope.to_string(), sels[0].head), ("é a\n".repeat(30_000), 4 * 25_000 + 1));
}

#[test]
fn keeps_carets_whose_edit_changes_nothing() {
    let mut d = doc("ab\ncd\nef");
    let mut sels = vec![Sel::caret(0), Sel::caret(4)];
    d.backspace(&mut sels, false, false);
    assert_eq!((d.rope.to_string().as_str(), sels.iter().map(|s| s.head).collect::<Vec<_>>()), ("ab\nd\nef", vec![0, 3]));
    let mut sels = vec![Sel::caret(0), Sel::caret(3), Sel::caret(5)];
    d.insert_text(&mut sels, "x\n\ny");
    assert_eq!((d.rope.to_string().as_str(), sels.iter().map(|s| s.head).collect::<Vec<_>>()), ("xab\nd\nyef", vec![1, 4, 7]));
}

#[test]
fn joins_words_across_blank_lines_with_one_space() {
    let joined = |text: &str| {
        let mut d = doc(text);
        let mut sels = vec![Sel::new(0, d.len())];
        d.join_lines(&mut sels);
        d.rope.to_string()
    };
    assert_eq!(["a\n\nb", "a\n  \n\n  b", "\n\nb", "a\n\n"].map(joined), ["a b", "a b", "b", "a\n"]);
}

#[test]
fn wraps_at_words_and_moves_by_visual_rows() {
    let d = doc("alpha beta gamma\nabcdefghijklmno\nz");
    assert_eq!(d.cuts(0, Some(10)), [0, 6]);
    assert_eq!(d.cuts(1, Some(10)), [0, 10]);
    assert_eq!(d.cuts(0, None), [0]);
    let mut sels = vec![Sel::caret(2)];
    let heads = |d: &Document, sels: &mut Vec<Sel>, down| {
        d.move_rows(sels, down, 1, false, Some(10), &[]);
        sels[0].head
    };
    assert_eq!([true, true, true, true, true].map(|down| heads(&d, &mut sels, down)), [8, 19, 29, 34, 34]);
    assert_eq!([false, false].map(|down| heads(&d, &mut sels, down)), [29, 19]);
    let mut sels = vec![Sel::caret(2)];
    d.move_rows(&mut sels, true, 1, false, None, &[(0, 1)]);
    assert_eq!(sels[0].head, 34);
    assert_eq!((hidden(&[(0, 1)], 1), hidden(&[(0, 1)], 0), hidden(&[(0, 1)], 2)), (Some(0), None, None));
}

#[test]
fn word_separators_decide_what_a_word_is() {
    let default = separator_mask(crate::settings::WORD_SEPARATORS);
    assert_eq!(default, SEPARATORS.each_ref().map(|s| s.load(std::sync::atomic::Ordering::Relaxed)));
    for c in (0..128u8).map(char::from).chain(['\u{e9}', '\u{b7}', '\u{4e2d}']) {
        assert_eq!(is_word_in(c, default), c.is_alphanumeric() || c == '_', "{c:?}");
    }
    let dashes = separator_mask("()");
    assert!(is_word_in('-', dashes) && is_word_in('$', dashes) && !is_word_in('(', dashes) && !is_word_in(' ', dashes));
}

#[test]
fn closes_surrounds_and_types_over_pairs() {
    let mut d = doc("");
    let mut sels = vec![Sel::caret(0)];
    for c in "f(\"a".chars() {
        d.type_char(&mut sels, c, true, true);
    }
    assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("f(\"a\")", 4));
    d.type_char(&mut sels, '"', true, true);
    d.type_char(&mut sels, ')', true, true);
    assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("f(\"a\")", 6));
    d.undo(&mut sels);
    assert_eq!(d.rope.to_string(), "");

    let mut d = doc("don word x()");
    let mut sels = vec![Sel::caret(3)];
    d.type_char(&mut sels, '\'', true, true);
    assert_eq!(d.rope.to_string(), "don' word x()");
    let mut sels = vec![Sel::new(5, 9)];
    d.type_char(&mut sels, '[', true, true);
    assert_eq!((d.rope.to_string().as_str(), sels[0].start(), sels[0].end()), ("don' [word] x()", 6, 10));
    let mut plain = doc("ab");
    let mut sels = vec![Sel::caret(1)];
    plain.type_char(&mut sels, '(', false, true);
    assert_eq!(plain.rope.to_string(), "a(b");
    let mut sels = vec![Sel::new(0, 1)];
    plain.type_char(&mut sels, '"', true, false);
    assert_eq!(plain.rope.to_string(), "\"(b");
    let mut sels = vec![Sel::new(2, 3)];
    plain.type_char(&mut sels, '[', false, true);
    assert_eq!(plain.rope.to_string(), "\"([b]");
    let mut sels = vec![Sel::caret(14)];
    d.backspace(&mut sels, false, true);
    assert_eq!(d.rope.to_string(), "don' [word] x");
}

#[test]
fn moves_copies_deletes_joins_and_inserts_lines() {
    let mut d = doc("a\nbb\nccc\nd");
    let mut sels = vec![Sel::new(3, 6)];
    d.move_lines(&mut sels, true);
    assert_eq!((d.rope.to_string().as_str(), sels[0].start(), sels[0].end()), ("a\nd\nbb\nccc", 5, 8));
    d.move_lines(&mut sels, true);
    d.move_lines(&mut sels, false);
    d.move_lines(&mut sels, false);
    assert_eq!((d.rope.to_string().as_str(), sels[0].start()), ("bb\nccc\na\nd", 1));
    d.undo(&mut sels);
    assert_eq!((d.rope.to_string().as_str(), sels[0].start()), ("a\nbb\nccc\nd", 3));

    let mut sels = vec![Sel::caret(3)];
    d.copy_lines(&mut sels, true);
    assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("a\nbb\nbb\nccc\nd", 6));
    d.copy_lines(&mut sels, false);
    assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("a\nbb\nbb\nbb\nccc\nd", 6));
    let mut sels = vec![Sel::new(2, 9)];
    d.delete_lines(&mut sels);
    assert_eq!(d.rope.to_string(), "a\nccc\nd");
    let mut sels = vec![Sel::caret(7)];
    d.delete_lines(&mut sels);
    assert_eq!(d.rope.to_string(), "a\nccc");

    let mut d = doc("let x =  \n    1;\n\nend");
    let mut sels = vec![Sel::caret(0)];
    d.join_lines(&mut sels);
    assert_eq!(d.rope.to_string(), "let x = 1;\n\nend");
    let mut d = doc("  one\n  two");
    let mut sels = vec![Sel::caret(9)];
    d.insert_line(&mut sels, true);
    assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("  one\n  \n  two", 8));
    d.insert_line(&mut sels, false);
    assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("  one\n  \n  \n  two", 11));
}

#[test]
fn sorts_dedups_and_reverses_lines() {
    let mut d = doc("b\nA\na\nc\nb\n");
    let mut sels = vec![Sel::caret(1)];
    d.sort_lines(&mut sels, false);
    assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("a\nA\nb\nb\nc\n", 1));
    d.sort_lines(&mut sels, true);
    assert_eq!(d.rope.to_string(), "c\nb\nb\nA\na\n");
    d.undo(&mut sels);
    assert_eq!(d.rope.to_string(), "a\nA\nb\nb\nc\n");
    d.delete_duplicate_lines(&mut sels);
    assert_eq!(d.rope.to_string(), "a\nA\nb\nc\n");

    let mut d = doc("3\n2\n1\nz\ny\nx");
    let mut sels = vec![Sel::new(0, 4), Sel::new(6, 9)];
    d.reverse_lines(&mut sels);
    assert_eq!(d.rope.to_string(), "2\n3\n1\ny\nz\nx");
    assert_eq!(sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>(), [(0, 3), (6, 9)]);
    let mut sels = vec![Sel::caret(0), Sel::caret(2)];
    assert!(!d.reverse_lines(&mut sels));
}

#[test]
fn transforms_case() {
    assert_eq!(title_case("hello WORLD, it's o'neil 2nd"), "Hello World, It's O'neil 2nd");
    assert_eq!(snake_case("fooBar XMLHttpRequest v2Beta"), "foo_bar xml_http_request v2_beta");
    assert_eq!(kebab_case("fooBar foo_bar HTTPServer"), "foo-bar foo-bar http-server");
    assert_eq!(camel_case("Foo_bar-baz qux"), "fooBarBazQux");
    assert_eq!(camel_case("HTML_parser"), "HTMLParser");

    let mut d = doc("one two\nthree");
    let mut sels = vec![Sel::caret(1), Sel::caret(2), Sel::new(8, 13)];
    d.transform_case(&mut sels, snake_case);
    assert!(!d.transform_case(&mut sels, snake_case));
    d.transform_case(&mut sels, |t| t.to_uppercase());
    assert_eq!(d.rope.to_string(), "ONE two\nTHREE");
    assert_eq!(sels.iter().map(|s| (s.anchor, s.head)).collect::<Vec<_>>(), [(1, 1), (2, 2), (8, 13)]);
    d.undo(&mut sels);
    assert_eq!(d.rope.to_string(), "one two\nthree");
}

#[test]
fn toggles_block_comments() {
    let mut d = doc("a = b + c;\n  next();");
    let mut sels = vec![Sel::new(4, 9), Sel::caret(15)];
    d.toggle_block_comment(&mut sels, "/*", "*/");
    assert_eq!(d.rope.to_string(), "a = /* b + c */;\n  /* next(); */");
    assert_eq!((sels[0].start(), sels[0].end()), (4, 15));
    d.toggle_block_comment(&mut sels, "/*", "*/");
    assert_eq!(d.rope.to_string(), "a = b + c;\n  next();");
    assert_eq!((sels[0].start(), sels[0].end()), (4, 9));
}

#[test]
fn selects_boxes_occurrences_and_growing_ranges() {
    let d = doc("let a = f(x, [yy, z]);\nlet yy = 1;\nyyy");
    let spans = |sels: &[Sel]| sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>();
    assert_eq!(spans(&d.box_sels((4, 0), (37, 0))), vec![(2, 4), (25, 27), (37, 38)]);
    let mut sels = vec![Sel::caret(15)];
    d.select_all_occurrences(&mut sels);
    assert_eq!(spans(&sels), vec![(14, 16), (27, 29)]);
    let mut sels = vec![Sel::new(14, 16)];
    d.select_all_occurrences(&mut sels);
    assert_eq!(sels.len(), 3);

    assert_eq!(d.enclosing(15, 15), Some((13, 19)));
    let mut s = Sel::caret(15);
    let mut seen = vec![];
    for _ in 0..8 {
        s = d.grow(s);
        seen.push((s.start(), s.end()));
    }
    assert_eq!(seen, vec![(14, 16), (14, 19), (13, 20), (10, 20), (9, 21), (0, 22), (0, 23), (0, 34)]);

    let jump = |at: usize, select: bool| {
        let mut sels = vec![Sel::caret(at)];
        d.to_bracket(&mut sels, select);
        (sels[0].anchor, sels[0].head)
    };
    assert_eq!([jump(9, false), jump(20, false), jump(21, false), jump(15, false), jump(0, false)], [(20, 20), (9, 9), (9, 9), (19, 19), (0, 0)]);
    assert_eq!([jump(15, true), jump(9, true)], [(13, 20), (9, 21)]);
}

#[test]
fn keyboard_box_selection_keeps_its_column_past_short_lines() {
    let d = doc("abcd\nab\nabcdef");
    let pairs = |sels: &[Sel]| sels.iter().map(|s| (s.anchor, s.head)).collect::<Vec<_>>();
    let (mut sels, mut held) = (vec![Sel::caret(1)], None);
    for motion in [Motion::Down, Motion::Right, Motion::Right, Motion::Down] {
        d.column_select(&mut sels, &mut held, motion);
    }
    assert_eq!(pairs(&sels), vec![(1, 3), (6, 7), (9, 11)]);
    for _ in 0..5 {
        d.column_select(&mut sels, &mut held, Motion::Right);
    }
    assert_eq!(held, Some([0, 1, 2, 6]));
    let (mut sels, mut held) = (vec![Sel::new(1, 3), Sel::new(6, 7), Sel::new(9, 11)], None);
    d.column_select(&mut sels, &mut held, Motion::Up);
    assert_eq!(pairs(&sels), vec![(1, 3), (6, 7)]);
    d.column_select(&mut sels, &mut held, Motion::Left);
    assert_eq!(pairs(&sels), vec![(1, 2), (6, 7)]);
}

#[test]
fn puts_a_cursor_at_the_end_of_each_selected_line() {
    let d = doc("ab\ncde\nf\ng");
    let heads = |sels: &[Sel]| sels.iter().map(|s| (s.anchor, s.head)).collect::<Vec<_>>();
    let mut sels = vec![Sel::new(1, 8)];
    d.cursors_to_line_ends(&mut sels);
    assert_eq!(heads(&sels), vec![(2, 2), (6, 6), (8, 8)]);
    let mut sels = vec![Sel::new(0, 7), Sel::caret(9)];
    d.cursors_to_line_ends(&mut sels);
    assert_eq!(heads(&sels), vec![(2, 2), (6, 6)]);
    let mut sels = vec![Sel::caret(4)];
    d.cursors_to_line_ends(&mut sels);
    assert_eq!(heads(&sels), vec![(4, 4)]);
}

#[test]
fn tidies_trailing_whitespace_and_the_final_newline() {
    let mut d = doc("a  \n\tb \t\n  \nc ");
    let mut sels = vec![Sel::caret(14)];
    assert!(d.tidy(&mut sels, true, true, false));
    assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("a\n\tb\n\nc \n", 8));
    assert!(!d.tidy(&mut sels, true, true, false));
    let mut sels = vec![Sel::caret(0)];
    assert!(d.tidy(&mut sels, true, false, false));
    assert_eq!(d.rope.to_string(), "a\n\tb\n\nc\n");
    let mut f = doc("a\n\n\n");
    let mut sels = vec![Sel::caret(4)];
    assert!(!f.tidy(&mut sels, false, true, true));
    let mut sels = vec![Sel::caret(0)];
    assert!(f.tidy(&mut sels, false, true, true));
    assert_eq!(f.rope.to_string(), "a\n");
    assert!(!f.tidy(&mut sels, false, false, true));
}

#[test]
fn detects_and_converts_indentation_and_round_trips_encodings() {
    assert_eq!(doc("a\n  b\n    c\n").detect_indent(), Some((true, 2)));
    assert_eq!(doc("a\n\tb\n\t\tc\n    d").detect_indent(), Some((false, 0)));
    assert_eq!(doc("a\nb").detect_indent(), None);
    assert_eq!(doc("a\n    b(\n      c)\n    d\ne\n").detect_indent(), Some((true, 4)));
    assert_eq!(doc("a\n  b\n    c\n  \ne\n  f\n").detect_indent(), Some((true, 2)));
    assert_eq!(doc("/*\n * a\n */\n").detect_indent(), None);
    let mut d = doc("a\n\tb\n\t  c\n");
    let mut sels = vec![Sel::caret(3)];
    d.convert_indent(&mut sels, true, 4);
    assert_eq!((d.rope.to_string().as_str(), sels[0].head), ("a\n    b\n      c\n", 6));
    d.convert_indent(&mut sels, false, 4);
    assert_eq!(d.rope.to_string(), "a\n\tb\n\t  c\n");

    let path = std::env::temp_dir().join(format!("halo-encoding-test-{}.txt", std::process::id()));
    std::fs::write(&path, [0xFF, 0xFE, b'h', 0, 0xE9, 0, b'\r', 0, b'\n', 0]).unwrap();
    let mut d = Document::load(&path).unwrap();
    assert_eq!((d.rope.to_string().as_str(), d.encoding, d.crlf), ("h\u{e9}\n", Encoding::Utf16Le, true));
    d.encoding = Encoding::Latin1;
    d.crlf = false;
    d.save().unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), [b'h', 0xE9, b'\n']);
    assert!(Document::load(&path).unwrap().note.is_some());
    assert_eq!(Document::load_as(&path, Some(Encoding::Latin1)).unwrap().rope.to_string(), "h\u{e9}\n");
    assert_eq!(d.load_again(&path).unwrap().rope.to_string(), "h\u{e9}\n");
    d.apply(&mut vec![Sel::caret(0)], vec![(0, 0, "\u{2019}".into())], Kind::Other, After::Map);
    assert!(d.save().unwrap_err().contains('\u{2019}') && d.is_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), [b'h', 0xE9, b'\n']);
    for encoding in Encoding::ALL {
        assert_eq!(encoding.decode(&encoding.encode("a\u{e9}")), ("a\u{e9}".to_owned(), false));
    }
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn tells_binary_files_from_text_in_every_encoding() {
    let path = Path::new("x.txt");
    let load = |bytes: &[u8]| Document::from_bytes(path, bytes, None, false);
    for encoding in Encoding::ALL {
        let bytes = encoding.encode("caf\u{e9} text\n");
        assert!(Document::from_bytes(path, &bytes, Some(encoding), false).is_some(), "{encoding:?}");
    }
    assert!(load(b"").is_some_and(|d| d.len() == 0));
    assert!(load(b"MZ\0\x01\x02").is_none());
    assert!(load(&[0x80; 200]).is_none());
    assert!(load(b"h\xe9llo").is_some());
    assert!(Document::from_bytes(path, b"MZ\0\x01\x02", None, true).is_some());
    assert!(load(&[0xFF, 0xFE, b'h', 0, b'i', 0]).is_some());
}

#[test]
fn finds_and_resolves_conflicts() {
    let text = "a\n<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> branch\nb\n<<<<<<< HEAD\nx\n||||||| base\no\n=======\ny\n>>>>>>> branch";
    let mut d = doc(text);
    let mut sels = vec![Sel::caret(0)];
    assert_eq!(d.conflicts(), [[1, 3, 3, 5], [7, 9, 11, 13]]);
    d.resolve(&mut sels, [7, 9, 11, 13], Take::Both);
    d.resolve(&mut sels, [1, 3, 3, 5], Take::Incoming);
    assert_eq!(d.rope.to_string(), "a\ntheirs\nb\nx\ny\n");
    assert!(d.conflicts().is_empty());
    d.undo(&mut sels);
    assert_eq!(d.conflicts(), [[1, 3, 3, 5]]);
    d.resolve(&mut sels, [1, 3, 3, 5], Take::Current);
    assert_eq!(d.rope.to_string(), "a\nours\nb\nx\ny\n");
}

#[test]
fn mixed_line_endings_follow_the_majority() {
    let crlf = |text: &str| Document::from_bytes(Path::new("a.txt"), text.as_bytes(), None, false).map(|d| (d.crlf, d.rope.to_string())).unwrap();
    assert_eq!(crlf("a\r\nb\nc\n"), (false, "a\nb\nc\n".to_owned()));
    assert_eq!(crlf("a\r\nb\r\nc\n"), (true, "a\nb\nc\n".to_owned()));
}

#[test]
fn crlf_and_bom_round_trip() {
    let path = std::env::temp_dir().join(format!("halo-buffer-test-{}.txt", std::process::id()));
    std::fs::write(&path, "\u{feff}a\r\nb\r\n").unwrap();
    let mut d = Document::load(&path).unwrap();
    assert_eq!(d.rope.to_string(), "a\nb\n");
    let mut sels = vec![Sel::caret(1)];
    d.insert_text(&mut sels, "!");
    d.save().unwrap();
    assert!(!d.is_dirty());
    assert_eq!(std::fs::read(&path).unwrap(), "\u{feff}a!\r\nb\r\n".as_bytes());
    std::fs::remove_file(&path).unwrap();
}
