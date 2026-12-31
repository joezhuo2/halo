use crate::agent_changes::Review;
use crate::git::{exec, ops, read};
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::{self, Align2, FontId, Rect, Stroke, Ui, pos2};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

pub const BAR: f32 = 32.0;
const FOLDER: &str = "halo/worktrees";
const NOT_STASHED: [&str; 2] = ["-c", "merge.autoStash=false"];
const FORWARD: [&str; 4] = ["merge", "-q", "--ff-only", "--no-overwrite-ignore"];

#[derive(Clone, Debug, PartialEq)]
pub struct Tree {
    pub top: PathBuf,
    pub root: PathBuf,
    pub cwd: PathBuf,
    pub branch: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Loss {
    pub files: usize,
    pub commits: usize,
}

#[derive(Debug, PartialEq)]
pub enum Done {
    Merged(usize),
    Asked(Loss),
    Removed,
}

fn tidy(path: PathBuf) -> PathBuf {
    path.components().collect()
}

fn parent(top: &Path) -> Result<PathBuf, String> {
    let base = if cfg!(test) {
        crate::settings::dir()
    } else if crate::wsl::parse(top).is_some() {
        let home = crate::git::command("sh", top, &["-c", "printf %s \"$HOME\""])?;
        crate::wsl::local(top, &format!("{}/.local/share", home.trim()))
    } else {
        dirs::data_local_dir().ok_or("No folder for worktrees was found on this computer.")?
    };
    let name = top.file_name().map_or("repository".into(), |n| n.to_string_lossy().into_owned());
    Ok(tidy(base.join(FOLDER).join(name)))
}

fn ours(path: &Path) -> bool {
    path.parent().and_then(Path::parent).is_some_and(|p| p.ends_with(FOLDER))
}

fn place(dir: &Path) -> Result<(PathBuf, String), String> {
    const NEEDED: &str = "A worktree session needs a Git folder.";
    let out = read(dir, &["rev-parse", "--show-toplevel", "--show-prefix"]).map_err(|e| if e.contains("not trusted") { e } else { NEEDED.into() })?;
    let mut lines = out.lines().map(str::trim);
    let top = lines.next().filter(|l| !l.is_empty()).ok_or(NEEDED)?;
    Ok((tidy(crate::wsl::local(dir, top)), lines.next().unwrap_or_default().to_owned()))
}

fn within(root: &Path, prefix: &str) -> PathBuf {
    let inner = tidy(root.join(prefix));
    if inner.is_dir() { inner } else { root.to_path_buf() }
}

pub fn create(dir: &Path, cli: &str) -> Result<Tree, String> {
    let (top, prefix) = place(dir)?;
    read(&top, &["rev-parse", "--verify", "-q", "HEAD"]).map_err(|_| "A worktree session needs a repository with at least one commit.")?;
    let parent = parent(&top)?;
    std::fs::create_dir_all(&parent).map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    let free = |n: &usize| {
        let branch = format!("refs/heads/halo/{cli}-{n}");
        !parent.join(format!("{cli}-{n}")).exists() && read(&top, &["rev-parse", "--verify", "-q", &branch]).is_err()
    };
    let n = (1..1000).find(free).ok_or("There are too many session worktrees. Remove some first.")?;
    let (branch, root) = (format!("halo/{cli}-{n}"), parent.join(format!("{cli}-{n}")));
    exec(&top, &["worktree", "add", "-q", "-b", &branch, "--", &crate::wsl::shell_path(&root), "HEAD"])?;
    Ok(Tree { cwd: within(&root, &prefix), top, root, branch })
}

pub fn list(dir: &Path) -> Result<Vec<Tree>, String> {
    let (top, prefix) = place(dir)?;
    let found = ops::worktrees(&top)?.into_iter().map(|w| (tidy(w.path), w.branch)).filter(|(p, _)| ours(p) && *p != top && p.is_dir());
    Ok(found.map(|(root, branch)| Tree { top: top.clone(), cwd: within(&root, &prefix), root, branch }).collect())
}

fn commit_of(dir: &Path) -> Result<String, String> {
    Ok(read(dir, &["rev-parse", "--verify", "HEAD"])?.trim().to_owned())
}

fn holds(dir: &Path, newer: &str, older: &str) -> Result<bool, String> {
    Ok(read(dir, &["rev-list", "--count", older, &format!("^{newer}")])?.trim() == "0")
}

fn conflicts(dir: &Path) -> Result<Vec<String>, String> {
    let out = read(dir, &["diff", "--name-only", "--diff-filter=U", "-z"])?;
    Ok(out.split('\0').filter(|p| !p.is_empty()).map(str::to_owned).collect())
}

fn listed(root: &Path, args: &[&str]) -> Result<Vec<String>, String> {
    Ok(read(root, args)?.split('\0').filter(|p| !p.is_empty()).map(str::to_owned).collect())
}

fn is_repo(root: &Path, path: &str) -> bool {
    root.join(path).join(".git").symlink_metadata().is_ok()
}

fn refuse(tree: &Tree, repos: &[String]) -> Result<(), String> {
    if repos.is_empty() {
        return Ok(());
    }
    Err(format!(
        "The session's worktree holds other Git repositories ({}), which cannot be merged and would be lost with the worktree. Move or delete them in {} first.",
        named(repos),
        tree.root.display()
    ))
}

fn submodules(root: &Path) -> Vec<String> {
    let found = read(root, &["config", "-f", ".gitmodules", "-z", "--get-regexp", r"^submodule\..*\.path$"]).unwrap_or_default();
    found.split('\0').filter_map(|e| e.split_once('\n')).map(|(_, path)| path.to_owned()).collect()
}

fn unpushed(dir: &Path) -> Result<bool, String> {
    let changed = !read(dir, &["status", "--porcelain", "--untracked-files=all"])?.trim().is_empty();
    let commits = read(dir, &["rev-list", "--count", "--ignore-missing", "HEAD", "--branches", "--not", "--remotes", "FETCH_HEAD"])?;
    Ok(changed || commits.trim() != "0" || !read(dir, &["stash", "list"])?.trim().is_empty())
}

fn unmergeable(tree: &Tree, head: &str) -> Result<Vec<String>, String> {
    let root = &tree.root;
    let base = read(root, &["merge-base", "HEAD", head]).unwrap_or_else(|_| head.to_owned());
    let mut repos = listed(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    repos.retain(|p| p.ends_with('/'));
    let changes = listed(root, &["diff", "--raw", "--no-renames", "--ignore-submodules=dirty", "-z", base.trim()])?;
    let known = submodules(root);
    let linked = changes.as_chunks::<2>().0.iter().filter(|c| c[0].split(' ').nth(1) == Some("160000") && is_repo(root, &c[1]) && !known.contains(&c[1]));
    repos.extend(linked.map(|c| c[1].clone()));
    Ok(repos)
}

fn removable(tree: &Tree) -> Result<(), String> {
    let root = &tree.root;
    let mut repos = listed(root, &["ls-files", "--others", "-z"])?;
    repos.retain(|p| p.ends_with('/'));
    let tracked = listed(root, &["ls-files", "-s", "-z"])?;
    let links = tracked.iter().filter_map(|e| Some(e.strip_prefix("160000 ")?.split_once('\t')?.1)).filter(|path| is_repo(root, path));
    let known = submodules(root);
    let mut held = vec![];
    for path in links {
        if !known.iter().any(|k| k == path) {
            repos.push(path.to_owned());
        } else if unpushed(&root.join(path))? {
            held.push(path.to_owned());
        }
    }
    refuse(tree, &repos)?;
    if held.is_empty() {
        return Ok(());
    }
    Err(format!("Submodules in the session's worktree have changes or commits that were not pushed: {}. Push or discard them in {} first.", named(&held), root.display()))
}

fn in_the_way<'a>(root: &Path, path: &'a str) -> Option<&'a str> {
    let found = |p: &str| root.join(p).symlink_metadata().ok();
    let parent = path.match_indices('/').map(|(i, _)| &path[..i]).find(|p| found(p).is_some_and(|m| !m.is_dir()));
    parent.or_else(|| found(path).map(|_| path))
}

