use super::panel::{PORTS_EVERY, PortRow, ProblemFilter, default_profile, one_per_process, parse_lsof, parse_netstat, parse_ss};
use super::*;

#[test]
fn filters_problems_by_text_and_severity() {
    let problem = |severity, message: &str| Diagnostic { start: (0, 0), end: (0, 1), severity, message: message.into(), source: "clang".into(), raw: serde_json::Value::Null };
    let path = Path::new("/w/src/main.cpp");
    let (error, warning, hint) = (problem(1, "Unknown type"), problem(2, "unused x"), problem(4, "style"));
    let mut filter = ProblemFilter::default();
    assert!(filter.shows(path, &error) && filter.shows(path, &warning) && !filter.shows(path, &hint));
    filter.hide[1] = true;
    assert!(filter.shows(path, &error) && !filter.shows(path, &warning));
    filter.hide[1] = false;
    filter.text = " UNKNOWN ".into();
    assert!(filter.shows(path, &error) && !filter.shows(path, &warning));
    filter.text = "main.cpp".into();
    assert!(filter.shows(path, &warning));
    filter.text = "clang".into();
    assert!(filter.shows(path, &warning));
}

#[test]
fn problems_are_filtered_by_their_path_in_the_workspace_and_open_at_their_character() {
    let (root, ctx) = (std::env::temp_dir().join("halo-above"), egui::Context::default());
    let diagnostic = Diagnostic { start: (2, 5), end: (2, 6), severity: 1, message: "bad".into(), source: "x".into(), raw: serde_json::Value::Null };
    let files = [(root.join("src/a.rs"), vec![diagnostic])];
    let (mut panel, settings, mut cmds) = (BottomPanel::new(), Settings::default(), vec![]);
    let mut shown = |panel: &mut BottomPanel, text: &str, events: Vec<Event>| {
        panel.problems.text = text.into();
        let area = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 400.0));
        let input = egui::RawInput { screen_rect: Some(area), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| panel.body(ui, area, PanelTab::Problems, &Theme::dark(), &settings, Some(&root), &Lsp::default(), &files, None, &mut cmds));
        out.textures_delta.clear();
        out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "bad"))
    };
    assert!(shown(&mut panel, "", vec![]) && shown(&mut panel, "src", vec![]));
    assert!(!shown(&mut panel, "halo-above", vec![]));
}

#[test]
fn paces_repaints_for_output() {
    let (start, ms) = (Instant::now() + Duration::from_secs(1), Duration::from_millis);
    let mut pace = Pace::default();
    assert_eq!(pace.wait(start, 0, SHOWN_GAP), Some(ms(0)), "the first output is drawn at once");
    assert_eq!(pace.wait(start + ms(400), 0, SHOWN_GAP), Some(ms(0)), "and so is a keystroke's echo");
    assert_eq!(pace.wait(start + ms(401), 0, SHOWN_GAP), Some(ms(0)), "in all its parts");
    let mut frames = 0;
    for i in 0..1000 {
        let now = start + ms(1000 + i);
        let Some(wait) = pace.wait(now, 0, SHOWN_GAP) else { continue };
        assert!(wait <= SHOWN_GAP);
        frames += 1;
    }
    assert!((60..70).contains(&frames), "{frames}");

    let mut pace = Pace::default();
    let late = |pace: &mut Pace, at: u64, frame| pace.wait(start + ms(at), frame, HIDDEN_GAP);
    assert_eq!(late(&mut pace, 0, 0), Some(ms(0)));
    let planned = (1..100).filter_map(|at| late(&mut pace, at, 0)).collect::<Vec<_>>();
    assert_eq!(planned.len(), 1, "one frame is planned while hidden");
    assert!(planned[0] > ms(400));
    assert!(late(&mut pace, 100, 1).is_some_and(|w| w > ms(300)), "a frame that ran in between plans it again");
    assert!(pace.wait(start + ms(101), 2, SHOWN_GAP).is_some_and(|w| w <= SHOWN_GAP), "showing the terminal ends the wait");

    let (ctx, delays) = (egui::Context::default(), Arc::new(Mutex::new(vec![])));
    let seen = delays.clone();
    ctx.set_request_repaint_callback(move |info| seen.lock().unwrap().push(info.delay));
    let now = Instant::now();
    let pace = Mutex::new(Pace { next: Some(now + ms(10_000)), ..Default::default() });
    let shared = Shared { pace, written: AtomicU64::new(0), drawn: AtomicU64::new(0), exited: AtomicBool::new(false), title: Mutex::default(), sender: Mutex::default(), code: Mutex::default(), window: Mutex::new(START), bells: AtomicU64::new(0), typed: Mutex::default(), entered: AtomicBool::new(false) };
    (0..4).for_each(|_| ctx.run_ui(Default::default(), |_| {}).textures_delta.clear());
    delays.lock().unwrap().clear();
    Proxy { ctx, shared: Arc::new(shared) }.output();
    assert!(delays.lock().unwrap()[0] > ms(10), "egui takes a frame's time off each delay: {delays:?}");
}

#[test]
fn encodes_keys() {
    let none = Modifiers::NONE;
    assert_eq!(encode_key(Key::ArrowUp, none, false, false).unwrap(), b"\x1b[A");
    assert_eq!(encode_key(Key::ArrowUp, none, true, false).unwrap(), b"\x1bOA");
    assert_eq!(encode_key(Key::ArrowLeft, Modifiers::CTRL, true, false).unwrap(), b"\x1b[1;5D");
    assert_eq!(encode_key(Key::Delete, Modifiers::SHIFT, false, false).unwrap(), b"\x1b[3;2~");
    assert_eq!(encode_key(Key::Delete, Modifiers::CTRL, false, false).unwrap(), b"\x1bd");
    let line: Vec<char> = "git  commit -m".chars().collect();
    assert_eq!((word_step(&line, 0, true, true), word_step(&line, 3, true, true), word_step(&line, 14, false, true)), (3, 11, 13));
    assert_eq!((word_step(&line, 11, false, true), word_step(&line, 5, true, false), word_step(&line, 0, false, false)), (5, 6, 0));
    assert_eq!(encode_key(Key::F1, none, false, false).unwrap(), b"\x1bOP");
    assert_eq!(encode_key(Key::F5, none, false, false).unwrap(), b"\x1b[15~");
    assert_eq!(encode_key(Key::D, Modifiers::CTRL, false, false).unwrap(), [4]);
    assert_eq!(encode_key(Key::B, Modifiers::ALT, false, false).unwrap(), b"\x1bb");
    assert_eq!(encode_key(Key::Tab, Modifiers::SHIFT, false, false).unwrap(), b"\x1b[Z");
    assert_eq!(encode_key(Key::Backspace, none, false, false).unwrap(), [0x7f]);
    assert!(encode_key(Key::A, none, false, false).is_none());
    let ctrl_shift = Modifiers { ctrl: true, shift: true, ..Default::default() };
    assert_eq!([(Key::Slash, Modifiers::CTRL), (Key::Minus, ctrl_shift), (Key::Num6, Modifiers::CTRL)].map(|(key, m)| encode_key(key, m, false, false).unwrap()), [[0x1f], [0x1f], [0x1e]]);
    assert_eq!(encode_wheel(true, 4, 9, true), b"\x1b[<64;5;10M");
    assert_eq!(encode_wheel(false, 0, 0, false), b"\x1b[Ma!!");
}

#[test]
fn word_deletion_bytes_follow_the_shell() {
    let native_byte = if cfg!(windows) { 0x08 } else { 0x17 };
    for (program, expected) in [
        ("cmd", native_byte), ("PowerShell.EXE", native_byte), ("C:/Program Files/PowerShell/7/pwsh.exe", native_byte),
        ("wsl.exe", 0x17), ("bash", 0x17), ("zsh", 0x17), ("fish", 0x17), ("ssh.exe", 0x17),
    ] {
        let native = windows_word_erase(program);
        assert_eq!(encode_key(Key::Backspace, Modifiers::CTRL, false, native).unwrap(), [expected], "{program}");
        assert_eq!(encode_key(Key::Delete, Modifiers::CTRL, false, native).unwrap(), b"\x1bd", "{program}");
    }
}

#[test]
fn a_letter_with_alt_or_altgr_is_sent_once() {
    let pair = |key, modifiers, text: &str| vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }, Event::Text(text.into())];
    let sent = |mut events: Vec<Event>, mac| {
        one_for_alt(&mut events, mac);
        events.into_iter().fold(Vec::<u8>::new(), |mut sent, event| {
            match event {
                Event::Key { key, modifiers, .. } => sent.extend(encode_key(key, modifiers, false, false).unwrap_or_default()),
                Event::Text(text) => sent.extend(text.into_bytes()),
                _ => {}
            }
            sent
        })
    };
    assert_eq!(sent(pair(Key::B, Modifiers::ALT, "b"), false), b"\x1bb");
    assert_eq!(sent(pair(Key::Num1, Modifiers::ALT, "1"), false), b"1");
    assert_eq!(sent(pair(Key::Period, Modifiers::ALT, "."), false), b"\x1b.");
    assert_eq!(sent(pair(Key::L, Modifiers::ALT, "@"), true), b"@");
    for (key, text) in [(Key::Q, "@"), (Key::Num7, "{"), (Key::OpenBracket, "["), (Key::Backslash, "\\")] {
        assert_eq!(sent(pair(key, Modifiers::NONE, text), false), text.as_bytes());
    }
}

