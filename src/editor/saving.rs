use super::*;

pub(super) fn save_dir<'a>(path: Option<&'a Path>, remote: &HashMap<PathBuf, String>, root: Option<&'a Path>) -> Option<&'a Path> {
    match path {
        Some(path) if remote.contains_key(path) => root,
        path => path?.parent(),
    }
}

impl Editors {
    pub(super) fn save_doc(&mut self, id: u64, ask: bool) -> bool {
        if !ask && let Some(path) = self.docs.get(&id).and_then(|d| d.buf.path.clone()).filter(|p| self.held.contains_key(p)) {
            self.load_now(id);
            if let Some(doc) = self.docs.get_mut(&id).filter(|d| !matches!(d.content, load::Content::Text | load::Content::Hex(_))) {
                doc.buf.mark_clean();
                self.intel.saved_files.push((path, true));
                return true;
            }
        }
        if let Some(doc) = self.docs.get_mut(&id)
            && let load::Content::Hex(hex) = &mut doc.content
        {
            return match hex.save() {
                Ok(()) => {
                    doc.buf.mark_clean();
                    self.intel.saved_files.extend(doc.buf.path.clone().map(|path| (path, true)));
                    true
                }
                Err(error) => {
                    self.banner = Some((error, None));
                    false
                }
            };
        }
        if !ask && let Some(saved) = self.save_results_now(id) {
            return saved;
        }
        let quiet = self.quiet;
        let Some(doc) = self.docs.get(&id).filter(|d| d.content.is_text()) else { return false };
        if doc.buf.path.is_none() || ask {
            let mut dialog = rfd::FileDialog::new().set_file_name(search_editor::file_name(&doc.buf).unwrap_or_else(|| doc.buf.title.clone()));
            if let Some(dir) = save_dir(doc.buf.path.as_deref(), &self.remote, self.root.as_deref()) {
                dialog = dialog.set_directory(dir);
            }
            let Some(path) = dialog.save_file() else { return false };
            self.save_under(id, path);
        }
        let Some(doc) = self.docs.get_mut(&id) else { return false };
        if !ask && doc.buf.disk_changed() {
            doc.stale = true;
            return false;
        }
        doc.stale = false;
        let tidy = self.config.of(doc.buf.path.as_deref());
        let ec = &doc.buf.editorconfig;
        let (trim, newline, final_newlines) = (ec.trim.unwrap_or(tidy.trim_trailing_whitespace), ec.final_newline.unwrap_or(tidy.insert_final_newline), tidy.trim_final_newlines);
        let mut none = vec![];
        let sels = sels_of(&mut self.groups, id, &mut none);
        if tidy.markdown_toc_update_on_save && doc.hl.language == "Markdown" && !doc.buf.read_only {
            markdown_edit::update_toc(&mut doc.buf, sels, &tidy.markdown_toc_levels);
        }
        if !doc.buf.has_results() {
            doc.buf.tidy(sels, trim, newline, final_newlines);
        }
        if let Some((_, mark)) = self.intel.squash.filter(|s| s.0 == id) {
            doc.buf.squash(mark);
        }
        match doc.buf.save() {
            Ok(bytes) => {
                doc.blame.refresh();
                if self.config.persistent_undo {
                    doc.buf.write_undo();
                }
                if !doc.buf.large {
                    self.history.save(doc.buf.path.as_deref().unwrap(), bytes, doc.buf.encoding);
                }
                doc.guest_edits &= quiet;
                let own = !doc.guest_edits;
                if own {
                    self.lsp.save(doc.buf.path.as_deref().unwrap_or(Path::new("")));
                }
                self.intel.saved_files.extend(doc.buf.path.clone().map(|path| (path, own)));
                let saved = doc.buf.path.clone();
                self.groups.iter_mut().flat_map(|group| &mut group.tabs).filter(|tab| tab.doc == id).for_each(|tab| tab.preview = false);
                if let Some(path) = saved.filter(|_| own) {
                    self.assembly_saved(&path);
                }
                true
            }
            Err(error) => {
                self.banner = Some((error, None));
                false
            }
        }
    }