fn hidden(root: &Path, head: &str, mine: &str) -> Result<Vec<String>, String> {
    let base = read(root, &["merge-base", mine, head]).unwrap_or_else(|_| mine.to_owned());
    let written = listed(root, &["diff", "--name-only", "--no-renames", "--diff-filter=d", "-z", base.trim(), head])?;
    let mut specs: Vec<String> = written.iter().filter_map(|p| in_the_way(root, p)).map(|p| format!(":(icase,literal){p}")).collect();
    specs.dedup();
    let mut files = vec![];
    for chunk in specs.chunks(100) {
        let args: Vec<&str> = ["ls-files", "--others", "-z", "--"].into_iter().chain(chunk.iter().map(String::as_str)).collect();
        files.extend(listed(root, &args)?);
    }
    Ok(files)
}

fn named(files: &[String]) -> String {
    let more = files.len().saturating_sub(4);
    let shown = files[..files.len() - more].join(", ");
    if more > 0 { format!("{shown} and {more} more") } else { shown }
}

fn ready(tree: &Tree) -> Result<String, String> {
    for (dir, who) in [(&tree.top, "Your checkout"), (&tree.root, "The session's worktree")] {
        if let Some(op) = ops::operation(dir)? {
            return Err(format!("{who} has a {op} in progress. Finish or abort it first."));
        }
        let open = conflicts(dir)?;
        if !open.is_empty() {
            return Err(format!("{who} has unresolved conflicts in {}. Resolve them first.", named(&open)));
        }
    }
    let branch = read(&tree.top, &["symbolic-ref", "-q", "--short", "HEAD"]).map_err(|_| "Your checkout is not on a branch. Switch to one first.")?;
    Ok(branch.trim().to_owned())
}

