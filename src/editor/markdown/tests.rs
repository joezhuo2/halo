use super::*;

fn text(spans: &[Span]) -> String {
    plain(spans)
}

fn only(source: &str) -> Block {
    let mut blocks = parse(source);
    assert_eq!(blocks.len(), 1, "{blocks:?}");
    blocks.remove(0)
}

#[test]
fn parses_headings_inline_styles_links_and_breaks() {
    let blocks = parse("# Hello *World*\n\nSome **bold** ~~gone~~ `code` [site](https://a.b/c) and ![alt](img.png)  \nnext\\\nline\n");
    let Kind::Heading(1, anchor, spans) = &blocks[0].kind else { panic!("{blocks:?}") };
    assert_eq!((anchor.as_str(), text(spans).as_str()), ("hello-world", "Hello World"));
    assert!(matches!(&spans[1], Span::Text(t, s) if t == "World" && s.italic));
    let Kind::Para(spans) = &blocks[1].kind else { panic!() };
    assert_eq!(blocks[1].line, 2);
    assert!(spans.iter().any(|s| matches!(s, Span::Text(t, st) if t == "bold" && st.bold)));
    assert!(spans.iter().any(|s| matches!(s, Span::Text(t, st) if t == "gone" && st.strike)));
    assert!(spans.iter().any(|s| matches!(s, Span::Text(t, st) if t == "code" && st.code)));
    assert!(spans.iter().any(|s| matches!(s, Span::Text(t, st) if t == "site" && st.link.as_deref() == Some("https://a.b/c"))));
    assert!(spans.iter().any(|s| matches!(s, Span::Image { url, alt, .. } if url == "img.png" && alt == "alt")));
    assert_eq!(spans.iter().filter(|s| matches!(s, Span::Break(true))).count(), 2);
}

#[test]
fn parses_nested_and_task_lists() {
    let Kind::List(None, items) = only("- one\n  - inner\n- [x] done\n- [ ] todo\n").kind else { panic!() };
    assert_eq!(items.len(), 3);
    assert_eq!(items[0].task, None);
    assert!(matches!(&items[0].blocks[0].kind, Kind::Para(s) if text(s) == "one"));
    assert!(matches!(&items[0].blocks[1].kind, Kind::List(None, inner) if inner.len() == 1));
    assert_eq!((items[1].task, items[2].task), (Some(true), Some(false)));
    let Kind::List(Some(3), items) = only("3. a\n4. b\n").kind else { panic!() };
    assert_eq!(items.len(), 2);
}

#[test]
fn parses_code_quotes_rules_html_and_footnotes() {
    assert_eq!(only("```rust\nfn a() {}\n```\n").kind, Kind::Code("rust".into(), "fn a() {}\n".into()));
    assert_eq!(only("    indented\n").kind, Kind::Code(String::new(), "indented\n".into()));
    let Kind::Quote(inner) = only("> quoted\n> > deeper\n").kind else { panic!() };
    assert!(matches!(&inner[0].kind, Kind::Para(s) if text(s) == "quoted"));
    assert!(matches!(&inner[1].kind, Kind::Quote(_)));
    assert_eq!(only("---\n").kind, Kind::Rule);
    assert!(matches!(only("<div>raw</div>\n").kind, Kind::Para(s) if text(&s) == "raw"));
    let blocks = parse("Text[^1]\n\n[^1]: The note\n");
    assert!(matches!(&blocks[0].kind, Kind::Para(s) if s.contains(&Span::Note("1".into()))));
    assert!(matches!(&blocks[1].kind, Kind::Note(label, inner) if label == "1" && inner.len() == 1));
}

#[test]
fn parses_tables_with_alignment() {
    let Kind::Table(aligns, head, rows) = only("| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |\n| x | y | z |\n").kind else { panic!() };
    assert_eq!(aligns, [Alignment::Left, Alignment::Center, Alignment::Right]);
    assert_eq!(head.iter().map(|c| text(c)).collect::<Vec<_>>(), ["a", "b", "c"]);
    assert_eq!(rows.len(), 2);
    assert_eq!(text(&rows[1][2]), "z");
}

