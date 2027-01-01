use super::tabs::{TabFace, tab_layout, tab_rows};
use super::view::{build_rows, lens_row, line_links, locate_row};
use super::*;

pub(super) fn frame(ctx: &egui::Context, editors: &mut Editors, events: Vec<Event>) {
    frame_with(ctx, editors, events, &Settings::default());
}

fn key(key: Key, modifiers: egui::Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

#[test]
fn text_from_an_input_method_is_inserted_once_at_the_caret() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![key(Key::Q, Default::default()), Event::Text("@".into())]);
    frame(&ctx, &mut editors, vec![Event::Ime(egui::ImeEvent::Preedit { text: "に".into(), active_range_chars: None })]);
    frame(&ctx, &mut editors, vec![Event::Ime(egui::ImeEvent::Preedit { text: String::new(), active_range_chars: None }), Event::Ime(egui::ImeEvent::Commit("日本".into()))]);
    ctx.enable_accesskit();
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), focused: true, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), &settings, &Git::new(), &mut vec![]));
    assert!(out.platform_output.ime.is_some_and(|ime| ime.rect.is_positive() && ime.rect.left() > 0.0));
    let nodes = crate::a11y::tree(&mut out);
    assert_eq!(crate::a11y::node(&nodes, crate::ui::Role::MultilineTextInput, "Untitled-1").value(), Some("@日本"));
}

#[test]
fn screen_readers_get_selected_tabs_and_the_caret_line() {
    use crate::ui::Role;
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("first line\n  second".into())]);
    ctx.enable_accesskit();
    let mut tree = |events: Vec<Event>| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), &settings, &Git::new(), &mut vec![]));
        crate::a11y::tree(&mut out)
    };
    let nodes = tree(vec![]);
    assert_eq!(crate::a11y::node(&nodes, Role::Tab, "Untitled-2, modified").is_selected(), Some(true));
    assert_eq!(crate::a11y::node(&nodes, Role::Tab, "Untitled-1").is_selected(), Some(false));
    let text = crate::a11y::node(&nodes, Role::MultilineTextInput, "Untitled-2");
    assert_eq!((text.value(), text.description()), (Some("  second"), Some("Line 2, Column 9")));
    let nodes = tree(vec![key(Key::ArrowUp, Default::default())]);
    let text = crate::a11y::node(&nodes, Role::MultilineTextInput, "Untitled-2");
    assert_eq!((text.value(), text.description()), (Some("first line"), Some("Line 1, Column 9")));
    assert!(nodes.iter().any(|n| n.role() == Role::TextRun && n.value() == Some("first line")));
}

#[test]
fn caret_stops_blinking_while_the_window_is_unfocused() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    let mut delay = |focused: bool, time: f64| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), time: Some(time), focused, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), &settings, &Git::new(), &mut vec![]));
        out.textures_delta.clear();
        out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
    };
    for t in 0..20 {
        delay(true, t as f64 * 0.05);
    }
    assert!(delay(true, 1.5) <= Duration::from_millis(50));
    delay(false, 1.6);
    assert_eq!(delay(false, 1.7), Duration::MAX);
}

fn frame_with(ctx: &egui::Context, editors: &mut Editors, events: Vec<Event>, settings: &Settings) {
    let theme = Theme::dark();
    let git = Git::new();
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))),
        events,
        focused: true,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        let mut cmds = vec![];
        editors.ui(ui, &theme, settings, &git, &mut cmds);
    });
    out.textures_delta.clear();
}

