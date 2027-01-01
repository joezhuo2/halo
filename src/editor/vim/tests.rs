use super::*;

fn run(text: &str, at: usize, keys: &str) -> (String, usize, Vim) {
    let mut buf = Document::from_text(text, "t".into());
    buf.path = Some("t.rs".into());
    let mut syntax = Syntax::default();
    let mut sels = vec![Sel::caret(at)];
    let mut vim = Vim::default();
    let mut events: Vec<Event> = keys
        .split('|')
        .flat_map(|part| match part {
            "<esc>" => vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }],
            "<c-v>" => [true, false].map(|pressed| Event::Key { key: Key::V, physical_key: None, pressed, repeat: false, modifiers: eframe::egui::Modifiers::CTRL }).to_vec(),
            "<cr>" => vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }],
            text => vec![Event::Text(text.into())],
        })
        .collect();
    let mut chunks = vec![];
    while !events.is_empty() {
        chunks.push(vec![events.remove(0)]);
    }
    for mut chunk in chunks {
        vim.keys(&mut chunk, &mut buf, &mut syntax, &mut sels, "    ", 4);
        for e in chunk {
            if let (Mode::Insert, Event::Text(t)) = (vim.mode, &e) {
                buf.insert_text(&mut sels, t);
            }
        }
    }
    (buf.rope.to_string(), sels[0].head, vim)
}

#[test]
fn motions_and_operators() {
    assert_eq!(run("one two three", 0, "w").1, 4);
    assert_eq!(run("one two three", 0, "2w").1, 8);
    assert_eq!(run("one two three", 0, "e").1, 2);
    assert_eq!(run("one two three", 8, "b").1, 4);
    assert_eq!(run("one two three", 0, "$").1, 12);
    assert_eq!(run("one two three", 0, "dw").0, "two three");
    assert_eq!(run("one two three", 0, "d2w").0, "three");
    assert_eq!(run("one two three", 0, "cw|ONE|<esc>").0, "ONE two three");
    assert_eq!(run("a b c", 0, "cw|X|<esc>").0, "X b c");
    assert_eq!(run("one two three", 2, "cw|X|<esc>").0, "onX two three");
    assert_eq!(run("a b c", 0, "2cW|X|<esc>").0, "X c");
    assert_eq!(run("one two three", 4, "D").0, "one ");
    assert_eq!(run("abc", 0, "x").0, "bc");
    assert_eq!(run("abc", 0, "3x").0, "");
    assert_eq!(run("a,b,c", 0, "dt,").0, ",b,c");
    assert_eq!(run("a,b,c", 0, "df,").0, "b,c");
    assert_eq!(run("a,b,c", 0, "f,;").1, 3);
    assert_eq!(run("abc", 1, "rx").0, "axc");
    let (text, at, _) = run("ab cd", 2, "r|<cr>");
    assert_eq!((text.as_str(), at), ("ab\ncd", 3));
    assert_eq!(run("ajb\nc", 0, "f|<cr>|x").0, "jb\nc");
    assert_eq!(run("abc", 0, "~~").0, "ABc");
    assert_eq!(run("one\ntwo\n", 0, "dw").0, "\ntwo\n");
}

#[test]
fn lines_yank_paste_and_undo() {
    assert_eq!(run("a\nb\nc", 0, "dd").0, "b\nc");
    assert_eq!(run("a\nb\nc", 2, "dj").0, "a");
    assert_eq!(run("a\nb\nc", 4, "dd").0, "a\nb");
    assert_eq!(run("a\nb\nc", 0, "yyp").0, "a\na\nb\nc");
    assert_eq!(run("a\nb\nc", 4, "yyp").0, "a\nb\nc\nc");
    assert_eq!(run("a\nb\nc", 0, "ddp").0, "b\na\nc");
    assert_eq!(run("ab", 0, "xp").0, "ba");
    assert_eq!(run("a\nb\nc", 0, "2dd").0, "c");
    assert_eq!(run("a\nb", 0, "ddu").0, "a\nb");
    assert_eq!(run("a\nb\nc", 0, "G").1, 4);
    assert_eq!(run("a\nb\nc", 4, "gg").1, 0);
    assert_eq!(run("a\nb\nc", 0, "2G").1, 2);
    assert_eq!(run("a\nb", 0, ">>").0, "    a\nb");
    assert_eq!(run("a\nb", 0, "J").0, "a b");
}