#[test]
fn maps_blocks_to_source_lines() {
    let blocks = parse("# One\n\npara\n\n- a\n- b\n\n```\ncode\n```\n");
    assert_eq!(blocks.iter().map(|b| b.line).collect::<Vec<_>>(), [0, 2, 4, 7]);
    let marks = [(0, 0.0), (2, 100.0), (6, 300.0)];
    assert_eq!(y_for_line(&marks, 0.0), 0.0);
    assert_eq!(y_for_line(&marks, 1.0), 50.0);
    assert_eq!(y_for_line(&marks, 4.0), 200.0);
    assert_eq!(y_for_line(&marks, 99.0), 300.0);
    assert_eq!(y_for_line(&[], 5.0), 0.0);
}

#[test]
fn resolves_links() {
    let dir = Path::new("docs/guide");
    assert_eq!(resolve(dir, "https://x.y/z"), Link::Web("https://x.y/z".into()));
    assert_eq!(resolve(dir, "#My Heading!"), Link::Anchor("my-heading".into()));
    assert_eq!(resolve(dir, "../img/a%20b.png#top"), Link::File(PathBuf::from("docs/img/a b.png")));
    assert_eq!(resolve(dir, "./other.md"), Link::File(PathBuf::from("docs/guide/other.md")));
    assert_eq!(resolve(dir, "//cdn.example/logo.png"), Link::Web("https://cdn.example/logo.png".into()));
    assert_eq!(resolve(dir, "mailto:a@b.c"), Link::None);
    assert_eq!(resolve(dir, ""), Link::None);
    assert!(is_markdown(Path::new("a/README.MD")) && !is_markdown(Path::new("a.txt")));
}

#[test]
fn debounces_edits_and_parses_the_first_time_at_once() {
    let mut buf = Document::from_text("# a\n", "a.md".into());
    let mut tab = MdTab::default();
    assert_eq!(tab.sync(&buf, 0.0), None);
    assert_eq!(tab.blocks.len(), 1);
    buf.apply(&mut vec![super::super::buffer::Sel::caret(3)], vec![(3, 3, "b".into())], super::super::buffer::Kind::Type, super::super::buffer::After::Carets);
    assert!(tab.sync(&buf, 1.0).is_some_and(|w| w > 0.0));
    assert!(tab.sync(&buf, 1.1).is_some());
    assert!(matches!(&tab.blocks[0].kind, Kind::Heading(_, _, s) if text(s) == "a"));
    assert_eq!(tab.sync(&buf, 1.3), None);
    assert!(matches!(&tab.blocks[0].kind, Kind::Heading(_, _, s) if text(s) == "ab"));
}

#[test]
fn renders_every_construct_without_panicking() {
    let source = "# Title\n\npara **b** *i* `c` [l](#title) ![x](https://e/x.png)\n\n- [x] a\n  1. n\n\n> q\n\n```rust\nfn a() {}\n```\n\n| a | b |\n|---|--:|\n| 1 | 2 |\n\n---\n\nnote[^1]\n\n[^1]: text\n\n<b>raw</b>\n";
    let ctx = egui::Context::default();
    let (theme, buf, mut tab) = (Theme::dark(), Document::from_text(source, "a.md".into()), MdTab::default());
    for _ in 0..3 {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            tab.ui(ui, &theme, Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0)), &buf, 0, 14.0);
        });
        out.textures_delta.clear();
    }
    assert!(tab.marks.len() >= 8 && tab.anchors.iter().any(|a| a.0 == "title"));
    assert!(tab.marks.windows(2).all(|w| w[0].1 <= w[1].1));
}