#[test]
fn wraps_long_lines_and_moves_through_visual_rows() {
    let ctx = egui::Context::default();
    let settings = Settings { word_wrap: "on".into(), ..Settings::default() };
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![Event::Paste(format!("{}
end", "word ".repeat(100)))], &settings);
    frame_with(&ctx, &mut editors, vec![key(Key::Home, egui::Modifiers::COMMAND)], &settings);
    frame_with(&ctx, &mut editors, vec![key(Key::ArrowDown, Default::default())], &settings);
    let tab = &editors.groups[0].tabs[0];
    let rows = tab.rows.1.clone();
    assert!(rows.len() == 3 && rows[1] > 1 && rows[2] == rows[1] + 1, "{rows:?}");
    assert!(tab.sels[0].head > 0 && tab.sels[0].head < 500);
    frame_with(&ctx, &mut editors, vec![key(Key::ArrowDown, Default::default()); rows[1] as usize], &settings);
    assert_eq!(editors.status().unwrap().line, 2);
}

#[test]
fn pinned_tabs_restore_in_order_and_group() {
    let dir = std::env::temp_dir().join(format!("halo-pins-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let files: Vec<PathBuf> = ["a.txt", "b.txt", "c.txt"].iter().map(|n| dir.join(n)).collect();
    files.iter().for_each(|f| std::fs::write(f, "x").unwrap());
    let mut editors = Editors::new();
    editors.restore_pins(&[(0, files[1].clone()), (1, files[2].clone()), (0, files[0].clone())]);
    assert_eq!(editors.groups.len(), 2);
    assert_eq!(editors.grid.wins[0].node, layout::line(true, [layout::Node::Leaf(0), layout::Node::Leaf(1)]));
    assert_eq!(editors.pinned_paths(), vec![(0, files[1].clone()), (0, files[0].clone()), (1, files[2].clone())]);
    assert!(editors.groups.iter().flat_map(|g| &g.tabs).all(|t| t.pinned && !t.preview));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn moves_a_terminal_into_the_editor_area_and_back() {
    let ctx = egui::Context::default();
    let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    let profile = crate::settings::ShellProfile { name: "test".into(), program: shell.into(), args: vec![] };
    let settings = Settings { terminals: vec![profile], default_terminal: "test".into(), ..Settings::default() };
    let mut panel = crate::terminal::BottomPanel::new();
    panel.exec(&Command::NewTerminal, &settings, None, &ctx);
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    editors.add_terminal(panel.take_active().unwrap());
    assert!(panel.take_active().is_none());
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    assert!(editors.terminal_focused() && editors.has_focus());
    assert!(editors.exec(&Command::Save, &settings, &ctx) && editors.exec(&Command::GoToLine, &settings, &ctx));
    assert!(editors.goto.is_none() && !editors.find.open && editors.active_path().is_none());
    editors.exec(&Command::SetTerminalColor(Some(4)), &settings, &ctx);
    assert_eq!(editors.active_terminal().map(|t| t.color), Some(Some(4)));
    editors.drop_tab((0, 1), DropAt::Split(0, layout::Dir::Right));
    frame_with(&ctx, &mut editors, vec![], &settings);
    assert_eq!((editors.groups.len(), editors.groups[1].tabs.len(), editors.active), (2, 1, 1));
    let terminal = editors.take_terminal().unwrap();
    frame_with(&ctx, &mut editors, vec![], &settings);
    assert!(editors.terminals.is_empty() && editors.groups.len() == 1);
    panel.adopt(terminal);
    let terminal = panel.take_active().unwrap();
    editors.add_terminal(terminal);
    assert_eq!(editors.terminals.len(), 1);
    editors.exec(&Command::CloseEditor, &settings, &ctx);
    assert!(editors.terminals.is_empty());
}

#[test]
fn banner_expires_on_its_own() {
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &Settings::default(), &ctx);
    editors.banner = notice("fresh".into());
    (0..3).for_each(|_| frame(&ctx, &mut editors, vec![]));
    assert!(editors.banner.is_some());
    editors.banner = Some(("old".into(), Instant::now().checked_sub(Duration::from_secs(5))));
    (0..30).for_each(|_| frame(&ctx, &mut editors, vec![]));
    assert!(editors.banner.is_none());
    editors.banner = Some(("error".into(), None));
    (0..30).for_each(|_| frame(&ctx, &mut editors, vec![]));
    assert!(editors.banner.is_some());
}

#[test]
fn finds_links_in_a_line() {
    let text = "see (https://example.com/a?b=1#c). and http://x.io, not httpx or http://";
    let found: Vec<String> = links(text).into_iter().map(|(from, to)| text.chars().skip(from).take(to - from).collect()).collect();
    assert_eq!(found, vec!["https://example.com/a?b=1#c", "http://x.io"]);
    assert!(links("no links here").is_empty());
}

#[test]
fn ctrl_click_targets_existing_files_and_urls() {
    let dir = std::env::temp_dir().join(format!("halo-line-links-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("b.h"), "").unwrap();
    let text = "#include \"b.h\" // https://x.io, missing.h";
    let found: Vec<(usize, usize, Target)> = line_links(&egui::Context::default(), Id::new("t"), text, Some(&dir)).into_iter().map(|l| (l.start, l.end, l.target)).collect();
    assert_eq!(found, vec![(9, 14, Target::File(dir.join("b.h"), None)), (18, 30, Target::Url("https://x.io".into()))]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn flags_a_dirty_file_that_changed_on_disk_and_overwrites_on_request() {
    let ctx = egui::Context::default();
    let settings = Settings { lsp: false, ..Settings::default() };
    let path = std::env::temp_dir().join(format!("halo-stale-test-{}.txt", std::process::id()));
    std::fs::write(&path, "one\n").unwrap();
    let mut editors = Editors::new();
    editors.open(&path);
    editors.finish_loads();
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![Event::Text("mine ".into())], &settings);
    let touched = std::time::SystemTime::now() + Duration::from_secs(45);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(touched).unwrap();
    editors.reload_clean();
    assert!(!editors.docs.values().next().unwrap().stale);
    std::fs::write(&path, "theirs\n").unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(90);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    editors.reload_clean();
    let doc = |e: &Editors| e.docs.values().next().map(|d| (d.stale, d.buf.is_dirty(), d.buf.rope.to_string())).unwrap();
    assert_eq!(doc(&editors), (true, true, "mine one\n".to_owned()));
    editors.exec(&Command::Save, &settings, &ctx);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs\n");

    let click = |editors: &mut Editors, x: f32| {
        let pos = pos2(x, 585.0);
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        frame_with(&ctx, editors, vec![Event::PointerMoved(pos)], &settings);
        frame_with(&ctx, editors, vec![button(true)], &settings);
        frame_with(&ctx, editors, vec![button(false)], &settings);
    };
    let saved = (60..700).rev().step_by(10).any(|x| {
        click(&mut editors, x as f32);
        !doc(&editors).0
    });
    assert!(saved, "a button in the changed-on-disk bar");
    assert_eq!((std::fs::read_to_string(&path).unwrap().as_str(), doc(&editors).1), ("mine one\n", false));
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(touched).unwrap();
    assert!(!editors.docs.get_mut(&1).unwrap().buf.disk_changed());
    std::fs::write(&path, "same len\n").unwrap();
    file.set_modified(later).unwrap();
    assert!(editors.docs.get_mut(&1).unwrap().buf.disk_changed());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn backs_up_unsaved_files_and_restores_them() {
    let ctx = egui::Context::default();
    let settings = Settings { lsp: false, ..Settings::default() };
    let dir = std::env::temp_dir().join(format!("halo-backup-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "disk\n").unwrap();
    std::fs::write(dir.join("clean.txt"), "same\n").unwrap();
    let mut editors = Editors::new();
    editors.open_kept(&dir.join("clean.txt"));
    editors.finish_loads();
    editors.open_kept(&dir.join("a.txt"));
    editors.finish_loads();
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![Event::Text("mine ".into())], &settings);
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![Event::Text("draft".into())], &settings);
    let backups = editors.backup(&dir.join("backups"));
    assert_eq!(backups.iter().map(|b| b.title.as_str()).collect::<Vec<_>>(), vec!["a.txt", "Untitled-1"]);
    assert_eq!(editors.backup(&dir.join("backups")), backups);

    let mut again = Editors::new();
    again.open_kept(&dir.join("clean.txt"));
    again.finish_loads();
    again.restore(&backups);
    let texts = |e: &Editors| {
        let mut all: Vec<(String, String, bool)> = e.docs.values().map(|d| (d.buf.title.clone(), d.buf.rope.to_string(), d.buf.is_dirty())).collect();
        all.sort();
        all
    };
    let expect = [("Untitled-1", "draft", true), ("a.txt", "mine disk\n", true), ("clean.txt", "same\n", false)];
    assert_eq!(texts(&again), expect.map(|(title, text, dirty)| (title.to_owned(), text.to_owned(), dirty)));
    assert!(again.docs.values().all(|d| !d.stale));
    std::fs::write(dir.join("a.txt"), "theirs\n").unwrap();
    let mut late = Editors::new();
    late.restore(&backups);
    let id = late.find_doc(&dir.join("a.txt")).unwrap();
    assert!(!late.save_doc(id, false) && late.docs[&id].stale, "a file changed while Halo was closed is not overwritten");
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "theirs\n");
    assert_eq!(late.backup(&dir.join("late"))[0].disk, backups[0].disk);
    std::fs::write(dir.join("a.txt"), "disk\n").unwrap();
    again.exec(&Command::NewFile, &settings, &ctx);
    assert!(again.docs.values().any(|d| d.buf.title == "Untitled-2"));
    again.discard_all();
    assert!(again.backup(&dir.join("backups")).is_empty());
    assert_eq!(std::fs::read_dir(dir.join("backups")).unwrap().count(), 0);

    assert!(!editors.unbacked);
    std::fs::write(dir.join("blocked"), "").unwrap();
    frame_with(&ctx, &mut editors, vec![Event::Text(" more".into())], &settings);
    editors.backup(&dir.join("blocked"));
    assert!(editors.unbacked, "a backup that fails is known before the window closes");
    assert_eq!(editors.backup(&dir.join("backups")).len(), 2);
    assert!(!editors.unbacked);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kept_rows_look_the_same_as_new_ones_after_every_kind_of_change() {
    fn jobs(shape: &egui::Shape, out: &mut Vec<LayoutJob>) {
        match shape {
            egui::Shape::Text(text) => out.push((*text.galley.job).clone()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| jobs(s, out)),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    let mut settings = Settings { lsp: false, inline_blame: false, ..Settings::default() };
    let mut editors = Editors::new();
    let mut buf = Document::from_text("fn a(x: u8) {\n    let s = \"one\"; // http://halo.dev/a\n}\n\nfn b() {}\nlet c = [1, (2)];\n", "a.rs".into());
    buf.path = Some(PathBuf::from("a.rs"));
    let id = editors.insert_doc(buf);
    editors.place(id, false);
    let mut theme = Theme::dark();
    for step in 0..12 {
        let mut events = vec![];
        let lang = &mut editors.docs.get_mut(&id).unwrap().lang;
        match step {
            2 => events.push(Event::Text("(".into())),
            3 => lang.hints = vec![lsp::Hint { line: 1, col: 9, pos: 0, label: ": &str".into() }],
            4 => lang.hints[0].label = ": String".into(),
            5 => drop(lang.tokens.insert(4, vec![(3, 1, 1)])),
            6 => drop(lang.tokens.insert(4, vec![(3, 1, 2)])),
            7 => lang.colors = Some(vec![lsp::ColorInfo { start: (5, 9), end: (5, 10), rgba: [1.0, 0.0, 0.0, 1.0] }]),
            8 => theme = Theme::light(),
            9 => settings.word_wrap = "on".into(),
            10 => settings.font_size += 3.0,
            11 => settings.inlay_hints = false,
            _ => {}
        }
        editors.groups[0].tabs[0].sels = vec![Sel::caret(0)];
        let draw = |events: Vec<Event>, editors: &mut Editors| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &theme, &settings, &Git::new(), &mut vec![]));
            out.textures_delta.clear();
            let mut found = vec![];
            out.shapes.iter().for_each(|s| jobs(&s.shape, &mut found));
            found
        };
        draw(events, &mut editors);
        let kept = draw(vec![], &mut editors);
        editors.groups[0].tabs[0].drawn = Default::default();
        assert!(kept == draw(vec![], &mut editors), "step {step}");
    }
}

#[test]
fn hides_values_in_painted_rows_and_reveals_all_selection_lines() {
    fn labels(shape: &egui::Shape, out: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| labels(s, out)),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    let settings = Settings { lsp: false, ..Settings::default() };
    let mut editors = Editors::new();
    let raw = "A=first\nB=second\nC=third\nD=fourth";
    let mut buf = Document::from_text(raw, ".env".into());
    buf.path = Some(PathBuf::from(".env"));
    let sels = vec![Sel::new(buf.line_start(1), 0), Sel::caret(buf.line_start(3))];
    let id = editors.insert_doc(buf);
    editors.place(id, false);
    editors.groups[0].tabs[0].sels = sels;
    let mut draw = |settings: &Settings| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), settings, &Git::new(), &mut vec![]));
        out.textures_delta.clear();
        let mut text = vec![];
        out.shapes.iter().for_each(|s| labels(&s.shape, &mut text));
        text
    };
    let _ = draw(&settings);
    let text = draw(&settings);
    for line in ["A=first", "B=second", "D=fourth"] { assert!(text.iter().any(|s| s == line)); }
    assert!(text.contains(&format!("C={}", "\u{2022}".repeat(5))));
    assert!(!text.iter().any(|s| s.contains("third")));
    let text = draw(&Settings { hide_secrets: false, ..settings });
    assert!(text.iter().any(|s| s == "C=third"));
    assert_eq!(editors.docs[&id].buf.rope.to_string(), raw);
}

#[test]
fn draws_whitespace_rulers_guides_and_sticky_scopes() {
    let ctx = egui::Context::default();
    let settings = Settings { render_whitespace: "all".into(), rulers: vec![20, 40], ..Settings::default() };
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    let body: String = (0..200).map(|i| format!("        call({i}, [a, \"(\"]);\n")).collect();
    frame_with(&ctx, &mut editors, vec![Event::Paste(format!("mod m {{\n    fn f() {{\n\t{body}    }}\n}}\n"))], &settings);
    editors.exec(&Command::GoTo(100, 5), &settings, &ctx);
    for _ in 0..4 {
        frame_with(&ctx, &mut editors, vec![], &settings);
    }
    let tab = &editors.groups[0].tabs[0];
    assert_eq!(tab.stuck, 2);
    assert!(tab.pair.1.is_some());
    let click = Event::PointerButton { pos: pos2(200.0, TAB_H + 22.0 + 6.0), button: PointerButton::Primary, pressed: true, modifiers: Default::default() };
    frame_with(&ctx, &mut editors, vec![Event::PointerMoved(pos2(200.0, TAB_H + 22.0 + 6.0))], &settings);
    frame_with(&ctx, &mut editors, vec![click.clone()], &settings);
    let Event::PointerButton { pos, button, modifiers, .. } = click else { unreachable!() };
    frame_with(&ctx, &mut editors, vec![Event::PointerButton { pos, button, pressed: false, modifiers }], &settings);
    assert_eq!(editors.status().unwrap().line, 1);
}

#[test]
fn right_click_in_text_opens_the_menu() {
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &Settings::default(), &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("hello world\nsecond".into())]);
    for pos in [pos2(200.0, TAB_H + 30.0), pos2(400.0, 400.0)] {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Default::default() };
        frame(&ctx, &mut editors, vec![Event::PointerMoved(pos)]);
        frame(&ctx, &mut editors, vec![button(true)]);
        frame(&ctx, &mut editors, vec![button(false)]);
        frame(&ctx, &mut editors, vec![]);
    }
}

#[test]
fn close_to_the_right_and_close_saved_keep_pinned_and_dirty_tabs() {
    let ctx = egui::Context::default();
    let settings = Settings { lsp: false, ..Settings::default() };
    let dir = std::env::temp_dir().join(format!("halo-close-right-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut editors = Editors::new();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt"] {
        std::fs::write(dir.join(name), "text\n").unwrap();
        editors.open_kept(&dir.join(name));
    }
    editors.finish_loads();
    let titles = |e: &Editors| e.groups[0].tabs.iter().map(|t| e.docs[&t.doc].buf.title.clone()).collect::<Vec<_>>();
    editors.groups[0].tabs[3].pinned = true;
    editors.show_tab(0, 4);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![Event::Text("x".into())], &settings);
    editors.show_tab(0, 2);
    editors.exec(&Command::CloseEditorsToTheRight, &settings, &ctx);
    assert_eq!(titles(&editors), ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"]);
    assert_eq!(editors.closing, Some((0, 4)));
    editors.closing = None;
    editors.exec(&Command::CloseSavedEditors, &settings, &ctx);
    assert_eq!(titles(&editors), ["d.txt", "e.txt"]);
    std::fs::write(dir.join("g.txt"), "text\n").unwrap();
    editors.open(&dir.join("g.txt"));
    editors.finish_loads();
    assert!(editors.groups[0].tabs.last().unwrap().preview);
    editors.exec(&Command::KeepEditor, &settings, &ctx);
    assert!(!editors.groups[0].tabs.last().unwrap().preview);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn previews_replace_each_other_and_history_moves_both_ways() {
    let ctx = egui::Context::default();
    let settings = Settings { lsp: false, ..Settings::default() };
    let dir = std::env::temp_dir().join(format!("halo-preview-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| dir.join(name);
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(file(name), format!("{name}\nsecond\n")).unwrap();
    }
    let mut editors = Editors::new();
    let titles = |e: &Editors| e.groups[0].tabs.iter().map(|t| (e.docs[&t.doc].buf.title.clone(), t.preview)).collect::<Vec<_>>();
    editors.open(&file("a.txt"));
    editors.finish_loads();
    frame_with(&ctx, &mut editors, vec![], &settings);
    editors.open(&file("b.txt"));
    editors.finish_loads();
    assert_eq!(titles(&editors), vec![("b.txt".to_owned(), true)]);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![Event::Text("x".into())], &settings);
    editors.open(&file("c.txt"));
    editors.finish_loads();
    assert_eq!(titles(&editors), vec![("b.txt".to_owned(), false), ("c.txt".to_owned(), true)]);
    editors.exec(&Command::KeepEditor, &settings, &ctx);
    editors.open(&file("a.txt"));
    editors.finish_loads();
    assert_eq!(titles(&editors).len(), 3);

    editors.exec(&Command::GoBack, &settings, &ctx);
    assert_eq!(editors.active_path(), Some(file("c.txt")));
    editors.exec(&Command::GoBack, &settings, &ctx);
    assert_eq!(editors.active_path(), Some(file("b.txt")));
    editors.exec(&Command::GoForward, &settings, &ctx);
    assert_eq!(editors.active_path(), Some(file("c.txt")));

    frame_with(&ctx, &mut editors, vec![], &settings);
    editors.exec(&Command::NextEditor, &settings, &ctx);
    frame_with(&ctx, &mut editors, vec![], &settings);
    assert_eq!(editors.active_path(), Some(file("b.txt")));
    editors.exec(&Command::CloseEditor, &settings, &ctx);
    frame_with(&ctx, &mut editors, vec![], &settings);
    editors.closing = None;
    editors.exec(&Command::NextEditor, &settings, &ctx);
    frame_with(&ctx, &mut editors, vec![], &settings);
    let before = editors.active_path().unwrap();
    editors.exec(&Command::CloseEditor, &settings, &ctx);
    assert_eq!(titles(&editors).len(), 2);
    editors.exec(&Command::ReopenClosed, &settings, &ctx);
    assert_eq!((titles(&editors).len(), editors.active_path()), (3, Some(before)));

    editors.open(&file("a.txt"));
    editors.finish_loads();
    editors.exec(&Command::GoToLastEditLocation, &settings, &ctx);
    assert_eq!(editors.active_path(), Some(file("b.txt")));
    assert_eq!(editors.with_active(|_, tab| tab.sels[0].head), Some(1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saving_keeps_a_preview_tab() {
    let ctx = egui::Context::default();
    let settings = Settings { lsp: false, ..Settings::default() };
    let dir = std::env::temp_dir().join(format!("halo-save-preview-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), "text\n").unwrap();
    }
    let mut editors = Editors::new();
    let previews = |e: &Editors| e.groups[0].tabs.iter().map(|t| t.preview).collect::<Vec<_>>();
    editors.open(&dir.join("a.txt"));
    editors.finish_loads();
    editors.exec(&Command::Save, &settings, &ctx);
    editors.open(&dir.join("b.txt"));
    editors.finish_loads();
    assert_eq!(previews(&editors), vec![false, true]);
    editors.active_doc().unwrap().0.buf.mark_dirty();
    editors.exec(&Command::SaveAll, &settings, &ctx);
    editors.open(&dir.join("c.txt"));
    editors.finish_loads();
    assert_eq!(previews(&editors), vec![false, false, true]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn markdown_lists_continue_and_commands_edit_markdown_files() {
    let ctx = egui::Context::default();
    let settings = Settings { lsp: false, ..Settings::default() };
    let dir = std::env::temp_dir().join(format!("halo-mdedit-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
    std::fs::write(dir.join("a.md"), "").unwrap();
    let mut editors = Editors::new();
    editors.open(&dir.join("a.md"));
    editors.finish_loads();
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![Event::Text("1. one".into())], &settings);
    frame_with(&ctx, &mut editors, vec![key(Key::Enter, Default::default())], &settings);
    frame_with(&ctx, &mut editors, vec![Event::Text("two".into())], &settings);
    assert_eq!(text(&editors), "1. one\n2. two");
    editors.exec(&Command::MarkdownToggleBold, &settings, &ctx);
    assert_eq!(text(&editors), "1. one\n2. **two**");
    editors.exec(&Command::SelectAll, &settings, &ctx);
    frame_with(&ctx, &mut editors, vec![Event::Paste("|a|b|\n|-|-|\n|1|2|".into())], &settings);
    editors.exec(&Command::FormatDocument, &settings, &ctx);
    assert_eq!(text(&editors), "| a   | b   |\n| --- | --- |\n| 1   | 2   |");
    for _ in 0..50 {
        if editors.word_count(&ctx).is_some_and(|c| c.words == 15) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(editors.word_count(&ctx).map(|c| c.words), Some(15));
    let off = Settings { markdown_list_continuation: false, ..settings.clone() };
    editors.exec(&Command::SelectAll, &off, &ctx);
    frame_with(&ctx, &mut editors, vec![Event::Paste("- a".into())], &off);
    frame_with(&ctx, &mut editors, vec![key(Key::Enter, Default::default())], &off);
    assert_eq!(text(&editors), "- a\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn completes_snippets_and_expands_emmet_with_tab_stops() {
    let ctx = egui::Context::default();
    let settings = Settings { lsp: false, ..Settings::default() };
    let dir = std::env::temp_dir().join(format!("halo-snippet-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
    let plain = |k: Key| key(k, Default::default());
    let typing = |text: &str| text.chars().map(|c| Event::Text(c.to_string())).collect::<Vec<_>>();

    std::fs::write(dir.join("a.sh"), "").unwrap();
    let mut editors = Editors::new();
    editors.open(&dir.join("a.sh"));
    editors.finish_loads();
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    for event in typing("tod") {
        frame_with(&ctx, &mut editors, vec![event], &settings);
    }
    frame_with(&ctx, &mut editors, vec![plain(Key::Enter)], &settings);
    assert_eq!(text(&editors), "TODO: ");

    std::fs::write(dir.join("b.html"), "").unwrap();
    let mut editors = Editors::new();
    editors.open(&dir.join("b.html"));
    editors.finish_loads();
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![Event::Text("a.x+p".into())], &settings);
    frame_with(&ctx, &mut editors, vec![plain(Key::Tab)], &settings);
    assert_eq!(text(&editors), "<a class=\"x\" href=\"\"></a>\n<p></p>");
    frame_with(&ctx, &mut editors, typing("u"), &settings);
    frame_with(&ctx, &mut editors, vec![plain(Key::Tab)], &settings);
    frame_with(&ctx, &mut editors, typing("t"), &settings);
    frame_with(&ctx, &mut editors, vec![plain(Key::Tab), plain(Key::Tab)], &settings);
    frame_with(&ctx, &mut editors, typing("!"), &settings);
    assert_eq!(text(&editors), "<a class=\"x\" href=\"u\">t</a>\n<p></p>!");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn renaming_a_tag_renames_its_partner_in_one_undo_step() {
    let ctx = egui::Context::default();
    let dir = std::env::temp_dir().join(format!("halo-linked-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.html"), "<div>\n  <br><div>x</div>\n</div>").unwrap();
    let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
    let typing = |text: &str| text.chars().map(|c| Event::Text(c.to_string())).collect::<Vec<_>>();
    for linked in [true, false] {
        let settings = Settings { lsp: false, linked_editing: linked, ..Settings::default() };
        let mut editors = Editors::new();
        editors.open(&dir.join("a.html"));
        editors.finish_loads();
        frame_with(&ctx, &mut editors, vec![], &settings);
        frame_with(&ctx, &mut editors, vec![], &settings);
        editors.groups[0].tabs[0].sels = vec![Sel::new(1, 4)];
        frame_with(&ctx, &mut editors, vec![], &settings);
        for event in typing("span") {
            frame_with(&ctx, &mut editors, vec![event], &settings);
        }
        let renamed = if linked { "<span>\n  <br><div>x</div>\n</span>" } else { "<span>\n  <br><div>x</div>\n</div>" };
        assert_eq!(text(&editors), renamed);
        assert_eq!(editors.groups[0].tabs[0].sels.len(), 1);
        editors.exec(&Command::Undo, &settings, &ctx);
        assert_eq!(text(&editors), "<div>\n  <br><div>x</div>\n</div>");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn finds_by_pattern_inside_a_selection_and_replaces_with_groups() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("a1 b2\nc3 d4\ne5".into())]);
    editors.exec(&Command::Replace, &settings, &ctx);
    editors.find = Find { query: r"([a-z])(\d)".into(), with: "$2$1".into(), regex: true, scope: Some((3, 11)), ..std::mem::take(&mut editors.find) };
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(editors.find.matches, vec![(3, 5), (6, 8), (9, 11)]);
    let click = |editors: &mut Editors, x: f32, y: f32| {
        let pos = pos2(x, y);
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&ctx, editors, vec![Event::PointerMoved(pos)]);
        frame(&ctx, editors, vec![button(true)]);
        frame(&ctx, editors, vec![button(false)]);
    };
    let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
    let replaced = (500..880).step_by(8).any(|x| {
        click(&mut editors, x as f32, TAB_H + 22.0 + 51.0);
        text(&editors) != "a1 b2\nc3 d4\ne5"
    });
    assert!(replaced, "a replace button in the find bar");
    assert!(["a1 2b\nc3 d4\ne5", "a1 2b\n3c 4d\ne5"].contains(&text(&editors).as_str()), "{}", text(&editors));
}

#[test]
fn find_input_recalls_earlier_searches_with_arrows() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    editors.exec(&Command::Find, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    for word in ["alpha", "beta", "alpha"] {
        editors.find.query = word.into();
        frame(&ctx, &mut editors, vec![key(Key::Enter, Default::default())]);
        frame(&ctx, &mut editors, vec![]);
    }
    assert_eq!(editors.find.history, ["beta", "alpha"]);
    let mut recalled = vec![];
    for arrow in [Key::ArrowUp, Key::ArrowUp, Key::ArrowDown, Key::ArrowDown] {
        frame(&ctx, &mut editors, vec![key(arrow, Default::default())]);
        recalled.push(editors.find.query.clone());
    }
    assert_eq!(recalled, ["beta", "beta", "alpha", ""]);
}

#[test]
fn tab_moves_from_the_find_field_to_the_replace_field() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("one foo".into())]);
    editors.exec(&Command::Replace, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    for events in [vec![Event::Text("foo".into())], vec![key(Key::Tab, Default::default())], vec![], vec![Event::Text("bar".into())]] {
        frame(&ctx, &mut editors, events);
    }
    assert_eq!((editors.find.query.as_str(), editors.find.with.as_str()), ("foo", "bar"));
}

#[test]
fn folds_hide_lines_and_carets_step_over_them() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("fn a() {\n    one();\n    two();\n}\nlast".into())]);
    frame(&ctx, &mut editors, vec![key(Key::Home, egui::Modifiers::COMMAND), key(Key::ArrowDown, Default::default())]);
    editors.exec(&Command::Fold, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    let folds = |e: &Editors| e.docs.values().next().unwrap().folds.clone();
    assert_eq!((folds(&editors), editors.status().unwrap().line, editors.groups[0].tabs[0].rows.1.clone()), (vec![(0, 2)], 1, vec![0, 1, 1, 1, 2, 3]));
    frame(&ctx, &mut editors, vec![key(Key::ArrowDown, Default::default())]);
    assert_eq!(editors.status().unwrap().line, 4);
    frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
    assert_eq!(folds(&editors), vec![(0, 2)]);
    editors.exec(&Command::GoTo(2, 1), &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    assert!(folds(&editors).is_empty());
}

#[test]
fn folds_by_level_and_recursively_keeping_nested_state() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("fn a() {\n    if x {\n        one();\n    }\n    if y {\n        two();\n    }\n}\nlast".into())]);
    let folds = |e: &Editors| e.docs.values().next().unwrap().folds.clone();
    let run = |editors: &mut Editors, cmd: Command| {
        editors.exec(&cmd, &settings, &ctx);
        frame(&ctx, editors, vec![]);
        (folds(editors), editors.status().unwrap().line)
    };
    assert_eq!(run(&mut editors, Command::FoldLevel(2)), (vec![(1, 2), (4, 5)], 9));
    assert_eq!(run(&mut editors, Command::GoTo(3, 1)), (vec![(4, 5)], 3));
    assert_eq!(run(&mut editors, Command::FoldRecursively), (vec![(1, 2), (4, 5)], 2));
    assert_eq!(run(&mut editors, Command::GoTo(1, 1)), (vec![(1, 2), (4, 5)], 1));
    assert_eq!(run(&mut editors, Command::FoldRecursively), (vec![(0, 6), (1, 2), (4, 5)], 1));
    assert_eq!(editors.groups[0].tabs[0].rows.1, vec![0, 1, 1, 1, 1, 1, 1, 1, 2, 3]);
    assert_eq!(run(&mut editors, Command::Unfold), (vec![(1, 2), (4, 5)], 1));
    assert_eq!(run(&mut editors, Command::UnfoldRecursively), (vec![], 1));
}

#[test]
fn types_into_a_view_and_survives_split_and_close() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    assert!(editors.has_focus());
    frame(&ctx, &mut editors, vec![Event::Text("fn main() {".into())]);
    let enter = Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    frame(&ctx, &mut editors, vec![enter, Event::Text("x".into())]);
    let text = editors.docs.values().next().unwrap().buf.rope.to_string();
    assert_eq!(text, "fn main() {\n    x");
    let status = editors.status().unwrap();
    assert_eq!((status.line, status.column), (2, 6));
    assert!(editors.any_dirty());

    editors.exec(&Command::SplitEditor, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(editors.groups.len(), 2);
    editors.exec(&Command::Undo, &settings, &ctx);
    editors.exec(&Command::Undo, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    editors.exec(&Command::CloseEditor, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(editors.groups.len(), 1);
    assert_eq!(editors.docs.len(), 1);
}

#[test]
fn tab_gaps_use_the_dragged_width_and_respect_the_pin_boundary() {
    let tabs = [(40.0, true), (85.0, false), (60.0, false)];
    let layout = |hidden, incoming| tab_layout(&tabs, hidden, incoming);
    assert_eq!(layout(Some(1), None), (None, vec![0.0, 40.0, 40.0], 100.0));
    assert_eq!(layout(Some(1), Some((85.0, false, 200.0))), (Some(2), vec![0.0, 40.0, 40.0], 185.0));
    assert_eq!(layout(Some(2), Some((60.0, false, 0.0))), (Some(1), vec![0.0, 100.0, 125.0], 185.0));
    assert_eq!(layout(None, Some((50.0, true, 200.0))), (Some(1), vec![0.0, 90.0, 175.0], 235.0));
    assert_eq!(layout(None, Some((50.0, false, 90.0))), (Some(2), vec![0.0, 40.0, 175.0], 235.0));
    assert_eq!(layout(Some(0), Some((40.0, false, 90.0))), (Some(1), vec![0.0, 0.0, 125.0], 185.0));
    assert_eq!(tab_layout(&[], None, Some((50.0, true, 10.0))), (Some(0), vec![], 50.0));
}

#[test]
fn wrapped_tabs_start_a_new_row_when_the_next_one_does_not_fit() {
    let tabs = [(100.0, false), (100.0, false), (100.0, false)];
    let lefts = [0.0, 100.0, 200.0];
    assert_eq!(tab_rows(&tabs, &lefts, None, 250.0), (vec![(0.0, 0), (100.0, 0), (0.0, 1)], vec![0.0, 200.0]));
    assert_eq!(tab_rows(&tabs, &lefts, None, f32::INFINITY).1.len(), 1);
    assert_eq!(tab_rows(&tabs, &[0.0, 0.0, 100.0], Some(0), 200.0).0, vec![(0.0, 0), (0.0, 0), (100.0, 0)]);
    assert_eq!(tab_rows(&[(300.0, false)], &[0.0], None, 250.0).0, vec![(0.0, 0)]);
}

#[test]
fn wrap_tabs_grows_the_strip_to_more_rows() {
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    let mut settings = Settings::default();
    for _ in 0..12 {
        editors.exec(&Command::NewFile, &settings, &ctx);
    }
    let strip = |ctx: &egui::Context| ctx.read_response(Id::new(("editor_strip", 0usize))).unwrap().rect.height();
    frame_with(&ctx, &mut editors, vec![], &settings);
    assert_eq!(strip(&ctx), TAB_H);
    settings.wrap_tabs = true;
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    assert!(strip(&ctx) >= 2.0 * TAB_H, "{}", strip(&ctx));
}

fn tab_button(pos: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton { pos, button, pressed, modifiers: Default::default() }
}

#[test]
fn drags_tabs_between_strips_and_cancels_over_the_body() {
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    let settings = Settings::default();
    for _ in 0..3 {
        editors.exec(&Command::NewFile, &settings, &ctx);
    }
    editors.exec(&Command::SplitEditor, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    let tab_rect = |g: usize, doc: u64| ctx.read_response(Id::new(("editor_tab", g, doc))).unwrap().rect;
    let start = tab_rect(0, 1).center();
    let target = tab_rect(1, 3);
    let end = target.left_center() + vec2(5.0, 0.0);
    let primary = |pos, pressed| tab_button(pos, PointerButton::Primary, pressed);
    frame(&ctx, &mut editors, vec![Event::PointerMoved(start), primary(start, true)]);
    frame(&ctx, &mut editors, vec![Event::PointerMoved(end)]);
    frame(&ctx, &mut editors, vec![]);
    assert!(editors.drag.is_some());
    assert!(matches!(editors.drop, Some(DropAt::Tab(1, 0))));
    let sliding = tab_rect(1, 3).left();
    for _ in 0..12 {
        frame(&ctx, &mut editors, vec![]);
    }
    assert!(tab_rect(1, 3).left() > sliding);
    assert!((tab_rect(1, 3).left() - target.left() - editors.drag.as_ref().unwrap().face.width()).abs() < 1.0);
    let body = pos2(end.x, 250.0);
    frame(&ctx, &mut editors, vec![Event::PointerMoved(body)]);
    assert!(matches!(editors.drop, Some(DropAt::Split(1, layout::Dir::Left))));
    frame(&ctx, &mut editors, vec![key(Key::Escape, Default::default())]);
    frame(&ctx, &mut editors, vec![primary(body, false)]);
    assert!(editors.drag.is_none());
    assert_eq!(editors.groups.len(), 2);
    assert_eq!(editors.groups[0].tabs[0].doc, 1);

    frame(&ctx, &mut editors, vec![Event::PointerMoved(start), primary(start, true)]);
    frame(&ctx, &mut editors, vec![Event::PointerMoved(end)]);
    frame(&ctx, &mut editors, vec![primary(end, false)]);
    assert!(editors.drag.is_none());
    assert_eq!(editors.groups[1].tabs.iter().map(|t| t.doc).collect::<Vec<_>>(), [1, 3]);
    assert_eq!((editors.active, editors.groups[1].active), (1, 0));
}

#[test]
fn tab_clicks_select_and_close_without_dragging() {
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    for _ in 0..3 {
        editors.exec(&Command::NewFile, &Settings::default(), &ctx);
    }
    frame(&ctx, &mut editors, vec![]);
    let rect = |doc: u64| ctx.read_response(Id::new(("editor_tab", 0usize, doc))).unwrap().rect;
    let click = |editors: &mut Editors, pos, button| {
        frame(&ctx, editors, vec![Event::PointerMoved(pos), tab_button(pos, button, true)]);
        frame(&ctx, editors, vec![tab_button(pos, button, false)]);
        frame(&ctx, editors, vec![]);
    };
    click(&mut editors, rect(1).center(), PointerButton::Primary);
    assert_eq!(editors.groups[0].active, 0);
    assert!(editors.drag.is_none());
    click(&mut editors, rect(2).center(), PointerButton::Middle);
    assert_eq!(editors.groups[0].tabs.len(), 2);
    click(&mut editors, TabFace::close_rect(rect(1).translate(vec2(rect(1).width(), 0.0))).center(), PointerButton::Primary);
    assert_eq!(editors.groups[0].tabs.len(), 1);
    assert_eq!(editors.groups[0].tabs[0].doc, 1);
}

#[test]
fn moves_pins_and_splits_tabs() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    for _ in 0..3 {
        editors.exec(&Command::NewFile, &settings, &ctx);
    }
    let docs = |e: &Editors, g: usize| e.groups[g].tabs.iter().map(|t| t.doc).collect::<Vec<_>>();
    editors.drop_tab((0, 0), DropAt::Tab(0, 3));
    assert_eq!((docs(&editors, 0), editors.groups[0].active), (vec![2, 3, 1], 2));

    editors.groups[0].tabs[2].pinned = true;
    editors.place_tab((0, 2), 0, usize::MAX);
    assert_eq!(docs(&editors, 0), vec![1, 2, 3]);
    editors.drop_tab((0, 0), DropAt::Tab(0, 3));
    editors.drop_tab((0, 2), DropAt::Tab(0, 0));
    assert_eq!(docs(&editors, 0), vec![1, 3, 2]);
    editors.groups[0].active = 0;
    editors.exec(&Command::CloseEditor, &settings, &ctx);
    assert_eq!(docs(&editors, 0).len(), 3);

    editors.drop_tab((0, 2), DropAt::Split(0, layout::Dir::Left));
    assert_eq!((docs(&editors, 1), docs(&editors, 0), editors.active), (vec![2], vec![1, 3], 1));
    assert_eq!(editors.grid.wins[0].node.leaves(), vec![1, 0]);
    editors.drop_tab((1, 0), DropAt::Tab(0, 1));
    frame(&ctx, &mut editors, vec![]);
    assert_eq!((editors.groups.len(), docs(&editors, 0)), (1, vec![1, 2, 3]));
}

#[test]
fn opens_read_only_diff_tabs_and_reuses_them() {
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    let diff = Some(Path::new("changes.diff"));
    editors.open_text("a.txt (changes)", "@@ -1 +1 @@\r\n-one\r\n+two\r\n", diff);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
    editors.open_text("a.txt (changes)", "", diff);
    frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
    assert_eq!(editors.docs.len(), 1);
    assert_eq!(editors.groups[0].tabs.len(), 1);
    assert_eq!(editors.docs.values().next().unwrap().buf.rope.to_string(), "No differences.\n");
    assert_eq!(editors.status().unwrap().language, "Diff");
    assert!(!editors.any_dirty());
}

#[test]
fn shows_debug_text_views_and_refreshes_them_in_place() {
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    editors.show_text("Disassembly", "a\n", Some(0), false);
    assert!(editors.docs.is_empty() && editors.text_view("Disassembly").is_none());
    editors.show_text("Disassembly", "Loading\n", None, true);
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(editors.text_view("Disassembly"), Some(true));
    editors.open_untitled("other");
    editors.show_text("Disassembly", "  0x1  nop\n  0x2  ret\n  0x3  int3\n", Some(1), false);
    assert_eq!((editors.groups[0].tabs.len(), editors.text_view("Disassembly")), (2, Some(false)));
    let id = editors.text_doc("Disassembly").unwrap();
    let tab = editors.groups[0].tabs.iter().find(|t| t.doc == id).unwrap();
    assert_eq!((tab.sels[0].head, tab.reveal), (11, Some(11)));
    assert!(editors.docs[&id].buf.read_only && editors.docs[&id].buf.rope.to_string().ends_with("int3\n"));
    editors.marks.band = Some(("Disassembly".into(), 1));
    editors.show_text("Disassembly", "x\n", None, true);
    frame(&ctx, &mut editors, vec![Event::Text("y".into())]);
    assert_eq!(editors.docs[&id].buf.rope.to_string(), "x\n");
    assert!(editors.groups[0].tabs.iter().find(|t| t.doc == id).unwrap().sels[0].head <= 2);
}

#[test]
fn accepts_a_conflict_side_from_the_bar() {
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &Settings::default(), &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other\nend\n".into())]);
    frame(&ctx, &mut editors, vec![]);
    let click = |editors: &mut Editors, x: f32| {
        let pos = pos2(x, 585.0);
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&ctx, editors, vec![Event::PointerMoved(pos)]);
        frame(&ctx, editors, vec![button(true)]);
        frame(&ctx, editors, vec![button(false)]);
    };
    let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
    let resolved = (60..500).step_by(10).any(|x| {
        click(&mut editors, x as f32);
        !text(&editors).contains("<<<<<<<")
    });
    assert!(resolved, "an accept button in the conflict bar");
    assert_eq!(text(&editors), "ours\nend\n");
}

#[test]
fn draws_lens_rows_and_inlay_hints_and_maps_clicks_through_them() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("fn a() {}
fn b() {}
".into())]);
    let symbol = |name: &str, line| lsp::Symbol { name: name.into(), kind: 12, line, col: 3, end_line: line, depth: 0, container: String::new(), path: None };
    let place = lsp::Location { path: "x.rs".into(), start: (0, 0), end: (0, 1), label: String::new() };
    let lang = &mut editors.docs.values_mut().next().unwrap().lang;
    lang.attached = true;
    lang.symbols = vec![symbol("a", 0), symbol("b", 1)];
    lang.lens = (0..2).map(|at| intel::Lens { id: at as u64, symbol: lang.symbols[at].clone(), refs: Some(vec![place.clone()]), impls: None, asked: true, held: false }).collect();
    lang.hints = vec![lsp::Hint { line: 1, col: 2, pos: 0, label: ": T".into() }];
    lang.tokens.insert(1, vec![(3, 1, 2)]);
    frame(&ctx, &mut editors, vec![]);

    let font = FontId::monospace(settings.font_size);
    let small = FontId::monospace((settings.font_size * 0.9).round());
    let (char_w, hint_w, row_h) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.glyph_width(&small, 'm'), f.row_height(&font)));
    let line_h = (row_h * 1.25).round();
    let top = TAB_H + 22.0;
    let text_x = 8.0 * char_w + 6.0;
    let click = |editors: &mut Editors, pos: Pos2| {
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        frame(&ctx, editors, vec![Event::PointerMoved(pos)]);
        frame(&ctx, editors, vec![button(true)]);
        frame(&ctx, editors, vec![button(false)]);
    };
    click(&mut editors, pos2(text_x + 3.0 * char_w + 3.0 * hint_w + 1.0, top + 3.5 * line_h));
    frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
    let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
    assert_eq!(text(&editors), "fn a() {}
fn xb() {}
");
    assert_eq!(editors.docs.values().next().unwrap().lang.hints.len(), 0);

    click(&mut editors, pos2(text_x + 4.0, top + 2.5 * line_h));
    frame(&ctx, &mut editors, vec![]);
    let peek = editors.intel.peek.as_ref().expect("a click on the lens opens the peek list");
    assert_eq!((peek.doc, peek.pos), (1, 13));
    assert_eq!(text(&editors), "fn a() {}
fn xb() {}
");
    let escape = Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
    frame(&ctx, &mut editors, vec![escape]);
    assert!(editors.intel.peek.is_none());
}

#[test]
fn inlay_hints_stay_beside_their_code_while_typing_and_wait_for_the_caret_to_leave() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("let a = f(1);\nlet b = 2;".into())]);
    let hint = |line, col, label: &str| lsp::Hint { line, col, pos: 0, label: label.into() };
    let reply = |editors: &mut Editors, hints: Vec<lsp::Hint>| {
        let typing = editors.typing_at(1);
        let doc = editors.docs.get_mut(&1).unwrap();
        doc.lang.take_hints(&doc.buf, hints, typing);
    };
    let shown = |editors: &Editors| editors.docs[&1].lang.hints.iter().map(|h| (h.line, h.col, h.label.clone())).collect::<Vec<_>>();
    let at = |line, col, label: &str| (line, col, label.to_owned());
    editors.docs.get_mut(&1).unwrap().buf.edited = None;
    reply(&mut editors, vec![hint(0, 5, ": i32"), hint(0, 10, "x: "), hint(1, 5, ": i32")]);

    editors.groups[0].tabs[0].sels = vec![Sel::caret(10)];
    frame(&ctx, &mut editors, vec![Event::Text("9".into())]);
    assert_eq!(shown(&editors), [at(0, 5, ": i32"), at(0, 10, "x: "), at(1, 5, ": i32")]);
    editors.groups[0].tabs[0].sels = vec![Sel::caret(5)];
    frame(&ctx, &mut editors, vec![Event::Text("b".into())]);
    assert_eq!(shown(&editors), [at(0, 6, ": i32"), at(0, 11, "x: "), at(1, 5, ": i32")]);
    frame(&ctx, &mut editors, vec![key(Key::Enter, Default::default())]);
    assert_eq!(shown(&editors), [at(0, 6, ": i32"), at(1, 5, "x: "), at(2, 5, ": i32")]);

    reply(&mut editors, vec![hint(2, 5, ": u8")]);
    editors.exec(&Command::GoTo(3, 11), &settings, &ctx);
    frame(&ctx, &mut editors, vec![Event::Text("0".into())]);
    reply(&mut editors, vec![hint(0, 6, ": T"), hint(2, 3, "new")]);
    assert_eq!(shown(&editors), [at(0, 6, ": T"), at(2, 5, ": u8")], "the line being typed keeps its hints");
    assert_eq!(editors.docs[&1].lang.hints_held, Some(2));
    editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(editors.docs[&1].lang.hints_held, None);
    reply(&mut editors, vec![hint(2, 3, "new")]);
    assert_eq!(shown(&editors), [at(2, 3, "new")]);
}

#[test]
fn typing_and_late_lens_rows_leave_the_caret_line_where_it_is() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste((0..200).map(|n| format!("line {n}\n")).collect())]);
    editors.exec(&Command::GoTo(101, 1), &settings, &ctx);
    let rest = |editors: &mut Editors| (0..40).for_each(|_| frame(&ctx, editors, vec![]));
    rest(&mut editors);
    let row_h = ctx.fonts_mut(|f| f.row_height(&FontId::monospace(settings.font_size)));
    let line_h = (row_h * 1.25).round();
    let offset = |editors: &Editors| editors.groups[0].tabs[0].anchor.3;
    let last = |editors: &Editors| ((offset(editors) + 600.0 - TAB_H - 22.0) / line_h) as usize - 1;

    for line in [last(&editors), (offset(&editors) / line_h).ceil() as usize + editors.groups[0].tabs[0].stuck] {
        let before = offset(&editors);
        let start = editors.docs[&1].buf.line_start(line);
        editors.groups[0].tabs[0].sels = vec![Sel::caret(start)];
        frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
        rest(&mut editors);
        assert_eq!(offset(&editors), before, "typing in visible line {line} does not scroll");
    }

    let before = offset(&editors);
    let caret = editors.docs[&1].buf.line_of(editors.groups[0].tabs[0].sels[0].head);
    let lens = |line| (lsp::CodeLens { line, title: "Run".into(), command: String::new(), args: serde_json::Value::Null, raw: serde_json::Value::Null }, true);
    let lang = &mut editors.docs.get_mut(&1).unwrap().lang;
    (lang.attached, lang.code_lens) = (true, vec![lens(3), lens(caret), lens(caret + 1)]);
    rest(&mut editors);
    assert_eq!(offset(&editors), before + 2.0 * line_h);
    editors.docs.get_mut(&1).unwrap().lang.code_lens.clear();
    rest(&mut editors);
    assert_eq!(offset(&editors), before);
}

#[test]
fn multi_press_drags_extend_by_word_and_by_line() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("alpha beta gamma\nsecond line here\nthird\n".into())]);
    frame(&ctx, &mut editors, vec![]);
    let font = FontId::monospace(settings.font_size);
    let (char_w, row_h) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
    let line_h = (row_h * 1.25).round();
    let at = |col: f32, line: f32| pos2(8.0 * char_w + 6.0 + col * char_w, TAB_H + 22.0 + (line + 0.5) * line_h);
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let sel = |e: &Editors| (e.groups[0].tabs[0].sels.len(), e.groups[0].tabs[0].sels[0].anchor, e.groups[0].tabs[0].sels[0].head);
    let presses = |editors: &mut Editors, from: Pos2, count: usize, to: Option<Pos2>| {
        frame(&ctx, editors, vec![Event::PointerMoved(from)]);
        for i in 0..count {
            frame(&ctx, editors, vec![button(from, true)]);
            if i + 1 < count {
                frame(&ctx, editors, vec![button(from, false)]);
            }
        }
        let mid = sel(editors);
        if let Some(to) = to {
            frame(&ctx, editors, vec![Event::PointerMoved(to)]);
            frame(&ctx, editors, vec![]);
        }
        frame(&ctx, editors, vec![button(to.unwrap_or(from), false)]);
        for _ in 0..30 {
            frame(&ctx, editors, vec![]);
        }
        mid
    };
    assert_eq!(presses(&mut editors, at(8.5, 0.0), 2, Some(at(13.5, 0.0))), (1, 6, 10));
    assert_eq!(sel(&editors), (1, 6, 16));
    presses(&mut editors, at(13.5, 0.0), 2, Some(at(2.5, 0.0)));
    assert_eq!(sel(&editors), (1, 16, 0));
    presses(&mut editors, at(8.5, 0.0), 2, None);
    assert_eq!(sel(&editors), (1, 6, 10));
    assert_eq!(presses(&mut editors, at(3.5, 1.0), 3, Some(at(1.5, 0.0))), (1, 17, 34));
    assert_eq!(sel(&editors), (1, 34, 0));
    presses(&mut editors, at(3.5, 1.0), 3, None);
    assert_eq!(sel(&editors), (1, 17, 34));
}

