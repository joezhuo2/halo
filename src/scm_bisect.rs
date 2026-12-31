use super::{Scm, buttons, compare::matching};
use crate::bisect::{self, Bisect, Mark, Plan, Stage, State, Vote};
use crate::command::{Command, GitCommand as Op};
use crate::git::Git;
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::{self, Align2, FontId, Frame, Id, Margin, RichText, ScrollArea, Sense, Ui, pos2, vec2};
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    top: Option<PathBuf>,
    good: String,
    bad: String,
    command: String,
    picking: usize,
    focus: usize,
    run: Option<Bisect>,
}

fn show_commit(hash: &str, subject: &str) -> Command {
    let args = ["show", "--format=", "--diff-merges=first-parent", hash].map(str::to_owned).to_vec();
    Command::OpenDiff(format!("{subject} ({})", hash.get(..8).unwrap_or(hash)), args)
}

fn heading(run: &Bisect) -> (&'static str, String) {
    let state = &run.state;
    let commits = |n: usize| if n == 1 { "1 commit".to_owned() } else { format!("{n} commits") };
    let left = || match state.left {
        0 => "Checking the ends".to_owned(),
        n => format!("{} left, about {} more {}", commits(n), state.steps(), if state.steps() == 1 { "step" } else { "steps" }),
    };
    match &state.stage {
        _ if run.stopping && state.running() => ("Stopping the bisect", String::new()),
        Stage::Preparing => ("Preparing the next commit", String::new()),
        Stage::Testing => ("Testing a commit", left()),
        Stage::Waiting => ("Is this commit good or bad?", left()),
        Stage::Found => ("First bad commit", String::new()),
        Stage::Unsure => ("No single answer", format!("It is one of the {} marked suspect in the graph.", commits(state.suspects.len()))),
        Stage::Cancelled => ("Bisect stopped", String::new()),
        Stage::Failed(_) => ("Bisect failed", String::new()),
    }
}

impl Scm {
    pub(super) fn bisect_state(&self, git: &Git) -> Option<&State> {
        self.bisect.run.as_ref().filter(|run| git.top() == Some(run.top.as_path())).map(|run| &run.state)
    }

    pub(super) fn bisect_start(&mut self, op: Op, target: Option<String>, git: &mut Git) -> bool {
        if !matches!(op, Op::Bisect | Op::BisectGood | Op::BisectBad | Op::BisectSkip | Op::BisectStop) {
            return false;
        }
        let panel = &mut self.bisect;
        if let Some(run) = panel.run.as_mut() {
            run.poll();
            if run.state.running() {
                match op {
                    Op::BisectStop => run.cancel(),
                    Op::Bisect => ui::notify_info("A bisect is already running. Stop it to start another."),
                    _ if !run.command.is_empty() => ui::notify_info("The test command marks the commits of this bisect."),
                    _ if target.is_some_and(|t| run.state.current.as_ref().is_none_or(|c| c.hash != t)) => {
                        ui::notify_info("Only the commit that is checked out for the bisect can be marked.");
                    }
                    _ => run.vote(match op {
                        Op::BisectGood => Vote::Good,
                        Op::BisectBad => Vote::Bad,
                        _ => Vote::Skip,
                    }),
                }
                return true;
            }
        }
        if matches!(op, Op::BisectSkip | Op::BisectStop) {
            panel.run = None;
            ui::notify_info("No bisect is running.");
            return true;
        }
        let Some(top) = git.top().map(Path::to_path_buf) else {
            git.set_error("Open a Git repository to use this command.".into());
            return true;
        };
        if panel.top.as_ref() != Some(&top) {
            (panel.good, panel.bad, panel.command) = (String::new(), String::new(), bisect::last_command(&top));
            panel.top = Some(top);
        }
        if panel.bad.is_empty() {
            panel.bad = "HEAD".into();
        }
        (panel.picking, panel.focus) = (0, 0);
        match (op, target) {
            (Op::BisectGood, Some(target)) => (panel.good, panel.picking, panel.focus) = (target, 1, 2),
            (Op::BisectBad, Some(target)) => panel.bad = target,
            _ => {}
        }
        panel.open = true;
        true
    }

