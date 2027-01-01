use super::*;

fn defs(text: &str) -> Vec<Def> {
    let (defs, errors) = defs_from(text, Origin::Config, "linux");
    assert!(errors.is_empty(), "{errors:?}");
    defs
}

fn scan(name: &str, lines: &[&str]) -> Vec<Found> {
    let mut scan = Scan::new(builtin(name).unwrap(), false);
    lines.iter().flat_map(|l| scan.feed(l)).filter_map(|e| if let Event::Found(f) = e { Some(f) } else { None }).collect()
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("halo-tasks-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn parses_jsonc_and_task_forms() {
    let text = r#"{
            // comment with "quotes" and a trailing comma below
            "version": "2.0.0",
            "tasks": [
                { "label": "build", "type": "shell", "command": "cargo build", "args": ["--release",],
                  "group": { "kind": "build", "isDefault": true }, /* block */
                  "options": { "cwd": "${workspaceFolder}/sub", "env": { "A": "1" } },
                  "problemMatcher": ["$rustc"], "url": "http://x/y",
                  "windows": { "command": "cargo.exe" }, "linux": { "command": "cargo-linux", "options": { "env": { "B": "2" } } } },
                { "label": "t", "command": "x", "group": "test", "isBackground": true, "presentation": { "reveal": "never" } },
                { "label": "all", "dependsOn": ["build", "t"], "dependsOrder": "sequence" },
                { "type": "npm", "script": "lint" },
                { "type": "cargo", "command": "check", "args": ["-q"] },
            ],
        }"#;
    let d = defs(text);
    assert_eq!(d.len(), 5);
    assert_eq!((d[0].command.as_str(), d[0].args.clone()), ("cargo-linux", vec!["--release".to_owned()]));
    assert_eq!(d[0].group.as_deref(), Some("build"));
    assert!(d[0].default);
    assert_eq!(d[0].cwd.as_deref(), Some("${workspaceFolder}/sub"));
    assert_eq!(d[0].env.len(), 2);
    assert_eq!(d[0].matchers[0].owner, "rustc");
    let (windows, _) = defs_from(text, Origin::Config, "windows");
    assert_eq!(windows[0].command, "cargo.exe");
    assert_eq!(d[1].group.as_deref(), Some("test"));
    assert!(d[1].background && !d[1].reveal && !d[1].default);
    assert!(d[2].sequence && d[2].depends == ["build", "t"]);
    assert_eq!((d[3].label.as_str(), d[3].command.as_str(), d[3].args.join(" ")), ("npm: lint", "npm", "run lint".to_owned()));
    assert_eq!((d[4].label.as_str(), d[4].args.join(" ")), ("cargo check", "check -q".to_owned()));
    let (none, errors) = defs_from(r#"{"tasks": [{"label": "x"}, {"command": "y"}]}"#, Origin::Config, "linux");
    assert!(none.is_empty() && errors.len() == 2);
    assert!(defs_from("{", Origin::Config, "linux").1[0].contains("could not be read"));
}

#[test]
fn substitutes_variables() {
    let mut all = Workspace::single(PathBuf::from("/w"));
    all.add(PathBuf::from("/other/api"));
    let vars = Vars { workspace: PathBuf::from("/w"), file: Some(PathBuf::from("/w/src/main.rs")), all };
    let ok = |t: &str| substitute(t, &vars).unwrap();
    assert_eq!(ok("${workspaceFolder}"), "/w");
    assert_eq!(ok("${file}"), "/w/src/main.rs");
    assert_eq!(ok("${fileBasename}|${fileBasenameNoExtension}|${fileDirname}"), "main.rs|main|/w/src");
    assert_eq!(PathBuf::from(ok("${relativeFile}")), PathBuf::from("src/main.rs"));
    assert_eq!(ok("a-${env:CARGO_PKG_NAME}-${env:HALO_TASKS_MISSING}-b"), "a-halo--b");
    assert_eq!(ok("${unknown} ${open"), "${unknown} ${open");
    assert_eq!(PathBuf::from(ok("${workspaceFolder:api}")), PathBuf::from("/other/api"));
    assert_eq!(ok("${workspaceFolder:nope}"), "${workspaceFolder:nope}");
    assert!(substitute("${file}", &Vars::default()).is_err());
    assert_eq!(ok("${workspaceFolderBasename}|${fileExtname}|${fileDirnameBasename}|${relativeFileDirname}|${cwd}${/}x"), "w|.rs|src|src|/w/x");
    assert_eq!(ok("${fileWorkspaceFolder}"), "/w");
    let here = Vars { workspace: std::env::temp_dir(), file: Some(std::env::temp_dir().join("a")), all: Workspace::default() };
    let home = dirs::home_dir().unwrap().to_string_lossy().into_owned();
    assert_eq!(substitute("${userHome}${pathSeparator}|${relativeFileDirname}|${fileExtname}", &here).unwrap(), format!("{home}{}|.|", std::path::MAIN_SEPARATOR));
}

#[test]
fn strips_ansi() {
    assert_eq!(strip_ansi("\u{1b}[1m\u{1b}[31merror\u{1b}[0m: x\u{1b}]0;title\u{7}!"), "error: x!");
}

#[test]
fn rustc_matcher() {
    let found = scan("$rustc", &[
        "\u{1b}[1;31merror[E0425]\u{1b}[0m: cannot find value `x` in this scope",
        "  --> src/main.rs:2:5",
        "   |",
        "warning: unused variable: `y`",
        " --> src/lib.rs:10:9",
        "error: aborting due to 1 previous error",
    ]);
    assert_eq!(found.len(), 2);
    assert_eq!((found[0].file.as_str(), found[0].line, found[0].column, found[0].severity), ("src/main.rs", 2, 5, 1));
    assert_eq!((found[0].code.as_deref(), found[0].message.as_str()), (Some("E0425"), "cannot find value `x` in this scope"));
    assert_eq!((found[1].severity, found[1].line), (2, 10));
}

#[test]
fn tsc_and_watch_matchers() {
    for name in ["$tsc", "$tsc-watch"] {
        let mut scan = Scan::new(builtin(name).unwrap(), true);
        scan.active = true;
        let a = scan.feed("src/a.ts(3,5): error TS2322: Type 'string' is not assignable to type 'number'.");
        let b = scan.feed("src/b.ts:7:1 - warning TS6133: 'x' is declared but never used.");
        let found: Vec<_> = a.into_iter().chain(b).collect();
        assert_eq!(found.len(), 2);
        let Event::Found(first) = &found[0] else { panic!() };
        assert_eq!((first.file.as_str(), first.line, first.column, first.code.as_deref()), ("src/a.ts", 3, 5, Some("TS2322")));
        let Event::Found(second) = &found[1] else { panic!() };
        assert_eq!((second.file.as_str(), second.severity), ("src/b.ts", 2));
    }
}

#[test]
fn eslint_matchers_with_loop() {
    let found = scan("$eslint-stylish", &[
        "/p/src/a.js",
        "  1:10  error    'x' is defined but never used  no-unused-vars",
        "  4:1   warning  Unexpected console statement   no-console",
        "",
        "/p/src/b.js",
        "  2:3  error  Parsing error: Unexpected token",
        "",
        "\u{2716} 3 problems (2 errors, 1 warning)",
    ]);
    assert_eq!(found.len(), 3);
    assert_eq!((found[0].file.as_str(), found[0].line, found[0].column, found[0].code.as_deref()), ("/p/src/a.js", 1, 10, Some("no-unused-vars")));
    assert_eq!((found[1].file.as_str(), found[1].severity, found[1].message.as_str()), ("/p/src/a.js", 2, "Unexpected console statement"));
    assert_eq!((found[2].file.as_str(), found[2].code.clone(), found[2].message.as_str()), ("/p/src/b.js", None, "Parsing error: Unexpected token"));
    let compact = scan("$eslint-compact", &["/p/a.js: line 1, col 10, Error - 'x' is defined but never used. (no-unused-vars)"]);
    assert_eq!((compact[0].file.as_str(), compact[0].line, compact[0].column, compact[0].code.as_deref()), ("/p/a.js", 1, 10, Some("no-unused-vars")));
}

#[test]
fn gcc_mscompile_and_go_matchers() {
    let gcc = scan("$gcc", &["src/main.c:12:7: warning: unused variable 'x' [-Wunused-variable]", "src/main.c:15:3: error: expected ';' before '}' token"]);
    assert_eq!((gcc[0].file.as_str(), gcc[0].line, gcc[0].column, gcc[0].severity), ("src/main.c", 12, 7, 2));
    assert_eq!(gcc[1].severity, 1);
    let ms = scan("$msCompile", &[
        "  1>c:\\src\\a.cpp(10,5): error C2065: 'x': undeclared identifier [c:\\src\\a.vcxproj]",
        "b.cs(7): warning CS0168: The variable 'e' is declared but never used",
    ]);
    assert_eq!((ms[0].file.as_str(), ms[0].line, ms[0].column, ms[0].code.as_deref()), ("c:\\src\\a.cpp", 10, 5, Some("C2065")));
    assert_eq!((ms[1].file.as_str(), ms[1].line, ms[1].severity), ("b.cs", 7, 2));
    let go = scan("$go", &["# command-line-arguments", "./main.go:5:2: undefined: foo", "pkg/util.go:9: missing return"]);
    assert_eq!((go[0].file.as_str(), go[0].line, go[0].column, go[0].message.as_str()), ("./main.go", 5, 2, "undefined: foo"));
    assert_eq!((go[1].line, go[1].column), (9, 1));
    assert_eq!(go[0].severity, 1);
}

#[test]
fn inline_matcher_with_multiline_loop() {
    let spec = json!({
        "owner": "mine", "severity": "warning", "fileLocation": ["relative", "${workspaceFolder}/src"],
        "pattern": [
            {"regexp": r"^File: (.+)$", "file": 1},
            {"regexp": r"^\s+(\d+),(\d+)-(\d+),(\d+): (\w+)?: (.+)$", "line": 1, "column": 2, "endLine": 3, "endColumn": 4, "severity": 5, "message": 6, "loop": true},
        ]
    });
    let mut scan = Scan::new(parse_matcher(&spec).unwrap(), false);
    let lines = ["File: a.x", "  1,2-1,5: error: bad", "  7,1-8,2: : plain", "noise", "  9,9-9,9: error: orphan", "File: b.x", "  3,3-3,4: note: n"];
    let found: Vec<Found> = lines.iter().flat_map(|l| scan.feed(l)).filter_map(|e| if let Event::Found(f) = e { Some(f) } else { None }).collect();
    assert_eq!(found.len(), 3);
    assert_eq!((found[0].file.as_str(), found[0].end, found[0].severity), ("a.x", Some((1, 5)), 1));
    assert_eq!((found[1].line, found[1].severity, found[1].message.as_str()), (7, 2, "plain"));
    assert_eq!((found[2].file.as_str(), found[2].severity), ("b.x", 3));
    let vars = Vars { workspace: PathBuf::from("/w"), file: None, all: Workspace::default() };
    assert_eq!(locate("./a.x", scan.matcher.base.as_deref(), Path::new("/cwd"), &vars), PathBuf::from("/w/src/a.x"));
    assert_eq!(locate("a.x", None, Path::new("/cwd"), &vars), PathBuf::from("/cwd/a.x"));
    let single = json!({"pattern": {"regexp": r"^(\S+):(\d+): (.*)$", "file": 1, "line": 2, "message": 3}});
    assert_eq!(parse_matcher(&single).unwrap().owner, "external");
    assert!(parse_matcher(&json!({"pattern": {"regexp": "("}})).is_err());
    assert!(parse_matcher(&json!({})).is_err());
}

#[test]
fn background_begin_and_end() {
    let spec = json!({"owner": "w", "pattern": {"regexp": r"^E (.+) (\d+)$", "file": 1, "line": 2, "message": 1},
        "background": {"beginsPattern": "^start", "endsPattern": "^done"}});
    let mut scan = Scan::new(parse_matcher(&spec).unwrap(), true);
    assert!(!scan.active);
    assert!(scan.feed("E ignored 1").is_empty());
    assert_eq!(scan.feed("start"), vec![Event::Begin]);
    assert!(matches!(scan.feed("E a.rs 3").as_slice(), [Event::Found(_)]));
    assert_eq!(scan.feed("done"), vec![Event::End]);
    assert!(scan.feed("E late 4").is_empty());
    let mut plain = Scan::new(parse_matcher(&spec).unwrap(), false);
    assert!(plain.active && matches!(plain.feed("E a.rs 3").as_slice(), [Event::Found(_)]));
    let watch = Scan::new(builtin("$tsc-watch").unwrap(), true);
    assert!(watch.active);
    let mut watch = watch;
    assert_eq!(watch.feed("[10:01:02 AM] File change detected. Starting incremental compilation..."), vec![Event::Begin]);
    assert_eq!(watch.feed("[10:01:05 AM] Found 0 errors. Watching for file changes."), vec![Event::End]);
}

#[test]
fn finds_fresh_lines() {
    let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(fresh(&v(&[]), &v(&["a", "b"])), 0);
    assert_eq!(fresh(&v(&["a", "b"]), &v(&["a", "b", "c"])), 2);
    assert_eq!(fresh(&v(&["a", "b", "c"]), &v(&["b", "c", "d"])), 2);
    assert_eq!(fresh(&v(&["a", "b"]), &v(&["x", "y"])), 0);
}

fn graph(text: &str, root: &str) -> Result<Sched, String> {
    Sched::new(&defs(text), root)
}

fn started(sched: &mut Sched) -> Vec<String> {
    sched.start().into_iter().map(|n| sched.nodes[n].label.clone()).collect()
}

#[test]
fn orders_parallel_and_sequence_dependencies() {
    let tasks = |order: &str| {
        format!(
            r#"{{"tasks": [
                {{"label": "all", "dependsOn": ["a", "b", "c"], "dependsOrder": "{order}"}},
                {{"label": "a", "command": "x"}}, {{"label": "b", "command": "x", "isBackground": true}}, {{"label": "c", "command": "x", "dependsOn": "d"}},
                {{"label": "d", "command": "x"}}]}}"#
        )
    };
    let mut parallel = graph(&tasks("parallel"), "all").unwrap();
    let first = started(&mut parallel);
    assert_eq!(first, ["a", "b", "d"]);
    let a = parallel.nodes.iter().position(|n| n.label == "a").unwrap();
    let (b, c, d) = (a + 1, a + 2, a + 3);
    parallel.finish(a, true);
    parallel.ready(b);
    assert!(parallel.start().is_empty());
    parallel.finish(d, true);
    assert_eq!(started(&mut parallel), ["c"]);
    assert_eq!(parallel.outcome(), None);
    parallel.finish(c, true);
    assert!(parallel.start().is_empty());
    assert_eq!(parallel.outcome(), Some(true));
    assert!(parallel.busy());

    let mut sequence = graph(&tasks("sequence"), "all").unwrap();
    let first = started(&mut sequence);
    assert_eq!(first, ["a"]);
    assert!(sequence.start().is_empty());
    sequence.finish(1, true);
    assert_eq!(started(&mut sequence), ["b"]);
    assert!(sequence.start().is_empty());
    sequence.ready(2);
    assert_eq!(started(&mut sequence), ["d"]);
    sequence.finish(4, true);
    assert_eq!(started(&mut sequence), ["c"]);
    sequence.finish(3, true);
    assert!(sequence.start().is_empty());
    assert_eq!(sequence.outcome(), Some(true));

    let mut failing = graph(&tasks("sequence"), "all").unwrap();
    failing.start();
    failing.finish(1, false);
    assert!(failing.start().is_empty());
    assert_eq!(failing.outcome(), Some(false));
}

