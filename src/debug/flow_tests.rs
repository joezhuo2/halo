use super::*;
use std::io::{BufReader, Write};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

type Extra = fn(&str, &Value) -> Option<Value>;

fn fake(caps: Value, extra: Extra) -> (u16, Receiver<(usize, Value)>) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for (connection, stream) in listener.incoming().flatten().enumerate() {
            let (mut writer, mut reader) = (stream.try_clone().unwrap(), BufReader::new(stream));
            let mut send = |message: Value| _ = writer.write_all(crate::lsp::frame(&message).as_bytes());
            while let Some(request) = crate::lsp::read_message(&mut reader) {
                let (command, args) = (request["command"].as_str().unwrap_or_default().to_owned(), request["arguments"].clone());
                let _ = tx.send((connection, request.clone()));
                if command == "next" && args["threadId"] == 666 {
                    break;
                }
                let body = extra(&command, &args).unwrap_or_else(|| match command.as_str() {
                    "initialize" => caps.clone(),
                    "threads" => json!({"threads": [{"id": 1, "name": "main"}, {"id": 2, "name": "worker"}]}),
                    "stackTrace" => json!({"stackFrames": [{"id": 7, "name": "main", "line": 1, "column": 1}]}),
                    "scopes" => json!({"scopes": [{"name": "Locals", "variablesReference": 100}]}),
                    "variables" => json!({"variables": [{"name": "x", "value": "1"}]}),
                    "evaluate" => json!({"result": "42", "variablesReference": 0}),
                    _ => json!({}),
                });
                send(json!({"seq": 1, "type": "response", "request_seq": request["seq"], "command": command, "success": true, "body": body}));
                match command.as_str() {
                    "initialize" => send(json!({"seq": 1, "type": "event", "event": "initialized", "body": {}})),
                    "configurationDone" => send(json!({"seq": 1, "type": "event", "event": "stopped", "body": {"reason": "pause", "threadId": 1}})),
                    "disconnect" => break,
                    _ => {}
                }
            }
        }
    });
    (port, rx)
}

fn caps(more: Value) -> Value {
    let mut caps = json!({"supportsConfigurationDoneRequest": true, "supportsReadMemoryRequest": true,
        "exceptionBreakpointFilters": [{"filter": "raised", "label": "Raised", "default": true}]});
    caps.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    caps
}

struct Rig {
    dir: PathBuf,
    ctx: egui::Context,
    settings: Settings,
    workspace: Workspace,
    marks: Marks,
    bottom: BottomPanel,
    tasks: Tasks,
    cmds: Vec<Command>,
    panel: bool,
    debug: Debug,
}

impl Rig {
    fn new(name: &str, launch: Value) -> Self {
        let dir = std::env::temp_dir().join(format!("halo-debug-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        std::fs::write(launch_path(&dir), launch.to_string()).unwrap();
        std::fs::write(dir.join(".vscode/tasks.json"), r#"{"tasks": [{"label": "build", "type": "shell", "command": "exit 0"}, {"label": "after", "type": "shell", "command": "exit 0"}]}"#).unwrap();
        let workspace = Workspace::single(dir.clone());
        Self {
            dir, ctx: egui::Context::default(), settings: Settings::default(), workspace, marks: Marks::default(), bottom: BottomPanel::new(),
            tasks: Tasks::default(), cmds: vec![], panel: false, debug: Debug::default(),
        }
    }

    fn with<T>(&mut self, act: impl FnOnce(&mut Debug, &mut Env) -> T) -> T {
        let mut env = Env {
            folder: Some(&self.dir), workspace: &self.workspace, file: None, cursor_line: None, settings: &self.settings, marks: &mut self.marks,
            bottom: &mut self.bottom, tasks: &mut self.tasks, panel: &mut self.panel, cmds: &mut self.cmds, ctx: &self.ctx,
        };
        act(&mut self.debug, &mut env)
    }

    fn exec(&mut self, cmd: Command) {
        self.with(|debug, env| debug.exec(&cmd, env));
    }

    fn start(&mut self, name: &str) {
        self.exec(Command::StartDebuggingWith(name.into()));
    }

    fn pump(&mut self, what: &str, done: impl Fn(&Rig) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(self) {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            self.tasks.poll(&mut self.bottom, &self.ctx);
            self.with(|debug, env| debug.poll(env));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn paused(&mut self, count: usize) {
        self.pump("paused sessions", |r| r.debug.live.len() == count && r.debug.live.iter().all(|l| l.state == State::Stopped && !l.scopes.is_empty()));
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, Pos2)> {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 100_000.0))), events, ..Default::default() };
        let ctx = self.ctx.clone();
        let mut out = ctx.run_ui(input, |ui| self.with(|debug, env| debug.ui(ui, &Theme::dark(), env)));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_owned(), t.visual_bounding_rect().center())) } else { None }).collect()
    }

    fn click(&mut self, text: &str) {
        self.frame(vec![]);
        let shown = self.frame(vec![]);
        let pos = shown.iter().find(|s| s.0.contains(text)).unwrap_or_else(|| panic!("{text} is not shown in {shown:?}")).1;
        self.frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.frame(vec![egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }]);
        }
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn config(name: &str, port: u16) -> Value {
    json!({"name": name, "type": "fake", "request": "launch", "debugServer": port})
}