fn save(tree: &Tree) -> Result<(), String> {
    if read(&tree.root, &["status", "--porcelain", "--untracked-files=all", "--ignore-submodules=dirty"])?.trim().is_empty() {
        return Ok(());
    }
    exec(&tree.root, &["add", "-A"])?;
    exec(&tree.root, &["commit", "-q", "-m", &format!("AI session changes ({})", tree.branch)]).map(drop)
}

fn combine(tree: &Tree, onto: &str, head: &str, mine: &str) -> Result<String, String> {
    let root = &tree.root;
    let hidden = hidden(root, head, mine)?;
    if !hidden.is_empty() {
        return Err(format!(
            "{onto} has files that Git ignores in the session's worktree: {}. Move or delete them in {} first.",
            named(&hidden),
            root.display()
        ));
    }
    let tried = exec(root, &[&NOT_STASHED[..], &["merge", "-q", "--no-ff", "--no-commit", head]].concat());
    let made = match tried {
        Ok(_) => exec(root, &["write-tree"]).and_then(|written| {
            let message = format!("Merge AI session {}", tree.branch);
            exec(root, &["commit-tree", written.trim(), "-p", head, "-p", mine, "-m", &message])
        }),
        Err(error) => Err(match conflicts(root)?.as_slice() {
            [] => error,
            files => format!(
                "The session's changes conflict with {onto} in {}. Ask the session to run \"git merge {onto}\" and resolve the conflicts, then merge again.",
                named(files)
            ),
        }),
    };
    if ops::operation(root)? == Some("merge") {
        exec(root, &["merge", "--abort"])?;
    }
    made.map(|commit| commit.trim().to_owned())
}

fn merge(tree: &Tree) -> Result<usize, String> {
    let onto = ready(tree)?;
    let head = commit_of(&tree.top)?;
    refuse(tree, &unmergeable(tree, &head)?)?;
    save(tree).map_err(|e| format!("The session's changes could not be committed: {e}"))?;
    let mine = commit_of(&tree.root)?;
    let count = read(&tree.top, &["rev-list", "--count", &mine, &format!("^{head}")])?.trim().parse().unwrap_or(0);
    if count == 0 {
        return Ok(0);
    }
    let next = if holds(&tree.top, &mine, &head)? { mine } else { combine(tree, &onto, &head, &mine)? };
    exec(&tree.top, &[&NOT_STASHED[..], &FORWARD, &[&next]].concat())?;
    let _ = exec(&tree.root, &[&FORWARD[..], &[&next]].concat());
    Ok(count)
}