#[test]
fn maps_colours_and_netstat() {
    let theme = Theme::dark();
    assert_eq!(xterm_color(16), Color32::from_rgb(0, 0, 0));
    assert_eq!(xterm_color(196), Color32::from_rgb(255, 0, 0));
    assert_eq!(xterm_color(244), Color32::from_rgb(128, 128, 128));
    assert_eq!(resolve(AnsiColor::Indexed(2), &theme), Some(theme.ansi[2]));
    assert_eq!(resolve(AnsiColor::Named(NamedColor::Background), &theme), None);
    assert_eq!(resolve(AnsiColor::Named(NamedColor::Foreground), &theme), Some(theme.text));
    let rows = parse_netstat("  TCP    0.0.0.0:135   0.0.0.0:0   LISTENING   1234\n  TCP    [::]:8080   [::]:0   LISTENING   77\n  TCP  1.2.3.4:5  6.7.8.9:1  ESTABLISHED  9\n");
    assert_eq!(rows, vec![("0.0.0.0".into(), 135, "1234".into()), ("[::]".into(), 8080, "77".into())]);
    let german = parse_netstat("  TCP    0.0.0.0:135   0.0.0.0:0   ABHÖREN   1234\n  TCP  1.2.3.4:5  6.7.8.9:10  HERGESTELLT  9\n  TCP    [::]:80   [::]:0   À l'écoute   5\n");
    assert_eq!(german, vec![("0.0.0.0".into(), 135, "1234".into()), ("[::]".into(), 80, "5".into())]);
    let mac = "COMMAND     PID USER   FD   TYPE             DEVICE SIZE/OFF NODE NAME\nnode       4242  joe   23u  IPv6 0x1234567890abcdef      0t0  TCP *:3000 (LISTEN)\nCode\\x20Helper 77 joe 5u IPv4 0x1 0t0 TCP 127.0.0.1:80 (LISTEN)\n";
    let mac: Vec<_> = parse_lsof(mac).into_iter().map(|r| (r.port, r.address, r.pid, r.process)).collect();
    assert_eq!(mac, vec![(80, "127.0.0.1".into(), "77".into(), "Code Helper".into()), (3000, "*".into(), "4242".into(), "node".into())]);
}

#[test]
fn lists_each_process_on_a_port_and_names_the_one_a_fix_ends() {
    let row = |port, address: &str, pid: &str, process: &str| PortRow { port, address: address.into(), pid: pid.into(), process: process.into() };
    let rows = one_per_process(vec![row(80, "0.0.0.0", "9", "web"), row(3000, "127.0.0.1", "77", "node"), row(3000, "0.0.0.0", "8", "proxy"), row(80, "[::]", "9", "web")]);
    assert_eq!(rows, [row(80, "0.0.0.0", "9", "web"), row(3000, "127.0.0.1", "77", "node"), row(3000, "0.0.0.0", "8", "proxy")]);
    let ss = "LISTEN 0 511 *:3000 *:* users:((\"Web Content (1)\",pid=42,fd=3),(\"node\",pid=43,fd=3))\nLISTEN 0 128 127.0.0.1:631 0.0.0.0:*\nLISTEN 0 5 [::1]:5432 [::]:* users:((\"postgres\",pid=7,fd=5))\n";
    let found = parse_ss(ss);
    assert_eq!(found, [row(631, "127.0.0.1", "", ""), row(3000, "*", "42", "Web Content (1)"), row(3000, "*", "43", "node"), row(5432, "[::1]", "7", "postgres")]);
    let labels = |port, rows: &[PortRow]| owners(port, rows).into_iter().map(|o| o.0).collect::<Vec<_>>();
    assert_eq!(labels(3000, &found), ["Free port 3000: stop Web Content (1) (PID 42)", "Free port 3000: stop node (PID 43)"]);
    assert_eq!(owners(5432, &found)[0].1, Fix::Stop { port: 5432, pid: "7".into(), process: "postgres".into() });
    assert!(labels(631, &found)[0].contains("another user") && labels(1, &found)[0].contains("No process"));
}

#[test]
fn a_server_on_the_ipv6_loopback_is_listed_and_named() {
    let Ok(listener) = std::net::TcpListener::bind("[::1]:0") else { return };
    let port = listener.local_addr().unwrap().port();
    let rows = list_ports();
    if rows.is_empty() && !cfg!(windows) {
        return;
    }
    let row = rows.iter().find(|r| r.port == port).expect("the port is listed");
    assert_eq!(row.pid, std::process::id().to_string());
    assert!(!row.process.is_empty());
}

#[test]
fn the_ports_list_follows_servers_that_start() {
    if list_ports().is_empty() {
        return;
    }
    let (ctx, theme) = (egui::Context::default(), Theme::dark());
    let area = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0));
    let mut panel = BottomPanel::new();
    let mut listed = |port: u16, age: Duration| {
        panel.ports_at = Instant::now().checked_sub(age);
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(20) {
            let input = egui::RawInput { screen_rect: Some(area), focused: true, ..Default::default() };
            ctx.run_ui(input, |ui| panel.ports_ui(ui, area, &theme, &mut vec![])).textures_delta.clear();
            if panel.ports.iter().any(|r| r.port == port) {
                return true;
            }
            if age.is_zero() && !panel.ports.is_empty() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    };
    assert!(!listed(0, Duration::ZERO));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(!listed(port, Duration::ZERO), "a fresh list is kept");
    assert!(listed(port, PORTS_EVERY), "an old one is read again");
}

#[test]
fn a_port_is_freed_only_after_its_process_is_named() {
    let ctx = egui::Context::default();
    let (program, args): (&str, Vec<String>) = if cfg!(windows) { ("cmd.exe", vec![]) } else { ("sh", vec![]) };
    let mut terminal = Terminal::spawn(1, "test", program, &args, None, ctx.clone()).unwrap();
    terminal.fixes = (0, vec![("Free port 1".into(), Fix::FreePort(1))]);
    let (tx, rx) = std::sync::mpsc::channel();
    terminal.open_fixes(None, &ctx);
    terminal.looking = Some(rx);
    terminal.accept(0);
    terminal.name_port_owners();
    assert!(terminal.pick.as_ref().unwrap().rows[0].0.contains("looking"), "nothing is ended while its name is unknown");
    tx.send(vec![PortRow { port: 1, address: "*".into(), pid: "4294967294".into(), process: "web".into() }]).unwrap();
    terminal.name_port_owners();
    assert_eq!(terminal.pick.as_ref().unwrap().rows[0].0, "Free port 1: stop web (PID 4294967294)");
    terminal.open_fixes(None, &ctx);
    terminal.pick = None;
    terminal.name_port_owners();
    assert!(terminal.looking.is_none());
}

#[test]
fn runs_a_real_shell() {
    let ctx = egui::Context::default();
    let (program, args): (&str, Vec<String>) = if cfg!(windows) { ("cmd.exe", vec![]) } else { ("sh", vec![]) };
    let terminal = Terminal::spawn(1, "test", program, &args, None, ctx).unwrap();
    terminal.write(b"echo halo-abc123\r".to_vec());
    let started = std::time::Instant::now();
    let mut seen = false;
    while started.elapsed() < std::time::Duration::from_secs(15) && !seen {
        std::thread::sleep(std::time::Duration::from_millis(50));
        let term = terminal.term.lock();
        let text: String = term.renderable_content().display_iter.map(|c| c.c).collect();
        seen = text.matches("halo-abc123").count() >= 2;
    }
    assert!(seen);
    assert!(terminal.is_alive());
    assert!(Terminal::spawn(2, "bad", "halo-no-such-program-xyz", &[], None, egui::Context::default()).is_err());
}

#[test]
fn a_task_that_ends_at_once_keeps_its_output() {
    let ctx = egui::Context::default();
    let line = "echo halo-one&& echo halo-two";
    let (program, args) = if cfg!(windows) { ("cmd.exe", ["/d", "/c", line]) } else { ("sh", ["-e", "-c", line]) };
    let args = args.map(str::to_owned);
    let start = |id| Terminal::start(id, "t", program, &args, &HashMap::new(), None, Some("t"), "", Backend::Local, ctx.clone()).unwrap();
    let tasks: Vec<Terminal> = (0..12).map(start).collect();
    for task in &tasks {
        let started = Instant::now();
        while task.exit_code().is_none() {
            assert!(started.elapsed().as_secs() < 90, "{}", task.text());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(task.snapshot(true).0.iter().filter(|l| !l.is_empty()).collect::<Vec<_>>(), ["halo-one", "halo-two"]);
    }
}

#[test]
fn pastes_selects_with_shift_arrows_and_copies() {
    let ctx = egui::Context::default();
    let (program, args): (&str, Vec<String>) = if cfg!(windows) { ("cmd.exe", vec![]) } else { ("sh", vec![]) };
    let mut terminal = Terminal::spawn(1, "test", program, &args, None, ctx.clone()).unwrap();
    let theme = Theme::dark();
    let frame = |terminal: &mut Terminal, events: Vec<Event>| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 400.0))), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| terminal.ui(ui, &theme, 14.0, &mut vec![]));
        out.textures_delta.clear();
        out.platform_output
    };
    frame(&mut terminal, vec![]);
    frame(&mut terminal, vec![]);
    let started = std::time::Instant::now();
    let typed = |t: &Terminal| t.text().contains("halo-paste-word");
    frame(&mut terminal, vec![Event::Paste("echo halo-paste-word".into())]);
    while !typed(&terminal) && started.elapsed().as_secs() < 15 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(typed(&terminal), "{}", terminal.text());
    std::thread::sleep(std::time::Duration::from_millis(200));
    let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    let word_left = Modifiers { ctrl: true, shift: true, command: true, ..Default::default() };
    frame(&mut terminal, vec![key(Key::ArrowLeft, word_left)]);
    assert_eq!(terminal.selection().as_deref(), Some("word"));
    frame(&mut terminal, vec![key(Key::ArrowLeft, word_left), key(Key::ArrowRight, Modifiers::SHIFT)]);
    assert_eq!(terminal.selection().as_deref(), Some("aste-word"));
    let out = frame(&mut terminal, vec![Event::Copy]);
    assert!(out.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == "aste-word")));
    assert_eq!(terminal.selection(), None);
    for event in [key(Key::ArrowRight, Modifiers::NONE), key(Key::ArrowRight, Modifiers::CTRL), Event::Text("x".into())] {
        frame(&mut terminal, vec![key(Key::ArrowLeft, word_left)]);
        assert!(terminal.selection().is_some());
        frame(&mut terminal, vec![event]);
        assert!(terminal.term.lock().selection.is_none());
    }
}