    pub(super) fn save_under(&mut self, id: u64, path: PathBuf) {
        let Some(doc) = self.docs.get_mut(&id) else { return };
        doc.hl = Highlighter::new(Some(&path), &doc.buf.rope);
        if !doc.transient_marks.is_empty() {
            self.style_marks.insert(path.clone(), std::mem::take(&mut doc.transient_marks));
        } else if let Some(list) = doc.buf.path.as_ref().and_then(|p| self.style_marks.get(p)).cloned() {
            self.style_marks.insert(path.clone(), list);
        }
        if let Some(old) = doc.buf.path.replace(path) {
            self.lsp.close(&old);
        }
        (doc.lang, doc.buf.read_only) = (Lang::default(), false);
    }

    pub(super) fn dirty_saved(&self) -> Vec<u64> {
        self.docs.iter().filter(|(_, d)| d.dirty() && d.buf.path.is_some()).map(|(id, _)| *id).collect()
    }

    pub fn save_untitled(&mut self) {
        let ids: Vec<u64> = self.docs.iter().filter(|(_, d)| d.dirty() && d.buf.path.is_none() && !d.buf.read_only).map(|(id, _)| *id).collect();
        for id in ids {
            if !self.save_doc(id, false) {
                break;
            }
        }
    }

    pub fn auto_save(&mut self, settings: &Settings, ctx: &egui::Context) {
        let held = |doc: &Doc| doc.buf.has_results() || doc.buf.path.as_ref().is_some_and(|p| self.held.contains_key(p));
        let ids: Vec<u64> = self.dirty_saved().into_iter().filter(|id| !self.docs.get(id).is_some_and(held)).collect();
        self.quiet = true;
        for id in ids {
            if !self.save_participants(id, false, settings, ctx) {
                self.save_doc(id, false);
            }
        }
        self.quiet = false;
    }

    pub fn auto_save_due(&mut self, now: f64, delay: f64) -> bool {
        let due = now - self.last_input > delay && self.auto_save_waits();
        if due {
            self.last_input = now;
        }
        due
    }

    pub fn auto_save_waits(&self) -> bool {
        self.docs.values().any(|d| d.buf.is_dirty() && !d.stale && !d.buf.has_results() && d.buf.path.as_ref().is_some_and(|p| !self.held.contains_key(p)))
    }

    pub fn not_backed_up(&self, kept: usize) -> (u64, usize) {
        use std::hash::{Hash, Hasher};
        let mut docs: Vec<_> = self.docs.iter().filter(|(_, d)| d.buf.is_dirty() && !d.buf.read_only).map(|(id, d)| (*id, d.buf.version, d.backed != d.buf.version, d.buf.len())).collect();
        docs.sort_unstable();
        if docs.len() == kept && docs.iter().all(|d| !d.2) {
            return (0, 0);
        }
        let mut hash = std::hash::DefaultHasher::new();
        docs.hash(&mut hash);
        (hash.finish().max(1), docs.iter().filter(|d| d.2).map(|d| d.3).sum())
    }

