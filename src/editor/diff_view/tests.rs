use super::*;

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn collapses_unchanged_runs_but_keeps_context() {
    let hunk = |r: std::ops::Range<usize>| Hunk { left: r.clone(), right: r };
    assert_eq!(unchanged(&[hunk(20..22)], 40), [(0, 16), (24, 39)]);
    assert_eq!(unchanged(&[hunk(5..6), hunk(12..13)], 15), []);
    assert_eq!(unchanged(&[hunk(3..4), hunk(14..15)], 15), [(6, 10)]);
    assert_eq!(unchanged(&[], 10), [(0, 9)]);
}

#[test]
fn reads_what_a_diff_compares_from_git_arguments() {
    let working = Spec::parse(&strings(&["diff", "--", "src/a.rs"])).unwrap();
    assert_eq!((working.rel.as_str(), working.left.as_str(), working.right.as_deref(), working.side()), ("src/a.rs", "", None, Side::Working));
    let staged = Spec::parse(&strings(&["diff", "--cached", "--", "a.rs"])).unwrap();
    assert_eq!((staged.left.as_str(), staged.right.as_deref(), staged.side()), ("HEAD", Some(""), Side::Staged));
    let shown = Spec::parse(&strings(&["show", "--format=", "--diff-merges=first-parent", "abcdef1234", "--", "b.rs"])).unwrap();
    assert_eq!((shown.left.as_str(), shown.right.as_deref(), shown.side()), ("abcdef1234^", Some("abcdef1234"), Side::Fixed));
    assert_eq!((Spec::label(Some(&shown.left)), Spec::label(shown.right.as_deref())), ("abcdef12^".to_owned(), "abcdef12".to_owned()));
    let revs = Spec::parse(&strings(&["diff", "base1", "head2", "--", "c.rs"])).unwrap();
    assert_eq!((revs.left.as_str(), revs.right.as_deref(), revs.side()), ("base1", Some("head2"), Side::Fixed));
    assert!(Spec::parse(&strings(&["diff", "--stat", "head2", "--", "c.rs"])).is_none());
    let base = Spec::parse(&strings(&["diff", "tree1", "--", "c.rs"])).unwrap();
    assert_eq!((base.left.as_str(), base.right.as_deref(), base.side()), ("tree1", None, Side::Working));
    assert!(Spec::parse(&strings(&["diff", "--stat", "--", "c.rs"])).is_none());
    let compared = Spec::parse(&strings(&["diff", "main", "feature/é-long", "--", "c.rs"])).unwrap();
    assert_eq!((compared.left.as_str(), compared.right.as_deref(), compared.side()), ("main", Some("feature/é-long"), Side::Fixed));
    assert_eq!(Spec::label(compared.right.as_deref()), "feature/é-long");
    assert!(Spec::parse(&strings(&["diff", "--stat", "main", "--", "c.rs"])).is_none());
    assert!(Spec::parse(&strings(&["log", "--", "a"])).is_none());
    assert!(Spec::parse(&strings(&["diff", "--", "a", "b"])).is_none());
}

fn frame(ctx: &egui::Context, editors: &mut Editors, events: Vec<Event>) -> Vec<Command> {
    frame_at(ctx, editors, events, 1000.0)
}

fn frame_at(ctx: &egui::Context, editors: &mut Editors, events: Vec<Event>, width: f32) -> Vec<Command> {
    let (theme, git, settings) = (Theme::dark(), crate::git::Git::new(), editors.config.clone());
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 600.0))), events, focused: true, ..Default::default() };
    let mut cmds = vec![];
    let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &theme, &settings, &git, &mut cmds));
    out.textures_delta.clear();
    cmds
}