#[test]
fn inserts_visual_search_and_repeat() {
    assert_eq!(run("ab", 0, "a|X|<esc>").0, "aXb");
    assert_eq!(run("ab", 0, "A|!|<esc>").0, "ab!");
    assert_eq!(run("  ab", 3, "I|-|<esc>").0, "  -ab");
    assert_eq!(run("a", 0, "o|b|<esc>").0, "a\nb");
    assert_eq!(run("a", 0, "O|b|<esc>").0, "b\na");
    assert_eq!(run("a b c", 0, "dw.").0, "c");
    assert_eq!(run("a b", 0, "i|x|<esc>|w|.").0, "xa xb");
    assert_eq!(run("one two", 0, "vey").2.reg.text, "one");
    assert_eq!(run("one two", 0, "vex").0, " two");
    assert_eq!(run("a\nb\nc", 0, "Vjd").0, "c");
    assert_eq!(run("a\nb\nc", 0, "vjd").0, "\nc");
    assert_eq!(run("foo bar foo", 1, "/|foo|<cr>").1, 8);
    assert_eq!(run("foo bar foo", 0, "*").1, 8);
    assert_eq!(run("foo bar foo", 8, "N").1, 8);
    let (_, at, vim) = run("a\nb\nc", 0, ":|3|<cr>");
    assert_eq!((at, vim.line), (4, None));
}

#[test]
fn one_undo_takes_back_a_whole_insert() {
    assert_eq!(run("one", 0, "o|foo|<esc>|u").0, "one");
    assert_eq!(run("one", 0, "O|foo|<esc>|u").0, "one");
    assert_eq!(run("one", 0, "o|foo|<esc>|.u").0, "one\nfoo");
    assert_eq!(run("one", 0, "i|a|\n|b|<esc>|u").0, "one");
    assert_eq!(run("one", 0, "A|foo|<esc>|A|bar|<esc>|u").0, "onefoo");
}

#[test]
fn a_count_repeats_the_inserted_text() {
    let (text, at, _) = run("ab", 0, "2i|x|<esc>");
    assert_eq!((text.as_str(), at), ("xxab", 1));
    assert_eq!(run("ab", 0, "3a|x|y|<esc>").0, "axyxyxyb");
    assert_eq!(run("ab", 0, "2A|!|<esc>").0, "ab!!");
    assert_eq!(run("  ab", 3, "2I|-|<esc>").0, "  --ab");
    assert_eq!(run("  a\nb", 2, "2o|x|<esc>").0, "  a\n  x\n  x\nb");
    assert_eq!(run("  a", 2, "2O|x|<esc>").0, "  x\n  x\n  a");
    assert_eq!(run("ab", 0, "2i|x|<esc>|u").0, "ab");
    assert_eq!(run("ab", 0, "2o|x|<esc>|u").0, "ab");
    assert_eq!(run("ab", 0, "2i|x|<esc>|.").0, "xxxxab");
    assert_eq!(run("ab", 0, "2i|<esc>").0, "ab");
}

#[test]
fn an_empty_search_repeats_the_last_one() {
    assert_eq!(run("a foo foo", 0, "/|foo|<cr>|/|<cr>").1, 6);
    assert_eq!(run("foo a foo", 4, "/|foo|<cr>|?|<cr>").1, 0);
    assert_eq!(run("xz", 0, "/|x|<cr>|/|<cr>|:|%s//y/g|<cr>").0, "yz");
    assert_eq!(run("xz", 0, "/|<cr>|:|%s//x/g|<cr>").0, "xz");
}