fn loss(tree: &Tree) -> Result<Loss, String> {
    if !tree.root.is_dir() {
        return Ok(Loss::default());
    }
    removable(tree)?;
    let files = read(&tree.root, &["status", "--porcelain", "-z", "--no-renames", "--untracked-files=all"])?.split('\0').filter(|l| !l.is_empty()).count();
    let head = commit_of(&tree.top)?;
    let commits = read(&tree.root, &["rev-list", "--count", "HEAD", &format!("^{head}")])?.trim().parse().unwrap_or(0);
    Ok(Loss { files, commits })
}

fn free(root: &Path) -> Result<(), String> {
    if !cfg!(windows) || crate::wsl::parse(root).is_some() {
        return Ok(());
    }
    let aside = root.with_extension("removing");
    for _ in 0..50 {
        if std::fs::rename(root, &aside).is_ok() {
            return std::fs::rename(&aside, root).map_err(|e| format!("The worktree was moved to {} and could not be moved back: {e}", aside.display()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(format!("{} is still in use. Close the programs that use it, then remove it again.", root.display()))
}

fn held_elsewhere(tree: &Tree) -> bool {
    let own = format!("refs/heads/{}", tree.branch);
    read(&tree.top, &["for-each-ref", "--format=%(refname)", "--contains", &own, "refs/heads"]).is_ok_and(|out| out.lines().any(|l| l.trim() != own))
}

fn remove(tree: &Tree, agreed: Loss) -> Result<(), String> {
    let root = crate::wsl::shell_path(&tree.root);
    let delete = || exec(&tree.top, &["worktree", "remove", "--force", "--", &root]).map(drop);
    if !tree.root.is_dir() {
        return delete().or_else(|error| match ops::worktrees(&tree.top) {
            Ok(all) if all.iter().all(|w| tidy(w.path.clone()) != tree.root) => Ok(()),
            _ => Err(error),
        });
    }
    free(&tree.root)?;
    let now = loss(tree)?;
    if now.files > agreed.files || now.commits > agreed.commits {
        return Err("The worktree has changed since you were asked, so it was kept. Remove it again to see what is in it.".into());
    }
    if now.commits > 0 && read(&tree.root, &["symbolic-ref", "-q", "HEAD"]).is_err() {
        return Err("The worktree has unmerged commits on no branch, so it was kept. Merge them or create a branch there first.".into());
    }
    delete()?;
    if now.commits == 0 && tree.branch.starts_with("halo/") && held_elsewhere(tree) {
        let _ = exec(&tree.top, &["branch", "-d", "--", &tree.branch]);
    }
    Ok(())
}

pub enum Click {
    Merge,
    Remove,
}

pub struct Held {
    pub tree: Tree,
    pub review: Review,
    pub confirm: Option<Loss>,
    job: Option<Receiver<Result<Done, String>>>,
}

impl Held {
    pub fn new(tree: Tree) -> Self {
        let review = Review::of_worktree(&tree.root);
        Self { tree, review, confirm: None, job: None }
    }

    fn run(&mut self, ctx: &egui::Context, work: impl FnOnce(&Tree) -> Result<Done, String> + Send + 'static) {
        if self.job.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let (tree, ctx) = (self.tree.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(work(&tree));
            ctx.request_repaint();
        });
        self.job = Some(rx);
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    pub fn merge(&mut self, ctx: &egui::Context) {
        self.run(ctx, |tree| merge(tree).map(Done::Merged).map_err(|e| format!("Nothing was merged into your checkout. {e}")));
    }

    pub fn ask(&mut self, ctx: &egui::Context) {
        self.run(ctx, |tree| loss(tree).map(Done::Asked));
    }

    pub fn remove(&mut self, agreed: Loss, ctx: &egui::Context) {
        self.run(ctx, move |tree| remove(tree, agreed).map(|_| Done::Removed));
    }

    pub fn poll(&mut self) -> Option<Result<Done, String>> {
        let done = match self.job.as_ref()?.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("The worktree operation stopped unexpectedly.".into()),
        };
        self.job = None;
        Some(done)
    }

    pub fn bar(&self, ui: &mut Ui, theme: &Theme, rect: Rect) -> Option<Click> {
        let y = rect.center().y;
        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, theme.border));
        let items = [(icons::TRASH, "Remove Worktree"), (icons::GIT_MERGE, "Merge into Your Checkout")];
        let hit = crate::scm::buttons(ui, theme, rect, self.job.is_none(), &items);
        let mut right = rect.right() - 54.0;
        if self.job.is_some() {
            right -= 16.0;
            ui::spinner(ui, pos2(right + 6.0, y), 5.0, theme.text_dim);
        }
        ui.painter().text(pos2(rect.left() + 12.0, y), Align2::LEFT_CENTER, icons::GIT_BRANCH, FontId::proportional(ui::LARGE), theme.text_dim);
        let left = rect.left() + 34.0;
        ui::fit(ui, pos2(left, y), Align2::LEFT_CENTER, &self.tree.branch, FontId::proportional(ui::BODY), theme.text, right - left - 6.0);
        hit.map(|i| if i == 0 { Click::Remove } else { Click::Merge })
    }

    pub fn dialog(&mut self, ui: &Ui) -> Option<Loss> {
        let loss = self.confirm?;
        let mut choice = None;
        let modal = ui::modal(ui.ctx(), "ai_worktree_remove", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(380.0);
            ui.heading("Remove worktree");
            ui.label(warning(&self.tree, loss));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if keys.primary(ui, "Remove", true) {
                    choice = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(false);
                }
            });
        });
        if choice.is_none() && modal.should_close() {
            choice = Some(false);
        }
        let agreed = choice?;
        self.confirm = None;
        agreed.then_some(loss)
    }
}