    pub(super) fn bisect_dialog(&mut self, ui: &Ui, theme: &Theme, git: &Git) {
        let panel = &mut self.bisect;
        if !panel.open {
            return;
        }
        if git.top() != panel.top.as_deref() {
            panel.open = false;
            return;
        }
        let log = git.log();
        let mut choice = None;
        let modal = ui::modal(ui.ctx(), "scm_bisect", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(440.0);
            ui.heading("Find the commit that broke it");
            ui.label("Halo checks out commits in a temporary worktree. Your files and branch stay as they are.");
            let mut picked = None;
            let fields = [("Good commit (it worked)", "Commit, tag or branch"), ("Bad commit (it is broken)", "Commit, tag or branch"),
                ("Test command (empty: mark each commit by hand)", "cargo test parser")];
            for (i, (label, hint)) in fields.into_iter().enumerate() {
                let text = match i {
                    0 => &mut panel.good,
                    1 => &mut panel.bad,
                    _ => &mut panel.command,
                };
                ui.add_space(8.0);
                let subject = log.iter().find(|c| i < 2 && c.hash == *text).map_or(String::new(), |c| format!(": {}", c.subject));
                ui.add(egui::Label::new(RichText::new(format!("{label}{subject}")).size(ui::NOTE).color(theme.text_dim)).truncate());
                let id = Id::new(("scm_bisect_field", i));
                let field = ui.add(egui::TextEdit::singleline(text).id(id).hint_text(hint).margin(ui::FIELD).desired_width(f32::INFINITY));
                if i == panel.focus && ui.memory(|m| m.focused().is_none()) {
                    field.request_focus();
                }
                if field.has_focus() {
                    panel.focus = i;
                    panel.picking = if i < 2 { i } else { panel.picking };
                }
                if i != 1 {
                    continue;
                }
                let query = if panel.picking == 0 { panel.good.clone() } else { panel.bad.clone() };
                let commits = log.iter().map(|c| (c.hash.clone(), format!("{}  {}", c.hash.get(..8).unwrap_or(&c.hash), c.subject)));
                let items: Vec<(String, String)> = git.branches().iter().map(|b| (b.clone(), b.clone())).chain(commits).collect();
                let exact = query == "HEAD" || items.iter().any(|(value, _)| *value == query);
                let shown = matching(&items, if exact { "" } else { &query });
                ui.add_space(8.0);
                let height = (ui.ctx().content_rect().height() - 320.0).clamp(60.0, 150.0);
                ScrollArea::vertical().id_salt("scm_bisect_commits").max_height(height).min_scrolled_height(height).auto_shrink(false).show(ui, |ui| {
                    if shown.is_empty() {
                        ui.weak("No commit here matches. Start looks the name up in Git.");
                    }
                    for (value, label) in shown {
                        if ui.add(egui::Button::selectable(*value == query, label.as_str()).truncate()).clicked() {
                            picked = Some(value.clone());
                        }
                    }
                });
            }
            if let Some(value) = picked {
                if panel.picking == 0 {
                    panel.good = value;
                } else {
                    panel.bad = value;
                }
                panel.focus = panel.picking + 1;
                panel.picking = 1;
                ui.memory_mut(|m| m.request_focus(Id::new(("scm_bisect_field", panel.focus))));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if keys.primary(ui, "Start", !panel.good.trim().is_empty() && !panel.bad.trim().is_empty()) {
                    choice = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(false);
                }
            });
        });
        match choice.or_else(|| modal.should_close().then_some(false)) {
            None => {}
            Some(false) => panel.open = false,
            Some(true) => {
                panel.open = false;
                let Some(top) = panel.top.clone() else { return };
                let command = panel.command.trim().to_owned();
                bisect::remember_command(&top, &command);
                let plan = Plan { top, good: panel.good.trim().to_owned(), bad: panel.bad.trim().to_owned(), command };
                panel.run = Some(Bisect::start(plan, ui.ctx()));
                self.open[2] = true;
            }
        }
    }

    pub(super) fn bisect_strip(&mut self, ui: &mut Ui, theme: &Theme, cmds: &mut Vec<Command>) {
        let Some(run) = self.bisect.run.as_mut() else { return };
        run.poll();
        let running = run.state.running();
        let (title, detail) = heading(run);
        let mut close = false;
        let mut op = None;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        let (x, y) = (rect.left() + 14.0, rect.center().y);
        let color = match run.state.stage {
            Stage::Found | Stage::Failed(_) => theme.error,
            Stage::Unsure => theme.warning,
            _ => theme.accent,
        };
        ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, icons::BUG, FontId::proportional(ui::LARGE), color);
        ui::fit(ui, pos2(x + 22.0, y), Align2::LEFT_CENTER, title, FontId::proportional(ui::BODY), theme.text, rect.right() - 36.0 - x - 22.0);
        let button = if running { (icons::STOP, "Stop the Bisect") } else { (icons::X, "Close and Clear the Marks") };
        if buttons(ui, theme, rect, !run.stopping || !running, &[button]).is_some() {
            if running {
                op = Some(Op::BisectStop);
            } else {
                close = true;
            }
        }
        if let Some(commit) = run.state.current.as_ref().filter(|_| matches!(run.state.stage, Stage::Testing | Stage::Waiting | Stage::Found)) {
            let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), super::ROW), Sense::click());
            ui::row_bg(ui, theme, rect, row.id, row.hovered(), false);
            ui::item(ui, &row, ui::Role::Button, &format!("{}, {}", commit.subject, commit.author), false);
            let (x, y, max) = (rect.left() + 36.0, rect.center().y, rect.right() - 12.0);
            let hash = ui.painter().text(pos2(x, y), Align2::LEFT_CENTER, commit.short(), FontId::monospace(ui::NOTE), color);
            let left = hash.right() + 8.0;
            ui::fit(ui, pos2(left, y), Align2::LEFT_CENTER, &commit.subject, FontId::proportional(ui::BODY), theme.text, max - left);
            if row.on_hover_text(format!("{}, {}\nClick to open its changes", commit.author, commit.ago)).clicked() {
                cmds.push(show_commit(&commit.hash, &commit.subject));
            }
        }
        Frame::new().inner_margin(Margin { left: 36, right: 12, top: 0, bottom: 4 }).show(ui, |ui| {
            if let Stage::Failed(error) = &run.state.stage {
                ui.label(RichText::new(error).size(ui::NOTE).color(theme.error));
            } else if !detail.is_empty() {
                ui.label(RichText::new(detail).size(ui::NOTE).color(theme.text_dim));
            }
            let waiting = run.state.stage == Stage::Waiting && !run.stopping;
            if !waiting && run.command.is_empty() {
                return;
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if waiting {
                    for (label, vote) in [("Good", Op::BisectGood), ("Bad", Op::BisectBad), ("Skip", Op::BisectSkip)] {
                        if ui.button(label).clicked() {
                            op = Some(vote);
                        }
                    }
                    if ui.button("Open in Terminal").clicked() {
                        cmds.push(Command::OpenInTerminal(Some(run.state.tree.clone())));
                    }
                } else if ui.button("Show Output").clicked() {
                    cmds.push(Command::SelectOutputChannel(bisect::CHANNEL.into()));
                }
            });
        });
        cmds.extend(op.map(Command::Git));
        if close {
            self.bisect.run = None;
        }
    }
}

