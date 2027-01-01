use crate::explorer::links;
use std::path::{Path, PathBuf};

#[derive(Default, Debug, PartialEq)]
pub struct Selection {
    pub paths: Vec<PathBuf>,
    pub anchor: Option<PathBuf>,
    pub cursor: Option<PathBuf>,
}

impl Selection {
    pub fn set(&mut self, path: PathBuf) {
        self.paths = vec![path.clone()];
        self.anchor = Some(path.clone());
        self.cursor = Some(path);
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn toggle(&mut self, path: PathBuf) {
        match self.paths.iter().position(|p| *p == path) {
            Some(i) => drop(self.paths.remove(i)),
            None => self.paths.push(path.clone()),
        }
        self.anchor = Some(path.clone());
        self.cursor = Some(path);
    }

    pub fn range(&mut self, order: &[PathBuf], to: PathBuf) {
        let at = |p: &PathBuf| order.iter().position(|o| o == p);
        let (Some(from), Some(end)) = (self.anchor.as_ref().and_then(at), at(&to)) else { return self.set(to) };
        self.paths = order[from.min(end)..=from.max(end)].to_vec();
        self.cursor = Some(to);
    }

    pub fn all(&mut self, order: &[PathBuf]) {
        self.paths = order.to_vec();
        self.anchor = order.first().cloned();
        self.cursor = order.last().cloned();
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.paths.iter().any(|p| p == path)
    }

    pub fn is_multiple(&self) -> bool {
        self.paths.len() > 1
    }
}

pub fn top_level(paths: &[PathBuf]) -> Vec<PathBuf> {
    let all: std::collections::HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
    paths.iter().filter(|p| !p.ancestors().skip(1).any(|a| all.contains(a))).cloned().collect()
}

pub fn unique_name(dir: &Path, name: &str, is_dir: bool, taken: &dyn Fn(&Path) -> bool) -> PathBuf {
    let first = dir.join(name);
    if !taken(&first) {
        return first;
    }
    let path = Path::new(name);
    let (stem, ext) = match path.extension().filter(|_| !is_dir) {
        Some(ext) => (path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), format!(".{}", ext.to_string_lossy())),
        None => (name.to_owned(), String::new()),
    };
    (1..)
        .map(|n| if n == 1 { format!("{stem} copy{ext}") } else { format!("{stem} copy {n}{ext}") })
        .map(|candidate| dir.join(candidate))
        .find(|candidate| !taken(candidate))
        .unwrap_or(first)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub from: PathBuf,
    pub to: PathBuf,
    pub replace: bool,
}

fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn is_dir(path: &Path) -> bool {
    links::is_dir(path, path.parent().unwrap_or(path), &Default::default())
}

fn folded(path: &Path) -> PathBuf {
    match cfg!(any(windows, target_os = "macos")) && crate::wsl::parse(path).is_none() {
        true => PathBuf::from(path.to_string_lossy().to_lowercase()),
        false => path.to_path_buf(),
    }
}

fn inside(path: &Path, dir: &Path) -> bool {
    folded(path).starts_with(folded(dir))
}

pub fn plan(sources: &[PathBuf], dir: &Path, cut: bool) -> (Vec<Job>, Vec<String>) {
    let mut jobs: Vec<Job> = vec![];
    let mut errors = vec![];
    let sources = top_level(sources);
    let moving: Vec<(PathBuf, String)> = sources.iter().map(|source| (folded(source), crate::util::file_name(source))).collect();
    let mut planned = std::collections::HashSet::new();
    for from in sources {
        let Some(name) = from.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
        if !exists(&from) {
            errors.push(format!("\"{name}\" no longer exists."));
        } else if inside(dir, &from) && (cut || is_dir(&from)) {
            let verb = if cut { "move" } else { "copy" };
            errors.push(format!("Cannot {verb} \"{name}\" into itself."));
        } else if cut {
            let to = dir.join(&name);
            if folded(&to) == folded(&from) {
                continue;
            }
            if !planned.insert(folded(&to)) {
                errors.push(format!("Another item named \"{name}\" is already being moved here."));
                continue;
            }
            let replace = exists(&to);
            let old = folded(&to);
            if let Some((_, held)) = moving.iter().find(|(source, _)| replace && *source != old && source.starts_with(&old)) {
                errors.push(format!("Cannot replace \"{name}\", because \"{held}\", which is being moved, is inside it."));
                continue;
            }
            jobs.push(Job { replace, from, to });
        } else {
            let to = unique_name(dir, &name, is_dir(&from), &|p| exists(p) || planned.contains(&folded(p)));
            planned.insert(folded(&to));
            jobs.push(Job { from, to, replace: false });
        }
    }
    (jobs, errors)
}

