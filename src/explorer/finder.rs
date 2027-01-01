use super::{Entry, Lister, links, ops, sort_entries};
use crate::util::background;
use eframe::egui::Context;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

pub(super) const MOST: usize = 1000;

pub(super) struct Folder {
    pub entries: Vec<Entry>,
    lone: bool,
}

#[derive(Default)]
pub(super) struct Hits {
    pub folders: HashMap<PathBuf, Folder>,
    pub more: bool,
}

#[derive(Default)]
struct Listed {
    root: PathBuf,
    files: Vec<String>,
    lone: HashSet<String>,
}

struct Job<T> {
    stop: Arc<AtomicBool>,
    rx: Receiver<T>,
}

impl<T: Send + 'static> Job<T> {
    fn start(ctx: &Context, work: impl FnOnce(&AtomicBool) -> T + Send + 'static) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        Self { stop, rx: background(ctx, move || work(&flag)) }
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Finder {
    walk: Option<Job<Vec<Listed>>>,
    index: Option<Arc<Vec<Listed>>>,
    hunt: Option<Job<Option<Hits>>>,
    asked: Option<String>,
    answered: bool,
    pub stale: bool,
    pub hits: Hits,
}

impl Finder {
    pub fn walking(&self) -> bool {
        !self.answered && (self.walk.is_some() || self.hunt.is_some())
    }

    #[cfg(test)]
    pub fn settled(&self) -> bool {
        self.walk.is_none() && self.hunt.is_none() && self.index.is_some() && !self.stale
    }

    pub fn only(&self, dir: &Path) -> Option<&Entry> {
        self.hits.folders.get(dir).filter(|f| f.lone).and_then(|f| f.entries.first()).filter(|e| e.is_dir)
    }

    pub fn rest(&mut self) -> bool {
        (self.hunt, self.asked, self.answered) = (None, None, false);
        !std::mem::take(&mut self.hits).folders.is_empty()
    }

    pub fn clear(&mut self) -> bool {
        let had = !self.hits.folders.is_empty();
        if self.walk.is_some() || self.index.is_some() {
            let old = std::mem::take(self);
            std::thread::spawn(move || drop(old));
        }
        had
    }

    pub fn tick(&mut self, query: &str, lister: impl Fn() -> Lister, open: impl Fn() -> HashSet<PathBuf>, ctx: &Context) -> bool {
        match self.walk.as_ref().map(|job| job.rx.try_recv()) {
            None | Some(Err(TryRecvError::Empty)) => {}
            Some(result) => {
                (self.walk, self.asked) = (None, None);
                self.index = Some(Arc::new(result.unwrap_or_default()));
            }
        }
        if self.walk.is_none() && (self.stale || self.index.is_none()) {
            let lister = lister();
            self.stale = false;
            self.walk = Some(Job::start(ctx, move |stop| walk(&lister, stop)));
        }
        if let Some(index) = self.index.as_ref().filter(|_| self.asked.as_deref() != Some(query)) {
            let (index, lister, open, text) = (index.clone(), lister(), open(), query.to_owned());
            self.asked = Some(text.clone());
            self.hunt = Some(Job::start(ctx, move |stop| hunt(&index, &text, &lister, &open, stop)));
        }
        match self.hunt.as_ref().map(|job| job.rx.try_recv()) {
            None | Some(Err(TryRecvError::Empty)) => false,
            Some(result) => {
                (self.hunt, self.answered) = (None, true);
                self.hits = result.ok().flatten().unwrap_or_default();
                true
            }
        }
    }
}

fn new_folders<'a>(file: &'a str, last: &str) -> impl Iterator<Item = &'a str> {
    let same = file.bytes().zip(last.bytes()).take_while(|(a, b)| a == b).count();
    file.match_indices('/').map(|(at, _)| at).filter(move |at| *at >= same).map(move |at| &file[..at])
}

fn split(rel: &str) -> (&str, &str) {
    rel.rsplit_once('/').unwrap_or(("", rel))
}

fn gather(dir: &Path, prefix: &str, stop: &AtomicBool, out: &mut Vec<String>) {
    let modules: HashSet<String> = match dir.join(".gitmodules").is_file() {
        true => crate::git::run(dir, &["ls-files", "-s", "-z"])
            .map(|text| text.split('\0').filter(|line| line.starts_with("160000 ")).filter_map(|line| Some(line.split_once('\t')?.1.to_owned())).collect())
            .unwrap_or_default(),
        false => HashSet::new(),
    };
    for file in crate::search::list_files_until(dir, stop) {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let name = file.trim_end_matches('/');
        if name.len() == file.len() && !modules.contains(name) {
            out.push(format!("{prefix}{name}"));
            continue;
        }
        let (inner, before) = (dir.join(name), out.len());
        if inner.join(".git").exists() && inner.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            gather(&inner, &format!("{prefix}{name}/"), stop, out);
        }
        if out.len() == before {
            out.push(format!("{prefix}{name}"));
        }
    }
}

