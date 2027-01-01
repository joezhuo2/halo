use crate::command::Command;
use crate::theme::Theme;
use crate::ui;
use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

static TRUSTED: Mutex<Option<Vec<PathBuf>>> = Mutex::new(None);
static ACCEPTED: Mutex<Vec<PathBuf>> = Mutex::new(vec![]);
static GENERATION: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
pub static DISTRUSTED: Mutex<Vec<PathBuf>> = Mutex::new(vec![]);

const PROJECT_FILES: [&str; 34] = [
    ".git", ".hg", ".svn", ".vscode", ".idea", "Cargo.toml", "rust-project.json", "package.json", "tsconfig.json", "jsconfig.json", "deno.json", "deno.jsonc", "go.mod",
    "go.work", "pyproject.toml", "setup.py", "setup.cfg", "pyrightconfig.json", "pylintrc", ".pylintrc", "compile_commands.json", "compile_flags.txt", ".clangd", "CMakeLists.txt",
    "pom.xml", "build.gradle", "build.gradle.kts", "Gemfile", "composer.json", "mix.exs", "stack.yaml", "cabal.project", "build.zig", "flake.nix",
];
const PROJECT_ENDINGS: [&str; 5] = ["sln", "slnx", "csproj", "fsproj", "cabal"];

fn file() -> PathBuf {
    crate::settings::dir().join("trust.json")
}

fn key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.trim_end_matches('/');
    if cfg!(windows) { text.to_lowercase() } else { text.to_owned() }
}

pub const NO_PLANTED: (&str, &str) = ("NoDefaultCurrentDirectoryInExePath", "1");

pub fn covers(trusted: &[PathBuf], folder: &Path) -> bool {
    let folder = key(folder);
    trusted.iter().map(|t| key(t)).any(|t| folder == t || folder.strip_prefix(&t).is_some_and(|rest| rest.starts_with('/')))
}

fn with<R>(f: impl FnOnce(&mut Vec<PathBuf>) -> R) -> R {
    let mut guard = TRUSTED.lock().unwrap();
    let list = guard.get_or_insert_with(|| crate::util::read_json(&file()));
    f(list)
}

pub fn seed(folders: impl IntoIterator<Item = PathBuf>) {
    if file().exists() {
        return;
    }
    let folders: Vec<PathBuf> = folders.into_iter().collect();
    crate::settings::write(&file(), &folders);
    *TRUSTED.lock().unwrap() = Some(folders);
}

#[cfg(not(test))]
pub fn trusted(folder: &Path) -> bool {
    with(|list| covers(list, folder))
}

#[cfg(test)]
pub fn trusted(folder: &Path) -> bool {
    !covers(&DISTRUSTED.lock().unwrap(), folder)
}

fn is_home(dir: &Path) -> bool {
    dirs::home_dir().is_some_and(|home| key(&home) == key(dir))
}

fn is_git_dir(dir: &Path) -> bool {
    let common = std::fs::read_to_string(dir.join("commondir")).map_or_else(|_| dir.to_path_buf(), |text| dir.join(text.trim_end()));
    let head = dir.join("HEAD");
    let named = |text: String| text.strip_prefix("ref:").is_some_and(|name| name.trim_start().starts_with("refs/")) || text.len() >= 40 && text.bytes().take(40).all(|b| b.is_ascii_hexdigit());
    (head.is_symlink() || std::fs::read_to_string(head).is_ok_and(named)) && common.join("objects").exists() && common.join("refs").exists()
}

fn repositories_above(dir: &Path) -> Vec<PathBuf> {
    let mut found = vec![];
    for dir in dir.ancestors() {
        let git = dir.join(".git");
        let inner = git.symlink_metadata().is_ok();
        if inner || dir.join("HEAD").exists() && dir.join("objects").exists() && dir.join("refs").exists() {
            found.push(dir.to_path_buf());
            if is_git_dir(if inner { &git } else { dir }) || git.is_file() {
                break;
            }
        }
    }
    found
}

fn repositories(dir: &Path) -> Vec<PathBuf> {
    let found = repositories_above(dir);
    match dir.canonicalize() {
        Ok(real) if found.is_empty() => repositories_above(&crate::app::strip_unc(real)),
        _ => found,
    }
}

