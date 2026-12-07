use super::buffer::disk_time;
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime};

type Stamp = (PathBuf, Option<SystemTime>);

#[derive(Default)]
pub struct DiskWatch {
    files: Arc<Mutex<Vec<Stamp>>>,
    changed: Arc<AtomicBool>,
    started: bool,
}

impl DiskWatch {
    pub fn poll<'a>(&mut self, ctx: &egui::Context, open: impl Iterator<Item = (&'a PathBuf, Option<SystemTime>)> + Clone) -> bool {
        {
            let mut files = self.files.lock().unwrap();
            if !files.iter().map(|f| &f.0).eq(open.clone().map(|f| f.0)) {
                *files = open.map(|(path, disk)| (path.clone(), disk)).collect();
            }
        }
        if !std::mem::replace(&mut self.started, true) {
            let (files, changed, ctx) = (Arc::downgrade(&self.files), self.changed.clone(), ctx.clone());
            std::thread::spawn(move || watch(files, changed, ctx));
        }
        self.changed.swap(false, Ordering::Relaxed)
    }
}

// A stat poll, not an OS watcher: change notifications do not arrive for WSL and network folders.
fn watch(files: Weak<Mutex<Vec<Stamp>>>, changed: Arc<AtomicBool>, ctx: egui::Context) {
    let mut seen = HashMap::new();
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let Some(open) = files.upgrade() else { return };
        let list = open.lock().unwrap().clone();
        drop(open);
        if scan(&mut seen, list, disk_time) {
            changed.store(true, Ordering::Relaxed);
            ctx.request_repaint();
        }
    }
}

fn scan(seen: &mut HashMap<PathBuf, Option<SystemTime>>, files: Vec<Stamp>, stat: impl Fn(&std::path::Path) -> Option<SystemTime>) -> bool {
    let mut any = false;
    let next = files
        .into_iter()
        .map(|(path, known)| {
            let now = stat(&path);
            let before = seen.get(&path).copied().unwrap_or(known.or(now));
            any |= now.is_some() && now != before;
            (path, now)
        })
        .collect();
    *seen = next;
    any
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_each_change_once_and_ignores_missing_files() {
        let at = |secs| Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs));
        let file = |known| vec![(PathBuf::from("a"), known)];
        let mut seen = HashMap::new();
        assert!(!scan(&mut seen, file(at(1)), |_| at(1)));
        assert!(scan(&mut seen, file(at(1)), |_| at(2)));
        assert!(!scan(&mut seen, file(at(1)), |_| at(2)));
        assert!(!scan(&mut seen, file(at(1)), |_| None));
        assert!(scan(&mut seen, file(at(1)), |_| at(3)));
        assert!(scan(&mut HashMap::new(), file(at(1)), |_| at(2)));
        assert!(!scan(&mut HashMap::new(), file(None), |_| at(2)));
        assert!(!scan(&mut seen, vec![], |_| at(9)));
        assert!(seen.is_empty());
    }
}