#[test]
fn the_wheel_scrolls_during_a_selection_drag_and_extends_it() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste((0..200).map(|n| format!("line {n}\n")).collect())]);
    editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
    for _ in 0..4 {
        frame(&ctx, &mut editors, vec![]);
    }
    let font = FontId::monospace(settings.font_size);
    let (char_w, row_h) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
    let line_h = (row_h * 1.25).round();
    let at = |col: f32, line: f32| pos2(8.0 * char_w + 6.0 + col * char_w, TAB_H + 22.0 + (line + 0.5) * line_h);
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let (from, to) = (at(0.0, 1.0), at(3.0, 4.0));
    frame(&ctx, &mut editors, vec![Event::PointerMoved(from), button(from, true)]);
    let start = editors.groups[0].tabs[0].sels[0].anchor;
    frame(&ctx, &mut editors, vec![Event::PointerMoved(to)]);
    let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -150.0), phase: egui::TouchPhase::Move, modifiers: Default::default() };
    for _ in 0..8 {
        frame(&ctx, &mut editors, vec![wheel.clone()]);
    }
    for _ in 0..30 {
        frame(&ctx, &mut editors, vec![]);
    }
    frame(&ctx, &mut editors, vec![button(to, false)]);
    let (anchor, head) = editors.with_active(|buf, tab| (tab.sels[0].anchor, buf.line_of(tab.sels[0].head) - buf.line_of(start))).unwrap();
    assert_eq!(anchor, start);
    assert!(head > 10, "{head}");
}

