use crate::app::Halo;
use crate::command::Command;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

#[derive(Clone, Debug, PartialEq)]
pub struct Interpreter {
    pub path: PathBuf,
    pub version: String,
    pub source: &'static str,
}

impl Interpreter {
    pub fn label(&self) -> String {
        let version = if self.version.is_empty() { "Python".to_owned() } else { self.version.clone() };
        match env_root(&self.path).and_then(|(root, _)| root.file_name().map(|n| n.to_string_lossy().into_owned())) {
            Some(name) => format!("{version} ('{name}')"),
            None => version,
        }
    }
}

type Key = (Option<PathBuf>, Option<PathBuf>, String, [bool; 3]);

#[derive(Default)]
pub struct Python {
    key: Option<Key>,
    pub current: Option<PathBuf>,
    pub label: Option<String>,
    label_rx: Option<Receiver<String>>,
    found_rx: Option<Receiver<Vec<Interpreter>>>,
}

pub fn python_in(prefix: &Path) -> Option<PathBuf> {
    ["Scripts/python.exe", "bin/python", "python.exe", "bin/python3"].iter().map(|p| prefix.join(p)).find(|p| p.symlink_metadata().is_ok())
}

pub fn env_root(python: &Path) -> Option<(PathBuf, bool)> {
    let dir = python.parent()?;
    let up = if matches!(dir.file_name()?.to_str()?, "Scripts" | "bin") { dir.parent()? } else { dir };
    if up.join("pyvenv.cfg").is_file() {
        return Some((up.to_path_buf(), false));
    }
    up.join("conda-meta").is_dir().then(|| (up.to_path_buf(), true))
}

fn cfg_version(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("pyvenv.cfg")).ok()?;
    let value = |key: &str| text.lines().find_map(|l| l.split_once('=').filter(|(k, _)| k.trim() == key).map(|(_, v)| v.trim().to_owned()));
    value("version").or_else(|| value("version_info"))
}

pub fn version_of(python: &Path) -> String {
    if let Some(version) = env_root(python).filter(|e| !e.1).and_then(|(root, _)| cfg_version(&root)) {
        return version;
    }
    let (program, args) = crate::wsl::wrap(python.parent(), &crate::wsl::shell_path(python), &["--version".to_owned()]);
    let Ok(out) = crate::terminal::hidden_command(&program).args(args).output() else { return String::new() };
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    text.lines().find_map(|l| l.trim().strip_prefix("Python ")).unwrap_or_default().trim().to_owned()
}

pub fn auto(root: &Path) -> Option<PathBuf> {
    let found: Vec<PathBuf> = [".venv", "venv"].iter().filter_map(|name| python_in(&root.join(name))).collect();
    (found.len() == 1).then(|| found[0].clone())
}

pub fn resolve(chosen: Option<&Path>, default: &str, root: Option<&Path>, trusted: bool) -> Option<PathBuf> {
    let folder = root.map(|r| r.to_string_lossy().into_owned()).unwrap_or_default();
    let default = default.trim().replace("${workspaceFolder}", &folder);
    let found = chosen.map(Path::to_path_buf).or_else(|| (!default.is_empty()).then(|| PathBuf::from(default))).or_else(|| root.and_then(auto));
    found.filter(|python| trusted || root.is_none_or(|root| !python.starts_with(root)))
}

