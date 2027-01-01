use super::*;

#[test]
fn maps_hint_columns_and_shifts_server_data() {
    let hints = [(2, 3), (5, 2)];
    assert_eq!([0, 2, 3, 5, 6].map(|col| display(&hints, col)), [0, 2, 6, 8, 11]);
    assert_eq!([0, 2, 3, 4, 5, 6, 8, 9, 11].map(|shown| undisplay(&hints, shown)), [0, 2, 2, 2, 2, 3, 5, 5, 6]);
    assert!((0..9).all(|col| undisplay(&hints, display(&hints, col)) == col));

    let symbol = |line, end_line| Symbol { name: "s".into(), kind: 12, line, col: 0, end_line, depth: 0, container: String::new(), path: None };
    let hint = |line| Hint { line, col: 1, pos: 0, label: ": u8".into() };
    let mut lang = Lang { lines: 10, symbols: vec![symbol(1, 2), symbol(6, 8)], hints: vec![hint(1), hint(4), hint(6)], ..Default::default() };
    lang.tokens.extend([(1, vec![(0, 2, 1)]), (4, vec![(0, 2, 1)]), (7, vec![(0, 2, 2)])]);
    assert_eq!(lang.edited(4, 12), 2);
    assert_eq!(lang.symbols.iter().map(|s| (s.line, s.end_line)).collect::<Vec<_>>(), vec![(1, 2), (8, 10)]);
    assert_eq!(lang.hints.iter().map(|h| h.line).collect::<Vec<_>>(), vec![1, 8]);
    let mut lines: Vec<usize> = lang.tokens.keys().copied().collect();
    lines.sort();
    assert_eq!(lines, vec![1, 9]);
    assert_eq!(lang.edited(0, 9), -3);
    assert_eq!(lang.symbols.iter().map(|s| s.line).collect::<Vec<_>>(), vec![0, 5]);

    let buf = Document::from_text("a😀b\nsecond", "t".into());
    assert_eq!((to_lsp(&buf, 2), from_lsp(&buf, (0, 3)), from_lsp(&buf, (1, 99)), from_lsp(&buf, (9, 0))), ((0, 3), 2, 10, 10));
}

#[test]
fn builds_hover_markdown_without_stray_rules_and_with_links() {
    let parts = [(3, "unused".to_owned()), (0, "---\n```rust\nfn a()\n```\n\n---\n\n---\n\nSee **bold** at https://b.io or [docs](https://a.io)\n\n---".to_owned()), (1, "plain **text**".to_owned())];
    let blocks = hover_markdown(&parts);
    assert!(matches!(&blocks[0].kind, MdKind::Code(lang, text) if lang == "rust" && text == "fn a()\n"));
    assert_eq!((blocks.len(), &blocks[1].kind, &blocks[3].kind), (5, &MdKind::Rule, &MdKind::Rule));
    let MdKind::Para(spans) = &blocks[2].kind else { panic!("{:?}", blocks[2]) };
    let urls: Vec<_> = spans.iter().filter_map(|s| match s { Span::Text(t, style) => style.link.as_deref().map(|url| (t.as_str(), url)), _ => None }).collect();
    assert_eq!(urls, vec![("https://b.io", "https://b.io"), ("docs", "https://a.io")]);
    assert!(spans.iter().any(|s| matches!(s, Span::Text(t, style) if t == "bold" && style.bold)));
    assert_eq!(blocks[4].kind, MdKind::Para(vec![Span::Text("plain **text**".into(), Style::default())]));
    assert!(hover_markdown(&[(0, "---\n\n---".into())]).is_empty());
}

#[test]
fn hover_paints_markdown_without_raw_markup() {
    let (ctx, settings) = (egui::Context::default(), Settings::default());
    let mut editors = editor_with_lines(&ctx, &settings);
    let (g, id) = (editors.active, editors.groups[editors.active].tabs[editors.groups[editors.active].active].doc);
    let blocks = vec![(2, "bad thing".into()), (0, "```rust\nfn a()\n```\n---\n# Title\nSome **bold** `code`\n\n- item".into())];
    editors.intel.hover = Some(Hover { group: g, doc: id, word: (0, 3), since: 0.0, asked: true, pinned: false, blocks, info: MdTab::default(), drawn: 0, image: None });
    let mut texts = vec![];
    for _ in 0..3 {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| editors.hover_ui(ui.ctx(), &Theme::dark(), &FontId::monospace(13.0), g, id, Some(pos2(100.0, 100.0)), 16.0, None));
        out.textures_delta.clear();
        texts = out.shapes.iter().filter_map(|s| match &s.shape { Shape::Text(t) => Some(t.galley.job.text.clone()), _ => None }).collect::<Vec<_>>();
    }
    let all = texts.concat();
    assert!(["bad thing", "fn a()", "Title", "bold", "code", "item"].iter().all(|want| all.contains(want)), "{texts:?}");
    assert!(!all.contains("**") && !all.contains('`') && !all.contains("---") && !all.contains('#'), "{texts:?}");
    assert!(editors.intel.hover_rect.is_some_and(|r| r.width() <= 600.0 && r.height() > 40.0));
}

#[test]
fn finds_the_problem_under_a_position() {
    let problem = |start, end, severity| lsp::Diagnostic { start, end, severity, message: String::new(), source: String::new(), raw: Value::Null };
    let problems = [problem((0, 0), (0, 0), 1), problem((1, 4), (2, 2), 2), problem((3, 0), (3, 9), 4)];
    assert!([(0, 0), (1, 4), (1, 30), (2, 1)].into_iter().all(|at| problem_at(&problems, at)));
    assert!(![(0, 1), (1, 3), (2, 2), (3, 2)].into_iter().any(|at| problem_at(&problems, at)));
}

#[test]
fn a_guest_save_formats_like_the_hosts_save_and_reports_when_it_is_done() {
    let dir = std::env::temp_dir().join(format!("halo-share-format-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.py");
    std::fs::write(&path, "x=1\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { servers: [("py".to_owned(), "fake".to_owned())].into(), format_on_save: true, ..Settings::default() };
    let mut editors = Editors::new();
    editors.lsp.configure(&settings, None);
    let (out, back) = editors.lsp.fake(&path, json!({"documentFormattingProvider": true}));
    editors.open(&path);
    editors.finish_loads();
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    editors.share_load(4, &path, 100).unwrap().unwrap();
    assert_eq!(editors.share_save_host(4, &ctx), None);
    assert!(editors.take_share_saved().is_empty());
    let asked = out.try_iter().filter_map(|frame| serde_json::from_str::<Value>(frame.split("\r\n\r\n").nth(1)?).ok()).find(|m| m["method"] == "textDocument/formatting").unwrap();
    back.send(json!({"id": asked["id"], "result": [{"range": lsp::range_json((0, 0), (0, 3)), "newText": "x = 1"}]})).unwrap();
    run(&ctx, &mut editors, &settings, vec![], 1.1);
    assert_eq!(std::fs::read_to_string(&path).unwrap().trim_end(), "x = 1");
    assert_eq!(editors.take_share_saved(), [(4, Ok(()))]);
    assert_eq!(editors.take_saved_files(), [(path, false)]);
    assert!(!out.try_iter().any(|frame| frame.contains("didSave")));
    std::fs::remove_dir_all(dir).unwrap();
}

fn run(ctx: &egui::Context, editors: &mut Editors, settings: &Settings, events: Vec<Event>, t: f64) {
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), events, focused: true, time: Some(t), ..Default::default() };
    ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), settings, &crate::git::Git::new(), &mut vec![])).textures_delta.clear();
}