pub fn repository(dir: &Path) -> Option<PathBuf> {
    repositories(dir).pop()
}

fn main_repository(top: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(top.join(".git")).ok()?;
    let at = top.join(crate::wsl::local(top, text.strip_prefix("gitdir:")?.trim()));
    let common = std::fs::read_to_string(at.join("commondir")).ok()?;
    let plain = |path: PathBuf| Some(crate::app::strip_unc(path.canonicalize().ok()?));
    let (at, common) = (plain(at.clone())?, plain(at.join(common.trim()))?);
    covers(std::slice::from_ref(&common), &at).then_some(common)
}

pub fn accept(repository: &Path) {
    ACCEPTED.lock().unwrap().push(repository.to_path_buf());
}

pub fn withheld(dir: &Path) -> bool {
    let known = |folder: &Path| trusted(folder) || is_home(folder) || ACCEPTED.lock().unwrap().iter().any(|a| key(a) == key(folder) || key(&a.join(".git")) == key(folder));
    locked(dir) || repositories(dir).iter().any(|top| !known(top) && !main_repository(top).is_some_and(|main| known(&main)))
}

pub fn project(dir: &Path) -> Option<PathBuf> {
    let marks = |dir: &Path| {
        let ends = |path: PathBuf| path.extension().is_some_and(|e| PROJECT_ENDINGS.iter().any(|p| e.eq_ignore_ascii_case(p)));
        PROJECT_FILES.iter().any(|name| dir.join(name).exists()) || std::fs::read_dir(dir).is_ok_and(|entries| entries.flatten().any(|e| ends(e.path())))
    };
    dir.ancestors().take_while(|dir| !is_home(dir)).find(|dir| marks(dir)).map(Path::to_path_buf)
}

pub fn trusted_inside(folder: &Path) -> bool {
    with(|list| holds(list, folder))
}

fn holds(trusted: &[PathBuf], folder: &Path) -> bool {
    trusted.iter().any(|t| covers(&[folder.to_path_buf()], t))
}

fn blocks(roots: &[PathBuf], trusted: impl Fn(&Path) -> bool, dir: &Path) -> bool {
    let near = |root: &PathBuf| covers(std::slice::from_ref(root), dir) || covers(&[dir.to_path_buf()], root);
    !trusted(dir) && roots.iter().any(|root| near(root) && !trusted(root))
}

pub fn locked(dir: &Path) -> bool {
    blocks(&crate::workspace::current().roots(), trusted, dir)
}

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