#[test]
fn parses_inline_display_and_fenced_math() {
    let Kind::Para(spans) = only("Cost $5 and $x^2$ then $$\\frac{a}{b}$$ end\n").kind else { panic!() };
    assert!(spans.contains(&Span::Math("x^2".into(), false)) && spans.contains(&Span::Math("\\frac{a}{b}".into(), true)));
    assert!(text(&spans).starts_with("Cost $5 and"));
    assert_eq!(only("```math\na^2\n```\n").kind, Kind::Code("math".into(), "a^2\n".into()));
    assert!(matches!(only("Just $ one dollar\n").kind, Kind::Para(s) if s.iter().all(|s| !matches!(s, Span::Math(..)))));
}

#[test]
fn renders_html_and_math_and_toggles_details() {
    let source = "<p align=\"center\"><img src=\"missing.png\" width=\"50%\"> <b>bold</b></p>\n\n<details>\n<summary>More</summary>\n\nHidden text\n\n</details>\n\nInline $\\frac{a}{b} + x^2$ and <kbd>Ctrl</kbd> H<sub>2</sub>O.\n\n$$\n\\sum_{i=1}^n i = \\frac{n(n+1)}{2}\n$$\n\n```math\n\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}\n```\n\n$\\unknown$\n";
    let ctx = egui::Context::default();
    let (theme, buf, mut tab) = (Theme::dark(), Document::from_text(source, "a.md".into()), MdTab::default());
    let preview = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0));
    let frame = |tab: &mut MdTab, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(preview), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            tab.ui(ui, &theme, preview, &buf, 0, 14.0);
        });
        out.textures_delta.clear();
        let (mut found, mut rects) = (vec![], vec![]);
        texts(&out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>(), &mut found, &mut rects);
        found
    };
    frame(&mut tab, vec![]);
    let found = frame(&mut tab, vec![]);
    assert!(found.iter().any(|f| f.0 == "bold") && found.iter().any(|f| f.0 == "\\unknown"), "{found:?}");
    assert!(!found.iter().any(|f| f.0.contains("Hidden")) && !found.iter().any(|f| f.0.contains("\\frac")));
    assert!(found.iter().any(|f| f.0 == "∑") && found.iter().filter(|f| f.0 == "n").count() >= 2);
    assert!(tab.marks.last().is_some_and(|m| m.1 > 200.0));
    let at = found.iter().find(|f| f.0 == "More").unwrap().1.center();
    let click = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&mut tab, vec![egui::Event::PointerMoved(at), click(true)]);
    frame(&mut tab, vec![click(false)]);
    let found = frame(&mut tab, vec![]);
    assert!(found.iter().any(|f| f.0.contains("Hidden")), "{found:?}");
}

#[test]
fn drag_selects_text_across_blocks_and_copies_it() {
    let ctx = egui::Context::default();
    let (theme, buf, mut tab) = (Theme::dark(), Document::from_text("First words

```
code
```

Last words
", "a.md".into()), MdTab::default());
    let preview = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0));
    let frame = |tab: &mut MdTab, events: Vec<egui::Event>| {
        let input = egui::RawInput { screen_rect: Some(preview), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            tab.ui(ui, &theme, preview, &buf, 0, 14.0);
        });
        out.textures_delta.clear();
        let (mut found, mut rects) = (vec![], vec![]);
        texts(&out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>(), &mut found, &mut rects);
        let copied = out.platform_output.commands.into_iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(text) => Some(text),
            _ => None,
        });
        (found, copied)
    };
    frame(&mut tab, vec![]);
    let (found, _) = frame(&mut tab, vec![]);
    let rect = |text: &str| found.iter().find(|f| f.0.starts_with(text)).unwrap().1;
    let (from, to) = (rect("First").left_center() + vec2(1.0, 0.0), rect("Last").right_center() - vec2(1.0, 0.0));
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&mut tab, vec![egui::Event::PointerMoved(from), button(from, true)]);
    frame(&mut tab, vec![egui::Event::PointerMoved(to)]);
    frame(&mut tab, vec![button(to, false)]);
    let (_, copied) = frame(&mut tab, vec![egui::Event::Copy]);
    let copied = copied.expect("the selection is copied");
    assert!(copied.starts_with("First words") && copied.contains("code") && copied.ends_with("Last words"), "{copied:?}");
}

