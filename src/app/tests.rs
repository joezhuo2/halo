#[derive(Default)]
struct Saved(std::collections::HashMap<String, String>);

impl eframe::Storage for Saved {
    fn get_string(&self, key: &str) -> Option<String> { self.0.get(key).cloned() }
    fn set_string(&mut self, key: &str, value: String) { self.0.insert(key.into(), value); }
    fn remove_string(&mut self, key: &str) { self.0.remove(key); }
    fn flush(&mut self) {}
}

#[test]
fn a_half_finished_scroll_is_not_saved_for_the_next_start() {
    use eframe::{Storage, egui};
    let ctx = egui::Context::default();
    for frame in 0..3 {
        let input = egui::RawInput { time: Some(100.0 + frame as f64 * 0.01), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            egui::ScrollArea::vertical().max_height(50.0).show(ui, |ui| {
                ui.allocate_space(egui::vec2(10.0, 5000.0));
                let last = ui.label("last");
                if frame == 1 { last.scroll_to_me(None); }
            });
        });
        out.textures_delta.clear();
    }
    let mut storage = Saved::default();
    ctx.memory(|m| eframe::set_value(&mut storage, super::EGUI_MEMORY, m));
    let text = storage.get_string(super::EGUI_MEMORY).unwrap();
    assert!(text.contains(super::SCROLLING), "egui names its saved scroll animation differently now");
    storage.set_string(super::EGUI_MEMORY, super::settled(&text));
    assert!(!storage.get_string(super::EGUI_MEMORY).unwrap().contains("animation_time_span"));
    assert!(eframe::get_value::<egui::Memory>(&storage, super::EGUI_MEMORY).is_some());
}

#[test]
fn sorts_outline_siblings_inside_their_parents() {
    let symbol = |name: &str, kind, depth| crate::lsp::Symbol { name: name.into(), kind, line: 0, col: 0, end_line: 0, depth, container: String::new(), path: None };
    let symbols = [symbol("Zed", 23, 0), symbol("run", 6, 1), symbol("Alpha", 8, 1), symbol("beta", 12, 0), symbol("Ace", 5, 0)];
    assert_eq!(super::outline::outline_order(&symbols, 0), [0, 1, 2, 3, 4]);
    assert_eq!(super::outline::outline_order(&symbols, 1), [4, 3, 0, 2, 1]);
    assert_eq!(super::outline::outline_order(&symbols, 2), [4, 3, 0, 1, 2]);
}

#[test]
fn auto_save_follows_the_mode() {
    let save = |mode: &str, was, now| super::auto_save(mode, || true, was, now);
    assert!(save("afterDelay", (true, true), (true, true)));
    assert!(!super::auto_save("afterDelay", || false, (true, true), (true, true)));
    assert!(save("onFocusChange", (true, true), (false, true)) && save("onFocusChange", (true, true), (false, false)));
    assert!(!save("onFocusChange", (false, true), (false, true)) && !save("onFocusChange", (true, true), (true, true)));
    assert!(save("onWindowChange", (true, true), (true, false)) && !save("onWindowChange", (true, true), (false, true)));
    assert!(!save("off", (true, true), (false, false)));
}

#[test]
fn startup_restore_waits_for_the_window_and_keeps_the_session() {
    use eframe::egui::{self, Rect, pos2, vec2};
    let files = vec![std::path::PathBuf::from("a.txt"), std::path::PathBuf::from("b.txt")];
    let ctx = egui::Context::default();
    let session = crate::settings::Session { files: files.clone(), ..Default::default() };
    let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), session);
    let (tx, loaded) = std::sync::mpsc::channel();
    let cmds = vec![crate::command::Command::ToggleAi];
    app.startup = Some(super::Startup { arg: None, restore: true, args: Default::default(), cmds, tabs: true, loaded });
    let run = |app: &mut super::Halo| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), ..Default::default() };
        ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
    };
    (0..3).for_each(|_| run(&mut app));
    assert!(app.startup.is_some(), "still loading in the background");
    drop(tx);
    app.reveal_at = Some(u64::MAX);
    (0..3).for_each(|_| run(&mut app));
    assert!(app.startup.is_some() && app.editors.is_empty() && !app.session.ai, "loaded but the window is not shown yet");
    app.save_session();
    assert_eq!(app.session.files, files);
    assert_eq!(app.session.grid, None);
}