#[test]
fn detects_cycles_and_missing_dependencies() {
    let cyclic = r#"{"tasks": [{"label": "a", "dependsOn": "b"}, {"label": "b", "dependsOn": ["c"]}, {"label": "c", "command": "x", "dependsOn": "a"}]}"#;
    assert_eq!(graph(cyclic, "a").err().unwrap(), "Task dependency cycle: a -> b -> c -> a");
    let selfish = r#"{"tasks": [{"label": "a", "command": "x", "dependsOn": "a"}]}"#;
    assert!(graph(selfish, "a").is_err());
    let diamond = r#"{"tasks": [{"label": "a", "dependsOn": ["b", "c"]}, {"label": "b", "command": "x", "dependsOn": "d"}, {"label": "c", "command": "x", "dependsOn": "d"}, {"label": "d", "command": "x"}]}"#;
    assert_eq!(graph(diamond, "a").unwrap().nodes.len(), 4);
    let missing = r#"{"tasks": [{"label": "a", "dependsOn": "zzz"}]}"#;
    assert!(graph(missing, "a").err().unwrap().contains("zzz"));
}

#[test]
fn detects_package_managers_and_cargo() {
    let dir = temp("detect");
    std::fs::write(dir.join("package.json"), "\u{feff}{\"scripts\": {\"build\": \"tsc\", \"dev\": \"vite\"}}").unwrap();
    for (lock, pm) in [("", "npm"), ("yarn.lock", "yarn"), ("pnpm-lock.yaml", "pnpm"), ("bun.lockb", "bun")] {
        if !lock.is_empty() {
            std::fs::write(dir.join(lock), "").unwrap();
        }
        assert_eq!(package_manager(&dir), pm);
        let found: Vec<(String, String)> = detect(&dir).iter().map(|t| (t["label"].as_str().unwrap().into(), t["command"].as_str().unwrap().into())).collect();
        assert_eq!(found, [("npm: build".to_owned(), format!("{pm} run build")), ("npm: dev".to_owned(), format!("{pm} run dev"))]);
    }
    std::fs::write(dir.join("Cargo.toml"), "").unwrap();
    let (defs, errors) = load(&dir, &Settings::default(), "linux");
    assert!(errors.is_empty());
    let labels: Vec<&str> = defs.iter().map(|d| d.label.as_str()).collect();
    assert_eq!(labels, ["npm: build", "npm: dev", "cargo build", "cargo check", "cargo test", "cargo run", "cargo clippy"]);
    let cargo = defs.iter().find(|d| d.label == "cargo clippy").unwrap();
    assert_eq!((cargo.matchers[0].owner.as_str(), cargo.origin, cargo.args.clone()), ("rustc", Origin::Detected, vec!["clippy".to_owned()]));
    assert_eq!(defs.iter().find(|d| d.label == "cargo test").unwrap().group.as_deref(), Some("test"));

    std::fs::create_dir_all(dir.join(".vscode")).unwrap();
    std::fs::write(tasks_path(&dir), r#"{"tasks": [{"label": "cargo build", "command": "mine"}]}"#).unwrap();
    let mut settings = Settings::default();
    settings.tasks.push(crate::settings::Task { name: "from settings".into(), command: "echo hi".into() });
    let (merged, _) = load(&dir, &settings, "linux");
    assert_eq!(merged[0].command, "mine");
    assert_eq!(merged.iter().filter(|d| d.label == "cargo build").count(), 1);
    assert_eq!(merged.iter().find(|d| d.label == "from settings").unwrap().origin, Origin::Settings);

    let other = std::env::temp_dir().join(format!("halo-tasks-other-{}", std::process::id()));
    std::fs::create_dir_all(other.join(".vscode")).unwrap();
    std::fs::write(tasks_path(&other), r#"{"tasks": [{"label": "cargo build", "command": "theirs", "dependsOn": "lint"}, {"label": "lint", "command": "x"}]}"#).unwrap();
    let mut workspace = Workspace::single(dir.clone());
    workspace.add(other.clone());
    workspace.raw.insert("tasks".into(), json!({"tasks": [{"label": "all", "command": "y"}]}));
    let (defs, _) = load_all(&workspace, &settings, "linux");
    let find = |label: &str| defs.iter().find(|d| d.label == label).unwrap();
    let (mine, theirs) = (find(&format!("cargo build ({})", workspace.names()[0])), find(&format!("cargo build ({})", workspace.names()[1])));
    assert_eq!((mine.command.as_str(), &mine.folder, theirs.command.as_str(), &theirs.folder), ("mine", &dir, "theirs", &other));
    assert_eq!((theirs.depends.clone(), find("lint").folder.clone()), (vec!["lint".to_owned()], other.clone()));
    assert_eq!((defs.iter().filter(|d| d.label == "from settings").count(), find("all").folder.clone()), (1, dir.clone()));
    let (mine, theirs) = (mine.label.clone(), theirs.label.clone());
    let tasks = Tasks { defs, ..Default::default() };
    assert_eq!(tasks.resolve_label("cargo build", Some(&other.join("src/x.rs"))), theirs);
    assert_eq!(tasks.resolve_label("cargo build", None), mine);
    assert_eq!(tasks.resolve_label("lint", None), "lint");
    let _ = std::fs::remove_dir_all(&other);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn writes_the_default_build_task() {
    let raw = json!({"label": "cargo build", "type": "shell", "command": "cargo", "args": ["build"]});
    let created = with_default_build(None, "cargo build", &raw, "linux").unwrap();
    let doc: Value = serde_json::from_str(&created).unwrap();
    assert_eq!(doc["version"], "2.0.0");
    assert_eq!(doc["tasks"][0]["group"], json!({"kind": "build", "isDefault": true}));
    assert_eq!(doc["tasks"][0]["command"], "cargo");
    let existing = r#"{"tasks": [ // old
            {"label": "old", "command": "x", "group": {"kind": "build", "isDefault": true}},
            {"label": "mine", "command": "y"},
        ]}"#;
    let doc: Value = serde_json::from_str(&with_default_build(Some(existing), "mine", &json!({}), "linux").unwrap()).unwrap();
    assert_eq!(doc["tasks"][0]["group"], "build");
    assert_eq!(doc["tasks"][1]["group"]["isDefault"], true);
    assert_eq!(doc["tasks"].as_array().unwrap().len(), 2);
    assert!(with_default_build(Some("{"), "x", &raw, "linux").is_err());
}

#[test]
#[cfg(windows)]
fn a_task_in_a_wsl_folder_runs_inside_the_distribution() {
    let root = PathBuf::from(r"\\wsl.localhost\My Distro\home\joe\my app");
    let vars = linux_vars(&Vars { file: Some(root.join(r"src\main.c")), all: Workspace::single(root.clone()), workspace: root.clone() });
    let ok = |t: &str| substitute(t, &vars).unwrap();
    assert_eq!(ok("${workspaceFolder}|${file}|${relativeFile}"), "/home/joe/my app|/home/joe/my app/src/main.c|src/main.c");
    let (program, args) = wsl_args(&root, false, "make", &["a b".to_owned()]);
    assert_eq!(program, "wsl.exe");
    assert_eq!(args, ["-d", "\"My Distro\"", "--cd", "\"/home/joe/my app\"", "-e", "sh", "-lc", r#""make \"a b\"""#]);
    assert_eq!(wsl_args(&root, true, "gcc", &["a b".to_owned()]).1[4..], ["-e", "gcc", "\"a b\""]);
    let mut env = BTreeMap::from([("A".to_owned(), "1".to_owned()), ("B".to_owned(), "2".to_owned())]);
    wslenv(&mut env, Some("USER/u".to_owned()));
    assert_eq!(env["WSLENV"], "USER/u:A:B");
}

#[test]
fn builds_launch_lines() {
    let (program, args) = launch_args(false, "echo", &["a b".to_owned(), "c".to_owned()]);
    if cfg!(windows) {
        assert_eq!((program.as_str(), args.last().unwrap().as_str()), ("cmd.exe", "\"echo \"a b\" c\""));
    } else {
        assert_eq!((program.as_str(), args[1].as_str()), ("sh", "echo \"a b\" c"));
    }
    assert_eq!(launch_args(true, "node", &["x".to_owned()]).0, "node");
}

fn wait_for(rx: &Receiver<Outcome>, tasks: &mut Tasks, bottom: &mut BottomPanel, ctx: &egui::Context) -> Outcome {
    let started = Instant::now();
    loop {
        tasks.poll(bottom, ctx);
        if let Ok(outcome) = rx.try_recv() {
            return outcome;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "the task did not finish");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn runs_a_task_matches_problems_and_reports_the_exit() {
    let dir = temp("run");
    std::fs::create_dir_all(dir.join(".vscode")).unwrap();
    let script = if cfg!(windows) {
        r#"echo src/main.rs:3:4: error: boom&& exit 3"#
    } else {
        r#"echo 'src/main.rs:3:4: error: boom'; exit 3"#
    };
    let tasks_json = json!({"version": "2.0.0", "tasks": [
        {"label": "fail", "type": "shell", "command": script,
         "problemMatcher": {"owner": "t", "fileLocation": ["relative", "${workspaceFolder}"],
            "pattern": {"regexp": r"^(\S+):(\d+):(\d+): (\w+): (.*)$", "file": 1, "line": 2, "column": 3, "severity": 4, "message": 5}}},
        {"label": "ok", "type": "shell", "command": "echo fine"},
        {"label": "both", "dependsOn": ["ok", "fail"], "dependsOrder": "sequence"},
        {"label": "after", "dependsOn": ["ok"], "dependsOrder": "sequence", "type": "shell", "command": "echo after"},
    ]});
    std::fs::write(tasks_path(&dir), tasks_json.to_string()).unwrap();
    let (ctx, settings) = (egui::Context::default(), Settings::default());
    let (mut tasks, mut bottom) = (Tasks::default(), BottomPanel::new());

    let rx = tasks.run_label("fail", &Workspace::single(dir.clone()), None, &settings, &mut bottom, &ctx).unwrap();
    assert_eq!(tasks.running_count(), 1);
    let outcome = wait_for(&rx, &mut tasks, &mut bottom, &ctx);
    assert!(!outcome.ok);
    assert!(outcome.error.unwrap().contains("exit code 3"));
    assert_eq!(tasks.counts(), (1, 0));
    let files = tasks.files();
    assert_eq!(files[0].0, dir.join("src").join("main.rs"));
    assert_eq!((files[0].1[0].start, files[0].1[0].message.as_str()), ((2, 3), "boom"));

    let rx = tasks.run_label("both", &Workspace::single(dir.clone()), None, &settings, &mut bottom, &ctx).unwrap();
    let outcome = wait_for(&rx, &mut tasks, &mut bottom, &ctx);
    assert!(!outcome.ok);
    assert_eq!(tasks.counts(), (1, 0));

    let rx = tasks.run_label("after", &Workspace::single(dir.clone()), None, &settings, &mut bottom, &ctx).unwrap();
    assert!(wait_for(&rx, &mut tasks, &mut bottom, &ctx).ok);
    assert!(tasks.run_label("nope", &Workspace::single(dir.clone()), None, &settings, &mut bottom, &ctx).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}