#[test]
fn text_from_an_input_method_is_typed_once() {
    let ctx = egui::Context::default();
    let (program, args): (&str, Vec<String>) = if cfg!(windows) { ("cmd.exe", vec![]) } else { ("sh", vec![]) };
    let mut terminal = Terminal::spawn(1, "test", program, &args, None, ctx.clone()).unwrap();
    let theme = Theme::dark();
    let frame = |terminal: &mut Terminal, events: Vec<Event>| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0))), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| terminal.ui(ui, &theme, 14.0, &mut vec![]));
        out.textures_delta.clear();
        out.platform_output.ime
    };
    frame(&mut terminal, vec![]);
    frame(&mut terminal, vec![]);
    frame(&mut terminal, vec![Event::Ime(egui::ImeEvent::Commit("halo-ime-word".into()))]);
    let started = std::time::Instant::now();
    while !terminal.text().contains("halo-ime-word") && started.elapsed().as_secs() < 15 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(terminal.text().matches("halo-ime-word").count(), 1);
    let caret = frame(&mut terminal, vec![]).unwrap().rect;
    assert!(caret.left() > 13.0 * 6.0 && caret.height() > 10.0);
}

#[test]
fn a_keyboard_selection_ends_when_the_terminal_shrinks() {
    let ctx = egui::Context::default();
    let (program, args): (&str, Vec<String>) = if cfg!(windows) { ("cmd.exe", vec![]) } else { ("sh", vec![]) };
    let mut terminal = Terminal::spawn(1, "test", program, &args, None, ctx.clone()).unwrap();
    let theme = Theme::dark();
    let left = Event::Key { key: Key::ArrowLeft, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::SHIFT };
    for (height, events) in [(600.0, vec![]), (600.0, vec![]), (600.0, vec![left.clone()]), (60.0, vec![left.clone()]), (60.0, vec![left])] {
        crate::terminal_restore::print(&mut terminal.term.lock(), &"\r\n".repeat(60));
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, height))), events, focused: true, ..Default::default() };
        ctx.run_ui(input, |ui| terminal.ui(ui, &theme, 14.0, &mut vec![])).textures_delta.clear();
        let rows = terminal.term.lock().screen_lines() as i32;
        assert!(terminal.key_sel.is_none_or(|p| p.line.0 < rows));
    }
    assert!(terminal.key_sel.is_some());
}

#[test]
fn double_press_drags_select_by_word() {
    let ctx = egui::Context::default();
    let (program, args): (&str, Vec<String>) = if cfg!(windows) { ("cmd.exe", vec![]) } else { ("sh", vec![]) };
    let mut terminal = Terminal::spawn(1, "test", program, &args, None, ctx.clone()).unwrap();
    let theme = Theme::dark();
    let frame = |terminal: &mut Terminal, events: Vec<Event>| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 400.0))), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| terminal.ui(ui, &theme, 14.0, &mut vec![]));
        out.textures_delta.clear();
    };
    frame(&mut terminal, vec![]);
    frame(&mut terminal, vec![]);
    terminal.write(b"echo alpha beta gamma\r".to_vec());
    let row_of = |t: &Terminal| {
        let term = t.term.lock();
        (0..t.size.1 as i32).find(|&r| term.bounds_to_string(Point::new(Line(r), Column(0)), Point::new(Line(r), term.last_column())).trim_end() == "alpha beta gamma")
    };
    assert!(wait_for(|| row_of(&terminal).is_some()), "{}", terminal.text());
    let row = row_of(&terminal).unwrap() as f32;
    let rect = ctx.read_response(Id::new(("terminal", 1u64))).unwrap().rect;
    let font = FontId::monospace(14.0);
    let (cw, rh) = ctx.fonts_mut(|f| (f.glyph_width(&font, 'm'), f.row_height(&font)));
    let cell = egui::vec2(cw, (rh * look().line_height.clamp(1.0, 3.0)).round());
    let at = |col: f32| rect.min + egui::vec2(col * cell.x, (row + 0.5) * cell.y);
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let drag = |terminal: &mut Terminal, from: Pos2, to: Option<Pos2>| {
        frame(terminal, vec![Event::PointerMoved(from)]);
        frame(terminal, vec![button(from, true)]);
        frame(terminal, vec![button(from, false)]);
        frame(terminal, vec![button(from, true)]);
        let pressed = terminal.selection();
        if let Some(to) = to {
            frame(terminal, vec![Event::PointerMoved(to)]);
            frame(terminal, vec![]);
        }
        frame(terminal, vec![button(to.unwrap_or(from), false)]);
        for _ in 0..30 {
            frame(terminal, vec![]);
        }
        pressed
    };
    assert_eq!(drag(&mut terminal, at(7.5), Some(at(13.5))).as_deref(), Some("beta"));
    assert_eq!(terminal.selection().as_deref(), Some("beta gamma"));
    drag(&mut terminal, at(7.5), Some(at(2.5)));
    assert_eq!(terminal.selection().as_deref(), Some("alpha beta"));
    drag(&mut terminal, at(7.5), None);
    assert_eq!(terminal.selection().as_deref(), Some("beta"));
}

#[test]
fn dragging_a_selection_past_the_top_scrolls_back_and_keeps_it() {
    let ctx = egui::Context::default();
    let (program, args): (&str, Vec<String>) = if cfg!(windows) { ("cmd.exe", vec![]) } else { ("sh", vec![]) };
    let mut terminal = Terminal::spawn(1, "test", program, &args, None, ctx.clone()).unwrap();
    let theme = Theme::dark();
    let frame = |terminal: &mut Terminal, events: Vec<Event>| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 300.0))), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| terminal.ui(ui, &theme, 14.0, &mut vec![]));
        out.textures_delta.clear();
    };
    frame(&mut terminal, vec![]);
    frame(&mut terminal, vec![]);
    terminal.write(if cfg!(windows) { b"for /L %i in (1,1,80) do @echo row%i\r".to_vec() } else { b"for i in $(seq 1 80); do echo row$i; done\r".to_vec() });
    assert!(wait_for(|| terminal.text().contains("row80")), "{}", terminal.text());
    std::thread::sleep(std::time::Duration::from_millis(200));
    let rect = ctx.read_response(Id::new(("terminal", 1u64))).unwrap().rect;
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let start = rect.center();
    frame(&mut terminal, vec![Event::PointerMoved(start)]);
    frame(&mut terminal, vec![button(start, true)]);
    frame(&mut terminal, vec![Event::PointerMoved(start - egui::vec2(0.0, 30.0))]);
    let above = pos2(start.x, rect.top() - 40.0);
    for _ in 0..6 {
        frame(&mut terminal, vec![Event::PointerMoved(above)]);
    }
    let scrolled = terminal.term.lock().grid().display_offset();
    frame(&mut terminal, vec![button(above, false)]);
    assert!(scrolled > 0, "the view scrolls back while the drag is above the terminal");
    assert!(terminal.selection().is_some_and(|s| s.lines().count() > 2));
}