    pub fn backup(&mut self, dir: &Path) -> Vec<Backup> {
        let _ = std::fs::create_dir_all(dir);
        let mut ids: Vec<u64> = self.groups.iter().flat_map(|group| &group.tabs).map(|tab| tab.doc).collect();
        ids.dedup();
        let mut out: Vec<Backup> = vec![];
        let mut failed = None;
        for id in ids {
            let Some(doc) = self.docs.get_mut(&id).filter(|doc| doc.buf.is_dirty() && !doc.buf.read_only) else { continue };
            let file = dir.join(format!("{id}.bak"));
            if out.iter().any(|kept| kept.file == file) {
                continue;
            }
            if doc.backed != doc.buf.version {
                match crate::settings::replace(&file, &doc.buf.rope.to_string()) {
                    Ok(()) => doc.backed = doc.buf.version,
                    Err(error) => failed = Some(format!("The unsaved changes in {} could not be backed up: {error}", doc.buf.title)),
                }
            }
            if doc.backed == 0 {
                continue;
            }
            out.push(Backup { path: doc.buf.path.clone(), title: doc.buf.title.clone(), file, disk: doc.buf.disk_hash });
        }
        for stale in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|entry| entry.path()) {
            if !out.iter().any(|kept| kept.file == stale) {
                let _ = std::fs::remove_file(stale);
            }
        }
        let known = std::mem::replace(&mut self.unbacked, failed.is_some());
        if let Some(error) = failed.filter(|_| !known) {
            ui::notify(error);
        }
        out
    }

    pub fn restore(&mut self, backups: &[Backup]) {
        let texts: Vec<(&Backup, String)> = backups.iter().filter_map(|backup| Some((backup, std::fs::read_to_string(&backup.file).ok()?))).collect();
        for (backup, text) in texts {
            let on_disk = backup.path.as_deref().filter(|path| path.is_file());
            let id = on_disk.and_then(|path| {
                self.open_kept(path);
                let id = self.find_doc(path)?;
                self.load_now(id);
                self.docs.get(&id).is_some_and(|d| d.content.is_text() && !d.buf.read_only).then_some(id)
            });
            match id.and_then(|id| self.docs.get_mut(&id)) {
                Some(doc) if doc.buf.rope == text.as_str() => {}
                Some(doc) => {
                    doc.buf.apply(&mut vec![Sel::caret(0)], vec![(0, doc.buf.len(), text)], Kind::Other, After::Carets);
                    if backup.disk.is_some() && backup.disk != doc.buf.disk_hash {
                        (doc.buf.disk, doc.buf.disk_hash, doc.stale) = (Some(std::time::UNIX_EPOCH), backup.disk, true);
                    }
                }
                None => {
                    let mut buf = Document::from_text(&text, backup.title.clone());
                    buf.path = backup.path.clone();
                    buf.mark_dirty();
                    let number = backup.title.strip_prefix("Untitled-").and_then(|n| n.parse().ok()).unwrap_or(0);
                    self.untitled = self.untitled.max(number);
                    let id = self.insert_doc(buf);
                    self.add_tab(id, vec![Sel::caret(0)]);
                }
            }
        }
    }

    // shortcut: the comparison is git's unified diff of the file and the buffer, so it needs git on PATH
    pub(super) fn disk_diff(&mut self, id: u64) {
        let Some(doc) = self.docs.get(&id) else { return };
        let Some(path) = doc.buf.path.clone() else { return };
        let dir = std::env::temp_dir();
        let mine = dir.join(format!("halo-{}-{}", std::process::id(), doc.buf.title));
        let text = doc.buf.rope.to_string();
        let title = format!("{} (disk and editor)", doc.buf.title);
        if std::fs::write(&mine, if doc.buf.crlf { text.replace('\n', "\r\n") } else { text }).is_err() {
            return;
        }
        let (Ok(out) | Err(out)) = crate::history::no_index(&crate::history::diff_args(&path, &mine));
        let _ = std::fs::remove_file(&mine);
        self.open_text(&title, &out, Some(Path::new("changes.diff")));
    }

    pub fn any_dirty(&self) -> bool {
        self.docs.values().any(Doc::dirty)
    }

    pub fn hold(&mut self, path: &Path) {
        let doc = self.docs.values_mut().find(|d| d.buf.path.as_deref() == Some(path));
        let saved = doc.and_then(|doc| {
            let saved = (!doc.buf.is_dirty()).then_some(doc.buf.version);
            doc.buf.mark_dirty();
            saved
        });
        self.held.insert(path.to_path_buf(), saved);
    }

    pub fn release(&mut self, path: &Path) {
        let Some(saved) = self.held.remove(path) else { return };
        if let Some(doc) = self.docs.values_mut().find(|d| d.buf.path.as_deref() == Some(path) && Some(d.buf.version) == saved) {
            doc.buf.mark_clean();
        }
    }

    #[cfg(test)]
    pub fn release_all(&mut self) {
        self.docs.values_mut().for_each(|doc| doc.buf.mark_clean());
    }

    pub fn only_held(&self) -> bool {
        self.docs.values().filter(|d| d.dirty()).all(|d| d.buf.path.as_ref().is_some_and(|p| self.held.contains_key(p)))
    }

    pub fn dirty_count(&self) -> usize {
        self.docs.values().filter(|d| d.dirty()).count()
    }

    pub fn unsaved_paths(&self) -> Vec<PathBuf> {
        self.docs.values().filter(|d| d.dirty()).filter_map(|d| d.buf.path.clone()).collect()
    }

    pub fn hex_dirty(&self) -> bool {
        self.docs.values().any(|d| d.dirty() && matches!(d.content, load::Content::Hex(_)))
    }

    pub fn discard_all(&mut self) {
        for (id, doc) in &mut self.docs {
            self.marks.discard(*id, &doc.buf);
            doc.buf.mark_clean();
            if let load::Content::Hex(hex) = &mut doc.content {
                hex.dirty = false;
            }
        }
        for path in std::mem::take(&mut self.held).into_keys() {
            if let Some(id) = self.find_doc(&path) {
                self.close_doc_tabs(id);
            }
        }
    }

    pub fn reload_clean(&mut self) {
        self.reload(true);
    }

    pub fn watch_disk(&mut self, ctx: &egui::Context) -> bool {
        let open = self.docs.values().filter_map(|d| Some((d.buf.path.as_ref()?, d.buf.disk)));
        self.disk_watch.poll(ctx, open) && self.reload(false)
    }

    pub(super) fn reload(&mut self, all: bool) -> bool {
        let mut reloaded = false;
        self.links.stale();
        for doc in self.docs.values_mut().filter(|d| !d.buf.is_dirty() && d.content.is_text() && !d.buf.large) {
            let Some(path) = doc.buf.path.clone() else { continue };
            if !all && buffer::disk_time(&path) == doc.buf.disk {
                continue;
            }
            match doc.buf.load_again(&path) {
                Ok(buf) if buf.rope != doc.buf.rope => {
                    doc.hl = Highlighter::new(Some(&path), &buf.rope);
                    doc.max_cols = (0, 0);
                    doc.folds.clear();
                    doc.buf = buf;
                    doc.blame.refresh();
                    reloaded = true;
                }
                Ok(buf) => (doc.buf.disk, doc.buf.disk_hash) = (buf.disk, buf.disk_hash),
                Err(_) => {}
            }
        }
        for doc in self.docs.values_mut().filter(|d| d.buf.is_dirty() && d.buf.disk.is_some()) {
            doc.stale = doc.buf.disk_changed();
        }
        reloaded
    }

    pub fn path_changed(&mut self, old: &Path, new: Option<&Path>) {
        self.links.stale();
        for path in self.style_marks.keys().filter(|p| p.starts_with(old)).cloned().collect::<Vec<_>>() {
            let list = self.style_marks.remove(&path).unwrap_or_default();
            if let Some(new) = new {
                let rest = path.strip_prefix(old).unwrap();
                self.style_marks.insert(if rest.as_os_str().is_empty() { new.to_owned() } else { new.join(rest) }, list);
            }
        }
        self.bookmarks.path_changed(old, new);
        self.hotkey_files.path_changed(old, new);
        if let Some(new) = new {
            self.marks.path_changed(old, new);
            for id in self.lsp.will_rename(old, new) {
                self.intel.wants.push((id, intel::Want::FileRename { old: old.to_path_buf(), new: new.to_path_buf() }));
            }
            self.lsp.did_rename(old, new);
        }
        let affected: Vec<u64> = self
            .docs
            .iter()
            .filter(|(_, d)| d.buf.path.as_ref().is_some_and(|p| p.starts_with(old)))
            .map(|(id, _)| *id)
            .collect();
        for id in affected {
            let Some(doc) = self.docs.get_mut(&id) else { continue };
            let Some(path) = doc.buf.path.clone() else { continue };
            self.lsp.close(&path);
            doc.lang = Lang::default();
            match new {
                Some(new) => {
                    let rest = path.strip_prefix(old).unwrap_or(Path::new(""));
                    let target = if rest.as_os_str().is_empty() { new.to_path_buf() } else { new.join(rest) };
                    doc.buf.title = target.file_name().unwrap_or(target.as_os_str()).to_string_lossy().into_owned();
                    doc.hl = Highlighter::new(Some(&target), &doc.buf.rope);
                    if let load::Content::Hex(hex) = &mut doc.content {
                        hex.path.clone_from(&target);
                    }
                    doc.buf.path = Some(target);
                }
                None if doc.buf.is_dirty() => {
                    doc.buf.path = None;
                    doc.buf.mark_dirty();
                }
                None => {
                    for group in &mut self.groups {
                        group.tabs.retain(|t| t.doc != id);
                        group.active = group.active.min(group.tabs.len().saturating_sub(1));
                    }
                    self.docs.remove(&id);
                }
            }
        }
    }
}
