use crate::settings::{Settings, Watcher};
use crate::tasks::{Outcome, Tasks};
use crate::terminal::BottomPanel;
use crate::ui;
use crate::workspace::Workspace;
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Default)]
struct Slot {
    running: bool,
    pending: Option<PathBuf>,
}

impl Slot {
    fn hit(&mut self, file: PathBuf) -> Option<PathBuf> {
        if self.running {
            self.pending = Some(file);
            return None;
        }
        self.running = true;
        Some(file)
    }

    fn finish(&mut self) -> Option<PathBuf> {
        let next = self.pending.take();
        self.running = next.is_some();
        next
    }
}

fn labels<'a>(list: &'a [Watcher], relative: &str, trusted: bool) -> Vec<&'a str> {
    let mut found: Vec<&str> = vec![];
    for w in list.iter().filter(|w| trusted && w.enabled && !w.task.is_empty() && crate::glob::glob_match(&w.pattern, relative)) {
        if !found.contains(&w.task.as_str()) {
            found.push(&w.task);
        }
    }
    found
}

#[derive(Default)]
pub struct Watchers {
    slots: HashMap<String, Slot>,
    live: Vec<(String, Receiver<Outcome>)>,
    missing: HashSet<String>,
}

impl Watchers {
    fn report(&mut self, label: &str, known: bool) -> bool {
        if known {
            self.missing.remove(label);
            return true;
        }
        if self.missing.insert(label.to_owned()) {
            ui::notify(format!("The file watcher names the task '{label}', which does not exist."));
        }
        false
    }

    pub fn update(
        &mut self,
        saved: &[PathBuf],
        settings: &Settings,
        workspace: &Workspace,
        tasks: &mut Tasks,
        bottom: &mut BottomPanel,
        ctx: &egui::Context,
    ) {
        if saved.is_empty() && self.live.is_empty() {
            return;
        }
        let mut starts = vec![];
        let mut done = vec![];
        self.live.retain(|(label, rx)| match rx.try_recv() {
            Err(TryRecvError::Empty) => true,
            _ => {
                done.push(label.clone());
                false
            }
        });
        for label in done {
            if let Some(file) = self.slots.get_mut(&label).and_then(Slot::finish) {
                starts.push((label, file));
            }
        }
        let mut refreshed = false;
        for file in saved {
            let Some(root) = workspace.owner_path(file) else { continue };
            let Ok(rest) = file.strip_prefix(&root) else { continue };
            let relative = rest.to_string_lossy().replace('\\', "/");
            let found = labels(&settings.of(Some(file)).watchers, &relative, crate::trust::trusted(&root));
            if found.is_empty() {
                continue;
            }
            if !std::mem::replace(&mut refreshed, true) {
                tasks.refresh(workspace, settings);
            }
            for label in found {
                if !self.report(label, tasks.knows(label)) {
                    continue;
                }
                if let Some(file) = self.slots.entry(label.to_owned()).or_default().hit(file.clone()) {
                    starts.push((label.to_owned(), file));
                }
            }
        }
        for (label, file) in starts {
            match tasks.run_quiet(&label, workspace, file, settings, bottom, ctx) {
                Ok(rx) => self.live.push((label, rx)),
                Err(error) => {
                    self.slots.remove(&label);
                    ui::notify(error);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn watcher(pattern: &str, task: &str, enabled: bool) -> Watcher {
        Watcher { pattern: pattern.into(), task: task.into(), enabled }
    }

    #[test]
    fn patterns_match_relative_paths_and_skip_disabled_watchers() {
        let list = [watcher("src/**/*.rs", "check", true), watcher("*.md", "docs", true), watcher("**/*.rs", "check", true), watcher("src/*", "off", false)];
        assert_eq!(labels(&list, "src/a/b.rs", true), ["check"]);
        assert_eq!(labels(&list, "README.md", true), ["docs"]);
        assert!(labels(&list, "docs/README.md", true).is_empty());
        assert!(labels(&list, "src/a.rs", true).contains(&"check"));
        assert!(!labels(&list, "src/a.rs", true).contains(&"off"));
    }

    #[test]
    fn an_untrusted_folder_runs_nothing() {
        let list = [watcher("**", "check", true)];
        assert!(labels(&list, "a.rs", false).is_empty());
        assert_eq!(labels(&list, "a.rs", true), ["check"]);
    }

    #[test]
    fn saves_during_a_run_coalesce_into_one_more_run() {
        let mut slot = Slot::default();
        assert_eq!(slot.hit("a".into()), Some("a".into()));
        assert_eq!(slot.hit("b".into()), None);
        assert_eq!(slot.hit("c".into()), None);
        assert_eq!(slot.finish(), Some("c".into()));
        assert_eq!(slot.hit("d".into()), None);
        assert_eq!(slot.finish(), Some("d".into()));
        assert_eq!(slot.finish(), None);
        assert_eq!(slot.hit("e".into()), Some("e".into()));
    }

    #[test]
    fn an_unknown_task_is_reported_once() {
        let mut watchers = Watchers::default();
        assert!(!watchers.report("nope", false));
        assert!(watchers.missing.contains("nope"));
        assert!(!watchers.report("nope", false));
        assert_eq!(watchers.missing.len(), 1);
        assert!(watchers.report("nope", true));
        assert!(watchers.missing.is_empty());
    }

    #[test]
    fn a_save_runs_the_task_and_its_problems_are_parsed() {
        let dir = std::env::temp_dir().join(format!("halo-watchers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        let script = if cfg!(windows) { "echo src/a.rs:3:4: error: boom" } else { "echo 'src/a.rs:3:4: error: boom'" };
        let tasks_json = json!({"version": "2.0.0", "tasks": [{"label": "check", "type": "shell", "command": script,
            "problemMatcher": {"owner": "w", "fileLocation": ["relative", "${workspaceFolder}"],
                "pattern": {"regexp": r"^(\S+):(\d+):(\d+): (\w+): (.*)$", "file": 1, "line": 2, "column": 3, "severity": 4, "message": 5}}}]});
        std::fs::write(crate::tasks::tasks_path(&dir), tasks_json.to_string()).unwrap();
        let settings = Settings { watchers: vec![watcher("src/**/*.rs", "check", true), watcher("src/**/*.rs", "ghost", true)], ..Settings::default() };
        let (ctx, workspace) = (egui::Context::default(), Workspace::single(dir.clone()));
        let (mut tasks, mut bottom, mut watchers) = (Tasks::default(), BottomPanel::new(), Watchers::default());
        watchers.update(&[dir.join("src").join("a.rs"), dir.join("notes.txt")], &settings, &workspace, &mut tasks, &mut bottom, &ctx);
        assert_eq!(tasks.running_count(), 1);
        assert!(watchers.missing.contains("ghost"));
        let started = std::time::Instant::now();
        while !(watchers.live.is_empty() && tasks.running_count() == 0) {
            tasks.poll(&mut bottom, &ctx);
            watchers.update(&[], &settings, &workspace, &mut tasks, &mut bottom, &ctx);
            assert!(started.elapsed().as_secs() < 60, "the watcher task did not finish");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert_eq!(tasks.counts(), (1, 0));
        assert_eq!(tasks.files()[0].0, dir.join("src").join("a.rs"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