fn integrated(program: &str, base: &[&str], lines: &[&str]) -> (Terminal, Vec<Record>, PathBuf) {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("halo-shell-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    assert!(crate::shell_integration::write_scripts(&dir));
    let base: Vec<String> = base.iter().map(|s| s.to_string()).collect();
    let (args, env) = crate::shell_integration::inject(program, &base, &dir).unwrap();
    let terminal = Terminal::spawn_with(1, "test", program, &args, Some(&dir.join("zsh")), &env, egui::Context::default()).unwrap();
    let finished = |t: &Terminal| t.integration.lock().unwrap().commands.iter().filter(|r| r.end.is_some()).count();
    let started = std::time::Instant::now();
    for (index, line) in lines.iter().enumerate() {
        while !(finished(&terminal) == index && terminal.integration.lock().unwrap().commands.len() > index) && started.elapsed().as_secs() < 90 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        terminal.write(format!("{line}\r"));
    }
    while finished(&terminal) < lines.len() && started.elapsed().as_secs() < 90 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let records = terminal.integration.lock().unwrap().commands.iter().filter(|r| r.end.is_some()).cloned().collect();
    (terminal, records, dir)
}

fn check_shell(program: &str, base: &[&str], fail: &str, code: i32) {
    let (terminal, done, dir) = integrated(program, base, &["cd ..", fail, "echo halo-out"]);
    let shown = |t: &Terminal| t.text();
    assert_eq!(done.iter().map(|r| (r.line.as_str(), r.exit)).collect::<Vec<_>>(), vec![("cd ..", Some(0)), (fail, Some(code)), ("echo halo-out", Some(0))], "{}", shown(&terminal));
    assert_eq!(terminal.cwd().and_then(|c| c.canonicalize().ok()), dir.canonicalize().ok());
    assert!(done[1].failed() && !terminal.failed());
    assert_eq!(terminal.recent()[0], "echo halo-out");
    assert_eq!(terminal.last_output().as_deref(), Some("halo-out"));
    drop(terminal);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn real_shells_report_commands_exit_codes_and_folders() {
    if cfg!(windows) {
        check_shell("powershell.exe", &["-NoLogo", "-NoProfile"], "cmd /c exit 3", 3);
    } else {
        check_shell("bash", &[], "(exit 3)", 3);
    }
    let git_bash = Path::new(r"C:\Program Files\Git\bin\bash.exe");
    if cfg!(windows) && git_bash.is_file() {
        check_shell(&git_bash.to_string_lossy(), &["--login", "-i"], "false", 1);
    }
}

#[test]
fn a_shell_hides_its_secret_and_keeps_the_status_for_custom_prompts() {
    let output = |t: &Terminal, word: &str| wait_for(|| t.text().lines().any(|l| l.contains(word) && !l.contains("echo") && !l.contains('{')));
    if cfg!(windows) {
        let lines = ["cmd /c echo %HALO_NONCE%halo-env", "$__HaloState.Prompt = { if ($?) { 'good> ' } else { 'halo-bad> ' } }", "Get-Item halo-missing"];
        let (terminal, _, dir) = integrated("powershell.exe", &["-NoLogo", "-NoProfile"], &lines);
        assert!(output(&terminal, "%HALO_NONCE%halo-env") && output(&terminal, "halo-bad>"), "{}", terminal.text());
        drop(terminal);
        let _ = std::fs::remove_dir_all(dir);
    }
    let bash = if cfg!(windows) { r"C:\Program Files\Git\bin\bash.exe" } else { "bash" };
    if cfg!(windows) && !Path::new(bash).is_file() {
        return;
    }
    let forged = "printf '\\e]633;E;halo-forged\\a\\e]633;P;Cwd=/halo-forged\\a'";
    let lines = [
        "sh -c 'echo \"[$HALO_NONCE]halo-env\"'", "PROMPT_COMMAND='__halo_save_status; LAST=$?; __halo_precmd'", "false", "echo \"halo-last-$LAST\"", forged,
        "HISTCONTROL=ignoreboth", "echo one; true", " echo hidden", "echo one; true", "echo one; true", "echo 'a;b'",
    ];
    let (terminal, done, dir) = integrated(bash, &["--login", "-i"], &lines);
    assert!(output(&terminal, "[]halo-env") && output(&terminal, "halo-last-1"), "{}", terminal.text());
    let seen: Vec<&str> = done.iter().skip(4).map(|r| r.line.as_str()).collect();
    assert_eq!(seen, [forged, "HISTCONTROL=ignoreboth", "echo one; true", "", "echo one; true", "echo one; true", "echo 'a;b'"]);
    assert!(!terminal.recent().iter().any(|l| l == "halo-forged") && !terminal.cwd().unwrap().ends_with("halo-forged"));

    let line = "printf '%s-' halo\nprintf '%s-' multi".to_owned();
    assert!(wait_for(|| terminal.bracketed()), "the shell takes a pasted block as a whole");
    let mut terminal = terminal;
    terminal.integration.lock().unwrap().restored = vec![line.clone()];
    terminal.write("printf '%s-' halo");
    assert!(wait_for(|| terminal.typed().as_deref() == Some("printf '%s-' halo")), "{}", terminal.text());
    terminal.refresh_suggest();
    let count = terminal.integration.lock().unwrap().commands.len();
    terminal.accept(0);
    assert!(wait_for(|| terminal.text().ends_with("multi")), "{}", terminal.text());
    std::thread::sleep(Duration::from_millis(500));
    assert!(terminal.integration.lock().unwrap().commands.len() == count && terminal.input().is_some(), "accepting a line does not run it\n{}", terminal.text());
    terminal.write("\r");
    assert!(wait_for(|| terminal.text().contains("halo-multi-")), "{}", terminal.text());
    drop(terminal);
    let _ = std::fs::remove_dir_all(dir);
}

fn edit_keys(program: &str, base: &[&str]) {
    let (mut terminal, _, dir) = integrated(program, base, &["echo first"]);
    terminal.profile = Some(ShellProfile { name: "test".into(), program: program.into(), args: vec![] });
    let ctx = egui::Context::default();
    let theme = Theme::dark();
    let frame = |terminal: &mut Terminal, events: Vec<Event>| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(700.0, 400.0))), events, focused: true, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| terminal.ui(ui, &theme, 14.0, &mut vec![]));
        out.textures_delta.clear();
        out.platform_output
    };
    let until = |terminal: &mut Terminal, what: &str, done: &dyn Fn(&Terminal) -> bool| {
        let started = std::time::Instant::now();
        while !done(terminal) {
            assert!(started.elapsed().as_secs() < 90, "{program}: timed out waiting for {what}: {:?}\n{}", terminal.input(), terminal.text());
            frame(terminal, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    let ctrl = Modifiers { ctrl: true, command: true, ..Default::default() };
    let at = |before, after| move |t: &Terminal| t.input().is_some_and(|i| (i.before, i.after) == (before, after));
    let long = format!("echo {}", "0123456789".repeat(16));

    until(&mut terminal, "the prompt", &at(0, 0));
    frame(&mut terminal, vec![Event::Text(long.clone())]);
    until(&mut terminal, "the typed line", &at(165, 0));
    terminal.pick = None;
    frame(&mut terminal, vec![key(Key::ArrowLeft, Modifiers::NONE); 150]);
    until(&mut terminal, "the caret to move left", &at(15, 150));
    terminal.pick = None;
    frame(&mut terminal, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    until(&mut terminal, "Down to reach the end", &at(165, 0));

    frame(&mut terminal, vec![key(Key::ArrowLeft, Modifiers::NONE); 150]);
    until(&mut terminal, "the caret to move left again", &at(15, 150));
    frame(&mut terminal, vec![Event::Copy]);
    until(&mut terminal, "a new prompt", &at(0, 0));
    let text = terminal.text().replace('\n', "");
    assert!(text.contains(&format!("{long}^C")), "{program}: the cancelled line stays whole\n{}", terminal.text());

    frame(&mut terminal, vec![Event::Text("echo one two".into())]);
    until(&mut terminal, "the second line", &at(12, 0));
    frame(&mut terminal, vec![key(Key::ArrowLeft, Modifiers::NONE); 3]);
    until(&mut terminal, "the caret inside the line", &at(9, 3));
    frame(&mut terminal, vec![key(Key::A, ctrl)]);
    assert_eq!(terminal.selection().as_deref(), Some("echo one two"));
    frame(&mut terminal, vec![Event::Text("ls".into())]);
    until(&mut terminal, "typing to replace the selection", &|t| t.typed().as_deref() == Some("ls"));
    assert_eq!((terminal.typed().as_deref(), terminal.selection()), (Some("ls"), None));
    frame(&mut terminal, vec![key(Key::A, ctrl)]);
    frame(&mut terminal, vec![key(Key::A, ctrl)]);
    assert!(terminal.selection().is_some_and(|s| s.contains("echo first") && s.contains("ls")), "a second press selects everything");
    frame(&mut terminal, vec![key(Key::Backspace, Modifiers::NONE)]);
    until(&mut terminal, "a plain backspace", &at(1, 0));
    frame(&mut terminal, vec![key(Key::A, ctrl)]);
    let cut = frame(&mut terminal, vec![Event::Cut]);
    assert!(cut.commands.iter().any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == "l")));
    until(&mut terminal, "the cut", &at(0, 0));

    terminal.pick = None;
    frame(&mut terminal, vec![key(Key::ArrowUp, Modifiers::NONE)]);
    until(&mut terminal, "the last command", &|t| t.typed().is_some_and(|t| t == "echo first"));
    terminal.pick = None;
    frame(&mut terminal, vec![key(Key::ArrowLeft, Modifiers::NONE)]);
    until(&mut terminal, "the caret inside the recalled line", &at(9, 1));
    terminal.pick = None;
    frame(&mut terminal, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    if terminal.shell_selects() {
        until(&mut terminal, "Down to reach the end of the recalled line", &at(10, 0));
    } else {
        until(&mut terminal, "Down to leave the history", &at(0, 0));
        frame(&mut terminal, vec![Event::Text("PS1+='\\[\\e7\\e[999C\\e[2Drp\\e8\\]'\r".into())]);
        until(&mut terminal, "a right-hand prompt", &|t| t.text().ends_with(" rp") && at(0, 0)(t));
        frame(&mut terminal, vec![Event::Text("ls".into())]);
        until(&mut terminal, "typing beside the right-hand prompt", &at(2, 0));
    }
    drop(terminal);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn down_ctrl_a_and_ctrl_c_edit_the_typed_line() {
    let git_bash = Path::new(r"C:\Program Files\Git\bin\bash.exe");
    if !cfg!(windows) {
        edit_keys("bash", &[]);
    } else if git_bash.is_file() {
        edit_keys(&git_bash.to_string_lossy(), &["--login", "-i"]);
    }
}

#[cfg(windows)]
#[test]
fn down_ctrl_a_and_ctrl_c_edit_the_typed_line_in_powershell() {
    edit_keys("powershell.exe", &["-NoLogo", "-NoProfile"]);
}

#[test]
#[ignore = "needs the Ubuntu-24.04 WSL distro"]
fn down_ctrl_a_and_ctrl_c_edit_the_typed_line_in_wsl() {
    edit_keys("wsl.exe", &["-d", "Ubuntu-24.04"]);
}

#[test]
fn renames_and_colours_the_active_terminal() {
    let ctx = egui::Context::default();
    let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    let settings = Settings { terminals: vec![ShellProfile { name: "test".into(), program: shell.into(), args: vec![] }], default_terminal: "test".into(), ..Settings::default() };
    let mut panel = BottomPanel::new();
    panel.exec(&Command::NewTerminal, &settings, None, &ctx);
    assert!(panel.exec(&Command::RenameTerminal, &settings, None, &ctx));
    assert_eq!(panel.renaming.as_ref().map(|r| (r.1.as_str(), r.2)), Some(("test", true)));
    panel.exec(&Command::SetTerminalColor(Some(1)), &settings, None, &ctx);
    let theme = Theme::dark();
    let pane = panel.active_pane().unwrap();
    assert_eq!((pane.color, pane.tint(&theme)), (Some(1), theme.ansi[1]));
    pane.label = Some("build".into());
    assert_eq!(pane.title(), "build");
    pane.label = None;
    assert_ne!(pane.title(), "build");
}

fn wait_for(what: impl Fn() -> bool) -> bool {
    let started = std::time::Instant::now();
    while !what() && started.elapsed() < std::time::Duration::from_secs(20) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    what()
}

#[test]
fn saves_terminals_and_restores_them_in_place() {
    let ctx = egui::Context::default();
    let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    let settings = Settings { terminals: vec![ShellProfile { name: "test".into(), program: shell.into(), args: vec![] }], default_terminal: "test".into(), ..Settings::default() };
    let base = std::env::temp_dir().join(format!("halo-persist-restore-{}", std::process::id()));
    let folder = std::env::temp_dir();
    let (mut panel, mut editors) = (BottomPanel::new(), crate::editor::Editors::new());
    panel.exec(&Command::NewTerminal, &settings, Some(&folder), &ctx);
    panel.exec(&Command::SplitTerminal, &settings, Some(&folder), &ctx);
    panel.exec(&Command::NewTerminal, &settings, Some(&folder), &ctx);
    for (g, p, line) in [(0, 0, "echo halo-one"), (0, 1, "echo halo-two"), (1, 0, "echo halo-three")] {
        panel.groups[g].panes[p].write(format!("{line}\r"));
    }
    let word = |p: &BottomPanel, g: usize, i: usize, w: &str| p.groups[g].panes[i].text().matches(w).count() >= 2;
    assert!(wait_for(|| word(&panel, 0, 0, "halo-one") && word(&panel, 0, 1, "halo-two") && word(&panel, 1, 0, "halo-three")));
    editors.add_terminal(panel.take_active().unwrap());
    let first = &mut panel.groups[0].panes[0];
    (first.label, first.color) = (Some("build".into()), Some(2));
    first.integration.lock().unwrap().restored = vec!["make".into()];
    panel.groups[0].active = 0;
    crate::terminal_restore::save_in(&base, &panel, &editors, &settings, Some(&folder));
    drop((panel, editors));

    let (mut panel, mut editors) = (BottomPanel::new(), crate::editor::Editors::new());
    crate::terminal_restore::restore_in(&base, &mut panel, &mut editors, &settings, Some(&folder), &ctx);
    assert_eq!((panel.groups.len(), panel.groups[0].panes.len(), panel.groups[0].active), (1, 2, 0));
    let first = &panel.groups[0].panes[0];
    assert_eq!((first.label.as_deref(), first.color, first.title()), (Some("build"), Some(2), "build".to_owned()));
    assert!(first.text().contains("halo-one") && first.text().contains(crate::terminal_restore::MARKER));
    assert!(panel.groups[0].panes[1].text().contains("halo-two"));
    let tabs = editors.terminal_tabs();
    assert_eq!(tabs.len(), 1);
    assert!(tabs[0].3.text().contains("halo-three") && !tabs[0].3.text().contains("halo-one"));
    assert!(wait_for(|| panel.groups[0].panes[0].is_alive() && panel.groups[0].panes[0].text().lines().count() > 3));
    assert_eq!(panel.recent(), vec!["make".to_owned()]);
    assert!(panel.exec(&Command::ClearRestoredHistory, &settings, None, &ctx));
    let text = panel.groups[0].panes[0].text();
    assert!(!text.contains("halo-one") && !text.contains(crate::terminal_restore::MARKER), "{text}");
    assert!(panel.recent().is_empty());
    drop((panel, editors));
    let _ = std::fs::remove_dir_all(base);
}

#[cfg(windows)]
#[test]
fn a_kept_alive_shell_survives_a_detach_and_follows_resizes() {
    let hosts = crate::termhost::tests::Hosts::new("terminal");
    let ctx = egui::Context::default();
    let first = Terminal::start(1, "test", "cmd.exe", &[], &HashMap::new(), None, None, "", Backend::Start(&hosts.dir, 1000), ctx.clone()).unwrap();
    let id = first.host.as_ref().unwrap().id.clone();
    let pid = hosts.pid(&id);
    first.write("set HALO_KEEP=kept\r");
    first.write("echo halo-before\r");
    assert!(wait_for(|| first.text().matches("halo-before").count() >= 2), "{}", first.text());
    drop(first);
    let started = std::time::Instant::now();
    let (remote, hosted) = loop {
        match crate::termhost::attach(&hosts.dir, &id, START) {
            Ok(found) => break found,
            Err(error) => {
                assert!(started.elapsed().as_secs() < 20, "{error}");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    };
    let second = Terminal::start(2, "test", "cmd.exe", &[], &HashMap::new(), None, None, "", Backend::Attach(remote, hosted), ctx).unwrap();
    assert!(wait_for(|| second.text().contains("halo-before")), "{}", second.text());
    second.write("echo %HALO_KEEP%-again\r");
    assert!(wait_for(|| second.text().contains("kept-again")), "{}", second.text());
    second.term.lock().resize(Size { cols: 100, rows: 30 });
    let _ = second.sender.send(Msg::Resize(WindowSize { num_lines: 30, num_cols: 100, cell_width: 8, cell_height: 16 }));
    second.write("mode con\r");
    let wide = |t: &Terminal| t.text().lines().any(|l| l.contains("Columns:") && l.trim_end().ends_with("100"));
    assert!(wait_for(|| wide(&second)), "{}", second.text());
    second.write("exit 3\r");
    assert!(wait_for(|| !second.is_alive()));
    assert_eq!(second.exit_code(), Some(3));
    assert!(hosts.gone(&id, pid));
}

#[cfg(windows)]
#[test]
fn kept_alive_terminals_come_back_after_a_restart_end_when_killed_and_fall_back_without_a_host() {
    let ctx = egui::Context::default();
    let settings = Settings {
        terminals: vec![ShellProfile { name: "test".into(), program: "cmd.exe".into(), args: vec![] }],
        default_terminal: "test".into(),
        terminal_keep_alive: true,
        ..Settings::default()
    };
    let base = std::env::temp_dir().join(format!("halo-keep-restore-{}", std::process::id()));
    let folder = std::env::temp_dir();
    let dir = crate::terminal_restore::folder_dir(&base, Some(&folder));
    let hosts = crate::termhost::tests::Hosts::at(dir.join("hosts"));
    let (mut panel, mut editors) = (BottomPanel::new(), crate::editor::Editors::new());
    crate::terminal_restore::restore_in(&base, &mut panel, &mut editors, &settings, Some(&folder), &ctx);
    panel.exec(&Command::NewTerminal, &settings, Some(&folder), &ctx);
    let id = panel.groups[0].panes[0].host.as_ref().map(|h| h.id.clone()).expect("the new terminal runs in a host");
    let pid = hosts.pid(&id);
    panel.groups[0].panes[0].write("echo halo-kept\r");
    assert!(wait_for(|| panel.groups[0].panes[0].text().matches("halo-kept").count() >= 2));
    crate::terminal_restore::save_in(&base, &panel, &editors, &settings, Some(&folder));
    drop((panel, editors));
    std::thread::sleep(std::time::Duration::from_millis(500));

    let (mut panel, mut editors) = (BottomPanel::new(), crate::editor::Editors::new());
    crate::terminal_restore::restore_in(&base, &mut panel, &mut editors, &settings, Some(&folder), &ctx);
    let pane = &panel.groups[0].panes[0];
    assert_eq!(pane.host.as_ref().map(|h| h.id.as_str()), Some(id.as_str()));
    assert!(wait_for(|| pane.text().contains("halo-kept") && pane.text().contains("the shell kept running")), "{}", pane.text());
    panel.exec(&Command::KillTerminal, &settings, None, &ctx);
    assert!(panel.groups.is_empty() && hosts.gone(&id, pid));

    let blocked = base.join("file");
    std::fs::write(&blocked, "").unwrap();
    let local = Terminal::start(3, "test", "cmd.exe", &[], &HashMap::new(), None, None, "", Backend::Start(&blocked, 1000), ctx.clone()).unwrap();
    local.write("echo halo-local\r");
    assert!(local.host.is_none() && wait_for(|| local.text().matches("halo-local").count() >= 2));
    let saved = Saved { profile: settings.terminals.first().cloned(), text: "halo-old\r\n".into(), host: Some("00ff".into()), ..Default::default() };
    crate::terminal_restore::write_all(&dir, &[saved]);
    let (mut panel, mut editors) = (BottomPanel::new(), crate::editor::Editors::new());
    crate::terminal_restore::restore_in(&base, &mut panel, &mut editors, &settings, Some(&folder), &ctx);
    let pane = &panel.groups[0].panes[0];
    assert!(pane.text().contains("halo-old") && pane.text().contains(crate::terminal_restore::MARKER) && pane.host.is_some());
    let fresh = pane.host.as_ref().map(|h| h.id.clone()).unwrap();
    hosts.pid(&fresh);
    drop((panel, editors, local));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn leaving_a_folder_closes_idle_shells_so_the_next_one_starts_in_the_new_folder() {
    let ctx = egui::Context::default();
    let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    let settings = Settings { terminals: vec![ShellProfile { name: "test".into(), program: shell.into(), args: vec![] }], default_terminal: "test".into(), ..Settings::default() };
    let mut panel = BottomPanel::new();
    panel.exec(&Command::NewTerminal, &settings, Some(&std::env::temp_dir()), &ctx);
    assert!(panel.started && panel.groups.len() == 1);
    panel.leave_folder();
    assert!(!panel.started && panel.groups.is_empty());
}

#[test]
fn runs_lines_in_one_reused_terminal_and_mirrors_them() {
    let ctx = egui::Context::default();
    let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    let profile = ShellProfile { name: "test".into(), program: shell.into(), args: vec![] };
    let settings = Settings { terminals: vec![profile], default_terminal: "test".into(), ..Settings::default() };
    let mut panel = BottomPanel::new();
    panel.run("echo halo-run-1", &settings, None, &ctx);
    panel.run("echo halo-run-2", &settings, None, &ctx);
    assert_eq!(panel.groups.len(), 1);
    assert_eq!(panel.run_line, "echo halo-run-2");
    let mirrored = |p: &BottomPanel| p.groups[0].panes[0].text().matches("halo-run-2").count() >= 2;
    let started = std::time::Instant::now();
    while !mirrored(&panel) && started.elapsed() < std::time::Duration::from_secs(15) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(mirrored(&panel));
    let wsl = default_profile(&settings, Some(Path::new(r"\\wsl.localhost\Ubuntu\home\joe"))).unwrap();
    assert_eq!((wsl.program.as_str(), wsl.args.join(" ")), ("wsl.exe", "-d Ubuntu --cd /home/joe".to_owned()));
    let spaced = default_profile(&settings, Some(Path::new(r"\\wsl.localhost\Ubuntu\home\my app"))).unwrap();
    assert_eq!(spaced.args[3], if cfg!(windows) { "\"/home/my app\"" } else { "/home/my app" });
}

struct Screen {
    ctx: egui::Context,
    terminal: Terminal,
}

impl Screen {
    fn new() -> Self {
        let ctx = egui::Context::default();
        let terminal = Terminal::spawn(1, "test", if cfg!(windows) { "cmd.exe" } else { "sh" }, &[], None, ctx.clone()).unwrap();
        let mut screen = Self { ctx, terminal };
        (0..3).for_each(|_| drop(screen.frame(vec![])));
        assert!(wait_for(|| !screen.terminal.text().is_empty()));
        std::thread::sleep(Duration::from_millis(300));
        screen
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::PlatformOutput {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0))), events, focused: true, ..Default::default() };
        let mut out = self.ctx.run_ui(input, |ui| self.terminal.ui(ui, &Theme::dark(), 14.0, &mut vec![]));
        out.textures_delta.clear();
        out.platform_output
    }

    fn sends(&mut self, events: Vec<Event>) -> String {
        self.terminal.sent.lock().unwrap().clear();
        self.frame(events);
        String::from_utf8(std::mem::take(&mut *self.terminal.sent.lock().unwrap())).unwrap()
    }

    fn print(&self, text: &str) {
        crate::terminal_restore::print(&mut self.terminal.term.lock(), text);
    }

    fn prompt(&self, typed: &str) {
        self.print("\r\n$ ");
        let (row, column) = {
            let term = self.terminal.term.lock();
            (term.history_size() as i64 + term.grid().cursor.point.line.0 as i64, term.grid().cursor.point.column.0)
        };
        let mut integration = self.terminal.integration.lock().unwrap();
        integration.seen = true;
        let row = row + integration.dropped;
        integration.commands = vec![Record { prompt: row, command: Some(row), column, ..Default::default() }];
        drop(integration);
        self.print(typed);
    }

    fn at(&self, column: f32, row: f32) -> Pos2 {
        let (resp, cell) = self.terminal.hit.as_ref().unwrap();
        resp.rect.min + vec2(column * cell.x, row * cell.y)
    }

    fn select(&self, text: &str) {
        let term = &mut *self.terminal.term.lock();
        let rows = grid_rows(term, 0, term.bottommost_line().0);
        let found = |row: &[char]| row.iter().collect::<String>().find(text);
        let (row, from) = rows.iter().enumerate().find_map(|(r, (row, _))| Some((r, found(row)?))).unwrap();
        let mut selection = Selection::new(SelectionType::Simple, Point::new(Line(row as i32), Column(from)), Side::Left);
        selection.update(Point::new(Line(row as i32), Column(from + text.len() - 1)), Side::Right);
        term.selection = Some(selection);
    }
}

fn press(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

const CTRL: Modifiers = Modifiers { alt: false, ctrl: true, shift: false, mac_cmd: false, command: true };

fn letter(key: Key, text: &str) -> Vec<Event> {
    vec![press(key, Modifiers::NONE), Event::Text(text.into())]
}

#[test]
fn typing_replaces_the_selected_line_and_ends_an_output_selection() {
    let mut screen = Screen::new();
    screen.prompt("echo hi");
    screen.frame(vec![press(Key::A, CTRL)]);
    assert_eq!(screen.terminal.selection().as_deref(), Some("echo hi"));
    assert_eq!(screen.sends(letter(Key::L, "l")), format!("{}l", "\x7f".repeat(7)));
    assert!(screen.terminal.term.lock().selection.is_none());

    screen.select("echo");
    screen.frame(letter(Key::X, "x"));
    let copied = screen.frame(vec![Event::Copy]).commands;
    assert!(copied.is_empty() && screen.terminal.selection().is_none(), "typing ends the selection, so Ctrl+C interrupts");
}

#[test]
fn typing_and_pasting_return_to_the_prompt() {
    let mut screen = Screen::new();
    screen.print(&"line\r\n".repeat(200));
    for event in [Event::Text("x".into()), Event::Paste("x".into()), Event::Cut, Event::Copy] {
        screen.terminal.term.lock().scroll_display(Scroll::Delta(20));
        screen.frame(vec![event]);
        assert_eq!(screen.terminal.term.lock().grid().display_offset(), 0);
    }
}

#[test]
fn full_screen_programs_get_their_keys() {
    let mut screen = Screen::new();
    let keys = || vec![press(Key::ArrowLeft, Modifiers::SHIFT), press(Key::ArrowUp, CTRL), press(Key::Space, CTRL)];
    screen.prompt("echo hi");
    assert_eq!(screen.sends(keys()[..1].to_vec()), "");
    assert!(screen.terminal.selection().is_some());
    assert_eq!(screen.sends(keys()), "");
    screen.print("\x1b[?1049h");
    assert_eq!(screen.sends(keys()), "\x1b[1;2D\x1b[1;5A\0");
}

#[test]
fn down_stays_in_the_history_while_suggestions_show() {
    let mut screen = Screen::new();
    screen.prompt("echo hi");
    screen.frame(vec![]);
    let pick = || Pick { rows: vec![("a".into(), "", "", Choice::Fix(Fix::Run("a".into())))], selected: None, reveal: false, fixes: false, at: None };
    screen.terminal.pick = Some(pick());
    assert_eq!(screen.sends(vec![press(Key::ArrowUp, Modifiers::NONE)]), "\x1b[A");
    screen.terminal.pick = Some(pick());
    assert_eq!(screen.sends(vec![press(Key::ArrowDown, Modifiers::NONE)]), "\x1b[B");
    screen.terminal.pick = Some(pick());
    assert_eq!(screen.sends(vec![press(Key::ArrowDown, Modifiers::NONE)]), "");
    assert_eq!(screen.terminal.pick.as_ref().unwrap().selected, Some(0));
}

#[test]
fn programs_that_ask_for_the_mouse_get_clicks_and_drags() {
    use egui::PointerButton::{Primary, Secondary};
    let mut screen = Screen::new();
    let button = |pos, button, pressed, modifiers| Event::PointerButton { pos, button, pressed, modifiers };
    let (from, to) = (screen.at(3.5, 2.5), screen.at(9.5, 4.5));
    let gesture = |screen: &mut Screen, which, modifiers| {
        screen.sends(vec![Event::PointerMoved(from)]);
        let input = [vec![button(from, which, true, modifiers)], vec![Event::PointerMoved(to)], vec![button(to, which, false, modifiers)]];
        input.map(|events| screen.sends(events)).concat()
    };
    screen.print("\x1b[2J\x1b[Hone\r\ntwo\r\nthree four\r\nfive six\r\nseven eight\r\n");
    assert_eq!(gesture(&mut screen, Primary, Modifiers::NONE), "");
    assert!(screen.terminal.selection().is_some());
    screen.print("\x1b[?1000h\x1b[?1006h");
    assert_eq!(gesture(&mut screen, Primary, Modifiers::NONE), "\x1b[<0;4;3M\x1b[<0;10;5m");
    assert!(screen.terminal.selection().is_none());
    assert_eq!(gesture(&mut screen, Secondary, CTRL), "\x1b[<18;4;3M\x1b[<18;10;5m");
    screen.print("\x1b[?1002h");
    assert_eq!(gesture(&mut screen, Primary, Modifiers::NONE), "\x1b[<0;4;3M\x1b[<32;10;5M\x1b[<0;10;5m");
    assert_eq!(screen.sends(vec![Event::PointerMoved(from)]), "");
    screen.print("\x1b[?1003h");
    assert_eq!(screen.sends(vec![Event::PointerMoved(to)]), "\x1b[<35;10;5M");
    assert_eq!(gesture(&mut screen, Primary, Modifiers::SHIFT), "", "Shift keeps Halo's own selection");
    assert!(screen.terminal.selection().is_some());
    assert_eq!(encode_mouse(0, false, 0, 1, false), b"\x1b[M#!\"");
}

#[test]
fn a_drag_past_the_right_edge_takes_the_last_column() {
    let screen = Screen::new();
    let (resp, cell) = screen.terminal.hit.clone().unwrap();
    let last = screen.terminal.size.0 - 1;
    for (x, side) in [(last as f32 + 0.2, Side::Left), (last as f32 + 0.7, Side::Right), (last as f32 + 1.2, Side::Right), (last as f32 + 3.0, Side::Right)] {
        let (point, found) = screen.terminal.point_at(resp.rect, resp.rect.min + vec2(x * cell.x, 1.0), cell, 0);
        assert_eq!((point.column.0, found), (last, side), "{x}");
    }
}

fn with_look<T>(change: impl FnOnce(&mut Look), run: impl FnOnce() -> T) -> T {
    let before = look();
    let mut look = before.clone();
    change(&mut look);
    HERE.with_borrow_mut(|here| *here = Some(look));
    let out = run();
    HERE.with_borrow_mut(|here| *here = None);
    out
}

#[test]
fn right_click_copies_a_keyboard_selection_and_a_double_click_is_copied_on_selection() {
    let mut screen = Screen::new();
    screen.print("\x1b[2J\x1b[Halpha beta\r\n");
    let copied = |out: egui::PlatformOutput| out.commands.into_iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t) } else { None });
    let at = screen.at(7.5, 0.5);
    let click = |button| [true, false].map(|pressed| vec![Event::PointerButton { pos: at, button, pressed, modifiers: Modifiers::NONE }]);
    screen.frame(vec![Event::PointerMoved(at)]);
    with_look(|l| l.copy_on_select = true, || {
        let twice = [click(egui::PointerButton::Primary), click(egui::PointerButton::Primary)].concat();
        assert_eq!(twice.into_iter().map(|events| copied(screen.frame(events))).collect::<Vec<_>>(), [None, None, None, Some("beta".into())]);
    });
    screen.terminal.term.lock().selection = None;
    screen.prompt("echo hi");
    screen.frame(vec![press(Key::A, CTRL)]);
    with_look(|l| l.right_click = "copyPaste".into(), || {
        let out = click(egui::PointerButton::Secondary).map(|events| copied(screen.frame(events)));
        assert_eq!(out, [None, Some("echo hi".into())]);
    });
    assert_eq!(screen.sends(vec![press(Key::Backspace, Modifiers::NONE)]), "\x7f", "the line is no longer selected");
}

#[test]
fn accents_and_underlined_blanks_are_drawn_and_accents_are_found() {
    let mut screen = Screen::new();
    screen.print("\x1b[2J\x1b[He\u{301}t \x1b[4ma 漢\x1b[0m\r\n");
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0))), ..Default::default() };
    let mut out = screen.ctx.run_ui(input, |ui| screen.terminal.ui(ui, &Theme::dark(), 14.0, &mut vec![]));
    out.textures_delta.clear();
    let drawn: Vec<String> = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_owned()) } else { None }).collect();
    assert!(drawn.contains(&"e\u{301}".to_owned()), "{drawn:?}");
    let (left, cell) = (screen.at(0.0, 0.0).x, screen.terminal.hit.as_ref().unwrap().1.x);
    let line = |s: &egui::epaint::ClippedShape| if let egui::Shape::LineSegment { points, .. } = &s.shape { Some(points.map(|p| ((p.x - left) / cell).round() as i32)) } else { None };
    let lines: Vec<_> = out.shapes.iter().filter_map(line).collect();
    for cells in [[3, 4], [4, 5], [5, 7]] {
        assert!(lines.contains(&cells), "{lines:?}");
    }
    let (text, cells) = find_text(&screen.terminal.term.lock());
    let found = crate::terminal_find::search(&text, "e\u{301}t", false, false, false).unwrap();
    assert_eq!(crate::terminal_find::segments(&cells, found[0]), [(cells[found[0].0].0, 0, 2)]);
}