fn sent(rx: &Receiver<(usize, Value)>) -> Vec<(usize, String, Value)> {
    rx.try_iter().map(|(at, r)| (at, r["command"].as_str().unwrap_or_default().to_owned(), r["arguments"].clone())).collect()
}

#[test]
fn a_click_on_a_thread_shows_its_stack_and_more_frames_load() {
    let (port, rx) = fake(caps(json!({})), |command, args| {
        let (thread, start) = (args["threadId"].as_u64()?, args["startFrame"].as_u64()?);
        let frames: Vec<Value> = (start..(start + args["levels"].as_u64()?).min(120)).map(|i| json!({"id": thread * 1000 + i, "name": format!("f{thread}-{i}"), "line": 1})).collect();
        (command == "stackTrace").then(|| json!({"stackFrames": frames, "totalFrames": 120}))
    });
    let mut rig = Rig::new("threads", json!({"configurations": [config("A", port)]}));
    rig.start("A");
    rig.paused(1);
    assert_eq!((rig.debug.live[0].frames.len(), rig.debug.live[0].frames[0].id), (50, 1000));
    rig.click("worker");
    rig.pump("the other thread", |r| r.debug.live[0].frames.first().is_some_and(|f| f.id == 2000) && !r.debug.live[0].scopes.is_empty());
    assert_eq!(rig.debug.live[0].thread, Some(2));
    for count in [100, 120] {
        rig.click("Load More");
        rig.pump("more frames", |r| r.debug.live[0].frames.len() == count);
    }
    assert!(!rig.debug.live[0].more_frames && rig.debug.live[0].frames[119].id == 2119);
    rig.exec(Command::StepOver);
    rig.pump("the step", |r| r.debug.live[0].state == State::Running);
    assert!(sent(&rx).iter().any(|r| r.1 == "next" && r.2["threadId"] == 2));
}

#[test]
fn running_without_debugging_stays_that_way_after_a_restart() {
    let (port, rx) = fake(caps(json!({"supportsRestartRequest": true})), |_, _| None);
    let mut rig = Rig::new("nodebug", json!({"configurations": [config("A", port)]}));
    let file = rig.dir.join("a.c");
    rig.marks.toggle(&file, 1);
    rig.debug.selected = "A".into();
    rig.exec(Command::RunWithoutDebugging);
    rig.paused(1);
    rig.marks.toggle(&file, 2);
    rig.exec(Command::RestartDebugging);
    rig.pump("the restart", |r| r.debug.live[0].state == State::Running);
    let sent = sent(&rx);
    assert!(sent.iter().any(|r| r.1 == "launch" && r.2["noDebug"] == true));
    assert!(sent.iter().any(|r| r.1 == "restart" && r.2["arguments"]["noDebug"] == true));
    assert!(!sent.iter().any(|r| r.1 == "setBreakpoints"));
    assert!(sent.iter().any(|r| r.1 == "setExceptionBreakpoints" && r.2["filters"] == json!([])));
}