#[test]
fn gutter_clicks_toggle_breakpoints_that_follow_edits() {
    let path = std::env::temp_dir().join(format!("halo-breakpoint-test-{}.txt", std::process::id()));
    std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.open(&path);
    editors.finish_loads();
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    let row_h = ctx.fonts_mut(|f| f.row_height(&FontId::monospace(settings.font_size)));
    let pos = pos2(5.0, TAB_H + 22.0 + 1.5 * (row_h * 1.25).round());
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&ctx, &mut editors, vec![Event::PointerMoved(pos)]);
    frame(&ctx, &mut editors, vec![button(true)]);
    frame(&ctx, &mut editors, vec![button(false)]);
    let lines = |e: &Editors| e.marks.of(&path).iter().map(|b| b.line).collect::<Vec<_>>();
    assert_eq!(lines(&editors), [1]);
    assert_eq!(editors.docs.values().next().unwrap().buf.rope.to_string(), "one\ntwo\nthree\n");
    editors.exec(&Command::GoTo(3, 1), &settings, &ctx);
    editors.exec(&Command::ToggleBreakpoint, &settings, &ctx);
    assert_eq!(lines(&editors), [1, 2]);
    editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
    frame(&ctx, &mut editors, vec![key(Key::Enter, Default::default())]);
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(lines(&editors), [2, 3]);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn bookmarks_follow_edits_and_jump_labels_move_the_caret() {
    let path = std::env::temp_dir().join(format!("halo-bookmark-test-{}.txt", std::process::id()));
    std::fs::write(&path, "one two\nthree four\n").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.open(&path);
    editors.finish_loads();
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    editors.exec(&Command::GoTo(2, 1), &settings, &ctx);
    editors.exec(&Command::ToggleBookmark, &settings, &ctx);
    editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
    frame(&ctx, &mut editors, vec![key(Key::Enter, Default::default())]);
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(editors.bookmarks.lines(&path), [2]);
    editors.exec(&Command::NextBookmark, &settings, &ctx);
    let head = |e: &Editors| e.groups[0].tabs[0].sels[0].head;
    assert_eq!(head(&editors), 9);
    editors.exec(&Command::JumpToVisible, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Text("a".into())]);
    frame(&ctx, &mut editors, vec![Event::Text("f".into())]);
    assert_eq!((head(&editors), editors.jump.is_none()), (15, true));
    assert_eq!(editors.docs.values().next().unwrap().buf.rope.to_string(), "\none two\nthree four\n");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn gutter_test_glyphs_run_tests_and_coverage_drops_on_edit() {
    use crate::test_parse::{Kind, State};
    let path = std::env::temp_dir().join(format!("halo-test-glyph-{}.txt", std::process::id()));
    std::fs::write(&path, "one
two
three
").unwrap();
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.open(&path);
    editors.finish_loads();
    let marks = crate::testing::FileMarks { tests: vec![(1, State::Passed, Kind::Rust, "t".into())], failures: vec![(2, "boom".into())], coverage: Some([(0, 1)].into()) };
    editors.tests.put(&path, marks);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    let row_h = ctx.fonts_mut(|f| f.row_height(&FontId::monospace(settings.font_size)));
    let pos = pos2(5.0, TAB_H + 22.0 + 1.5 * (row_h * 1.25).round());
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&ctx, &mut editors, vec![Event::PointerMoved(pos)]);
    frame(&ctx, &mut editors, vec![button(true)]);
    frame(&ctx, &mut editors, vec![button(false)]);
    assert_eq!(editors.tests.clicked.take(), Some((Kind::Rust, "t".into(), false)));
    assert!(editors.marks.of(&path).is_empty());
    frame(&ctx, &mut editors, vec![key(Key::Enter, Default::default())]);
    frame(&ctx, &mut editors, vec![]);
    let file = editors.tests.of(&path).unwrap();
    assert_eq!((file.tests[0].0, file.failures.len(), file.coverage.is_none()), (2, 0, true));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn watching_reloads_only_files_whose_disk_time_changed() {
    let path = std::env::temp_dir().join(format!("halo-watch-test-{}.txt", std::process::id()));
    std::fs::write(&path, "one
").unwrap();
    let mut editors = Editors::new();
    editors.open(&path);
    editors.finish_loads();
    assert!(!editors.reload(false));
    std::fs::write(&path, "two
").unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(60);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
    assert!(editors.reload(false));
    assert_eq!(editors.docs.values().next().unwrap().buf.rope.to_string(), "two
");
    assert!(!editors.reload(false));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn reloads_clean_documents_changed_on_disk() {
    let path = std::env::temp_dir().join(format!("halo-reload-test-{}.txt", std::process::id()));
    std::fs::write(&path, "one\ntwo\nthree\n").unwrap();
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    editors.open(&path);
    editors.finish_loads();
    let end = Event::Key { key: Key::End, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![end]);
    std::fs::write(&path, "1\n").unwrap();
    editors.reload_clean();
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
    let text = |e: &Editors| e.docs.values().next().unwrap().buf.rope.to_string();
    assert_eq!(text(&editors), "1\nx");

    std::fs::write(&path, "other\n").unwrap();
    editors.reload_clean();
    assert_eq!(text(&editors), "1\nx");
    editors.docs.values_mut().for_each(|d| {
        d.buf.mark_clean();
        d.folds = vec![(0, 40)];
    });
    editors.reload_clean();
    assert_eq!((text(&editors).as_str(), editors.docs.values().all(|d| d.folds.is_empty())), ("other\n", true));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn auto_save_waits_for_the_delay_and_editing_settings_apply() {
    let path = std::env::temp_dir().join(format!("halo-autosave-test-{}.txt", std::process::id()));
    std::fs::write(&path, "a").unwrap();
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    editors.open(&path);
    editors.finish_loads();
    assert!(!editors.auto_save_due(100.0, 1.0));
    editors.docs.values_mut().for_each(|d| d.buf.mark_dirty());
    editors.last_input = 10.0;
    assert!(!editors.auto_save_due(10.5, 1.0) && !editors.auto_save_due(12.5, 3.0));
    assert!(editors.auto_save_due(13.5, 3.0));
    assert!(!editors.auto_save_due(14.0, 3.0));
    let _ = std::fs::remove_file(&path);
    let indented = std::env::temp_dir().join(format!("halo-indent-test-{}.rs", std::process::id()));
    std::fs::write(&indented, "a\n  b\n    c\n").unwrap();
    for detect in [true, false] {
        let mut editors = Editors::new();
        editors.config.detect_indentation = detect;
        editors.open(&indented);
        editors.finish_loads();
        assert_eq!(editors.docs.values().next().unwrap().buf.indent.is_some(), detect);
    }
    let _ = std::fs::remove_file(&indented);

    let settings = Settings { auto_close: false, auto_close_quotes: true, eol: "\n".into(), ..Settings::default() };
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![], &settings);
    frame_with(&ctx, &mut editors, vec![Event::Text("(".into()), Event::Text("\"".into())], &settings);
    let doc = editors.docs.values().next().unwrap();
    assert_eq!((doc.buf.rope.to_string().as_str(), doc.buf.crlf), ("(\"\"", false));
}

#[test]
fn maps_rows_through_a_peek_zone_lens_rows_and_folds() {
    let buf = Document::from_text("a\nb\nc\nd\ne\nf\n", "t".into());
    let (folds, lens, zone) = ([(3, 4)], [(2, 0), (5, 1)], [(2, 3)]);
    let starts = build_rows(&buf, None, &folds, &lens, &zone);
    assert_eq!(starts, vec![0, 1, 5, 7, 8, 8, 10, 11]);
    for line in (0..7).filter(|l| *l != 4) {
        let top = starts[line] as usize + lens_row(&starts, &lens, line).is_some() as usize;
        assert_eq!(locate_row(&starts, &lens, top), (line, None, 0), "line {line}");
    }
    assert_eq!((locate_row(&starts, &lens, 5), locate_row(&starts, &lens, 8)), ((2, Some(0), 0), (5, Some(1), 0)));
    assert_eq!((2..5).map(|row| locate_row(&starts, &lens, row)).collect::<Vec<_>>(), vec![(1, None, 1), (1, None, 2), (1, None, 3)]);
    assert!((0..11).all(|row| locate_row(&starts, &lens, row).0 != 4));
    assert_eq!(lens_row(&starts, &lens, 4), None);
}

#[test]
fn a_peek_pushes_the_lines_below_it_down_and_escape_brings_them_back() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("alpha\nbeta\ngamma\ndelta\n".into())]);
    let drawn = |editors: &mut Editors, events: Vec<Event>| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &Theme::dark(), &settings, &Git::new(), &mut vec![]));
        out.textures_delta.clear();
        fn find(shape: &egui::Shape) -> Option<f32> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == "gamma" => Some(text.pos.y),
                egui::Shape::Vec(list) => list.iter().find_map(find),
                _ => None,
            }
        }
        out.shapes.iter().find_map(|clipped| find(&clipped.shape)).expect("the line after the peek is drawn")
    };
    let before = drawn(&mut editors, vec![]);
    let place = lsp::Location { path: "x.rs".into(), start: (0, 0), end: (0, 1), label: String::new() };
    editors.intel.queued.push(Queued::Peek(1, 7, "References", vec![place]));
    drawn(&mut editors, vec![]);
    let row_h = ctx.fonts_mut(|f| f.row_height(&FontId::monospace(settings.font_size)));
    let pushed = drawn(&mut editors, vec![]);
    assert!(pushed >= before + 4.0 * (row_h * 1.25).round(), "{before} -> {pushed}");
    assert_eq!(drawn(&mut editors, vec![key(Key::ArrowDown, Default::default())]), pushed);
    assert_eq!(editors.with_active(|_, tab| tab.sels.iter().map(|s| (s.anchor, s.head)).collect::<Vec<_>>()).unwrap(), vec![(23, 23)]);
    drawn(&mut editors, vec![key(Key::Escape, Default::default())]);
    assert!(editors.intel.peek.is_none());
    assert_eq!(drawn(&mut editors, vec![]), before);
}