#[test]
fn a_program_that_did_not_end_by_itself_is_not_a_success() {
    #[cfg(unix)]
    assert_eq!([2, 0, 3 << 8].map(|raw| code_of(std::os::unix::process::ExitStatusExt::from_raw(raw))), [130, 0, 3]);
    #[cfg(windows)]
    assert_eq!([0, 3].map(|raw| code_of(std::os::windows::process::ExitStatusExt::from_raw(raw))), [0, 3]);
    let screen = Screen::new();
    assert_eq!(screen.terminal.exit_code(), None);
    screen.terminal.shared.exited.store(true, Ordering::Relaxed);
    assert_eq!(screen.terminal.exit_code(), Some(-1));
}

fn panel_of(shapes: &[usize]) -> (BottomPanel, Settings, egui::Context) {
    let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    let settings = Settings { terminals: vec![ShellProfile { name: "test".into(), program: shell.into(), args: vec![] }], default_terminal: "test".into(), ..Settings::default() };
    let (mut panel, ctx) = (BottomPanel::new(), egui::Context::default());
    for panes in shapes {
        panel.exec(&Command::NewTerminal, &settings, None, &ctx);
        (1..*panes).for_each(|_| _ = panel.exec(&Command::SplitTerminal, &settings, None, &ctx));
    }
    (panel, settings, ctx)
}

