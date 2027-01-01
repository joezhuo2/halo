use super::*;

#[test]
fn marks_the_same_lines_as_a_diff_of_the_whole_file() {
    let mut seed = 3u64;
    let mut next = |limit: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) as usize % limit
    };
    for round in 0..300 {
        let kinds = ["}\n", "\n", "    x();\n", "    é();\n", "fn f() {\n", "a b\n"];
        let count = next(900);
        let mut old: Vec<String> = (0..count).map(|_| kinds[next(kinds.len())].to_owned()).collect();
        old.push(["", "end"][next(2)].to_owned());
        let mut new = old.clone();
        for _ in 0..next(4) {
            let at = next(new.len());
            match next(4) {
                0 => new.insert(at, kinds[next(kinds.len())].to_owned()),
                1 => drop(new.drain(at..(at + next(9)).min(new.len() - 1).max(at))),
                2 => new[at] = new[at].replacen(['x', ' '], "yy", 1),
                _ => (0..next(5)).for_each(|k| new.insert(at, format!("    n{k}\n"))),
            }
        }
        let (old, new) = (old.concat(), new.concat());
        let mut whole = vec![];
        for hunk in crate::editor::diff::lines_with(&old, &new, false) {
            let kind = if hunk.left.is_empty() { LineChange::Added } else { LineChange::Modified };
            match hunk.right.is_empty() {
                true => whole.push((hunk.right.start, LineChange::Deleted, false)),
                false => whole.extend(hunk.right.map(|line| (line, kind, false))),
            }
        }
        let marks = mark(&Base::Text { head: old.clone(), index: None }, &Rope::from_str(&new));
        assert_eq!(*marks, whole, "round {round}\n{old}\n---\n{new}");
    }
}

#[test]
fn parses_porcelain_entries_and_renames() {
    let text = "## main...origin/main [ahead 1]\0 M src/a.rs\0?? new.txt\0R  b.rs\0old.rs\0!! target/\0UU c.rs\0 D gone.rs\0AM both.rs\0";
    let (branch, tracking, files) = parse_status(text);
    assert_eq!(branch.as_deref(), Some("main"));
    assert_eq!(tracking, Some((1, 0)));
    assert_eq!(parse_tracking("## dev...origin/dev [ahead 12, behind 3]"), Some((12, 3)));
    assert_eq!(parse_tracking("## dev...origin/dev"), Some((0, 0)));
    assert_eq!(parse_tracking("## dev"), None);
    assert_eq!(parse_tracking("## dev...origin/dev [gone]"), None);
    assert_eq!(parse_branch("## No commits yet on main...origin/main [gone]").as_deref(), Some("main"));
    assert_eq!(parse_branch("## No commits yet on main").as_deref(), Some("main"));
    use FileState::*;
    let entry = |path: &str, state, staged, unstaged| Entry { path: path.into(), from: (path == "b.rs").then(|| "old.rs".into()), state, staged, unstaged };
    assert_eq!(
        files,
        vec![
            entry("src/a.rs", Modified, None, Some(Modified)),
            entry("new.txt", Added, None, Some(Added)),
            entry("b.rs", Modified, Some(Modified), None),
            entry("target/", Ignored, None, None),
            entry("c.rs", Conflicted, None, Some(Conflicted)),
            entry("gone.rs", Deleted, None, Some(Deleted)),
            entry("both.rs", Added, Some(Added), Some(Modified)),
        ]
    );
    assert_eq!(parse_branch("## No commits yet on dev").as_deref(), Some("dev"));
    assert_eq!(parse_branch("## HEAD (no branch)"), None);
}

#[test]
fn parses_diff_hunks() {
    let text = "@@ -3,0 +4,2 @@ ctx\n+a\n+b\n@@ -10 +12 @@\n-x\n+y\n@@ -20,3 +21,0 @@\n-a\n";
    assert_eq!(
        parse_diff(text),
        vec![
            (3, LineChange::Added),
            (4, LineChange::Added),
            (11, LineChange::Modified),
            (21, LineChange::Deleted),
        ]
    );
}