fn preview(ctx: &egui::Context, tab: &mut MdTab, buf: &Document, rect: Rect, events: Vec<egui::Event>) -> (Vec<egui::Shape>, Option<String>, bool, bool) {
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0))), events, ..Default::default() };
    let mut reveal = false;
    let mut out = ctx.run_ui(input, |ui| {
        reveal = tab.ui(ui, &Theme::dark(), rect, buf, 0, 14.0).iter().any(|o| matches!(o, Out::Reveal(_)));
    });
    out.textures_delta.clear();
    let copied = out.platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    });
    let repaint = out.viewport_output.values().any(|v| v.repaint_delay.is_zero());
    (out.shapes.into_iter().map(|c| c.shape).collect(), copied, reveal, repaint)
}

#[test]
#[cfg(windows)]
fn pictures_on_other_computers_are_not_read() {
    let local = Path::new(r"C:\docs");
    for url in [r"\\evil\share\a.png", r"/\evil\share\a.png", r"\/evil\share\a.png", r"\\%3F\UNC\evil\share\a.png", r"\\.\pipe\a.png", "%5C%5Cevil/share/a.png", "%2F%2Fevil/share/a.png"] {
        let Link::File(path) = resolve(local, url) else { continue };
        assert!(!on_this_computer(&path, local), "{url} {path:?}");
    }
    for url in ["a.png", "../img/a.png", r"D:\img\a.png", "/img/a.png"] {
        let Link::File(path) = resolve(local, url) else { panic!("{url}") };
        assert!(on_this_computer(&path, local), "{url} {path:?}");
    }
    let share = Path::new(r"\\server\share\docs");
    assert!(matches!(resolve(share, "a.png"), Link::File(path) if on_this_computer(&path, share)));
    assert!(!on_this_computer(Path::new(r"\\evil\share\a.png"), share));
}

#[test]
fn ten_thousand_levels_neither_crash_nor_hang() {
    let n = 10_000;
    let sources = [
        format!("{}a", ">".repeat(n)),
        format!("{}a", "- ".repeat(n)),
        format!("{}a", "1. ".repeat(n)),
        format!("{}a", "> - ".repeat(n)),
        format!("{}a", "<blockquote>".repeat(n)),
        format!("{}a", "<div align=center>".repeat(n)),
        format!("{}a", "<details open>".repeat(n)),
        format!("{}a", "<ul><li>".repeat(n)),
        format!("{}a{}\n\nb", "<blockquote>".repeat(n), "</blockquote>".repeat(n)),
        (1..40).map(|i| format!("{}<blockquote>\n{}\n", "> ".repeat(i), "> ".repeat(i))).collect::<String>() + &"> ".repeat(40) + "a",
        format!("{}a{}", "*b **c ".repeat(n / 2), "** *".repeat(n / 2)),
        format!("{}a{}", "![b".repeat(n), "](c)".repeat(n)),
        format!("{}a", "<b>".repeat(n)),
        format!("${}x$", "\\hat".repeat(n)),
        format!("$x{}$", "'".repeat(n)),
    ];
    let run = move || {
        for source in sources {
            let start = std::time::Instant::now();
            let (buf, mut tab, ctx) = (Document::from_text(&source, "a.md".into()), MdTab::default(), egui::Context::default());
            let (shapes, ..) = preview(&ctx, &mut tab, &buf, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0)), vec![]);
            assert!(!shapes.is_empty());
            drop(tab);
            let took = start.elapsed();
            println!("{took:?} {}", &source[..12]);
            assert!(took < Duration::from_secs(if cfg!(debug_assertions) { 20 } else { 5 }), "{took:?} {}", &source[..12]);
        }
    };
    std::thread::Builder::new().stack_size(8 << 20).spawn(run).unwrap().join().unwrap();
}