fn draw(panel: &mut BottomPanel, settings: &Settings, ctx: &egui::Context, events: Vec<Event>) {
    let area = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 400.0));
    let input = egui::RawInput { screen_rect: Some(area), events, focused: true, ..Default::default() };
    ctx.run_ui(input, |ui| {
        panel.blur();
        panel.body(ui, area, PanelTab::Terminal, &Theme::dark(), settings, None, &Lsp::default(), &[], None, &mut vec![]);
    })
    .textures_delta
    .clear();
}

#[test]
fn the_active_terminal_stays_active_when_an_earlier_one_ends() {
    let (mut panel, settings, ctx) = panel_of(&[1, 3, 1]);
    (panel.active, panel.groups[1].active) = (1, 2);
    let active = panel.active_pane().unwrap().id;
    for (g, p) in [(0, 0), (0, 1)] {
        panel.groups[g].panes[p].shared.exited.store(true, Ordering::Relaxed);
        panel.groups[g].panes[p].shared.entered.store(true, Ordering::Relaxed);
        *panel.groups[g].panes[p].shared.code.lock().unwrap() = Some(0);
        draw(&mut panel, &settings, &ctx, vec![]);
        assert_eq!(panel.active_pane().unwrap().id, active);
    }
    let first = panel.groups[0].panes[0].id;
    panel.kill_task(first);
    assert_eq!((panel.active_pane().unwrap().id, panel.groups.len()), (active, 2));
    panel.exec(&Command::KillTerminal, &settings, None, &ctx);
    assert_eq!((panel.active, panel.groups.len()), (0, 1));
}