#[test]
fn a_restart_builds_first_and_stop_cancels_it() {
    let (port, rx) = fake(caps(json!({"supportsRestartRequest": true})), |_, _| None);
    let mut built = config("Built", port);
    built["preLaunchTask"] = json!("build");
    let mut rig = Rig::new("restart", json!({"configurations": [built]}));
    rig.start("Built");
    assert_eq!(rig.debug.pending.len(), 1);
    rig.paused(1);
    rig.exec(Command::RestartDebugging);
    rig.pump("the build", |r| r.debug.live.is_empty() && r.debug.pending.len() == 1);
    rig.paused(1);
    assert_eq!(sent(&rx).iter().filter(|r| r.1 == "launch").map(|r| r.0).collect::<Vec<_>>(), [0, 1]);

    rig.exec(Command::RestartDebugging);
    rig.exec(Command::StopDebugging);
    rig.pump("the stop", |r| r.debug.live.is_empty());
    assert!(rig.debug.pending.is_empty());
}

#[test]
fn a_shared_build_runs_once_and_a_running_member_is_not_started_again() {
    let (one, _first) = fake(caps(json!({})), |_, _| None);
    let (two, _second) = fake(caps(json!({})), |_, _| None);
    let with_task = |name: &str, port| {
        let mut c = config(name, port);
        c["preLaunchTask"] = json!("build");
        c
    };
    let compounds = json!([{"name": "Both", "configurations": ["A", "B"]}]);
    let mut rig = Rig::new("shared", json!({"configurations": [with_task("A", one), with_task("B", two)], "compounds": compounds}));
    rig.start("Both");
    assert_eq!(rig.debug.pending.iter().map(|p| p.starts.len()).collect::<Vec<_>>(), [2]);
    rig.paused(2);
    rig.debug.focus = 1;
    rig.exec(Command::StopDebugging);
    rig.pump("one session", |r| r.debug.live.len() == 1);
    assert_eq!(rig.debug.live[0].config.name, "A");
    rig.start("Both");
    assert_eq!(rig.debug.pending.iter().flat_map(|p| &p.starts).map(|s| s.config.name.as_str()).collect::<Vec<_>>(), ["B"]);
}

#[test]
fn an_adapter_that_dies_says_so_and_the_task_after_debugging_runs() {
    let (port, _rx) = fake(caps(json!({})), |_, _| None);
    let mut a = config("A", port);
    a["postDebugTask"] = json!("after");
    let mut rig = Rig::new("crash", json!({"configurations": [a]}));
    rig.start("A");
    rig.paused(1);
    rig.debug.live[0].thread = Some(666);
    rig.exec(Command::StepOver);
    rig.pump("the end", |r| r.debug.live.is_empty());
    let text = rig.bottom.console.text();
    assert!(text.contains("The debug adapter for \"A\" stopped unexpectedly"), "{text}");
    assert_eq!(rig.tasks.running_count(), 1);

    rig.bottom.console.lines.clear();
    rig.start("A");
    rig.paused(1);
    rig.exec(Command::StopDebugging);
    rig.pump("the normal end", |r| r.debug.live.is_empty());
    assert!(!rig.bottom.console.text().contains("unexpectedly"));
}

