use super::buffer::{After, Document, Encoding, Kind, Sel};
use super::highlight::Highlighter;
use super::Editors;
use crate::live_share::ot::Op;
use crate::live_share::wire::Look;
use eframe::egui;
use ropey::Rope;
use std::path::Path;

const UNDO: usize = 256 << 20;

#[derive(Clone, Copy)]
pub(super) struct Mark {
    pub(super) doc: u64,
    seen: u64,
    guest: bool,
    unsaved: bool,
    undo: usize,
}

pub struct Peer {
    pub doc: u64,
    pub name: String,
    pub color: usize,
    pub sels: Vec<(usize, usize)>,
}

impl Editors {
    fn shared(&self, doc: u64) -> Option<u64> {
        self.docs.iter().find(|(_, d)| d.share.is_some_and(|m| m.doc == doc)).map(|(id, _)| *id)
    }

    pub(super) fn close_doc_tabs(&mut self, id: u64) {
        while let Some((g, t)) = self.groups.iter().enumerate().find_map(|(g, group)| group.tabs.iter().position(|tab| tab.doc == id).map(|t| (g, t))) {
            self.close_tab(g, t);
        }
    }

    pub fn share_load(&mut self, doc: u64, path: &Path, limit: u64) -> Result<Option<(String, Look)>, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let opened = self.find_doc(path).is_none();
        if opened {
            self.active = self.active.min(self.groups.len() - 1);
            let (g, was, focus) = (self.active, self.groups[self.active].active, self.want_focus);
            self.open_kept(path);
            (self.groups[g].active, self.active, self.want_focus) = (was.min(self.groups[g].tabs.len().saturating_sub(1)), g, focus);
        }
        let id = self.find_doc(path).ok_or_else(|| format!("{name} could not be opened."))?;
        self.load_now(id);
        let refused = match self.docs.get(&id) {
            Some(d) if d.content.is_text() && d.buf.note.is_some() => Some(format!("{name} cannot be shared because its text encoding is not clear, and saving it could damage it.")),
            Some(d) if d.content.is_text() && !d.buf.large => None,
            _ => Some(format!("{name} cannot be shared because it is not a text file Halo can edit.")),
        };
        let big = self.docs.get(&id).is_some_and(|d| d.buf.rope.len_bytes() as u64 > limit);
        if opened && (refused.is_some() || big) {
            self.close_doc_tabs(id);
        }
        if let Some(why) = refused {
            return Err(why);
        }
        let Some(d) = self.docs.get_mut(&id).filter(|_| !big) else { return Ok(None) };
        d.share = Some(Mark { doc, seen: d.buf.version, guest: false, unsaved: false, undo: 0 });
        let loaded = (d.buf.rope.to_string(), Look { crlf: d.buf.crlf, encoding: d.buf.encoding.label().to_owned() });
        self.groups.iter_mut().flat_map(|g| &mut g.tabs).filter(|t| t.doc == id).for_each(|t| t.preview = false);
        Ok(Some(loaded))
    }

    pub fn share_holds(&self, doc: u64, path: &Path) -> bool {
        let same = |p: &Path| crate::lsp::key(p) == crate::lsp::key(path);
        self.docs.values().any(|d| d.share.is_some_and(|m| m.doc == doc) && d.content.is_text() && d.buf.note.is_none() && d.buf.path.as_deref().is_some_and(same))
    }

    pub fn share_open(&mut self, doc: u64, path: &str, text: &str, look: Option<&Look>, read_only: bool) {
        self.active = self.active.min(self.groups.len() - 1);
        if let Some(id) = self.shared(doc) {
            return self.show_doc(id, false);
        }
        let mut buf = Document::from_text(text, path.rsplit('/').next().unwrap_or(path).to_owned());
        buf.read_only = read_only;
        buf.guest_path = Some(path.into());
        if self.config.of(Some(Path::new(path))).detect_indentation {
            buf.indent = buf.detect_indent();
        }
        if let Some(look) = look {
            buf.crlf = look.crlf;
            buf.encoding = Encoding::ALL.into_iter().find(|e| e.label() == look.encoding).unwrap_or(buf.encoding);
        }
        let id = self.insert_doc(buf);
        if let Some(d) = self.docs.get_mut(&id) {
            d.hl = Highlighter::new((!d.buf.large).then(|| Path::new(path)), &d.buf.rope);
            d.share = Some(Mark { doc, seen: d.buf.version, guest: true, unsaved: false, undo: 0 });
        }
        self.place(id, false);
    }

    pub fn share_apply(&mut self, doc: u64, op: Option<&Op>, text: &Rope) -> bool {
        let Some(id) = self.shared(doc) else { return false };
        let tabs: Vec<&mut super::Tab> = self.groups.iter_mut().flat_map(|g| &mut g.tabs).filter(|t| t.doc == id).collect();
        let Some(d) = self.docs.get_mut(&id) else { return false };
        let len = d.buf.rope.len_chars();
        let op = op.filter(|op| op.base_len() == Some(len));
        let edits = op.map_or_else(|| vec![(0, len, text.to_string())], Op::edits);
        let weight: usize = edits.iter().map(|(from, to, text)| text.len() + d.buf.rope.slice(from..to).len_bytes()).sum();
        let mut sels = tabs.first().map_or_else(|| vec![Sel::caret(0)], |t| t.sels.clone());
        let read_only = std::mem::replace(&mut d.buf.read_only, false);
        d.buf.apply(&mut sels, edits, Kind::Other, After::Map);
        d.buf.read_only = read_only;
        if let Some(mark) = d.share.as_mut() {
            mark.seen = d.buf.version;
            mark.undo += weight;
            if mark.undo > UNDO {
                mark.undo = 0;
                d.buf.forget_undo();
            }
            match mark.guest {
                true => d.buf.mark_clean(),
                false => d.guest_edits = true,
            }
        }
        for tab in tabs {
            for s in tab.sels.iter_mut() {
                (s.anchor, s.head) = match op {
                    Some(op) => (op.transform_pos(s.anchor), op.transform_pos(s.head)),
                    None => (s.anchor.min(text.len_chars()), s.head.min(text.len_chars())),
                };
            }
        }
        true
    }

    pub fn share_changes(&mut self) -> Vec<(u64, Rope)> {
        let mut out = vec![];
        for d in self.docs.values_mut().filter(|d| d.content.is_text()) {
            let Some(mark) = d.share.as_mut().filter(|m| m.seen != d.buf.version) else { continue };
            mark.seen = d.buf.version;
            if mark.guest {
                mark.unsaved = true;
                d.buf.mark_clean();
            }
            out.push((mark.doc, d.buf.rope.clone()));
        }
        out
    }

    #[cfg(test)]
    pub fn share_text(&self, doc: u64) -> String {
        self.shared(doc).map_or_else(String::new, |id| self.docs[&id].buf.rope.to_string())
    }

    #[cfg(test)]
    pub fn share_docs(&self) -> Vec<u64> {
        self.docs.values().filter_map(|d| d.share.map(|m| m.doc)).collect()
    }

    pub fn share_end(&mut self, doc: Option<u64>, banner: Option<&str>, unsent: &[u64]) {
        let mut kept = vec![];
        for d in self.docs.values_mut().filter(|d| d.share.is_some_and(|m| doc.is_none_or(|doc| m.doc == doc))) {
            match d.share.take() {
                Some(m) if m.guest && unsent.contains(&m.doc) => {
                    d.buf.mark_dirty();
                    d.buf.read_only = false;
                    kept.push(d.buf.title.clone());
                }
                Some(m) if m.guest => d.buf.read_only = true,
                _ => {}
            }
        }
        if let Some(text) = banner {
            kept.sort_unstable();
            let lost = if kept.is_empty() { String::new() } else { format!(" Your last edits to {} may not have reached the host, so it stays open as an unsaved file.", kept.join(", ")) };
            self.banner = Some((format!("{text}{lost}"), None));
        }
        self.peers.retain(|p| doc.is_some_and(|doc| p.doc != doc));
    }

    pub fn share_active(&self) -> Option<(u64, Vec<(usize, usize)>)> {
        let (tab, doc) = self.active_text()?;
        Some((doc.share.map_or(0, |m| m.doc), tab.sels.iter().map(|s| (s.anchor, s.head)).collect()))
    }

    pub fn share_reveal(&mut self, doc: u64, at: usize) -> bool {
        let Some(id) = self.shared(doc) else { return false };
        self.active = self.active.min(self.groups.len() - 1);
        self.show_doc(id, false);
        let len = self.docs.get(&id).map_or(0, |d| d.buf.len());
        if let Some((g, t)) = self.active_tab() {
            self.groups[g].tabs[t].reveal = Some(at.min(len));
        }
        true
    }

    pub(super) fn share_guest(&self, id: u64) -> bool {
        self.docs.get(&id).and_then(|d| d.share).is_some_and(|m| m.guest)
    }

    pub(super) fn share_save(&mut self, id: u64, copy: bool) {
        let Some(d) = self.docs.get(&id) else { return };
        let Some(mark) = d.share.filter(|_| !copy) else {
            let Some(file) = rfd::FileDialog::new().set_file_name(&d.buf.title).save_file() else { return };
            if let Err(e) = d.buf.bytes(&d.buf.title).and_then(|bytes| std::fs::write(&file, bytes).map_err(|e| e.to_string())) {
                self.banner = Some((format!("Could not save a copy to {}: {e}", file.display()), None));
            }
            return;
        };
        self.share_saves.push(mark.doc);
        self.docs.get_mut(&id).and_then(|d| d.share.as_mut()).into_iter().for_each(|m| m.unsaved = false);
    }

    pub(super) fn share_save_all(&mut self) {
        for mark in self.docs.values_mut().filter_map(|d| d.share.as_mut()).filter(|m| m.guest && m.unsaved) {
            mark.unsaved = false;
            self.share_saves.push(mark.doc);
        }
    }

    pub fn share_save_host(&mut self, doc: u64, ctx: &egui::Context) -> Option<Result<(), String>> {
        let closed = || Some(Err("The host closed that file.".to_owned()));
        let Some(id) = self.shared(doc) else { return closed() };
        let Some(d) = self.docs.get_mut(&id).filter(|d| d.content.is_text() && d.buf.path.is_some()) else { return closed() };
        d.guest_edits = true;
        let settings = self.config.clone();
        self.quiet = true;
        let waits = self.save_participants(id, true, &settings, ctx);
        if waits {
            self.share_waits.push((id, doc));
        }
        let done = (!waits).then(|| self.save_doc(id, false));
        self.quiet = false;
        done.map(|saved| self.share_result(id, saved))
    }

    fn share_result(&self, id: u64, saved: bool) -> Result<(), String> {
        let name = self.docs.get(&id).map_or("the file", |d| d.buf.title.as_str());
        saved.then_some(()).ok_or_else(|| format!("The host could not save {name}. It may have changed on disk; the host has to resolve that."))
    }

    pub(super) fn share_finish(&mut self, id: u64, saved: bool) {
        for (_, doc) in self.share_waits.extract_if(.., |w| w.0 == id).collect::<Vec<_>>() {
            self.share_saved.push((doc, self.share_result(id, saved)));
        }
    }

    pub fn take_share_saved(&mut self) -> Vec<(u64, Result<(), String>)> {
        std::mem::take(&mut self.share_saved)
    }

    pub fn take_share_saves(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.share_saves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;

    fn text(editors: &Editors, doc: u64) -> String {
        editors.docs[&editors.shared(doc).unwrap()].buf.rope.to_string()
    }

    #[test]
    fn shared_buffers_apply_remote_edits_and_report_local_ones() {
        let dir = std::env::temp_dir().join(format!("halo-share-editor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "hello\n").unwrap();
        let mut host = Editors::new();
        assert_eq!(host.share_load(7, &dir.join("a.txt"), 100).unwrap().unwrap().0, "hello\n");
        assert_eq!(host.share_docs(), [7]);
        assert!(host.share_changes().is_empty());
        let op = Op(vec![crate::live_share::ot::Part::R(5), crate::live_share::ot::Part::I("!".into()), crate::live_share::ot::Part::R(1)]);
        assert!(host.share_apply(7, Some(&op), &Rope::from_str("hello!\n")));
        assert_eq!(text(&host, 7), "hello!\n");
        assert!(host.share_changes().is_empty());
        assert!(host.share_apply(7, Some(&op), &Rope::from_str("reset\n")));
        assert_eq!(text(&host, 7), "reset\n");
        assert!(host.share_load(8, &dir.join("missing.txt"), 100).is_err());
        host.share_end(None, None, &[]);
        assert!(host.share_docs().is_empty());

        let (ctx, settings) = (eframe::egui::Context::default(), crate::settings::Settings::default());
        let mut guest = Editors::new();
        guest.share_open(3, "src/x.rs", "fn main() {}\n", None, false);
        assert_eq!(guest.share_active().map(|a| a.0), Some(3));
        guest.with_active(|buf, tab| buf.insert_text(&mut tab.sels, "// "));
        let changes = guest.share_changes();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].1.to_string(), "// fn main() {}\n");
        assert!(!guest.any_dirty());
        guest.exec(&Command::Save, &settings, &ctx);
        assert_eq!(guest.take_share_saves(), [3]);
        guest.share_end(None, Some("ended"), &[]);
        assert!(guest.share_docs().is_empty() && guest.docs.values().all(|d| d.buf.read_only));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-share-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn type_as_guest(editors: &mut Editors, doc: u64, typed: &str) {
        let old = editors.share_text(doc);
        let op = Op(vec![crate::live_share::ot::Part::I(typed.into()), crate::live_share::ot::Part::R(old.chars().count())]);
        assert!(editors.share_apply(doc, Some(&op), &Rope::from_str(&format!("{typed}{old}"))));
    }

    #[test]
    fn only_the_hosts_own_save_may_start_programs() {
        let dir = folder("quiet");
        let file = dir.join("watched.txt");
        std::fs::write(&file, "a\n").unwrap();
        let (ctx, settings, mut host) = (egui::Context::default(), crate::settings::Settings::default(), Editors::new());
        host.open_kept(&file);
        host.finish_loads();
        host.share_load(1, &file, 100).unwrap().unwrap();
        assert_eq!(host.share_save_host(1, &ctx), Some(Ok(())));
        assert_eq!(host.take_saved_files(), [(file.clone(), false)]);
        type_as_guest(&mut host, 1, "guest ");
        host.auto_save(&settings, &ctx);
        assert_eq!(std::fs::read_to_string(&file).unwrap().trim_end(), "guest a");
        assert_eq!(host.take_saved_files(), [(file.clone(), false)]);
        type_as_guest(&mut host, 1, "more ");
        host.share_end(None, None, &[]);
        host.auto_save(&settings, &ctx);
        assert_eq!(host.take_saved_files(), [(file.clone(), false)]);
        host.exec(&Command::Save, &settings, &ctx);
        assert_eq!(host.take_saved_files(), [(file.clone(), true)]);
        host.with_active(|buf, tab| buf.insert_text(&mut tab.sels, "own "));
        host.auto_save(&settings, &ctx);
        assert_eq!(host.take_saved_files(), [(file, true)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_guest_gets_the_files_own_language_rules() {
        let (ctx, settings) = (egui::Context::default(), crate::settings::Settings::default());
        let mut guest = Editors::new();
        let look = Look { crlf: false, encoding: "UTF-16 LE".into() };
        guest.share_open(1, "src/x.py", "if a:\n\tb = 1\n\tc = 2\n", Some(&look), false);
        guest.exec(&Command::ToggleComment, &settings, &ctx);
        assert!(text(&guest, 1).starts_with("# if a:"), "{}", text(&guest, 1));
        let d = guest.docs.values().next().unwrap();
        assert_eq!((d.buf.crlf, d.buf.encoding, d.buf.indent), (false, Encoding::Utf16Le, Some((false, 0))));
        assert_eq!(d.buf.bytes("x").unwrap()[..2], [0xFF, 0xFE]);
    }

    #[test]
    fn save_all_asks_the_host_to_save_every_file_the_guest_changed() {
        let (ctx, settings) = (egui::Context::default(), crate::settings::Settings::default());
        let mut guest = Editors::new();
        for doc in 1..4 {
            guest.share_open(doc, &format!("{doc}.txt"), "x\n", None, false);
            if doc != 2 {
                guest.with_active(|buf, tab| buf.insert_text(&mut tab.sels, "y"));
            }
        }
        guest.share_changes();
        guest.exec(&Command::SaveAll, &settings, &ctx);
        let mut saves = guest.take_share_saves();
        saves.sort_unstable();
        assert_eq!(saves, [1, 3]);
        guest.exec(&Command::SaveAll, &settings, &ctx);
        assert!(guest.take_share_saves().is_empty());
    }

    #[test]
    fn files_that_cannot_be_shared_safely_are_refused() {
        let dir = folder("refused");
        std::fs::write(dir.join("old.txt"), b"caf\xe9 and more text\n").unwrap();
        std::fs::write(dir.join("big.txt"), "x".repeat(200)).unwrap();
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        std::fs::write(dir.join("b.txt"), "b\n").unwrap();
        let mut host = Editors::new();
        assert!(host.share_load(1, &dir.join("old.txt"), 100).unwrap_err().contains("encoding"));
        assert!(host.share_load(1, &dir.join("big.txt"), 100).unwrap().is_none());
        assert!(host.docs.is_empty() && host.share_docs().is_empty());
        host.open(&dir.join("big.txt"));
        host.finish_loads();
        assert!(host.share_load(1, &dir.join("big.txt"), 100).unwrap().is_none());
        assert!(host.docs.len() == 1 && host.share_docs().is_empty());
        host.open(&dir.join("a.txt"));
        host.finish_loads();
        host.groups[0].tabs.iter_mut().for_each(|t| t.preview = true);
        host.share_load(1, &dir.join("a.txt"), 100).unwrap().unwrap();
        host.open(&dir.join("b.txt"));
        host.finish_loads();
        assert!(host.share_holds(1, &dir.join("a.txt")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_moved_hidden_or_unnamed_file_is_no_longer_shared() {
        let dir = folder("moved");
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, "a\n").unwrap();
        let ctx = egui::Context::default();
        let mut host = Editors::new();
        host.open_kept(&a);
        host.finish_loads();
        host.share_load(1, &a, 100).unwrap().unwrap();
        assert!(host.share_holds(1, &a));
        host.path_changed(&a, Some(&b));
        assert!(!host.share_holds(1, &a));
        host.path_changed(&b, Some(&a));
        assert!(host.share_holds(1, &a) && host.hex_active() && !host.share_holds(1, &a));
        assert!(host.share_save_host(1, &ctx).unwrap().is_err());

        let mut host = Editors::new();
        host.open_kept(&a);
        host.finish_loads();
        host.share_load(1, &a, 100).unwrap().unwrap();
        type_as_guest(&mut host, 1, "x");
        host.path_changed(&a, None);
        assert!(!host.share_holds(1, &a));
        assert!(host.share_save_host(1, &ctx).unwrap().is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ended_tabs_cannot_be_undone_until_they_are_saved_under_a_name() {
        let dir = folder("ended");
        let (ctx, settings) = (egui::Context::default(), crate::settings::Settings::default());
        let mut guest = Editors::new();
        for doc in [1, 2] {
            guest.share_open(doc, &format!("{doc}.txt"), "x\n", None, false);
            type_as_guest(&mut guest, doc, "host ");
        }
        guest.share_end(None, Some("Ended."), &[1]);
        assert!(guest.banner.as_ref().unwrap().0.starts_with("Ended. Your last edits to 1.txt"));
        let id = |e: &Editors, title: &str| *e.docs.iter().find(|d| d.1.buf.title == title).unwrap().0;
        let (one, two) = (id(&guest, "1.txt"), id(&guest, "2.txt"));
        assert!(guest.docs[&one].dirty() && !guest.docs[&one].buf.read_only);
        assert!(!guest.docs[&two].dirty() && guest.docs[&two].buf.read_only);
        guest.exec(&Command::Undo, &settings, &ctx);
        assert_eq!(guest.docs[&two].buf.rope.to_string(), "host x\n");
        guest.save_under(two, dir.join("copy.txt"));
        assert!(guest.save_doc(two, false) && !guest.docs[&two].buf.read_only);
        assert_eq!(std::fs::read_to_string(dir.join("copy.txt")).unwrap().trim_end(), "host x");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn endless_guest_edits_do_not_pile_up_in_the_undo_history() {
        let dir = folder("undo");
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        let mut host = Editors::new();
        host.share_load(1, &dir.join("a.txt"), 100).unwrap().unwrap();
        let big = "x".repeat(30 << 20);
        for _ in 0..6 {
            let len = host.share_text(1).chars().count();
            let op = Op(vec![crate::live_share::ot::Part::I(big.clone()), crate::live_share::ot::Part::D(len)]);
            host.share_apply(1, Some(&op), &Rope::from_str(&big));
        }
        assert!(host.docs.values().next().unwrap().buf.undo_mark().1 < 5);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
