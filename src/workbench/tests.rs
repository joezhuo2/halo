use super::*;
use eframe::egui::pos2;

fn area(r: Rect) -> f32 {
    r.width().max(0.0) * r.height().max(0.0)
}

#[test]
fn placement_tiles_the_window_for_every_combination() {
    let window = Rect::from_min_max(pos2(0.0, 36.0), pos2(1600.0, 976.0));
    for side in [Edge::Left, Edge::Right] {
        for panel_at in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            for align in [Align::Center, Align::Justify, Align::Left, Align::Right] {
                for activity in [Activity::Side, Activity::Top, Activity::Hidden] {
                    for (primary, secondary, panel, max) in [
                        (true, true, true, false),
                        (true, false, true, false),
                        (false, true, true, false),
                        (true, true, false, false),
                        (false, false, false, false),
                        (true, true, true, true),
                    ] {
                        let s = Spec {
                            side,
                            panel_at,
                            align,
                            activity,
                            primary: primary.then_some(260.0),
                            secondary: secondary.then_some(380.0),
                            panel: panel.then_some(if panel_at.vertical() { 300.0 } else { 240.0 }),
                            max,
                        };
                        let r = place(window, &s);
                        let case = format!("{side:?} {panel_at:?} {align:?} {activity:?} {primary} {secondary} {panel} {max}");
                        let parts: Vec<Rect> = [r.activity, r.primary, r.secondary, r.panel, Some(r.editor)].into_iter().flatten().collect();
                        assert!((parts.iter().map(|p| area(*p)).sum::<f32>() - area(window)).abs() < 0.5, "{case}");
                        for (i, a) in parts.iter().enumerate() {
                            assert!(window.contains_rect(*a), "{case}");
                            for b in &parts[i + 1..] {
                                assert!(area(a.intersect(*b)) < 0.01, "{case}");
                            }
                        }
                        assert_eq!(r.primary.is_some(), primary, "{case}");
                        assert_eq!(r.activity.is_some(), activity == Activity::Side || (activity == Activity::Top && primary), "{case}");
                        if let Some(p) = r.primary {
                            assert!(if side == Edge::Left { p.center().x < r.editor.center().x } else { p.center().x > r.editor.center().x }, "{case}");
                            assert_eq!(p.width(), 260.0, "{case}");
                        }
                        if let (Some(s), Some(p)) = (r.secondary, r.primary) {
                            assert!((s.center().x - r.editor.center().x).signum() != (p.center().x - r.editor.center().x).signum(), "{case}");
                        }
                        if let Some(a) = r.activity.filter(|_| activity == Activity::Side) {
                            assert_eq!(a.height(), window.height(), "{case}");
                            assert_eq!(if side == Edge::Left { a.left() } else { a.right() }, if side == Edge::Left { window.left() } else { window.right() }, "{case}");
                        }
                        if let (Some(a), Some(p)) = (r.activity.filter(|_| activity == Activity::Top), r.primary) {
                            assert!(a.bottom() == p.top() && a.width() == p.width() && a.height() == STRIP, "{case}");
                        }
                        match (r.panel, max) {
                            (Some(_), true) => assert_eq!(area(r.editor), 0.0, "{case}"),
                            (Some(p), false) => {
                                let touches = match panel_at {
                                    Edge::Bottom => p.top() == r.editor.bottom(),
                                    Edge::Top => p.bottom() == r.editor.top(),
                                    Edge::Left => p.right() == r.editor.left(),
                                    Edge::Right => p.left() == r.editor.right(),
                                };
                                assert!(touches, "{case}");
                                if panel_at == Edge::Bottom {
                                    assert_eq!(p.bottom(), window.bottom(), "{case}");
                                }
                            }
                            (None, _) => assert!(area(r.editor) > 0.0, "{case}"),
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn panel_alignment_decides_what_the_bottom_panel_runs_under() {
    let window = Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 800.0));
    let spec = |align, side| Spec { side, panel_at: Edge::Bottom, align, activity: Activity::Side, primary: Some(200.0), secondary: Some(300.0), panel: Some(250.0), max: false };
    let panel = |align, side| place(window, &spec(align, side)).panel.unwrap();
    assert_eq!(panel(Align::Center, Edge::Left).x_range(), (246.0..=700.0));
    assert_eq!(panel(Align::Justify, Edge::Left).x_range(), (46.0..=1000.0));
    assert_eq!(panel(Align::Left, Edge::Left).x_range(), (46.0..=700.0));
    assert_eq!(panel(Align::Right, Edge::Left).x_range(), (246.0..=1000.0));
    assert_eq!(panel(Align::Left, Edge::Right).x_range(), (0.0..=754.0));
    let r = place(window, &spec(Align::Justify, Edge::Right));
    assert_eq!((r.activity.unwrap().left(), r.primary.unwrap().left(), r.secondary.unwrap().left()), (954.0, 754.0, 0.0));
    assert_eq!(r.primary.unwrap().bottom(), 550.0);
    let top = place(window, &Spec { panel_at: Edge::Top, align: Align::Justify, ..spec(Align::Justify, Edge::Left) });
    assert_eq!(top.panel.unwrap().x_range(), 246.0..=700.0);
    assert_eq!(top.panel.unwrap().top(), 0.0);
    let max = place(window, &Spec { max: true, ..spec(Align::Justify, Edge::Left) });
    assert_eq!(max.panel.unwrap(), Rect::from_min_max(pos2(246.0, 0.0), pos2(700.0, 800.0)));
}

#[test]
fn centered_editor_keeps_its_middle() {
    let editor = Rect::from_min_max(pos2(100.0, 0.0), pos2(1100.0, 500.0));
    let c = centered(editor, 0.5);
    assert_eq!((c.left(), c.right(), c.height()), (350.0, 850.0, 500.0));
    assert_eq!(centered(editor, 3.0), editor);
    assert_eq!(centered(editor, 0.0).width(), 200.0);
}

#[test]
fn zen_restores_what_was_visible() {
    let mut w = Workbench { centered: false, fullscreen: true, ..Workbench::default() };
    assert_eq!(w.enter_zen([true, false, true], true, true), [false; 3]);
    assert!(w.fullscreen && w.centered && w.zen.is_some());
    assert_eq!(w.leave_zen(), Some([true, false, true]));
    assert!(w.fullscreen && !w.centered && w.zen.is_none());
    assert_eq!(w.leave_zen(), None);
    let mut w = Workbench::default();
    w.enter_zen([false, true, false], false, false);
    assert!(!w.fullscreen && !w.centered);
    let back: Workbench = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
    assert_eq!(back.zen, Some(Zen { shown: [false, true, false], fullscreen: false, centered: false }));
}

fn run(ctx: &egui::Context, app: &mut Halo, time: f64, events: Vec<egui::Event>) {
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), time: Some(time), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| app.frame(ui));
    out.textures_delta.clear();
}

fn headless() -> (egui::Context, Halo) {
    let ctx = egui::Context::default();
    let mut app = Halo::build(&ctx, crate::settings::Settings { reduce_motion: "off".into(), ..Default::default() }, crate::settings::Session::default());
    app.session.layout.active[Place::Panel as usize] = Some(Problems);
    (ctx, app)
}

#[test]
#[ignore = "prints frame times"]
fn times_frames_of_the_whole_app() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let file = root.join("src").join("editor").join("mod.rs");
    let copy = std::env::temp_dir().join(format!("halo-frames-{}.rs", std::process::id()));
    std::fs::copy(&file, &copy).unwrap();
    let (ctx, mut app) = headless();
    app.cmds.push(Command::OpenPath(root));
    app.cmds.push(Command::OpenPath(copy.clone()));
    let mut time = 0.0;
    let mut frame = |app: &mut Halo, events: Vec<egui::Event>| {
        time += 1.0 / 60.0;
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), time: Some(time), focused: true, events, ..Default::default() };
        let start = std::time::Instant::now();
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        let ui = start.elapsed();
        out.textures_delta.clear();
        let start = std::time::Instant::now();
        let shapes = out.shapes.len();
        let meshes = ctx.tessellate(out.shapes, out.pixels_per_point);
        (ui, start.elapsed(), shapes, meshes.len())
    };
    for _ in 0..300 {
        frame(&mut app, vec![]);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(app.editors.active_path(), Some(copy.clone()));
    let wheel = |y| egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, y), modifiers: Default::default(), phase: egui::TouchPhase::Move };
    for (name, count) in [("still", 1000), ("typing", 1000), ("scrolling", 1000), ("pointer", 1000)] {
        if std::env::var("HALO_FRAMES_ONLY").is_ok_and(|only| only != name) { continue; }
        let (mut ui, mut mesh, mut last) = (vec![], vec![], (0, 0));
        for i in 0..count {
            let events = match name {
                "typing" if i % 3 == 0 => {
                    let c = "let value = compute(input, 42);\n".chars().nth(i / 3 % 32).unwrap();
                    let key = |pressed| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
                    if c == '\n' { vec![key(true), key(false)] } else { vec![egui::Event::Text(c.into())] }
                }
                "scrolling" => vec![egui::Event::PointerMoved(pos2(800.0, 400.0)), wheel(if i % 200 < 100 { -40.0 } else { 40.0 })],
                "pointer" => vec![egui::Event::PointerMoved(pos2(600.0 + (i % 400) as f32, 300.0 + (i % 200) as f32))],
                _ => vec![],
            };
            let (a, b, shapes, meshes) = frame(&mut app, events);
            ui.push(a.as_micros());
            mesh.push(b.as_micros());
            last = (shapes, meshes);
        }
        ui.sort();
        mesh.sort();
        println!("{name}: ui {} us (p95 {}), tessellate {} us, {} shapes, {} meshes", ui[count / 2], ui[count * 95 / 100], mesh[count / 2], last.0, last.1);
    }
    let _ = std::fs::remove_file(copy);
}