#[test]
fn a_huge_list_loads_in_pages_and_the_console_refreshes_the_values() {
    let (port, rx) = fake(caps(json!({})), |command, args| match (command, args["variablesReference"].as_u64()) {
        ("variables", Some(100)) => Some(json!({"variables": [{"name": "big", "value": "[2500]", "variablesReference": 200, "indexedVariables": 2500}, {"name": "flat", "value": "[3000]", "variablesReference": 300}]})),
        ("variables", Some(reference)) => {
            let (start, count) = (args["start"].as_u64().unwrap_or(0), args["count"].as_u64().unwrap_or(u64::MAX));
            let size = if reference == 200 { 2500 } else { 3000 };
            let items: Vec<Value> = (start..start.saturating_add(count).min(size)).map(|i| json!({"name": format!("[{i}]"), "value": i.to_string()})).collect();
            Some(json!({"variables": items}))
        }
        _ => None,
    });
    let mut rig = Rig::new("pages", json!({"configurations": [config("A", port)]}));
    rig.debug.watches.push("x".into());
    rig.debug.expanded.insert("/Locals/big".into());
    rig.debug.expanded.insert("/Locals".into());
    rig.start("A");
    rig.pump("the first page", |r| r.debug.live.first().is_some_and(|l| l.children.get(&200).is_some_and(|c| c.len() == 1000)));
    for count in [2000, 2500] {
        rig.click("Show More");
        rig.pump("the next page", |r| r.debug.live[0].children[&200].len() == count);
    }
    assert!(!rig.frame(vec![]).iter().any(|s| s.0.contains("Show More")));
    rig.debug.expanded.remove("/Locals/big");
    rig.debug.expanded.insert("/Locals/flat".into());
    rig.pump("the whole list", |r| r.debug.live[0].children.get(&300).is_some_and(|c| c.len() == 3000));
    rig.frame(vec![]);
    let rows = rig.frame(vec![]).iter().filter(|s| s.0.starts_with('[')).count();
    assert!(rows < 2100, "{rows}");
    assert_eq!(rig.debug.live[0].watch.get("x"), Some(&Ok("42".to_owned())));
    sent(&rx);
    rig.bottom.console.submitted.push("x = 5".into());
    rig.pump("the result", |r| r.bottom.console.text().contains("42\n"));
    rig.pump("the new values", |r| r.debug.live[0].watch.contains_key("x") && !r.debug.live[0].wants.values().any(|w| matches!(w, Want::Variables(..))));
    let again = sent(&rx);
    assert!(again.iter().any(|r| r.1 == "variables" && r.2["variablesReference"] == 100));
    assert!(again.iter().any(|r| r.1 == "evaluate" && r.2["context"] == "watch"));
}

#[test]
fn a_memory_view_reads_only_its_own_session_and_exception_choices_stay() {
    let (one, first) = fake(caps(json!({})), |_, _| None);
    let (two, second) = fake(caps(json!({"exceptionBreakpointFilters": []})), |_, _| None);
    let mut rig = Rig::new("memory", json!({"configurations": [config("A", one), config("B", two)]}));
    rig.start("A");
    rig.paused(1);
    rig.with(|debug, _| debug.views.open_memory(&mut debug.live[0], "0x10".into(), "x".into()));
    rig.click("Raised");
    assert_eq!(rig.debug.filters, [("raised".to_owned(), "Raised".to_owned(), false)]);
    rig.start("B");
    rig.paused(2);
    rig.pump("B to be polled", |r| r.debug.focus == 1 && r.debug.live[1].children.contains_key(&100));
    assert!(!sent(&second).iter().any(|r| r.1 == "readMemory"));
    assert!(sent(&first).iter().any(|r| r.1 == "readMemory"));
    for _ in 0..2 {
        rig.exec(Command::StopDebugging);
        rig.pump("the end", |r| r.debug.live.iter().all(|l| l.stopping == 0));
    }
    rig.start("B");
    rig.paused(1);
    assert!(rig.debug.filters.is_empty());
    rig.start("A");
    rig.paused(2);
    assert_eq!(rig.debug.filters, [("raised".to_owned(), "Raised".to_owned(), false)]);
}