#[test]
fn pointer_and_wheel_in_a_references_peek_select_and_open_results() {
    let ctx = egui::Context::default();
    let mut editors = Editors::new();
    let path = std::env::temp_dir().join(format!("halo-peek-{}.txt", std::process::id()));
    std::fs::write(&path, (0..80).map(|n| format!("reference {n}\n")).collect::<String>()).unwrap();
    editors.open(&path);
    editors.finish_loads();
    frame(&ctx, &mut editors, vec![]);
    let places = (0..80).map(|n| lsp::Location { path: path.clone(), start: (n, 0), end: (n, 1), label: String::new() }).collect();
    let over_list = pos2(650.0, 140.0);
    frame(&ctx, &mut editors, vec![Event::PointerMoved(over_list)]);
    editors.intel.queued.push(Queued::Peek(1, 3, "References", places));
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    let peek = ctx.read_response(Id::new(("peek", 1u64))).unwrap().rect;
    let preview = ctx.read_response(Id::new(("peek_preview", 1u64))).unwrap().rect;
    let row = pos2(peek.right() - 38.0, preview.top() + 33.0);
    let wheel = || Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -64.0), phase: egui::TouchPhase::Move, modifiers: Default::default() };
    frame(&ctx, &mut editors, vec![Event::PointerMoved(preview.center()), wheel()]);
    frame(&ctx, &mut editors, vec![Event::PointerMoved(row), wheel()]);
    let button = |pressed| Event::PointerButton { pos: row, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(&ctx, &mut editors, vec![button(true)]);
    frame(&ctx, &mut editors, vec![button(false)]);
    assert!(editors.intel.peek.is_some());
    frame(&ctx, &mut editors, vec![button(true)]);
    frame(&ctx, &mut editors, vec![button(false)]);
    frame(&ctx, &mut editors, vec![]);
    assert!(editors.intel.peek.is_none());
    assert!(editors.with_active(|buf, tab| buf.line_of(tab.sels[0].head)).unwrap() > 0);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_peek_zone_follows_edits_above_it_and_closes_when_its_line_is_deleted() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let mut editors = Editors::new();
    editors.exec(&Command::NewFile, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Paste("zero\none\ntwo\nthree\n".into())]);
    let place = lsp::Location { path: "x.rs".into(), start: (0, 0), end: (0, 1), label: String::new() };
    editors.intel.queued.push(Queued::Peek(1, 5, "References", vec![place]));
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![]);
    let zone_after = |e: &mut Editors| e.with_active(|_, tab| tab.rows.1.windows(2).position(|w| w[1] - w[0] > 1)).flatten();
    assert_eq!(zone_after(&mut editors), Some(1));

    editors.with_active(|buf, tab| buf.apply(&mut tab.sels, vec![(0, 0, "new\n".into())], Kind::Other, After::Map));
    frame(&ctx, &mut editors, vec![]);
    assert_eq!((zone_after(&mut editors), editors.intel.peek.as_ref().map(|p| p.pos)), (Some(2), Some(9)));
    editors.with_active(|buf, tab| buf.apply(&mut tab.sels, vec![(13, 13, "x".into())], Kind::Other, After::Map));
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(zone_after(&mut editors), Some(2));

    editors.with_active(|buf, tab| buf.apply(&mut tab.sels, vec![(9, 13, String::new())], Kind::Other, After::Map));
    frame(&ctx, &mut editors, vec![]);
    assert!(editors.intel.peek.is_none());
    assert_eq!(zone_after(&mut editors), None);
}

#[test]
fn a_place_from_a_language_server_counts_utf16_units() {
    let (ctx, settings) = (egui::Context::default(), crate::settings::Settings::default());
    let path = std::env::temp_dir().join(format!("halo-utf16-{}.txt", std::process::id()));
    std::fs::write(&path, "one\n😀 = bad\n").unwrap();
    let mut editors = Editors::new();
    editors.open(&path);
    for _ in 0..2 {
        assert!(editors.exec(&Command::GoToUtf16(2, 6), &settings, &ctx));
        let id = editors.active_tab().map(|(g, t)| editors.groups[g].tabs[t].doc).unwrap();
        editors.load_now(id);
        let (g, t) = editors.active_tab().unwrap();
        assert_eq!(editors.groups[g].tabs[t].sels[0].head, 4 + 4);
    }
    let _ = std::fs::remove_file(path);
}