#[test]
fn switching_and_restarting_restores_each_folders_editors_and_explorer() {
    use crate::settings::{Session, Settings};
    use eframe::egui;
    let base = std::env::temp_dir().join(format!("halo-folder-state-{}", std::process::id()));
    let a = base.join("a");
    let b = base.join("b");
    let nested = a.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let [first, second, other] = [a.join("first.txt"), nested.join("second.txt"), b.join("other.txt")];
    for path in [&first, &second, &other] { std::fs::write(path, "hello").unwrap(); }

    let ctx = egui::Context::default();
    let mut app = super::Halo::build(&ctx, Settings::default(), Session::default());
    app.set_folder(Some(a.clone()), &ctx);
    app.editors.restore_pins(&[(0, first.clone())]);
    app.editors.open_kept(&second);
    app.editors.open_kept(&first);
    let tree = serde_json::from_value(serde_json::json!({
        "expanded": [&nested], "flipped": [], "cursor": &second, "collapsed": false, "open_editors": false
    })).unwrap();
    app.explorer.restore_tree(&tree, Some(first.clone()));
    app.set_folder(Some(b.clone()), &ctx);
    assert!(app.editors.is_empty());
    app.editors.open_kept(&other);
    app.set_folder(Some(a.clone()), &ctx);
    assert_eq!(app.editors.open_paths(), [first.clone(), second.clone()]);
    assert_eq!(app.editors.active_path(), Some(first.clone()));
    assert_eq!(app.editors.pinned_paths(), [(0, first.clone())]);
    assert_eq!(serde_json::to_value(app.explorer.tree_state()).unwrap(), serde_json::to_value(&tree).unwrap());

    app.set_folder(Some(b), &ctx);
    assert_eq!(app.editors.open_paths(), [other]);
    app.scm.message = "draft".into();
    app.save_session();
    let saved = serde_json::to_vec(&app.session).unwrap();
    drop(app);
    for restore in [true, false] {
        let mut restarted = super::Halo::build(&ctx, Settings::default(), serde_json::from_slice(&saved).unwrap());
        assert_eq!(restarted.scm.message, "draft");
        assert_eq!(restarted.startup_active(Some(&a), restore), Some(first.clone()), "the folder argument warms the grammar of its active tab");
        let (_, loaded) = std::sync::mpsc::channel();
        restarted.finish_startup(super::Startup { arg: Some(a.clone()), restore, args: Default::default(), cmds: vec![], tabs: true, loaded }, &ctx);
        assert_eq!(restarted.editors.active_path(), Some(first.clone()));
        assert_eq!(restarted.editors.open_paths(), [first.clone(), second.clone()]);
        assert_eq!(restarted.editors.pinned_paths(), [(0, first.clone())]);
        assert_eq!(serde_json::to_value(restarted.explorer.tree_state()).unwrap(), serde_json::to_value(&tree).unwrap());
    }
    let mut session: Session = serde_json::from_slice(&saved).unwrap();
    (session.folder, session.workspace) = (Some(a.clone()), crate::workspace::Workspace::single(a.clone()));
    let plain = super::Halo::build(&ctx, Settings::default(), session);
    assert_eq!(plain.startup_active(None, true), plain.startup_active(Some(&a), true));
    for _ in 0..100 {
        if std::fs::remove_dir_all(&base).is_ok() { return; }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn a_start_with_a_file_keeps_the_last_folders_layout() {
    use crate::settings::{Session, Settings};
    let base = std::env::temp_dir().join(format!("halo-file-start-{}", std::process::id()));
    let (folder, nested) = (base.join("a"), base.join("a").join("nested"));
    std::fs::create_dir_all(&nested).unwrap();
    let [first, second, loose] = [folder.join("first.txt"), nested.join("second.txt"), base.join("loose.txt")];
    for path in [&first, &second, &loose] { std::fs::write(path, "hello").unwrap(); }
    let ctx = eframe::egui::Context::default();
    let mut app = super::Halo::build(&ctx, Settings::default(), Session::default());
    app.set_folder(Some(folder.clone()), &ctx);
    app.editors.open_kept(&first);
    app.editors.open_kept(&second);
    let tree = serde_json::from_value(serde_json::json!({
        "expanded": [&nested], "flipped": [], "cursor": &second, "collapsed": false, "open_editors": false
    })).unwrap();
    app.explorer.restore_tree(&tree, Some(second.clone()));
    app.save_session();
    let mut restarted = super::Halo::build(&ctx, Settings::default(), serde_json::from_slice(&serde_json::to_vec(&app.session).unwrap()).unwrap());
    let (_, loaded) = std::sync::mpsc::channel();
    let args = crate::cli::Args { paths: vec![crate::cli::Target { path: loose.clone(), line: None, column: None }], ..Default::default() };
    restarted.finish_startup(super::Startup { arg: None, restore: true, args, cmds: vec![], tabs: true, loaded }, &ctx);
    assert_eq!(restarted.editors.active_path(), Some(loose.clone()));
    restarted.save_session();
    let mut open = restarted.editors.open_paths();
    open.sort();
    assert_eq!(open, [first, second, loose]);
    assert_eq!(serde_json::to_value(&restarted.session.folder_states[&folder].tree).unwrap()["expanded"], serde_json::json!([&nested]));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn unsaved_text_is_backed_up_when_typing_stops() {
    use crate::settings::{Session, Settings};
    use eframe::egui;
    let ctx = egui::Context::default();
    let mut app = super::Halo::build(&ctx, Settings::default(), Session::default());
    let run = |app: &mut super::Halo| {
        let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)));
        ctx.run_ui(egui::RawInput { screen_rect, focused: true, ..Default::default() }, |ui| app.frame(ui)).textures_delta.clear();
    };
    let wait = |app: &mut super::Halo, count: usize| {
        for _ in 0..100 {
            run(app);
            if app.session.backups.len() == count {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        false
    };
    app.editors.exec(&crate::command::Command::NewFile, &app.settings.clone(), &ctx);
    app.editors.exec(&crate::command::Command::PasteText("words".into()), &app.settings.clone(), &ctx);
    run(&mut app);
    assert!(app.session.backups.is_empty());
    assert!(wait(&mut app, 1));
    assert_eq!(std::fs::read_to_string(&app.session.backups[0].file).unwrap(), "words");
    app.editors.exec(&crate::command::Command::Undo, &app.settings.clone(), &ctx);
    assert!(wait(&mut app, 0));
}

#[test]
fn losing_focus_saves_the_layout_and_an_idle_window_does_not_renew_it() {
    use crate::settings::{Session, Settings};
    use eframe::egui;
    let dir = std::env::temp_dir().join(format!("halo-idle-state-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.txt");
    std::fs::write(&file, "hello").unwrap();
    let ctx = egui::Context::default();
    let mut app = super::Halo::build(&ctx, Settings::default(), Session::default());
    app.set_folder(Some(dir.clone()), &ctx);
    app.editors.open_kept(&file);
    let run = |app: &mut super::Halo, focused: bool| {
        let mut input = egui::RawInput { focused, ..Default::default() };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(focused);
        ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
    };
    run(&mut app, true);
    assert!(!app.session.folder_states.contains_key(&dir));
    run(&mut app, false);
    let saved = app.session.folder_states[&dir].clone();
    assert!(serde_json::to_string(&saved.grid).unwrap().contains("a.txt"));
    std::thread::sleep(std::time::Duration::from_millis(5));
    app.save_session();
    assert_eq!(app.session.folder_states[&dir].used, saved.used);
    app.editors.open_kept(&dir.join("b.txt"));
    app.save_session();
    assert!(app.session.folder_states[&dir].used > saved.used);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn headless_quick_explorer_clicks_reuse_one_preview_tab() {
    use eframe::egui::{self, Event, Id, PointerButton, Rect, pos2, vec2};
    let dir = std::env::temp_dir().join(format!("halo-quick-clicks-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), name).unwrap();
    }
    let ctx = egui::Context::default();
    let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
    let mut time = 0.0;
    let mut run = |app: &mut super::Halo, events: Vec<Event>| {
        time += 0.05;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), time: Some(time), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
    };
    app.set_folder(Some(dir.clone()), &ctx);
    for _ in 0..40 {
        run(&mut app, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    for name in ["a.txt", "b.txt", "c.txt"] {
        let pos = ctx.read_response(Id::new(("explorer_row", dir.join(name)))).unwrap().rect.center();
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        run(&mut app, vec![Event::PointerMoved(pos), button(true)]);
        run(&mut app, vec![button(false)]);
    }
    assert_eq!(app.editors.active_path(), Some(dir.join("c.txt")));
    assert_eq!(app.editors.open_paths(), Vec::<std::path::PathBuf>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn headless_file_history_steps_with_the_arrow_keys_and_the_slider() {
    use crate::command::Command;
    use eframe::egui::{self, Event, Id, Key, PointerButton, Rect, pos2, vec2};
    let dir = std::env::temp_dir().join(format!("halo-history-steps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.txt");
    let git = |args: &[&str]| {
        let mut all = vec!["-c", "user.name=a", "-c", "user.email=a@b.c", "-c", "commit.gpgsign=false"];
        all.extend(args);
        crate::git::command("git", &dir, &all).unwrap()
    };
    git(&["init", "-q"]);
    for n in 0..6 {
        std::fs::write(&file, format!("one\n{n}\n")).unwrap();
        git(&["add", "."]);
        git(&["commit", "-q", "-m", &format!("Step {n}")]);
    }
    let ctx = egui::Context::default();
    let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
    let mut time = 0.0;
    let mut run = |app: &mut super::Halo, events: Vec<Event>| {
        time += 0.05;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), time: Some(time), events, focused: true, ..Default::default() };
        ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
    };
    app.set_folder(Some(dir.clone()), &ctx);
    app.editors.open_kept(&file);
    for _ in 0..20 {
        run(&mut app, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    app.dispatch(Command::OpenFileHistory, &ctx);
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.editors.history_step().is_none() {
        assert!(std::time::Instant::now() < limit);
        run(&mut app, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (doc, at, count) = app.editors.history_step().unwrap();
    assert_eq!((at, count), (5, 6));
    run(&mut app, vec![]);
    run(&mut app, vec![]);
    let key = |key| [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }).to_vec();
    run(&mut app, key(Key::ArrowLeft));
    run(&mut app, vec![]);
    assert_eq!(app.editors.history_step(), Some((doc, 4, 6)));
    let body = ctx.read_response(Id::new(("file_history", 0usize, doc))).unwrap().rect;
    let y = body.top() - 50.0;
    let button = |x, pressed| Event::PointerButton { pos: pos2(x, y), button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let (from, to) = (body.left() + 60.0, body.center().x);
    run(&mut app, vec![Event::PointerMoved(pos2(from, y))]);
    run(&mut app, vec![button(from, true)]);
    run(&mut app, vec![]);
    assert_eq!(app.editors.history_step(), Some((doc, 0, 6)));
    run(&mut app, vec![Event::PointerMoved(pos2(to, y))]);
    run(&mut app, vec![button(to, false)]);
    run(&mut app, vec![]);
    let dragged = app.editors.history_step().unwrap().1;
    assert!((2..=3).contains(&dragged), "{dragged}");
    run(&mut app, key(Key::ArrowRight));
    run(&mut app, vec![]);
    assert_eq!(app.editors.history_step(), Some((doc, dragged + 1, 6)));
    let (x, y) = (body.right() - 49.0, body.top() - 20.0);
    let click = |pressed| Event::PointerButton { pos: pos2(x, y), button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !app.editors.has_title(") ↔ a.txt") {
        assert!(std::time::Instant::now() < limit);
        run(&mut app, vec![Event::PointerMoved(pos2(x, y))]);
        run(&mut app, vec![click(true)]);
        run(&mut app, vec![click(false)]);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn headless_escape_in_the_editor_moves_focus_to_the_file_in_the_explorer() {
    use crate::command::Command;
    use eframe::egui::{self, Event, Key, Rect, pos2, vec2};
    let dir = std::env::temp_dir().join(format!("halo-escape-explorer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.txt");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    let ctx = egui::Context::default();
    let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
    let time = std::cell::Cell::new(0.0);
    let run = |app: &mut super::Halo, events: Vec<Event>| {
        time.set(time.get() + 0.05);
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), time: Some(time.get()), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        out.textures_delta.clear();
    };
    let escape = || vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
    app.set_folder(Some(dir.clone()), &ctx);
    app.editors.open_kept(&file);
    for _ in 0..20 {
        run(&mut app, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let focus_editor = |app: &mut super::Halo, cmd: Option<Command>| {
        app.editors.focus();
        run(app, vec![]);
        run(app, vec![]);
        if let Some(cmd) = &cmd {
            app.editors.exec(cmd, &app.settings, &ctx);
        }
        assert!(app.editors.has_focus() && !app.explorer.has_focus(), "{cmd:?} {} {}", app.editors.has_focus(), app.explorer.has_focus());
    };
    for cmd in [Command::SelectAll, Command::AddCursorAbove] {
        focus_editor(&mut app, Some(cmd));
        run(&mut app, escape());
        run(&mut app, vec![]);
        assert!(app.editors.has_focus() && !app.explorer.has_focus());
        run(&mut app, escape());
        run(&mut app, vec![]);
        run(&mut app, vec![]);
        assert!(app.explorer.has_focus() && !app.editors.has_focus());
        assert_eq!(serde_json::to_value(app.explorer.tree_state()).unwrap()["cursor"], serde_json::json!(&file));
    }
    focus_editor(&mut app, None);
    app.session.sidebar = false;
    run(&mut app, vec![]);
    run(&mut app, escape());
    run(&mut app, vec![]);
    run(&mut app, vec![]);
    assert!(app.editors.has_focus() && !app.explorer.has_focus());
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn zoom_commands_are_kept_in_the_settings() {
    use crate::command::Command;
    let ctx = eframe::egui::Context::default();
    let mut app = super::Halo::build(&ctx, crate::settings::Settings::load(), crate::settings::Session::default());
    for (cmd, level) in [(Command::ZoomIn, 0.5), (Command::ZoomIn, 1.0), (Command::ZoomOut, 0.5), (Command::ZoomReset, 0.0)] {
        app.dispatch(cmd, &ctx);
        assert_eq!(app.settings.zoom_level, level);
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
        assert!((ctx.zoom_factor() - 1.2f32.powf(level)).abs() < 0.001, "{}", ctx.zoom_factor());
    }
}

#[test]
fn find_in_folder_fills_the_include_box_and_reveal_selects_the_active_file() {
    use crate::command::Command;
    use crate::workbench::View;
    let dir = std::env::temp_dir().join(format!("halo-find-in-folder-{}", std::process::id()));
    let file = dir.join("sub").join("deep").join("a.txt");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "one\n").unwrap();
    let ctx = eframe::egui::Context::default();
    let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
    app.set_folder(Some(dir.clone()), &ctx);
    app.dispatch(Command::FindInFolder(Some(dir.join("sub").join("deep"))), &ctx);
    assert_eq!(app.find.include(), "./sub/deep");
    assert!(app.showing(View::Search));
    app.dispatch(Command::FindInFolder(Some(dir.clone())), &ctx);
    assert_eq!(app.find.include(), "");
    app.editors.open_kept(&file);
    app.dispatch(Command::RevealActiveFile, &ctx);
    assert!(app.showing(View::Explorer));
    assert_eq!(serde_json::to_value(app.explorer.tree_state()).unwrap()["cursor"], serde_json::json!(&file));
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn quick_open_prefixes_list_editors_terminals_tasks_launch_configs_and_views() {
    use crate::command::Command;
    let dir = std::env::temp_dir().join(format!("halo-quick-open-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".vscode")).unwrap();
    std::fs::write(dir.join(".vscode").join("tasks.json"), r#"{"version":"2.0.0","tasks":[{"label":"build it","type":"shell","command":"echo hi"}]}"#).unwrap();
    std::fs::write(dir.join(".vscode").join("launch.json"), r#"{"version":"0.2.0","configurations":[{"name":"Run Main","type":"node","request":"launch","program":"main.js"}]}"#).unwrap();
    for name in ["a.txt", "b.txt"] {
        std::fs::write(dir.join(name), "x\n").unwrap();
    }
    let ctx = eframe::egui::Context::default();
    let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
    app.set_folder(Some(dir.clone()), &ctx);
    app.editors.open_kept(&dir.join("a.txt"));
    app.editors.open_kept(&dir.join("b.txt"));
    let labels = |items: Vec<crate::search::Choice>| items.into_iter().map(|(label, _, cmd)| (label, cmd)).collect::<Vec<_>>();
    let editors = labels(app.quick_open_source("edt ", &ctx));
    assert_eq!(editors.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["a.txt", "b.txt"]);
    assert_eq!(editors[1].1, Command::ShowTab(0, 1));
    assert_eq!(labels(app.quick_open_source("term ", &ctx)), [("Create New Terminal".to_owned(), Command::NewTerminal)]);
    assert_eq!(labels(app.quick_open_source("task ", &ctx)), [("build it".to_owned(), Command::RunTaskLabel("build it".into()))]);
    assert_eq!(labels(app.quick_open_source("debug ", &ctx)), [("Run Main".to_owned(), Command::StartDebuggingWith("Run Main".into()))]);
    let views = labels(app.quick_open_source("view ", &ctx));
    assert!(views.contains(&("Explorer".to_owned(), Command::ShowView(crate::workbench::View::Explorer))));
    assert_eq!(views.len(), crate::workbench::ALL.len());
    drop(app);
    let _ = std::fs::remove_dir_all(&dir);
}
