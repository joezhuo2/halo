use super::*;
use std::io::{BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

#[test]
fn a_debugged_program_in_the_terminal_gets_its_arguments_whole() {
    let list = terminal_command(&json!({"args": ["C:\\My Tools\\python.exe", "a b", "q\"r", "", "plain"]})).unwrap();
    let quoted = ["\"C:\\My Tools\\python.exe\"", "\"a b\"", "\"q\\\"r\"", "\"\"", "plain"];
    let plain = ["C:\\My Tools\\python.exe", "a b", "q\"r", "", "plain"];
    assert_eq!(list, if cfg!(windows) { quoted } else { plain });
}

#[test]
fn reads_launch_json_with_comments_and_trailing_commas() {
    let text = "\u{feff}{\n  // comment with \"quotes\"\n  \"version\": \"0.2.0\", /* block\n comment */\n  \"configurations\": [\n    {\n      \"type\": \"debugpy\",\n      \"request\": \"launch\",\n      \"name\": \"Run // not a comment\",\n      \"program\": \"${file}\",\n      \"args\": [\"a,\", \"b\",],\n      \"env\": {\"X\": \"1\",},\n      \"preLaunchTask\": \"build\",\n      \"justMyCode\": false,\n    },\n    {\"type\": \"go\", \"name\": \"Attach\", \"request\": \"attach\", \"debugServer\": 4711},\n  ],\n}\n";
    let configs = parse_launch(text).unwrap();
    assert_eq!(configs.len(), 2);
    let first = &configs[0];
    assert_eq!((first.name.as_str(), first.kind.as_str(), first.request.as_str()), ("Run // not a comment", "debugpy", "launch"));
    assert_eq!(first.pre_launch_task.as_deref(), Some("build"));
    assert_eq!(first.raw["args"], json!(["a,", "b"]));
    assert_eq!(first.raw["env"], json!({"X": "1"}));
    assert_eq!(first.raw["justMyCode"], json!(false));
    assert_eq!(configs[1].raw["debugServer"], json!(4711));
    assert!(parse_launch("{ not json").unwrap_err().starts_with("launch.json could not be read"));
    assert!(parse_launch("{}").unwrap().is_empty());
}

#[test]
fn substitutes_launch_variables() {
    let expand = |text: &str, vars: &Vars| {
        let mut value = json!(text);
        substitute(&mut value, vars, &Default::default()).map(|_| value.as_str().unwrap().to_owned())
    };
    let folder = PathBuf::from("/work/app");
    let mut all = Workspace::single(folder.clone());
    all.add(PathBuf::from("/work/api"));
    let vars = Vars { workspace: folder.clone(), file: Some(folder.join("src").join("main.test.py")), all };
    assert_eq!(PathBuf::from(expand("${workspaceFolder:api}/x", &vars).unwrap()), PathBuf::from("/work/api/x"));
    let shown = |p: PathBuf| p.to_string_lossy().into_owned();
    assert_eq!(expand("${workspaceFolder}/bin", &vars).unwrap(), format!("{}/bin", shown(folder.clone())));
    assert_eq!(expand("${file}", &vars).unwrap(), shown(folder.join("src").join("main.test.py")));
    assert_eq!(expand("${fileBasename}|${fileBasenameNoExtension}", &vars).unwrap(), "main.test.py|main.test");
    assert_eq!(expand("${fileDirname}", &vars).unwrap(), shown(folder.join("src")));
    assert_eq!(expand("${relativeFile}", &vars).unwrap(), shown(PathBuf::from("src").join("main.test.py")));
    let key = if cfg!(windows) { "USERNAME" } else { "HOME" };
    assert_eq!(expand(&format!("${{env:{key}}}"), &vars).unwrap(), std::env::var(key).unwrap_or_default());
    assert_eq!(expand("${unknown} ${env:HALO_NO_SUCH_VAR}x ${unclosed", &vars).unwrap(), "${unknown} x ${unclosed");
    assert_eq!(expand("${workspaceFolderBasename}|${fileExtname}", &vars).unwrap(), "app|.py");
    assert_eq!(expand("${command:pickProcess}", &vars).unwrap(), "${command:pickProcess}");
    assert_eq!(expand("a ${input:port} b", &vars), Err("Halo cannot fill in ${input:port}".into()));
    assert!(expand("${config:python.path}", &vars).is_err() && expand("${command:other}", &vars).is_err());
    let none = Vars { workspace: folder, file: None, all: Workspace::default() };
    assert_eq!(expand("${file}", &none), Err("${file} needs an open file.".into()));
    let config = parse_launch(r#"{"configurations": [{"name": "a", "type": "x", "program": "${fileBasename}", "args": ["${fileDirname}", 3], "env": {"K": "${fileBasenameNoExtension}"}}]}"#).unwrap();
    let resolved = config[0].resolve(&vars, &Default::default()).unwrap();
    assert_eq!(resolved.raw["program"], json!("main.test.py"));
    assert_eq!(resolved.raw["args"], json!([shown(PathBuf::from("/work/app").join("src")), 3]));
    assert_eq!(resolved.raw["env"]["K"], json!("main.test"));
}

#[test]
fn adds_configurations_to_new_and_existing_files() {
    let dir = std::env::temp_dir().join(format!("halo-debug-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = add_configuration(&dir, Some(&dir.join("a.py"))).unwrap();
    assert_eq!(path, launch_path(&dir));
    add_configuration(&dir, Some(&dir.join("main.go"))).unwrap();
    let configs = parse_launch(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(configs.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), ["go", "debugpy"]);
    std::fs::write(&path, "{\n  // mine\n  \"configurations\": []\n}\n").unwrap();
    add_configuration(&dir, Some(&dir.join("x.rs"))).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("// mine"));
    assert_eq!(parse_launch(&text).unwrap()[0].kind, "lldb");
    std::fs::write(&path, "{\n  // \"configurations\": []\n  \"compounds\": [{\"name\": \"All\", \"configurations\": [\"a\"]}],\n  \"configurations\": [{\"name\": \"a\"}]\n}\n").unwrap();
    add_configuration(&dir, Some(&dir.join("x.rs"))).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(parse_launch(&text).unwrap().iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Rust: Debug", "a"]);
    assert_eq!(parse_compounds(&text)[0].configurations, ["a"]);
    std::fs::write(&path, "{}").unwrap();
    assert!(add_configuration(&dir, None).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn breakpoints_toggle_and_carry_conditions() {
    let path = PathBuf::from("/w/a.rs");
    let mut marks = Marks::default();
    for line in [2, 5, 9] {
        marks.toggle(&path, line);
    }
    marks.toggle(&path, 5);
    assert_eq!(marks.of(&path).iter().map(|b| b.line).collect::<Vec<_>>(), [2, 9]);
    marks.toggle(&path, 9);
    marks.toggle(&path, 2);
    marks.toggle(&path, 1);
    marks.toggle(&path, 4);
    marks.set(&path, 4, ["x > 1".into(), String::new(), String::new()]);
    marks.set(&path, 7, [String::new(), ">= 3".into(), "x is {x}".into()]);
    marks.apply(&path, Gutter::Enable(1, false));
    let sent = source_breakpoints(&path, marks.of(&path));
    assert_eq!(sent["breakpoints"], json!([{"line": 5, "condition": "x > 1"}, {"line": 8, "hitCondition": ">= 3", "logMessage": "x is {x}"}]));
    assert_eq!(sent["source"]["name"], json!("a.rs"));
    marks.verify(7, &path, &json!({"breakpoints": [{"id": 3, "verified": true}, {"id": 4, "verified": false}]}));
    let list = marks.of(&path);
    assert_eq!(list.iter().map(|b| (b.line, b.verified, b.seen.clone())).collect::<Vec<_>>(), [(1, false, vec![]), (4, true, vec![(7, true, Some(3))]), (7, false, vec![(7, false, Some(4))])]);
    marks.verify(8, &path, &json!({"breakpoints": [{"id": 4, "verified": false}, {"id": 3, "verified": false}]}));
    assert_eq!(marks.of(&path).iter().map(|b| b.verified).collect::<Vec<_>>(), [false, true, false]);
    marks.update(7, &json!({"id": 4, "verified": true}));
    assert_eq!(marks.of(&path).iter().map(|b| b.verified).collect::<Vec<_>>(), [false, true, true]);
    marks.leave(7);
    assert!(marks.of(&path).iter().all(|b| !b.verified));
    marks.apply(&path, Gutter::Ask(4, Ask::Log));
    assert_eq!(marks.ask, Some((path.clone(), 4, Ask::Log)));
    let mut session = crate::settings::Session { folder: Some(PathBuf::from("/w")), ..Default::default() };
    restore(&session, &mut Marks::default(), &mut vec![]);
    marks.folder = session.folder.clone();
    store(&mut session, &marks, &["x + 1".into()]);
    let (mut back, mut watches) = (Marks::default(), vec![]);
    restore(&session, &mut back, &mut watches);
    assert_eq!(watches, ["x + 1"]);
    assert_eq!(back.of(&path).len(), 3);
    assert_eq!(back.of(&path)[1].condition, "x > 1");
    let text = serde_json::to_string(&session).unwrap();
    let read: crate::settings::Session = serde_json::from_str(&text).unwrap();
    assert_eq!(read.breakpoints[&PathBuf::from("/w")][&path][2].log, "x is {x}");
    marks.apply(&path, Gutter::Remove(7));
    marks.clear();
    assert!(marks.files.is_empty() && marks.changed.iter().any(|c| same(c, &path)));
}

pub(super) fn adapter(file: PathBuf, x: &'static str) -> (u16, Receiver<Value>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut writer = stream.try_clone().unwrap();
        let mut reader = BufReader::new(stream);
        let mut seq = 100;
        let mut frame_line = 3;
        let mut continued = false;
        let mut send = |writer: &mut std::net::TcpStream, mut message: Value| {
            seq += 1;
            message["seq"] = json!(seq);
            writer.write_all(crate::lsp::frame(&message).as_bytes()).unwrap();
        };
        while let Some(request) = crate::lsp::read_message(&mut reader) {
            let _ = tx.send(request.clone());
            let command = request["command"].as_str().unwrap_or_default().to_owned();
            let reply = |body: Value| json!({"type": "response", "request_seq": request["seq"], "command": command, "success": true, "body": body});
            let event = |name: &str, body: Value| json!({"type": "event", "event": name, "body": body});
            match command.as_str() {
                "initialize" => {
                    let caps = json!({"supportsConfigurationDoneRequest": true, "supportsSetVariable": true, "supportsGotoTargetsRequest": true, "supportsConditionalBreakpoints": true,
                        "supportsFunctionBreakpoints": x != "4", "supportsDataBreakpoints": x != "4", "supportsHitConditionalBreakpoints": x != "2",
                        "supportsLogPoints": true, "exceptionBreakpointFilters": [{"filter": "raised", "label": "Raised Exceptions", "default": true}],
                        "supportsDisassembleRequest": true, "supportsReadMemoryRequest": true, "supportsSteppingGranularity": true});
                    send(&mut writer, reply(caps));
                    send(&mut writer, event("initialized", json!({})));
                }
                "dataBreakpointInfo" => {
                    let name = &request["arguments"]["name"];
                    let id = name.as_str().filter(|s| *s != "unavailable").map(|s| format!("{x}-{s}"));
                    send(&mut writer, reply(json!({"dataId": id, "accessTypes": ["read", "write"], "description": "No storage"})));
                }
                "setFunctionBreakpoints" | "setDataBreakpoints" => {
                    let found: Vec<_> = request["arguments"]["breakpoints"].as_array().unwrap().iter().enumerate()
                        .map(|(i, b)| json!({"id": i + if command == "setFunctionBreakpoints" { 50 } else { 100 }, "verified": b["name"] != "missing"})).collect();
                    send(&mut writer, reply(json!({"breakpoints": found})));
                }
                "setBreakpoints" => {
                    let count = request["arguments"]["breakpoints"].as_array().map_or(0, Vec::len);
                    let found: Vec<Value> = (0..count).map(|i| json!({"id": i + 1, "verified": true})).collect();
                    send(&mut writer, reply(json!({"breakpoints": found})));
                }
                "configurationDone" => {
                    send(&mut writer, reply(json!({})));
                    send(&mut writer, event("output", json!({"category": "stdout", "output": "hello from "})));
                    send(&mut writer, event("output", json!({"category": "stdout", "output": "the program\n"})));
                    send(&mut writer, event("stopped", json!({"reason": "breakpoint", "threadId": 1})));
                }
                "threads" => send(&mut writer, reply(json!({"threads": [{"id": 1, "name": "main"}]}))),
                "stackTrace" => send(&mut writer, reply(json!({"stackFrames": [
                    {"id": 7, "name": "main", "line": frame_line, "column": 5, "source": {"path": file.to_string_lossy()}, "instructionPointerReference": "0x1000"},
                    {"id": 8, "name": "start", "line": 1, "column": 1},
                ]}))),
                "scopes" => send(&mut writer, reply(json!({"scopes": [{"name": "Locals", "variablesReference": 100}, {"name": "Arguments", "variablesReference": 150}, {"name": "Globals", "variablesReference": 200, "expensive": true}]}))),
                "variables" if request["arguments"]["variablesReference"] == 150 => send(&mut writer, reply(json!({"variables": [{"name": "arg", "value": "5"}]}))),
                "variables" if request["arguments"]["variablesReference"].as_i64() >= Some(300) => {
                    let args = &request["arguments"];
                    let (reference, start, count) = (args["variablesReference"].as_u64().unwrap(), args["start"].as_u64().unwrap(), args["count"].as_u64().unwrap());
                    let size = match reference { 300 => 1000, 500 => 64, _ => 3 };
                    let item = |i: u64| match reference {
                        300 => json!({"name": format!("[{i}]"), "value": "{ size=3 }", "variablesReference": 1000 + i}),
                        500 => json!({"name": format!("[{i}]"), "value": i.to_string(), "variablesReference": 0}),
                        row => json!({"name": format!("[{i}]"), "value": ((row - 1000) * 10 + i).to_string(), "variablesReference": 0}),
                    };
                    let mut list: Vec<Value> = (start..(start + count).min(size)).map(item).collect();
                    list.push(json!({"name": "[size]", "value": size.to_string(), "variablesReference": 0}));
                    send(&mut writer, reply(json!({"variables": list})));
                }
                "variables" => send(&mut writer, reply(json!({"variables": [{"name": "x", "value": x, "type": "int", "variablesReference": 0, "memoryReference": "0x2000"}, {"name": "items", "value": "[2]", "variablesReference": 101}]}))),
                "disassemble" => send(&mut writer, reply(json!({"instructions": [
                    {"address": "0x0ffe", "instructionBytes": "90", "instruction": "nop", "symbol": "main", "location": {"path": file.to_string_lossy()}, "line": 3},
                    {"address": "0x1000", "instructionBytes": "c3", "instruction": "ret", "symbol": "main", "line": 3},
                ]}))),
                "readMemory" => send(&mut writer, reply(json!({"address": "0x2000", "data": "SGVsbG8=", "unreadableBytes": 2}))),
                "next" => {
                    send(&mut writer, reply(json!({})));
                    send(&mut writer, event("stopped", json!({"reason": "step", "threadId": 1})));
                }
                "evaluate" => {
                    let expression = request["arguments"]["expression"].as_str().unwrap_or_default();
                    let result = if expression == "x * 2" { "84" } else { "42" };
                    let body = match expression {
                        "grid" if frame_line == 4 => {
                            send(&mut writer, json!({"type": "response", "request_seq": request["seq"], "command": command, "success": false, "message": "no symbol grid"}));
                            continue;
                        }
                        "grid" => json!({"result": "{ size=1000 }", "type": "std::vector<std::vector<int>>", "variablesReference": 300}),
                        "p" => json!({"result": "0x10", "type": "int *", "variablesReference": 7}),
                        "*(int(*)[64])(p)" => json!({"result": "{...}", "type": "int [64]", "variablesReference": 500, "indexedVariables": 64}),
                        _ => json!({"result": result, "variablesReference": 0}),
                    };
                    send(&mut writer, reply(body));
                }
                "gotoTargets" => {
                    let targets = if request["arguments"]["line"] == 2 { json!([{"id": 17}, {"id": 18}]) } else { json!([]) };
                    send(&mut writer, reply(json!({"targets": targets})));
                }
                "goto" => {
                    frame_line = 2;
                    send(&mut writer, event("stopped", json!({"reason": "goto"})));
                    send(&mut writer, reply(json!({})));
                }
                "continue" if !continued => {
                    continued = true;
                    frame_line = 4;
                    send(&mut writer, reply(json!({"allThreadsContinued": true})));
                    send(&mut writer, event("stopped", json!({"reason": "exception", "threadId": 1})));
                }
                "continue" => {
                    send(&mut writer, reply(json!({"allThreadsContinued": true})));
                    send(&mut writer, event("exited", json!({"exitCode": 0})));
                    send(&mut writer, event("terminated", json!({})));
                }
                "disconnect" => {
                    send(&mut writer, reply(json!({})));
                    break;
                }
                _ => send(&mut writer, reply(json!({}))),
            }
        }
    });
    (port, rx)
}

#[test]
fn runs_a_full_session_against_a_fake_adapter() {
    let dir = std::env::temp_dir().join(format!("halo-debug-session-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".vscode")).unwrap();
    let file = dir.join("main.py");
    std::fs::write(&file, "a = 1\nb = 2\nx = 42\nprint(x)\n").unwrap();
    let (port, requests) = adapter(file.clone(), "42");
    let launch = format!("{{\n // fake\n \"configurations\": [{{\"type\": \"fake\", \"request\": \"launch\", \"name\": \"Fake\", \"program\": \"${{file}}\", \"debugServer\": {port}, \"custom\": [1,],}},]}}");
    std::fs::write(launch_path(&dir), launch).unwrap();

    let ctx = egui::Context::default();
    let settings = Settings::default();
    let (mut marks, mut bottom, mut panel, mut cmds, mut tasks) = (Marks::default(), BottomPanel::new(), false, vec![], Tasks::default());
    marks.toggle(&file, 2);
    marks.set(&file, 3, ["x > 1".into(), String::new(), String::new()]);
    marks.set(&file, 0, [String::new(), String::new(), "a is {a}".into()]);
    let mut debug = Debug::default();
    let workspace = Workspace::single(dir.clone());
    debug.watches.push("x * 2".into());
    macro_rules! env {
        () => {
            Env { folder: Some(&dir), workspace: &workspace, file: Some(file.clone()), cursor_line: Some(2), settings: &settings, marks: &mut marks, bottom: &mut bottom, tasks: &mut tasks, panel: &mut panel, cmds: &mut cmds, ctx: &ctx }
        };
    }
    macro_rules! pump {
        ($done:expr) => {{
            let deadline = Instant::now() + Duration::from_secs(10);
            while !($done)(&debug, &bottom) {
                assert!(Instant::now() < deadline, "the session did not reach the expected state");
                debug.poll(&mut env!());
                std::thread::sleep(Duration::from_millis(5));
            }
        }};
    }
    assert!(debug.exec(&Command::StartDebugging, &mut env!()));
    assert!(debug.active() && bottom.console.active && marks.live);
    pump!(|d: &Debug, _: &BottomPanel| d.live.first().is_some_and(|l| l.children.contains_key(&100) && l.children.contains_key(&150)));

    let live = &debug.live[0];
    assert_eq!(live.state, State::Stopped);
    assert_eq!(live.threads, [(1, "main".to_owned())]);
    assert_eq!(live.frames.len(), 2);
    assert_eq!(live.scopes.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Locals", "Arguments", "Globals"]);
    assert!(debug.expanded.contains("/Locals") && !debug.expanded.contains("/Globals"));
    assert_eq!(live.children[&100].iter().map(|v| (v.name.as_str(), v.value.as_str())).collect::<Vec<_>>(), [("x", "42"), ("items", "[2]")]);
    assert_eq!(marks.inline_label("arg + x + arg"), "arg = 5, x = 42");
    assert_eq!(marks.stopped, Some((file.clone(), 2)));
    assert!(cmds.contains(&Command::OpenPath(file.clone())) && cmds.contains(&Command::GoTo(3, 5)));
    assert_eq!(debug.filters, [("raised".to_owned(), "Raised Exceptions".to_owned(), true)]);
    assert!(marks.of(&file).iter().all(|b| b.verified));
    assert!(bottom.console.text().contains("hello from the program\n"));
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320.0, 700.0))), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        debug.ui(ui, &Theme::dark(), &mut env!());
        debug.toolbar(ui.ctx(), &Theme::dark(), 40.0, &mut marks, &mut vec![]);
        bottom.console.ui(ui, Rect::from_min_size(pos2(0.0, 500.0), vec2(320.0, 200.0)), &Theme::dark(), 13.0);
    });
    out.textures_delta.clear();

    pump!(|d: &Debug, _: &BottomPanel| d.live.first().is_some_and(|l| l.watch.contains_key("x * 2")));
    assert_eq!(debug.live[0].watch["x * 2"], Ok("84".to_owned()));
    bottom.console.submitted.push("x".into());
    pump!(|_: &Debug, b: &BottomPanel| b.console.text().ends_with("the program\n42\n"));

    debug.live[0].caps["supportsGotoTargetsRequest"] = json!(false);
    assert!(debug.exec(&Command::JumpToCursor, &mut env!()));
    assert!(!marks.cursor.allows(&Command::JumpToCursor));
    debug.live[0].caps["supportsGotoTargetsRequest"] = json!(true);
    let mut missing = env!();
    missing.cursor_line = Some(1);
    assert!(debug.exec(&Command::JumpToCursor, &mut missing));
    pump!(|d: &Debug, _: &BottomPanel| d.live[0].cursor_commands().allows(&Command::JumpToCursor));
    assert_eq!(marks.stopped, Some((file.clone(), 2)));
    assert!(debug.exec(&Command::JumpToCursor, &mut env!()));
    pump!(|d: &Debug, _: &BottomPanel| d.live.first().is_some_and(|l| l.reason == "goto" && l.children.contains_key(&100)));
    assert_eq!(marks.stopped, Some((file.clone(), 1)));

    assert!(debug.exec(&Command::RunToCursor, &mut env!()));
    assert!(!marks.of(&file).iter().any(|b| b.line == 1));
    pump!(|d: &Debug, _: &BottomPanel| d.live.first().is_some_and(|l| l.reason == "exception" && l.children.contains_key(&100)));
    assert_eq!(marks.stopped, Some((file.clone(), 3)));
    assert!(debug.live[0].temporary.is_none());

    let shown = |d: &Debug, title: &str, part: &str| d.views.out.iter().any(|o| o.0 == title && o.1.contains(part));
    assert_eq!(debug.live[0].children[&100][0].memory.as_deref(), Some("0x2000"));
    assert!(debug.exec(&Command::OpenDisassembly, &mut env!()));
    assert!(debug.views.out.iter().any(|o| o.0 == views::DISASSEMBLY && o.3));
    pump!(|d: &Debug, _: &BottomPanel| shown(d, views::DISASSEMBLY, "ret"));
    assert!(shown(&debug, views::DISASSEMBLY, "main:\n  0x0ffe  90  nop  ; main.py:3\n  0x1000  c3  ret\n"));
    assert!(debug.views.out.iter().any(|o| o.0 == views::DISASSEMBLY && o.2 == Some(2)));
    assert_eq!(marks.band, Some((views::DISASSEMBLY.to_owned(), 2)));
    let live = &mut debug.live[0];
    debug.views.open_memory(live, "0x2000".into(), "x".into());
    pump!(|d: &Debug, _: &BottomPanel| shown(d, views::MEMORY, "00002000"));
    assert!(shown(&debug, views::MEMORY, "x at 0x2000, 7 bytes\n\n00002000  48 65 6C 6C 6F ?? ?? "));
    assert!(shown(&debug, views::MEMORY, " Hello??\n"));
    debug.views.out.clear();
    debug.views.focused = true;
    assert!(debug.exec(&Command::StepOver, &mut env!()));
    pump!(|d: &Debug, _: &BottomPanel| shown(d, views::DISASSEMBLY, "ret") && shown(d, views::MEMORY, "Hello"));
    debug.views.focused = false;

    assert!(debug.exec(&Command::StartDebugging, &mut env!()));
    pump!(|d: &Debug, _: &BottomPanel| !d.active());
    assert!(marks.inline.is_empty());
    assert!(!marks.live && marks.stopped.is_none() && !bottom.console.active);
    assert!(bottom.console.text().contains("Process exited with code 0."));

    let sent: Vec<Value> = requests.try_iter().collect();
    let commands: Vec<&str> = sent.iter().filter_map(|r| r["command"].as_str()).collect();
    let order = ["initialize", "launch", "setBreakpoints", "setExceptionBreakpoints", "configurationDone", "threads", "stackTrace", "scopes", "continue"];
    let mut at = 0;
    for name in order {
        at += commands[at..].iter().position(|c| *c == name).unwrap_or_else(|| panic!("{name} was not sent in order: {commands:?}"));
    }
    let launch = sent.iter().find(|r| r["command"] == "launch").unwrap();
    assert_eq!(launch["arguments"]["program"], json!(file.to_string_lossy()));
    assert_eq!(launch["arguments"]["custom"], json!([1]));
    let breakpoints = sent.iter().find(|r| r["command"] == "setBreakpoints").unwrap();
    assert_eq!(breakpoints["arguments"]["breakpoints"], json!([{"line": 1, "logMessage": "a is {a}"}, {"line": 3}, {"line": 4, "condition": "x > 1"}]));
    let sets: Vec<_> = sent.iter().filter(|r| r["command"] == "setBreakpoints").map(|r| &r["arguments"]).collect();
    assert_eq!(sets.len(), 3);
    assert_eq!(sets[1]["breakpoints"][3], json!({"line": 2}));
    assert_eq!(sets[0], sets[2]);
    assert!(!sent.iter().any(|r| r["command"] == "variables" && r["arguments"]["variablesReference"] == 200));
    let targets: Vec<_> = sent.iter().filter(|r| r["command"] == "gotoTargets").map(|r| &r["arguments"]).collect();
    assert_eq!(targets.len(), 2);
    assert_eq!(*targets[1], json!({"source": {"path": file}, "line": 2}));
    let jumps: Vec<_> = sent.iter().filter(|r| r["command"] == "goto").collect();
    assert_eq!(jumps.len(), 1);
    assert_eq!(jumps[0]["arguments"], json!({"threadId": 1, "targetId": 17}));
    let exceptions = sent.iter().find(|r| r["command"] == "setExceptionBreakpoints").unwrap();
    assert_eq!(exceptions["arguments"]["filters"], json!(["raised"]));
    assert!(sent.iter().any(|r| r["command"] == "evaluate" && r["arguments"]["context"] == "watch" && r["arguments"]["frameId"] == 7));
    assert!(sent.iter().any(|r| r["command"] == "evaluate" && r["arguments"]["context"] == "repl" && r["arguments"]["expression"] == "x"));
    let count = |name: &str| sent.iter().filter(|r| r["command"] == name).count();
    assert_eq!((count("disassemble"), count("readMemory")), (2, 2));
    let disassemble = sent.iter().find(|r| r["command"] == "disassemble").unwrap();
    assert_eq!(disassemble["arguments"], views::disassemble_args("0x1000"));
    assert_eq!(sent.iter().find(|r| r["command"] == "readMemory").unwrap()["arguments"], views::read_args("0x2000"));
    assert_eq!(sent.iter().find(|r| r["command"] == "next").unwrap()["arguments"], json!({"threadId": 1, "granularity": "instruction"}));
    assert_eq!(sent.iter().find(|r| r["command"] == "continue").unwrap()["arguments"], json!({"threadId": 1}));
    assert_eq!(sent[0]["arguments"]["supportsMemoryReferences"], json!(true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reads_compounds_and_resolves_their_names_across_folders() {
    let text = r#"{"configurations": [{"name": "Run", "type": "x"}, {"name": "Api", "type": "x"}],
            "compounds": [{"name": "All", "configurations": ["Run", {"name": "Api"}, "Gone"], "stopAll": true, "preLaunchTask": "build"}, {"name": "Plain", "configurations": []}]}"#;
    let compounds = parse_compounds(text);
    let all = Compound { name: "All".into(), configurations: vec!["Run".into(), "Api".into(), "Gone".into()], stop_all: true, pre_launch_task: Some("build".into()), source: PathBuf::new() };
    assert_eq!(compounds[0], all);
    assert!(!compounds[1].stop_all && compounds[1].pre_launch_task.is_none() && compounds[1].configurations.is_empty());
    assert!(parse_compounds("{ bad").is_empty());
    let other = r#"{"configurations": [{"name": "Run", "type": "y"}], "compounds": [{"name": "Two", "configurations": ["Run"]}]}"#;
    let (configs, compounds, error) = launch_configs(&[(PathBuf::from("/a"), "a".into(), text.into(), "a.json".into()), (PathBuf::from("/b"), "b".into(), other.into(), "b.json".into())]);
    assert_eq!((configs[0].source.as_path(), compounds[2].source.as_path()), (Path::new("a.json"), Path::new("b.json")));
    assert!(error.is_none());
    assert_eq!(configs.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Run (a)", "Api", "Run (b)"]);
    assert_eq!(compounds[0].configurations, ["Run (a)", "Api", "Gone"]);
    assert_eq!(compounds[2].configurations, ["Run (b)"]);
    let mut console = Console::default();
    console.tagged("A", "stdout", "one ");
    console.tagged("B", "stdout", "two\n");
    console.tagged("A", "stdout", "done\n");
    console.push("stdout", "plain\n");
    assert_eq!(console.text(), "[A] one done\n[B] two\nplain\n");
}

#[test]
fn the_console_draws_only_the_rows_in_view() {
    let ctx = egui::Context::default();
    let mut console = Console::default();
    (0..3000).for_each(|i| console.push("stdout", &format!("row {i}\n")));
    let texts = |console: &mut Console| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0))), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| console.ui(ui, ui.max_rect(), &Theme::dark(), 13.0));
        out.textures_delta.clear();
        let shown: Vec<String> = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_owned()) } else { None }).collect();
        shown
    };
    (0..3).for_each(|_| drop(texts(&mut console)));
    let height: f32 = console.heights.2.iter().sum();
    let shown = texts(&mut console);
    assert!(shown.len() < 40 && shown.last().is_some_and(|t| t == "row 2999"), "{} rows, last {:?}", shown.len(), shown.last());
    console.push("stdout", "more");
    console.push("stdout", " text");
    texts(&mut console);
    let shown = texts(&mut console);
    assert!(shown.last().is_some_and(|t| t == "more text") && console.heights.2.iter().sum::<f32>() > height, "{:?}", shown.last());
}