#[test]
fn headless_moves_a_view_to_the_secondary_side_bar_and_back() {
    let (ctx, mut app) = headless();
    run(&ctx, &mut app, 0.0, vec![]);
    assert!(app.session.sidebar && !app.session.ai && app.showing(Explorer));
    app.cmds.push(Command::MoveViewPlace(Explorer, Place::Secondary));
    run(&ctx, &mut app, 0.1, vec![]);
    run(&ctx, &mut app, 0.2, vec![]);
    assert_eq!(app.session.layout.place(Explorer), Place::Secondary);
    assert!(app.session.ai && app.showing(Explorer) && !app.showing(Ai));
    assert_eq!(app.session.layout.tops(Place::Primary)[..2], [Search, SourceControl]);
    app.cmds.push(Command::ToggleAi);
    run(&ctx, &mut app, 0.3, vec![]);
    assert!(app.session.ai && app.showing(Ai));
    app.cmds.push(Command::MoveViewPlace(Explorer, Place::Primary));
    run(&ctx, &mut app, 0.4, vec![]);
    run(&ctx, &mut app, 0.5, vec![]);
    assert!(app.session.layout.moved.is_empty() && app.showing(Explorer) && app.showing(Ai));
    app.cmds.extend([Command::MoveViewPlace(TestResults, Place::Secondary), Command::ToggleAi]);
    run(&ctx, &mut app, 0.6, vec![]);
    assert!(app.showing(Ai) && !app.showing(TestResults));
    app.session.panel = false;
    run(&ctx, &mut app, 0.7, vec![]);
    app.bottom.show_tests();
    app.session.panel = true;
    run(&ctx, &mut app, 0.8, vec![]);
    assert!(app.showing(TestResults) && !app.session.panel);
    app.cmds.push(Command::ResetViewLocations);
    run(&ctx, &mut app, 0.9, vec![]);
    assert_eq!(app.session.layout.place(TestResults), Place::Panel);
}