pub fn set(folder: &Path, trust: bool) {
    with(|list| {
        match trust {
            true if !covers(list, folder) => list.push(folder.to_path_buf()),
            false => {
                let me = [folder.to_path_buf()];
                list.retain(|t| !covers(&me, t) && !covers(std::slice::from_ref(t), folder));
            }
            _ => {}
        }
        crate::settings::write(&file(), list);
    });
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

#[derive(Default)]
pub struct Prompt {
    pub folder: Option<PathBuf>,
    asked: Vec<PathBuf>,
}

impl Prompt {
    pub fn check(&mut self, folder: Option<&Path>) {
        if let Some(folder) = folder.filter(|f| self.folder.is_none() && !trusted(f) && !self.asked.iter().any(|a| a == f)) {
            self.asked.push(folder.to_path_buf());
            self.folder = Some(folder.to_path_buf());
        }
    }

    pub fn ui(&mut self, ctx: &egui::Context, theme: &Theme) -> Option<Command> {
        let folder = self.folder.clone()?;
        let mut choice = None;
        let modal = ui::modal(ctx, "workspace_trust", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(420.0);
            let kind = if crate::workspace::is_workspace_file(&folder) { "workspace file" } else { "folder" };
            ui.heading(format!("Do you trust the authors of this {kind}?"));
            ui.label(egui::RichText::new(folder.display().to_string()).color(theme.text_dim));
            ui.add_space(6.0);
            ui.label("In Restricted Mode, Halo does not run Git in the folder, apply its .vscode/settings.json, run its tasks (including detected build tasks), start its launch.json configurations, use its Python environment, or run language servers and AI requests in it, since they can run code from the folder. Editing and browsing work as usual.");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if keys.primary(ui, if kind == "folder" { "Trust Folder" } else { "Trust Workspace" }, true) {
                    choice = Some(true);
                }
                if ui.button("Stay in Restricted Mode").clicked() {
                    choice = Some(false);
                }
            });
        });
        if modal.should_close() {
            choice = Some(false);
        }
        let trust = choice?;
        self.folder = None;
        Some(Command::SetFolderTrust(folder, trust))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-trust-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn init(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(dir).status().unwrap().success());
    }

    #[test]
    fn git_is_withheld_by_the_repository_it_would_use() {
        let dir = folder("repo");
        let (repo, sub) = (dir.join("proj"), dir.join("proj").join("sub"));
        init(&repo);
        std::fs::create_dir_all(sub.join(".git")).unwrap();
        assert_eq!(repository(&sub), Some(repo.clone()));
        assert!(!withheld(&sub));
        DISTRUSTED.lock().unwrap().push(repo.clone());
        assert!(withheld(&sub) && withheld(&repo));
        assert!(crate::git::exec(&repo, &["status"]).is_err());
        accept(&repo);
        assert!(!withheld(&repo) && crate::git::exec(&repo, &["status"]).is_ok());
        DISTRUSTED.lock().unwrap().retain(|d| *d != repo);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_linked_worktree_follows_its_main_repository() {
        let dir = folder("linked");
        let (main, tree) = (dir.join("main"), dir.join("tree"));
        init(&main);
        let git = |args: &[&str]| assert!(std::process::Command::new("git").args(["-c", "user.name=a", "-c", "user.email=a@b"]).args(args).current_dir(&main).output().unwrap().status.success());
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&["worktree", "add", "-q", "../tree"]);
        DISTRUSTED.lock().unwrap().push(tree.clone());
        assert!(!withheld(&tree));
        DISTRUSTED.lock().unwrap().push(main.clone());
        assert!(withheld(&tree));
        DISTRUSTED.lock().unwrap().retain(|d| *d != main && *d != tree);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_is_known_by_its_files() {
        let dir = folder("project");
        let inner = dir.join("a").join("b");
        std::fs::create_dir_all(&inner).unwrap();
        assert!(project(&inner).is_none_or(|found| !found.starts_with(&dir)));
        std::fs::write(dir.join("a").join("Cargo.toml"), "").unwrap();
        assert_eq!(project(&inner), Some(dir.join("a")));
        std::fs::write(inner.join("x.csproj"), "").unwrap();
        assert_eq!(project(&inner), Some(inner.clone()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_open_untrusted_folders_block() {
        let roots = [PathBuf::from("/w/safe"), PathBuf::from("/w/repo/sub")];
        let blocked = |path: &str| blocks(&roots, |root| root == roots[0], Path::new(path));
        assert!(blocked("/w/repo/sub/x") && blocked("/w/repo"));
        assert!(!blocked("/w/safe/x") && !blocked("/elsewhere"));
    }

    #[test]
    fn trust_covers_subfolders_but_not_siblings() {
        let list = vec![PathBuf::from("/home/a/code")];
        assert!(covers(&list, Path::new("/home/a/code")));
        assert!(covers(&list, Path::new("/home/a/code/x/")));
        assert!(!covers(&list, Path::new("/home/a/codex")));
        assert!(!covers(&list, Path::new("/home/a")));
        assert!(holds(&list, Path::new("/home/a")) && !holds(&list, Path::new("/home/a/code/x")));
        assert_eq!(covers(&[PathBuf::from("C:\\Work")], Path::new("c:/work/app")), cfg!(windows));
    }

    #[test]
    fn an_untrusted_workspace_folder_blocks_git_until_it_is_trusted() {
        let roots = [PathBuf::from("/work/new"), PathBuf::from("/work/mine")];
        let blocked = |list: &[PathBuf], dir: &str| blocks(&roots, |d| covers(list, d), Path::new(dir));
        let list = [PathBuf::from("/work/mine")];
        assert!(blocked(&list, "/work/new") && blocked(&list, "/work/new/src"));
        assert!(!blocked(&list, "/work/mine/src") && !blocked(&list, "/elsewhere"));
        assert!(!blocked(&[PathBuf::from("/work")], "/work/new/src"));
    }
}