pub(super) fn paint_mark(ui: &Ui, theme: &Theme, mark: Mark, dot: egui::Pos2, right: f32) -> f32 {
    let color = mark.color(theme);
    ui.painter().circle_filled(dot, 4.0, color);
    ui.painter().circle_stroke(dot, 6.5, egui::Stroke::new(1.5, color));
    ui.painter().text(pos2(right, dot.y), Align2::RIGHT_CENTER, mark.label(), FontId::proportional(ui::NOTE), color).left() - 8.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::exec;
    use std::time::{Duration, Instant};

    #[test]
    fn bisects_by_hand_from_the_commands_and_marks_the_graph() {
        let dir = std::env::temp_dir().join(format!("halo-scm-bisect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for args in [["init", "-q", "-b", "trunk"].as_slice(), &["config", "user.email", "t@example.com"], &["config", "user.name", "t"]] {
            exec(&dir, args).unwrap();
        }
        for n in 0..4 {
            exec(&dir, &["commit", "-q", "--allow-empty", "-m", &format!("commit {n}")]).unwrap();
        }
        let ctx = egui::Context::default();
        let (mut scm, mut git) = (Scm::new(), Git::new());
        git.set_roots(vec![dir.clone()], &ctx);
        git.wait(|g| g.top().is_some() && g.log().len() == 4);
        let hash = |n: usize| git.log()[3 - n].hash.clone();
        let (first, second, last) = (hash(0), hash(1), hash(3));
        let mut cmds = vec![];
        scm.start(Op::BisectGood, Some(first.clone()), &mut git, &ctx, &mut cmds);
        assert!(scm.bisect.open && scm.bisect.good == first && scm.bisect.bad == "HEAD");
        let top = git.top().unwrap().to_path_buf();
        let plan = Plan { top, good: first.clone(), bad: scm.bisect.bad.clone(), command: String::new() };
        scm.bisect.run = Some(Bisect::start(plan, &ctx));

        let limit = Instant::now() + Duration::from_secs(60);
        while scm.bisect.run.as_ref().unwrap().state.running() {
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(5));
            let run = scm.bisect.run.as_mut().unwrap();
            run.poll();
            if run.state.stage == Stage::Waiting {
                let now = run.state.current.as_ref().unwrap().hash.clone();
                assert_eq!(scm.bisect_state(&git).unwrap().mark(&now), Some(Mark::Current));
                scm.start(Op::BisectGood, Some("other".into()), &mut git, &ctx, &mut cmds);
                assert_eq!(scm.bisect.run.as_ref().unwrap().state.stage, Stage::Waiting);
                scm.start(Op::BisectBad, None, &mut git, &ctx, &mut cmds);
            }
        }
        let state = scm.bisect_state(&git).unwrap();
        assert_eq!((state.mark(&second), state.mark(&first), state.mark(&last)), (Some(Mark::Culprit), Some(Mark::Good), Some(Mark::Bad)));
        while scm.bisect.run.as_ref().unwrap().state.tree.exists() {
            assert!(Instant::now() < limit);
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(300));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