fn warning(tree: &Tree, loss: Loss) -> String {
    let count = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    let mut text = String::new();
    if loss.files > 0 {
        text += &format!("{} with uncommitted changes will be lost. ", count(loss.files, "file"));
    }
    if loss.commits > 0 {
        text += &format!("{} not merged into your checkout will stay on the branch {}. ", count(loss.commits, "commit"), tree.branch);
    }
    if text.is_empty() {
        text += "Everything in it is merged. ";
    }
    text + &format!("The session stops, and {} is deleted with any ignored files in it.", tree.root.display())
}

pub fn cli_of(tree: &Tree) -> &str {
    let name = match tree.root.components().next_back() {
        Some(Component::Normal(name)) => name.to_str().unwrap_or_default(),
        _ => "",
    };
    name.rsplit_once('-').map_or(name, |(cli, _)| cli)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Repo(PathBuf);

    impl Repo {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("halo-trees-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("sub")).unwrap();
            let repo = Self(dir);
            for args in [&["init", "-q", "-b", "trunk"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "t"], &["config", "core.autocrlf", "false"]] {
                exec(&repo.0, args).unwrap();
            }
            repo.write("a.txt", "one\n");
            repo.write("sub/b.txt", "bee\n");
            repo.write(".gitignore", "out/\n");
            repo.commit("init");
            repo
        }

        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name), text).unwrap();
        }

        fn commit(&self, message: &str) {
            exec(&self.0, &["add", "-A"]).unwrap();
            exec(&self.0, &["commit", "-q", "-m", message]).unwrap();
        }

        fn text(&self, name: &str) -> String {
            std::fs::read_to_string(self.0.join(name)).unwrap()
        }

        fn status(&self) -> String {
            exec(&self.0, &["status", "--porcelain"]).unwrap()
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(parent(&self.0).unwrap());
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_session_worktree_stays_out_of_the_repository_and_merges_back() {
        let repo = Repo::new("merge");
        let tree = create(&repo.0.join("sub"), "claude").unwrap();
        assert_eq!((tree.branch.as_str(), cli_of(&tree)), ("halo/claude-1", "claude"));
        assert!(tree.cwd.ends_with("sub") && tree.cwd.join("b.txt").is_file());
        assert_eq!(repo.status(), "");
        let second = create(&repo.0, "claude").unwrap();
        assert_eq!(second.branch, "halo/claude-2");
        assert_eq!(list(&repo.0).unwrap().iter().map(|t| t.branch.as_str()).collect::<Vec<_>>(), ["halo/claude-1", "halo/claude-2"]);
        assert_eq!(merge(&tree), Ok(0));

        std::fs::write(tree.root.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(tree.root.join("new.txt"), "new\n").unwrap();
        assert_eq!(loss(&tree), Ok(Loss { files: 2, commits: 0 }));
        repo.write("sub/b.txt", "mine\n");
        assert_eq!(merge(&tree), Ok(1));
        assert_eq!((repo.text("a.txt").as_str(), repo.text("new.txt").as_str(), repo.text("sub/b.txt").as_str()), ("one\ntwo\n", "new\n", "mine\n"));
        assert_eq!(loss(&tree), Ok(Loss::default()));

        std::fs::write(second.root.join("other.txt"), "x\n").unwrap();
        assert_eq!(merge(&second), Ok(1));
        assert!(repo.text("other.txt") == "x\n" && repo.text("a.txt") == "one\ntwo\n" && repo.text("sub/b.txt") == "mine\n");
        assert_eq!(exec(&repo.0, &["log", "--first-parent", "--format=%s", "-2"]).unwrap(), "Merge AI session halo/claude-2\nAI session changes (halo/claude-1)\n");
        assert_eq!(commit_of(&second.root), commit_of(&repo.0));
    }

    #[test]
    fn conflicts_and_edits_in_the_way_leave_the_checkout_as_it_was() {
        let repo = Repo::new("conflict");
        let tree = create(&repo.0, "codex").unwrap();
        std::fs::write(tree.root.join("a.txt"), "agent\n").unwrap();
        repo.write("a.txt", "unsaved work\n");
        assert!(merge(&tree).is_err());
        assert_eq!((repo.text("a.txt").as_str(), repo.status().as_str()), ("unsaved work\n", " M a.txt\n"));

        repo.commit("mine");
        repo.write("sub/b.txt", "still editing\n");
        let head = commit_of(&repo.0);
        let error = merge(&tree).unwrap_err();
        assert!(error.contains("conflict with trunk in a.txt"), "{error}");
        assert_eq!((commit_of(&repo.0), repo.status().as_str(), repo.text("a.txt").as_str()), (head, " M sub/b.txt\n", "unsaved work\n"));
        assert_eq!(std::fs::read_to_string(tree.root.join("a.txt")).unwrap(), "agent\n");
        assert_eq!(ops::operation(&tree.root), Ok(None));
        assert_eq!(loss(&tree), Ok(Loss { files: 0, commits: 1 }));

        assert!(exec(&tree.root, &["merge", "trunk"]).is_err());
        assert!(merge(&tree).unwrap_err().contains("merge in progress"));
        std::fs::write(tree.root.join("a.txt"), "both\n").unwrap();
        exec(&tree.root, &["commit", "-q", "-am", "resolve"]).unwrap();
        assert_eq!(merge(&tree), Ok(2));
        assert_eq!((repo.text("a.txt").as_str(), repo.text("sub/b.txt").as_str()), ("both\n", "still editing\n"));
    }

    #[test]
    fn removing_keeps_unmerged_commits_and_refuses_new_work() {
        let repo = Repo::new("remove");
        let tree = create(&repo.0, "gemini").unwrap();
        std::fs::write(tree.root.join("a.txt"), "agent\n").unwrap();
        save(&tree).unwrap();
        std::fs::write(tree.root.join("late.txt"), "late\n").unwrap();
        let seen = loss(&tree).unwrap();
        assert_eq!(seen, Loss { files: 1, commits: 1 });
        assert!(warning(&tree, seen).contains("1 file with uncommitted") && warning(&tree, seen).contains("1 commit not merged"));
        assert!(remove(&tree, Loss { files: 0, commits: 1 }).unwrap_err().contains("changed since"));
        assert!(tree.root.join("late.txt").is_file());
        remove(&tree, seen).unwrap();
        assert!(!tree.root.exists() && list(&repo.0).unwrap().is_empty());
        assert_eq!(exec(&repo.0, &["show", "halo/gemini-1:a.txt"]).unwrap(), "agent\n");

        let clean = create(&repo.0, "gemini").unwrap();
        assert_eq!(clean.branch, "halo/gemini-2");
        assert!(warning(&clean, Loss::default()).starts_with("Everything in it is merged."));
        remove(&clean, Loss::default()).unwrap();
        assert!(exec(&repo.0, &["rev-parse", "--verify", "-q", "halo/gemini-2"]).is_err());
    }

    #[test]
    fn ignored_files_are_never_overwritten_by_a_merge() {
        let repo = Repo::new("ignored");
        repo.write(".gitignore", "out/\n.env\n*.key\n");
        repo.commit("ignore");
        let tree = create(&repo.0, "claude").unwrap();
        repo.write(".env", "my secret\n");
        std::fs::write(tree.root.join(".env"), "agent\n").unwrap();
        exec(&tree.root, &["add", "-f", ".env"]).unwrap();
        let head = commit_of(&repo.0);
        assert!(merge(&tree).unwrap_err().contains(".env"));
        assert_eq!((repo.text(".env").as_str(), commit_of(&repo.0)), ("my secret\n", head));

        let other = create(&repo.0, "codex").unwrap();
        std::fs::write(other.root.join("a.txt"), "agent\n").unwrap();
        std::fs::write(other.root.join("b.key"), "kept\n").unwrap();
        std::fs::write(other.root.join("out"), "kept\n").unwrap();
        exec(&other.root, &["config", "core.excludesFile", &repo.0.join("sub/ignore").to_string_lossy()]).unwrap();
        repo.write("sub/ignore", "out\n");
        repo.write("b.key", "mine\n");
        std::fs::create_dir_all(repo.0.join("out")).unwrap();
        repo.write("out/x.txt", "mine\n");
        exec(&repo.0, &["add", "-f", "b.key", "out/x.txt"]).unwrap();
        exec(&repo.0, &["commit", "-q", "-m", "mine"]).unwrap();
        let error = merge(&other).unwrap_err();
        assert!(error.contains("b.key") && error.contains("out"), "{error}");
        let kept = |name: &str| std::fs::read_to_string(other.root.join(name)).unwrap();
        assert_eq!((kept("b.key").as_str(), kept("out").as_str()), ("kept\n", "kept\n"));
        std::fs::remove_file(other.root.join("b.key")).unwrap();
        std::fs::remove_file(other.root.join("out")).unwrap();
        assert_eq!(merge(&other), Ok(1));
        assert_eq!((repo.text("a.txt").as_str(), repo.text("b.key").as_str()), ("agent\n", "mine\n"));
    }

    #[test]
    fn a_file_the_session_untracked_only_stops_a_merge_that_would_write_it() {
        let repo = Repo::new("untracked");
        repo.write(".env", "old\n");
        repo.commit("env");
        let tree = create(&repo.0, "claude").unwrap();
        exec(&tree.root, &["rm", "-q", "--cached", ".env"]).unwrap();
        std::fs::write(tree.root.join(".gitignore"), "out/\n.env\n").unwrap();
        std::fs::write(tree.root.join(".env"), "session\n").unwrap();
        save(&tree).unwrap();
        let (head, kept) = (commit_of(&repo.0).unwrap(), || std::fs::read_to_string(tree.root.join(".env")).unwrap());
        repo.write(".env", "changed\n");
        repo.commit("change env");
        assert!(merge(&tree).unwrap_err().contains(".env"));
        assert_eq!(kept(), "session\n");
        exec(&repo.0, &["reset", "-q", "--hard", &head]).unwrap();
        repo.write("a.txt", "moved on\n");
        repo.commit("move on");
        assert_eq!((merge(&tree), kept().as_str()), (Ok(1), "session\n"));
    }

    #[test]
    fn submodules_merge_and_are_removed_once_pushed() {
        let (lib, repo) = (Repo::new("lib"), Repo::new("submodule"));
        let local = ["-c", "protocol.file.allow=always", "submodule", "-q"];
        exec(&repo.0, &[&local[..], &["add", &lib.0.to_string_lossy(), "vendor"]].concat()).unwrap();
        repo.commit("vendor");
        let tree = create(&repo.0, "claude").unwrap();
        exec(&tree.root, &[&local[..], &["update", "--init"]].concat()).unwrap();
        assert_eq!((merge(&tree), loss(&tree)), (Ok(0), Ok(Loss::default())));

        let vendor = tree.root.join("vendor");
        std::fs::write(vendor.join("a.txt"), "newer\n").unwrap();
        assert!(loss(&tree).unwrap_err().contains("vendor"));
        exec(&vendor, &["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-q", "-am", "newer"]).unwrap();
        assert_eq!(merge(&tree), Ok(1));
        assert_eq!(exec(&repo.0, &["rev-parse", "HEAD:vendor"]).unwrap().trim(), commit_of(&vendor).unwrap());
        assert!(remove(&tree, Loss::default()).unwrap_err().contains("not pushed") && vendor.is_dir());
        exec(&vendor, &["push", "-q", "origin", "HEAD:refs/heads/next"]).unwrap();
        assert_eq!(loss(&tree), Ok(Loss::default()));
        remove(&tree, Loss::default()).unwrap();
        assert!(!tree.root.exists() && exec(&repo.0, &["ls-files", "vendor"]).unwrap() == "vendor\n");
    }

    #[test]
    fn repositories_inside_a_worktree_stop_merging_and_removing() {
        let repo = Repo::new("nested");
        let tree = create(&repo.0, "claude").unwrap();
        let start = |name: &str| {
            let dir = tree.root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            exec(&dir, &["init", "-q"]).unwrap();
            std::fs::write(dir.join("only.txt"), "only copy\n").unwrap();
            exec(&dir, &["add", "-A"]).unwrap();
            exec(&dir, &["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-q", "-m", "inner"]).unwrap();
            dir
        };
        let refused = |name: &str| {
            assert!(merge(&tree).unwrap_err().contains(name) && loss(&tree).unwrap_err().contains(name));
            assert!(remove(&tree, Loss { files: 99, commits: 99 }).unwrap_err().contains(name));
            assert!(tree.root.join(name).join("only.txt").is_file() && !repo.0.join(name).exists());
        };
        let inner = start("inner");
        refused("inner");
        exec(&tree.root, &["add", "-A"]).unwrap();
        exec(&tree.root, &["commit", "-q", "-m", "gitlink"]).unwrap();
        refused("inner");
        std::fs::rename(&inner, repo.0.join("sub/moved")).unwrap();

        std::fs::write(tree.root.join("new.txt"), "new\n").unwrap();
        let ignored = start("out/cloned");
        assert!(merge(&tree).is_ok() && repo.text("new.txt") == "new\n" && !repo.0.join("inner").exists());
        assert!(remove(&tree, Loss::default()).unwrap_err().contains("out/cloned") && ignored.join("only.txt").is_file());
    }

    #[test]
    fn a_branch_only_the_checkout_stands_on_is_kept() {
        let repo = Repo::new("detached");
        let tree = create(&repo.0, "claude").unwrap();
        std::fs::write(tree.root.join("a.txt"), "agent\n").unwrap();
        save(&tree).unwrap();
        exec(&repo.0, &["checkout", "-q", "--detach", "halo/claude-1"]).unwrap();
        remove(&tree, loss(&tree).unwrap()).unwrap();
        exec(&repo.0, &["checkout", "-q", "trunk"]).unwrap();
        assert_eq!(exec(&repo.0, &["show", "halo/claude-1:a.txt"]).unwrap(), "agent\n");
    }

    #[test]
    fn removing_a_missing_worktree_leaves_the_other_missing_ones() {
        let repo = Repo::new("missing");
        let (gone, away) = (create(&repo.0, "claude").unwrap(), create(&repo.0, "claude").unwrap());
        let drive = repo.0.join("sub/away");
        std::fs::remove_dir_all(&gone.root).unwrap();
        std::fs::rename(&away.root, &drive).unwrap();
        remove(&gone, Loss::default()).unwrap();
        std::fs::rename(&drive, &away.root).unwrap();
        assert_eq!(list(&repo.0).unwrap(), [away]);
        assert_eq!(remove(&gone, Loss::default()), Ok(()));
    }

    #[test]
    fn new_files_are_saved_when_status_hides_them() {
        let repo = Repo::new("hidden");
        exec(&repo.0, &["config", "status.showUntrackedFiles", "no"]).unwrap();
        let tree = create(&repo.0, "claude").unwrap();
        std::fs::write(tree.root.join("new.txt"), "new\n").unwrap();
        assert_eq!(merge(&tree), Ok(1));
        assert_eq!(repo.text("new.txt"), "new\n");
    }

    #[test]
    fn a_repository_without_commits_is_refused() {
        let dir = std::env::temp_dir().join(format!("halo-trees-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        exec(&dir, &["init", "-q"]).unwrap();
        assert!(create(&dir, "claude").unwrap_err().contains("at least one commit"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