#[test]
fn runs_several_sessions_and_compounds_against_fake_adapters() {
    let dir = std::env::temp_dir().join(format!("halo-debug-multi-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".vscode")).unwrap();
    let file = dir.join("main.py");
    std::fs::write(&file, "a = 1\nb = 2\nx = 42\nprint(x)\n").unwrap();
    let adapters: Vec<(u16, Receiver<Value>)> = ["1", "2", "3", "4"].into_iter().map(|x| adapter(file.clone(), x)).collect();
    let entry = |name: &str, port: u16| format!("{{\"type\": \"fake\", \"request\": \"launch\", \"name\": \"{name}\", \"debugServer\": {port}}}");
    let entries: Vec<String> = ["A", "B", "C", "D"].iter().zip(&adapters).map(|(name, (port, _))| entry(name, *port)).collect();
    let compounds = r#"[{"name": "Both", "configurations": ["A", "B"], "stopAll": true}, {"name": "Bad", "configurations": ["A", "Nope"]}]"#;
    std::fs::write(launch_path(&dir), format!("{{\"configurations\": [{}], \"compounds\": {compounds}}}", entries.join(", "))).unwrap();

    let ctx = egui::Context::default();
    let settings = Settings::default();
    let (mut marks, mut bottom, mut panel, mut cmds, mut tasks) = (Marks::default(), BottomPanel::new(), false, vec![], Tasks::default());
    marks.toggle(&file, 2);
    let mut debug = Debug::default();
    let workspace = Workspace::single(dir.clone());
    macro_rules! env {
        () => {
            Env { folder: Some(&dir), workspace: &workspace, file: Some(file.clone()), cursor_line: Some(2), settings: &settings, marks: &mut marks, bottom: &mut bottom, tasks: &mut tasks, panel: &mut panel, cmds: &mut cmds, ctx: &ctx }
        };
    }
    macro_rules! pump {
        ($done:expr) => {{
            let deadline = Instant::now() + Duration::from_secs(10);
            while !($done)(&debug) {
                assert!(Instant::now() < deadline, "the sessions did not reach the expected state");
                debug.poll(&mut env!());
                std::thread::sleep(Duration::from_millis(5));
            }
        }};
    }
    let paused = |d: &Debug, count: usize| d.live.len() == count && d.live.iter().all(|l| l.state == State::Stopped && l.place.is_some());

    debug.selected = "Bad".into();
    debug.exec(&Command::StartDebugging, &mut env!());
    assert_eq!(debug.compounds.len(), 2);
    assert!(!debug.active());

    debug.selected = "Both".into();
    debug.exec(&Command::StartDebugging, &mut env!());
    assert_eq!(debug.live.len(), 2);
    pump!(|d: &Debug| paused(d, 2));
    assert!(debug.live.iter().all(|l| l.group.as_deref() == Some("Both")));
    assert_eq!(marks.stopped_lines(&file), [2, 2]);
    assert_eq!(marks.stopped, Some((file.clone(), 2)));
    pump!(|_: &Debug| bottom.console.text().contains("[A] hello from the program\n") && bottom.console.text().contains("[B] hello from the program\n"));
    marks.toggle(&file, 0);
    debug.poll(&mut env!());
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320.0, 700.0))), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        debug.ui(ui, &Theme::dark(), &mut env!());
        debug.toolbar(ui.ctx(), &Theme::dark(), 40.0, &mut marks, &mut vec![]);
    });
    out.textures_delta.clear();

    debug.focus_on(0, &mut marks, &mut cmds);
    pump!(|d: &Debug| d.live[0].children.contains_key(&100));
    debug.focus_on(1, &mut marks, &mut cmds);
    pump!(|d: &Debug| d.live[1].children.contains_key(&100));
    assert_eq!(marks.inline_label("x"), "x = 2");
    debug.reply(0, Want::Variables(100, 0), true, String::new(), json!({"variables": [{"name": "x", "value": "10"}]}), &mut env!());
    assert_eq!(marks.inline_label("x"), "x = 2");
    debug.event(0, "continued", &Value::Null, &mut env!());
    assert_eq!(marks.inline_label("x"), "x = 2");
    assert!(marks.cursor.allows(&Command::JumpToCursor));
    debug.focus_on(0, &mut marks, &mut cmds);
    assert!(marks.inline.is_empty() && !marks.cursor.allows(&Command::RunToCursor));
    debug.exec(&Command::StopDebugging, &mut env!());
    pump!(|d: &Debug| !d.active());
    assert!(!marks.live && marks.paused.is_empty() && marks.stopped.is_none());
    assert!(bottom.console.text().contains("[A] Debugging ended.\n"));

    debug.selected = "C".into();
    debug.exec(&Command::StartDebugging, &mut env!());
    pump!(|d: &Debug| paused(d, 1));
    debug.selected = "D".into();
    debug.exec(&Command::RunWithoutDebugging, &mut env!());
    pump!(|d: &Debug| paused(d, 2));
    assert_eq!((debug.focus, debug.live[1].config.name.as_str()), (1, "D"));
    pump!(|d: &Debug| d.live[1].children.contains_key(&100));
    debug.focus_on(0, &mut marks, &mut cmds);
    debug.exec(&Command::JumpToCursor, &mut env!());
    debug.focus_on(1, &mut marks, &mut cmds);
    assert!(marks.cursor.allows(&Command::JumpToCursor));
    pump!(|d: &Debug| d.live[0].reason == "goto" && d.live[0].children.contains_key(&100));
    assert_eq!(marks.inline_label("x"), "x = 3");
    debug.exec(&Command::RunToCursor, &mut env!());
    debug.focus_on(1, &mut marks, &mut cmds);
    marks.toggle(&file, 3);
    pump!(|d: &Debug| d.live[0].reason == "exception" && d.live[0].children.contains_key(&100));
    assert_eq!(marks.stopped_lines(&file), [3, 2]);
    debug.focus_on(1, &mut marks, &mut cmds);
    assert_eq!(marks.inline_label("x"), "x = 4");
    debug.exec(&Command::StopDebugging, &mut env!());
    pump!(|d: &Debug| d.live.len() == 1);
    assert_eq!((debug.focus, debug.live[0].config.name.as_str()), (0, "C"));
    assert!(debug.active() && bottom.console.active && marks.live);
    assert_eq!(marks.inline_label("x"), "x = 3");
    assert_eq!(marks.stopped, Some((file.clone(), 3)));
    assert!(marks.cursor.allows(&Command::RunToCursor));
    debug.exec(&Command::StartDebugging, &mut env!());
    pump!(|d: &Debug| !d.active());

    let sent: Vec<Vec<Value>> = adapters.iter().map(|(_, rx)| rx.try_iter().collect()).collect();
    let count = |i: usize, name: &str| sent[i].iter().filter(|r| r["command"] == name).count();
    assert_eq!((count(0, "setBreakpoints"), count(1, "setBreakpoints")), (2, 2));
    assert_eq!((count(0, "disconnect"), count(1, "disconnect")), (1, 1));
    assert_eq!((count(2, "gotoTargets"), count(2, "goto"), count(2, "continue")), (1, 1, 2));
    assert_eq!((count(3, "gotoTargets"), count(3, "goto"), count(3, "continue"), count(3, "disconnect")), (0, 0, 0, 1));
    let points = |i: usize| sent[i].iter().filter(|r| r["command"] == "setBreakpoints").map(|r| &r["arguments"]["breakpoints"]).collect::<Vec<_>>();
    let (c, d) = (points(2), points(3));
    assert_eq!(c.len(), 4);
    assert_eq!(d.len(), 0);
    assert_eq!(c[2], &json!([{"line": 1}, {"line": 3}, {"line": 4}, {"line": 2}]));
    assert_eq!(c[3], &json!([{"line": 1}, {"line": 3}, {"line": 4}]));
    assert!(sent[3].iter().any(|r| r["command"] == "launch" && r["arguments"]["noDebug"] == true));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn picks_a_process_before_attaching_to_a_fake_adapter() {
    let dir = std::env::temp_dir().join(format!("halo-debug-pick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join(".vscode")).unwrap();
    let file = dir.join("main.py");
    std::fs::write(&file, "x = 42\n").unwrap();
    let (port, requests) = adapter(file.clone(), "42");
    let entry = format!("{{\"type\": \"fake\", \"request\": \"attach\", \"name\": \"Attach\", \"debugServer\": {port}, \"processId\": \"${{command:pickProcess}}\", \"note\": \"pid ${{command:pickMyProcess}} in ${{workspaceFolder}}\"}}");
    std::fs::write(launch_path(&dir), format!("{{\"configurations\": [{entry}]}}")).unwrap();

    let ctx = egui::Context::default();
    let settings = Settings::default();
    let (mut marks, mut bottom, mut panel, mut cmds, mut tasks) = (Marks::default(), BottomPanel::new(), false, vec![], Tasks::default());
    let mut debug = Debug::default();
    let workspace = Workspace::single(dir.clone());
    macro_rules! env {
        () => {
            Env { folder: Some(&dir), workspace: &workspace, file: Some(file.clone()), cursor_line: None, settings: &settings, marks: &mut marks, bottom: &mut bottom, tasks: &mut tasks, panel: &mut panel, cmds: &mut cmds, ctx: &ctx }
        };
    }
    macro_rules! pump {
        ($done:expr) => {{
            let deadline = Instant::now() + Duration::from_secs(30);
            while !($done)(&debug) {
                assert!(Instant::now() < deadline, "the session did not reach the expected state");
                debug.poll(&mut env!());
                std::thread::sleep(Duration::from_millis(5));
            }
        }};
    }
    let me = std::process::id();
    debug.exec(&Command::StartDebugging, &mut env!());
    assert!(!debug.active() && debug.picking.is_some());
    debug.exec(&Command::StopDebugging, &mut env!());
    debug.exec(&Command::AttachProcess(me), &mut env!());
    assert!(!debug.active() && debug.picking.is_none());

    debug.exec(&Command::StartDebugging, &mut env!());
    pump!(|d: &Debug| d.choices.is_some());
    let choices = debug.choices.take().unwrap();
    assert!(choices.iter().any(|c| c.2 == Command::AttachProcess(me)));
    debug.exec(&Command::AttachProcess(me), &mut env!());
    assert!(debug.active() && debug.picking.is_none());
    pump!(|d: &Debug| d.live.first().is_some_and(|l| l.state == State::Stopped));
    debug.exec(&Command::StopDebugging, &mut env!());
    pump!(|d: &Debug| !d.active());

    let sent: Vec<Value> = requests.try_iter().collect();
    let attach = sent.iter().find(|r| r["command"] == "attach").unwrap();
    assert_eq!(attach["arguments"]["processId"], json!(me));
    assert_eq!(attach["arguments"]["note"], json!(format!("pid {me} in {}", dir.to_string_lossy())));
    assert!(!sent.iter().any(|r| r["command"] == "launch"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nothing_is_started_in_a_folder_that_is_not_trusted() {
    let folder = std::env::temp_dir().join(format!("halo-debug-trust-{}", std::process::id()));
    let (ctx, settings, workspace) = (egui::Context::default(), Settings::default(), Workspace::default());
    let (mut marks, mut bottom, mut tasks, mut cmds, mut panel) = (Marks::default(), BottomPanel::new(), Tasks::default(), vec![], false);
    let mut debug = Debug::default();
    let config = Config { folder: Some(folder.clone()), ..parse_launch(r#"{"configurations": [{"name": "a", "type": "x", "debugServer": 9}]}"#).unwrap().remove(0) };
    crate::trust::DISTRUSTED.lock().unwrap().push(folder.clone());
    for left in [0, 1] {
        let mut env = Env { folder: None, workspace: &workspace, file: None, cursor_line: None, settings: &settings, marks: &mut marks, bottom: &mut bottom, tasks: &mut tasks, panel: &mut panel, cmds: &mut cmds, ctx: &ctx };
        debug.begin(config.clone(), false, &mut env);
        assert_eq!(debug.live.len(), left);
        crate::trust::DISTRUSTED.lock().unwrap().retain(|d| *d != folder);
    }
}
