use super::buffer::{After, Document, Kind, Sel};
use super::highlight::Highlighter;
use super::Editors;
use crate::live_share::ot::Op;
use ropey::Rope;
use std::path::Path;

#[derive(Clone, Copy)]
pub(super) struct Mark {
    pub(super) doc: u64,
    seen: u64,
    guest: bool,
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

    fn close_doc_tabs(&mut self, id: u64) {
        while let Some((g, t)) = self.groups.iter().enumerate().find_map(|(g, group)| group.tabs.iter().position(|tab| tab.doc == id).map(|t| (g, t))) {
            self.close_tab(g, t);
        }
    }

    pub fn share_load(&mut self, doc: u64, path: &Path) -> Result<String, String> {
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
        let found = self.docs.get_mut(&id).filter(|d| d.content.is_text() && !d.buf.large);
        let Some(d) = found else {
            if opened {
                self.close_doc_tabs(id);
            }
            return Err(format!("{name} cannot be shared because it is not a text file Halo can edit."));
        };
        d.share = Some(Mark { doc, seen: d.buf.version, guest: false });
        Ok(d.buf.rope.to_string())
    }

    pub fn share_open(&mut self, doc: u64, path: &str, text: &str, read_only: bool) {
        self.active = self.active.min(self.groups.len() - 1);
        if let Some(id) = self.shared(doc) {
            return self.show_doc(id, false);
        }
        let mut buf = Document::from_text(text, path.rsplit('/').next().unwrap_or(path).to_owned());
        buf.read_only = read_only;
        let id = self.insert_doc(buf);
        if let Some(d) = self.docs.get_mut(&id) {
            d.hl = Highlighter::new((!d.buf.large).then(|| Path::new(path)), &d.buf.rope);
            d.share = Some(Mark { doc, seen: d.buf.version, guest: true });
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
        let mut sels = tabs.first().map_or_else(|| vec![Sel::caret(0)], |t| t.sels.clone());
        let read_only = std::mem::replace(&mut d.buf.read_only, false);
        d.buf.apply(&mut sels, edits, Kind::Other, After::Map);
        d.buf.read_only = read_only;
        if let Some(mark) = d.share.as_mut() {
            mark.seen = d.buf.version;
            if mark.guest {
                d.buf.mark_clean();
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

    pub fn share_docs(&self) -> Vec<u64> {
        self.docs.values().filter_map(|d| d.share.map(|m| m.doc)).collect()
    }

    pub fn share_end(&mut self, doc: Option<u64>, banner: Option<&str>) {
        for d in self.docs.values_mut().filter(|d| d.share.is_some_and(|m| doc.is_none_or(|doc| m.doc == doc))) {
            if d.share.is_some_and(|m| m.guest) {
                d.buf.read_only = true;
            }
            d.share = None;
        }
        if let Some(text) = banner {
            self.banner = Some((text.to_owned(), None));
        }
        self.peers.retain(|p| doc.is_some_and(|doc| p.doc != doc));
    }

    pub fn share_active(&self) -> Option<(u64, Vec<(usize, usize)>)> {
        let (g, t) = self.active_tab()?;
        let tab = &self.groups[g].tabs[t];
        let mark = self.docs.get(&tab.doc)?.share?;
        Some((mark.doc, tab.sels.iter().map(|s| (s.anchor, s.head)).collect()))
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
            let text = d.buf.rope.to_string();
            let text = if d.buf.crlf { text.replace('\n', "\r\n") } else { text };
            if let Err(e) = std::fs::write(&file, text) {
                self.banner = Some((format!("Could not save a copy to {}: {e}", file.display()), None));
            }
            return;
        };
        self.share_saves.push(mark.doc);
    }

    pub fn share_save_host(&mut self, doc: u64) -> Result<(), String> {
        let id = self.shared(doc).ok_or("The host closed that file.")?;
        let name = self.docs.get(&id).map_or_else(String::new, |d| d.buf.title.clone());
        match self.save_doc(id, false) {
            true => Ok(()),
            false => Err(format!("The host could not save {name}. It may have changed on disk; the host has to resolve that.")),
        }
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
        assert_eq!(host.share_load(7, &dir.join("a.txt")).unwrap(), "hello\n");
        assert_eq!(host.share_docs(), [7]);
        assert!(host.share_changes().is_empty());
        let op = Op(vec![crate::live_share::ot::Part::R(5), crate::live_share::ot::Part::I("!".into()), crate::live_share::ot::Part::R(1)]);
        assert!(host.share_apply(7, Some(&op), &Rope::from_str("hello!\n")));
        assert_eq!(text(&host, 7), "hello!\n");
        assert!(host.share_changes().is_empty());
        assert!(host.share_apply(7, Some(&op), &Rope::from_str("reset\n")));
        assert_eq!(text(&host, 7), "reset\n");
        assert!(host.share_load(8, &dir.join("missing.txt")).is_err());
        host.share_end(None, None);
        assert!(host.share_docs().is_empty());

        let (ctx, settings) = (eframe::egui::Context::default(), crate::settings::Settings::default());
        let mut guest = Editors::new();
        guest.share_open(3, "src/x.rs", "fn main() {}\n", false);
        assert_eq!(guest.share_active().map(|a| a.0), Some(3));
        guest.with_active(|buf, tab| buf.insert_text(&mut tab.sels, "// "));
        let changes = guest.share_changes();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].1.to_string(), "// fn main() {}\n");
        assert!(!guest.any_dirty());
        guest.exec(&Command::Save, &settings, &ctx);
        assert_eq!(guest.take_share_saves(), [3]);
        guest.share_end(None, Some("ended"));
        assert!(guest.share_docs().is_empty() && guest.docs.values().all(|d| d.buf.read_only));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
