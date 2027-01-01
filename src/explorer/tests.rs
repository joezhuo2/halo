use super::*;

fn entry(parent: &Path, name: &str, is_dir: bool) -> Entry {
    Entry { path: parent.join(name), name: name.into(), is_dir, away: false }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("halo-explorer-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn every_registered_language_has_its_own_builtin_icon() {
    let (dark, light) = (Theme::dark(), Theme::light());
    let generic = file_icon("notes.unknown", &dark);
    assert_eq!(generic, (icons::FILE, dark.text_dim));
    let mut seen: HashMap<(&str, Color32), &str> = HashMap::new();
    for (language, extensions) in crate::editor::languages() {
        let Some(ext) = extensions.split(", ").next().filter(|e| !e.is_empty()) else { continue };
        let icon = file_icon(&format!("x.{ext}"), &dark);
        assert_ne!(icon.0, generic.0, "{language} ({ext}) has the generic icon");
        assert_eq!(icon.0, file_icon(&format!("X.{}", ext.to_uppercase()), &light).0);
        if let Some(other) = seen.insert(icon, language) {
            assert!([other, language.as_str()] == ["HTML (Rails)", "JavaScript (Rails)"], "{other} and {language} share an icon");
        }
    }
    assert!(seen.len() > 60);
    for (name, icon) in [("Dockerfile", icons::CUBE), ("Makefile", icons::WRENCH), (".gitignore", icons::GIT_BRANCH), ("Cargo.toml", icons::PACKAGE), ("Cargo.lock", icons::LOCK_SIMPLE),
        ("package.json", icons::PACKAGE), ("yarn.lock", icons::LOCK_SIMPLE), ("LICENSE", icons::CERTIFICATE), ("README.md", icons::INFO), ("logo.PNG", icons::FILE_IMAGE),
        ("a.tar.gz", icons::FILE_ZIP), ("doc.pdf", icons::FILE_PDF), ("f.woff2", icons::TEXT_AA), ("s.mp3", icons::FILE_AUDIO), ("v.mp4", icons::FILE_VIDEO), (".env.local", icons::KEY)] {
        assert_eq!(file_icon(name, &dark).0, icon, "{name}");
    }
    let long = format!("{}.rs", "a".repeat(80));
    assert_eq!(file_icon(&long, &dark).0, icons::FILE_RS);
    assert_ne!(file_icon("main.rs", &dark).1, file_icon("main.rs", &light).1);
}

fn names(explorer: &Explorer) -> Vec<&str> {
    explorer.rows.iter().map(|r| r.name.as_str()).collect()
}

#[test]
fn closing_rows_are_visual_only_and_reverse_in_place() {
    let mut explorer = Explorer::new();
    let root = PathBuf::from("root");
    let dir = root.join("src");
    explorer.root = Some(root.clone());
    explorer.children.insert(root.clone(), vec![entry(&root, "src", true), entry(&root, "README", false)]);
    explorer.children.insert(dir.clone(), vec![entry(&dir, "main.rs", false)]);
    explorer.expand(&dir);
    explorer.build();

    explorer.toggle_folders(Some(dir.clone()), 0.0);
    assert_eq!(explorer.rows.len(), 2);
    let closing = explorer.animation.as_ref().unwrap();
    assert_eq!(closing.outgoing[1].path, dir.join("main.rs"));
    assert_eq!(closing.spans, [(0..1, false), (1..2, true), (2..3, false)]);
    assert_eq!(closing.progress(FOLDER_TIME), 0.0);

    let halfway = FOLDER_TIME / 2.0;
    explorer.toggle_folders(Some(dir.clone()), halfway);
    assert_eq!(explorer.rows.len(), 3);
    assert_eq!(explorer.animation.as_ref().unwrap().progress(halfway), 0.5);
    explorer.sel.set(dir.join("main.rs"));
    explorer.toggle_folders(None, 2.0 * FOLDER_TIME);
    assert_eq!(explorer.sel.cursor, Some(dir.clone()));
    assert_eq!(explorer.sel.paths, [dir]);
    assert_eq!(explorer.rows.len(), 2);
    assert!(explorer.expanded.is_empty());
}

#[test]
fn refresh_rereads_only_folders_that_changed() {
    let dir = temp("stamps");
    std::fs::write(dir.join("a.txt"), "").unwrap();
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    explorer.build();
    assert_eq!(names(&explorer), ["a.txt"]);
    assert!(explorer.stamps.is_empty());
    let stamp = std::fs::metadata(&dir).unwrap().modified().unwrap();
    explorer.stamps.insert(dir.clone(), stamp);
    explorer.children.insert(dir.clone(), vec![]);
    explorer.refresh();
    assert!(explorer.children[&dir].is_empty());
    std::thread::sleep(std::time::Duration::from_millis(100));
    std::fs::write(dir.join("b.txt"), "").unwrap();
    explorer.refresh();
    assert_eq!(explorer.children[&dir].len(), 2);
    explorer.stamps.insert(dir.clone(), std::fs::metadata(&dir).unwrap().modified().unwrap());
    explorer.children.insert(dir.clone(), vec![]);
    let (ctx, mut cmds) = (egui::Context::default(), vec![]);
    ctx.run_ui(egui::RawInput::default(), |ui| explorer.apply(Action::Refresh, ui, &mut cmds)).textures_delta.clear();
    explorer.refresh();
    assert_eq!((explorer.children[&dir].len(), cmds), (2, vec![Command::RefreshExplorer]));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_folder_that_is_deleted_and_written_again_stays_expanded() {
    let dir = temp("rewritten");
    let write = || {
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::write(dir.join("src/deep/x.rs"), "").unwrap();
        std::fs::write(dir.join("src/main.rs"), "").unwrap();
    };
    write();
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    explorer.reveal_active(&dir.join("src/deep/x.rs"));
    explorer.build();
    assert_eq!(names(&explorer), ["src", "deep", "x.rs", "main.rs"]);
    std::fs::remove_dir_all(dir.join("src")).unwrap();
    explorer.refresh();
    explorer.build();
    assert!(names(&explorer).is_empty());
    write();
    explorer.refresh();
    explorer.build();
    assert_eq!(names(&explorer), ["src", "deep", "x.rs", "main.rs"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sorts_loads_lazily_and_keeps_expansion_on_refresh() {
    let dir = temp("tree");
    std::fs::create_dir_all(dir.join("src/deep")).unwrap();
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    for file in ["b.txt", "A.txt", "src/main.rs", "src/deep/x.rs"] {
        std::fs::write(dir.join(file), "").unwrap();
    }
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    explorer.exclude = vec!["**/.git".into()];
    explorer.build();
    assert_eq!(names(&explorer), ["src", "A.txt", "b.txt"]);
    assert_eq!(explorer.children.len(), 1);

    explorer.reveal_active(&dir.join("src/deep/x.rs"));
    std::fs::write(dir.join("src/new.rs"), "").unwrap();
    explorer.refresh();
    explorer.build();
    assert_eq!(names(&explorer), ["src", "deep", "x.rs", "main.rs", "new.rs", "A.txt", "b.txt"]);

    let mut cmds = vec![];
    explorer.collapsed = true;
    explorer.start_edit(EditKind::NewFile, dir.clone());
    assert!(!explorer.collapsed && explorer.scroll_to.is_some());
    explorer.edit.as_mut().unwrap().text = "A.txt".into();
    explorer.commit_edit(&mut cmds);
    assert!(explorer.error.is_some() && cmds.is_empty());
    explorer.edit.as_mut().unwrap().text = "made.txt".into();
    explorer.commit_edit(&mut cmds);
    assert!(dir.join("made.txt").is_file());
    assert_eq!(cmds[0], Command::OpenPath(dir.join("made.txt")));
    assert!(explorer.error.is_none());

    assert!(validate("a/b").is_err() && validate("").is_err() && validate("ok.rs").is_ok());
    for name in ["a:b", "why?", "notes."] {
        assert_eq!(validate(name).is_ok(), !cfg!(windows), "{name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn excluded_names_are_hidden() {
    let dir = temp("exclude");
    std::fs::create_dir_all(dir.join("keep")).unwrap();
    std::fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
    std::fs::write(dir.join("a.log"), "").unwrap();
    std::fs::write(dir.join("keep/b.log"), "").unwrap();
    std::fs::write(dir.join("keep/c.rs"), "").unwrap();
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    explorer.exclude = vec!["**/node_modules".into(), "**/*.log".into()];
    explorer.expand(&dir.join("keep"));
    explorer.build();
    assert_eq!(names(&explorer), ["keep", "c.rs"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn single_folder_chains_become_one_row() {
    let dir = temp("compact");
    std::fs::create_dir_all(dir.join("a/b/c")).unwrap();
    std::fs::create_dir_all(dir.join("x/y")).unwrap();
    std::fs::write(dir.join("a/b/c/f.txt"), "").unwrap();
    std::fs::write(dir.join("x/y/g.txt"), "").unwrap();
    std::fs::write(dir.join("x/h.txt"), "").unwrap();
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    explorer.compact = true;
    explorer.build();
    assert_eq!(names(&explorer), ["a/b/c", "x"]);
    let chain = &explorer.rows[0];
    assert_eq!(chain.path, dir.join("a/b/c"));
    assert_eq!(chain.chain, [dir.join("a"), dir.join("a/b"), dir.join("a/b/c")]);
    assert!(explorer.rows[1].chain.is_empty());
    assert!(!explorer.children.contains_key(&dir.join("x")) && !explorer.children.contains_key(&dir.join("a/b")));
    assert_eq!(explorer.row_of(&dir.join("a/b")), Some(0));

    explorer.expand(&dir.join("a/b/c"));
    explorer.build();
    assert_eq!(names(&explorer), ["a/b/c", "f.txt", "x"]);
    assert_eq!(explorer.rows[1].depth, 1);

    explorer.start_edit(EditKind::NewFile, dir.join("a/b"));
    explorer.build();
    assert_eq!(names(&explorer), ["a/b", "", "c", "f.txt", "x"]);
    assert!(explorer.rows[1].editing);
    explorer.edit = None;
    explorer.start_edit(EditKind::Rename, dir.join("a/b"));
    explorer.build();
    assert_eq!(names(&explorer)[..3], ["a", "b/c", "f.txt"]);
    assert!(explorer.rows[1].editing);

    explorer.compact = false;
    explorer.edit = None;
    explorer.build();
    assert_eq!(explorer.rows[0].name, "a");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn filtering_hides_rows_or_highlights_them() {
    let dir = temp("filter");
    std::fs::create_dir_all(dir.join("src/ui")).unwrap();
    std::fs::create_dir_all(dir.join("docs")).unwrap();
    for file in ["src/ui/mod.rs", "src/lib.rs", "docs/guide.md", "README.md"] {
        std::fs::write(dir.join(file), "").unwrap();
    }
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    explorer.expand(&dir.join("src"));
    explorer.expand(&dir.join("src/ui"));
    explorer.expand(&dir.join("docs"));
    explorer.build();
    assert_eq!(explorer.rows.len(), 7);

    explorer.filter.open = true;
    explorer.filter.text = "lib".into();
    explorer.dirty = true;
    explorer.build();
    assert_eq!(names(&explorer), ["src", "lib.rs"]);
    assert_eq!(explorer.filter.matches, 1);
    assert_eq!(explorer.rows[1].hits, [0, 1, 2]);

    explorer.filter.hide = false;
    explorer.build();
    assert_eq!(explorer.rows.len(), 7);
    assert_eq!(explorer.rows.iter().filter(|r| !r.hits.is_empty()).count(), 1);

    explorer.filter.hide = true;
    explorer.filter.text = ".md".into();
    explorer.build();
    assert_eq!(names(&explorer), ["docs", "guide.md", "README.md"]);
    explorer.sel.set(dir.join("docs/guide.md"));
    explorer.go_match(true);
    assert_eq!(explorer.sel.cursor, Some(dir.join("README.md")));
    explorer.go_match(true);
    assert_eq!(explorer.sel.cursor, Some(dir.join("docs/guide.md")));
    explorer.go_match(false);
    assert_eq!(explorer.sel.cursor, Some(dir.join("README.md")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nested_files_follow_their_parent_and_fold() {
    let dir = temp("nesting");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    for file in ["a.ts", "a.js", "a.js.map", "b.txt", "package.json", "package-lock.json"] {
        std::fs::write(dir.join(file), "").unwrap();
    }
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    explorer.patterns = Settings::default().file_nesting_patterns;
    explorer.build();
    assert_eq!(names(&explorer), ["src", "a.js", "a.js.map", "a.ts", "b.txt", "package-lock.json", "package.json"]);

    explorer.nest = true;
    explorer.build();
    assert_eq!(names(&explorer), ["src", "a.ts", "a.js", "a.js.map", "b.txt", "package.json", "package-lock.json"]);
    assert_eq!(explorer.rows.iter().map(|r| r.depth).collect::<Vec<_>>(), [0, 0, 1, 2, 0, 0, 1]);
    assert_eq!(explorer.rows[1].kids.len(), 2);

    explorer.toggle_folders(Some(dir.join("a.ts")), 0.0);
    assert_eq!(names(&explorer), ["src", "a.ts", "b.txt", "package.json", "package-lock.json"]);
    assert_eq!(explorer.animation.as_ref().unwrap().spans, [(0..2, false), (2..4, true), (4..7, false)]);
    assert_eq!(explorer.sel.paths, [dir.join("a.ts")]);

    explorer.nest_expand = false;
    explorer.build();
    assert_eq!(names(&explorer), ["src", "a.ts", "a.js", "b.txt", "package.json"]);
    explorer.refresh();
    assert!(explorer.flipped.contains(&dir.join("a.ts")));

    explorer.filter.open = true;
    explorer.filter.text = "lock".into();
    explorer.build();
    assert_eq!(names(&explorer), ["package.json", "package-lock.json"]);
    explorer.filter.open = false;
    explorer.reveal_active(&dir.join("package-lock.json"));
    explorer.build();
    assert_eq!(names(&explorer)[4..], ["package.json", "package-lock.json"]);
    assert_eq!(explorer.sel.paths, [dir.join("package-lock.json")]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn hidden_items_leave_the_selection_and_a_match_stays_after_the_filter_closes() {
    let dir = temp("filter-selection");
    std::fs::create_dir_all(dir.join("src/inner")).unwrap();
    for file in ["src/lib.rs", "src/inner/mod.rs", "a.txt", "b.txt"] {
        std::fs::write(dir.join(file), "").unwrap();
    }
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    explorer.expand(&dir.join("src"));
    explorer.expanded.clear();
    explorer.build();
    explorer.sel.all(&[dir.join("src"), dir.join("a.txt"), dir.join("b.txt")]);
    (explorer.filter.open, explorer.filter.text) = (true, "a.t".into());
    explorer.build();
    assert_eq!((explorer.sel.paths.clone(), explorer.sel.cursor.clone()), (vec![dir.join("a.txt")], Some(dir.join("a.txt"))));

    explorer.filter.text = "lib".into();
    explorer.build();
    assert_eq!((names(&explorer), explorer.sel.cursor.clone()), (vec!["src", "lib.rs"], None));
    explorer.toggle_folders(Some(dir.join("src")), 0.0);
    assert!(explorer.expanded.is_empty() && explorer.sel.paths == [dir.join("src")]);
    explorer.go_match(true);
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput::default(), |ui| explorer.apply(Action::CloseFilter, ui, &mut vec![])).textures_delta.clear();
    explorer.build();
    assert_eq!(names(&explorer), ["src", "inner", "lib.rs", "a.txt", "b.txt"]);
    assert_eq!(explorer.sel.cursor, Some(dir.join("src/lib.rs")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_filter_finds_files_in_folders_that_were_never_opened() {
    let dir = temp("filter-closed");
    for file in ["open/b.txt", "src/deep/er/lib.rs", "src/deep/er/lib.md", "src/other.txt", "top.txt"] {
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        std::fs::write(dir.join(file), "").unwrap();
    }
    for compact in [false, true] {
        let ctx = egui::Context::default();
        let mut explorer = Explorer::new();
        explorer.set_roots(vec![dir.clone()], vec!["root".into()], None);
        explorer.compact = compact;
        explorer.build();
        explorer.expand(&dir.join("open"));
        explorer.build();
        let before = (names(&explorer).iter().map(|n| (*n).to_owned()).collect::<Vec<_>>(), explorer.expanded.clone(), explorer.children.len());
        explorer.filter.open = true;
        let ask = |explorer: &mut Explorer, text: &str| {
            explorer.filter.text = text.into();
            explorer.seek(&ctx);
            while !explorer.finder.settled() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                explorer.seek(&ctx);
            }
            explorer.build();
        };
        ask(&mut explorer, "lib");
        let folders: &[&str] = if compact { &["src", "deep/er"] } else { &["src", "deep", "er"] };
        assert_eq!(names(&explorer), [folders, &["lib.md", "lib.rs"]].concat());
        assert_eq!((explorer.filter.matches, explorer.finder.walking()), (2, false));
        assert_eq!(explorer.rows.last().unwrap().path, dir.join("src").join("deep").join("er").join("lib.rs"));
        ask(&mut explorer, "other");
        assert_eq!(names(&explorer), ["src", "other.txt"]);
        ask(&mut explorer, "nothing like it");
        assert!(explorer.rows.is_empty());
        explorer.filter.text.clear();
        explorer.seek(&ctx);
        explorer.build();
        assert!(explorer.finder.settled() && names(&explorer).len() == before.0.len());
        ask(&mut explorer, "b.t");
        assert_eq!(names(&explorer), ["open", "b.txt"]);
        ctx.run_ui(egui::RawInput::default(), |ui| explorer.apply(Action::CloseFilter, ui, &mut vec![])).textures_delta.clear();
        explorer.seek(&ctx);
        explorer.build();
        assert!(explorer.finder.hits.folders.is_empty());
        assert_eq!((names(&explorer).iter().map(|n| (*n).to_owned()).collect::<Vec<_>>(), explorer.expanded.clone(), explorer.children.len()), before);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn removing_a_workspace_folder_keeps_the_rest_open() {
    let (a, b) = (temp("keep-a"), temp("keep-b"));
    std::fs::create_dir(a.join("src")).unwrap();
    std::fs::write(a.join("src/x.rs"), "").unwrap();
    std::fs::write(b.join("y.rs"), "").unwrap();
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![a.clone(), b.clone()], vec!["a".into(), "b".into()], Some("W".into()));
    explorer.expand(&a.join("src"));
    explorer.build();
    explorer.set_roots(vec![a.clone()], vec!["a".into()], None);
    explorer.build();
    assert_eq!(names(&explorer), ["src", "x.rs"]);
    assert!(!explorer.children.contains_key(&b) && !explorer.expanded.contains(&b));
    explorer.set_roots(vec![b.clone()], vec!["b".into()], None);
    explorer.build();
    assert!(names(&explorer) == ["y.rs"] && explorer.expanded.is_empty());
    let _ = (std::fs::remove_dir_all(&a), std::fs::remove_dir_all(&b));
}

#[test]
fn a_folded_group_in_a_closed_folder_is_remembered() {
    let dir = temp("flipped");
    std::fs::create_dir(dir.join("src")).unwrap();
    for file in ["src/a.ts", "src/a.js", "b.ts"] {
        std::fs::write(dir.join(file), "").unwrap();
    }
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    let state = TreeState { expanded: vec![], flipped: vec![dir.join("src/a.ts"), dir.join("gone.ts")], cursor: None, collapsed: false, open_editors: true };
    explorer.restore_tree(&state, None);
    explorer.build();
    explorer.refresh();
    assert_eq!(explorer.tree_state().flipped, [dir.join("src/a.ts")]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_open_compact_folder_stays_open_when_its_chain_splits() {
    let dir = temp("compact-split");
    std::fs::create_dir_all(dir.join("a/b")).unwrap();
    std::fs::write(dir.join("a/b/f.txt"), "").unwrap();
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    explorer.compact = true;
    explorer.build();
    explorer.toggle_folders(Some(dir.join("a/b")), 0.0);
    assert_eq!(names(&explorer), ["a/b", "f.txt"]);
    std::fs::write(dir.join("a/new.txt"), "").unwrap();
    explorer.stamps.clear();
    explorer.refresh();
    explorer.build();
    assert_eq!(names(&explorer), ["a", "b", "f.txt", "new.txt"]);
    std::fs::remove_file(dir.join("a/new.txt")).unwrap();
    explorer.stamps.clear();
    explorer.refresh();
    explorer.build();
    explorer.toggle_folders(Some(dir.join("a/b")), 0.0);
    assert!(names(&explorer) == ["a/b"] && explorer.expanded.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_or_renamed_item_stays_selected_before_the_folder_is_read_again() {
    let dir = temp("slow-listing");
    std::fs::create_dir(dir.join("src")).unwrap();
    std::fs::write(dir.join("src/old.txt"), "").unwrap();
    let mut explorer = in_background(&dir);
    explorer.expand(&dir.join("src"));
    settle(&mut explorer);
    for (kind, target, name) in [(EditKind::NewFile, "src", "new.txt"), (EditKind::NewFolder, "src", "sub"), (EditKind::Rename, "src/old.txt", "moved.txt")] {
        explorer.start_edit(kind, dir.join(target));
        explorer.build();
        explorer.edit.as_mut().unwrap().text = name.into();
        explorer.commit_edit(&mut vec![]);
        explorer.build();
        assert_eq!(explorer.sel.cursor, Some(dir.join("src").join(name)));
        settle(&mut explorer);
        assert!(names(&explorer).contains(&name));
        assert_eq!(explorer.sel.paths, [dir.join("src").join(name)]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_that_cannot_be_read_is_noted_until_it_is_back() {
    let dir = temp("unreadable").join("missing");
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    explorer.build();
    assert!(explorer.failed.contains(&dir) && explorer.children[&dir].is_empty());
    explorer.refresh();
    explorer.build();
    assert!(explorer.failed.contains(&dir));
    std::fs::create_dir(&dir).unwrap();
    explorer.refresh();
    explorer.build();
    assert!(explorer.failed.is_empty());
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}

#[cfg(windows)]
#[test]
fn a_folder_link_to_another_computer_is_listed_but_not_followed() {
    let dir = temp("away");
    let link = dir.join("docs");
    if std::os::windows::fs::symlink_dir(r"\\127.0.0.1\halo-no-such-share\docs", &link).is_err() {
        return;
    }
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    (explorer.compact, explorer.sort) = (true, "modified".into());
    explorer.build();
    let row = &explorer.rows[0];
    assert!(row.is_dir && row.name == "docs" && explorer.children[&dir][0].away);
    assert!(matches!(explorer.lister().list(&link), Found::Failed(text) if text.contains("another computer")));
    assert!(matches!(explorer.lister().list(&link.join("below")), Found::Failed(_)));
    assert!(matches!(explorer.lister().look(&link, None), Found::Same));
    std::fs::remove_dir(&link).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_ignored_nested_file_does_not_gray_its_parent() {
    use FileState::*;
    assert_eq!(strongest(None, [Ignored].into_iter()), None);
    assert_eq!(strongest(Some(Ignored), [Ignored].into_iter()), Some(Ignored));
    assert_eq!(strongest(None, [Ignored, Modified, Added].into_iter()), Some(Modified));
}

mod headless {
    use super::*;
    use eframe::egui::{Event, PointerButton, RawInput};

    fn frame(ctx: &egui::Context, explorer: &mut Explorer, mut events: Vec<Event>, modifiers: Modifiers) -> Vec<Command> {
        events.insert(0, Event::ModifiersChanged(modifiers));
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 600.0))),
            events,
            focused: true,
            ..Default::default()
        };
        let mut cmds = vec![];
        let settings = Settings {
            files_exclude: vec![],
            compact_folders: false,
            file_nesting: explorer.nest,
            file_nesting_patterns: explorer.patterns.clone(),
            ..Settings::default()
        };
        let git = Git::new();
        let mut out = ctx.run_ui(input, |ui| explorer.ui(ui, &Theme::dark(), &git, None, &settings, &[], &mut cmds, &[], &mut [None; 2], |_, _, _| {}));
        out.textures_delta.clear();
        cmds
    }

    fn click(ctx: &egui::Context, explorer: &mut Explorer, name: &Path, modifiers: Modifiers) -> Vec<Command> {
        let pos = ctx.read_response(Id::new(("explorer_row", name))).unwrap().rect.center();
        let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers };
        frame(ctx, explorer, vec![Event::PointerMoved(pos)], modifiers);
        frame(ctx, explorer, vec![button(true)], modifiers);
        frame(ctx, explorer, vec![button(false)], modifiers)
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn setup(name: &str, files: &[&str]) -> (PathBuf, egui::Context, Explorer) {
        let dir = temp(name);
        for file in files {
            std::fs::write(dir.join(file), file).unwrap();
        }
        let ctx = egui::Context::default();
        let mut explorer = Explorer::new();
        explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        (dir, ctx, explorer)
    }

    fn wait(ctx: &egui::Context, explorer: &mut Explorer) -> Vec<Command> {
        let mut cmds = vec![];
        for _ in 0..200 {
            cmds.extend(frame(ctx, explorer, vec![], Modifiers::NONE));
            if explorer.work.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        cmds
    }

    #[test]
    fn a_folder_opened_in_the_background_shows_its_loading_state_first() {
        let (dir, ctx, mut explorer) = setup("loading", &["top.txt"]);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.txt"), "").unwrap();
        explorer.refresh();
        explorer.background = true;
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        explorer.toggle_folders(Some(dir.join("src")), 0.0);
        assert_eq!(names(&explorer), ["src", "top.txt"]);
        assert!(explorer.loading.contains(&dir.join("src")) && explorer.opened.is_some());
        settle(&mut explorer);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        assert_eq!(names(&explorer), ["src", "a.txt", "top.txt"]);
        assert!(explorer.opened.is_none() && explorer.loading.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rows_are_tree_items_with_levels_and_expanded_states() {
        use crate::ui::Role;
        let (dir, ctx, mut explorer) = setup("a11y", &["top.txt"]);
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::write(dir.join("src/lib.rs"), "").unwrap();
        explorer.refresh();
        explorer.expand(&dir.join("src"));
        wait(&ctx, &mut explorer);
        ctx.enable_accesskit();
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        let input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 600.0))), ..Default::default() };
        let (settings, git) = (Settings { files_exclude: vec![], compact_folders: false, ..Settings::default() }, Git::new());
        let mut out = ctx.run_ui(input, |ui| explorer.ui(ui, &Theme::dark(), &git, None, &settings, &[], &mut vec![], &[], &mut [None; 2], |_, _, _| {}));
        let nodes = crate::a11y::tree(&mut out);
        let src = crate::a11y::node(&nodes, Role::TreeItem, "src");
        assert_eq!((src.level(), src.is_expanded()), (Some(1), Some(true)));
        let deep = crate::a11y::node(&nodes, Role::TreeItem, "deep");
        assert_eq!((deep.level(), deep.is_expanded()), (Some(2), Some(false)));
        let lib = crate::a11y::node(&nodes, Role::TreeItem, "lib.rs");
        assert_eq!((lib.level(), lib.is_expanded(), lib.is_selected()), (Some(2), None, Some(false)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_with_an_error_is_tinted_until_cleared() {
        let (dir, ctx, mut explorer) = setup("problems", &["ok.txt"]);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/bad.rs"), "").unwrap();
        explorer.refresh();
        wait(&ctx, &mut explorer);
        let theme = Theme::dark();
        let color = |explorer: &mut Explorer, name: &str| {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 600.0))), ..Default::default() };
            let (settings, git) = (Settings { files_exclude: vec![], compact_folders: false, ..Settings::default() }, Git::new());
            let out = ctx.run_ui(input, |ui| explorer.ui(ui, &theme, &git, None, &settings, &[], &mut vec![], &[], &mut [None; 2], |_, _, _| {}));
            out.shapes.into_iter().find_map(|s| match s.shape {
                egui::Shape::Text(t) if t.galley.text() == name => Some(t.fallback_color),
                _ => None,
            })
        };
        assert_eq!(color(&mut explorer, "src"), Some(theme.text));
        explorer.problems = [(crate::lsp::key(&dir.join("src").join("bad.rs")), 1)].into();
        assert_eq!((color(&mut explorer, "src"), color(&mut explorer, "ok.txt")), (Some(theme.error), Some(theme.text)));
        explorer.problems.clear();
        assert_eq!(color(&mut explorer, "src"), Some(theme.text));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn focus_file_selects_it_and_delete_or_backspace_asks_to_delete_it() {
        let (dir, ctx, mut explorer) = setup("focus_file", &["a.txt", "b.txt"]);
        assert!(!explorer.focus_file(&dir.join("missing.txt")));
        for k in [Key::Delete, Key::Backspace] {
            assert!(explorer.focus_file(&dir.join("b.txt")));
            frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
            assert!(explorer.has_focus() && explorer.sel.cursor.as_deref() == Some(dir.join("b.txt").as_path()), "{k:?}");
            frame(&ctx, &mut explorer, vec![key(k, Modifiers::NONE)], Modifiers::NONE);
            assert_eq!(explorer.confirm_delete, [dir.join("b.txt")], "{k:?}");
            explorer.confirm_delete.clear();
            frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn multi_select_then_delete_confirms_once_with_the_count() {
        let (dir, ctx, mut explorer) = setup("select", &["a.txt", "b.txt", "c.txt", "d.txt"]);
        click(&ctx, &mut explorer, &dir.join("a.txt"), Modifiers::NONE);
        click(&ctx, &mut explorer, &dir.join("c.txt"), Modifiers::COMMAND);
        assert_eq!(explorer.sel.paths, [dir.join("a.txt"), dir.join("c.txt")]);
        click(&ctx, &mut explorer, &dir.join("d.txt"), Modifiers::SHIFT);
        assert_eq!(explorer.sel.paths, [dir.join("c.txt"), dir.join("d.txt")]);
        click(&ctx, &mut explorer, &dir.join("a.txt"), Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![key(Key::ArrowDown, Modifiers::SHIFT)], Modifiers::SHIFT);
        assert_eq!(explorer.sel.paths, [dir.join("a.txt"), dir.join("b.txt")]);
        frame(&ctx, &mut explorer, vec![key(Key::A, Modifiers::COMMAND)], Modifiers::COMMAND);
        assert_eq!(explorer.sel.paths.len(), 4);
        click(&ctx, &mut explorer, &dir.join("b.txt"), Modifiers::COMMAND);
        click(&ctx, &mut explorer, &dir.join("d.txt"), Modifiers::COMMAND);
        assert_eq!(explorer.sel.paths, [dir.join("a.txt"), dir.join("c.txt")]);

        frame(&ctx, &mut explorer, vec![key(Key::Delete, Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(explorer.confirm_delete, [dir.join("a.txt"), dir.join("c.txt")]);
        assert_eq!(count_text(&explorer.confirm_delete), "2 items");

        frame(&ctx, &mut explorer, vec![key(Key::Escape, Modifiers::NONE)], Modifiers::NONE);
        assert!(explorer.confirm_delete.is_empty() && explorer.work.is_empty());
        assert!(dir.join("a.txt").exists() && dir.join("c.txt").exists());

        explorer.confirm_delete = explorer.sel.paths.clone();
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        let mut cmds = frame(&ctx, &mut explorer, vec![key(Key::Enter, Modifiers::NONE)], Modifiers::NONE);
        assert!(explorer.confirm_delete.is_empty());
        assert!(!ctx.input(|i| i.key_pressed(Key::Enter)));
        assert!(!cmds.iter().any(|c| matches!(c, Command::OpenPath(_))));
        cmds.extend(wait(&ctx, &mut explorer));
        cmds.retain(|c| matches!(c, Command::PathChanged(..)));
        assert_eq!(cmds.len(), 2);
        assert!(cmds.contains(&Command::PathChanged(dir.join("a.txt"), None)));
        assert!(!dir.join("a.txt").exists() && !dir.join("c.txt").exists());
        assert!(dir.join("b.txt").exists() && dir.join("d.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_enter_only_reaches_the_top_confirmation() {
        let ctx = egui::Context::default();
        let frame = |events| {
            let mut choices = [false; 2];
            let input = RawInput { events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                assert!(!ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)));
                for (i, id) in ["first", "second"].iter().enumerate() {
                    choices[i] = ui::modal(&ctx, id, ui::Enter::Primary, |ui, keys| keys.primary(ui, "OK", true)).inner;
                }
                assert!(!ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)));
            });
            out.textures_delta.clear();
            choices
        };
        frame(vec![]);
        let top = ctx.memory(|m| m.top_modal_layer().unwrap().id);
        let choices = frame(vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(choices.iter().filter(|&&accepted| accepted).count(), 1);
        assert_eq!(choices, [top == Id::new("first"), top == Id::new("second")]);
    }

    #[test]
    fn partial_trash_failure_only_offers_remaining_paths() {
        let (dir, ctx, mut explorer) = setup("trash-fallback", &["keep.txt", "delete.txt"]);
        let (gone, keep, file) = (dir.join("already-trashed"), dir.join("keep.txt"), dir.join("delete.txt"));
        let folder = dir.join("folder");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("child"), "contents").unwrap();

        let failed = ops::trash_failed(vec![gone.clone(), keep.clone()]);
        explorer.background(&ctx, move || failed);
        assert!(wait(&ctx, &mut explorer).contains(&Command::PathChanged(gone, None)));
        assert_eq!(explorer.confirm_permanent[0], std::slice::from_ref(&keep));
        frame(&ctx, &mut explorer, vec![key(Key::Escape, Modifiers::NONE)], Modifiers::NONE);
        assert!(explorer.confirm_permanent.is_empty() && keep.is_file());

        let failed = ops::trash_failed(vec![file.clone(), folder.clone()]);
        explorer.background(&ctx, move || failed);
        wait(&ctx, &mut explorer);
        assert_eq!(count_text(&explorer.confirm_permanent[0]), "2 items");
        let mut cmds = frame(&ctx, &mut explorer, vec![key(Key::Enter, Modifiers::NONE)], Modifiers::NONE);
        cmds.extend(wait(&ctx, &mut explorer));
        assert!(explorer.confirm_permanent.is_empty());
        assert!(cmds.contains(&Command::PathChanged(file.clone(), None)) && !file.exists());
        assert!(cmds.contains(&Command::PathChanged(folder.clone(), None)) && !folder.exists());
        assert!(keep.is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cut_then_paste_moves_into_the_selected_folder() {
        let (dir, ctx, mut explorer) = setup("paste", &["a.txt", "b.txt"]);
        std::fs::create_dir(dir.join("dest")).unwrap();
        std::fs::write(dir.join("dest/b.txt"), "old").unwrap();
        explorer.refresh();
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);

        click(&ctx, &mut explorer, &dir.join("a.txt"), Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![Event::Cut], Modifiers::NONE);
        assert_eq!(explorer.clipboard, Some((vec![dir.join("a.txt")], true)));
        click(&ctx, &mut explorer, &dir.join("dest"), Modifiers::NONE);
        explorer.expand(&dir.join("dest"));
        let mut cmds = frame(&ctx, &mut explorer, vec![Event::Paste("x".into())], Modifiers::NONE);
        cmds.extend(wait(&ctx, &mut explorer));
        assert!(!dir.join("a.txt").exists() && dir.join("dest/a.txt").is_file());
        assert!(cmds.contains(&Command::PathChanged(dir.join("a.txt"), Some(dir.join("dest/a.txt")))));
        assert!(explorer.clipboard.is_none());
        assert_eq!(explorer.sel.cursor, Some(dir.join("dest/a.txt")));

        explorer.clipboard = Some((vec![dir.join("b.txt")], false));
        explorer.sel.set(dir.join("dest/a.txt"));
        let ctx2 = ctx.clone();
        explorer.paste(dir.join("dest"), &ctx2);
        wait(&ctx, &mut explorer);
        assert_eq!(std::fs::read_to_string(dir.join("dest/b copy.txt")).unwrap(), "b.txt");
        assert_eq!(std::fs::read_to_string(dir.join("dest/b.txt")).unwrap(), "old");
        assert!(dir.join("b.txt").exists());

        explorer.clipboard = Some((vec![dir.join("b.txt")], true));
        explorer.sel.set(dir.join("dest"));
        explorer.paste(dir.join("dest"), &ctx2);
        assert!(explorer.clash.is_some() && dir.join("b.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pending_cut_survives_other_moves_and_a_failed_paste() {
        let (dir, ctx, mut explorer) = setup("pending-cut", &["a.txt", "b.txt"]);
        std::fs::create_dir(dir.join("dest")).unwrap();
        explorer.clipboard = Some((vec![dir.join("a.txt")], true));
        explorer.transfer(vec![dir.join("b.txt")], dir.join("dest"), true, &ctx);
        wait(&ctx, &mut explorer);
        assert!(dir.join("dest/b.txt").is_file());
        assert_eq!(explorer.clipboard, Some((vec![dir.join("a.txt")], true)));
        explorer.background(&ctx, || Done { cut: true, errors: vec![String::new()], ..Done::default() });
        assert!(wait(&ctx, &mut explorer).contains(&Command::RefreshExplorer));
        assert!(explorer.clipboard.is_some());
        explorer.paste(dir.join("dest"), &ctx);
        wait(&ctx, &mut explorer);
        assert!(explorer.clipboard.is_none() && dir.join("dest/a.txt").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pasting_a_copied_folder_onto_itself_duplicates_it() {
        let (dir, ctx, mut explorer) = setup("duplicate", &[]);
        std::fs::create_dir(dir.join("f")).unwrap();
        std::fs::write(dir.join("f/x"), "x").unwrap();
        explorer.clipboard = Some((vec![dir.join("f")], false));
        explorer.paste(dir.join("f"), &ctx);
        wait(&ctx, &mut explorer);
        assert!(dir.join("f copy/x").is_file() && !dir.join("f/f").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn escape_in_the_tree_cancels_a_cut_and_closes_the_filter() {
        let (dir, ctx, mut explorer) = setup("escape", &["a.txt"]);
        click(&ctx, &mut explorer, &dir.join("a.txt"), Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![Event::Cut], Modifiers::NONE);
        assert!(explorer.clipboard.is_some());
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![key(Key::Escape, Modifiers::NONE)], Modifiers::NONE);
        assert!(explorer.clipboard.is_none() && explorer.focused);
        explorer.filter.open = true;
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![key(Key::Escape, Modifiers::NONE)], Modifiers::NONE);
        assert!(!explorer.filter.open);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn right_on_an_empty_open_folder_stays_there() {
        let (dir, ctx, mut explorer) = setup("right-empty", &["z.txt"]);
        std::fs::create_dir(dir.join("empty")).unwrap();
        explorer.refresh();
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        click(&ctx, &mut explorer, &dir.join("empty"), Modifiers::NONE);
        assert!(explorer.expanded.contains(&dir.join("empty")));
        frame(&ctx, &mut explorer, vec![key(Key::ArrowRight, Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(explorer.sel.cursor, Some(dir.join("empty")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_box_scrolls_into_view_and_goes_away_with_its_focus() {
        let files: Vec<String> = (0..80).map(|i| format!("f{i:02}.txt")).collect();
        let (dir, ctx, mut explorer) = setup("name-box", &files.iter().map(String::as_str).collect::<Vec<_>>());
        explorer.start_edit(EditKind::Rename, dir.join("f79.txt"));
        for _ in 0..60 {
            frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        }
        assert!(explorer.edit.as_ref().is_some_and(|e| !e.focus));
        assert!(ctx.memory(|m| m.has_focus(Id::new("explorer_edit"))));
        frame(&ctx, &mut explorer, vec![Event::Text("x".into())], Modifiers::NONE);
        assert!(explorer.edit.as_ref().is_some_and(|e| e.text.contains('x')));
        explorer.scroll_to = Some(dir.join("f00.txt"));
        for _ in 0..60 {
            frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        }
        assert!(explorer.edit.is_none());

        explorer.start_edit(EditKind::NewFile, dir.clone());
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        assert!(explorer.edit.is_some());
        ctx.memory_mut(|m| m.surrender_focus(Id::new("explorer_edit")));
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        assert!(explorer.edit.is_none());
        explorer.start_edit(EditKind::Rename, dir.join("gone.txt"));
        explorer.build();
        assert!(explorer.edit.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn drag(ctx: &egui::Context, explorer: &mut Explorer, from: Pos2, to: Pos2) {
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(ctx, explorer, vec![Event::PointerMoved(from)], Modifiers::NONE);
        frame(ctx, explorer, vec![button(from, true)], Modifiers::NONE);
        for step in 1..=4 {
            frame(ctx, explorer, vec![Event::PointerMoved(from + (to - from) * (step as f32 / 4.0))], Modifiers::NONE);
        }
        frame(ctx, explorer, vec![button(to, false)], Modifiers::NONE);
    }

    #[derive(Debug)]
    struct Outside(PathBuf);

    impl egui::DroppedFile for Outside {
        fn path(&self) -> &Path {
            &self.0
        }

        fn bytes(&self) -> Result<Vec<u8>, String> {
            Err("unused".into())
        }
    }

    fn center(ctx: &egui::Context, path: &Path) -> Pos2 {
        ctx.read_response(Id::new(("explorer_row", path))).unwrap().rect.center()
    }

    #[test]
    fn dragging_to_the_root_works_on_a_top_level_file_and_on_the_folder_name() {
        let (dir, ctx, mut explorer) = setup("drag-root", &["top.txt"]);
        std::fs::create_dir(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.txt"), "").unwrap();
        explorer.expand(&dir.join("src"));
        explorer.refresh();
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        let from = center(&ctx, &dir.join("src/a.txt"));
        let header = center(&ctx, &dir.join("src")) - vec2(0.0, 22.0);
        for to in [center(&ctx, &dir.join("top.txt")), header] {
            drag(&ctx, &mut explorer, from, to);
            assert_eq!(explorer.confirm_drop.take(), Some((vec![dir.join("src/a.txt")], dir.clone())));
        }
        explorer.confirm_drag = false;
        let src = center(&ctx, &dir.join("src"));
        drag(&ctx, &mut explorer, src, src + vec2(3.0, 9.0));
        assert!(explorer.confirm_drop.is_none() && explorer.work.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_workspace_folder_dragged_below_the_list_goes_last() {
        let (a, b) = (temp("last-a"), temp("last-b"));
        let ctx = egui::Context::default();
        let mut explorer = Explorer::new();
        explorer.set_roots(vec![a.clone(), b.clone()], vec!["a".into(), "b".into()], Some("W".into()));
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        let from = center(&ctx, &a);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(&ctx, &mut explorer, vec![Event::PointerMoved(from)], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![button(from, true)], Modifiers::NONE);
        let to = from + vec2(0.0, 300.0);
        frame(&ctx, &mut explorer, vec![Event::PointerMoved(to)], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![Event::PointerMoved(to + vec2(1.0, 0.0))], Modifiers::NONE);
        assert_eq!(frame(&ctx, &mut explorer, vec![button(to, false)], Modifiers::NONE), [Command::MoveWorkspaceFolder(0, 1)]);
        let _ = (std::fs::remove_dir_all(&a), std::fs::remove_dir_all(&b));
    }

    #[test]
    fn files_from_outside_land_in_the_folder_under_the_pointer() {
        let (dir, ctx, mut explorer) = setup("import", &["top.txt"]);
        let outside = temp("import-from");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.txt"), "").unwrap();
        explorer.expand(&dir.join("src"));
        explorer.refresh();
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        for (name, over, dest) in [("one", "src", "src/one"), ("two", "src/a.txt", "src/two"), ("three", "top.txt", "three")] {
            std::fs::write(outside.join(name), name).unwrap();
            for _ in 0..30 {
                frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
            }
            let pos = center(&ctx, &dir.join(over));
            frame(&ctx, &mut explorer, vec![Event::PointerMoved(pos)], Modifiers::NONE);
            assert!(explorer.takes_drop(&ctx, pos) && !explorer.takes_drop(&ctx, pos2(pos.x + 900.0, pos.y)));
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 600.0))),
                dropped_files: vec![std::sync::Arc::new(Outside(outside.join(name)))],
                ..Default::default()
            };
            let (settings, git) = (Settings { files_exclude: vec![], compact_folders: false, ..Settings::default() }, Git::new());
            ctx.run_ui(input, |ui| explorer.ui(ui, &Theme::dark(), &git, None, &settings, &[], &mut vec![], &[], &mut [None; 2], |_, _, _| {})).textures_delta.clear();
            wait(&ctx, &mut explorer);
            assert!(dir.join(dest).is_file() && outside.join(name).is_file(), "{name} at {pos:?} in {:?}", names(&explorer));
        }
        let _ = (std::fs::remove_dir_all(&dir), std::fs::remove_dir_all(&outside));
    }

    #[test]
    fn the_filter_box_fits_a_narrow_side_bar() {
        let (dir, ctx, mut explorer) = setup("narrow", &["a.txt"]);
        explorer.open_filter();
        let input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(180.0, 600.0))), ..Default::default() };
        let (settings, git) = (Settings { files_exclude: vec![], compact_folders: false, ..Settings::default() }, Git::new());
        ctx.run_ui(input, |ui| explorer.ui(ui, &Theme::dark(), &git, None, &settings, &[], &mut vec![], &[], &mut [None; 2], |_, _, _| {})).textures_delta.clear();
        assert!(!explorer.filter.focus);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn open_editors_as_a_tree_makes_room_for_its_folder_lines() {
        let (dir, ctx, mut explorer) = setup("open-tree", &[]);
        let tab = |index: usize, rel: &str| OpenTab {
            group: 0,
            index,
            title: file_name(Path::new(rel)),
            path: Some(dir.join(rel)),
            dirty: false,
            markdown_preview: false,
            active: false,
            severity: None,
        };
        let tabs = [vec![tab(0, "one/a.rs"), tab(1, "two/b.rs"), tab(2, "two/last.rs")]];
        let (settings, git) = (Settings { files_exclude: vec![], open_editors_tree: true, ..Settings::default() }, Git::new());
        let mut seen = false;
        for _ in 0..30 {
            let input = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(300.0, 600.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| explorer.ui(ui, &Theme::dark(), &git, None, &settings, &tabs, &mut vec![], &[], &mut [None; 2], |_, _, _| {}));
            out.textures_delta.clear();
            seen = out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "last.rs" && s.clip_rect.contains_rect(t.visual_bounding_rect())));
        }
        assert!(seen);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dropping_a_folder_into_itself_is_refused() {
        let (dir, ctx, mut explorer) = setup("drop", &["a.txt"]);
        std::fs::create_dir_all(dir.join("f/inner")).unwrap();
        explorer.confirm_drag = true;
        explorer.request_move(vec![dir.join("f")], dir.join("f/inner"), &ctx);
        assert!(explorer.confirm_drop.is_none());
        explorer.request_move(vec![dir.join("a.txt")], dir.join("f"), &ctx);
        assert_eq!(explorer.confirm_drop, Some((vec![dir.join("a.txt")], dir.join("f"))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nested_parents_fold_with_the_keyboard() {
        let (dir, ctx, mut explorer) = setup("nest-keys", &["a.ts", "a.js", "b.txt"]);
        (explorer.nest, explorer.patterns) = (true, Settings::default().file_nesting_patterns);
        explorer.dirty = true;
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        assert_eq!(names(&explorer), ["a.ts", "a.js", "b.txt"]);
        click(&ctx, &mut explorer, &dir.join("a.ts"), Modifiers::NONE);
        assert_eq!(explorer.sel.paths, [dir.join("a.ts")]);
        frame(&ctx, &mut explorer, vec![key(Key::ArrowLeft, Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(names(&explorer), ["a.ts", "b.txt"]);
        frame(&ctx, &mut explorer, vec![key(Key::ArrowRight, Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(names(&explorer), ["a.ts", "a.js", "b.txt"]);
        frame(&ctx, &mut explorer, vec![key(Key::ArrowRight, Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(explorer.sel.cursor, Some(dir.join("a.js")));
        frame(&ctx, &mut explorer, vec![key(Key::ArrowLeft, Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(explorer.sel.cursor, Some(dir.join("a.ts")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_roots_are_top_level_nodes_that_reorder_by_drag_and_are_never_deleted() {
        let (a, b) = (temp("root-a"), temp("root-b"));
        std::fs::write(a.join("one.txt"), "").unwrap();
        std::fs::write(b.join("two.txt"), "").unwrap();
        let ctx = egui::Context::default();
        let mut explorer = Explorer::new();
        explorer.set_roots(vec![a.clone()], vec!["a".into()], None);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        assert_eq!(names(&explorer), ["one.txt"]);
        explorer.set_roots(vec![a.clone(), b.clone()], vec!["api".into(), "web".into()], Some("Untitled (Workspace)".into()));
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![], Modifiers::NONE);
        assert_eq!(names(&explorer), ["api", "one.txt", "web", "two.txt"]);
        assert_eq!(explorer.dir_for_new(Some(&b.join("two.txt"))), b);

        click(&ctx, &mut explorer, &b, Modifiers::NONE);
        assert_eq!(names(&explorer), ["api", "one.txt", "web"]);
        frame(&ctx, &mut explorer, vec![key(Key::Delete, Modifiers::NONE)], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![key(Key::F2, Modifiers::NONE)], Modifiers::NONE);
        assert!(explorer.confirm_delete.is_empty() && explorer.edit.is_none());
        click(&ctx, &mut explorer, &a.join("one.txt"), Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![key(Key::ArrowLeft, Modifiers::NONE)], Modifiers::NONE);
        assert_eq!(explorer.sel.cursor, Some(a.clone()));

        let from = ctx.read_response(Id::new(("explorer_row", &b))).unwrap().rect.center();
        let to = ctx.read_response(Id::new(("explorer_row", &a))).unwrap().rect.center();
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(&ctx, &mut explorer, vec![Event::PointerMoved(from)], Modifiers::NONE);
        frame(&ctx, &mut explorer, vec![button(from, true)], Modifiers::NONE);
        let mut cmds = vec![];
        for step in 1..=4 {
            let pos = from + (to - from) * (step as f32 / 4.0);
            cmds.extend(frame(&ctx, &mut explorer, vec![Event::PointerMoved(pos)], Modifiers::NONE));
        }
        cmds.extend(frame(&ctx, &mut explorer, vec![button(to, false)], Modifiers::NONE));
        cmds.extend(frame(&ctx, &mut explorer, vec![], Modifiers::NONE));
        assert_eq!(cmds, [Command::MoveWorkspaceFolder(1, 0)]);
        assert!(a.join("one.txt").exists() && b.join("two.txt").exists());

        explorer.set_roots(vec![b.clone(), a.clone()], vec!["web".into(), "api".into()], Some("Untitled (Workspace)".into()));
        explorer.build();
        assert_eq!(names(&explorer), ["web", "api", "one.txt"]);
        explorer.set_roots(vec![b.clone()], vec!["web".into()], None);
        explorer.build();
        assert_eq!(names(&explorer), ["two.txt"]);
        let _ = (std::fs::remove_dir_all(&a), std::fs::remove_dir_all(&b));
    }
}

fn settle(explorer: &mut Explorer) {
    let ctx = egui::Context::default();
    loop {
        if explorer.dirty {
            explorer.build();
        }
        explorer.fetch(&ctx);
        let Some(rx) = explorer.fetches.pop() else { break };
        rx.iter().collect::<Vec<_>>().into_iter().for_each(|scan| explorer.arrive(scan));
    }
}

fn in_background(dir: &Path) -> Explorer {
    let mut explorer = Explorer::new();
    explorer.background = true;
    explorer.set_roots(vec![dir.to_path_buf()], vec![String::new()], None);
    explorer.compact = true;
    explorer
}

#[test]
fn the_first_listing_never_reads_on_the_calling_thread_and_keeps_what_was_restored() {
    let dir = temp("background");
    std::fs::create_dir_all(dir.join("src/one/two")).unwrap();
    std::fs::create_dir_all(dir.join("shut")).unwrap();
    for file in ["src/one/two/a.ts", "src/one/two/a.js", "src/b.txt", "shut/c.txt", "top.txt"] {
        std::fs::write(dir.join(file), "").unwrap();
    }
    let deep = dir.join("src/one/two");
    let mut explorer = in_background(&dir);
    explorer.nest = true;
    explorer.patterns = [("*.ts".to_owned(), "${capture}.js".to_owned())].into();
    let state = TreeState { expanded: vec![dir.join("src"), deep.clone()], flipped: vec![deep.join("a.ts")], cursor: Some(deep.join("a.ts")), collapsed: false, open_editors: true };
    explorer.restore_tree(&state, None);
    explorer.build();
    assert!(explorer.children.is_empty() && explorer.rows.is_empty());
    explorer.scanned();
    assert_eq!((explorer.sel.cursor.clone(), explorer.scroll_to.clone()), (state.cursor.clone(), state.cursor.clone()));
    settle(&mut explorer);
    assert_eq!(names(&explorer), ["shut", "src", "one/two", "a.ts", "b.txt", "top.txt"]);
    assert!(explorer.loading.is_empty() && explorer.peeking.is_empty() && !explorer.children.contains_key(&dir.join("shut")));
    assert_eq!((explorer.sel.cursor.clone(), explorer.flipped.len()), (state.cursor, 1));
    let mut kept = explorer.tree_state().expanded;
    kept.sort();
    assert_eq!(kept, state.expanded);

    explorer.toggle_folders(Some(dir.join("shut")), 0.0);
    assert_eq!((explorer.opened.clone(), explorer.rows.len()), (Some(dir.join("shut")), 6));
    settle(&mut explorer);
    assert!(names(&explorer).contains(&"c.txt"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn background_listing_reveals_a_nested_file_and_ends_for_a_missing_folder() {
    let dir = temp("background-reveal");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    for file in ["src/a.ts", "src/a.js"] {
        std::fs::write(dir.join(file), "").unwrap();
    }
    let mut explorer = in_background(&dir);
    (explorer.nest, explorer.nest_expand) = (true, false);
    explorer.patterns = [("*.ts".to_owned(), "${capture}.js".to_owned())].into();
    assert!(explorer.focus_file(&dir.join("src/a.js")));
    settle(&mut explorer);
    assert_eq!(names(&explorer), ["src", "a.ts", "a.js"]);
    assert_eq!(explorer.sel.cursor, Some(dir.join("src/a.js")));

    std::fs::write(dir.join("src/new.txt"), "").unwrap();
    explorer.refresh();
    explorer.want(&dir.join("src"));
    explorer.sel.set(dir.join("src/new.txt"));
    explorer.build();
    assert_eq!((names(&explorer), explorer.sel.cursor.clone()), (vec!["src", "a.ts", "a.js"], Some(dir.join("src/new.txt"))));
    settle(&mut explorer);
    assert_eq!((names(&explorer), explorer.sel.cursor.clone()), (vec!["src", "a.ts", "a.js", "new.txt"], Some(dir.join("src/new.txt"))));

    let mut gone = in_background(&dir.join("missing"));
    settle(&mut gone);
    assert!(gone.rows.is_empty() && gone.loading.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn renaming_only_the_case_never_replaces_another_file() {
    let dir = temp("rename-case");
    std::fs::write(dir.join("Foo"), "upper").unwrap();
    std::fs::write(dir.join("bar"), "bar").unwrap();
    let mut explorer = Explorer::new();
    explorer.set_roots(vec![dir.clone()], vec![String::new()], None);
    let mut rename = |to: &str| {
        explorer.edit = Some(Edit { kind: EditKind::Rename, target: dir.join("Foo"), text: to.into(), focus: false });
        explorer.commit_edit(&mut vec![]);
        (explorer.edit.take(), explorer.error.take()).1
    };
    assert_eq!(rename("bar").as_deref(), Some("\"bar\" already exists here."));
    assert_eq!(std::fs::read_to_string(dir.join("bar")).unwrap(), "bar");
    if !dir.join("foo").exists() {
        std::fs::write(dir.join("foo"), "lower").unwrap();
        assert_eq!(rename("foo").as_deref(), Some("\"foo\" already exists here."));
        assert_eq!(std::fs::read_to_string(dir.join("foo")).unwrap(), "lower");
        std::fs::remove_file(dir.join("foo")).unwrap();
    }
    assert_eq!(rename("foo"), None);
    assert!(std::fs::read_dir(&dir).unwrap().any(|e| e.unwrap().file_name() == "foo"));
    assert_eq!(std::fs::read_to_string(dir.join("foo")).unwrap(), "upper");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sort_orders_follow_the_setting() {
    let dir = Path::new("root");
    let mut list = vec![entry(dir, "b.rs", false), entry(dir, "Z", true), entry(dir, "a.txt", false), entry(dir, "c.rs", false)];
    let names = |list: &[Entry]| list.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    sort_entries(&mut list, "mixed");
    assert_eq!(names(&list), ["a.txt", "b.rs", "c.rs", "Z"]);
    sort_entries(&mut list, "filesFirst");
    assert_eq!(names(&list), ["a.txt", "b.rs", "c.rs", "Z"]);
    sort_entries(&mut list, "type");
    assert_eq!(names(&list), ["Z", "b.rs", "c.rs", "a.txt"]);
    sort_entries(&mut list, "default");
    assert_eq!(names(&list), ["Z", "a.txt", "b.rs", "c.rs"]);
}