#[test]
fn a_broken_launch_file_is_named_and_keeps_the_choice() {
    let mut rig = Rig::new("broken", json!({"configurations": [config("A", 1), config("B", 2)]}));
    let (path, good) = (launch_path(&rig.dir), std::fs::read_to_string(launch_path(&rig.dir)).unwrap());
    let reload = |rig: &mut Rig| rig.with(|debug, env| debug.reload(env.workspace, env.folder, 0.0, true));
    let write = |text: &[u8], at: u64| {
        std::fs::write(&path, text).unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(at)).unwrap();
    };
    reload(&mut rig);
    rig.debug.selected = "B".into();
    write(b"{ \"configurations\": [", 1);
    reload(&mut rig);
    assert!(rig.debug.error.is_some() && rig.debug.selected == "B" && rig.debug.source() == Some(path.clone()));
    write(good.as_bytes(), 2);
    reload(&mut rig);
    assert!(rig.debug.error.is_none() && rig.debug.selected == "B" && rig.debug.source() == Some(path.clone()));
    let wide: Vec<u8> = good.encode_utf16().flat_map(u16::to_le_bytes).collect();
    write(&wide, 3);
    reload(&mut rig);
    assert!(rig.debug.present && rig.debug.error.as_ref().is_some_and(|e| e.contains("could not be read")), "{:?}", rig.debug.error);
}

#[test]
fn breakpoints_and_watches_stay_when_the_first_folder_changes() {
    let (a, b) = (PathBuf::from("/a"), PathBuf::from("/b"));
    let mut session = crate::settings::Session { folder: Some(b.clone()), ..Default::default() };
    let (mut marks, mut watches) = (Marks::default(), vec!["old".to_owned()]);
    restore(&session, &mut marks, &mut vec![]);
    marks.toggle(Path::new("/b/old.rs"), 1);
    store(&mut session, &marks, &watches);
    session.folder = Some(a.clone());
    restore(&session, &mut marks, &mut watches);
    assert!(marks.files.is_empty() && watches.is_empty());
    assert!(marks.changed.iter().any(|p| p == Path::new("/b/old.rs")));
    marks.toggle(Path::new("/b/x.rs"), 3);
    watches.push("x".into());
    carry(&mut session, &mut marks, &mut watches, b.clone());
    store(&mut session, &marks, &watches);
    session.folder = Some(b);
    restore(&session, &mut marks, &mut watches);
    assert_eq!((marks.of(Path::new("/b/x.rs")).len(), marks.of(Path::new("/b/old.rs")).len()), (1, 1));
    assert_eq!(watches, ["x", "old"]);
    assert!(session.breakpoints.contains_key(&a));
}

#[test]
fn reads_the_settings_for_this_system_and_the_env_file() {
    let os = crate::tasks::os_key();
    let other = if os == "windows" { "linux" } else { "windows" };
    let config = json!({"name": "a", "program": "x", "envFile": "${workspaceFolder}/.env", "env": {"B": "mine"}, os: {"program": "mine", "preLaunchTask": "b"}, other: {"program": "not mine"}});
    let config = parse_launch(&json!({"configurations": [config]}).to_string()).unwrap().remove(0);
    assert_eq!((config.raw["program"].as_str(), config.pre_launch_task.as_deref()), (Some("mine"), Some("b")));
    assert!(!config.raw.contains_key(os) && !config.raw.contains_key(other));

    let dir = std::env::temp_dir().join(format!("halo-env-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(".env"), "# note\nA=1 # one\nexport B=file\nC=\"x\\ny#z\"\r\nD='a b'\n\nbad\nE=p=q\n").unwrap();
    let vars = Vars { workspace: dir.clone(), file: None, all: Workspace::default() };
    let ready = config.resolve(&vars, &Default::default()).unwrap();
    assert_eq!(ready.raw["env"], json!({"A": "1", "B": "mine", "C": "x\ny#z", "D": "a b", "E": "p=q"}));
    assert!(!ready.raw.contains_key("envFile"));
    let mut list = json!({"envFile": ".env", "env": ["B=mine"]}).as_object().unwrap().clone();
    read_env_files(&mut list, &dir).unwrap();
    assert_eq!(list["env"], json!(["B=mine", "A=1", "C=x\ny#z", "D=a b", "E=p=q"]));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(config.resolve(&vars, &Default::default()).unwrap().raw["env"]["A"].is_null());
}

#[test]
fn adapter_commands_keep_paths_with_spaces_and_find_python3() {
    let none = |_: &str| false;
    assert_eq!(adapter_command(r#""C:\Program Files\x\codelldb.exe" --port {port}"#, none), [r"C:\Program Files\x\codelldb.exe", "--port", "{port}"]);
    assert_eq!(adapter_command("python -m debugpy.adapter", |name| name == "python3"), ["python3", "-m", "debugpy.adapter"]);
    assert_eq!(adapter_command("python -m debugpy.adapter", |_| true)[0], "python");
    assert_eq!(adapter_command("python -m debugpy.adapter", none)[0], "python");
}

#[test]
fn a_hover_asks_for_the_whole_member() {
    let of = |text: &str| {
        let from = text.find('|').unwrap();
        let line = text.replace('|', "");
        let to = line[from..].find(|c: char| !c.is_alphanumeric() && c != '_').map_or(line.len(), |n| from + n);
        hover_expression(&line, from, to)
    };
    for (text, shown) in [
        ("x = obj.|count + 1", "obj.count"), ("|obj.count", "obj"), ("p->next->|value;", "p->next->value"), ("std::io::|X", "std::io::X"),
        ("a[i + 1].|n", "a[i + 1].n"), ("m[a[0]][2].|n", "m[a[0]][2].n"), ("for i in 0..|count {", "count"), ("self.a?.|b", "self.a?.b"), ("(|x)", "x"),
    ] {
        assert_eq!(of(text).as_deref(), Some(shown), "{text}");
    }
    for text in ["f().|count", "a[next()].|n", "a[i++].|n", "\"s\".|len", "}.|x"] {
        assert_eq!(of(text), None, "{text}");
    }
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    [true, false].map(|pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }).to_vec()
}

fn text(text: &str) -> Vec<egui::Event> {
    vec![egui::Event::Text(text.into())]
}

impl Rig {
    fn ask(&mut self, events: Vec<egui::Event>) -> Vec<String> {
        let mut shown = vec![];
        for events in [events, vec![], vec![]] {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640.0, 400.0))), events, ..Default::default() };
            let ctx = self.ctx.clone();
            let mut out = ctx.run_ui(input, |_| self.with(|debug, env| debug.dialogs(&ctx, &Theme::dark(), env)));
            out.textures_delta.clear();
            shown = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_owned()) } else { None }).collect();
        }
        shown
    }
}

