use crate::app::strip_unc;
use crate::util::normalize;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf, Prefix};

pub type Seen = RefCell<HashMap<PathBuf, Option<PathBuf>>>;

const HOPS: usize = 64;

fn remote(path: &Path) -> bool {
    let Some(Component::Prefix(prefix)) = path.components().next() else { return false };
    match prefix.kind() {
        Prefix::Disk(_) | Prefix::VerbatimDisk(_) => false,
        Prefix::Verbatim(name) => !name.to_string_lossy().to_lowercase().starts_with("volume{"),
        _ => crate::wsl::parse(&strip_unc(path.to_path_buf())).is_none(),
    }
}

fn start(path: &Path) -> Option<String> {
    let path = strip_unc(path.to_path_buf());
    path.components().next().map(|part| part.as_os_str().to_string_lossy().to_lowercase())
}

fn follow(path: &Path, root: &Path, read: &dyn Fn(&Path) -> Option<PathBuf>) -> Option<PathBuf> {
    let home = start(path);
    let mut path = path.to_path_buf();
    for _ in 0..HOPS {
        let mut at = PathBuf::new();
        let mut parts = path.components();
        let mut target = None;
        while target.is_none() && let Some(part) = parts.next() {
            at.push(part);
            if matches!(part, Component::Normal(_)) && !root.starts_with(&at) {
                target = read(&at);
            }
        }
        let target = at.parent().unwrap_or(&at).join(target?);
        if remote(&target) && start(&target) != home {
            return Some(target);
        }
        path = normalize(&target.join(parts.as_path()));
    }
    Some(path)
}

pub fn away(path: &Path, root: &Path, seen: &Seen) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    follow(path, root, &|at| seen.borrow_mut().entry(at.to_path_buf()).or_insert_with(|| std::fs::read_link(at).ok()).clone())
}

#[cfg(windows)]
fn folder_link(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|meta| std::os::windows::fs::FileTypeExt::is_symlink_dir(&meta.file_type()))
}

#[cfg(not(windows))]
fn folder_link(path: &Path) -> bool {
    path.is_dir()
}

pub fn is_dir(path: &Path, root: &Path, seen: &Seen) -> bool {
    if away(path, root, seen).is_some() { folder_link(path) } else { path.is_dir() }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_link_chain_to_another_computer_is_found_without_going_there() {
        let links = [
            (r"C:\ws\plain", r"D:\data"),
            (r"C:\ws\share", r"\\host\share\docs"),
            (r"C:\ws\raw", r"\\?\UNC\host\share"),
            (r"C:\ws\device", r"\\?\GLOBALROOT\Device\Mup\host\share"),
            (r"C:\ws\dot", r"\\.\UNC\host\share"),
            (r"C:\ws\two", r"sub\..\share"),
            (r"C:\ws\inner", r"two\deep"),
            (r"C:\ws\linux", r"\\wsl.localhost\Ubuntu\home"),
            (r"C:\ws\volume", r"\\?\Volume{1b2c}\x"),
            (r"C:\ws\loop", r"loop"),
            (r"D:\data\far", r"\\host\share"),
            (r"C:\opened", r"\\host\share"),
            (r"\\host\share\same", r"\\HOST\share\other"),
        ];
        let read = |at: &Path| links.iter().find(|(from, _)| Path::new(from) == at).map(|(_, to)| PathBuf::from(to));
        let away = |path: &str, root: &str| follow(Path::new(path), Path::new(root), &read).is_some();
        for path in ["share", "raw", "device", "dot", "two", "inner", r"share\below", r"plain\far", "loop"] {
            assert!(away(&format!(r"C:\ws\{path}"), r"C:\ws"), "{path}");
        }
        for path in ["plain", r"plain\near", "linux", "volume", "normal"] {
            assert!(!away(&format!(r"C:\ws\{path}"), r"C:\ws"), "{path}");
        }
        assert!(!away(r"C:\opened\folder", r"C:\opened") && !away(r"\\host\share\same", r"\\host\share"));
    }
}