#[test]
fn deep_levels_keep_their_text() {
    fn depth(blocks: &[Block]) -> usize {
        blocks.iter().map(|b| match &b.kind {
            Kind::Quote(inner) => 1 + depth(inner),
            Kind::List(_, items) => 1 + items.iter().map(|i| depth(&i.blocks)).max().unwrap_or(0),
            _ => 0,
        }).max().unwrap_or(0)
    }
    for open in ["> ", "- ", "<blockquote>"] {
        let blocks = parse(&format!("{}deep\n\nafter", open.repeat(100)));
        assert_eq!(depth(&blocks), MAX_DEPTH, "{open}");
        assert!(format!("{blocks:?}").contains("deep") && format!("{blocks:?}").contains("after"), "{open}");
    }
    assert_eq!(depth(&parse(&format!("{}a", "> ".repeat(10)))), 10);
    assert!(format!("{:?}", parse(&format!("{}a{} tail", "*b **c ".repeat(50), "** *".repeat(50)))).contains("tail"));
}

fn spot(shapes: &[egui::Shape], text: &str, index: usize) -> Option<Pos2> {
    shapes.iter().find_map(|shape| match shape {
        egui::Shape::Text(t) if t.galley.job.text == text => Some(t.pos + t.galley.pos_from_cursor(CCursor::new(index)).center().to_vec2()),
        egui::Shape::Vec(inner) => spot(inner, text, index),
        _ => None,
    })
}

fn press(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
}

#[test]
fn multi_presses_select_words_and_lines_and_drags_extend_them_across_blocks() {
    let ctx = egui::Context::default();
    let (buf, mut tab) = (Document::from_text("alpha beta gamma\n\n```\nlet value = 1\nnext line\n```\n\ndelta epsilon\n", "a.md".into()), MdTab::default());
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 700.0));
    preview(&ctx, &mut tab, &buf, rect, vec![]);
    let shapes = preview(&ctx, &mut tab, &buf, rect, vec![]).0;
    let at = |text: &str, index: usize| spot(&shapes, text, index).unwrap();
    let code = "let value = 1\nnext line\n";
    let mut presses = |from: Pos2, count: usize, to: Option<Pos2>| {
        let mut reveal = preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::PointerMoved(from)]).2;
        for i in 0..count {
            reveal |= preview(&ctx, &mut tab, &buf, rect, vec![press(from, true)]).2;
            if i + 1 < count {
                reveal |= preview(&ctx, &mut tab, &buf, rect, vec![press(from, false)]).2;
            }
        }
        if let Some(to) = to {
            for step in [0.5, 1.0] {
                reveal |= preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::PointerMoved(from + (to - from) * step)]).2;
            }
        }
        reveal |= preview(&ctx, &mut tab, &buf, rect, vec![press(to.unwrap_or(from), false)]).2;
        for _ in 0..30 {
            preview(&ctx, &mut tab, &buf, rect, vec![]);
        }
        assert!(!reveal, "a plain multi-press does not jump to the source");
        preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::Copy]).1.unwrap_or_default()
    };
    assert_eq!(presses(at("alpha beta gamma", 8), 2, None), "beta");
    assert_eq!(presses(at("alpha beta gamma", 8), 2, Some(at("delta epsilon", 2))), "beta gamma\nlet value = 1\nnext line\ndelta");
    assert_eq!(presses(at("alpha beta gamma", 13), 2, Some(at("alpha beta gamma", 1))), "alpha beta gamma");
    assert_eq!(presses(at(code, 6), 2, None), "value");
    assert_eq!(presses(at(code, 6), 3, None), "let value = 1");
    assert_eq!(presses(at(code, 16), 3, Some(at(code, 2))), "let value = 1\nnext line");
    let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
    let from = at("delta epsilon", 2);
    let mut reveal = false;
    for pressed in [true, false, true, false] {
        let event = egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed, modifiers: ctrl };
        reveal |= preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::ModifiersChanged(ctrl), event]).2;
    }
    assert!(reveal, "ctrl+double-click jumps to the source");
}