fn settle(ctx: &egui::Context, editors: &mut Editors, what: &str, done: impl Fn(&Editors) -> bool) {
    for _ in 0..800 {
        frame(ctx, editors, vec![]);
        if done(editors) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("timed out waiting for {what}: {:?}", editors.banner);
}

fn repo(name: &str, text: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("halo-diff-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for args in [&["init", "-q", "-b", "trunk"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "t"], &["config", "core.autocrlf", "false"]] {
        crate::git::exec(&dir, args).unwrap();
    }
    std::fs::write(dir.join("a.txt"), text).unwrap();
    crate::git::exec(&dir, &["add", "."]).unwrap();
    crate::git::exec(&dir, &["commit", "-q", "-m", "init"]).unwrap();
    dir
}

fn active(editors: &Editors) -> (&Tab, &Document) {
    let (g, t) = editors.active_tab().unwrap();
    let tab = &editors.groups[g].tabs[t];
    (tab, &editors.docs[&tab.doc].buf)
}

fn caret_line(editors: &Editors) -> usize {
    let (tab, buf) = active(editors);
    buf.line_of(tab.sels[0].head)
}

fn cached(dir: &Path) -> String {
    crate::git::exec(dir, &["diff", "--cached", "--no-color", "-U0"]).unwrap()
}

#[test]
fn diffs_open_in_the_preview_tab_and_replace_each_other() {
    let ctx = egui::Context::default();
    let dir = repo("preview", "one\n");
    std::fs::write(dir.join("a.txt"), "two\n").unwrap();
    crate::git::exec(&dir, &["add", "."]).unwrap();
    std::fs::write(dir.join("a.txt"), "three\n").unwrap();
    let mut editors = Editors::new();
    let titles = |e: &Editors| e.groups[0].tabs.iter().map(|t| (t.diff.as_ref().map(|d| d.title.clone()), t.preview)).collect::<Vec<_>>();
    assert!(editors.compare("a.txt (changes)", &strings(&["diff", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the first diff", |e| !e.groups[0].tabs.is_empty());
    assert_eq!(titles(&editors), [(Some("a.txt (changes)".to_owned()), true)]);
    assert!(editors.compare("a.txt (staged)", &strings(&["diff", "--cached", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the second diff", |e| titles(e)[0].0.as_deref() == Some("a.txt (staged)"));
    assert_eq!(titles(&editors), [(Some("a.txt (staged)".to_owned()), true)], "the next diff takes the place of the preview tab");
}

#[test]
fn deleting_all_text_in_a_side_by_side_diff_keeps_drawing() {
    let ctx = egui::Context::default();
    let text: String = (0..60).map(|i| format!("line {i} {}\n", "x".repeat(8000))).collect();
    let dir = repo("shrink", &text);
    std::fs::write(dir.join("a.txt"), format!("{text}new\n")).unwrap();
    let mut editors = Editors::new();
    assert!(editors.compare("a.txt (changes)", &strings(&["diff", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the diff", |e| !e.groups[0].tabs.is_empty() && hunks(e) == 1);
    let id = editors.groups[0].tabs[0].doc;
    for text in ["", "one\n", ""] {
        let (doc, tab) = (editors.docs.get_mut(&id).unwrap(), &mut editors.groups[0].tabs[0]);
        let all = doc.buf.len();
        doc.buf.apply(&mut tab.sels, vec![(0, all, text.to_owned())], Kind::Other, After::Carets);
        frame(&ctx, &mut editors, vec![]);
    }
    settle(&ctx, &mut editors, "the new diff", |e| e.groups[0].tabs[0].diff.as_ref().is_some_and(|d| d.model.hunks.len() == 1 && d.model.hunks[0].left.len() >= 60));
    let _ = std::fs::remove_dir_all(&dir);
}

fn hunks(editors: &Editors) -> usize {
    active(editors).0.diff.as_ref().map_or(0, |d| d.model.hunks.len())
}

fn click_bar(ctx: &egui::Context, editors: &mut Editors, id: u64, line: usize) -> bool {
    let mut tab = std::mem::take(&mut editors.groups[0].tabs[0]);
    let doc = editors.docs.remove(&id).unwrap();
    editors.open_change_peek(id, &doc.buf, &mut tab, line, ctx);
    editors.docs.insert(id, doc);
    editors.groups[0].tabs[0] = tab;
    editors.diffs.peek.is_some() && editors.diffs.waiting.is_none()
}

fn prefetched(dir: &Path, ctx: &egui::Context) -> (Editors, u64) {
    let mut editors = Editors::new();
    editors.open(&dir.join("a.txt"));
    editors.finish_loads();
    let id = editors.find_doc(&dir.join("a.txt")).unwrap();
    editors.watch_changes(id, &dir.join("a.txt"), Some(false), Some(Arc::new(crate::git::Base::Untracked)), ctx);
    settle(ctx, &mut editors, "the prefetched base", |e| e.diffs.bases.get(&id).is_some_and(Option::is_some));
    (editors, id)
}

#[test]
fn a_gutter_click_peeks_from_the_prefetched_base_without_git() {
    let ctx = egui::Context::default();
    let dir = repo("gutter", "one\ntwo\nthree\n");
    std::fs::write(dir.join("a.txt"), "one\nTWO\nthree\n").unwrap();
    let (mut editors, id) = prefetched(&dir, &ctx);
    if let Some(Some(base)) = editors.diffs.bases.get_mut(&id) {
        base.at = Instant::now() - Duration::from_secs(60);
    }
    assert!(click_bar(&ctx, &mut editors, id, 1), "the peek must open in the click frame");
    assert_eq!(editors.diffs.peek, Some((id, 0, 0)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "needs git inside the Ubuntu-24.04 WSL distro"]
fn times_a_gutter_click_in_wsl() {
    let ctx = egui::Context::default();
    let dir = PathBuf::from(format!(r"\\wsl.localhost\Ubuntu-24.04\tmp\halo-gutter-wsl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for args in [&["init", "-q", "-b", "trunk"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "t"]] {
        crate::git::exec(&dir, args).unwrap();
    }
    std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    crate::git::exec(&dir, &["add", "."]).unwrap();
    crate::git::exec(&dir, &["commit", "-q", "-m", "init"]).unwrap();
    std::fs::write(dir.join("a.txt"), "one\nTWO\nthree\n").unwrap();

    let mut cold = Editors::new();
    cold.open(&dir.join("a.txt"));
    cold.finish_loads();
    let id = cold.find_doc(&dir.join("a.txt")).unwrap();
    let started = Instant::now();
    assert!(!click_bar(&ctx, &mut cold, id, 1));
    settle(&ctx, &mut cold, "the cold peek", |e| e.diffs.peek.is_some());
    eprintln!("click without the gutter base: {:?}", started.elapsed());

    let (mut warm, id) = prefetched(&dir, &ctx);
    let started = Instant::now();
    assert!(click_bar(&ctx, &mut warm, id, 1));
    eprintln!("click with the gutter base: {:?}", started.elapsed());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "needs git inside the Ubuntu-24.04 WSL distro"]
fn opens_changes_of_a_nested_wsl_file_open_or_not() {
    let ctx = egui::Context::default();
    let dir = PathBuf::from(format!(r"\\wsl.localhost\Ubuntu-24.04\tmp\halo-diff-wsl-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src").join("kv")).unwrap();
    for args in [&["init", "-q", "-b", "trunk"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "t"]] {
        crate::git::exec(&dir, args).unwrap();
    }
    let file = dir.join("src").join("kv").join("a.cpp");
    std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
    crate::git::exec(&dir, &["add", "."]).unwrap();
    crate::git::exec(&dir, &["commit", "-q", "-m", "init"]).unwrap();
    std::fs::write(&file, "one\nTWO\nthree\nfour\n").unwrap();
    let args = strings(&["diff", "--", "src/kv/a.cpp"]);

    let mut editors = Editors::new();
    assert!(editors.compare("a.cpp (changes)", &args, &dir, false, &ctx));
    settle(&ctx, &mut editors, "the diff tab", |e| e.active_tab().is_some_and(|(g, t)| e.groups[g].tabs[t].diff.is_some()));
    assert_eq!(hunks(&editors), 2);

    let mut editors = Editors::new();
    editors.open(&file);
    settle(&ctx, &mut editors, "the file", |e| e.active_tab().is_some());
    assert!(editors.compare("a.cpp (changes)", &args, &dir, false, &ctx));
    settle(&ctx, &mut editors, "the diff tab", |e| e.active_tab().is_some_and(|(g, t)| e.groups[g].tabs[t].diff.is_some()));
    assert_eq!(hunks(&editors), 2);
    assert_eq!(editors.groups[0].tabs.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stages_unstages_and_reverts_hunks_and_selected_lines() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let numbers: String = (1..=12).map(|i| format!("{i}\n")).collect();
    let dir = repo("stage", &numbers);
    let changed = numbers.replace("2\n3\n", "TWO\n3\n").replace("11\n", "ELEVEN\n") + "thirteen\nfourteen\n";
    std::fs::write(dir.join("a.txt"), &changed).unwrap();

    let mut editors = Editors::new();
    assert!(!editors.compare("a.txt (changes)", &strings(&["log"]), &dir, false, &ctx));
    assert!(editors.compare("a.txt (changes)", &strings(&["diff", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the diff tab", |e| e.active_tab().is_some_and(|(g, t)| e.groups[g].tabs[t].diff.is_some()));
    assert_eq!(hunks(&editors), 3);
    assert_eq!(caret_line(&editors), 1);
    let (tab, buf) = active(&editors);
    assert_eq!(buf.rope.to_string(), changed);
    assert!(!buf.read_only && tab.rows.1.len() == buf.lines() + 1);

    editors.exec(&Command::NextChange, &settings, &ctx);
    assert_eq!(caret_line(&editors), 10);
    editors.exec(&Command::NextChange, &settings, &ctx);
    assert_eq!(caret_line(&editors), 12);
    editors.exec(&Command::NextChange, &settings, &ctx);
    assert_eq!(caret_line(&editors), 1);
    editors.exec(&Command::PrevChange, &settings, &ctx);
    assert_eq!(caret_line(&editors), 12);

    editors.exec(&Command::PrevChange, &settings, &ctx);
    editors.exec(&Command::PrevChange, &settings, &ctx);
    editors.exec(&Command::StageHunk, &settings, &ctx);
    settle(&ctx, &mut editors, "the staged hunk", |e| hunks(e) == 2);
    assert!(cached(&dir).contains("+TWO") && !cached(&dir).contains("ELEVEN"), "{}", cached(&dir));

    let (g, t) = editors.active_tab().unwrap();
    let tab = &mut editors.groups[g].tabs[t];
    let buf = &editors.docs[&tab.doc].buf;
    tab.sels = vec![Sel::new(buf.line_start(12), buf.line_start(12) + 3)];
    editors.exec(&Command::StageSelectedRanges, &settings, &ctx);
    settle(&ctx, &mut editors, "the staged line", |_| cached(&dir).contains("+thirteen"));
    let staged = crate::git::exec(&dir, &["show", ":a.txt"]).unwrap();
    assert!(staged.ends_with("12\nthirteen\n") && staged.contains("TWO\n") && !staged.contains("ELEVEN"), "{staged}");

    editors.exec(&Command::GoTo(11, 1), &settings, &ctx);
    editors.exec(&Command::RevertHunk, &settings, &ctx);
    assert_eq!(active(&editors).1.line_text(10), "11");
    editors.exec(&Command::Undo, &settings, &ctx);
    assert_eq!(active(&editors).1.line_text(10), "ELEVEN");

    assert!(editors.compare("a.txt (staged)", &strings(&["diff", "--cached", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the staged diff", |e| active(e).0.diff.as_ref().is_some_and(|d| d.title == "a.txt (staged)"));
    assert!(active(&editors).1.read_only);
    assert_eq!((hunks(&editors), caret_line(&editors)), (2, 1));
    editors.exec(&Command::RevertHunk, &settings, &ctx);
    assert!(editors.banner.as_ref().is_some_and(|b| b.0.contains("Unstage")));
    editors.exec(&Command::UnstageHunk, &settings, &ctx);
    settle(&ctx, &mut editors, "the unstaged hunk", |_| !cached(&dir).contains("TWO"));
    assert!(cached(&dir).contains("+thirteen"));
    settle(&ctx, &mut editors, "the reloaded staged diff", |e| hunks(e) == 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lists_each_change_with_context_and_screen_reader_labels() {
    let (left, right) = ("a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n", "a\nB\nc\nd\ne\nf\ng\nh\nj\nk\nl\n");
    let m = model(left, right, false);
    let (a, b) = (diff::split(left), diff::split(right));
    let text = |lines: &[&str], at: usize| lines[at].trim_end_matches('\n').to_owned();
    let lines = |index| change_lines(&m.hunks, index, b.len(), |l| text(&a, l), |r| text(&b, r));
    assert_eq!(m.hunks.len(), 3);
    let first: Vec<String> = lines(0).iter().map(ViewLine::label).collect();
    assert_eq!(first, ["unchanged line 1: a", "- 2 removed line: b", "+ 2 inserted line: B", "unchanged line 3: c", "unchanged line 4: d", "unchanged line 5: e"]);
    assert_eq!(change_header(&m.hunks, 0), "Change 1 of 3: line 2 original, line 2 modified");
    let second = lines(1);
    assert_eq!(second.iter().map(|l| (l.left, l.right)).collect::<Vec<_>>(), [(Some(5), Some(5)), (Some(6), Some(6)), (Some(7), Some(7)), (Some(8), None), (Some(9), Some(8))]);
    assert_eq!(second[3].label(), "- 9 removed line: i");
    assert_eq!((second[3].cue(), second[0].cue()), (Some(crate::sound::Cue::Deleted), None));
    assert_eq!(change_header(&m.hunks, 1), "Change 2 of 3: line 9 original, no lines modified");
    let third = lines(2);
    assert_eq!(third.iter().map(ViewLine::label).collect::<Vec<_>>(), ["unchanged line 9: j", "+ 10 inserted line: k", "+ 11 inserted line: l"]);
    assert_eq!(third[1].cue(), Some(crate::sound::Cue::Inserted));
    assert_eq!(change_header(&m.hunks, 2), "Change 3 of 3: no lines original, lines 10–11 modified");
    assert!(lines(3).is_empty());
}

fn key(key: Key, shift: bool) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: if shift { egui::Modifiers::SHIFT } else { Default::default() } }
}

#[test]
fn f7_opens_the_accessible_diff_viewer_and_enter_jumps_to_the_line() {
    let ctx = egui::Context::default();
    let dir = repo("viewer", "one\ntwo\nthree\nfour\n");
    std::fs::write(dir.join("a.txt"), "one\nTWO\nthree\nfour\nfive\n").unwrap();
    let mut editors = Editors::new();
    assert!(editors.compare("a.txt (changes)", &strings(&["diff", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the diff tab", |e| e.active_tab().is_some_and(|(g, t)| e.groups[g].tabs[t].diff.is_some()));
    frame(&ctx, &mut editors, vec![]);
    let mut keys = serde_json::Map::new();
    editors.when_keys(&mut keys);
    command::set_context(keys);
    let viewer = |e: &Editors| active(e).0.diff.as_ref().unwrap().viewer;
    let press = |editors: &mut Editors, event: Event| {
        frame(&ctx, editors, vec![event]);
        frame(&ctx, editors, vec![]);
        frame(&ctx, editors, vec![]);
    };
    frame(&ctx, &mut editors, vec![key(Key::F7, false)]);
    assert_eq!(viewer(&editors).map(|v| v.change), Some(0));
    ctx.enable_accesskit();
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0))), focused: true, ..Default::default() };
    let (theme, git, settings) = (Theme::dark(), crate::git::Git::new(), Settings::default());
    let mut out = ctx.run_ui(input, |ui| editors.ui(ui, &theme, &settings, &git, &mut vec![]));
    let nodes = crate::a11y::tree(&mut out);
    let mut labels: Vec<&str> = nodes.iter().filter(|n| n.role() == ui::Role::ListItem).filter_map(|n| n.label()).filter(|l| l.contains(" line")).collect();
    labels.sort();
    assert_eq!(labels, ["+ 2 inserted line: TWO", "- 2 removed line: two", "unchanged line 1: one", "unchanged line 3: three", "unchanged line 4: four"]);
    let base = Id::new(("diff_viewer", "a.txt (changes)"));
    assert_eq!(ctx.memory(|m| m.focused()), Some(base.with(1)));
    frame(&ctx, &mut editors, vec![]);
    press(&mut editors, key(Key::ArrowDown, false));
    assert_eq!(viewer(&editors).and_then(|v| v.line), Some(2));
    assert_eq!(ctx.memory(|m| m.focused()), Some(base.with(2)));
    press(&mut editors, key(Key::F7, false));
    assert_eq!(viewer(&editors).map(|v| (v.change, v.line)), Some((1, Some(2))));
    press(&mut editors, key(Key::F7, true));
    assert_eq!(viewer(&editors).map(|v| (v.change, v.line)), Some((0, Some(1))));
    press(&mut editors, key(Key::F7, true));
    press(&mut editors, key(Key::Enter, false));
    assert!(viewer(&editors).is_none());
    assert_eq!(caret_line(&editors), 4);
    assert!(editors.has_focus());
    press(&mut editors, key(Key::F7, false));
    assert_eq!(viewer(&editors).map(|v| v.change), Some(1));
    press(&mut editors, key(Key::Escape, false));
    assert!(viewer(&editors).is_none() && editors.has_focus());
    command::set_context(Default::default());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inline_rows_put_removed_lines_above_their_replacement() {
    let rows = |left: &str, right: &str| {
        let hunks = diff::lines(left, right);
        (diff::inline_pads(&hunks), (0..diff::split(right).len()).map(|r| old_line(&hunks, r)).collect::<Vec<_>>())
    };
    assert_eq!(rows("a\nb\nc\n", "a\nB\nc\n"), (vec![(1, 1)], vec![Some(0), None, Some(2)]));
    assert_eq!(rows("a\nc\n", "a\nb\nc\n"), (vec![], vec![Some(0), None, Some(1)]));
    assert_eq!(rows("a\nb\nc\n", "a\nc\n"), (vec![(1, 1)], vec![Some(0), Some(2)]));
    assert_eq!(rows("x\na\nb\n", "a\nb\ny\nz\n"), (vec![(0, 1)], vec![Some(1), Some(2), None, None]));
    assert_eq!(rows("a\nb\nc\n", "a\nb\n"), (vec![(2, 1)], vec![Some(0), Some(1)]));
}

#[test]
fn unstaging_lines_finds_them_below_unstaged_edits() {
    let pick = |head: &str, index: &str, right: &str, lines: Range<usize>| unstaged(head, index, right, std::slice::from_ref(&lines));
    let (head, index) = ("a\nb\nc\nd\n", "a\nB\nc\nnew\n");
    let right = "top\na\nB\nc\nnew\n";
    assert_eq!(pick(head, index, right, 2..3).as_deref(), Some("a\nb\nc\nnew\n"));
    assert_eq!(pick(head, index, right, 4..5).as_deref(), Some("a\nB\nc\nd\n"));
    assert_eq!(pick(head, index, right, 0..2), None);
    assert_eq!(pick("a\nb\nc\n", "a\nc\n", "a\nc\n", 1..2).as_deref(), Some("a\nb\nc\n"));
}

#[test]
fn single_lines_of_one_change_stage_one_by_one_from_the_editor() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let dir = repo("lines", "a\nb\nc\nd\n");
    std::fs::write(dir.join("a.txt"), "a\nB\nC\nnew\nd\n").unwrap();
    let mut editors = Editors::new();
    editors.open(&dir.join("a.txt"));
    editors.finish_loads();
    let index = || crate::git::exec(&dir, &["show", ":a.txt"]).unwrap();
    let run = |editors: &mut Editors, line: usize, cmd: Command, want: &str| {
        editors.exec(&Command::GoTo(line, 1), &settings, &ctx);
        editors.exec(&cmd, &settings, &ctx);
        settle(&ctx, editors, want, |_| index() == want);
    };
    run(&mut editors, 4, Command::StageSelectedRanges, "a\nb\nc\nnew\nd\n");
    assert!(!editors.take_commit());
    run(&mut editors, 2, Command::StageSelectedRanges, "a\nB\nc\nnew\nd\n");
    run(&mut editors, 2, Command::StageSelectedRanges, "a\nb\nc\nnew\nd\n");
    run(&mut editors, 4, Command::UnstageSelectedRanges, "a\nb\nc\nd\n");
    run(&mut editors, 4, Command::StageSelectedRanges, "a\nb\nc\nnew\nd\n");
    run(&mut editors, 2, Command::StageSelectedRanges, "a\nB\nc\nnew\nd\n");
    run(&mut editors, 3, Command::CommitSelectedLines, "a\nB\nC\nnew\nd\n");
    settle(&ctx, &mut editors, "the commit box", |e| e.diffs.commit);
    assert!(editors.take_commit() && !editors.take_commit());

    let (tab, buf) = active(&editors);
    let changes: crate::git::LineChanges = Arc::new(vec![(1, crate::git::LineChange::Modified, true), (2, crate::git::LineChange::Modified, false)]);
    assert_eq!(line_commands(None, Some(&changes), buf, &tab.sels), [Command::StageSelectedRanges, Command::CommitSelectedLines, Command::RevertSelectedRanges]);
    assert_eq!(line_commands(None, Some(&changes), buf, &[Sel::caret(2)]), [Command::UnstageSelectedRanges]);
    assert_eq!(line_commands(None, Some(&changes), buf, &[Sel::new(2, 5)]).len(), 3, "a mix of staged and new lines is staged");
    assert!(line_commands(None, Some(&changes), buf, &[Sel::caret(0)]).is_empty());
    assert!(line_commands(None, None, buf, &tab.sels).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn inline_view_edits_steps_and_stages_and_narrow_editors_fall_back_to_it() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let dir = repo("inline", "one\ntwo\nthree\nfour\nfive\nsix\nseven\n");
    std::fs::write(dir.join("a.txt"), "one\nTWO\nthree\nfour\nfive\nsix\nSEVEN\n").unwrap();
    let mut editors = Editors::new();
    assert!(editors.compare("a.txt (changes)", &strings(&["diff", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the diff tab", |e| e.active_tab().is_some_and(|(g, t)| e.groups[g].tabs[t].diff.is_some()));
    let inline = |e: &Editors| active(e).0.diff.as_ref().unwrap().inline;
    frame_at(&ctx, &mut editors, vec![], 700.0);
    assert!(inline(&editors));
    frame(&ctx, &mut editors, vec![]);
    assert!(!inline(&editors));
    editors.config.diff_inline_when_limited = false;
    frame_at(&ctx, &mut editors, vec![], 700.0);
    assert!(!inline(&editors));

    editors.exec(&Command::ToggleInlineDiff, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    assert!(inline(&editors) && !editors.config.diff_side_by_side);
    assert_eq!(active(&editors).0.rows.1[..4], [0, 2, 3, 4]);
    frame(&ctx, &mut editors, vec![Event::Text("x".into())]);
    frame(&ctx, &mut editors, vec![]);
    let (tab, buf) = active(&editors);
    assert_eq!(buf.rope.to_string(), "one\nxTWO\nthree\nfour\nfive\nsix\nSEVEN\n");
    assert!(tab.diff.as_ref().unwrap().computed == buf.version && hunks(&editors) == 2);

    editors.exec(&Command::NextChange, &settings, &ctx);
    assert_eq!(caret_line(&editors), 6);
    editors.exec(&Command::PrevChange, &settings, &ctx);
    assert_eq!(caret_line(&editors), 1);
    editors.exec(&Command::StageHunk, &settings, &ctx);
    settle(&ctx, &mut editors, "the staged hunk", |_| cached(&dir).contains("+xTWO"));
    assert!(!cached(&dir).contains("SEVEN"), "{}", cached(&dir));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
#[allow(clippy::single_range_in_vec_init)]
fn ignoring_trim_whitespace_hides_indent_changes_and_stages_the_real_text() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let dir = repo("trim", "fn a() {\n    x\n\n    y\n}\n");
    std::fs::write(dir.join("a.txt"), "fn a() {\n\tx\n\n    Y  \n}\n").unwrap();
    let mut editors = Editors::new();
    assert!(editors.compare("a.txt (changes)", &strings(&["diff", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the diff tab", |e| e.active_tab().is_some_and(|(g, t)| e.groups[g].tabs[t].diff.is_some()));
    assert_eq!(hunks(&editors), 2);
    editors.exec(&Command::ToggleIgnoreTrimWhitespace, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(hunks(&editors), 1);
    let d = active(&editors).0.diff.as_ref().unwrap();
    assert_eq!((d.model.left.get(&3), d.model.right.get(&3)), (Some(&vec![4..5]), Some(&vec![4..5])));
    editors.exec(&Command::GoTo(4, 1), &settings, &ctx);
    editors.exec(&Command::StageHunk, &settings, &ctx);
    settle(&ctx, &mut editors, "the staged hunk", |_| cached(&dir).contains("+    Y  "));
    assert_eq!(crate::git::exec(&dir, &["show", ":a.txt"]).unwrap(), "fn a() {\n    x\n\n    Y  \n}\n");
    settle(&ctx, &mut editors, "the reloaded diff", |e| hunks(e) == 0);
    editors.exec(&Command::ToggleIgnoreTrimWhitespace, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(hunks(&editors), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn edits_the_right_side_of_a_side_by_side_diff_and_peeks_from_the_gutter() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let dir = repo("edit", "one\ntwo\nthree\nfour\n");
    std::fs::write(dir.join("a.txt"), "one\nthree\nfour\nfive\n").unwrap();
    let mut editors = Editors::new();
    editors.open_kept(&dir.join("a.txt"));
    editors.finish_loads();
    let plain = editors.find_doc(&dir.join("a.txt")).unwrap();
    assert!(editors.compare("a.txt (changes)", &strings(&["diff", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the diff tab", |e| e.groups[0].tabs.len() == 2);
    let (tab, _) = active(&editors);
    assert_eq!(tab.doc, plain);
    assert_eq!(tab.rows.1, vec![0, 2, 3, 4, 5, 6]);
    frame(&ctx, &mut editors, vec![]);
    frame(&ctx, &mut editors, vec![Event::Text("2".into())]);
    frame(&ctx, &mut editors, vec![]);
    let (tab, buf) = active(&editors);
    assert_eq!(buf.rope.to_string(), "one\n2three\nfour\nfive\n");
    assert!(buf.is_dirty() && tab.diff.as_ref().unwrap().computed == buf.version);
    assert_eq!(hunks(&editors), 2);
    editors.exec(&Command::ToggleInlineDiff, &settings, &ctx);
    frame(&ctx, &mut editors, vec![]);
    assert_eq!(active(&editors).0.rows.1, vec![0, 3, 4, 5, 6, 7]);

    editors.groups[0].active = 0;
    editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
    editors.exec(&Command::ShowNextChange, &settings, &ctx);
    settle(&ctx, &mut editors, "the change peek", |e| e.diffs.peek.is_some());
    assert_eq!(editors.diffs.peek, Some((plain, 0, 0)));
    frame(&ctx, &mut editors, vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    assert!(editors.diffs.peek.is_none());
    editors.exec(&Command::GoTo(2, 1), &settings, &ctx);
    editors.exec(&Command::RevertHunk, &settings, &ctx);
    assert_eq!(active(&editors).1.rope.to_string(), "one\ntwo\nthree\nfour\nfive\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_diff_of_another_file_with_the_same_name_keeps_unsaved_edits() {
    let ctx = egui::Context::default();
    let dir = repo("same-name", "one\n");
    for folder in ["a", "b"] {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
        std::fs::write(dir.join(folder).join("x.txt"), "one\n").unwrap();
    }
    crate::git::exec(&dir, &["add", "."]).unwrap();
    std::fs::write(dir.join("a/x.txt"), "two\n").unwrap();
    std::fs::write(dir.join("b/x.txt"), "three\n").unwrap();
    let mut editors = Editors::new();
    assert!(editors.compare("x.txt (changes)", &strings(&["diff", "--", "a/x.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the first diff", |e| !e.groups[0].tabs.is_empty());
    let first = editors.groups[0].tabs[0].doc;
    frame(&ctx, &mut editors, vec![Event::Text("X".into())]);
    assert_eq!(editors.docs[&first].buf.rope.to_string(), "Xtwo\n");
    assert!(editors.compare("x.txt (changes)", &strings(&["diff", "--", "b/x.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the second diff", |e| e.groups[0].tabs.len() == 2);
    assert_eq!(editors.docs[&first].buf.rope.to_string(), "Xtwo\n");
    assert_eq!(active(&editors).1.rope.to_string(), "three\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stages_the_shown_lines_of_a_change_that_repeats_its_neighbours() {
    let test = |name: &str| format!("    #[test]\n    fn {name}() {{\n        {name}!();\n    }}\n");
    let before = format!("mod tests {{\n{}\n{}}}\n", test("a"), test("c"));
    let after = format!("mod tests {{\n{}\n{}\n{}}}\n", test("a"), test("b"), test("c"));
    let shown: Vec<Range<usize>> = diff::lines_with(&before, &after, false).into_iter().map(|h| h.right).collect();
    assert!(shown.len() == 1 && shown[0] == (6..11));
    assert_eq!(staged(&before, &after, &shown), Some(after.clone()));
    assert_eq!(unstaged(&before, &after, &after, &shown), Some(before));
}

#[test]
fn a_byte_order_mark_survives_stage_unstage_and_revert() {
    let ctx = egui::Context::default();
    let settings = Settings::default();
    let old = "\u{feff}one\r\ntwo\r\nthree\r\nfour\r\n";
    let new = "\u{feff}ONE\r\ntwo\r\nthree\r\nFOUR\r\n";
    let dir = repo("bom", old);
    std::fs::write(dir.join("a.txt"), new).unwrap();
    let index = || crate::git::exec(&dir, &["show", ":a.txt"]).unwrap();
    let mut editors = Editors::new();
    assert!(editors.compare("a.txt (changes)", &strings(&["diff", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the diff tab", |e| !e.groups[0].tabs.is_empty());
    assert_eq!(hunks(&editors), 2);
    editors.exec(&Command::GoTo(4, 1), &settings, &ctx);
    editors.exec(&Command::StageHunk, &settings, &ctx);
    settle(&ctx, &mut editors, "the staged last line", |e| hunks(e) == 1);
    assert_eq!(index(), old.replace("four", "FOUR"));
    editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
    editors.exec(&Command::StageHunk, &settings, &ctx);
    settle(&ctx, &mut editors, "the staged first line", |e| hunks(e) == 0);
    assert_eq!(index(), new);

    assert!(editors.compare("a.txt (staged)", &strings(&["diff", "--cached", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the staged diff", |e| active(e).0.diff.as_ref().is_some_and(|d| d.title == "a.txt (staged)"));
    editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
    editors.exec(&Command::UnstageHunk, &settings, &ctx);
    settle(&ctx, &mut editors, "the unstaged first line", |e| hunks(e) == 1);
    assert_eq!(index(), old.replace("four", "FOUR"));

    assert!(editors.compare("a.txt (changes)", &strings(&["diff", "--", "a.txt"]), &dir, false, &ctx));
    settle(&ctx, &mut editors, "the diff again", |e| active(e).0.diff.as_ref().is_some_and(|d| d.title == "a.txt (changes)"));
    editors.exec(&Command::GoTo(1, 1), &settings, &ctx);
    editors.exec(&Command::RevertHunk, &settings, &ctx);
    let (g, t) = editors.active_tab().unwrap();
    let id = editors.groups[g].tabs[t].doc;
    assert!(editors.save_doc(id, false));
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), new.replace("ONE", "one"));
    let _ = std::fs::remove_dir_all(&dir);
}
