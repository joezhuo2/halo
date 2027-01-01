use super::*;

#[test]
fn server_commands_keep_quoted_and_spaced_paths_whole() {
    assert_eq!(split_command("  pylsp  -v --log  x "), ["pylsp", "-v", "--log", "x"]);
    assert_eq!(split_command(r#""C:\Program Files\a b\x.exe" --at="c d" """#), [r"C:\Program Files\a b\x.exe", "--at=c d", ""]);
    assert!(split_command("  ").is_empty());
    let dir = std::env::temp_dir().join(format!("halo lsp {}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("my server.exe");
    std::fs::write(&exe, "").unwrap();
    let exe = exe.to_str().unwrap();
    assert_eq!(split_command(&format!("{exe} --stdio")), [exe, "--stdio"]);
    assert_eq!(split_command(exe), [exe]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_server_is_reported_once_and_again_after_a_failed_install() {
    let line = r#"{"method":"$/missing"}"#;
    assert!(LINUX_PATH_ONLY.contains(&format!("Content-Length: {}\\r\\n\\r\\n{line}", line.len())));
    let mut lsp = Lsp { config: (true, BTreeMap::from([("zz".to_owned(), "halo-no-such-server --stdio".to_owned())])), ..Default::default() };
    let (ctx, path) = (egui::Context::default(), std::env::temp_dir().join("a.zz"));
    assert!(!lsp.open(&path, String::new, &ctx) && !lsp.open(&path, String::new, &ctx));
    assert_eq!(std::mem::take(&mut lsp.missing), [("halo-no-such-server".to_owned(), None)]);
    let epoch = lsp.epoch;
    lsp.installed("halo-no-such-server");
    assert!(lsp.epoch > epoch && !lsp.open(&path, String::new, &ctx) && lsp.missing.is_empty());

    let (_out, back) = lsp.fake(&path, Value::Null);
    lsp.servers[0].wsl = Some("Ubuntu".into());
    back.send(json!({"method": "$/missing"})).unwrap();
    back.send(json!({"method": "$/exit"})).unwrap();
    lsp.poll();
    assert_eq!(lsp.missing, [("fake".to_owned(), Some(PathBuf::from(r"\\wsl.localhost\Ubuntu")))]);
    assert!(lsp.servers.is_empty());
}

#[test]
fn the_rustup_stand_in_without_its_component_counts_as_missing() {
    assert!(lacks_component("error: Unknown binary 'rust-analyzer.exe' in official toolchain 'stable-x86_64-pc-windows-gnu'."));
    assert!(lacks_component("error: 'rust-analyzer' is not installed for the toolchain 'nightly-x86_64-unknown-linux-gnu'."));
    assert!(!lacks_component("error: could not load 'rust-analyzer.toml'"));
    let (mut lsp, path) = (Lsp::default(), std::env::temp_dir().join("a.rs"));
    let mut fail = |line: &str| {
        let (_out, back) = lsp.fake(&path, Value::Null);
        lsp.servers[0].name = "rust-analyzer".into();
        back.send(json!({"method": "$/stderr", "params": line})).unwrap();
        back.send(json!({"method": "$/exit"})).unwrap();
        lsp.poll();
        std::mem::take(&mut lsp.missing)
    };
    assert!(fail("thread 'main' panicked").is_empty());
    let found = fail("error: Unknown binary 'rust-analyzer' in official toolchain 'stable'.");
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].0.as_str(), found[0].1.as_deref().map(key)), ("rust-analyzer", path.parent().map(key)), "rustup must run where the toolchain is chosen");
}

#[test]
fn notebook_cells_count_for_their_notebook() {
    let notebook = std::env::temp_dir().join("a.ipynb");
    let cells = cells_path(&notebook);
    assert_eq!(notebook_of(&cells), Some(notebook.clone()));
    assert_eq!((notebook_of(&notebook), notebook_of(Path::new("a.py")), notebook_of(Path::new("a.ipynb.py"))), (None, None, None));
    assert_eq!((cells.parent(), language_id(&cells).as_str()), (notebook.parent(), "python"));
    assert_eq!(path_of(&uri(&cells)).map(|p| key(&p)), Some(key(&cells)));
    let mut lsp = Lsp::default();
    let bad = |severity| diagnostic(&json!({"range": range_json((0, 0), (0, 1)), "severity": severity, "message": format!("bad {severity}")}));
    lsp.publish(cells.clone(), "s", vec![bad(1), bad(2)]);
    assert_eq!(lsp.severities(), BTreeMap::from([(key(&notebook), 1)]));
    lsp.retain(&cells, |d| d.severity == 2);
    assert_eq!(lsp.counts(), (0, 1));
}

#[test]
fn servers_need_a_trusted_folder_or_a_file_outside_any_project() {
    let (safe, other) = (PathBuf::from("/w/safe"), PathBuf::from("/w/other"));
    let trusted = |folder: &Path| folder == safe;
    let mut lsp = Lsp::default();
    let loose = std::env::temp_dir().join(format!("halo-lsp-loose-{}", std::process::id()));
    std::fs::create_dir_all(loose.join("src")).unwrap();
    std::fs::write(loose.join("Cargo.toml"), "").unwrap();
    assert!(!lsp.allowed(&loose.join("src").join("a.rs"), trusted));
    assert!(!lsp.allowed(&loose.join("src").join("b.rs"), |_| true), "kept until the trust list changes");
    lsp.restart();
    assert!(lsp.allowed(&loose.join("src").join("a.rs"), |folder| folder == loose));
    let _ = std::fs::remove_dir_all(&loose);
    assert!(lsp.allowed(Path::new("/x/a.rs"), trusted));
    lsp.root = Some(other.clone());
    assert!(!lsp.allowed(Path::new("/x/a.rs"), trusted));
    lsp.folders = vec![(safe.clone(), "safe".into()), (other, "other".into())];
    assert!(lsp.allowed(Path::new("/w/safe/a.rs"), trusted) && !lsp.allowed(Path::new("/w/other/a.rs"), trusted));
}

#[test]
fn reversed_edits_are_dropped() {
    let edit = |from: Pos, to: Pos| json!({"range": range_json(from, to), "newText": "x"});
    let kept = edits(&json!([edit((2, 0), (1, 4)), edit((1, 0), (1, 4)), edit((3, 5), (3, 2)), edit((4, 0), (4, 0))]));
    assert_eq!(kept.iter().map(|e| e.start).collect::<Vec<_>>(), [(1, 0), (4, 0)]);
}

#[test]
fn maps_wsl_uris_both_ways() {
    let file = PathBuf::from(r"\\wsl.localhost\Ubuntu\home\joe\a b.cpp");
    let mut out = json!({"textDocument": {"uri": uri(&file)}, "rootPath": r"\\wsl.localhost\Ubuntu\home\joe", "other": "file:///C:/x"});
    map_strings(&mut out, &|t| to_wsl("Ubuntu", t));
    assert_eq!(out, json!({"textDocument": {"uri": "file:///home/joe/a%20b.cpp"}, "rootPath": "/home/joe", "other": "file:///C:/x"}));
    let mut back = json!({"changes": {"file:///home/joe/a%20b.cpp": [{"uri": "file:///usr/include/vector"}]}});
    map_strings(&mut back, &|t| from_wsl("Ubuntu", t));
    let key = uri(&file);
    assert_eq!(path_of(back["changes"][&key][0]["uri"].as_str().unwrap()), Some(PathBuf::from(r"\\wsl.localhost\Ubuntu\usr\include\vector")));
    assert!(back["changes"].get(&key).is_some());
}

#[test]
fn worst_severity_for_files_and_folders() {
    let root = PathBuf::from(if cfg!(windows) { r"\\wsl.localhost\Ubuntu-24.04\home\joe\proj" } else { "/home/joe/proj" });
    let (main, util) = (root.join("src").join("main.cpp"), root.join("src-old").join("util.h"));
    let mut map = BTreeMap::from([(key(&main), 1), (key(&util), 2)]);
    if cfg!(windows) {
        let published = path_of(&from_wsl("Ubuntu-24.04", "file:///home/joe/proj/src/main.cpp").unwrap()).unwrap();
        assert_eq!(worst(&map, &published), Some(1));
        assert_eq!(worst(&map, Path::new(r"\\WSL.localhost\ubuntu-24.04/home/joe/proj/src/main.cpp")), Some(1));
    }
    assert_eq!(worst(&map, &main), Some(1));
    assert_eq!(worst(&map, &root.join("src")), Some(1));
    assert_eq!(worst(&map, &root.join("src-old")), Some(2));
    assert_eq!(worst(&map, &root), Some(1));
    assert_eq!(worst(&map, &root.join("sr")), None);
    assert_eq!(worst(&map, &root.join("src").join("other.cpp")), None);
    map.remove(&key(&main));
    assert_eq!((worst(&map, &root.join("src")), worst(&map, &root)), (None, Some(2)));
}

#[test]
fn diagnostics_that_were_replaced_before_a_frame_are_dropped() {
    let publish = |file: &str, count: usize| frame(&json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": file, "diagnostics": vec![json!({"message": "m"}); count]}}));
    let sent: String = (1..300).map(|count| publish("file:///a.rs", count)).chain([publish("file:///b.rs", 1), publish("file:///a.rs", 0)]).collect();
    let newest = Newest::default();
    let (_tx, rx, _) = connect(std::io::sink(), std::io::Cursor::new(sent), &egui::Context::default(), None, newest.clone(), channel().1);
    let seen: Vec<Value> = rx.iter().take_while(|m| m["method"] != "$/exit").collect();
    assert_eq!(seen, [json!({"method": NEWEST, "params": "file:///a.rs"}), json!({"method": NEWEST, "params": "file:///b.rs"})]);
    let newest = newest.lock().unwrap();
    assert_eq!(newest["file:///a.rs"]["params"]["diagnostics"], json!([]));
    assert_eq!(newest["file:///b.rs"]["params"]["diagnostics"].as_array().unwrap().len(), 1);
}

#[test]
fn sends_workspace_folders_and_their_changes() {
    let (api, web) = (PathBuf::from("/w/api"), PathBuf::from("/w/web"));
    let two = [(api.clone(), "api".to_owned()), (web.clone(), "web".to_owned())];
    let init = initialize(1, &web, &two);
    assert_eq!(init["params"]["rootUri"], json!(uri(&web)));
    assert_eq!(init["params"]["workspaceFolders"], json!([{"uri": uri(&api), "name": "api"}, {"uri": uri(&web), "name": "web"}]));
    assert_eq!(initialize(1, &api, &[])["params"]["workspaceFolders"], json!([{"uri": uri(&api), "name": "api"}]));
    let change = folders_changed(&two[..1], &two[1..]).unwrap();
    assert_eq!(change, json!({"event": {"added": [{"uri": uri(&web), "name": "web"}], "removed": [{"uri": uri(&api), "name": "api"}]}}));
    assert!(folders_changed(&two, &two).is_none());
    let mut lsp = Lsp::default();
    lsp.set_folders(two.to_vec());
    assert_eq!(workspace_folders(&lsp.folders).as_array().unwrap().len(), 2);
}

#[test]
fn maps_paths_positions_and_frames() {
    let path = if cfg!(windows) { PathBuf::from(r"C:\Users\a b\é.rs") } else { PathBuf::from("/home/a b/é.rs") };
    let target = uri(&path);
    assert!(target.starts_with("file:///") && target.contains("a%20b") && target.ends_with("%C3%A9.rs"));
    assert_eq!(path_of(&target), Some(path.clone()));
    if cfg!(windows) {
        assert_eq!(path_of("file:///c%3A/Users/a%20b/%C3%A9.rs"), Some(path.clone()));
        assert_eq!(key(Path::new("C:/Users/X.rs")), r"c:\users\x.rs");
    }
    assert_eq!(utf16_to_char("a😀b".chars(), 3), 2);
    assert_eq!(char_to_utf16("a😀b".chars(), 2), 3);
    assert_eq!(utf16_to_byte("a😀b", 3), 5);
    assert_eq!((shift(3, 5, 2), shift(6, 5, 2), shift(6, 5, -1), shift(8, 5, -1)), (Some(3), Some(8), None, Some(7)));

    let message = json!({"jsonrpc": "2.0", "id": 7, "result": {"ok": "é"}});
    let wire = format!("{}{}", frame(&message), frame(&json!({"method": "x"})));
    let mut reader = BufReader::new(wire.as_bytes());
    assert_eq!(read_message(&mut reader), Some(message));
    assert_eq!(read_message(&mut reader).unwrap()["method"], "x");
    assert_eq!(read_message(&mut reader), None);
}

#[test]
fn parses_server_results() {
    let target = uri(&std::env::temp_dir().join("a.rs"));
    let span = json!({"start": {"line": 2, "character": 4}, "end": {"line": 2, "character": 7}});
    let found = locations(&json!([{"uri": target, "range": span}, {"targetUri": target, "targetSelectionRange": span, "targetRange": span}]));
    assert_eq!((found.len(), found[1].start, found[1].end), (2, (2, 4), (2, 7)));
    assert_eq!(locations(&json!({"uri": target, "range": span})).len(), 1);
    assert!(locations(&Value::Null).is_empty());

    let edit = workspace_edit(&json!({"changes": {target.clone(): [{"range": span, "newText": "x\r\ny"}]}}));
    assert_eq!(edit[0].1, vec![Edit { start: (2, 4), end: (2, 7), text: "x\ny".into() }]);
    let edit = workspace_edit(&json!({"documentChanges": [{"textDocument": {"uri": target}, "edits": [{"range": span, "newText": "z"}]}]}));
    assert_eq!(edit[0].1[0].text, "z");

    let tag = json!({"start": {"line": 3, "character": 2}, "end": {"line": 3, "character": 5}});
    assert_eq!(linked_ranges(&json!({"ranges": [span, tag], "wordPattern": "[a-z]+"})), Some((vec![((2, 4), (2, 7)), ((3, 2), (3, 5))], Some("[a-z]+".into()))));
    assert_eq!(linked_ranges(&json!({"ranges": [span]})), None);
    assert_eq!(linked_ranges(&Value::Null), None);

    let (items, incomplete) = completions(&json!({"isIncomplete": true, "items": [
        {"label": "push", "kind": 2, "detail": "fn(T)", "insertText": "push(\r\n$1)", "insertTextFormat": 2},
        {"label": "len", "textEdit": {"range": span, "newText": "len()"}, "additionalTextEdits": [{"range": span, "newText": "use x;"}]},
    ]}));
    assert!(incomplete);
    assert_eq!((items[0].text.as_str(), items[0].detail.as_str(), items[0].range), ("push(\n$1)", "fn(T)", None));
    assert!(items[0].snippet && !items[1].snippet);
    assert_eq!((items[1].text.as_str(), items[1].range, items[1].extra.len()), ("len()", Some(((2, 4), (2, 7))), 1));

    let text = hover(&json!({"contents": {"kind": "markdown", "value": "```rust\nfn a()\n```\n# Title\nSome **bold** `code`"}}));
    assert_eq!(text, "```rust\nfn a()\n```\n# Title\nSome **bold** `code`");
    assert_eq!(hover(&json!({"contents": ["plain", {"language": "c", "value": "int x"}]})), "plain\n\n```c\nint x\n```");

    let help = json!({"activeParameter": 1, "signatures": [{"label": "f(a: i32, b: u8)", "parameters": [{"label": "a: i32"}, {"label": [10, 15]}]}]});
    assert_eq!(signature(&help).unwrap().param, Some((10, 15)));
    assert_eq!(signature(&json!({"signatures": []})), None);

    let tree = json!([{"name": "Foo", "kind": 23, "range": {"start": {"line": 1, "character": 0}, "end": {"line": 9, "character": 1}},
        "selectionRange": {"start": {"line": 1, "character": 7}, "end": {"line": 1, "character": 10}},
        "children": [{"name": "bar", "kind": 6, "range": span, "selectionRange": span}]}]);
    let found = symbols(&tree);
    assert_eq!((found[0].line, found[0].col, found[0].end_line, found[0].depth), (1, 7, 9, 0));
    assert_eq!((found[1].name.as_str(), found[1].depth, found[1].container.as_str()), ("bar", 1, "Foo"));
    let flat = symbols(&json!([{"name": "x", "kind": 12, "containerName": "m", "location": {"uri": target, "range": span}}]));
    assert_eq!((flat[0].line, flat[0].container.as_str(), flat[0].path.is_some()), (2, "m", true));

    assert_eq!(tokens(&json!({"data": [1, 2, 3, 0, 0, 0, 4, 2, 5, 0, 2, 1, 1, 6, 0]})), vec![(1, 2, 3, 0), (1, 6, 2, 5), (3, 1, 1, 6)]);
    let found = hints(&json!([{"position": {"line": 4, "character": 9}, "label": [{"value": ": "}, {"value": "u8"}], "paddingLeft": true},
        {"position": {"line": 1, "character": 2}, "label": "x:", "paddingRight": true}]));
    assert_eq!(found, vec![Hint { line: 1, col: 2, pos: 0, label: "x: ".into() }, Hint { line: 4, col: 9, pos: 0, label: " : u8".into() }]);
    let rgba = |r, g, b, a| json!({"red": r, "green": g, "blue": b, "alpha": a});
    let found = colors(&json!([{"range": span, "color": rgba(0.0, 0.5, 1.0, 1.0)}, {"range": {"start": {"line": 0, "character": 1}, "end": {"line": 0, "character": 5}}, "color": rgba(1.0, 0.0, 0.0, 0.25)}]));
    assert_eq!(found, vec![ColorInfo { start: (0, 1), end: (0, 5), rgba: [1.0, 0.0, 0.0, 0.25] }, ColorInfo { start: (2, 4), end: (2, 7), rgba: [0.0, 0.5, 1.0, 1.0] }]);
    assert!(colors(&Value::Null).is_empty());
    let shown = presentations(&json!([{"label": "rgb(255, 0, 0)"}, {"label": "#ff0000", "textEdit": {"range": span, "newText": "#f00"}}]));
    assert_eq!(shown, vec!["rgb(255, 0, 0)".to_owned(), "#f00".into()]);
    let item = diagnostic(&json!({"range": span, "severity": 2, "code": "E1", "source": "rustc", "message": "unused"}));
    assert_eq!((item.severity, item.source.as_str(), item.start), (2, "rustc(E1)", (2, 4)));
    assert_eq!(hierarchy(&json!([{"from": {"name": "caller", "uri": target, "selectionRange": span}, "fromRanges": []}]))[0].label, "caller");
    assert_eq!(highlights(&json!([{"range": span, "kind": 3}, {"range": span}])), vec![((2, 4), (2, 7)); 2]);
    assert!(highlights(&Value::Null).is_empty());
}

#[test]
fn parses_code_lenses_runnables_and_quick_fixes() {
    let at = |line| json!({"start": {"line": line, "character": 0}, "end": {"line": line, "character": 3}});
    let run = json!({"label": "test t", "kind": "cargo", "args": {"workspaceRoot": "/w", "cwd": "/w/crate", "cargoArgs": ["test", "--package", "a b"], "executableArgs": ["tests::t", "--exact", "--show-output"]}});
    let found = code_lenses(&json!([
        {"range": at(7), "data": {"impls": 1}},
        {"range": at(2), "command": {"title": "Run Test", "command": "rust-analyzer.runSingle", "arguments": [run]}},
    ]));
    assert_eq!(found.iter().map(|l| (l.line, l.title.as_str(), l.command.as_str())).collect::<Vec<_>>(), vec![(2, "Run Test", "rust-analyzer.runSingle"), (7, "", "")]);
    assert_eq!((found[1].args.clone(), found[1].raw["data"]["impls"].as_u64()), (Value::Null, Some(1)));
    assert!(code_lenses(&Value::Null).is_empty());
    let resolved = code_lens(&json!({"range": at(7), "command": {"title": "2 implementations", "command": "rust-analyzer.showReferences", "arguments": ["u", {"line": 7, "character": 0}, []]}}));
    assert_eq!((resolved.title.as_str(), pos(&resolved.args[1])), ("2 implementations", (7, 0)));

    let (line, cwd, test) = runnable(&found[0].args[0]).unwrap();
    assert_eq!(line, "cargo test --package \"a b\" -- tests::t --exact --show-output");
    assert_eq!((cwd, test.as_deref()), (Some(PathBuf::from("/w/crate")), Some("tests::t")));
    let bin = json!({"kind": "cargo", "args": {"workspaceRoot": "/w", "cargoArgs": ["run", "--bin", "a"], "executableArgs": [], "overrideCargo": "cross"}});
    assert_eq!(runnable(&bin), Some(("cross run --bin a".into(), Some(PathBuf::from("/w")), None)));
    let module = json!({"kind": "cargo", "args": {"cargoArgs": ["test"], "executableArgs": ["tests", "--show-output"]}});
    assert_eq!(runnable(&module).unwrap().2, None);
    assert_eq!(runnable(&json!({"kind": "shell", "args": {"program": "x"}})), None);

    let action = |kind: &str, preferred: bool| ("a".to_owned(), json!({"title": "a", "kind": kind, "isPreferred": preferred}));
    assert!(quick_fix(&[action("refactor", false), action("quickfix", false)]));
    assert!(quick_fix(&[action("quickfix.rust", false)]) && quick_fix(&[action("refactor.extract", true)]));
    assert!(!quick_fix(&[action("refactor.inline", false), action("source", false), ("c".into(), json!({"title": "c", "command": "x"}))]));
}

#[test]
fn parses_folding_and_selection_ranges() {
    let folds = json!([{"startLine": 0, "endLine": 4, "kind": "imports"}, {"startLine": 2, "startCharacter": 3, "endLine": 3}, {"startLine": 5, "endLine": 9, "kind": "comment"},
        {"startLine": 7, "endLine": 8, "kind": "region"}, {"endLine": 1}]);
    let found = folding_ranges(&folds).unwrap();
    assert_eq!(found, vec![(0, 4, FoldKind::Imports), (2, 3, FoldKind::Other), (5, 9, FoldKind::Comment), (7, 8, FoldKind::Region)]);
    assert_eq!(folding_ranges(&Value::Null), None);
    let at = |line, from, to| json!({"start": {"line": line, "character": from}, "end": {"line": line, "character": to}});
    let reply = json!([{"range": at(1, 4, 7), "parent": {"range": at(1, 0, 12), "parent": {"range": {"start": {"line": 0, "character": 0}, "end": {"line": 3, "character": 1}}}}},
        {"range": at(5, 2, 2)}]);
    let chains = selection_ranges(&reply);
    assert_eq!(chains, vec![vec![((1, 4), (1, 7)), ((1, 0), (1, 12)), ((0, 0), (3, 1))], vec![((5, 2), (5, 2))]]);
    assert!(selection_ranges(&Value::Null).is_empty());
}

#[test]
#[ignore = "needs clangd inside the Ubuntu-24.04 WSL distro"]
fn talks_to_clangd_in_wsl() {
    let root = PathBuf::from(r"\\wsl.localhost\Ubuntu-24.04\tmp\halo-lsp");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("a.cpp");
    let text = "int main() { int x = undefined_name; }\n".to_owned();
    std::fs::write(&path, &text).unwrap();
    let mut lsp = Lsp::default();
    lsp.configure(&Settings::default(), Some(&root));
    assert!(lsp.open(&path, || text.clone(), &egui::Context::default()));
    let started = std::time::Instant::now();
    while lsp.diagnostics(&path).is_empty() {
        assert!(started.elapsed().as_secs() < 30, "no diagnostics: {:?}", lsp.log);
        lsp.poll();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(lsp.diagnostics(&path).iter().any(|d| d.message.contains("undefined_name")));
    let text = "#include <vector>\nvoid f(std::vector<int> v) { v.si }\n".to_owned();
    lsp.change(&path, text);
    while lsp.diagnostics(&path).iter().any(|d| d.message.contains("undefined_name")) {
        assert!(started.elapsed().as_secs() < 60, "no reparse: {:?}", lsp.log);
        lsp.poll();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let id = lsp.request(&path, "textDocument/completion", at(&path, (1, 33))).unwrap();
    let reply = loop {
        assert!(started.elapsed().as_secs() < 60, "no completion: {:?}", lsp.log);
        lsp.poll();
        if let Some(reply) = lsp.take(id) {
            break reply.unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let size = reply["items"].as_array().unwrap().iter().find(|i| i["filterText"] == "size").unwrap_or_else(|| panic!("{reply}")).clone();
    assert!(size["textEdit"]["newText"].as_str().unwrap().starts_with("size("), "{size}");
}

#[test]
#[ignore = "needs clangd inside the Ubuntu-24.04 WSL distro"]
fn clangd_in_wsl_reparses_a_cuda_file_quickly() {
    let root = PathBuf::from(r"\\wsl.localhost\Ubuntu-24.04\tmp\halo-lsp-cuda");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("k.cu");
    let text = "__global__ void k(int *p) { p[0] = undefined_name; }\n".to_owned();
    std::fs::write(&path, &text).unwrap();
    let mut lsp = Lsp::default();
    let settings = Settings { servers: [("cu".to_owned(), "clangd".to_owned())].into(), ..Settings::default() };
    lsp.configure(&settings, Some(&root));
    assert!(lsp.open(&path, || text.clone(), &egui::Context::default()));
    let wait = |lsp: &mut Lsp, bad: bool| {
        let started = std::time::Instant::now();
        while lsp.diagnostics(&path).iter().any(|d| d.message.contains("undefined_name")) != bad {
            assert!(started.elapsed().as_secs() < 30, "no diagnostics: {:?}", lsp.log);
            lsp.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        started.elapsed()
    };
    wait(&mut lsp, true);
    lsp.change(&path, "__global__ void k(int *p) { p[0] = 1; }\n".into());
    let took = wait(&mut lsp, false);
    assert!(took.as_millis() < 1000, "a reparse took {took:?}");
}

#[test]
fn a_saved_header_reaches_every_clangd() {
    let mut lsp = Lsp::default();
    let (header, kernel, script) = (Path::new("/w/a.h"), Path::new("/w/a.cu"), Path::new("/w/a.py"));
    let sent: Vec<_> = [header, kernel, script].into_iter().map(|path| lsp.fake(path, json!({}))).collect();
    for (server, command) in lsp.servers.iter_mut().zip(["clangd", "clangd-23", "pyright"]) {
        server.command = command.into();
    }
    lsp.save(header);
    let saves: Vec<usize> = sent.iter().map(|(out, _)| out.try_iter().filter(|m| m.contains("didSave")).count()).collect();
    assert_eq!(saves, [1, 1, 0]);
}

#[test]
fn pulls_diagnostics_after_each_change_and_keeps_pushed_ones_apart() {
    let ctx = egui::Context::default();
    let mut settings = Settings::default();
    settings.servers.insert("fakelang".into(), "fake-ls".into());
    let mut lsp = Lsp::default();
    lsp.configure(&settings, None);
    let _fake = lsp.fake_server("fake-ls", true, &ctx);
    let path = std::env::temp_dir().join("halo-pull.fakelang");
    assert!(lsp.open(&path, || "fine".into(), &ctx));
    assert!(initialize(1, &path, &[])["params"]["capabilities"]["textDocument"]["diagnostic"].is_null());
    let settle = |lsp: &mut Lsp, count: usize| {
        let started = std::time::Instant::now();
        while lsp.diagnostics(&path).len() != count || !lsp.pulls.is_empty() {
            assert!(started.elapsed().as_secs() < 5, "{:?}", lsp.diagnostics(&path));
            lsp.poll();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    };
    settle(&mut lsp, 0);
    let started = std::time::Instant::now();
    lsp.change(&path, "bad".into());
    settle(&mut lsp, 1);
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
    lsp.handle(0, json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri(&path), "diagnostics": [{"range": range_json((0, 0), (0, 3)), "severity": 1, "message": "bad"}]}}));
    assert_eq!(lsp.diagnostics(&path).len(), 1);
    let pushed = |line| json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri(&path), "diagnostics": [{"range": range_json((line, 0), (line, 1)), "message": "check"}]}});
    lsp.handle(0, pushed(2));
    assert_eq!(lsp.diagnostics(&path).iter().map(|d| d.start.0).collect::<Vec<_>>(), [0, 2]);
    lsp.shift_diagnostics(&path, 1, 1);
    lsp.change(&path, "fine".into());
    settle(&mut lsp, 1);
    assert_eq!(lsp.diagnostics(&path)[0].start.0, 3);
    lsp.handle(0, json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri(&path), "diagnostics": []}}));
    assert!(lsp.diagnostics(&path).is_empty() && lsp.problems.is_empty());
    lsp.handle(0, json!({"jsonrpc": "2.0", "id": 99, "method": "workspace/diagnostic/refresh"}));
    assert_eq!(lsp.pulls.len(), 1);
    settle(&mut lsp, 0);
    lsp.pulls.insert(500, path.clone());
    lsp.handle(0, json!({"jsonrpc": "2.0", "id": 500, "error": {"code": -32802, "message": "cancelled", "data": {"retriggerRequest": true}}}));
    assert!(lsp.pulls.len() == 1 && !lsp.pulls.contains_key(&500));
    settle(&mut lsp, 0);
}

#[test]
#[ignore = "needs rust-analyzer on PATH"]
fn talks_to_rust_analyzer() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let path = root.join("src").join("lsp.rs");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lsp = Lsp::default();
    lsp.configure(&Settings::default(), Some(root));
    assert!(lsp.open(&path, || text.clone(), &egui::Context::default()));
    let id = lsp.request(&path, "textDocument/documentSymbol", json!({"textDocument": {"uri": uri(&path)}})).unwrap();
    let started = std::time::Instant::now();
    let reply = loop {
        lsp.poll();
        if let Some(reply) = lsp.take(id) {
            break reply;
        }
        assert!(started.elapsed().as_secs() < 120, "{:?}", lsp.log);
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let found = symbols(&reply.unwrap());
    assert!(found.iter().any(|s| s.name == "Lsp" && s.kind == 23), "{found:?}");
    assert!(lsp.status().is_some() && !lsp.triggers(&path, "completionProvider").is_empty());
}