#[test]
fn the_wheel_and_the_edges_scroll_a_selection_drag_and_extend_it() {
    let source: String = (0..120).map(|n| format!("line {n}\n\n")).collect();
    let buf = Document::from_text(&source, "a.md".into());
    let last = |copied: Option<String>| -> usize {
        let copied = copied.expect("the selection is copied");
        assert!(copied.starts_with("line 0"), "{copied:?}");
        copied.lines().last().and_then(|l| l.strip_prefix("line ")).and_then(|n| n.parse().ok()).unwrap()
    };
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 400.0));
    let start = |ctx: &egui::Context, tab: &mut MdTab| {
        preview(ctx, tab, &buf, rect, vec![]);
        let from = spot(&preview(ctx, tab, &buf, rect, vec![]).0, "line 0", 0).unwrap() + vec2(1.0, 0.0);
        preview(ctx, tab, &buf, rect, vec![egui::Event::PointerMoved(from), press(from, true)]);
        from
    };

    let (ctx, mut tab) = (egui::Context::default(), MdTab::default());
    let from = start(&ctx, &mut tab);
    let to = from + vec2(300.0, 60.0);
    preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::PointerMoved(to)]);
    let wheel = egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -150.0), phase: egui::TouchPhase::Move, modifiers: Default::default() };
    for _ in 0..8 {
        preview(&ctx, &mut tab, &buf, rect, vec![wheel.clone()]);
    }
    for _ in 0..30 {
        preview(&ctx, &mut tab, &buf, rect, vec![]);
    }
    preview(&ctx, &mut tab, &buf, rect, vec![press(to, false)]);
    let wheeled = last(preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::Copy]).1);
    assert!(wheeled > 30, "{wheeled}");

    let (ctx, mut tab) = (egui::Context::default(), MdTab::default());
    let from = start(&ctx, &mut tab);
    let below = pos2(from.x + 300.0, rect.bottom() + 30.0);
    preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::PointerMoved(below)]);
    let mut shown = vec![];
    for _ in 0..60 {
        let (shapes, _, _, repaint) = preview(&ctx, &mut tab, &buf, rect, vec![]);
        assert!(repaint, "a drag held still below the preview keeps repainting");
        shown.push(spot(&shapes, "line 0", 0).unwrap().y);
    }
    assert!(shown.windows(2).all(|w| w[1] <= w[0]) && shown[59] < from.y - 150.0, "{shown:?}");
    preview(&ctx, &mut tab, &buf, rect, vec![press(below, false)]);
    let edged = last(preview(&ctx, &mut tab, &buf, rect, vec![egui::Event::Copy]).1);
    assert!(edged > 20, "{edged}");
}

#[test]
fn sizes_images_from_attributes() {
    let natural = vec2(400.0, 200.0);
    assert_eq!(dims(natural, [None, None], 800.0), natural);
    assert_eq!(dims(natural, [Some(Len::Px(100.0)), None], 800.0), vec2(100.0, 50.0));
    assert_eq!(dims(natural, [None, Some(Len::Px(50.0))], 800.0), vec2(100.0, 50.0));
    assert_eq!(dims(natural, [Some(Len::Pct(50.0)), None], 600.0), vec2(300.0, 150.0));
    assert_eq!(dims(natural, [None, None], 200.0), vec2(200.0, 100.0));
}