#[test]
fn reads_a_real_repository() {
    let dir = std::env::temp_dir().join(format!("halo-git-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let git = |args: &[&str]| run(&dir, args).unwrap();
    git(&["init", "-q", "-b", "trunk"]);
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "t"]);
    std::fs::write(dir.join("sub/a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "out/\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "init"]);
    std::fs::write(dir.join("sub/a.txt"), "one\nTWO\nthree\n").unwrap();
    std::fs::write(dir.join("new.txt"), "x").unwrap();
    std::fs::create_dir_all(dir.join("out")).unwrap();
    std::fs::write(dir.join("out/o.bin"), "x").unwrap();

    let status = load_status(&dir.join("sub"), None, false, 10, &|_| {}).unwrap();
    assert_eq!(status.branch, "trunk");
    assert!(status.nested);
    let paths = |list: &[Change]| list.iter().map(|c| c.path.clone()).collect::<Vec<_>>();
    assert!(status.staged.is_empty());
    assert_eq!(paths(&status.unstaged), ["sub/a.txt", "new.txt"]);
    git(&["add", "-A", "--", "new.txt"]);
    let staged = load_status(&dir, None, false, 10, &|_| {}).unwrap();
    assert!(!staged.nested);
    assert_eq!(staged.staged, [Change { path: "new.txt".into(), state: FileState::Added }]);
    assert_eq!(paths(&staged.unstaged), ["sub/a.txt"]);
    git(&["reset", "-q", "--", "new.txt"]);
    assert!(exec(&dir, &["commit", "-q", "-m", "nothing staged"]).is_err());
    let mut g = Git::new();
    g.status = Some(status);
    assert_eq!(g.state(&dir.join("sub/a.txt")), Some(FileState::Modified));
    assert_eq!(g.state(&dir.join("sub")), Some(FileState::Modified));
    assert_eq!(g.state(&dir.join("new.txt")), Some(FileState::Added));
    assert_eq!(g.state(&dir.join("out/o.bin")), Some(FileState::Ignored));
    assert_eq!(g.state(&dir.join(".gitignore")), None);

    let diff = git(&["diff", "--no-color", "-U0", "HEAD", "--", "sub/a.txt"]);
    assert_eq!(parse_diff(&diff), vec![(1, LineChange::Modified), (2, LineChange::Modified)]);
    let marked = mark_staged(parse_diff(&diff), &[(2, LineChange::Modified)]);
    assert_eq!(marked, vec![(1, LineChange::Modified, true), (2, LineChange::Modified, false)]);
    assert!(load_status(&std::env::temp_dir(), None, false, 10, &|_| {}).is_err() || std::env::temp_dir().join(".git").exists());

    let ctx = egui::Context::default();
    let mut g = Git::new();
    g.set_roots(vec![dir.clone()], &ctx);
    g.wait(|g| !g.loading() && g.top().is_some());
    assert_eq!(g.error(), None);
    std::fs::write(dir.join(".git/index"), "broken").unwrap();
    g.refresh(&ctx);
    g.wait(|g| !g.loading() && g.error().is_some());
    assert!(g.top().is_some(), "the last good status stays on screen");
    std::fs::remove_file(dir.join(".git/index")).unwrap();
    git(&["reset", "-q"]);
    g.refresh(&ctx);
    g.wait(|g| !g.loading() && g.error().is_none());

    g.stage(&["new.txt".into()]);
    assert_eq!(paths(g.changes(true)), ["new.txt"], "the row moves before git answers");
    assert_eq!(paths(g.changes(false)), ["sub/a.txt"]);
    g.wait(|g| !g.busy() && !g.loading());
    assert_eq!(g.changes(true), [Change { path: "new.txt".into(), state: FileState::Added }]);
    g.unstage(&[]);
    assert!(g.changes(true).is_empty());
    assert_eq!(paths(g.changes(false)), ["sub/a.txt", "new.txt"]);
    g.wait(|g| !g.busy() && !g.loading());
    assert_eq!(paths(g.changes(false)), ["sub/a.txt", "new.txt"]);

    let nap = ["-c", "alias.nap=!sleep 5", "nap"];
    let started = std::time::Instant::now();
    let error = command_within("git", &dir, &nap, Some(Duration::from_millis(300)), &[]).unwrap_err();
    assert!(error.contains("did not finish") && started.elapsed() < Duration::from_secs(4), "{error}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn marks_follow_the_buffer_queued_stages_all_land_and_outside_changes_are_seen() {
    let dir = std::env::temp_dir().join(format!("halo-git-live-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| exec(&dir, args).unwrap();
    git(&["init", "-q", "-b", "trunk"]);
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "t"]);
    let file = dir.join("a.txt");
    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), "one\ntwo\nthree\n").unwrap();
    }
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "init"]);
    let ctx = egui::Context::default();
    let mut g = Git::new();
    g.set_roots(vec![dir.clone()], &ctx);
    g.wait(|g| !g.loading() && g.top().is_some());

    let mut text = Rope::from_str("one\ntwo\nthree\n");
    g.wait(|g| g.line_changes(&file, &text).is_some());
    assert!(g.line_changes(&file, &text).unwrap().is_empty());
    text.insert(4, "new\n");
    assert_eq!(*g.line_changes(&file, &text).unwrap(), [(1, LineChange::Added, false)], "marks change in the frame of the edit, before a save");
    text.remove(8..12);
    assert_eq!(*g.line_changes(&file, &text).unwrap(), [(1, LineChange::Modified, false)]);
    let fresh = Rope::from_str("x\n");
    g.wait(|g| g.line_changes(&dir.join("untracked.txt"), &fresh).is_some_and(|c| c.is_empty()));

    for name in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(dir.join(name), "one\nnew\nthree\n").unwrap();
    }
    g.refresh(&ctx);
    g.wait(|g| !g.loading() && g.changes(false).len() == 3);
    for name in ["a.txt", "b.txt", "c.txt"] {
        g.stage(&[name.into()]);
    }
    assert_eq!((g.changes(true).len(), g.changes(false).len()), (3, 0));
    g.wait(|g| !g.busy() && !g.loading());
    assert_eq!((g.changes(true).len(), g.changes(false).len()), (3, 0));
    g.wait(|g| *g.line_changes(&file, &text).unwrap() == [(1, LineChange::Modified, true)]);
    g.commit("all three");
    assert!(g.changes(true).is_empty(), "the rows leave before git answers");
    g.wait(|g| !g.busy() && !g.loading());
    assert_eq!((g.error(), g.log()[0].subject.as_str()), (None, "all three"));
    g.wait(|g| g.line_changes(&file, &text).unwrap().is_empty());

    std::fs::write(dir.join("b.txt"), "again\n").unwrap();
    g.refresh(&ctx);
    g.wait(|g| !g.loading() && g.changes(false).len() == 1);
    std::fs::write(dir.join(".git/hooks/pre-commit"), "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(dir.join(".git/hooks/pre-commit"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    g.commit("refused");
    g.wait(|g| !g.busy() && !g.loading());
    assert_eq!(g.changes(true).len() + g.changes(false).len(), 1, "a refused commit brings the rows back");

    g.watch(Some(Duration::from_millis(200)), &ctx);
    std::thread::sleep(Duration::from_millis(2500));
    g.poll();
    g.take_outside();
    std::fs::write(dir.join("outside.txt"), "x").unwrap();
    g.wait(|g| g.changes(false).iter().any(|c| c.path == "outside.txt"));
    assert!(g.take_outside());
    drop(g);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pages_the_commit_log() {
    let dir = std::env::temp_dir().join(format!("halo-git-page-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| exec(&dir, args).unwrap();
    git(&["init", "-q", "-b", "trunk"]);
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "t"]);
    for n in 0..25 {
        git(&["commit", "-q", "--allow-empty", "-m", &format!("c{n}")]);
    }
    let subjects = |log: &[Commit]| log.iter().map(|c| c.subject.clone()).collect::<Vec<_>>();
    let names = |range: std::ops::Range<usize>| range.rev().map(|n| format!("c{n}")).collect::<Vec<_>>();
    let status = load_status(&dir, None, false, LOG_FIRST, &|_| {}).unwrap();
    assert_eq!((subjects(&status.log), status.more), (names(15..25), true));
    let next = log_page(&dir, false, LOG_FIRST, LOG_PAGE);
    assert_eq!(subjects(&next), names(0..15));

    let mut g = Git::new();
    (g.status, g.page, g.paging) = (Some(status), 5, true);
    g.tx.send(Msg::Page(4, next.clone())).unwrap();
    g.poll();
    assert_eq!((g.log().len(), g.paging), (10, true));
    g.tx.send(Msg::Page(5, next)).unwrap();
    g.poll();
    assert_eq!((subjects(g.log()), g.paging), (names(0..25), false));
    assert!(!g.status.as_ref().unwrap().more && g.log().iter().all(|c| c.col == 0 && c.through.is_empty()));
    g.select(None, &egui::Context::default());
    assert!(g.log().is_empty() && g.page == 6);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn lays_out_lanes_and_parses_commit_files() {
    let text = "a|c|me|now|HEAD -> main|local\nb|c|you|now|origin/main|remote\ne|c f|me|now||merge\nf|d|me|now||side\nc|d|me|now||base\nd||me|now||root\n--all||me|now||no hash\n";
    let log = parse_log(&text.replace('|', "\0"));
    assert_eq!(log.len(), 6);
    let lanes = |i: usize| (log[i].col, log[i].up.clone(), log[i].through.clone(), log[i].down.clone());
    assert_eq!(log[0].refs, "HEAD -> main");
    assert_eq!(log[5].subject, "root");
    assert_eq!(lanes(0), (0, vec![], vec![], vec![0]));
    assert_eq!(lanes(1), (1, vec![], vec![0], vec![0]));
    assert_eq!(lanes(2), (1, vec![], vec![0], vec![0, 1]));
    assert_eq!(lanes(3), (1, vec![1], vec![0], vec![1]));
    assert_eq!(lanes(4), (0, vec![0], vec![1], vec![1]));
    assert_eq!(lanes(5), (1, vec![1], vec![], vec![]));

    let json = r#"[{"headRefName":"fix","isDraft":false,"mergeable":"CONFLICTING","number":7,"reviewDecision":"","title":"Fix it"}]"#;
    let prs: Vec<Pr> = serde_json::from_str(json).unwrap();
    assert_eq!((prs[0].number, prs[0].head_ref_name.as_str(), prs[0].mergeable.as_str()), (7, "fix", "CONFLICTING"));

    let files = parse_name_status("M\0src/a.rs\0A\0new.txt\0R100\0old.rs\0b.rs\0D\0gone.rs\0");
    let expect = [("src/a.rs", FileState::Modified), ("new.txt", FileState::Added), ("b.rs", FileState::Modified), ("gone.rs", FileState::Deleted)];
    assert_eq!(files, expect.map(|(path, state)| Change { path: path.into(), state }));
}

#[test]
fn marks_incoming_and_outgoing_commits() {
    assert_eq!(parse_sides("<a\n>b\n\nc\n<\n"), HashMap::from([("a".into(), false), ("b".into(), true)]));
    let base = std::env::temp_dir().join(format!("halo-git-sides-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (dir, remote) = (base.join("work"), base.join("remote.git"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&remote).unwrap();
    exec(&remote, &["init", "-q", "--bare"]).unwrap();
    let git = |args: &[&str]| exec(&dir, args).unwrap();
    git(&["init", "-q", "-b", "trunk"]);
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "t"]);
    git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    git(&["commit", "-q", "--allow-empty", "-m", "base"]);
    assert!(load_status(&dir, None, false, 10, &|_| {}).unwrap().unsynced.is_empty());
    git(&["push", "-q", "-u", "origin", "trunk"]);
    git(&["commit", "-q", "--allow-empty", "-m", "remote only"]);
    git(&["push", "-q"]);
    git(&["reset", "-q", "--hard", "HEAD~1"]);
    git(&["commit", "-q", "--allow-empty", "-m", "local only"]);
    let status = load_status(&dir, None, false, 10, &|_| {}).unwrap();
    assert_eq!(status.tracking, Some((1, 1)));
    let side = |subject: &str| status.log.iter().find(|c| c.subject == subject).and_then(|c| status.unsynced.get(&c.hash).copied());
    assert_eq!((side("remote only"), side("local only"), side("base")), (Some(true), Some(false), None));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_mixed_discard_restores_tracked_files_and_takes_names_literally() {
    let dir = std::env::temp_dir().join(format!("halo-git-mixed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |args: &[&str]| exec(&dir, args).unwrap();
    run(&["init", "-q", "-b", "trunk"]);
    run(&["config", "user.email", "t@example.com"]);
    run(&["config", "user.name", "t"]);
    run(&["config", "core.autocrlf", "false"]);
    let many: Vec<String> = (0..250).map(|i| format!("m{i}.txt")).collect();
    for name in ["[id].txt", "i.txt", "caf\u{e9}.txt"].into_iter().chain(many.iter().map(String::as_str)) {
        std::fs::write(dir.join(name), "one").unwrap();
    }
    run(&["add", "."]);
    run(&["commit", "-q", "-m", "init"]);
    assert!(crate::search::list_files(&dir).contains(&"caf\u{e9}.txt".to_owned()));
    for name in ["[id].txt", "i.txt", "new.txt"].into_iter().chain(many.iter().map(String::as_str)) {
        std::fs::write(dir.join(name), "two").unwrap();
    }
    let ctx = egui::Context::default();
    let mut g = Git::new();
    g.set_roots(vec![dir.clone()], &ctx);
    g.wait(|g| g.changes(false).len() == 253);
    g.discard(&["[id].txt".into(), "new.txt".into()]);
    g.wait(|g| !g.busy() && !g.loading() && g.changes(false).len() == 251);
    assert_eq!(g.error(), None);
    assert_eq!(g.take_trashed().len(), 1);
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    assert_eq!((read("[id].txt").as_str(), read("i.txt").as_str(), dir.join("new.txt").exists()), ("one", "two", false));
    g.stage(&many);
    g.wait(|g| !g.busy() && !g.loading() && g.changes(true).len() == 250);
    g.unstage(&[]);
    g.wait(|g| !g.busy() && !g.loading() && g.changes(true).is_empty());
    g.discard(&[]);
    g.wait(|g| !g.busy() && !g.loading() && g.changes(false).is_empty());
    assert_eq!((g.error(), read("m249.txt").as_str()), (None, "one"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pushes_pulls_switches_and_discards() {
    let base = std::env::temp_dir().join(format!("halo-git-sync-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (dir, remote) = (base.join("work"), base.join("remote.git"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&remote).unwrap();
    exec(&remote, &["init", "-q", "--bare"]).unwrap();
    let git = |args: &[&str]| exec(&dir, args).unwrap();
    git(&["init", "-q", "-b", "trunk"]);
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "t"]);
    git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "init"]);

    let mut g = Git::new();
    g.set_roots(vec![dir.clone()], &egui::Context::default());
    g.wait(|g| g.branch() == Some("trunk"));
    assert_eq!(g.tracking(), None);
    g.push();
    g.wait(|g| g.tracking() == Some((0, 0)));

    git(&["commit", "-q", "--allow-empty", "-m", "second"]);
    g.sync();
    g.wait(|g| !g.busy() && g.tracking() == Some((0, 0)));
    assert_eq!(g.error(), None);
    assert_eq!(exec(&remote, &["log", "--format=%s", "trunk"]).unwrap(), "second\ninit\n");

    g.switch("feature", true);
    g.wait(|g| g.branch() == Some("feature") && !g.loading());
    assert_eq!(g.branches(), ["feature", "trunk"]);
    g.switch("trunk", false);
    g.wait(|g| g.branch() == Some("trunk"));

    std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
    g.refresh(&egui::Context::default());
    g.wait(|g| g.changes(false).len() == 1);
    g.diff("a.txt (changes)".into(), vec!["diff".into(), "--".into(), "a.txt".into()]);
    g.wait(|g| !g.texts.is_empty());
    let texts = g.take_texts();
    assert_eq!(texts[0].0, "a.txt (changes)");
    assert!(texts[0].1.contains("-one") && texts[0].1.contains("+changed"));
    g.discard(&["a.txt".into()]);
    g.wait(|g| !g.busy() && g.changes(false).is_empty());
    assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap().replace('\r', ""), "one\n");

    assert_eq!(g.log().iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["second", "init"]);
    assert!(g.log()[0].refs.contains("origin/trunk"));
    let first = g.log()[1].hash.clone();
    g.show(&first);
    g.wait(|g| g.files(&first).is_some());
    assert_eq!(g.files(&first).unwrap(), [Change { path: "a.txt".into(), state: FileState::Added }]);

    std::fs::write(dir.join("a.txt"), "stashed\n").unwrap();
    std::fs::write(dir.join("extra.txt"), "x").unwrap();
    g.refresh(&egui::Context::default());
    g.wait(|g| g.changes(false).len() == 2);
    g.stash(false);
    g.wait(|g| !g.busy() && g.changes(false).is_empty());
    g.stash(true);
    g.wait(|g| !g.busy() && g.changes(false).len() == 2);
    assert_eq!(g.error(), None);
    g.commit("everything");
    g.wait(|g| !g.busy() && g.changes(false).is_empty() && g.changes(true).is_empty());
    assert_eq!(exec(&dir, &["log", "-1", "--format=%s"]).unwrap(), "everything\n");
    git(&["reset", "-q", "HEAD~1"]);
    g.refresh(&egui::Context::default());
    g.wait(|g| g.changes(false).len() == 2);

    let nested = dir.join("libs").join("inner");
    std::fs::create_dir_all(&nested).unwrap();
    exec(&nested, &["init", "-q"]).unwrap();
    assert_eq!(find_repos(&dir), (vec![dir.clone(), nested.clone()], true));
    assert_eq!(find_repos(&base), (vec![dir.clone()], false));
    g.set_roots(vec![base.clone()], &egui::Context::default());
    g.wait(|g| g.branch() == Some("trunk") && g.repos().len() == 1);
    assert_eq!(g.root(), Some(dir.as_path()));
    g.set_roots(vec![nested.clone(), dir.clone()], &egui::Context::default());
    g.wait(|g| g.repos().len() == 2);
    assert_eq!(g.repos(), [nested.clone(), dir.clone()]);
    g.follow(Some(&dir.join("a.txt")), &egui::Context::default());
    assert_eq!(g.root(), Some(dir.as_path()));
    g.follow(Some(&nested.join("x.rs")), &egui::Context::default());
    assert_eq!(g.root(), Some(nested.as_path()));
    g.set_roots(vec![base.clone()], &egui::Context::default());
    g.wait(|g| g.branch() == Some("trunk") && g.repos().len() == 1);

    g.switch("missing", false);
    g.wait(|g| g.error().is_some());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn conflicted_files_are_not_committed_staged_or_discarded() {
    let dir = std::env::temp_dir().join(format!("halo-git-conflict-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| exec(&dir, args);
    for args in [&["init", "-q", "-b", "trunk"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "t"], &["config", "core.autocrlf", "false"]] {
        git(args).unwrap();
    }
    let write = |text: &str| std::fs::write(dir.join("a.txt"), text).unwrap();
    write("one\n");
    git(&["add", "."]).unwrap();
    git(&["commit", "-qm", "base"]).unwrap();
    git(&["checkout", "-qb", "side"]).unwrap();
    write("theirs\n");
    git(&["commit", "-qam", "theirs"]).unwrap();
    git(&["checkout", "-q", "trunk"]).unwrap();
    write("ours\n");
    git(&["commit", "-qam", "ours"]).unwrap();
    assert!(git(&["merge", "-q", "side"]).is_err());
    std::fs::write(dir.join("new.txt"), "x").unwrap();

    let mut g = Git::new();
    g.set_roots(vec![dir.clone()], &egui::Context::default());
    g.wait(|g| !g.loading() && g.changes(false).len() == 2);
    assert!(!g.commit("merge"));
    assert!(g.error().is_some_and(|e| e.contains("a.txt still has merge conflicts")));
    g.discard(&[]);
    assert!(g.error().is_some_and(|e| e.contains("nothing was discarded")));
    assert!(!g.busy() && dir.join("new.txt").exists());
    g.stage(&[]);
    g.wait(|g| !g.busy() && !g.loading() && g.changes(false).len() == 2);
    assert!(g.error().is_some_and(|e| e.contains("a.txt still has conflict markers")), "{:?}", g.error());
    assert!(git(&["status", "--porcelain"]).unwrap().contains("UU a.txt"));
    write("both\n");
    g.stage(&["a.txt".to_owned()]);
    g.wait(|g| !g.busy() && !g.loading() && g.changes(true).len() == 1);
    assert_eq!(g.error(), None);
    assert!(g.commit("merge"));
    g.wait(|g| !g.busy() && !g.loading() && g.changes(true).is_empty());
    assert_eq!(git(&["show", "HEAD:a.txt"]).unwrap(), "both\n");
    let _ = std::fs::remove_dir_all(&dir);
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn repo(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("halo-git-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    start_repo(&dir);
    dir
}

fn start_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    for args in [&["init", "-q", "-b", "trunk"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "t"], &["config", "core.autocrlf", "false"]] {
        exec(dir, args).unwrap();
    }
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    exec(dir, &["add", "."]).unwrap();
    exec(dir, &["commit", "-qm", "init"]).unwrap();
}

fn opened(roots: Vec<PathBuf>) -> Git {
    let mut g = Git::new();
    g.set_roots(roots, &egui::Context::default());
    g.wait(|g| !g.loading() && g.top().is_some() && g.folder_repo.is_some());
    g
}

fn rows(g: &Git, staged: bool) -> Vec<&str> {
    g.changes(staged).iter().map(|c| c.path.as_str()).collect()
}

#[test]
fn reading_commands_ignore_display_settings_and_others_are_left_alone() {
    let args = |list: &[&str]| plain(&words(list)).map(|all| all[PLAIN.len()..].join(" "));
    assert_eq!(args(&["-C", "/r", "show", "--format=", "abc"]).as_deref(), Some("-C /r show --no-ext-diff --format= abc"));
    assert_eq!(args(&["--literal-pathspecs", "-c", "a=b", "log", "-n", "1"]).as_deref(), Some("--literal-pathspecs -c a=b log --no-ext-diff -n 1"));
    assert_eq!(args(&["stash", "show", "--patch", "abc"]).as_deref(), Some("stash show --no-ext-diff --patch abc"));
    assert_eq!(args(&["stash", "list"]).as_deref(), Some("stash list"));
    assert_eq!(args(&["rev-parse", "HEAD"]).as_deref(), Some("rev-parse HEAD"));
    for other in [&["commit", "-m", "log"][..], &["stash", "push"], &["stash"], &["pull"], &["-c"], &[]] {
        assert_eq!(args(other), None, "{other:?}");
    }
    assert!(PLAIN.contains(&"log.showSignature=false"));

    let value = |all: &[(String, String)], name: &str| all.iter().find(|v| v.0 == name).map(|v| v.1.clone());
    let all = surroundings(true, &[("GIT_INDEX_FILE", "x")], Some("USER/u".into()));
    assert_eq!(value(&all, "WSLENV").as_deref(), Some("USER/u:GIT_TERMINAL_PROMPT:SSH_ASKPASS_REQUIRE:LANGUAGE:GIT_INDEX_FILE"));
    assert_eq!((value(&all, "LANGUAGE").as_deref(), value(&all, "SSH_ASKPASS_REQUIRE").as_deref()), (Some("C"), Some("force")));
    let all = surroundings(false, &[], None);
    assert_eq!((value(&all, "LANGUAGE"), value(&all, "WSLENV").as_deref()), (None, Some("GIT_TERMINAL_PROMPT:SSH_ASKPASS_REQUIRE")));

    let dir = repo("display");
    for (key, text) in [("color.ui", "always"), ("color.diff", "always"), ("diff.external", "echo"), ("diff.noprefix", "true"), ("log.showSignature", "true")] {
        exec(&dir, &["config", key, text]).unwrap();
    }
    std::fs::write(dir.join("a.txt"), "two\n").unwrap();
    for text in [exec(&dir, &["diff"]).unwrap(), crate::history::diff_text(&dir, &words(&["diff", "HEAD"])).unwrap()] {
        assert!(text.starts_with("diff --git a/a.txt b/a.txt\n") && text.contains("\n+two"), "{text}");
    }
    assert!(!exec(&dir, &["log", "-p"]).unwrap().contains('\u{1b}'));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn control_characters_in_an_author_name_stay_in_the_name() {
    let dir = repo("author");
    let odd = "Eve\x1fnow\x1ftag: v9\x1ffake";
    exec(&dir, &["commit", "-q", "--allow-empty", "-m", "real\x1fsubject", "--author", &format!("{odd} <e@example.com>")]).unwrap();
    let log = log_page(&dir, false, 0, 10);
    assert_eq!((log.len(), log[0].author.as_str(), log[0].refs.as_str(), log[0].subject.as_str()), (2, odd, "HEAD -> trunk", "real\x1fsubject"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_failed_pull_names_the_conflict_or_the_missing_setting() {
    let base = std::env::temp_dir().join(format!("halo-git-pull-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (ours, theirs) = (base.join("ours"), base.join("theirs"));
    start_repo(&theirs);
    exec(&base, &["clone", "-q", "--", theirs.to_str().unwrap(), "ours"]).unwrap();
    for (dir, text) in [(&theirs, "theirs\n"), (&ours, "ours\n")] {
        for args in [["config", "user.email", "t@example.com"], ["config", "user.name", "t"], ["config", "core.autocrlf", "false"]] {
            exec(dir, &args).unwrap();
        }
        std::fs::write(dir.join("a.txt"), text).unwrap();
        exec(dir, &["commit", "-qam", text]).unwrap();
    }
    exec(&ours, &["config", "pull.rebase", "false"]).unwrap();
    let error = exec(&ours, &["pull"]).unwrap_err();
    assert!(error.contains("CONFLICT") && error.contains("a.txt") && !error.contains("->"), "{error}");
    exec(&ours, &["merge", "--abort"]).unwrap();
    let hints = "hint:   git config pull.rebase false\nhint:   git config pull.ff only\nfatal: x";
    for (pull, same) in [(true, false), (false, true)] {
        assert_eq!(reason(pull, "", hints) == hints, same);
    }
    assert!(DIVERGED.contains("pull.rebase false") && DIVERGED.contains("pull.rebase true"));
    let progress = "From /r\n   1..2  trunk -> origin/trunk\n ! [rejected] v1 -> v1  (would clobber existing tag)\n";
    assert_eq!(reason(true, "", progress), "! [rejected] v1 -> v1  (would clobber existing tag)");
    assert_eq!(reason(true, "Updating 1..2", "From /r\n * branch trunk -> FETCH_HEAD\nerror: local changes"), "error: local changes");
    assert!(reason(false, "", "ssh_askpass: exec(x): No such file\nHost key verification failed.").starts_with(ASKED));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn unstaging_keeps_conflicts_and_takes_both_sides_of_a_rename() {
    let dir = repo("unstage");
    let git = |args: &[&str]| exec(&dir, args);
    std::fs::write(dir.join("old.txt"), "some text\nthat is kept\n").unwrap();
    git(&["add", "."]).unwrap();
    git(&["commit", "-qm", "more"]).unwrap();
    git(&["mv", "old.txt", "new.txt"]).unwrap();
    let mut g = opened(vec![dir.clone()]);
    assert_eq!(rows(&g, true), ["new.txt"]);
    g.unstage(&["new.txt".into()]);
    g.wait(|g| !g.busy() && !g.loading());
    assert_eq!((rows(&g, true), g.error()), (vec![], None));
    assert!(git(&["diff", "--cached", "--name-only"]).unwrap().is_empty());
    git(&["reset", "-q", "--hard"]).unwrap();
    std::fs::remove_file(dir.join("new.txt")).unwrap();

    for (branch, text) in [("side", "theirs\n"), ("trunk", "ours\n")] {
        git(&["switch", "-q", if branch == "side" { "-c" } else { "--" }, branch]).unwrap();
        std::fs::write(dir.join("a.txt"), text).unwrap();
        std::fs::write(dir.join(format!("{branch}.txt")), text).unwrap();
        git(&["add", "."]).unwrap();
        git(&["commit", "-qm", text]).unwrap();
    }
    assert!(git(&["merge", "-q", "side"]).is_err());
    g.refresh(&egui::Context::default());
    g.wait(|g| !g.loading() && g.changes(false).iter().any(|c| c.state == FileState::Conflicted));
    assert_eq!(rows(&g, true), ["side.txt"]);
    g.unstage(&[]);
    g.wait(|g| !g.busy() && !g.loading());
    assert!(git(&["status", "--porcelain"]).unwrap().contains("UU a.txt"));
    assert_eq!(rows(&g, true), Vec::<&str>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn new_folders_list_their_files_and_respect_a_hidden_untracked_setting() {
    let dir = repo("listing");
    for file in ["new/a.rs", "new/deep/b.rs", "target/debug/x"] {
        std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
        std::fs::write(dir.join(file), "x").unwrap();
    }
    std::fs::write(dir.join(".git/info/exclude"), "target/\n").unwrap();
    let mut g = opened(vec![dir.clone()]);
    assert_eq!(rows(&g, false), ["new/a.rs", "new/deep/b.rs"]);
    assert_eq!(g.state(&dir.join("target/debug/x")), Some(FileState::Ignored));
    assert_eq!(g.status.as_ref().unwrap().files.len(), 3);
    g.stage(&["new/a.rs".into()]);
    g.wait(|g| !g.busy() && !g.loading());
    assert_eq!((rows(&g, true), rows(&g, false)), (vec!["new/a.rs"], vec!["new/deep/b.rs"]));
    g.unstage(&[]);
    g.wait(|g| !g.busy() && !g.loading() && g.changes(false).len() == 2);
    g.discard(&[]);
    g.wait(|g| !g.busy() && !g.loading() && g.changes(false).is_empty());
    assert!(!dir.join("new").exists() && dir.join("target").exists());
    exec(&dir, &["config", "status.showUntrackedFiles", "no"]).unwrap();
    std::fs::write(dir.join("hidden.txt"), "x").unwrap();
    g.refresh(&egui::Context::default());
    g.wait(|g| !g.loading());
    assert_eq!(rows(&g, false), Vec::<&str>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn publishes_to_the_only_remote_and_never_reads_a_branch_as_an_option() {
    let (dir, remote) = (repo("publish"), repo("publish-remote"));
    exec(&remote, &["config", "receive.denyCurrentBranch", "ignore"]).unwrap();
    exec(&dir, &["remote", "add", "upstream", remote.to_str().unwrap()]).unwrap();
    exec(&dir, &["switch", "-q", "-c", "work"]).unwrap();
    let mut g = opened(vec![dir.clone()]);
    g.push();
    g.wait(|g| !g.busy() && !g.loading() && g.tracking().is_some());
    assert_eq!(g.error(), None);
    assert_eq!(default_remote(["b", "origin"].into_iter()), Some("origin"));
    let before = exec(&dir, &["rev-parse", "trunk"]).unwrap();
    exec(&dir, &["commit", "-q", "--allow-empty", "-m", "ahead"]).unwrap();
    g.switch("-Ctrunk", false);
    g.wait(|g| !g.busy() && !g.loading());
    assert!(g.error().is_some() && g.failure().is_some());
    assert_eq!((exec(&dir, &["rev-parse", "trunk"]).unwrap(), g.branch()), (before, Some("work")));
    g.switch("trunk", false);
    g.wait(|g| !g.busy() && g.branch() == Some("trunk"));
    assert!(g.failure().is_none());
    [dir, remote].iter().for_each(|d| drop(std::fs::remove_dir_all(d)));
}

#[test]
fn discards_a_moved_submodule_and_reports_one_with_its_own_changes() {
    let (dir, source) = (repo("submodule"), repo("submodule-source"));
    let git = |args: &[&str]| exec(&dir, args).unwrap();
    git(&["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", "--", source.to_str().unwrap(), "lib"]);
    git(&["commit", "-qm", "add lib"]);
    let lib = dir.join("lib");
    for args in [&["config", "user.email", "t@example.com"][..], &["config", "user.name", "t"], &["commit", "-q", "--allow-empty", "-m", "moved"]] {
        exec(&lib, args).unwrap();
    }
    let mut g = opened(vec![dir.clone()]);
    g.wait(|g| g.changes(false).len() == 1);
    g.discard(&[]);
    g.wait(|g| !g.busy() && !g.loading() && g.changes(false).is_empty());
    assert_eq!(g.error(), None);
    std::fs::write(lib.join("a.txt"), "edited\n").unwrap();
    g.refresh(&egui::Context::default());
    g.wait(|g| !g.loading() && g.changes(false).len() == 1);
    g.discard(&["lib".into()]);
    g.wait(|g| !g.busy() && !g.loading());
    assert!(g.error().is_some_and(|e| e.contains("lib has changes of its own")), "{:?}", g.error());
    assert_eq!(std::fs::read_to_string(lib.join("a.txt")).unwrap(), "edited\n");
    [dir, source].iter().for_each(|d| drop(std::fs::remove_dir_all(d)));
}

#[test]
fn a_late_file_list_does_not_replace_the_newest_click() {
    let dir = repo("clicks");
    let mut g = opened(vec![dir.clone()]);
    g.showing = "b".into();
    for hash in ["b", "a"] {
        g.tx.send(Msg::Files(hash.into(), vec![])).unwrap();
    }
    g.poll();
    assert!(g.files("b").is_some() && g.files("a").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn every_open_repository_has_file_states() {
    let (one, two) = (repo("states-one"), repo("states-two"));
    for dir in [&one, &two] {
        std::fs::write(dir.join("a.txt"), "changed\n").unwrap();
        std::fs::write(dir.join("new.txt"), "x").unwrap();
    }
    let mut g = opened(vec![one.clone(), two.clone()]);
    g.wait(|g| g.state(&two.join("a.txt")).is_some());
    for dir in [&one, &two] {
        assert_eq!((g.state(&dir.join("a.txt")), g.state(&dir.join("new.txt")), g.state(dir)), (Some(FileState::Modified), Some(FileState::Added), Some(FileState::Modified)));
        assert_eq!(g.state(&dir.join("none")), None);
    }
    g.follow(Some(&two.join("a.txt")), &egui::Context::default());
    assert_eq!(g.state(&one.join("a.txt")), Some(FileState::Modified), "colors stay while the other repository loads");
    g.set_roots(vec![two.clone()], &egui::Context::default());
    assert_eq!(g.state(&one.join("a.txt")), None);
    [one, two].iter().for_each(|d| drop(std::fs::remove_dir_all(d)));
}

#[test]
fn a_folder_inside_another_repository_can_be_initialized() {
    let dir = repo("parent");
    let sub = dir.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let mut g = Git::new();
    g.set_roots(vec![sub.clone()], &egui::Context::default());
    g.wait(|g| !g.loading() && g.parent_repo().is_some() && g.can_init());
    assert!(g.top().is_none());
    g.init();
    g.wait(|g| !g.busy() && !g.loading() && g.top().is_some());
    assert!(sub.join(".git").is_dir() && !g.can_init());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn finds_the_folder_that_a_program_runs_from() {
    let dir = std::env::temp_dir().join(format!("halo-path-{}", std::process::id()));
    let (a, b, c) = (dir.join("a"), dir.join("b"), dir.join("c"));
    [&a, &b, &c].iter().for_each(|d| std::fs::create_dir_all(d).unwrap());
    [&b, &c].iter().for_each(|d| std::fs::write(d.join("git"), "").unwrap());
    let path = std::env::join_paths([&a, &b, &c]).unwrap();
    assert_eq!(first_with(&path, "git"), Some(b));
    assert_eq!(first_with(&path, "none"), None);
    let _ = std::fs::remove_dir_all(&dir);
}