fn walk(lister: &Lister, stop: &AtomicBool) -> Vec<Listed> {
    lister.roots.iter().map(|root| list(root, &lister.exclude, stop)).collect()
}

fn list(root: &Path, exclude: &[String], stop: &AtomicBool) -> Listed {
    let mut files = vec![];
    gather(root, "", stop, &mut files);
    files.sort_unstable();
    files.dedup();
    let mut last = String::new();
    let mut hidden: Option<String> = None;
    files.retain(|file| {
        if stop.load(Ordering::Relaxed) || hidden.as_ref().is_some_and(|dir| file.starts_with(dir.as_str())) {
            return false;
        }
        hidden = new_folders(file, &last).find(|dir| crate::glob::excluded(exclude, dir)).map(|dir| format!("{dir}/"));
        last.clone_from(file);
        hidden.is_none() && !crate::glob::excluded(exclude, file)
    });
    let mut kids: HashMap<&str, (usize, bool)> = HashMap::new();
    let mut last = "";
    for file in &files {
        for (path, folder) in new_folders(file, last).map(|dir| (dir, true)).chain([(file.as_str(), false)]) {
            let kid = kids.entry(split(path).0).or_default();
            *kid = (kid.0 + 1, folder);
        }
        last = file;
    }
    let lone = kids.into_iter().filter(|(_, kid)| *kid == (1, true)).map(|(dir, _)| dir.to_owned()).collect();
    Listed { root: root.to_path_buf(), files, lone }
}

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Missing,
    End,
    Folder,
}

struct Tree<'a> {
    listed: &'a Listed,
    seen: &'a links::Seen,
    placed: HashMap<&'a str, Place>,
    folders: HashMap<PathBuf, Folder>,
}

impl<'a> Tree<'a> {
    fn path(&self, rel: &str) -> PathBuf {
        rel.split('/').filter(|part| !part.is_empty()).fold(self.listed.root.clone(), |path, part| path.join(part))
    }

    fn place(&mut self, rel: &'a str) -> Place {
        if let Some(place) = self.placed.get(rel) {
            return *place;
        }
        let (parent, name) = split(rel);
        let place = match parent.is_empty() || self.place(parent) == Place::Folder {
            true => self.add(parent, name),
            false => Place::Missing,
        };
        self.placed.insert(rel, place);
        place
    }

    fn add(&mut self, parent: &str, name: &str) -> Place {
        let dir = self.path(parent);
        let path = dir.join(name);
        let Ok(kind) = path.symlink_metadata().map(|meta| meta.file_type()) else { return Place::Missing };
        let root = &self.listed.root;
        let (is_dir, away) = match kind.is_symlink() {
            true => (links::is_dir(&path, root, self.seen), links::away(&path, root, self.seen).is_some()),
            false => (kind.is_dir(), false),
        };
        let lone = self.listed.lone.contains(parent);
        self.folders.entry(dir).or_insert_with(|| Folder { entries: vec![], lone }).entries.push(Entry { path, name: name.to_owned(), is_dir, away });
        if kind.is_dir() { Place::Folder } else { Place::End }
    }
}