#[test]
fn sizes_table_columns_to_content_up_to_a_fair_share() {
    assert_eq!(columns(&[40.0, 100.0], 500.0), [40.0, 100.0]);
    assert_eq!(columns(&[40.0, 900.0, 600.0], 500.0), [40.0, 230.0, 230.0]);
    assert_eq!(columns(&[300.0, 300.0], 200.0), [100.0, 100.0]);
    assert!(columns(&[], 100.0).is_empty());
}

fn texts(shapes: &[egui::Shape], out: &mut Vec<(String, Rect, usize)>, rects: &mut Vec<Rect>) {
    for shape in shapes {
        match shape {
            egui::Shape::Text(t) => out.push((t.galley.job.text.clone(), t.galley.rect.translate(t.pos.to_vec2()), t.galley.rows.len())),
            egui::Shape::Rect(r) => rects.push(r.rect),
            egui::Shape::Vec(inner) => texts(inner, out, rects),
            _ => {}
        }
    }
}

#[test]
fn lays_tables_out_inside_the_preview_at_any_width() {
    let long = "a long description that keeps going well past any narrow preview width so it has to wrap";
    let source = format!("| id | description | n |\n|:--|:--|--:|\n| 1 | {long} | **7** |\n| 2 | `short` | 8 |\n");
    for width in [320.0, 1000.0] {
        let ctx = egui::Context::default();
        let (theme, buf, mut tab) = (Theme::dark(), Document::from_text(&source, "a.md".into()), MdTab::default());
        let preview = Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 600.0));
        let (mut found, mut rects) = (vec![], vec![]);
        for _ in 0..2 {
            let input = egui::RawInput { screen_rect: Some(preview), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                tab.ui(ui, &theme, preview, &buf, 0, 14.0);
            });
            out.textures_delta.clear();
            (found, rects) = (vec![], vec![]);
            texts(&out.shapes.into_iter().map(|c| c.shape).collect::<Vec<_>>(), &mut found, &mut rects);
        }
        for rect in found.iter().map(|f| f.1).chain(rects) {
            assert!(rect.left() >= preview.left() - 0.5 && rect.right() <= preview.right() + 0.5, "{width}: {rect:?}");
        }
        let at = |text: &str| found.iter().find(|f| f.0 == text).unwrap_or_else(|| panic!("{text} in {found:?}"));
        let (id, desc, n) = (at("id").1.left(), at("description").1.left(), at("n").1.right());
        assert!(desc - id < n - desc, "{width}: {id} {desc} {n}");
        assert_eq!(at(long).2 > 1, width < 900.0);
        assert!(at("7").1.right() > at("n").1.right() - 1.0);
    }
}

#[test]
fn ctrl_shift_v_opens_the_preview_in_markdown_and_pastes_elsewhere() {
    let dir = std::env::temp_dir().join(format!("halo-md-keys-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (md, rs) = (dir.join("a.md"), dir.join("b.rs"));
    std::fs::write(&md, "# A\n").unwrap();
    std::fs::write(&rs, "fn a() {}\n").unwrap();
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    let theme = Theme::dark();
    let (git, settings) = (crate::git::Git::new(), crate::settings::Settings::default());
    let ctrl_shift = egui::Modifiers { ctrl: true, shift: true, command: true, ..Default::default() };
    let release = egui::Event::Key { key: egui::Key::V, physical_key: Some(egui::Key::V), pressed: false, repeat: false, modifiers: ctrl_shift };
    let run = |editors: &mut Editors, events: Vec<egui::Event>| {
        let mut keys = serde_json::Map::new();
        editors.when_keys(&mut keys);
        crate::command::set_context(keys);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))), focused: true, events, ..Default::default() };
        let mut cmds = vec![];
        let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &theme, &settings, &git, &mut cmds));
        out.textures_delta.clear();
    };
    for (path, before) in [(&md, "# A\n"), (&rs, "fn a() {}\n")] {
        editors.open(path);
        editors.finish_loads();
        run(&mut editors, vec![]);
        run(&mut editors, vec![]);
        run(&mut editors, vec![egui::Event::ModifiersChanged(ctrl_shift), egui::Event::Paste("pasted".into())]);
        run(&mut editors, vec![release.clone(), egui::Event::ModifiersChanged(Default::default())]);
        let doc = editors.find_doc(path).unwrap();
        let text = editors.docs[&doc].buf.rope.to_string();
        let markdown = path == &md;
        assert_eq!(editors.groups.iter().flat_map(|g| &g.tabs).any(|t| t.doc == doc && t.md.is_some()), markdown, "{path:?}");
        assert_eq!(text == before, markdown, "{path:?} {text:?}");
    }
    crate::command::set_context(Default::default());
    drop(editors);
    let _ = std::fs::remove_dir_all(dir);
}