pub fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.starts_with(from) {
        return Err(std::io::Error::other("a folder cannot be copied into itself"));
    }
    let mut failed = vec![];
    copy_into(from, to, &mut failed);
    match failed.as_slice() {
        [] => Ok(()),
        [(path, error)] if path == from => Err(std::io::Error::new(error.kind(), error.to_string())),
        [(path, error), ..] => {
            let count = if failed.len() == 1 { "1 item was".to_owned() } else { format!("{} items were", failed.len()) };
            Err(std::io::Error::other(format!("{count} left out, the first is {}: {error}", path.display())))
        }
    }
}

fn copy_into(from: &Path, to: &Path, failed: &mut Vec<(PathBuf, std::io::Error)>) {
    let done = (|| {
        let kind = from.symlink_metadata()?.file_type();
        if kind.is_symlink() {
            return copy_link(from, to);
        }
        if !kind.is_dir() {
            return std::fs::copy(from, to).map(drop);
        }
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            copy_into(&entry.path(), &to.join(entry.file_name()), failed);
        }
        Ok(())
    })();
    if let Err(error) = done {
        failed.push((from.to_path_buf(), error));
    }
}

#[cfg(unix)]
fn copy_link(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(std::fs::read_link(from)?, to)
}

#[cfg(windows)]
fn copy_link(from: &Path, to: &Path) -> std::io::Result<()> {
    let target = std::fs::read_link(from)?;
    let away = links::away(from, from.parent().unwrap_or(from), &Default::default()).is_some();
    match is_dir(from) {
        true => std::os::windows::fs::symlink_dir(target, to),
        false => std::os::windows::fs::symlink_file(target, to).or_else(|error| if away { Err(error) } else { std::fs::copy(from, to).map(drop) }),
    }
}

fn remove(path: &Path) -> std::io::Result<()> {
    let meta = path.symlink_metadata()?;
    #[cfg(windows)]
    {
        if let Some((distro, linux)) = crate::wsl::parse(path) {
            if linux == "/" {
                return Err(std::io::Error::other("refusing to delete the distro root"));
            }
            let out = crate::terminal::hidden_command("wsl.exe").args(["-d", &distro, "-e", "rm", "-rf", "--", &linux]).output()?;
            return if out.status.success() { Ok(()) } else { Err(std::io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_owned())) };
        }
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        const DIRECTORY: u32 = 0x10;
        if meta.file_attributes() & REPARSE_POINT != 0 {
            return if meta.file_attributes() & DIRECTORY != 0 { std::fs::remove_dir(path) } else { std::fs::remove_file(path) };
        }
    }
    if meta.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }
}

fn move_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {}
        result => return result,
    }
    copy_tree(from, to)?;
    remove(from)
}

pub fn recyclable(path: &Path) -> bool {
    !cfg!(windows) || crate::wsl::parse(path).is_none()
}