#[test]
fn headless_detaches_views_into_windows_and_brings_them_back() {
    let (ctx, mut app) = headless();
    run(&ctx, &mut app, 0.0, vec![]);
    app.cmds.extend([Command::DetachView(Explorer), Command::DetachView(Problems)]);
    run(&ctx, &mut app, 0.1, vec![]);
    run(&ctx, &mut app, 0.2, vec![]);
    assert!(app.session.layout.is_detached(Explorer) && app.session.layout.is_detached(Problems));
    assert!(!app.showing(Explorer) && app.session.layout.tops(Place::Primary)[0] == Search);
    app.cmds.push(Command::AttachView(Explorer));
    run(&ctx, &mut app, 0.3, vec![]);
    assert!(app.showing(Explorer) && !app.session.layout.is_detached(Explorer));
    app.cmds.push(Command::MoveViewBackToMain);
    run(&ctx, &mut app, 0.4, vec![]);
    run(&ctx, &mut app, 0.5, vec![]);
    assert!(app.session.layout.detached.is_empty() && app.showing(Problems));
}

fn open_changes_in(dir: std::path::PathBuf) {
    let run_git = |args: &[&str]| crate::git::exec(&dir, args).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    run_git(&["init", "-q", "-b", "trunk"]);
    run_git(&["config", "user.email", "t@example.com"]);
    run_git(&["config", "user.name", "t"]);
    let file = dir.join("src").join("a.cpp");
    std::fs::write(&file, "one\ntwo\n").unwrap();
    run_git(&["add", "."]);
    run_git(&["commit", "-q", "-m", "init"]);
    std::fs::write(&file, "one\nTWO\n").unwrap();

    let (ctx, mut app) = headless();
    app.cmds.push(Command::OpenPath(dir.clone()));
    run(&ctx, &mut app, 0.0, vec![]);
    app.git.wait(|g| g.changes(false).len() == 1);
    let diff = Command::OpenDiff("a.cpp (changes)".into(), ["diff", "--", "src/a.cpp"].map(str::to_owned).to_vec());
    let mut time = 0.1;
    let mut settle = |app: &mut Halo, what: &str, done: &dyn Fn(&Halo) -> bool| {
        for _ in 0..300 {
            time += 0.05;
            run(&ctx, app, time, vec![]);
            if done(app) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("timed out waiting for {what}: open {:?}, active {:?}, hunks {:?}, top {:?}", app.editors.open_paths(), app.editors.active_path(), app.editors.active_diff_hunks(), app.git.top());
    };
    let diff_shown = |app: &Halo| app.editors.active_diff_hunks() == Some(1);
    app.cmds.push(diff.clone());
    settle(&mut app, "the diff of a closed file", &diff_shown);
    app.cmds.push(Command::CloseAllEditors);
    settle(&mut app, "no editors", &|app| app.editors.is_empty());
    app.cmds.push(Command::OpenPath(file.clone()));
    settle(&mut app, "the file", &|app| app.editors.active_path().is_some());
    app.cmds.push(diff);
    settle(&mut app, "the diff of an open file", &diff_shown);
    let _ = std::fs::remove_dir_all(&dir);
}

fn gutter_in(base: std::path::PathBuf, nested: bool) {
    let dir = if nested { base.join("repo") } else { base.clone() };
    let run_git = |args: &[&str]| crate::git::exec(&dir, args).unwrap();
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    run_git(&["init", "-q", "-b", "trunk"]);
    run_git(&["config", "user.email", "t@example.com"]);
    run_git(&["config", "user.name", "t"]);
    let file = dir.join("src").join("a.cpp");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    run_git(&["add", "."]);
    run_git(&["commit", "-q", "-m", "init"]);

    let (ctx, mut app) = headless();
    app.cmds.push(Command::OpenPath(base.clone()));
    app.cmds.push(Command::OpenPath(file.clone()));
    let time = std::cell::Cell::new(0.0);
    let settle = |app: &mut Halo, what: &str, done: &dyn Fn(&Halo) -> bool| {
        for _ in 0..1000 {
            time.set(time.get() + 0.05);
            run(&ctx, app, time.get(), vec![]);
            if done(app) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("timed out waiting for {what}: loading {}, error {:?}, top {:?}, active {:?}, changes {:?}", app.git.loading(), app.git.error(), app.git.top(), app.editors.active_path(), app.editors.active_path().and_then(|p| app.git.line_changes(&p, &ropey::Rope::from_str(&std::fs::read_to_string(&p).unwrap()))));
    };
    settle(&mut app, "the repository", &|app| app.git.top().is_some() && !app.git.loading() && app.editors.active_path().is_some());
    app.git.request_details(&ctx);
    run(&ctx, &mut app, time.get(), vec![egui::Event::Text("X".into())]);
    app.cmds.push(Command::Save);
    settle(&mut app, "the saved edit", &|_| std::fs::read_to_string(&file).unwrap().starts_with('X'));
    let path = app.editors.active_path().unwrap();
    let saved = ropey::Rope::from_str(&std::fs::read_to_string(&file).unwrap());
    settle(&mut app, "the gutter marks", &|app| !app.git.loading() && app.git.line_changes(&path, &saved).is_some_and(|c| !c.is_empty()));
    assert_eq!(app.git.changes(false).len(), 1);
    assert_eq!(app.git.state(&path), Some(crate::git::FileState::Modified));
    for _ in 0..20 {
        settle(&mut app, "a quiet refresh", &|app| !app.git.loading());
    }
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn headless_shows_gutter_marks_after_an_edit_and_settles() {
    gutter_in(std::env::temp_dir().join(format!("halo-gutter-{}", std::process::id())), false);
    gutter_in(std::env::temp_dir().join(format!("halo-gutter-nested-{}", std::process::id())), true);
}

#[test]
#[ignore = "needs git inside the Ubuntu-24.04 WSL distro"]
fn headless_shows_gutter_marks_in_wsl() {
    let dir = |name: &str| std::path::PathBuf::from(format!(r"\\wsl.localhost\Ubuntu-24.04\var\tmp\halo-{name}-{}", std::process::id()));
    gutter_in(dir("gutter"), false);
    gutter_in(dir("gutter-nested"), true);
}

#[test]
fn headless_opens_changes_from_source_control_whether_the_file_is_open_or_not() {
    open_changes_in(std::env::temp_dir().join(format!("halo-open-changes-{}", std::process::id())));
}

#[test]
#[ignore = "needs git inside the Ubuntu-24.04 WSL distro"]
fn headless_opens_changes_in_wsl() {
    open_changes_in(std::path::PathBuf::from(format!(r"\\wsl.localhost\Ubuntu-24.04\var\tmp\halo-open-changes-{}", std::process::id())));
}

#[test]
fn headless_clicking_a_section_header_toggles_it_without_dragging_the_view() {
    let (ctx, mut app) = headless();
    run(&ctx, &mut app, 0.0, vec![]);
    run(&ctx, &mut app, 0.1, vec![]);
    let open = app.session.outline;
    let header = || ctx.read_response(Id::new(("view_drag", Outline as u8))).unwrap().rect.center();
    let at = header();
    let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    run(&ctx, &mut app, 0.2, vec![egui::Event::PointerMoved(at), button(at, true)]);
    assert!(app.dragging.is_none());
    run(&ctx, &mut app, 0.25, vec![button(at, false)]);
    run(&ctx, &mut app, 0.3, vec![]);
    assert_eq!(app.session.outline, !open);
    assert!(app.dragging.is_none() && app.session.layout.moved.is_empty());
    for t in 4..10 {
        run(&ctx, &mut app, t as f64 / 10.0, vec![]);
    }
    let at = header();
    run(&ctx, &mut app, 1.0, vec![egui::Event::PointerMoved(at), button(at, true)]);
    run(&ctx, &mut app, 1.1, vec![egui::Event::PointerMoved(at + vec2(0.0, -60.0))]);
    assert_eq!(app.dragging, Some(Outline));
}

#[test]
fn headless_zen_mode_hides_everything_and_escape_twice_restores_it() {
    let (ctx, mut app) = headless();
    app.session.ai = true;
    run(&ctx, &mut app, 0.0, vec![]);
    app.cmds.push(Command::ToggleZenMode);
    run(&ctx, &mut app, 0.1, vec![]);
    run(&ctx, &mut app, 0.2, vec![]);
    assert!(!app.session.sidebar && !app.session.ai && !app.session.panel);
    assert!(app.session.layout.zen.is_some() && app.session.layout.fullscreen && app.session.layout.centered);
    app.cmds.push(Command::ToggleSidebar);
    run(&ctx, &mut app, 0.3, vec![]);
    assert!(app.session.sidebar);
    let escape = || vec![egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
    run(&ctx, &mut app, 1.0, escape());
    assert!(app.session.layout.zen.is_some());
    run(&ctx, &mut app, 1.2, escape());
    assert!(app.session.layout.zen.is_none() && !app.session.layout.fullscreen && !app.session.layout.centered);
    assert!(app.session.sidebar && app.session.ai && app.session.panel);
}

#[test]
fn views_move_reset_and_round_trip() {
    let mut w = Workbench::default();
    assert_eq!(w.views(Place::Secondary), [Ai]);
    assert_eq!(w.tops(Place::Primary), [Explorer, Search, SourceControl, RunAndDebug, Testing, Database, Docker, Remote, LiveShare]);
    assert_eq!(w.shown(Place::Panel), Some(Terminal));
    assert_eq!(w.tops(Place::Panel), [Problems, Output, DebugConsole, Terminal, Ports, TestResults]);
    assert!(!w.move_view(Search, Place::Panel) && !w.move_view(Ports, Place::Primary) && !w.move_view(Ai, Place::Secondary));
    assert!(w.move_view(Outline, Place::Secondary) && w.move_view(Terminal, Place::Primary));
    assert_eq!(w.views(Place::Secondary), [Outline, Ai]);
    assert_eq!(w.activate(Terminal), Place::Primary);
    assert_eq!(w.shown(Place::Primary), Some(Terminal));
    assert!(w.move_view(Explorer, Place::Panel));
    assert_eq!(w.tops(Place::Primary), [Search, SourceControl, RunAndDebug, Testing, Database, Timeline, Docker, Remote, LiveShare, Terminal]);
    assert_eq!(w.activate(Timeline), Place::Primary);
    assert_eq!(w.shown(Place::Primary), Some(Timeline));
    assert!(w.move_view(Explorer, Place::Primary));
    assert_eq!(w.shown(Place::Primary), Some(Explorer));
    assert_eq!(w.activate(Timeline), Place::Primary);
    assert_eq!(w.active[0], Some(Explorer));
    assert!(w.move_view(Terminal, Place::Panel));
    assert_eq!(w.moved, [(Outline, Place::Secondary)]);
    assert!(w.move_view(Ai, Place::Panel) && w.move_view(Outline, Place::Primary));
    assert!(w.views(Place::Secondary).is_empty() && w.shown(Place::Secondary).is_none());
    let back: Workbench = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
    assert_eq!(back, w);
    assert!(w.detach(Explorer) && w.detach(Terminal) && !w.detach(Terminal));
    assert_eq!(w.tops(Place::Primary), [Search, SourceControl, RunAndDebug, Testing, Database, Outline, Timeline, Docker, Remote, LiveShare]);
    assert!(!w.tops(Place::Panel).contains(&Terminal) && w.shown(Place::Panel) != Some(Terminal));
    w.detached[0].1 = Some([10.0, 20.0, 300.0, 400.0]);
    let back: Workbench = serde_json::from_str(&serde_json::to_string(&w).unwrap()).unwrap();
    assert_eq!(back.detached, w.detached);
    assert!(w.attach(Explorer) && !w.attach(Explorer) && w.tops(Place::Primary)[0] == Explorer);
    w.reset_views();
    assert!(w.detached.is_empty());
    assert!(w.moved.is_empty() && w.active == Workbench::default().active && w.place(Ai) == Place::Secondary);
    let old: crate::settings::Session = serde_json::from_str(r#"{"sidebar":true,"search":true,"debug_view":false,"ai":true}"#).unwrap();
    assert!(old.ai && old.layout == Workbench::default());
    let partial: Workbench = serde_json::from_str(r#"{"moved":[["Problems","Secondary"]],"panel_at":"Left"}"#).unwrap();
    assert_eq!((partial.place(Problems), partial.panel_at, partial.primary_size), (Place::Secondary, Some(Edge::Left), 260.0));
}

#[test]
fn renaming_a_terminal_opens_the_panel() {
    let (ctx, mut app) = headless();
    let shell = crate::settings::ShellProfile { name: "test".into(), program: if cfg!(windows) { "cmd.exe" } else { "sh" }.into(), args: vec![] };
    (app.settings.terminals, app.settings.default_terminal) = (vec![shell], "test".into());
    app.dispatch(Command::NewTerminal, &ctx);
    app.session.panel = false;
    app.dispatch(Command::RenameTerminal, &ctx);
    assert!(app.session.panel);
}

#[test]
fn restored_terminals_get_the_environment_of_the_new_folder() {
    let (ctx, mut app) = headless();
    let dir = std::env::temp_dir().join(format!("halo-venv-{}", std::process::id()));
    let python = dir.join(if cfg!(windows) { ".venv/Scripts/python.exe" } else { ".venv/bin/python" });
    std::fs::create_dir_all(python.parent().unwrap()).unwrap();
    std::fs::write(&python, "").unwrap();
    std::fs::write(dir.join(".venv/pyvenv.cfg"), "").unwrap();
    crate::trust::set(&dir, true);
    app.bottom.env = vec![("VIRTUAL_ENV".into(), "the last folder".into())];
    app.session.workspace = crate::workspace::Workspace::single(dir.clone());
    app.restore_terminals(&ctx);
    assert!(app.bottom.env.iter().any(|(k, v)| k == "VIRTUAL_ENV" && std::path::Path::new(v) == dir.join(".venv")), "{:?}", app.bottom.env);
    let _ = std::fs::remove_dir_all(dir);
}