fn frame(ctx: &egui::Context, editors: &mut Editors) {
    let (theme, git, settings) = (Theme::dark(), crate::git::Git::new(), crate::settings::Settings::default());
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))), focused: true, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &theme, &settings, &git, &mut vec![]));
    out.textures_delta.clear();
}

#[test]
fn text_opens_once_as_a_read_only_preview() {
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    editors.open_text("other.txt", "kept", None);
    assert!(editors.groups[0].tabs[0].preview);
    editors.open_markdown_text("Release Notes", "# Release Notes\n\n## [0.2.8]\n\n- new\n");
    editors.open_markdown_text("Release Notes", "# Release Notes\n");
    let tabs: Vec<_> = editors.groups.iter().flat_map(|g| &g.tabs).filter(|t| t.md.is_some()).collect();
    assert!(tabs.len() == 1 && !tabs[0].preview && editors.groups[0].tabs.len() == 2, "the release notes keep the open preview tab");
    let doc = &editors.docs[&tabs[0].doc];
    assert!(doc.buf.read_only && doc.buf.rope.to_string().contains("- new"));
    frame(&ctx, &mut editors);
}

#[test]
fn opens_previews_in_place_and_to_the_side_and_scrolls_the_source() {
    use crate::command::Command;
    let dir = std::env::temp_dir().join(format!("halo-md-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.md"), dir.join("b.md"));
    std::fs::write(&a, "# A

[b](b.md)

text

more
").unwrap();
    std::fs::write(&b, "# B
").unwrap();
    let (ctx, settings) = (egui::Context::default(), crate::settings::Settings::default());
    let mut editors = Editors::new();
    editors.open(&a);
    editors.finish_loads();
    editors.exec(&Command::MarkdownPreview, &settings, &ctx);
    editors.exec(&Command::MarkdownPreview, &settings, &ctx);
    assert_eq!((editors.groups.len(), editors.groups[0].tabs.len()), (1, 2));
    assert!(editors.groups[0].tabs[0].md.is_none() && editors.groups[0].tabs[1].md.is_some());
    assert_eq!(editors.open_tabs()[0].iter().map(|t| t.markdown_preview).collect::<Vec<_>>(), [false, true]);
    editors.groups[0].active = 0;
    editors.exec(&Command::MarkdownPreviewSide, &settings, &ctx);
    assert_eq!(editors.groups.len(), 2);
    assert!(editors.groups[1].tabs[0].md.is_some());
    assert_eq!(editors.pinned_paths(), vec![]);
    frame(&ctx, &mut editors);
    editors.exec(&Command::Paste, &settings, &ctx);
    editors.previews.push((1, editors.groups[1].tabs[0].doc, Out::Reveal(4)));
    editors.after_previews();
    assert_eq!(editors.groups[0].tabs[0].sels[0].head, 16);
    editors.previews.push((1, editors.groups[1].tabs[0].doc, Out::Preview(b.clone())));
    editors.after_previews();
    editors.finish_loads();
    frame(&ctx, &mut editors);
    assert_eq!(editors.groups[1].tabs.len(), 2);
    assert!(editors.groups[1].tabs[1].md.is_some() && editors.docs.len() == 2);
    std::fs::remove_dir_all(dir).unwrap();
}