fn editor_with_lines(ctx: &egui::Context, settings: &Settings) -> Editors {
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, settings, ctx);
    run(ctx, &mut editors, settings, vec![], 1.0);
    run(ctx, &mut editors, settings, vec![], 1.0);
    let body: String = (0..60).map(|i| format!("int unused_variable_{i} = 1;\n")).collect();
    run(ctx, &mut editors, settings, vec![Event::Paste(body)], 1.0);
    editors
}

#[test]
fn hovering_an_image_path_shows_the_decoded_picture() {
    let dir = std::env::temp_dir().join(format!("halo-hover-image-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    image::RgbaImage::from_pixel(7, 4, image::Rgba([0, 90, 200, 255])).save(dir.join("pic.png")).unwrap();
    let (ctx, settings) = (egui::Context::default(), Settings::default());
    let mut editors = Editors::new();
    editors.root = Some(dir.clone());
    editors.exec(&Command::NewFile, &settings, &ctx);
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    run(&ctx, &mut editors, &settings, vec![Event::Paste("![a](pic.png) pic.png pic.png pic.png pic.png pic.png\n".repeat(40))], 1.0);
    let mut t = 2.0;
    let mut size = None;
    for x in (100..400).step_by(7) {
        run(&ctx, &mut editors, &settings, vec![Event::PointerMoved(pos2(x as f32, 120.0))], t);
        for _ in 0..200 {
            t += 0.05;
            run(&ctx, &mut editors, &settings, vec![], t);
            let image = editors.intel.hover.as_ref().and_then(|h| h.image.clone());
            if let Some(found) = image.as_ref().and_then(|image| editors.intel.previews.size(image)) {
                size = Some(found);
                break;
            }
            if editors.intel.hover.as_ref().is_none_or(|h| h.asked) && image.is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if size.is_some() {
            break;
        }
    }
    assert_eq!(size, Some([7, 4]));
    assert!(editors.intel.hover_rect.is_some_and(|r| r.width() >= 7.0));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hover_stays_up_while_diagnostic_and_server_parts_arrive() {
    let (ctx, settings) = (egui::Context::default(), Settings::default());
    let mut editors = editor_with_lines(&ctx, &settings);
    let mut t = 2.0;
    for y in [70.0, 330.0, 345.0] {
        let pointer = pos2(150.0, y);
        editors.intel.hover = None;
        let mut since = None;
        for frame in 0..80 {
            t += 0.05;
            run(&ctx, &mut editors, &settings, if frame == 0 { vec![Event::PointerMoved(pointer)] } else { vec![] }, t);
            let Some(hover) = editors.intel.hover.as_mut() else { panic!("the hover closed at frame {frame} for y {y}") };
            if hover.asked && hover.blocks.is_empty() {
                hover.blocks = vec![(3, "unused variable 'x'  clang(-Wunused-variable)".into())];
            }
            if frame == 40 {
                hover.blocks.push((0, "```c\nint unused_variable_1 = 1\n```\n---\nType: `int`\n\nmore\n\nlines".into()));
            }
            if hover.asked {
                assert_eq!(*since.get_or_insert(hover.since), hover.since, "the hover was rebuilt and asked again");
            }
        }
        let rect = editors.intel.hover_rect.unwrap();
        assert!(rect.height() > 60.0 && !rect.contains(pointer), "{rect:?} {pointer:?}");
    }
    run(&ctx, &mut editors, &settings, vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: vec2(0.0, -1.0), phase: egui::TouchPhase::Move, modifiers: Default::default() }], t + 0.05);
    assert!(editors.intel.hover.as_ref().is_none_or(|h| !h.asked));
}

#[test]
fn keeps_only_fresh_symbol_highlights() {
    let (ctx, settings) = (egui::Context::default(), Settings::default());
    let mut editors = editor_with_lines(&ctx, &settings);
    let group = &mut editors.groups[editors.active];
    let tab = &mut group.tabs[group.active];
    tab.sels = vec![Sel::caret(4)];
    let id = tab.doc;
    let d = editors.docs.get_mut(&id).unwrap();
    assert!(on_word(&d.buf, 4) && on_word(&d.buf, 3) && !on_word(&d.buf, 22));
    let version = d.buf.version;
    d.lang.marked = Some((version, 4));
    let reply = json!([{"range": lsp::range_json((0, 4), (0, 21)), "kind": 3}, {"range": lsp::range_json((2, 4), (2, 21))}]);
    editors.reply(Want::Marks { doc: id, version, head: 5 }, Some(reply.clone()), 0.0);
    editors.reply(Want::Marks { doc: id, version: version + 1, head: 4 }, Some(reply.clone()), 0.0);
    assert!(editors.docs[&id].lang.marks.is_empty());
    editors.reply(Want::Marks { doc: id, version, head: 4 }, Some(reply), 0.0);
    let line2 = editors.docs[&id].buf.line_start(2);
    assert_eq!(editors.docs[&id].lang.marks, vec![(4, 21), (line2 + 4, line2 + 21)]);
    run(&ctx, &mut editors, &settings, vec![], 3.0);
    assert_eq!(editors.docs[&id].lang.marks.len(), 2);
}

#[test]
fn grows_selections_from_the_server_chain_while_they_stand_still() {
    let (ctx, settings) = (egui::Context::default(), Settings::default());
    let mut editors = editor_with_lines(&ctx, &settings);
    let group = editors.active;
    let at = editors.groups[group].active;
    let tab = &mut editors.groups[group].tabs[at];
    tab.sels = vec![Sel::caret(6)];
    let (id, caret) = (tab.doc, tab.sels.clone());
    let version = editors.docs[&id].buf.version;
    let chain = json!([{"range": lsp::range_json((0, 6), (0, 6)), "parent": {"range": lsp::range_json((0, 4), (0, 21)), "parent": {"range": lsp::range_json((0, 0), (0, 26))}}}]);
    let spans = |e: &Editors| e.active_tab().map(|(g, t)| e.groups[g].tabs[t].sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>()).unwrap();
    editors.reply(Want::Grow { group, doc: id, version, sels: caret.clone() }, Some(chain.clone()), 0.0);
    assert_eq!(spans(&editors), vec![(4, 21)]);
    editors.reply(Want::Grow { group, doc: id, version, sels: caret }, Some(chain), 0.0);
    assert_eq!(spans(&editors), vec![(4, 21)]);
    let word = vec![Sel::new(4, 21)];
    editors.reply(Want::Grow { group, doc: id, version, sels: word }, None, 0.0);
    assert!(spans(&editors)[0].1 - spans(&editors)[0].0 > 17);
    editors.exec(&Command::ShrinkSelection, &settings, &ctx);
    editors.exec(&Command::ShrinkSelection, &settings, &ctx);
    assert_eq!(spans(&editors), vec![(6, 6)]);
}

#[test]
fn edits_reach_the_language_server_in_the_frame_they_are_typed() {
    let (ctx, settings) = (egui::Context::default(), Settings { lsp: false, ..Settings::default() });
    let path = std::env::temp_dir().join(format!("halo-sync-test-{}.cpp", std::process::id()));
    std::fs::write(&path, "int x;\n").unwrap();
    let mut editors = Editors::new();
    editors.open(&path);
    editors.finish_loads();
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    let start = editors.docs.values().next().unwrap().buf.version;
    run(&ctx, &mut editors, &settings, vec![Event::Text("y".into())], 1.1);
    let doc = editors.docs.values().next().unwrap();
    assert!(doc.buf.version != start && doc.lang.synced == doc.buf.version);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn servers_that_take_ranges_get_only_the_edited_lines() {
    let path = std::env::temp_dir().join("halo-lines-test.rs");
    let mut buf = Document::from_text("one\n\u{1f600} two\nthree\n", String::new());
    buf.path = Some(path.clone());
    let (mut lsp, mut lang, mut sels) = (Lsp::default(), Lang::default(), vec![]);
    let ctx = egui::Context::default();
    let (sent, _reply) = lsp.fake(&path, json!({"textDocumentSync": {"openClose": true, "change": 2}}));
    (lang.synced, lang.attached) = (buf.version, true);
    let mut edit = |lang: &mut Lang, edits: Vec<(usize, usize, &str)>| {
        buf.apply(&mut sels, edits.into_iter().map(|e| (e.0, e.1, e.2.to_owned())).collect(), Kind::Other, After::Carets);
        sync(&mut lsp, &buf, lang, &ctx);
        let message: Value = serde_json::from_str(sent.try_recv().unwrap().split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(message["method"], "textDocument/didChange");
        (message["params"]["contentChanges"].clone(), buf.rope.to_string())
    };
    let part = |line: usize, end: usize, text: &str| json!({"range": lsp::range_json((line, 0), (line, end)), "text": text});
    assert_eq!(edit(&mut lang, vec![(5, 5, "x")]).0, json!([part(1, 6, "\u{1f600}x two")]));
    assert_eq!(edit(&mut lang, vec![(0, 1, ""), (11, 13, "TH")]).0, json!([part(0, 3, "ne"), part(2, 5, "THree")]));
    let (whole, text) = edit(&mut lang, vec![(0, 0, "a\nb")]);
    assert_eq!(whole, json!([{"text": text}]));
    let (whole, text) = edit(&mut lang, vec![(0, 0, "\r")]);
    assert_eq!(whole, json!([{"text": text}]));
    let (whole, text) = edit(&mut lang, vec![(0, 0, "c")]);
    assert_eq!(whole, json!([{"text": text}]), "line numbers differ between the server and Halo here");
}

#[test]
fn typed_text_reaches_the_server_at_once_and_published_diagnostics_show_without_input() {
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
    use std::time::{Duration, Instant};
    let ctx = egui::Context::default();
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = asked.clone();
    ctx.set_request_repaint_callback(move |info| {
        if info.delay.is_zero() {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });
    let mut settings = Settings { cursor_blinking: "solid".into(), ..Settings::default() };
    settings.servers.insert("fakelang".into(), "fake-ls".into());
    let path = std::env::temp_dir().join(format!("halo-diag-test-{}.fakelang", std::process::id()));
    std::fs::write(&path, "int x;\n").unwrap();
    let mut editors = Editors::new();
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    let (seen, go) = editors.lsp.fake_server("fake-ls", false, &ctx);
    editors.open(&path);
    editors.finish_loads();
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    let next = |method: &str| loop {
        let (at, message) = seen.recv_timeout(Duration::from_secs(5)).expect(method);
        if message["method"] == method {
            break at;
        }
    };
    next("textDocument/didOpen");
    let typed = Instant::now();
    run(&ctx, &mut editors, &settings, vec![Event::Text("bad ".into())], 1.1);
    assert!(next("textDocument/didChange").duration_since(typed) < Duration::from_millis(150));
    let mut t = 1.2;
    while t < 60.0 && (t == 1.2 || ctx.has_requested_repaint()) {
        run(&ctx, &mut editors, &settings, vec![], t);
        t += 1.0;
    }
    assert!(!ctx.has_requested_repaint() && editors.lsp.diagnostics(&path).is_empty());
    let before = asked.load(Ordering::SeqCst);
    go.send(()).unwrap();
    let waited = Instant::now();
    while asked.load(Ordering::SeqCst) == before {
        assert!(waited.elapsed() < Duration::from_secs(5), "the published diagnostics did not ask for a repaint");
        std::thread::sleep(Duration::from_millis(5));
    }
    run(&ctx, &mut editors, &settings, vec![], t);
    assert_eq!(editors.lsp.diagnostics(&path).len(), 1);
    drop(editors);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn inlay_hints_are_asked_for_up_to_the_end_of_the_file_and_not_past_it() {
    let path = std::env::temp_dir().join(format!("halo-hint-range-test-{}.py", std::process::id()));
    std::fs::write(&path, "a = 1\nb = 2\nlast").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { servers: [("py".to_owned(), "fake".to_owned())].into(), ..Settings::default() };
    let mut editors = Editors::new();
    editors.lsp.configure(&settings, None);
    let (out, _back) = editors.lsp.fake(&path, json!({"inlayHintProvider": true}));
    editors.open(&path);
    editors.finish_loads();
    for time in [1.0, 2.0, 3.0] {
        run(&ctx, &mut editors, &settings, vec![], time);
    }
    let sent: Vec<Value> = out.try_iter().filter_map(|frame| serde_json::from_str(frame.split("\r\n\r\n").nth(1)?).ok()).collect();
    let asked = sent.iter().find(|m| m["method"] == "textDocument/inlayHint").unwrap_or_else(|| panic!("{sent:?}"));
    assert_eq!(asked["params"]["range"], lsp::range_json((0, 0), (2, 4)));
    drop(editors);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn an_edit_cancels_what_was_asked_for_the_older_text_and_only_the_server_fills_the_list() {
    let path = std::env::temp_dir().join(format!("halo-cancel-test-{}.py", std::process::id()));
    std::fs::write(&path, "alpha_value = 1\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { servers: [("py".to_owned(), "fake".to_owned())].into(), ..Settings::default() };
    let mut editors = Editors::new();
    editors.lsp.configure(&settings, None);
    let (out, back) = editors.lsp.fake(&path, json!({"documentSymbolProvider": true, "completionProvider": {}}));
    editors.open(&path);
    editors.finish_loads();
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    run(&ctx, &mut editors, &settings, vec![], 2.0);
    let sent = || -> Vec<Value> { out.try_iter().filter_map(|frame| serde_json::from_str(frame.split("\r\n\r\n").nth(1)?).ok()).collect() };
    let id_of = |messages: &[Value], method: &str| messages.iter().find(|m| m["method"] == method).unwrap_or_else(|| panic!("{method} in {messages:?}"))["id"].clone();
    let symbols = id_of(&sent(), "textDocument/documentSymbol");
    run(&ctx, &mut editors, &settings, vec![Event::Text("a".into())], 2.1);
    run(&ctx, &mut editors, &settings, vec![], 2.15);
    let after = sent();
    let cancelled: Vec<&Value> = after.iter().filter(|m| m["method"] == "$/cancelRequest").map(|m| &m["params"]["id"]).collect();
    assert_eq!(cancelled, [&symbols], "{after:?}");
    let completion = id_of(&after, "textDocument/completion");
    run(&ctx, &mut editors, &settings, vec![], 2.3);
    assert!(editors.intel.suggest.is_none(), "words of the file are not offered while the server is still answering");
    let labels = |editors: &Editors| editors.intel.suggest.as_ref().map(|s| s.shown.iter().map(|i| s.items[*i].label.clone()).collect::<Vec<_>>());
    back.send(json!({"id": completion, "result": [{"label": "abs"}]})).unwrap();
    run(&ctx, &mut editors, &settings, vec![], 2.4);
    run(&ctx, &mut editors, &settings, vec![], 2.45);
    assert_eq!(labels(&editors), Some(vec!["abs".to_owned()]));
    run(&ctx, &mut editors, &settings, vec![], 3.0);
    assert_eq!(id_of(&sent(), "textDocument/documentSymbol").as_u64().map(|id| id > symbols.as_u64().unwrap()), Some(true));
    drop(editors);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn the_word_being_typed_is_no_suggestion_for_itself() {
    let ctx = egui::Context::default();
    let typed = |word: &str, server: bool| {
        let path = std::env::temp_dir().join(format!("halo-typed-test-{}-{word}-{server}.cu", std::process::id()));
        std::fs::write(&path, "\nlong total = 1;\n").unwrap();
        let settings = Settings { lsp: server, servers: [("cu".to_owned(), "fake".to_owned())].into(), ..Settings::default() };
        let mut editors = Editors::new();
        editors.lsp.configure(&settings, None);
        let fake = server.then(|| editors.lsp.fake(&path, json!({"completionProvider": {}})));
        editors.open(&path);
        editors.finish_loads();
        run(&ctx, &mut editors, &settings, vec![], 1.0);
        run(&ctx, &mut editors, &settings, vec![], 2.0);
        let mut shown = vec![];
        for (i, c) in word.chars().enumerate() {
            let t = 2.1 + i as f64 / 10.0;
            run(&ctx, &mut editors, &settings, vec![Event::Text(c.into())], t);
            run(&ctx, &mut editors, &settings, vec![], t + 0.05);
            for (asked, back) in fake.iter().flat_map(|(out, back)| out.try_iter().map(move |frame| (frame, back))).filter_map(|(frame, back)| Some((serde_json::from_str::<Value>(frame.split("\r\n\r\n").nth(1)?).ok()?, back))).filter(|m| m.0["method"] == "textDocument/completion") {
                back.send(json!({"id": asked["id"], "result": []})).unwrap();
            }
            run(&ctx, &mut editors, &settings, vec![], t + 0.06);
            run(&ctx, &mut editors, &settings, vec![], t + 0.07);
            shown.push(editors.intel.suggest.as_ref().map_or(vec![], |s| s.shown.iter().map(|i| s.items[*i].label.clone()).collect::<Vec<_>>()));
        }
        assert_eq!(editors.docs.values().next().unwrap().buf.text_of(0, word.len()), word);
        drop(editors);
        std::fs::remove_file(path).unwrap();
        shown
    };
    for server in [false, true] {
        assert_eq!(typed("flo", server)[2], ["float"]);
        assert_eq!(typed("int", server)[2][0], "int");
        assert_eq!(typed("total", server)[2..], [["total"], ["total"], ["total"]]);
        assert!(typed("qzxvwk", server)[1..].iter().all(Vec::is_empty), "{:?}", typed("qzxvwk", server));
    }
}

#[test]
fn an_incomplete_answer_for_older_text_asks_again_and_keeps_the_list() {
    let path = std::env::temp_dir().join(format!("halo-incomplete-test-{}.py", std::process::id()));
    std::fs::write(&path, "\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { servers: [("py".to_owned(), "fake".to_owned())].into(), ..Settings::default() };
    let mut editors = Editors::new();
    editors.lsp.configure(&settings, None);
    let (out, back) = editors.lsp.fake(&path, json!({"completionProvider": {}}));
    editors.open(&path);
    editors.finish_loads();
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    let sent = || -> Vec<Value> { out.try_iter().filter_map(|frame| serde_json::from_str(frame.split("\r\n\r\n").nth(1)?).ok()).collect() };
    let asked = |messages: &[Value]| messages.iter().filter(|m| m["method"] == "textDocument/completion").cloned().collect::<Vec<_>>();
    sent();
    run(&ctx, &mut editors, &settings, vec![Event::Text("s".into())], 1.1);
    run(&ctx, &mut editors, &settings, vec![Event::Text("t".into())], 1.15);
    let first = asked(&sent());
    assert_eq!(first.len(), 1, "one request while the first is unanswered");
    let stale = json!({"isIncomplete": true, "items": [{"label": "sizeof"}]});
    back.send(json!({"id": first[0]["id"], "result": stale})).unwrap();
    run(&ctx, &mut editors, &settings, vec![], 1.2);
    run(&ctx, &mut editors, &settings, vec![], 1.25);
    let again = asked(&sent());
    assert_eq!(again.len(), 1, "an incomplete answer for older text asks again");
    assert_eq!(again[0]["params"]["context"]["triggerKind"], 3);
    assert_eq!(again[0]["params"]["position"]["character"], 2);
    assert!(editors.intel.suggest.is_none(), "the old answer does not flash a list that closes at once");
    let fresh = json!({"isIncomplete": true, "items": [{"label": "static_cast", "insertTextFormat": 2, "textEdit": {"newText": "static_cast<$1>($2)", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 2}}}}]});
    back.send(json!({"id": again[0]["id"], "result": fresh})).unwrap();
    run(&ctx, &mut editors, &settings, vec![], 1.3);
    run(&ctx, &mut editors, &settings, vec![], 1.35);
    let labels = editors.intel.suggest.as_ref().map(|s| s.shown.iter().map(|i| s.items[*i].label.clone()).collect::<Vec<_>>());
    assert_eq!(labels, Some(vec!["static_cast".to_owned()]));
    drop(editors);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn accepting_does_not_double_what_already_follows_the_caret() {
    let accept = |text: &str, start: usize, asked: usize, typed: &str, item: Value| {
        let mut editors = Editors::new();
        let mut buf = Document::from_text(text, "t".into());
        let mut tab = Tab { sels: vec![Sel::caret(asked)], ..Default::default() };
        let at = asked_at(&buf, asked);
        for c in typed.chars() {
            buf.insert_text(&mut tab.sels, &c.to_string());
        }
        let items = lsp::completions(&json!([item])).0;
        editors.intel.suggest = Some(Suggest { doc: 0, start, items, shown: vec![0], selected: 0, prefix: None, incomplete: false, dot: false, reveal: true, asked: at });
        editors.accept_suggestion(&mut buf, &mut tab);
        (buf.rope.to_string(), tab.sels[0].head)
    };
    let edit = |text: &str, a: usize, b: usize| json!({"label": text, "textEdit": {"newText": text, "range": lsp::range_json((0, a), (0, b))}});
    let plain = |text: &str, kind: u8| json!({"label": text, "kind": kind, "insertText": text});
    assert_eq!(accept("#include <stdex>", 10, 15, "", edit("stdexcept>", 10, 16)), ("#include <stdexcept>".into(), 20));
    assert_eq!(accept("#include <st>", 10, 12, "dex", edit("stdexcept>", 10, 13)).0, "#include <stdexcept>");
    assert_eq!(accept("#include <stdex", 10, 15, "", edit("stdexcept>", 10, 15)).0, "#include <stdexcept>");
    assert_eq!(accept("#include \"con\"", 10, 13, "", edit("config.h\"", 10, 14)).0, "#include \"config.h\"");
    assert_eq!(accept("{\"na\"}", 1, 4, "", edit("\"name\"", 1, 5)).0, "{\"name\"}");
    assert_eq!(accept("#include <stdex>", 10, 15, "", plain("stdexcept>", 17)).0, "#include <stdexcept>");
    assert_eq!(accept("x[\"na\"]", 3, 5, "", plain("name\"", 5)).0, "x[\"name\"]");
    assert_eq!(accept("(siz)", 1, 4, "", plain("size()", 2)).0, "(size())");
    assert_eq!(accept("siz(1);", 0, 3, "", plain("size()", 3)).0, "size(1);");
    let call = json!({"label": "size", "kind": 3, "insertTextFormat": 2, "insertText": "size(${1:int a})"});
    assert_eq!(accept("siz(1);", 0, 3, "", call).0, "size(1);");
    assert_eq!(accept("f(vec<in>)", 6, 8, "", plain("int", 14)).0, "f(vec<int>)");
}

#[test]
fn reference_counts_stay_while_the_file_is_edited() {
    let (ctx, settings) = (egui::Context::default(), Settings::default());
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    let id = *editors.docs.keys().next().unwrap();
    editors.docs.get_mut(&id).unwrap().buf = Document::from_text("int one() {}\nint two() {}\n", "t".into());
    let version = editors.docs[&id].buf.version;
    let symbol = |name: &str, line: usize| json!({"name": name, "kind": 12, "range": lsp::range_json((line, 0), (line, 12)), "selectionRange": lsp::range_json((line, 4), (line, 7))});
    let counts = |e: &Editors| e.docs[&id].lang.lens.iter().map(|l| (l.symbol.name.clone(), l.refs.as_ref().map(Vec::len), l.held)).collect::<Vec<_>>();
    let place = json!([{"uri": "file:///x.cpp", "range": lsp::range_json((0, 0), (0, 1))}]);
    editors.last_input = 100.0;

    editors.reply(Want::Symbols { doc: id, version }, Some(json!([symbol("one", 0), symbol("two", 1)])), 100.0);
    let ids: Vec<u64> = editors.docs[&id].lang.lens.iter().map(|l| l.id).collect();
    for lens in &ids {
        editors.docs.get_mut(&id).unwrap().lang.lens.iter_mut().for_each(|l| l.asked = true);
        editors.reply(Want::Lens { doc: id, lens: *lens, impls: false }, Some(place.clone()), 100.0);
    }
    assert_eq!(counts(&editors), [("one".into(), Some(1), false), ("two".into(), Some(1), false)]);

    editors.reply(Want::Symbols { doc: id, version }, Some(json!([symbol("once", 0)])), 101.0);
    assert_eq!(counts(&editors), [("once".into(), Some(1), false), ("two".into(), Some(1), true)], "a renamed and a missing function keep their counts");
    assert!(editors.docs[&id].lang.held && editors.docs[&id].lang.lens.iter().all(|l| l.asked), "nothing is asked again right after an edit");

    editors.reply(Want::Symbols { doc: id, version }, Some(json!([symbol("one", 0), symbol("two", 1)])), 102.0);
    assert_eq!(counts(&editors), [("one".into(), Some(1), false), ("two".into(), Some(1), false)]);
    assert_eq!(editors.docs[&id].lang.lens.iter().map(|l| l.id).collect::<Vec<_>>(), ids);

    editors.reply(Want::Symbols { doc: id, version }, Some(json!([symbol("one", 0)])), 100.0 + HOLD);
    assert_eq!(counts(&editors), [("one".into(), Some(1), false)], "a function that stays away loses its count");
}

#[test]
fn a_new_check_of_the_file_asks_for_the_suggestions_again() {
    let path = std::env::temp_dir().join(format!("halo-checked-test-{}.py", std::process::id()));
    std::fs::write(&path, "\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings { servers: [("py".to_owned(), "fake".to_owned())].into(), ..Settings::default() };
    let mut editors = Editors::new();
    editors.lsp.configure(&settings, None);
    let (out, back) = editors.lsp.fake(&path, json!({"completionProvider": {}}));
    editors.open(&path);
    editors.finish_loads();
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    let asked = || -> Vec<Value> {
        let sent = out.try_iter().filter_map(|frame| serde_json::from_str::<Value>(frame.split("\r\n\r\n").nth(1)?).ok());
        sent.filter(|m| m["method"] == "textDocument/completion").collect()
    };
    let labels = |editors: &Editors| editors.intel.suggest.as_ref().map(|s| s.shown.iter().map(|i| s.items[*i].label.clone()).collect::<Vec<_>>());
    let checked = json!({"method": "textDocument/publishDiagnostics", "params": {"uri": lsp::uri(&path), "diagnostics": []}});
    run(&ctx, &mut editors, &settings, vec![Event::Text("k".into())], 1.1);
    let first = asked();
    assert_eq!(first.len(), 1);
    back.send(json!({"id": first[0]["id"], "result": [{"label": "kOld"}]})).unwrap();
    run(&ctx, &mut editors, &settings, vec![], 1.2);
    run(&ctx, &mut editors, &settings, vec![], 1.25);
    assert_eq!(labels(&editors), Some(vec!["kOld".to_owned()]));
    assert!(asked().is_empty());
    back.send(checked.clone()).unwrap();
    run(&ctx, &mut editors, &settings, vec![], 1.3);
    let again = asked();
    assert_eq!(again.len(), 1, "the list may have come from headers read before they changed");
    back.send(json!({"id": again[0]["id"], "result": [{"label": "kNew"}, {"label": "kOld"}]})).unwrap();
    run(&ctx, &mut editors, &settings, vec![], 1.4);
    run(&ctx, &mut editors, &settings, vec![], 1.45);
    assert_eq!(labels(&editors), Some(vec!["kNew".to_owned(), "kOld".to_owned()]));
    let escape = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    run(&ctx, &mut editors, &settings, vec![escape], 1.5);
    back.send(checked).unwrap();
    run(&ctx, &mut editors, &settings, vec![], 1.6);
    assert!(asked().is_empty() && editors.intel.suggest.is_none(), "a closed list stays closed");
    drop(editors);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn names_accepted_more_often_come_first() {
    let path = std::env::temp_dir().join(format!("halo-learned-test-{}.py", std::process::id()));
    std::fs::write(&path, "s\n").unwrap();
    let (ctx, settings) = (egui::Context::default(), Settings { lsp: false, ..Settings::default() });
    let mut editors = Editors::new();
    editors.open(&path);
    editors.finish_loads();
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    editors.groups[0].tabs[0].sels = vec![Sel::caret(1)];
    let doc = editors.groups[0].tabs[0].doc;
    let shown = |editors: &mut Editors, t: f64| {
        let items = lsp::completions(&json!([{"label": "set"}, {"label": "size"}, {"label": "sorted"}, {"label": "is"}])).0;
        editors.intel.suggest = Some(Suggest { doc, start: 0, items, shown: vec![], selected: 0, prefix: None, incomplete: false, dot: true, reveal: true, asked: (0, 0) });
        run(&ctx, editors, &settings, vec![], t);
        let popup = editors.intel.suggest.as_ref().unwrap();
        popup.shown.iter().map(|i| popup.items[*i].label.clone()).collect::<Vec<_>>()
    };
    assert_eq!(shown(&mut editors, 2.0), ["set", "size", "sorted", "is"]);
    editors.intel.learned.accepted("python", "sorted");
    editors.intel.learned.accepted("python", "sorted");
    editors.intel.learned.accepted("python", "size");
    (0..5).for_each(|_| editors.intel.learned.accepted("python", "is"));
    editors.intel.learned.accepted("rust", "set");
    assert_eq!(shown(&mut editors, 3.0), ["sorted", "size", "set", "is"]);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn suggestion_list_shows_the_configured_number_of_rows() {
    let ctx = egui::Context::default();
    let mut settings = Settings::default();
    assert_eq!(settings.suggest_rows, 5);
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    let item = |i: usize| {
        let label = format!("item{i:02}");
        Completion { label: label.clone(), detail: String::new(), kind: 1, filter: label.clone(), sort: label.clone(), text: label, range: None, extra: vec![], snippet: false }
    };
    let height = |editors: &mut Editors, settings: &Settings, count: usize| {
        let doc = editors.groups[0].tabs[0].doc;
        let items = (0..count).map(item).collect();
        editors.intel.suggest = Some(Suggest { doc, start: 0, items, shown: vec![], selected: 0, prefix: None, incomplete: false, dot: true, reveal: true, asked: (0, 0) });
        run(&ctx, editors, settings, vec![], 3.0);
        run(&ctx, editors, settings, vec![], 3.0);
        editors.intel.rects[0].height()
    };
    let two = height(&mut editors, &settings, 2);
    let five = height(&mut editors, &settings, 30);
    assert_eq!(five - two, 3.0 * 22.0);
    settings.suggest_rows = 8;
    assert_eq!(height(&mut editors, &settings, 30) - five, 3.0 * 22.0);
    settings.suggest_rows = 99;
    assert_eq!(height(&mut editors, &settings, 30) - five, 15.0 * 22.0);
    let old: Settings = serde_json::from_str(r#"{"theme":"light"}"#).unwrap();
    assert_eq!(old.suggest_rows, 5);
}

fn accept_with_tab(extra: Vec<lsp::Edit>) -> (f32, f32, String, String, bool) {
    let (ctx, settings) = (egui::Context::default(), Settings { lsp: false, ..Settings::default() });
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    let body: String = (0..300).map(|i| format!("int unused_variable_{i} = 1;\n")).collect();
    run(&ctx, &mut editors, &settings, vec![Event::Paste(body)], 1.0);
    let mut t = 1.0;
    let mut frames = |editors: &mut Editors, events: Vec<Event>, count: usize| {
        for frame in 0..count {
            t += 0.016;
            run(&ctx, editors, &settings, if frame == 0 { events.clone() } else { vec![] }, t);
        }
    };
    frames(&mut editors, vec![], 60);
    editors.groups[0].tabs[0].set_scroll = Some(2000.0);
    frames(&mut editors, vec![], 3);
    let id = editors.groups[0].tabs[0].doc;
    let top = editors.docs[&id].top;
    let line = top + 10;
    let end = editors.docs[&id].buf.line_start(line + 1) - 1;
    editors.groups[0].tabs[0].sels = vec![Sel::caret(end)];
    frames(&mut editors, "bloc".chars().map(|c| Event::Text(c.into())).collect(), 30);
    let item = Completion { label: "block_size_".into(), detail: String::new(), kind: 5, filter: "block_size_".into(), sort: "a".into(), text: "block_size_".into(), range: None, extra, snippet: false };
    editors.intel.suggest = Some(Suggest { doc: id, start: end, items: vec![item], shown: vec![], selected: 0, prefix: None, incomplete: false, dot: false, reveal: true, asked: (0, 0) });
    frames(&mut editors, vec![], 3);
    let before = editors.groups[0].tabs[0].anchor.3;
    let doc = &editors.docs[&id];
    let first = doc.buf.text_of(doc.buf.line_start(doc.top), doc.buf.line_start(doc.top + 1));
    let tab = Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    frames(&mut editors, vec![tab], 60);
    let doc = &editors.docs[&id];
    assert!(doc.buf.text_of(doc.buf.line_start(line), doc.buf.line_start(line + 2)).contains("= 1;block_size_\n"));
    let after = editors.groups[0].tabs[0].anchor.3;
    let shown = doc.buf.text_of(doc.buf.line_start(doc.top), doc.buf.line_start(doc.top + 1));
    let focused = ctx.memory(|m| m.has_focus(Id::new(("editor_view", 0usize, id))));
    (before, after, first, shown, focused)
}

#[test]
fn accepting_a_completion_with_tab_keeps_the_view_and_focus() {
    let (before, after, first, shown, focused) = accept_with_tab(vec![]);
    assert!(before > 1000.0);
    assert_eq!((before, first.as_str(), focused), (after, shown.as_str(), true));
}

#[test]
fn wheel_scrolling_settles_where_the_input_asked() {
    for (unit, step) in [(egui::MouseWheelUnit::Line, -1.0), (egui::MouseWheelUnit::Line, -0.3), (egui::MouseWheelUnit::Point, -30.0), (egui::MouseWheelUnit::Point, -4.0)] {
        for smooth in [true, false] {
            let (ctx, settings) = (egui::Context::default(), Settings { lsp: false, smooth_scrolling: smooth, ..Settings::default() });
            let mut editors = editor_with_lines(&ctx, &settings);
            let mut t = 1.0;
            for _ in 0..60 {
                t += 0.016;
                run(&ctx, &mut editors, &settings, vec![], t);
            }
            editors.groups[0].tabs[0].set_scroll = Some(0.0);
            run(&ctx, &mut editors, &settings, vec![Event::PointerMoved(pos2(400.0, 300.0))], t);
            let start = editors.groups[0].tabs[0].anchor.3;
            let per = if unit == egui::MouseWheelUnit::Line { ctx.options(|o| o.input_options.line_scroll_speed) } else { 1.0 };
            let mut wheel = vec![Event::MouseWheel { unit, delta: vec2(0.0, step), phase: egui::TouchPhase::Move, modifiers: Default::default() }];
            ui::direct_wheel(&mut wheel, per, smooth);
            let mut seen = vec![start];
            for frame in 0..90 {
                t += 0.016;
                run(&ctx, &mut editors, &settings, if frame < 6 { wheel.clone() } else { vec![] }, t);
                seen.push(editors.groups[0].tabs[0].anchor.3);
            }
            let direct = !smooth || if unit == egui::MouseWheelUnit::Line { step.fract() != 0.0 } else { step.abs() < 8.0 };
            assert!(seen.windows(2).all(|w| w[1] >= w[0]), "{unit:?} {smooth} {seen:?}");
            assert!((*seen.last().unwrap() - start + 6.0 * step * per).abs() < 0.01, "{unit:?} {smooth} {seen:?}");
            assert!(seen[if direct { 6 } else { 60 }..].windows(2).all(|w| w[1] == w[0]), "{unit:?} {smooth} {seen:?}");
        }
    }
}

#[test]
fn server_lenses_replace_own_counts_run_on_click_and_the_lightbulb_opens_actions() {
    let (ctx, settings) = (egui::Context::default(), Settings::default());
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    run(&ctx, &mut editors, &settings, vec![Event::Paste("fn a() {}\nfn b() {}\n".into())], 1.0);
    let id = editors.groups[0].tabs[0].doc;
    editors.groups[0].tabs[0].sels = vec![Sel::caret(0)];
    let place = Location { path: "x.rs".into(), start: (0, 0), end: (0, 1), label: String::new() };
    let runnable = json!({"kind": "cargo", "args": {"cargoArgs": ["test"], "executableArgs": ["t", "--exact"]}});
    let lens = |command: &str, title: &str, args: Value| {
        let raw = json!({"range": lsp::range_json((0, 0), (0, 2)), "command": {"title": title, "command": command, "arguments": args}});
        (lsp::code_lens(&raw), false)
    };
    let d = editors.docs.get_mut(&id).unwrap();
    let version = d.buf.version;
    let lang = &mut d.lang;
    lang.attached = true;
    let symbol = Symbol { name: "a".into(), kind: 12, line: 0, col: 3, end_line: 0, depth: 0, container: String::new(), path: None };
    lang.symbols = vec![symbol.clone()];
    lang.lens = vec![Lens { id: 1, symbol, refs: Some(vec![place]), impls: None, asked: true, held: false }];
    lang.code_lens = vec![lens("rust-analyzer.runSingle", "Run Test", json!([runnable])), lens("rust-analyzer.showReferences", "3 references", json!([null, {"line": 0, "character": 3}, []]))];
    lang.bulb_at = Some((version, 0));
    lang.bulb = Some((true, vec![("Fix it".into(), json!({"title": "Fix it", "kind": "quickfix"}))]));
    run(&ctx, &mut editors, &settings, vec![], 1.5);
    let mut t = 2.0;
    let mut click = |editors: &mut Editors, pos: Pos2| {
        for pressed in [None, Some(true), Some(false)] {
            t += 0.05;
            let events = match pressed {
                None => vec![Event::PointerMoved(pos)],
                Some(pressed) => vec![Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }],
            };
            run(&ctx, editors, &settings, events, t);
        }
    };
    let font = FontId::monospace(settings.font_size);
    let (char_w, row_h) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
    let line_h = (row_h * 1.25).round();
    let top = super::super::TAB_H + 22.0;
    click(&mut editors, pos2(8.0 * char_w + 6.0 + 4.0, top + 0.5 * line_h));
    assert_eq!(editors.tests.run, Some(("cargo test -- t --exact".into(), None)), "the first lens is the server's Run, not Halo's own count");
    assert!(editors.intel.peek.is_none());

    assert!(editors.intel.actions.is_none());
    click(&mut editors, pos2(char_w * 1.1 + 2.0, top + 1.5 * line_h));
    assert_eq!(editors.intel.actions.as_ref().map(|a| (a.doc, a.items.len())), Some((id, 1)));
    editors.docs.get_mut(&id).unwrap().buf.version += 1;
    editors.intel.actions = None;
    click(&mut editors, pos2(char_w * 1.1 + 2.0, top + 1.5 * line_h));
    assert!(editors.intel.actions.is_none(), "the lightbulb is gone once the document changed");

    assert!(runs_lens("x.fix", &json!({"commands": ["x.fix"]})) && runs_lens("rust-analyzer.gotoLocation", &Value::Null));
    assert!(!runs_lens("x.other", &json!({"commands": ["x.fix"]})) && !runs_lens("", &Value::Null));
}

#[test]
fn a_line_inserted_above_the_view_keeps_the_same_text_on_top() {
    let include = lsp::Edit { start: (0, 0), end: (0, 0), text: "#include <cstddef>\n".into() };
    let (before, after, first, shown, focused) = accept_with_tab(vec![include]);
    assert!(after > before && focused, "{before} {after}");
    assert_eq!(first, shown);
}

#[test]
fn server_snippet_completions_land_on_tab_stops_with_mirrors() {
    let accept = |text: &str, start: usize, head: usize, item: Value| {
        let mut editors = Editors::new();
        editors.intel.unit = "    ".into();
        let mut buf = Document::from_text(text, "t".into());
        let mut tab = Tab { sels: vec![Sel::caret(head)], ..Default::default() };
        let items = lsp::completions(&json!([item])).0;
        let asked = asked_at(&buf, head);
        editors.intel.suggest = Some(Suggest { doc: 0, start, items, shown: vec![0], selected: 0, prefix: None, incomplete: false, dot: false, reveal: true, asked });
        editors.accept_suggestion(&mut buf, &mut tab);
        (buf, tab)
    };
    let span = |a: usize, b: usize| json!({"start": {"line": 1, "character": a}, "end": {"line": 1, "character": b}});
    let edit = json!({"insert": span(4, 5), "replace": span(4, 5), "newText": "fn ${1:name}($2) {\n\t$0\n}"});
    let top = json!([{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "use a;\n"}]);
    let (mut buf, mut tab) = accept("mod m {\n    f\n}", 12, 13, json!({"label": "fn", "insertTextFormat": 2, "textEdit": edit, "additionalTextEdits": top}));
    assert_eq!(buf.rope.to_string(), "use a;\nmod m {\n    fn name() {\n        \n    }\n}");
    assert_eq!((tab.sels[0].start(), tab.sels[0].end(), tab.sels.len()), (22, 26, 1));
    buf.insert_text(&mut tab.sels, "g");
    buf.insert_text(&mut tab.sels, "o");
    snippet::track(&mut tab.snippet, buf.len(), &tab.sels);
    assert!(snippet::step(&mut tab.snippet, &mut tab.sels, true));
    assert_eq!(tab.sels[0].head, 25);
    assert!(snippet::step(&mut tab.snippet, &mut tab.sels, true));
    assert_eq!((tab.sels[0].head, tab.snippet.is_none()), (37, true));

    let (mut buf, mut tab) = accept("", 0, 0, json!({"label": "for", "insertTextFormat": 2, "insertText": "for (let ${1:i} = 0; $1 < ${2:n}; $1++) {}"}));
    assert_eq!(tab.sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>(), vec![(9, 10), (16, 17), (23, 24)]);
    buf.insert_text(&mut tab.sels, "k");
    buf.insert_text(&mut tab.sels, "j");
    snippet::track(&mut tab.snippet, buf.len(), &tab.sels);
    assert_eq!(buf.rope.to_string(), "for (let kj = 0; kj < n; kj++) {}");
    assert!(snippet::step(&mut tab.snippet, &mut tab.sels, true));
    assert_eq!(buf.rope.slice(tab.sels[0].start()..tab.sels[0].end()).to_string(), "n");

    let (buf, tab) = accept("v.p", 2, 3, json!({"label": "push", "insertTextFormat": 2, "insertText": "push($0)"}));
    assert_eq!((buf.rope.to_string().as_str(), tab.sels[0].head, tab.snippet.is_none()), ("v.push()", 7, true));
}

#[test]
fn on_type_formatting_applies_only_to_the_version_it_was_asked_for() {
    let (ctx, settings) = (egui::Context::default(), Settings { lsp: false, ..Settings::default() });
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    run(&ctx, &mut editors, &settings, vec![], 1.0);
    let id = editors.groups[0].tabs[0].doc;
    let old = editors.docs[&id].buf.version;
    run(&ctx, &mut editors, &settings, vec![Event::Paste("a;\n".into())], 1.0);
    let version = editors.docs[&id].buf.version;
    let edits = json!([{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "newText": "  "}]);
    editors.reply(Want::Format { doc: id, version: old, save: None }, Some(edits.clone()), 0.0);
    assert_eq!(editors.docs[&id].buf.rope.to_string(), "a;\n");
    let far = json!([{"range": lsp::range_json((9, 0), (9, 4)), "newText": "far"}]);
    editors.reply(Want::Format { doc: id, version, save: None }, Some(far), 0.0);
    editors.reply(Want::Format { doc: id, version, save: Some(1) }, Some(edits.clone()), 0.0);
    assert_eq!(editors.docs[&id].buf.rope.to_string(), "a;\n");
    editors.reply(Want::Format { doc: id, version, save: None }, Some(edits), 0.0);
    assert_eq!(editors.docs[&id].buf.rope.to_string(), "  a;\n");
    editors.exec(&Command::Undo, &settings, &ctx);
    assert_eq!(editors.docs[&id].buf.rope.to_string(), "a;\n");
}

#[test]
fn code_actions_on_save_apply_before_the_write_as_one_undo_step() {
    let dir = std::env::temp_dir().join(format!("halo-onsave-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.py");
    let original = "import b\nimport a\nx = 1\n";
    let caps = json!({"codeActionProvider": {"resolveProvider": true}});
    let setup = |when: &str| {
        std::fs::write(&path, original).unwrap();
        let ctx = egui::Context::default();
        let settings = Settings {
            servers: [("py".to_owned(), "fake".to_owned())].into(),
            code_actions_on_save: [("source.organizeImports".to_owned(), when.to_owned())].into(),
            ..Settings::default()
        };
        let mut editors = Editors::new();
        editors.lsp.configure(&settings, None);
        let pipes = editors.lsp.fake(&path, caps.clone());
        editors.open(&path);
        editors.finish_loads();
        run(&ctx, &mut editors, &settings, vec![], 1.0);
        let id = editors.groups[0].tabs[0].doc;
        let d = editors.docs.get_mut(&id).unwrap();
        d.buf.insert_text(&mut vec![Sel::caret(d.buf.len())], "y = 2\n");
        editors.exec(&Command::Save, &settings, &ctx);
        (ctx, settings, editors, pipes, id)
    };
    let requests = |out: &std::sync::mpsc::Receiver<String>| -> Vec<Value> {
        out.try_iter().filter_map(|frame| serde_json::from_str(frame.split("\r\n\r\n").nth(1)?).ok()).filter(|m: &Value| m["method"] == "textDocument/codeAction" && !m["params"]["context"]["only"].is_null()).collect()
    };
    let disk = || std::fs::read_to_string(&path).unwrap();

    let (ctx, settings, mut editors, (out, back), id) = setup("explicit");
    let asked = requests(&out);
    assert_eq!((asked.len(), asked[0]["params"]["context"]["only"].clone(), disk().as_str()), (1, json!(["source.organizeImports"]), original));
    let edit = json!({"range": lsp::range_json((0, 0), (2, 0)), "newText": "import a\nimport b\n"});
    let action = json!({"title": "Organize Imports", "kind": "source.organizeImports.ruff", "edit": {"changes": {lsp::uri(&path): [edit]}}});
    back.send(json!({"id": asked[0]["id"], "result": [{"title": "Other", "kind": "quickfix"}, action]})).unwrap();
    run(&ctx, &mut editors, &settings, vec![], 1.1);
    assert_eq!(disk(), "import a\nimport b\nx = 1\ny = 2\n");
    editors.exec(&Command::Undo, &settings, &ctx);
    assert_eq!(editors.docs[&id].buf.rope.to_string(), "import b\nimport a\nx = 1\ny = 2\n");

    let (_, _, editors, (out, _back), _) = setup("never");
    assert!(requests(&out).is_empty() && editors.intel.saving.is_empty());
    assert_eq!(disk(), "import b\nimport a\nx = 1\ny = 2\n");

    let (ctx, settings, mut editors, (out, _back), _) = setup("explicit");
    assert_eq!((requests(&out).len(), disk().as_str()), (1, original));
    run(&ctx, &mut editors, &settings, vec![], 2.0);
    assert_eq!(disk(), "import b\nimport a\nx = 1\ny = 2\n");
    assert!(editors.intel.saving.is_empty());

    assert_eq!(save_kinds(&[("a".into(), "always".into()), ("e".into(), "explicit".into()), ("n".into(), "never".into())].into(), false), ["a"]);
    assert!(of_kind(&json!({"kind": "source.fixAll.eslint"}), "source.fixAll") && !of_kind(&json!({"kind": "source.fixAllx"}), "source.fixAll"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn markdown_links_complete_paths_and_report_broken_ones() {
    let dir = std::env::temp_dir().join(format!("halo-md-intel-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    std::fs::write(dir.join("docs/guide.md"), "# Guide
").unwrap();
    let readme = dir.join("README.md");
    std::fs::write(&readme, "[gone](nope.md)
").unwrap();
    let (ctx, settings) = (egui::Context::default(), Settings { lsp: false, ..Settings::default() });
    let mut editors = Editors::new();
    editors.set_root(Some(dir.clone()));
    editors.open(&readme);
    editors.finish_loads();
    let mut t = 1.0;
    let mut frames = |editors: &mut Editors, events: Vec<Event>| {
        for frame in 0..3 {
            t += 0.016;
            run(&ctx, editors, &settings, if frame == 0 { events.clone() } else { vec![] }, t);
        }
    };
    for _ in 0..300 {
        frames(&mut editors, vec![]);
        if !editors.lsp.diagnostics(&readme).is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let problems: Vec<String> = editors.lsp.diagnostics(&readme).iter().map(|d| format!("{} {:?}", d.source, d.start)).collect();
    assert_eq!(problems, ["markdown (0, 7)"]);
    let id = editors.groups[0].tabs[0].doc;
    let end = editors.docs[&id].buf.len();
    editors.groups[0].tabs[0].sels = vec![Sel::caret(end)];
    frames(&mut editors, "[a](".chars().map(|c| Event::Text(c.into())).collect());
    let labels = |editors: &Editors| editors.intel.suggest.as_ref().map(|s| s.shown.iter().map(|i| s.items[*i].label.clone()).collect::<Vec<_>>());
    assert_eq!(labels(&editors), Some(vec!["docs".to_owned(), "README.md".to_owned()]));
    let key = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    frames(&mut editors, vec![key(Key::Tab)]);
    assert_eq!(labels(&editors), Some(vec!["guide.md".to_owned()]));
    frames(&mut editors, vec![key(Key::Tab)]);
    frames(&mut editors, vec![Event::Text("#".into())]);
    assert_eq!(labels(&editors), Some(vec!["guide".to_owned()]));
    frames(&mut editors, vec![key(Key::Enter)]);
    let buf = &editors.docs[&id].buf;
    assert!(buf.text_of(0, buf.len()).contains("[a](docs/guide.md#guide"), "{}", buf.text_of(0, buf.len()));
    let _ = std::fs::remove_dir_all(&dir);
}