#[test]
fn typed_and_picked_values_stay_one_argument_and_are_asked_once_for_the_launch() {
    let (port, rx) = fake(caps(json!({})), |_, _| None);
    let (other, more_rx) = fake(caps(json!({})), |_, _| None);
    let with = |name: &str, more: Value| {
        let mut config = config(name, if name == "A" { port } else { other });
        config.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        config
    };
    let mut rig = Rig::new("inputs", json!({
        "configurations": [
            with("A", json!({"args": ["--name", "${input:name}", "--in=${input:name}"], "env": {"KEY": "${input:key}"}})),
            with("B", json!({"args": "--mode ${input:mode} \"${input:name}\"", "cwd": "${config:my.folder}", "port": "${config:my.port}"})),
        ],
        "compounds": [{"name": "Both", "configurations": ["A", "B"]}],
        "inputs": [
            {"id": "name", "type": "promptString", "description": "Who is it for?", "default": "start"},
            {"id": "key", "type": "promptString", "password": true},
            {"id": "mode", "type": "pickString", "options": ["fast", {"label": "Slow one", "value": "slow & safe"}, "last"], "default": "fast"},
        ],
    }));
    std::fs::write(rig.dir.join(".vscode/settings.json"), r#"{"my.port": 81}"#).unwrap();
    rig.start("Both");
    let shown = rig.ask(vec![]);
    assert!(["A", "Who is it for?", "start", "Next"].iter().all(|t| shown.iter().any(|s| s == t)), "{shown:?}");
    let value = "a \"b\" & c ${input:key} %PATH% $(x)";
    rig.ask(vec![egui::Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
    rig.ask(text(value));
    rig.start("Both");
    assert!(rig.ask(vec![]).iter().any(|s| s == value));
    let shown = rig.ask(key(egui::Key::Enter));
    assert!(shown.iter().any(|s| s == "key") && rig.debug.masked());
    assert!(!rig.ask(text("s3cret word")).iter().any(|s| s.contains("s3cret")));
    let shown = rig.ask(key(egui::Key::Enter));
    assert!(["B", "mode", "fast", "Slow one", "last"].iter().all(|t| shown.iter().any(|s| s == t)) && !rig.debug.masked(), "{shown:?}");
    rig.ask(key(egui::Key::ArrowDown));
    let shown = rig.ask(key(egui::Key::Enter));
    assert!(shown.iter().any(|s| s.contains("my.folder")) && shown.iter().any(|s| s == "Start"), "{shown:?}");
    assert!(rig.debug.live.is_empty() && sent(&rx).is_empty() && sent(&more_rx).is_empty());
    rig.ask(text("C:/my work"));
    rig.ask(key(egui::Key::Enter));
    rig.paused(2);
    let launches: Vec<Value> = sent(&rx).into_iter().chain(sent(&more_rx)).filter(|r| r.1 == "launch").map(|r| r.2).collect();
    let of = |name: &str| launches.iter().find(|l| l["name"] == name).unwrap();
    assert_eq!((&of("A")["args"], &of("A")["env"]["KEY"]), (&json!(["--name", value, format!("--in={value}")]), &json!("s3cret word")));
    assert_eq!((&of("B")["args"], &of("B")["cwd"], &of("B")["port"]), (&json!(["--mode", "slow & safe", value]), &json!("C:/my work"), &json!("81")));
    let live = rig.debug.live.iter().find(|l| l.config.name == "A").unwrap();
    assert_eq!(live.config.hide("bad login: s3cret word".into()), "bad login: ***");
}

#[test]
fn a_cancelled_or_impossible_prompt_starts_nothing() {
    let (port, rx) = fake(caps(json!({})), |_, _| None);
    let with = |name: &str, key: &str, value: &str| {
        let mut config = config(name, port);
        config[key] = json!(value);
        config
    };
    let mut rig = Rig::new("no-inputs", json!({
        "configurations": [
            with("Ask", "program", "${input:name}"), with("Missing", "program", "${input:gone}"), with("Run", "program", "${input:run}"),
            with("Empty", "program", "${input:none}"), with("Shell", "command", "run ${input:name}"), with("Order", "args", "${input:name} ${command:other}"),
        ],
        "inputs": [
            {"id": "name", "type": "promptString"}, {"id": "run", "type": "command", "command": "x"}, {"id": "none", "type": "pickString", "options": []},
        ],
    }));
    for leave in [key(egui::Key::Escape), vec![]] {
        rig.start("Ask");
        rig.ask(vec![]);
        assert!(rig.debug.asking.is_some());
        match leave.is_empty() {
            true => rig.exec(Command::StopDebugging),
            false => _ = rig.ask(leave),
        }
        assert!(rig.debug.asking.is_none() && rig.ask(vec![]).is_empty());
    }
    for name in ["Missing", "Run", "Empty", "Shell", "Order"] {
        rig.start(name);
        assert!(rig.debug.asking.is_none(), "{name}");
    }
    crate::trust::DISTRUSTED.lock().unwrap().push(rig.dir.clone());
    rig.start("Ask");
    crate::trust::DISTRUSTED.lock().unwrap().retain(|d| *d != rig.dir);
    assert!(rig.debug.asking.is_none() && rig.debug.live.is_empty() && sent(&rx).is_empty());
}

#[test]
fn a_long_list_of_choices_shows_the_chosen_one() {
    let options: Vec<String> = (0..500).map(|i| format!("choice {i}")).collect();
    let mut rig = Rig::new("choices", json!({
        "configurations": [{"name": "A", "type": "fake", "request": "launch", "program": "${input:one}"}],
        "inputs": [{"id": "one", "type": "pickString", "options": options, "default": "choice 250"}],
    }));
    rig.start("A");
    let shown = rig.ask(vec![]);
    assert!(shown.iter().any(|s| s == "choice 250") && shown.len() < 20, "{shown:?}");
    let shown = rig.ask(key(egui::Key::End));
    assert!(shown.iter().any(|s| s == "choice 499") && !shown.iter().any(|s| s == "choice 250"), "{shown:?}");
}