#[test]
fn syntax_text_objects_and_motions() {
    let text = "struct S;\nimpl S {\n    fn f(a: u8, b: u8) {\n        g(a);\n    }\n}\nfn h() {}\n";
    let at = |s: &str| text.find(s).unwrap();
    assert_eq!(run(text, at("g(a)"), "dif").0, text.replace("g(a);", ""));
    assert_eq!(run(text, at("g(a)"), "daf").0, text.replace("fn f(a: u8, b: u8) {\n        g(a);\n    }", ""));
    assert_eq!(run(text, at("b: u8"), "daa").0, text.replace(", b: u8", ""));
    assert_eq!(run(text, at("a: u8"), "cia|x: i8|<esc>").0, text.replace("a: u8", "x: i8"));
    assert_eq!(run(text, at("g(a)"), "vac|y").2.reg.text, text[at("impl")..at("\nfn h")].to_owned());
    assert_eq!(run(text, at("g(a)"), "vic|d").0, text.replace("    fn f(a: u8, b: u8) {\n        g(a);\n    }", "    "));
    assert_eq!(run(text, 0, "]f").1, at("fn f"));
    assert_eq!(run(text, 0, "2]f").1, at("fn h"));
    assert_eq!(run(text, at("fn h"), "[c").1, at("impl"));
    assert_eq!(run(text, at("fn f"), "]a").1, at("a: u8"));
    assert_eq!(run(text, at("fn h"), "d[f").0, text.replace("fn f(a: u8, b: u8) {\n        g(a);\n    }\n}\n", ""));
    assert_eq!(run(text, 0, "dif").0, text);
    assert_eq!(run("plain words", 0, "]f").1, 0);
}