fn output(program: &str, args: &[&str]) -> String {
    crate::terminal::hidden_command(program).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

pub fn candidates(roots: &[PathBuf]) -> Vec<(PathBuf, &'static str)> {
    let mut found: Vec<(PathBuf, &'static str)> = vec![];
    for root in roots {
        for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let dir = entry.path();
            let named = matches!(entry.file_name().to_str(), Some(".venv" | "venv" | "env"));
            if (named || dir.join("pyvenv.cfg").is_file()) && let Some(python) = python_in(&dir) {
                found.push((python, "Workspace"));
            }
        }
    }
    if let Some((distro, _)) = roots.first().and_then(|r| crate::wsl::parse(r)) {
        let (program, args) = crate::wsl::wrap(roots.first().map(PathBuf::as_path), "sh", &["-lc".into(), "command -v python3; command -v python".into()]);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        found.extend(output(&program, &args).lines().filter(|l| l.starts_with('/')).map(|l| (crate::wsl::to_windows(&distro, l.trim()), "PATH")));
        return dedupe(found);
    }
    for var in ["VIRTUAL_ENV", "CONDA_PREFIX"] {
        found.extend(std::env::var_os(var).and_then(|p| python_in(Path::new(&p))).map(|p| (p, "Environment")));
    }
    let home = dirs::home_dir().unwrap_or_default();
    let conda = crate::lsp::find_program("conda").map(|c| output(&c.to_string_lossy(), &["env", "list", "--json"])).unwrap_or_default();
    let mut envs: Vec<PathBuf> = serde_json::from_str::<serde_json::Value>(&conda).ok().and_then(|v| v["envs"].as_array().cloned()).unwrap_or_default().iter().filter_map(|e| e.as_str().map(PathBuf::from)).collect();
    if envs.is_empty() {
        envs = std::fs::read_to_string(home.join(".conda/environments.txt")).unwrap_or_default().lines().filter(|l| !l.trim().is_empty()).map(|l| PathBuf::from(l.trim())).collect();
    }
    found.extend(envs.iter().filter_map(|e| python_in(e)).map(|p| (p, "Conda")));
    for versions in [home.join(".pyenv/versions"), home.join(".pyenv/pyenv-win/versions")] {
        found.extend(std::fs::read_dir(versions).into_iter().flatten().flatten().filter_map(|e| python_in(&e.path())).map(|p| (p, "Pyenv")));
    }
    if cfg!(windows) {
        found.extend(output("py", &["-0p"]).lines().filter_map(|l| l.find(":\\").filter(|i| *i > 0).map(|i| (PathBuf::from(l[i - 1..].trim()), "py launcher"))));
    }
    for name in ["python3", "python"] {
        found.extend(crate::lsp::find_program(name).map(|p| (p, "PATH")));
    }
    dedupe(found)
}

fn dedupe(found: Vec<(PathBuf, &'static str)>) -> Vec<(PathBuf, &'static str)> {
    let mut seen = std::collections::HashSet::new();
    found.into_iter().filter(|(p, _)| seen.insert(p.to_string_lossy().to_lowercase())).collect()
}

pub fn activation(python: &Path, inherited: &str, windows: bool) -> Vec<(String, String)> {
    let Some((root, conda)) = env_root(python) else { return vec![] };
    let (sep, slash) = if windows { (";", "\\") } else { (":", "/") };
    let base = root.to_string_lossy().trim_end_matches(['/', '\\']).to_owned();
    let sub = |rest: &str| if rest.is_empty() { base.clone() } else { format!("{base}{slash}{}", rest.replace('/', slash)) };
    let dirs: Vec<String> = match (conda, windows) {
        (false, true) => vec![sub("Scripts")],
        (true, true) => ["", "Library/mingw-w64/bin", "Library/usr/bin", "Library/bin", "Scripts", "bin"].map(sub).into(),
        _ => vec![sub("bin")],
    };
    let path = dirs.into_iter().chain((!inherited.is_empty()).then(|| inherited.to_owned())).collect::<Vec<_>>().join(sep);
    let mut env = vec![("PATH".to_owned(), path), ("PYTHONHOME".to_owned(), String::new())];
    match conda {
        true => env.extend([("CONDA_PREFIX".to_owned(), base.clone()), ("CONDA_DEFAULT_ENV".to_owned(), root.file_name().unwrap_or_default().to_string_lossy().into_owned())]),
        false => env.push(("VIRTUAL_ENV".to_owned(), base)),
    }
    env
}

pub fn is_python(path: Option<&Path>) -> bool {
    path.and_then(|p| p.extension()).is_some_and(|e| e.eq_ignore_ascii_case("py") || e.eq_ignore_ascii_case("pyi"))
}

impl Halo {
    fn python_folder(&self) -> Option<PathBuf> {
        let active = self.editors.active_path();
        active.as_deref().and_then(|p| self.session.workspace.owner_path(p)).or_else(|| self.session.workspace.first()).or_else(|| self.session.folder.clone())
    }

    pub(crate) fn python_frame(&mut self, ctx: &eframe::egui::Context) {
        let folder = self.python_folder();
        let chosen = folder.as_ref().and_then(|f| self.session.python.get(f)).cloned();
        let trusted = folder.as_deref().is_none_or(crate::trust::trusted);
        let key = (folder.clone(), chosen.clone(), self.settings.python_default_interpreter.clone(), [self.settings.python_activate_environment, trusted, crate::login_path::found()]);
        if self.python.key.as_ref() != Some(&key) {
            self.python.key = Some(key);
            let current = resolve(chosen.as_deref(), &self.settings.python_default_interpreter, folder.as_deref(), trusted);
            let wsl = folder.as_deref().and_then(crate::wsl::parse).is_some();
            let inherited = crate::login_path::text();
            self.bottom.env = match current.as_deref() {
                Some(python) if self.settings.python_activate_environment && !wsl => activation(python, &inherited, cfg!(windows)),
                _ => vec![],
            };
            self.editors.lsp.set_python(current.as_ref().map(|p| crate::wsl::shell_path(p)));
            self.python.label = None;
            self.python.label_rx = current.clone().map(|python| {
                let (tx, rx) = channel();
                let wake = ctx.clone();
                std::thread::spawn(move || {
                    let label = Interpreter { version: version_of(&python), path: python, source: "" }.label();
                    let _ = tx.send(label);
                    wake.request_repaint();
                });
                rx
            });
            self.python.current = current;
        }
        if self.editors.python != self.python.current || self.editors.python_label != self.python.label {
            self.editors.python.clone_from(&self.python.current);
            self.editors.python_label.clone_from(&self.python.label);
        }
        if let Some(label) = self.python.label_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            (self.python.label, self.python.label_rx) = (Some(label), None);
        }
        if let Some(found) = self.python.found_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.python.found_rx = None;
            let current = self.python.current.clone();
            let mut items: Vec<crate::search::Choice> = found
                .into_iter()
                .map(|i| {
                    let mark = if current.as_ref() == Some(&i.path) { "current, " } else { "" };
                    (i.label(), format!("{mark}{}: {}", i.source, i.path.display()), Command::SetPythonInterpreter(Some(i.path)))
                })
                .collect();
            items.push(("Enter interpreter path...".into(), "Pick a python executable".into(), Command::BrowsePythonInterpreter));
            items.push(("Clear selection".into(), "Use python.defaultInterpreterPath or the workspace .venv".into(), Command::SetPythonInterpreter(None)));
            self.search.pick("Select a Python interpreter", items);
        }
    }

    pub(crate) fn python_exec(&mut self, cmd: &Command, ctx: &eframe::egui::Context) -> bool {
        match cmd {
            Command::SelectPythonInterpreter => {
                let roots = self.session.workspace.roots();
                let mut roots = if roots.is_empty() { self.session.folder.clone().into_iter().collect() } else { roots };
                roots.retain(|root| crate::trust::trusted(root));
                let (tx, rx) = channel();
                let wake = ctx.clone();
                std::thread::spawn(move || {
                    let found = candidates(&roots).into_iter().map(|(path, source)| Interpreter { version: version_of(&path), path, source }).collect();
                    let _ = tx.send(found);
                    wake.request_repaint();
                });
                self.python.found_rx = Some(rx);
                crate::ui::notify_info("Looking for Python interpreters...");
            }
            Command::BrowsePythonInterpreter => {
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    self.cmds.push(Command::SetPythonInterpreter(Some(path)));
                }
            }
            Command::SetPythonInterpreter(path) => {
                let Some(folder) = self.python_folder() else {
                    crate::ui::notify_info("Open a folder to choose its Python interpreter.");
                    return true;
                };
                match path {
                    Some(path) => self.session.python.insert(folder, path.clone()),
                    None => self.session.python.remove(&folder),
                };
                self.session.save();
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn venv(dir: &Path, windows: bool) -> PathBuf {
        std::fs::create_dir_all(dir.join(if windows { "Scripts" } else { "bin" })).unwrap();
        std::fs::write(dir.join("pyvenv.cfg"), "home = /usr/bin\nversion = 3.12.4\n").unwrap();
        let python = dir.join(if windows { "Scripts/python.exe" } else { "bin/python" });
        std::fs::write(&python, "").unwrap();
        python
    }

    #[test]
    fn finds_workspace_venvs_and_activates_them_in_terminals() {
        let root = std::env::temp_dir().join(format!("halo-python-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let win = venv(&root.join(".venv"), true);
        let posix = venv(&root.join("tools"), false);
        std::fs::create_dir_all(root.join("src")).unwrap();
        let found: Vec<PathBuf> = candidates(std::slice::from_ref(&root)).into_iter().filter(|(_, s)| *s == "Workspace").map(|(p, _)| p).collect();
        assert!(found.contains(&win) && found.contains(&posix) && found.len() == 2, "{found:?}");
        assert_eq!(version_of(&win), "3.12.4");
        assert_eq!(Interpreter { path: win.clone(), version: "3.12.4".into(), source: "" }.label(), "3.12.4 ('.venv')");
        assert_eq!(auto(&root), Some(win.clone()));
        assert_eq!(resolve(None, "", Some(&root), true), Some(win.clone()));
        assert_eq!(resolve(None, "", Some(&root), false), None);
        assert_eq!(resolve(Some(&posix), "${workspaceFolder}/x/python", Some(&root), false), None);
        assert_eq!(resolve(Some(Path::new("/usr/bin/python3")), "", Some(&root), false), Some(PathBuf::from("/usr/bin/python3")));
        assert_eq!(resolve(Some(&posix), "", Some(&root), true), Some(posix.clone()));
        assert_eq!(resolve(None, "${workspaceFolder}/x/python", Some(&root), true), Some(PathBuf::from(format!("{}/x/python", root.display()))));

        let base = root.join(".venv").to_string_lossy().into_owned();
        let env = activation(&win, r"C:\Windows", true);
        assert_eq!(env, [("PATH".into(), format!(r"{base}\Scripts;C:\Windows")), ("PYTHONHOME".into(), String::new()), ("VIRTUAL_ENV".into(), base)]);
        let base = root.join("tools").to_string_lossy().into_owned();
        let env = activation(&posix, "/usr/bin", false);
        assert_eq!(env[0], ("PATH".into(), format!("{base}/bin:/usr/bin")));
        assert_eq!(env[2], ("VIRTUAL_ENV".into(), base));

        let conda = root.join("envs").join("ml");
        std::fs::create_dir_all(conda.join("conda-meta")).unwrap();
        std::fs::write(conda.join("python.exe"), "").unwrap();
        let env = activation(&conda.join("python.exe"), "P", true);
        let c = conda.to_string_lossy();
        assert_eq!(env[0].1, format!(r"{c};{c}\Library\mingw-w64\bin;{c}\Library\usr\bin;{c}\Library\bin;{c}\Scripts;{c}\bin;P"));
        assert!(env.contains(&("CONDA_DEFAULT_ENV".into(), "ml".into())) && env.contains(&("CONDA_PREFIX".into(), c.into_owned())));
        assert!(activation(Path::new("/usr/bin/python3"), "", false).is_empty());

        let session = crate::settings::Session { python: [(root.clone(), posix.clone())].into(), ..Default::default() };
        let back: crate::settings::Session = serde_json::from_str(&serde_json::to_string(&session).unwrap()).unwrap();
        assert_eq!(back.python.get(&root), Some(&posix));
        let _ = std::fs::remove_dir_all(&root);
    }
}