fn hunt(index: &[Listed], query: &str, lister: &Lister, open: &HashSet<PathBuf>, stop: &AtomicBool) -> Option<Hits> {
    let (mut hits, mut count) = (Hits::default(), 0);
    for listed in index {
        let mut tree = Tree { listed, seen: &lister.seen, placed: HashMap::new(), folders: HashMap::new() };
        let mut last = "";
        'files: for file in &listed.files {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            for path in new_folders(file, last).chain([file.as_str()]) {
                let (parent, name) = split(path);
                if ops::fuzzy(query, name).is_none() {
                    continue;
                }
                if count == MOST {
                    hits.more = true;
                    break 'files;
                }
                if tree.place(path) != Place::Missing && !open.contains(&tree.path(parent)) {
                    count += 1;
                }
            }
            last = file;
        }
        for (dir, mut folder) in tree.folders {
            sort_entries(&mut folder.entries, &lister.sort);
            hits.folders.entry(dir).or_insert(folder);
        }
    }
    Some(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-finder-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, files: &[&str]) {
        for file in files {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), "x").unwrap();
        }
    }

    fn lister(root: &Path, exclude: &[&str]) -> Lister {
        Lister { roots: vec![root.to_path_buf()], exclude: exclude.iter().map(|s| (*s).to_owned()).collect(), sort: String::new(), seen: Default::default() }
    }

    fn found(lister: &Lister, query: &str) -> Vec<String> {
        let go = AtomicBool::new(false);
        let hits = hunt(&walk(lister, &go), query, lister, &HashSet::new(), &go).unwrap();
        let mut out: Vec<String> = hits.folders.values().flat_map(|f| &f.entries).map(|e| e.path.strip_prefix(&lister.roots[0]).unwrap().to_string_lossy().replace('\\', "/")).collect();
        out.sort();
        out
    }

    #[test]
    fn folders_are_reported_once_and_only_when_new() {
        let new = |file, last| new_folders(file, last).collect::<Vec<_>>();
        assert_eq!(new("a/b/c.rs", ""), ["a", "a/b"]);
        assert_eq!(new("a/b/d.rs", "a/b/c.rs"), [""; 0]);
        assert_eq!(new("a/bc/d.rs", "a/b/c.rs"), ["a/bc"]);
        assert_eq!(new("a/b/c.rs", "a/b-c/x"), ["a/b"]);
        assert_eq!(new("top.rs", "a/b"), [""; 0]);
    }

    #[test]
    fn ignored_excluded_and_deleted_files_are_not_found() {
        let dir = temp("rules");
        let git = |at: &Path, args: &[&str]| crate::git::exec(at, args).unwrap();
        git(&dir, &["init", "-q"]);
        write(&dir, &["src/deep/needle.rs", "src/gone/needle.rs", "out/needle.o", "skip/in/needle.rs", "docs/needle/readme.md", "other.txt"]);
        std::fs::write(dir.join(".gitignore"), "out/\n").unwrap();
        git(&dir, &["add", "."]);
        std::fs::remove_dir_all(dir.join("src/gone")).unwrap();
        git(&dir, &["init", "-q", "inner"]);
        write(&dir, &["inner/lib/needle.c"]);
        let lister = lister(&dir, &["**/skip"]);
        assert_eq!(found(&lister, "needle"), ["docs", "docs/needle", "inner", "inner/lib", "inner/lib/needle.c", "src", "src/deep", "src/deep/needle.rs"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_links_are_shown_but_never_entered() {
        let dir = temp("loop");
        write(&dir, &["sub/needle.txt"]);
        let link = dir.join("sub").join("needles");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        #[cfg(windows)]
        assert!(std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J"]).arg(&link).arg(&dir).output().unwrap().status.success());
        let lister = lister(&dir, &[]);
        let mut names = found(&lister, "needle");
        names.retain(|name| name != "sub/needles");
        assert_eq!(names, ["sub", "sub/needle.txt"]);
        let listed = Listed { root: dir.clone(), files: vec!["sub/needles/sub/needle.txt".into()], lone: HashSet::new() };
        let hits = hunt(&[listed], "needle", &lister, &HashSet::new(), &AtomicBool::new(false)).unwrap();
        let entries: Vec<&Entry> = hits.folders.values().flat_map(|f| &f.entries).collect();
        assert!(entries.iter().all(|e| e.name != "needle.txt"));
        assert!(entries.iter().any(|e| e.name == "needles"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stopped_search_gives_up_and_a_broad_one_is_cut() {
        let dir = temp("cut");
        write(&dir, &["a/one.txt", "b/two.txt"]);
        let lister = lister(&dir, &[]);
        let stopped = AtomicBool::new(true);
        let mut files: Vec<String> = (0..MOST).map(|i| format!("a/one.txt{i}")).collect();
        files.push("b/two.txt".into());
        let index = [Listed { root: dir.clone(), files, lone: HashSet::new() }];
        assert!(hunt(&index, "t", &lister, &HashSet::new(), &stopped).is_none());
        assert!(walk(&lister, &stopped)[0].files.is_empty());
        let hits = hunt(&index, "two", &lister, &HashSet::new(), &AtomicBool::new(false)).unwrap();
        assert!(!hits.more && hits.folders.contains_key(&dir.join("b")));
        for i in 0..=MOST {
            std::fs::write(dir.join("a").join(format!("n{i}")), "").unwrap();
        }
        let go = AtomicBool::new(false);
        let hits = hunt(&walk(&lister, &go), "n", &lister, &HashSet::new(), &go).unwrap();
        assert!(hits.more);
        assert!(!hunt(&walk(&lister, &go), "n", &lister, &HashSet::from([dir.join("a")]), &go).unwrap().more);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "measures a folder named in HALO_BIG_FOLDER"]
    fn measures_a_large_project() {
        let dir = PathBuf::from(std::env::var("HALO_BIG_FOLDER").unwrap());
        let (lister, go) = (lister(&dir, &["**/.git", "**/.DS_Store"]), AtomicBool::new(false));
        let start = std::time::Instant::now();
        let index = walk(&lister, &go);
        println!("walk {} files: {:?}", index[0].files.len(), start.elapsed());
        for query in ["e", "es", "test", "main.rs", "zzzzqq"] {
            let start = std::time::Instant::now();
            let hits = hunt(&index, query, &lister, &HashSet::new(), &go).unwrap();
            println!("{query}: {} folders, more {}: {:?}", hits.folders.len(), hits.more, start.elapsed());
        }
    }
}