#[test]
fn word_quote_bracket_tag_and_paragraph_objects() {
    assert_eq!(run("one two three", 5, "diw").0, "one  three");
    assert_eq!(run("one two three", 5, "daw").0, "one three");
    assert_eq!(run("one two", 5, "daw").0, "one");
    assert_eq!(run("  two", 3, "daw").0, "  ");
    assert_eq!(run("one two three", 0, "2daw").0, "three");
    assert_eq!(run("one two three", 0, "d3iw").0, " three");
    assert_eq!(run("a foo.bar b", 3, "diW").0, "a  b");
    assert_eq!(run("one two one", 0, "ciw|x|<esc>|w|.").0, "x x one");
    assert_eq!(run("a\n\nb", 2, "ciw|x|<esc>").0, "a\nx\nb");
    assert_eq!(run(r#"f("a \" b", 'c')"#, 5, "di\"").0, r#"f("", 'c')"#);
    assert_eq!(run(r#"f("ab", "c")"#, 0, "ci\"|x|<esc>").0, r#"f("x", "c")"#);
    assert_eq!(run(r#"x = "ab" ;"#, 5, "da\"").0, "x = ;");
    assert_eq!(run("x = '' ;", 4, "ci'|a|<esc>").0, "x = 'a' ;");
    assert_eq!(run("f(a, (b), c)", 6, "di(").0, "f(a, (), c)");
    assert_eq!(run("f(a, (b), c)", 6, "d2i(").0, "f()");
    assert_eq!(run("f(a, (b), c)", 11, "dab").0, "f");
    assert_eq!(run("a[1] <b>", 2, "ci[|2|<esc>").0, "a[2] <b>");
    assert_eq!(run("a[1] <b>", 6, "da<").0, "a[1] ");
    assert_eq!(run("f {\n    a;\n    b;\n}", 8, "di{").0, "f {\n}");
    assert_eq!(run("f {\n    a;\n    b;\n}", 8, "ci{|x|<esc>").0, "f {\n    x\n}");
    assert_eq!(run("f {}", 2, "ci{|x|<esc>").0, "f {x}");
    assert_eq!(run("no brackets", 3, "di(").0, "no brackets");
    assert_eq!(run("<a><b c='>'>x</b><br/></a>", 13, "dit").0, "<a><b c='>'></b><br/></a>");
    assert_eq!(run("<a><b>x</b></a>", 6, "dat").0, "<a></a>");
    assert_eq!(run("<a><b>x</b></a>", 6, "d2it").0, "<a></a>");
    assert_eq!(run("a\nb\n\nc\n", 0, "dip").0, "\nc\n");
    assert_eq!(run("a\nb\n\nc\n", 0, "dap").0, "c\n");
    assert_eq!(run("a\n\nb\n", 3, "dap").0, "a\n");
    assert_eq!(run("a\n\nb\n\nc", 0, "yap").2.reg, Reg { text: "a\n\n".into(), shape: Shape::Lines });
}

#[test]
fn visual_objects_grow_when_repeated() {
    assert_eq!(run("f(a, (b, d), c)", 6, "vi(y").2.reg.text, "b, d");
    assert_eq!(run("f(a, (b, d), c)", 6, "vi(i(y").2.reg.text, "a, (b, d), c");
    assert_eq!(run("one two three four", 0, "viwiwiwy").2.reg.text, "one two");
    assert_eq!(run("a\nb\n\nc", 0, "vipd").0, "\nc");
    assert_eq!(run("one two", 0, "viwc|x|<esc>").0, "x two");
}

#[test]
fn registers_keep_append_shift_and_discard() {
    assert_eq!(run("one two", 0, "\"ayiww\"byiw\"ap").0, "one tonewo");
    assert_eq!(run("a\nb\nc", 0, "\"ayyj\"Ayyj\"ap").0, "a\nb\nc\na\nb");
    assert_eq!(run("one two", 0, "yiwwdiw\"0p").0, "one one");
    assert_eq!(run("a\nb\nc\nd", 0, "dddd\"2p").0, "c\na\nd");
    assert_eq!(run("a\nb\nc\nd", 0, "2dd\"1p").0, "c\na\nb\nd");
    assert_eq!(run("ab\nc", 0, "xjdd\"-p").0, "ba");
    assert_eq!(run("one two", 0, "yiww\"_diwp").0, "one one");
    assert_eq!(run("one two", 0, "yiww\"_diw").2.reg.text, "one");
    assert_eq!(run("one two", 0, "viw\"zyw\"zP").0, "one onetwo");
    assert_eq!(run("a\nb", 0, "\"qp").0, "a\nb");
    assert_eq!(run("a b c d", 0, "\"adw\"_dw.\"aP").0, "a d");
    let mut vim = run("one two", 0, "\"+yiw").2;
    assert_eq!((vim.clip.text.as_str(), vim.regs.len()), ("one", 0));
    vim.reset();
    assert_eq!(vim.reg.text, "one");
}

fn press(vim: &mut Vim, buf: &mut Document, sels: &mut Vec<Sel>, events: Vec<Event>) -> Out {
    let mut events = events;
    vim.keys(&mut events, buf, &mut Syntax::default(), sels, "    ", 4)
}

#[test]
fn the_clipboard_registers_wait_for_the_paste_event() {
    let (mut vim, mut buf, mut sels) = (Vim::default(), Document::from_text("ab", "t".into()), vec![Sel::caret(0)]);
    let text = |t: &str| vec![Event::Text(t.into())];
    assert_eq!(press(&mut vim, &mut buf, &mut sels, text("yl")).copy.as_deref(), Some("a"));
    assert!(press(&mut vim, &mut buf, &mut sels, text("\"ayl")).copy.is_none());
    assert!(press(&mut vim, &mut buf, &mut sels, text("\"+p")).paste);
    assert_eq!(buf.rope.to_string(), "ab");
    press(&mut vim, &mut buf, &mut sels, vec![Event::Paste("x\r\n".into())]);
    assert_eq!(buf.rope.to_string(), "ab\nx");
    press(&mut vim, &mut buf, &mut sels, vec![Event::Paste("stray".into())]);
    assert_eq!(buf.rope.to_string(), "ab\nx");
    assert!(press(&mut vim, &mut buf, &mut sels, text("gg.")).paste);
    press(&mut vim, &mut buf, &mut sels, vec![Event::Paste("y".into())]);
    assert_eq!(buf.rope.to_string(), "ayb\nx");
    vim.place(0, true);
    press(&mut vim, &mut buf, &mut sels, vec![Event::Paste("held".into()), Event::Paste("held".into())]);
    assert_eq!((vim.mode, buf.rope.to_string().as_str()), (Mode::VisualBlock, "ayb\nx"));
}

#[test]
fn marks_jump_take_operators_and_follow_edits() {
    assert_eq!(run("a b\n  c d\ne", 8, "maG'a").1, 6);
    assert_eq!(run("a b\n  c d\ne", 8, "maG`a").1, 8);
    assert_eq!(run("a\nb\nc\nd", 2, "majd'a").0, "a\nd");
    assert_eq!(run("one two", 4, "ma0d`a").0, "two");
    assert_eq!(run("a\nb\nc", 4, "magg|O|x|<esc>|gg'a").1, 6);
    assert_eq!(run("a\nb\nc", 4, "maggddugg'a").1, 4);
    assert_eq!(run("a\nb\nc", 2, "G''").1, 2);
    assert_eq!(run("a\nb\nc", 2, "G``G``").1, 2);
    assert_eq!(run("one two", 0, "wviw|<esc>|0`>").1, 6);
    assert_eq!(run("a\nb", 0, "'x").1, 0);
    assert_eq!(run("a\nb\nc", 2, "mAgg'A").1, 2);
    let (mut vim, mut buf, mut sels) = (run("a\nbc", 3, "mB").2, Document::from_text("other", "u".into()), vec![Sel::caret(0)]);
    vim.place(9, false);
    let out = press(&mut vim, &mut buf, &mut sels, vec![Event::Text("`B".into())]);
    assert_eq!(out.cmds, [Command::GoToBookmark("t.rs".into(), 1), Command::GoTo(2, 2)]);
}

#[test]
fn visual_block_inserts_changes_yanks_and_repeats() {
    let text = "abcd\nefgh\nijkl";
    assert_eq!(run(text, 1, "<c-v>|jjI|-|<esc>").0, "a-bcd\ne-fgh\ni-jkl");
    assert_eq!(run(text, 1, "<c-v>|jjlA|-|<esc>").0, "abc-d\nefg-h\nijk-l");
    assert_eq!(run(text, 1, "<c-v>|jjI|-+|<esc>|u").0, text);
    assert_eq!(run(text, 1, "<c-v>|jlc|X|<esc>").0, "aXd\neXh\nijkl");
    assert_eq!(run(text, 1, "<c-v>|jlc|X|<esc>|u").0, text);
    assert_eq!(run(text, 2, "<c-v>|jhd").0, "ad\neh\nijkl");
    assert_eq!(run(text, 1, "<c-v>|jd|.").0, "ad\neh\nijkl");
    assert_eq!(run(text, 0, "<c-v>|jI|-|<esc>|jj0|.").0, "-abcd\n-efgh\n-ijkl");
    assert_eq!(run(text, 0, "<c-v>|jly").2.reg, Reg { text: "ab\nef".into(), shape: Shape::Block });
    assert_eq!(run(text, 0, "<c-v>|jly$p").0, "abcdab\nefghef\nijkl");
    assert_eq!(run(text, 0, "<c-v>|jyGP").0, "abcd\nefgh\naijkl\ne");
    assert_eq!(run("ab\ncdef\ngh", 0, "<c-v>|jyG$p").0, "ab\ncdef\ngha\n  c");
    assert_eq!(run("abc\nd\nefg", 1, "<c-v>|jjI|-|<esc>").0, "a-bc\nd\ne-fg");
    assert_eq!(run("abc\nd\nefg", 1, "<c-v>|jjA|-|<esc>").0, "ab-c\nd -\nef-g");
    assert_eq!(run("abc\nd\nefg", 0, "<c-v>|jj$A|;|<esc>").0, "abc;\nd;\nefg;");
    assert_eq!(run("abc\nd\nefg", 1, "<c-v>|jjD").0, "a\nd\ne");
    assert_eq!(run(text, 1, "<c-v>|jlrx").0, "axxd\nexxh\nijkl");
    assert_eq!(run(text, 1, "<c-v>|jlU").0, "aBCd\neFGh\nijkl");
    assert_eq!(run(text, 0, "yl|<c-v>|<esc>").0, text);
    assert_eq!(run(text, 0, "yl|<c-v>|jlp").0, "acd\nagh\nijkl");
    assert_eq!(run(text, 0, "<c-v>|jlolo|d").0, "acd\negh\nijkl");
    assert_eq!(run(text, 0, "<c-v>|j|<c-v>").2.mode, Mode::Normal);
    assert_eq!(run(text, 0, "<c-v>|jVd").0, "ijkl");
    assert_eq!(run(text, 0, "<c-v>|j>").0, "    abcd\n    efgh\nijkl");
}

#[test]
fn visual_changes_put_and_repeat_on_the_same_amount() {
    assert_eq!(run("abcdef", 0, "vld.").0, "ef");
    assert_eq!(run("a\nb\nc\nd\ne", 0, "Vjd.").0, "e");
    assert_eq!(run("abcdef", 0, "vlc|x|<esc>|l|.").0, "xxef");
    assert_eq!(run("one two", 0, "yiwwviwp").0, "one one");
    assert_eq!(run("a\nb\nc", 0, "yyjVp").0, "a\na\nc");
    assert_eq!(run("a\nb", 0, "yyjVp").0, "a\na");
    assert_eq!(run("a\nxyz", 0, "yyjlvp").0, "a\nx\na\nz");
    assert_eq!(run("abc", 0, "vlrx").0, "xxc");
    assert_eq!(run("one two", 0, "ciw|x|<esc>|u").0, "one two");
}

#[test]
fn star_takes_whole_words_and_keeps_the_pattern_without_one() {
    assert_eq!(run("id width id", 0, "*").1, 9);
    assert_eq!(run("id width id", 0, "*|:|%s//key/g|<cr>").0, "key width key");
    assert_eq!(run("id x id", 6, "#").1, 0);
    assert_eq!(run("id width id", 0, "*n").1, 0);
    assert_eq!(run("  id, id", 0, "*").1, 6);
    assert_eq!(run("ab\n\nab", 0, "/|ab|<cr>|gg|j*|:|%s//x/|<cr>").0, "x\n\nx");
    assert_eq!(run("a b a b a", 0, "*999998n").1, 0);
}

#[test]
fn a_missing_last_slash_keeps_spaces() {
    assert_eq!(run("a,b", 0, ":|s/,/, |<cr>").0, "a, b");
    assert_eq!(run("a,b", 0, ":|s/,/;/g |<cr>").0, "a;b");
    assert_eq!(run("a b", 0, ":|s/ |<cr>").0, "ab");
    assert_eq!(run("a\nb\nc", 0, ":| 2 |<cr>").1, 2);
}

#[test]
fn huge_counts_end_at_once() {
    let start = std::time::Instant::now();
    assert_eq!(run("a b c", 0, "999999d999999w").0, "");
    assert_eq!(run("a b c", 4, "999999d999999b").0, "c");
    assert_eq!(run("a b c", 0, "999999d999999e").0, "");
    let text = format!("{}\n", "x".repeat(200));
    for keys in ["yy999999p", "yy999999P", "yiw999999p", "yyV999999p", "yiwv999999p", "<c-v>|y999999999p"] {
        let (out, _, _) = run(&text, 0, keys);
        assert!(out.len() <= MAX_PUT + text.len(), "{keys}");
    }
    assert_eq!(run(&text, 0, "yy999999p").0, text);
    assert_eq!(run("ab", 0, "yl3p").0, "aaaab");
    assert!(start.elapsed().as_secs() < 20);
}

#[test]
fn dw_stops_at_the_line_end_only_for_its_last_word() {
    assert_eq!(run("a b\nc d", 0, "d3w").0, "d");
    assert_eq!(run("a b\nc d", 0, "d2w").0, "\nc d");
    assert_eq!(run("a b\nc d", 2, "dw").0, "a \nc d");
    assert_eq!(run("a b\nc d\ne", 0, "2d2w").0, "\ne");
}

#[test]
fn whole_word_patterns_work_in_large_files() {
    let text = format!("{}word", "some other words\n".repeat(150_000));
    let out = run(&text, 0, ":|%s/\\<word\\>/x/|<cr>").0;
    assert!(out.ends_with("words\nx"));
}

#[test]
fn substitutes_with_ranges_flags_and_repeat() {
    let text = "aa ab\naa\nba a\n";
    assert_eq!(run(text, 0, ":|s/a/x/|<cr>").0, "xa ab\naa\nba a\n");
    assert_eq!(run(text, 0, ":|s/a/x/g|<cr>").0, "xx xb\naa\nba a\n");
    assert_eq!(run(text, 0, ":|%s/a/x|<cr>").0, "xa ab\nxa\nbx a\n");
    assert_eq!(run(text, 0, ":|%s/a/x/g|<cr>|u").0, text);
    assert_eq!(run(text, 0, ":|2,3s/a/x/g|<cr>").0, "aa ab\nxx\nbx x\n");
    assert_eq!(run(text, 6, ":|.,$s/a/x/g|<cr>").0, "aa ab\nxx\nbx x\n");
    assert_eq!(run(text, 0, ":|.,+1s#a#/#|<cr>").0, "/a ab\n/a\nba a\n");
    assert_eq!(run(text, 0, "ma2G|:|'a,.s/a/x/|<cr>").0, "xa ab\nxa\nba a\n");
    assert_eq!(run(text, 0, "Vj:|s/a/x/g|<cr>").0, "xx xb\nxx\nba a\n");
    assert_eq!(run(text, 0, ":|%s/A/x/gi|<cr>").0, "xx xb\nxx\nbx x\n");
    assert_eq!(run(text, 0, ":|%s/zz/x/|<cr>").0, text);
    assert_eq!(run(text, 0, ":|%s/a/x/gp|<cr>").0, text);
    assert_eq!(run(text, 0, ":|%s/a/x/gn|<cr>").0, text);
    assert_eq!(run(text, 0, ":|s/a/x/|<cr>|j|:|s|<cr>").0, "xa ab\nxa\nba a\n");
    assert_eq!(run(text, 0, "/|ab|<cr>|:|%s//z/|<cr>").0, "aa z\naa\nba a\n");
    assert_eq!(run(text, 0, ":|%s/$/;/|<cr>").0, "aa ab;\naa;\nba a;\n");
    assert_eq!(run(text, 0, ":|%s/\\n/,/|<cr>").0, "aa ab,aa,ba a\n");
    assert_eq!(run(text, 0, ":|%s/^/- /|<cr>").1, 13);
    assert_eq!(run("a b", 0, ":|s/ /\\r/|<cr>").0, "a\nb");
    assert_eq!(run("axb\n\nc", 0, ":|%s/x*/-/g|<cr>").0, "-a-b\n-\n-c");
    assert_eq!(run("a/b", 0, ":|s/\\//./|<cr>").0, "a.b");
    assert_eq!(run("", 0, ":|%s/^/x/|<cr>").0, "x");
    assert_eq!(run("a\nb\nc", 0, ":|999|<cr>").1, 4);
}

#[test]
fn substitute_asks_before_each_change_with_the_c_flag() {
    let text = "a a\na a";
    assert_eq!(run(text, 0, ":|%s/a/xx/gc|<cr>|ynyn").0, "xx a\nxx a");
    assert_eq!(run(text, 0, ":|%s/a/xx/gc|<cr>|na").0, "a xx\nxx xx");
    assert_eq!(run(text, 0, ":|%s/a/xx/gc|<cr>|nl").0, "a xx\na a");
    assert_eq!(run(text, 0, ":|%s/a/xx/gc|<cr>|y|<esc>|x").0, "x a\na a");
    assert_eq!(run(text, 0, ":|%s/a/xx/gc|<cr>|yyyy|u").0, text);
    let (_, _, vim) = run(text, 0, ":|%s/a/xx/gc|<cr>|n");
    assert!(vim.asking() && vim.status().starts_with("Replace with \"xx\"?"));
}

#[test]
fn vim_patterns_become_regular_expressions() {
    let out = |p: &str| substitute::translate(p).map(|r| r.0);
    for (vim, regex) in [
        (r"\(a\|b\)\+", "(a|b)+"), (r"a+(b)", r"a\+\(b\)"), (r"\v(a|b)+", "(a|b)+"), (r"\va\+", r"a\+"),
        (r"\<x\>", r"\b(?=\w)x\b(?<=\w)"), (r"a\{2,}b\{-1,3}", "a{2,}b{1,3}?"), (r".\{-}", ".*?"), ("*a*", r"\*a*"),
        (r"^a$b^$", r"^a\$b\^$"), (r"[^a]x", r"[^a\n]x"), ("[]a]", r"[\]a]"), ("a[", r"a\["), (r"\V.*", r"\.\*"), (r"\%(a\)", "(?:a)"),
        (r"\s\S", r"[ \t][^ \t\n]"), (r"a\=b\?", "a?b?"), (r"\(a\)\1", r"(a)(?:\1)"),
    ] {
        assert_eq!(out(vim).as_deref(), Ok(regex), "{vim}");
    }
    for bad in [r"a\zsb", r"a\@=", "~", "a\\", r"a\{2"] {
        assert!(out(bad).is_err(), "{bad}");
    }
    assert_eq!(substitute::translate(r"\cab").unwrap().1, Some(true));
    assert_eq!(run("foo bar", 0, r":|s/\(\w*\) \(\w*\)/\u\2 \U\1\E&/|<cr>").0, "Bar FOOfoo bar");
    assert_eq!(run("a1 b2", 0, r":|s/[a-z]\d/<&>\&/g|<cr>").0, "<a1>& <b2>&");
    assert_eq!(run("abc", 0, r":|s/x*/-/g|<cr>").0, "-a-b-c");
}