#[test]
fn a_task_leaves_the_focus_alone_and_keeps_its_name_and_color_when_run_again() {
    let (mut panel, settings, ctx) = panel_of(&[1]);
    (0..2).for_each(|_| draw(&mut panel, &settings, &ctx, vec![]));
    let task = |panel: &mut BottomPanel| {
        let (program, args) = if cfg!(windows) { ("cmd.exe", ["/d", "/c", "echo x"]) } else { ("sh", ["-e", "-c", "echo x"]) };
        panel.run_task("build", (program, &args.map(str::to_owned)), &Default::default(), None, true, &ctx).unwrap();
        (0..2).for_each(|_| draw(panel, &settings, &ctx, vec![]));
    };
    task(&mut panel);
    assert_eq!(panel.active, 1);
    assert!(!panel.has_focus());
    let pane = panel.active_pane().unwrap();
    (pane.label, pane.color) = (Some("mine".into()), Some(3));
    pane.focus();
    (0..2).for_each(|_| draw(&mut panel, &settings, &ctx, vec![]));
    assert!(panel.has_focus());
    let before = panel.active_pane().unwrap().id;
    task(&mut panel);
    let pane = panel.active_pane().unwrap();
    assert!(pane.id != before && (pane.label.as_deref(), pane.color) == (Some("mine"), Some(3)));
    assert!(panel.has_focus(), "a terminal that had the focus keeps it");
}

#[test]
fn a_split_opens_the_shell_of_its_pane_in_the_current_folder() {
    let (mut panel, settings, ctx) = panel_of(&[]);
    let (program, args) = if cfg!(windows) { ("cmd.exe", ["/d", "/k", "echo x"]) } else { ("sh", ["-i", "-e", "-s"]) };
    panel.launch("debug", program, &args.map(str::to_owned), None, &[], &ctx).unwrap();
    panel.exec(&Command::SplitTerminal, &settings, None, &ctx);
    assert_eq!(panel.groups[0].panes[1].profile.as_ref(), settings.default_profile(), "a split does not run the program again");

    let wsl = |dir: &str| default_profile(&settings, Some(Path::new(dir)));
    let pane = &mut panel.groups[0].panes[1];
    let (home, here) = (r"\\wsl.localhost\Ubuntu\home\joe", r"\\wsl.localhost\Ubuntu\home\joe\app");
    (pane.start_dir, pane.profile) = (Some(home.into()), wsl(home));
    assert_eq!(panel.split_profile(&panel.groups[0].panes[1], &settings, Some(Path::new(here))), wsl(here));
    let own = ShellProfile { name: "mine".into(), program: "wsl.exe".into(), args: vec![] };
    panel.groups[0].panes[1].profile = Some(own.clone());
    assert_eq!(panel.split_profile(&panel.groups[0].panes[1], &settings, Some(Path::new(here))), Some(own));

    let local = std::env::temp_dir();
    let inside = crate::devcontainer::Inside { container: "c".into(), title: "App".into(), program: "docker".into(), head: vec![], user: None, local: local.clone(), workspace: "/w/app".into() };
    panel.inside = Some(inside.clone());
    let pane = &mut panel.groups[0].panes[1];
    (pane.start_dir, pane.profile) = (Some(local.clone()), Some(inside.profile(Some(&local))));
    pane.integration.lock().unwrap().cwd = Some("/tmp/x y".into());
    assert_eq!(panel.split_profile(&panel.groups[0].panes[1], &settings, Some(&local)), Some(inside.profile_at("/tmp/x y")));
}

#[test]
fn leaving_the_rename_field_keeps_the_live_title_and_the_new_focus() {
    let (mut panel, settings, ctx) = panel_of(&[1]);
    (0..2).for_each(|_| draw(&mut panel, &settings, &ctx, vec![]));
    let rename = |panel: &mut BottomPanel, text: Option<&str>, enter: bool| {
        panel.exec(&Command::RenameTerminal, &settings, None, &ctx);
        (0..2).for_each(|_| draw(panel, &settings, &ctx, vec![]));
        if let Some(text) = text {
            panel.renaming.as_mut().unwrap().1 = text.into();
        }
        match enter {
            true => draw(panel, &settings, &ctx, vec![press(Key::Enter, Modifiers::NONE)]),
            false => ctx.memory_mut(|m| m.request_focus(Id::new("the editor"))),
        }
        (0..2).for_each(|_| draw(panel, &settings, &ctx, vec![]));
        assert!(panel.renaming.is_none());
        (panel.active_pane().unwrap().label.clone(), panel.has_focus())
    };
    assert_eq!(rename(&mut panel, None, true), (None, true));
    assert_eq!(rename(&mut panel, None, false), (None, false));
    assert_eq!(rename(&mut panel, Some("mine"), false), (Some("mine".into()), false));
    assert_eq!(rename(&mut panel, Some(" "), true), (None, true));
}