fn replace(from: &Path, to: &Path) -> std::io::Result<()> {
    let (dir, name) = (to.parent().unwrap_or(to), format!(".{}.halo-move", crate::util::file_name(to)));
    let held = unique_name(dir, &name, true, &exists);
    let moved = match std::fs::rename(from, &held) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
            if let Err(error) = copy_tree(from, &held) {
                let _ = remove(&held);
                return Err(error);
            }
            false
        }
        Err(error) => return Err(error),
    };
    let swapped = match recyclable(to) {
        true => trash::delete(to).map_err(std::io::Error::other),
        false => remove(to),
    };
    if let Err(error) = swapped.and_then(|_| if exists(to) { Err(std::io::Error::other("the old item is still there")) } else { std::fs::rename(&held, to) }) {
        let back = if moved { std::fs::rename(&held, from) } else { remove(&held) };
        let kept = if back.is_err() { format!(". The new item is at {}", held.display()) } else { String::new() };
        return Err(std::io::Error::other(format!("the old item could not be replaced: {error}{kept}")));
    }
    if moved { Ok(()) } else { remove(from).map_err(|error| std::io::Error::other(format!("it was copied, but the original could not be removed: {error}"))) }
}

#[derive(Default, Debug)]
pub struct Done {
    pub cut: bool,
    pub done: Vec<(PathBuf, PathBuf)>,
    pub removed: Vec<PathBuf>,
    pub remaining: Vec<PathBuf>,
    pub errors: Vec<String>,
}

pub fn trash(paths: Vec<PathBuf>) -> Done {
    let (recyclable, mut left): (Vec<_>, Vec<_>) = paths.into_iter().partition(|path| recyclable(path));
    let mut removed = vec![];
    if !recyclable.is_empty() && trash::delete_all(&recyclable).is_ok() {
        removed = recyclable;
    } else {
        let alone = recyclable.len() == 1;
        for path in recyclable {
            match !alone && exists(&path) && trash::delete(&path).is_ok() {
                true => removed.push(path),
                false => left.push(path),
            }
        }
    }
    let mut out = trash_failed(left);
    out.removed.extend(removed);
    out
}

