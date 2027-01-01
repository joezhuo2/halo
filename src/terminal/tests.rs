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