#[test]
fn a_program_or_a_shell_that_failed_to_start_leaves_its_output_on_screen() {
    let (mut panel, settings, ctx) = panel_of(&[]);
    let (program, flag) = if cfg!(windows) { ("cmd.exe", "/c") } else { ("sh", "-c") };
    let launch = |panel: &mut BottomPanel, line: &str| panel.launch("Python", program, &[flag.to_owned(), line.to_owned()], None, &[], &ctx).unwrap();
    for (run, line) in ["echo halo-first", "echo halo-second"].into_iter().enumerate() {
        launch(&mut panel, line);
        assert!(wait_for(|| !panel.groups[0].panes[0].is_alive()));
        (0..2).for_each(|_| draw(&mut panel, &settings, &ctx, vec![]));
        let text = panel.groups[0].panes[0].text();
        assert!(text.contains(&line[5..]) && text.matches("[Python finished: exit 0]").count() == 1, "{text}");
        assert_eq!(panel.groups.len(), 1, "run {run} takes the place of the one that ended");
    }
    let shell = |program: &str, line: &str, typed: &str| {
        let profile = ShellProfile { name: "p".into(), program: program.into(), args: vec![flag.to_owned(), line.to_owned()] };
        let (settings, mut panel) = (Settings { terminals: vec![profile], default_terminal: "p".into(), ..Settings::default() }, BottomPanel::new());
        panel.exec(&Command::NewTerminal, &settings, None, &ctx);
        panel.groups[0].panes[0].write(typed);
        assert!(wait_for(|| !panel.groups[0].panes[0].is_alive()));
        draw(&mut panel, &settings, &ctx, vec![]);
        panel.groups.len()
    };
    assert_eq!([shell(program, "exit 3", ""), shell(program, "exit 0", ""), shell(program, "exit 3", "\r")], [1, 0, 0]);
    assert!(is_shell(r#""C:\Program Files\PowerShell\7\pwsh.exe""#) && !is_shell("ssh.exe") && !is_shell("wsl.exe"));
}

#[test]
fn a_running_program_survives_a_folder_change_and_is_not_typed_into_by_run_file() {
    let (mut panel, settings, ctx) = panel_of(&[1]);
    let wait = if cfg!(windows) { "ping -n 30 127.0.0.1" } else { "sleep 30" };
    panel.run(wait, &settings, None, &ctx);
    assert!(wait_for(|| panel.groups[1].panes[0].running() == Some(true)));
    panel.run("echo halo-next", &settings, None, &ctx);
    assert!(panel.groups.len() == 3 && panel.active == 2);
    let (program, flag) = if cfg!(windows) { ("cmd.exe", "/c") } else { ("sh", "-c") };
    let task = |panel: &mut BottomPanel, label: &str, line: &str| panel.run_task(label, (program, &[flag.to_owned(), line.to_owned()]), &Default::default(), None, false, &ctx).unwrap();
    let (done, _) = (task(&mut panel, "done", "echo x"), task(&mut panel, "going", wait));
    assert!(wait_for(|| panel.task_pane(done).unwrap().exit_code().is_some()));
    panel.finish_task(done, "done", Some(0));
    panel.launch("SSH", program, &[flag.to_owned(), wait.to_owned()], None, &[], &ctx).unwrap();
    assert!(wait_for(|| panel.groups[2].panes[0].running() == Some(false)));
    assert_eq!(panel.busy_terminals().len(), 2);
    panel.leave_folder();
    let left: Vec<_> = panel.groups.iter().flat_map(|g| &g.panes).map(|p| p.name.as_str()).collect();
    assert_eq!(left, ["test", "going", "SSH"]);
}

#[test]
fn a_terminal_kept_across_folders_is_saved_once_and_comes_back_once() {
    let (_, settings, ctx) = panel_of(&[]);
    let base = std::env::temp_dir().join(format!("halo-persist-home-{}", std::process::id()));
    let (a, b) = (std::env::temp_dir(), base.join("b"));
    std::fs::create_dir_all(&b).unwrap();
    let count = |folder: &Path| crate::terminal_restore::read_all(&crate::terminal_restore::folder_dir(&base, Some(folder))).len();
    let (mut panel, mut editors) = (BottomPanel::new(), crate::editor::Editors::new());
    crate::terminal_restore::restore_in(&base, &mut panel, &mut editors, &settings, Some(&a), &ctx);
    (0..3).for_each(|_| _ = panel.exec(&Command::NewTerminal, &settings, Some(&a), &ctx));
    editors.add_terminal(panel.take_active().unwrap());
    let busy = panel.groups[0].panes[0].id;
    panel.groups[0].panes[0].integration.lock().unwrap().seen = true;
    panel.groups[0].panes[0].integration.lock().unwrap().commands = vec![Record { output: Some(0), ..Default::default() }];
    for _ in 0..2 {
        for (from, to) in [(&a, &b), (&b, &a)] {
            crate::terminal_restore::save_in(&base, &panel, &editors, &settings, Some(from));
            panel.leave_folder();
            crate::terminal_restore::restore_in(&base, &mut panel, &mut editors, &settings, Some(to), &ctx);
            crate::terminal_restore::save_in(&base, &panel, &editors, &settings, Some(to));
            assert_eq!((count(&a), count(&b)), (3, 0));
        }
        assert_eq!((panel.groups.len(), editors.terminal_tabs().len()), (2, 1));
        assert!(panel.terminal_list().iter().any(|(id, _)| *id == busy));
    }
    drop((panel, editors));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_terminal_that_cannot_start_keeps_its_saved_history() {
    let (_, mut settings, ctx) = panel_of(&[]);
    settings.terminals.push(ShellProfile { name: "gone".into(), program: "halo-no-such-shell".into(), args: vec![] });
    let base = std::env::temp_dir().join(format!("halo-persist-lost-{}", std::process::id()));
    let dir = crate::terminal_restore::folder_dir(&base, None);
    let saved = |name: &str, place| Saved { profile: settings.terminal(name).cloned(), place, active: true, label: Some(name.into()), color: Some(2), text: format!("old {name}\r\n"), ..Default::default() };
    let all = [saved("gone", Place::Panel(0, 0)), saved("test", Place::Panel(1, 0)), saved("gone", Place::Editor(0, 1))];
    crate::terminal_restore::write_all(&dir, &all);
    for _ in 0..2 {
        let (mut panel, mut editors) = (BottomPanel::new(), crate::editor::Editors::new());
        crate::terminal_restore::restore_in(&base, &mut panel, &mut editors, &settings, None, &ctx);
        assert_eq!((panel.groups.len(), editors.terminal_tabs().len()), (1, 0));
        crate::terminal_restore::save_in(&base, &panel, &editors, &settings, None);
        let back: Vec<_> = crate::terminal_restore::read_all(&dir).into_iter().map(|s| (s.label.unwrap(), s.color, s.text.contains("old "), s.active)).collect();
        assert_eq!(back, [("test".into(), Some(2), true, true), ("gone".into(), Some(2), true, false), ("gone".into(), Some(2), true, false)]);
        panel.leave_folder();
        assert_eq!(panel.persisted(0).len(), 0);
    }
    let _ = std::fs::remove_dir_all(base);
}

#[cfg(windows)]
#[test]
fn a_kept_terminal_that_is_in_use_elsewhere_is_left_running_and_kept_for_later() {
    let (_, mut settings, ctx) = panel_of(&[]);
    settings.terminal_keep_alive = true;
    let base = std::env::temp_dir().join(format!("halo-keep-lost-{}", std::process::id()));
    let hosts = crate::termhost::tests::Hosts::at(crate::terminal_restore::folder_dir(&base, None).join("hosts"));
    let (mut panel, mut editors) = (BottomPanel::new(), crate::editor::Editors::new());
    crate::terminal_restore::restore_in(&base, &mut panel, &mut editors, &settings, None, &ctx);
    panel.exec(&Command::NewTerminal, &settings, None, &ctx);
    let id = panel.groups[0].panes[0].host.as_ref().unwrap().id.clone();
    let pid = hosts.pid(&id);
    crate::terminal_restore::save_in(&base, &panel, &editors, &settings, None);
    let (mut second, mut tabs) = (BottomPanel::new(), crate::editor::Editors::new());
    crate::terminal_restore::restore_in(&base, &mut second, &mut tabs, &settings, None, &ctx);
    assert!(second.groups.is_empty(), "no fresh shell takes its place");
    assert_eq!(second.persisted(0).iter().filter_map(|s| s.host.as_deref()).collect::<Vec<_>>(), [id.as_str()]);
    assert!(crate::termhost::alive(pid) && panel.groups[0].panes[0].is_alive());
    panel.exec(&Command::KillTerminal, &settings, None, &ctx);
    assert!(hosts.gone(&id, pid));
    drop((panel, second));
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_restored_shell_does_not_pose_as_the_program_that_ran_before() {
    let (mut panel, settings, ctx) = panel_of(&[]);
    let (program, args) = if cfg!(windows) { ("cmd.exe", vec![]) } else { ("sh", vec![]) };
    panel.launch("SSH prod", program, &args, None, &[], &ctx).unwrap();
    panel.exec(&Command::NewTerminal, &settings, None, &ctx);
    for group in &mut panel.groups {
        *group.panes[0].shared.title.lock().unwrap() = Some("joe@prod: ~".into());
    }
    panel.groups[0].panes[0].label = Some("prod".into());
    let saved = panel.persisted(100);
    let mut back = BottomPanel::new();
    assert!(back.revive(&saved, &settings, None, &ctx).is_empty());
    let (first, second) = (&back.groups[0].panes[0], &back.groups[1].panes[0]);
    assert!(first.text().contains("SSH prod ended") && !second.text().contains("ended"), "{}", first.text());
    assert!([first, second].iter().all(|p| !p.title().contains("prod")));
}

#[test]
fn the_debug_tab_mirrors_a_task() {
    let (mut panel, settings, ctx) = panel_of(&[]);
    let (program, flag) = if cfg!(windows) { ("cmd.exe", "/c") } else { ("sh", "-c") };
    let id = panel.run_task("build", (program, &[flag.to_owned(), "echo halo-built".to_owned()]), &Default::default(), None, true, &ctx).unwrap();
    assert!(wait_for(|| panel.task_pane(id).unwrap().exit_code().is_some()));
    let area = Rect::from_min_size(Pos2::ZERO, vec2(900.0, 400.0));
    ctx.run_ui(Default::default(), |ui| panel.body(ui, area, PanelTab::Debug, &Theme::dark(), &settings, None, &Lsp::default(), &[], None, &mut vec![])).textures_delta.clear();
    assert!(panel.run_line == "build" && panel.debug.contains("halo-built"), "{}", panel.debug);
}