pub fn trash_failed(paths: Vec<PathBuf>) -> Done {
    let mut out = Done::default();
    for path in paths {
        match path.symlink_metadata() {
            Ok(_) => out.remaining.push(path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => out.removed.push(path),
            Err(e) => out.errors.push(format!("Could not check {} after moving it to the trash failed: {e}", path.display())),
        }
    }
    out
}

pub fn delete_permanently(paths: Vec<PathBuf>) -> Done {
    let mut out = Done::default();
    for path in paths {
        match remove(&path) {
            Ok(()) => out.removed.push(path),
            Err(e) => out.errors.push(format!("Could not permanently delete {}: {e}", path.display())),
        }
    }
    out
}

pub fn run(jobs: Vec<Job>, cut: bool) -> Done {
    let mut out = Done { cut, ..Done::default() };
    for job in jobs {
        let name = job.from.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let result = (|| {
            if job.replace && exists(&job.to) {
                return replace(&job.from, &job.to);
            }
            if exists(&job.to) {
                return Err(std::io::Error::other("an item with this name is already there"));
            }
            if cut { move_tree(&job.from, &job.to) } else { copy_tree(&job.from, &job.to) }
        })();
        match result {
            Ok(()) => out.done.push((job.from, job.to)),
            Err(error) => out.errors.push(format!("Could not {} \"{name}\": {error}", if cut { "move" } else { "copy" })),
        }
    }
    out
}

pub fn fuzzy(query: &str, name: &str) -> Option<Vec<usize>> {
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let query: Vec<char> = query.chars().map(lower).collect();
    let name: Vec<char> = name.chars().map(lower).collect();
    if query.is_empty() {
        return None;
    }
    if let Some(start) = name.windows(query.len()).position(|w| w == query.as_slice()) {
        return Some((start..start + query.len()).collect());
    }
    let mut hits = Vec::with_capacity(query.len());
    let mut wanted = query.iter();
    let mut next = wanted.next();
    for (i, c) in name.iter().enumerate() {
        if Some(c) == next {
            hits.push(i);
            next = wanted.next();
        }
    }
    next.is_none().then_some(hits)
}

pub fn filter_rows(query: &str, rows: &[(usize, &str)]) -> (Vec<Option<Vec<usize>>>, Vec<bool>) {
    let hits: Vec<Option<Vec<usize>>> = rows.iter().map(|(_, name)| fuzzy(query, name)).collect();
    let mut keep = vec![false; rows.len()];
    let mut below = vec![false; rows.iter().map(|r| r.0).max().map_or(0, |d| d + 1)];
    for i in (0..rows.len()).rev() {
        let depth = rows[i].0;
        keep[i] = hits[i].is_some() || below[depth];
        below[depth] = false;
        if keep[i] {
            below[..depth].fill(true);
        }
    }
    (hits, keep)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-explorer-ops-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn selection_toggles_and_extends_ranges() {
        let order = paths(&["a", "b", "c", "d", "e"]);
        let mut sel = Selection::default();
        sel.set("b".into());
        sel.toggle("d".into());
        assert_eq!(sel.paths, paths(&["b", "d"]));
        sel.toggle("b".into());
        assert_eq!(sel.paths, paths(&["d"]));
        assert!(sel.contains(Path::new("d")) && !sel.contains(Path::new("b")));
        sel.set("b".into());
        sel.range(&order, "d".into());
        assert_eq!(sel.paths, paths(&["b", "c", "d"]));
        sel.range(&order, "a".into());
        assert_eq!(sel.paths, paths(&["a", "b"]));
        assert_eq!(sel.anchor, Some("b".into()));
        assert_eq!(sel.cursor, Some("a".into()));
        sel.all(&order);
        assert_eq!(sel.paths.len(), 5);
        let mut none = Selection::default();
        none.range(&order, "c".into());
        assert_eq!(none.paths, paths(&["c"]));
    }

    #[test]
    fn permanently_deletes_files_and_nonempty_folders_and_reports_failures() {
        let dir = temp("permanent");
        let (file, folder, missing) = (dir.join("file"), dir.join("folder"), dir.join("missing"));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("child"), "data").unwrap();
        std::fs::write(&file, "data").unwrap();
        let done = delete_permanently(vec![file.clone(), missing, folder.clone()]);
        assert_eq!(done.removed, [file, folder]);
        assert_eq!(done.errors.len(), 1);
        assert!(done.errors[0].contains("missing"));
        assert!(done.remaining.is_empty() && dir.read_dir().unwrap().next().is_none());
        std::fs::remove_dir(dir).unwrap();
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn permanent_delete_leaves_link_targets_intact() {
        let dir = temp("permanent-link");
        let (target, link) = (dir.join("target"), dir.join("link"));
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("child"), "keep").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &link).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(&link).arg(&target).output().unwrap().status.success());
        let done = delete_permanently(vec![link.clone()]);
        assert!(done.errors.is_empty());
        assert_eq!(done.removed, std::slice::from_ref(&link));
        assert!(link.symlink_metadata().is_err() && target.join("child").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_move_that_is_refused_changes_nothing() {
        let dir = temp("refused-move");
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::create_dir(&from).unwrap();
        for file in ["a.txt", "b.txt"] {
            std::fs::write(from.join(file), file).unwrap();
        }
        assert!(move_tree(&from, &dir.join("missing").join("to")).is_err());
        assert!(!dir.join("missing").exists());
        #[cfg(windows)]
        {
            let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(from.join("b.txt")).unwrap();
            assert!(move_tree(&from, &to).is_err());
            assert!(!to.exists() && from.join("a.txt").is_file());
            drop(held);
        }
        move_tree(&from, &to).unwrap();
        assert!(!from.exists() && to.join("a.txt").is_file() && to.join("b.txt").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_link_never_stops_the_rest_of_a_copy() {
        let dir = temp("copy-link");
        let (from, to) = (dir.join("from"), dir.join("to"));
        std::fs::create_dir_all(from.join("target")).unwrap();
        for file in ["a.txt", "z.txt", "target/child"] {
            std::fs::write(from.join(file), file).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink("target", from.join("link")).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(from.join("link")).arg(from.join("target")).output().unwrap().status.success());
        let copied = copy_tree(&from, &to);
        for file in ["a.txt", "z.txt", "target/child"] {
            assert_eq!(std::fs::read_to_string(to.join(file)).unwrap(), file);
        }
        match copied {
            Ok(()) => assert!(to.join("link").symlink_metadata().unwrap().file_type().is_symlink() && to.join("link").join("child").is_file()),
            Err(error) => assert!(cfg!(windows) && error.to_string().starts_with("1 item was left out, the first is "), "{error}"),
        }
        assert!(copy_tree(&dir.join("missing"), &dir.join("x")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn permanently_deletes_nonempty_wsl_folder_with_symlinks() {
        let linux = format!("/tmp/halo-explorer-ops-wsl-{}", std::process::id());
        let script = format!("rm -rf {linux} && mkdir -p {linux}/folder/lib && echo x > {linux}/folder/lib/f && ln -s lib {linux}/folder/lib64 && printf %s \"$WSL_DISTRO_NAME\"");
        let Ok(out) = crate::terminal::hidden_command("wsl.exe").args(["-e", "sh", "-c", &script]).output() else { return };
        let distro = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !out.status.success() || distro.is_empty() {
            return;
        }
        let dir = crate::wsl::to_windows(&distro, &linux);
        let folder = dir.join("folder");
        let fresh = temp("wsl-replace").join("folder");
        std::fs::create_dir(&fresh).unwrap();
        std::fs::write(fresh.join("new"), "new").unwrap();
        let done = run(vec![Job { from: fresh.clone(), to: folder.clone(), replace: true }], true);
        assert!(done.errors.is_empty() && !fresh.exists() && !folder.join("lib").exists(), "{done:?}");
        assert_eq!(std::fs::read_to_string(folder.join("new")).unwrap(), "new");
        assert!(!recyclable(&folder) && trash(vec![folder.clone()]).remaining == [folder.clone()]);
        let done = delete_permanently(vec![folder.clone(), dir.join("missing")]);
        assert_eq!(done.removed, std::slice::from_ref(&folder));
        assert_eq!(done.errors.len(), 1);
        assert!(folder.symlink_metadata().is_err());
        delete_permanently(vec![dir]);
    }

    #[test]
    fn nested_selections_keep_only_the_outer_item() {
        let all = paths(&["x/a", "x/a/b", "x/c", "x/ab"]);
        assert_eq!(top_level(&all), paths(&["x/a", "x/c", "x/ab"]));
    }

    #[test]
    fn names_get_copy_suffixes() {
        let dir = temp("names");
        std::fs::write(dir.join("a.txt"), "").unwrap();
        std::fs::write(dir.join(".env"), "").unwrap();
        std::fs::create_dir(dir.join("v1.2")).unwrap();
        let taken = |p: &Path| exists(p);
        assert_eq!(unique_name(&dir, "new.txt", false, &taken), dir.join("new.txt"));
        assert_eq!(unique_name(&dir, "a.txt", false, &taken), dir.join("a copy.txt"));
        std::fs::write(dir.join("a copy.txt"), "").unwrap();
        assert_eq!(unique_name(&dir, "a.txt", false, &taken), dir.join("a copy 2.txt"));
        assert_eq!(unique_name(&dir, ".env", false, &taken), dir.join(".env copy"));
        assert_eq!(unique_name(&dir, "v1.2", true, &taken), dir.join("v1.2 copy"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copies_folders_and_numbers_clashes() {
        let dir = temp("copy");
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::write(dir.join("src/deep/x.rs"), "x").unwrap();
        std::fs::write(dir.join("src/a.rs"), "a").unwrap();
        std::fs::create_dir(dir.join("out")).unwrap();

        let (jobs, errors) = plan(&[dir.join("src"), dir.join("src/a.rs")], &dir.join("out"), false);
        assert!(errors.is_empty() && jobs.len() == 1);
        let done = run(jobs, false);
        assert!(done.errors.is_empty() && done.done.len() == 1);
        assert_eq!(std::fs::read_to_string(dir.join("out/src/deep/x.rs")).unwrap(), "x");
        assert!(dir.join("src/a.rs").is_file());

        let (jobs, _) = plan(&[dir.join("src")], &dir.join("out"), false);
        assert_eq!(jobs[0].to, dir.join("out/src copy"));
        run(jobs, false);
        let (jobs, _) = plan(&[dir.join("src"), dir.join("out/src")], &dir.join("out"), false);
        assert_eq!(jobs.iter().map(|j| j.to.clone()).collect::<Vec<_>>(), [dir.join("out/src copy 2"), dir.join("out/src copy 3")]);

        let (jobs, _) = plan(&[dir.join("src/a.rs")], &dir.join("src"), false);
        assert_eq!(jobs[0].to, dir.join("src/a copy.rs"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn moves_refuse_into_itself_and_flag_clashes() {
        let dir = temp("move");
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::create_dir(dir.join("c")).unwrap();
        std::fs::write(dir.join("a/f.txt"), "from a").unwrap();
        std::fs::write(dir.join("c/f.txt"), "in c").unwrap();
        std::fs::write(dir.join("g.txt"), "g").unwrap();

        let (jobs, errors) = plan(&[dir.join("a")], &dir.join("a/b"), true);
        assert!(jobs.is_empty() && errors.len() == 1 && errors[0].contains("itself"));
        let (jobs, errors) = plan(&[dir.join("a")], &dir.join("a"), true);
        assert!(jobs.is_empty() && errors.len() == 1);
        let (jobs, errors) = plan(&[dir.join("a/b")], &dir.join("a"), true);
        assert!(jobs.is_empty() && errors.is_empty());
        let (jobs, _) = plan(&[dir.join("a/f.txt")], &dir.join("c"), true);
        assert_eq!(jobs, [Job { from: dir.join("a/f.txt"), to: dir.join("c/f.txt"), replace: true }]);
        let (jobs, _) = plan(&[dir.join("g.txt"), dir.join("a/b")], &dir.join("c"), true);
        assert!(jobs.iter().all(|j| !j.replace));
        let done = run(jobs, true);
        assert!(done.errors.is_empty() && done.done.len() == 2);
        assert!(!dir.join("g.txt").exists() && dir.join("c/g.txt").is_file() && dir.join("c/b").is_dir());
        assert!(copy_tree(&dir.join("c"), &dir.join("c/b")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_item_inside_the_folder_it_would_replace_is_not_moved() {
        let dir = temp("replace-holder");
        std::fs::create_dir_all(dir.join("a/a")).unwrap();
        std::fs::create_dir_all(dir.join("other/a")).unwrap();
        std::fs::write(dir.join("a/a/keep"), "keep").unwrap();
        let (jobs, errors) = plan(&[dir.join("a/a")], &dir, true);
        assert!(jobs.is_empty() && errors.len() == 1 && errors[0].contains("inside it"), "{errors:?}");
        let (jobs, errors) = plan(&[dir.join("other/a"), dir.join("a/a/keep")], &dir, true);
        assert_eq!((jobs.len(), errors.len()), (1, 1));
        assert_eq!(jobs[0].to, dir.join("keep"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn names_that_differ_only_in_case_never_overwrite_each_other() {
        let dir = temp("case-pair");
        for (folder, name) in [("one", "README.md"), ("two", "readme.md")] {
            std::fs::create_dir(dir.join(folder)).unwrap();
            std::fs::write(dir.join(folder).join(name), folder).unwrap();
        }
        let out = dir.join("out");
        std::fs::create_dir(&out).unwrap();
        let pair = [dir.join("one/README.md"), dir.join("two/readme.md")];
        let contents = || {
            let mut all: Vec<String> = out.read_dir().unwrap().map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap()).collect();
            all.sort();
            all
        };
        let done = run(plan(&pair, &out, false).0, false);
        assert!(done.errors.is_empty());
        assert_eq!(contents(), ["one", "two"]);
        out.read_dir().unwrap().for_each(|e| std::fs::remove_file(e.unwrap().path()).unwrap());
        let forced = pair.iter().map(|from| Job { from: from.clone(), to: out.join("README.md"), replace: false }).collect();
        let done = run(forced, true);
        assert_eq!((done.done.len(), done.errors.len()), (1, 1));
        assert!(contents() == ["one"] && pair[1].is_file());
        std::fs::rename(out.join("README.md"), &pair[0]).unwrap();
        let (jobs, errors) = plan(&pair, &out, true);
        assert_eq!(jobs.len() + errors.len(), 2);
        run(jobs, true);
        assert_eq!(contents().len() + pair.iter().filter(|p| p.is_file()).count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_item_does_not_keep_the_others_out_of_the_recycle_bin() {
        let dir = temp("trash-missing");
        let (gone, file, other) = (dir.join("gone"), dir.join("file"), dir.join("other"));
        std::fs::write(&file, "").unwrap();
        std::fs::write(&other, "").unwrap();
        let done = trash(vec![gone.clone(), file.clone(), other.clone()]);
        assert!(done.remaining.is_empty() && done.errors.is_empty(), "{done:?}");
        assert_eq!(done.removed.len(), 3);
        assert!(!file.exists() && !other.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn one_locked_item_is_the_only_one_left_over() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp("trash-locked");
        let (locked, file) = (dir.join("locked"), dir.join("file"));
        std::fs::write(&locked, "").unwrap();
        std::fs::write(&file, "").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&locked).unwrap();
        let done = trash(vec![locked.clone(), file.clone()]);
        assert_eq!(done.remaining, [locked]);
        assert!(done.removed == [file.clone()] && !file.exists());
        drop(held);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn replacing_keeps_the_old_item_when_the_new_one_cannot_move() {
        let dir = temp("replace");
        let (from, to) = (dir.join("from/f.txt"), dir.join("to/f.txt"));
        for file in [&from, &to] {
            std::fs::create_dir(file.parent().unwrap()).unwrap();
            std::fs::write(file, file.parent().unwrap().file_name().unwrap().to_str().unwrap()).unwrap();
        }
        let job = || vec![Job { from: from.clone(), to: to.clone(), replace: true }];
        #[cfg(windows)]
        {
            let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(&from).unwrap();
            assert_eq!(run(job(), true).errors.len(), 1);
            assert!(from.is_file() && std::fs::read_to_string(&to).unwrap() == "to");
            drop(held);
            let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(&to).unwrap();
            assert_eq!(run(job(), true).errors.len(), 1);
            assert!(from.is_file() && std::fs::read_to_string(&to).unwrap() == "to");
            drop(held);
            assert_eq!(dir.join("to").read_dir().unwrap().count(), 1);
        }
        let done = run(job(), true);
        assert!(done.errors.is_empty(), "{done:?}");
        assert!(!from.exists() && std::fs::read_to_string(&to).unwrap() == "from");
        assert_eq!(dir.join("to").read_dir().unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fuzzy_prefers_substrings_and_needs_every_letter() {
        assert_eq!(fuzzy("main", "src_main.rs"), Some(vec![4, 5, 6, 7]));
        assert_eq!(fuzzy("MRS", "main.rs"), Some(vec![0, 5, 6]));
        assert_eq!(fuzzy("xyz", "main.rs"), None);
        assert_eq!(fuzzy("", "main.rs"), None);
        assert_eq!(fuzzy("sm", "main.rs"), None);
    }

    #[test]
    fn filter_keeps_the_parents_of_matches() {
        let rows = [(0, "src"), (1, "ui"), (2, "mod.rs"), (1, "lib.rs"), (0, "docs"), (1, "guide.md"), (0, "README.md")];
        let (hits, keep) = filter_rows("lib", &rows);
        assert_eq!(keep, [true, false, false, true, false, false, false]);
        assert_eq!(hits.iter().flatten().count(), 1);
        let (_, keep) = filter_rows("guide", &rows);
        assert_eq!(keep, [false, false, false, false, true, true, false]);
        let (_, keep) = filter_rows("md", &rows);
        assert_eq!(keep, [true, true, true, false, true, true, true]);
        let (_, keep) = filter_rows("rs", &rows);
        assert_eq!(keep, [true, true, true, true, false, false, false]);
        let (_, keep) = filter_rows("", &rows);
        assert!(keep.iter().all(|k| !k));
    }
}
