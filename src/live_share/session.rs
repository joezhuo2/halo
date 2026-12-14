use super::net::{self, Event, Link};
use super::ot::{Client, Op, Server};
use super::wire::{self, Code, Sels, ToGuest, ToHost};
use eframe::egui;
use ropey::Rope;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

pub const PEOPLE: usize = 8;
const CURSORS: usize = 64;
const LOG: usize = 200;

pub trait Buffers {
    fn load(&mut self, doc: u64, path: &Path) -> Result<String, String>;
    fn apply(&mut self, doc: u64, op: &Op, text: &Rope);
    fn save(&mut self, doc: u64) -> Result<(), String>;
}

pub struct Person {
    pub id: u32,
    pub name: String,
    pub cursor: Option<(u64, Sels)>,
    link: Link,
}

pub struct Shared {
    pub path: String,
    pub server: Server,
}

pub struct Start {
    pub folder: PathBuf,
    pub bind: IpAddr,
    pub read_only: bool,
    pub name: String,
    pub exclude: Vec<String>,
    pub limit: u64,
}

pub struct Host {
    net: Option<net::Host>,
    code: Code,
    root: PathBuf,
    pub settings: Start,
    pub people: Vec<Person>,
    pub docs: BTreeMap<u64, Shared>,
    next: u64,
    pub log: Vec<String>,
    me: Option<(u64, Sels)>,
}

fn clamp(sels: Sels, len: usize) -> Sels {
    sels.into_iter().take(CURSORS).map(|(a, b)| (a.min(len), b.min(len))).collect()
}

fn shift(sels: &mut Sels, op: &Op) {
    for s in sels.iter_mut() {
        *s = (op.transform_pos(s.0), op.transform_pos(s.1));
    }
}

impl Host {
    pub fn start(settings: Start, ctx: Option<egui::Context>) -> Result<Host, String> {
        let root = settings.folder.canonicalize().map_err(|e| format!("Cannot share {}: {e}", settings.folder.display()))?;
        let net = net::Host::start(settings.bind, ctx)?;
        Ok(Host { code: net.code.clone(), net: Some(net), root, settings, people: vec![], docs: BTreeMap::new(), next: 1, log: vec![], me: None })
    }

    pub fn code(&self) -> String {
        self.code.encode()
    }

    pub fn port(&self) -> u16 {
        self.code.port
    }

    fn note(&mut self, text: String) {
        if self.log.len() >= LOG {
            self.log.remove(0);
        }
        self.log.push(text);
    }

    fn name_of(&self, id: u32) -> String {
        self.people.iter().find(|p| p.id == id).map_or_else(|| format!("Guest {id}"), |p| p.name.clone())
    }

    fn to(&self, id: u32, msg: &ToGuest) {
        if let Some(p) = self.people.iter().find(|p| p.id == id) {
            p.link.send(msg);
        }
    }

    fn all(&self, msg: &ToGuest, except: u32) {
        let Some(bytes) = wire::frame(msg, wire::HOST_CAP) else { return };
        for p in self.people.iter().filter(|p| p.id != except) {
            p.link.raw(bytes.clone());
        }
    }

    fn peers(&self) {
        let list = std::iter::once((0, self.settings.name.clone())).chain(self.people.iter().map(|p| (p.id, p.name.clone()))).collect();
        self.all(&ToGuest::Peers { list }, u32::MAX);
    }

    pub fn poll(&mut self, buffers: &mut impl Buffers) -> bool {
        let mut any = false;
        while let Some(event) = self.net.as_ref().and_then(|n| n.events.try_recv().ok()) {
            any = true;
            match event {
                Event::Joined(id, name, link) => self.join(id, name, link),
                Event::Msg(id, msg) => self.handle(id, msg, buffers),
                Event::Gone(id, why) => {
                    if let Some(at) = self.people.iter().position(|p| p.id == id) {
                        let person = self.people.remove(at);
                        self.note(format!("{} left: {why}.", person.name));
                        self.peers();
                    }
                }
                Event::Note(text) => self.note(text),
            }
        }
        any
    }

    fn join(&mut self, id: u32, name: String, link: Link) {
        if self.people.len() + 1 >= PEOPLE {
            link.send(&ToGuest::Denied { reason: format!("The session is full ({PEOPLE} people).") });
            return self.note(format!("{name} could not join because the session is full."));
        }
        let root = self.root.file_name().map_or_else(|| "Shared folder".into(), |n| n.to_string_lossy().into_owned());
        link.send(&ToGuest::Welcome { id, read_only: self.settings.read_only, root });
        let cursors = self.people.iter().filter_map(|p| p.cursor.clone().map(|c| (p.id, c))).chain(self.me.clone().map(|c| (0, c)));
        for (by, (doc, sels)) in cursors {
            if let Some(shared) = self.docs.get(&doc) {
                link.send(&ToGuest::Cursor { doc, path: shared.path.clone(), by, sels });
            }
        }
        self.note(format!("{name} joined."));
        self.people.push(Person { id, name, cursor: None, link });
        self.peers();
    }

    fn handle(&mut self, id: u32, msg: ToHost, buffers: &mut impl Buffers) {
        let Some(name) = self.people.iter().find(|p| p.id == id).map(|p| p.name.clone()) else { return };
        let refuse = |host: &Self, message: String| host.to(id, &ToGuest::Failed { message });
        match msg {
            ToHost::Hello { .. } => self.remove_with(id, "said hello twice"),
            ToHost::List { dir } => match wire::confine(&self.root, &self.settings.exclude, &dir).and_then(|(real, rel)| match real.is_dir() {
                true => Ok((real, rel)),
                false => Err(format!("{rel} is not a folder.")),
            }) {
                Ok((real, rel)) => {
                    let entries = wire::listing(&self.root, &self.settings.exclude, &real);
                    self.to(id, &ToGuest::Listing { dir: rel, entries });
                }
                Err(e) => {
                    self.note(format!("Refused {name}'s request to list \"{}\".", wire::clean_name(&dir)));
                    refuse(self, e);
                }
            },
            ToHost::Open { path } => match self.open(&path, buffers) {
                Ok(doc) => {
                    let shared = &self.docs[&doc];
                    let opened = ToGuest::Opened { doc, path: shared.path.clone(), rev: shared.server.rev, text: shared.server.text.to_string() };
                    if !self.people.iter().find(|p| p.id == id).is_some_and(|p| p.link.send(&opened)) {
                        refuse(self, format!("{} is too large to send over Live Share.", shared.path));
                    }
                }
                Err((logged, e)) => {
                    if logged {
                        self.note(format!("Refused {name}'s request to open \"{}\".", wire::clean_name(&path)));
                    }
                    refuse(self, e);
                }
            },
            ToHost::Edit { .. } | ToHost::Save { .. } if self.settings.read_only => refuse(self, "This session is read-only, so the host did not take your change.".into()),
            ToHost::Edit { doc, rev, op } => {
                let Some(shared) = self.docs.get_mut(&doc) else { return refuse(self, "The host closed that file.".into()) };
                match shared.server.receive(rev, &op) {
                    Ok(done) => {
                        buffers.apply(doc, &done, &shared.server.text);
                        self.moved(doc, &done);
                        self.to(id, &ToGuest::Ack { doc });
                        self.all(&ToGuest::Edit { doc, op: done, by: id }, id);
                    }
                    Err(e) => self.remove_with(id, e),
                }
            }
            ToHost::Cursor { doc, sels } => {
                let Some(shared) = self.docs.get(&doc) else { return };
                let (sels, path) = (clamp(sels, shared.server.text.len_chars()), shared.path.clone());
                if let Some(p) = self.people.iter_mut().find(|p| p.id == id) {
                    p.cursor = Some((doc, sels.clone()));
                }
                self.all(&ToGuest::Cursor { doc, path, by: id, sels }, id);
            }
            ToHost::Save { doc } => {
                let Some(path) = self.docs.get(&doc).map(|s| s.path.clone()) else { return };
                match buffers.save(doc) {
                    Ok(()) => self.note(format!("{name} saved {path}.")),
                    Err(e) => refuse(self, e),
                }
            }
        }
    }

    fn open(&mut self, rel: &str, buffers: &mut impl Buffers) -> Result<u64, (bool, String)> {
        let (real, rel) = wire::confine(&self.root, &self.settings.exclude, rel).map_err(|e| (true, e))?;
        if !real.is_file() {
            return Err((false, format!("{rel} is not a file.")));
        }
        if let Some((doc, _)) = self.docs.iter().find(|(_, s)| s.path == rel) {
            return Ok(*doc);
        }
        let too_big = || (false, format!("{rel} is larger than the large-file limit ({} MB), so it is not shared.", self.settings.limit >> 20));
        if !std::fs::metadata(&real).is_ok_and(|m| m.len() <= self.settings.limit) {
            return Err(too_big());
        }
        let doc = self.next;
        let full = rel.split('/').fold(self.settings.folder.clone(), |path, part| path.join(part));
        let text = buffers.load(doc, &full).map_err(|e| (false, e))?;
        if text.len() as u64 > self.settings.limit {
            return Err(too_big());
        }
        self.next += 1;
        self.docs.insert(doc, Shared { path: rel, server: Server::new(&text) });
        Ok(doc)
    }

    fn moved(&mut self, doc: u64, op: &Op) {
        for p in self.people.iter_mut() {
            if let Some((_, sels)) = p.cursor.as_mut().filter(|c| c.0 == doc) {
                shift(sels, op);
            }
        }
    }

    pub fn local_edit(&mut self, doc: u64, op: Op) {
        let Some(shared) = self.docs.get_mut(&doc) else { return };
        if op.is_noop() || !shared.server.local(op.clone()) {
            return;
        }
        self.moved(doc, &op);
        self.all(&ToGuest::Edit { doc, op, by: 0 }, 0);
    }

    pub fn local_cursor(&mut self, at: Option<(u64, Sels)>) {
        let at = at.filter(|(doc, _)| self.docs.contains_key(doc));
        if at == self.me {
            return;
        }
        self.me = at.clone();
        if let Some((doc, sels)) = at {
            let path = self.docs[&doc].path.clone();
            self.all(&ToGuest::Cursor { doc, path, by: 0, sels }, 0);
        }
    }

    pub fn close_doc(&mut self, doc: u64) {
        if self.docs.remove(&doc).is_some() {
            self.all(&ToGuest::Closed { doc }, 0);
            for p in self.people.iter_mut().filter(|p| p.cursor.as_ref().is_some_and(|c| c.0 == doc)) {
                p.cursor = None;
            }
        }
    }

    fn remove_with(&mut self, id: u32, why: &str) {
        let Some(at) = self.people.iter().position(|p| p.id == id) else { return };
        let person = self.people.remove(at);
        person.link.send(&ToGuest::Bye { reason: format!("The host disconnected you: {why}.") });
        self.note(format!("{} was disconnected: {why}.", person.name));
        self.peers();
    }

    pub fn remove(&mut self, id: u32) {
        let name = self.name_of(id);
        let Some(at) = self.people.iter().position(|p| p.id == id) else { return };
        self.people.remove(at).link.send(&ToGuest::Bye { reason: "The host removed you from the session.".into() });
        self.note(format!("Removed {name}."));
        self.peers();
    }

    pub fn stop(&mut self) {
        self.all(&ToGuest::Bye { reason: "The host ended the session.".into() }, u32::MAX);
        self.people.clear();
        if let Some(mut net) = self.net.take() {
            net.stop();
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct Doc {
    pub path: String,
    pub client: Client,
    pub text: Rope,
    pub closed: bool,
}

pub enum Change {
    Opened(u64),
    Apply(u64, Op),
    Closed(u64),
}

pub struct Guest {
    net: Option<net::Guest>,
    pub id: u32,
    pub read_only: bool,
    pub root: String,
    pub people: Vec<(u32, String)>,
    pub cursors: BTreeMap<u32, (u64, String, Sels)>,
    pub docs: BTreeMap<u64, Doc>,
    pub tree: BTreeMap<String, Vec<(String, bool)>>,
    pub ended: Option<String>,
    pub notes: Vec<String>,
    me: Option<(u64, Sels)>,
}

impl Guest {
    pub fn connect(code: &Code, name: &str, ctx: Option<egui::Context>) -> Result<Guest, String> {
        let net = net::Guest::connect(code, name, ctx)?;
        Ok(Guest { net: Some(net), id: 0, read_only: true, root: String::new(), people: vec![], cursors: BTreeMap::new(), docs: BTreeMap::new(), tree: BTreeMap::new(), ended: None, notes: vec![], me: None })
    }

    fn send(&self, msg: &ToHost) {
        if let Some(link) = self.net.as_ref().and_then(|n| n.link.as_ref()) {
            link.send(msg);
        }
    }

    pub fn list(&self, dir: &str) {
        self.send(&ToHost::List { dir: dir.to_owned() });
    }

    pub fn open(&self, path: &str) {
        self.send(&ToHost::Open { path: path.to_owned() });
    }

    pub fn save(&self, doc: u64) {
        self.send(&ToHost::Save { doc });
    }

    pub fn cursor(&mut self, at: Option<(u64, Sels)>) {
        let at = at.filter(|(doc, _)| self.docs.get(doc).is_some_and(|d| !d.closed));
        if at != self.me {
            self.me = at.clone();
            if let Some((doc, sels)) = at {
                self.send(&ToHost::Cursor { doc, sels });
            }
        }
    }

    pub fn edit(&mut self, doc: u64, op: Op) -> bool {
        let Some(d) = self.docs.get_mut(&doc).filter(|d| !d.closed && !self.read_only) else { return false };
        if op.is_noop() || !op.apply(&mut d.text) {
            return false;
        }
        match d.client.local(op) {
            Ok(Some(send)) => {
                let rev = d.client.rev;
                self.send(&ToHost::Edit { doc, rev, op: send });
            }
            Ok(None) => {}
            Err(e) => self.end(format!("This copy of the file is out of step with the host ({e})")),
        }
        true
    }

    fn end(&mut self, why: String) {
        if self.ended.is_none() {
            self.ended = Some(why);
        }
        if let Some(mut net) = self.net.take() {
            net.stop();
        }
    }

    pub fn leave(&mut self) {
        self.end("You left the session.".into());
    }

    pub fn poll(&mut self) -> Vec<Change> {
        let mut out = vec![];
        while let Some(event) = self.net.as_ref().and_then(|n| n.events.try_recv().ok()) {
            match event {
                Event::Msg(_, msg) => self.handle(msg, &mut out),
                Event::Gone(_, why) => self.end(format!("The connection to the host ended: {why}")),
                Event::Joined(..) | Event::Note(_) => {}
            }
        }
        if self.ended.is_some() {
            self.docs.values_mut().for_each(|d| d.closed = true);
        }
        out
    }

    fn handle(&mut self, msg: ToGuest, out: &mut Vec<Change>) {
        match msg {
            ToGuest::Welcome { id, read_only, root } => {
                (self.id, self.read_only, self.root) = (id, read_only, root);
                self.list("");
            }
            ToGuest::Denied { reason } | ToGuest::Bye { reason } => self.end(reason),
            ToGuest::Peers { list } => {
                self.cursors.retain(|id, _| list.iter().any(|p| p.0 == *id));
                self.people = list;
            }
            ToGuest::Listing { dir, entries } => _ = self.tree.insert(dir, entries),
            ToGuest::Opened { doc, path, rev, text } => {
                if !self.docs.get(&doc).is_some_and(|d| !d.closed) {
                    self.docs.insert(doc, Doc { path, client: Client::new(rev), text: Rope::from_str(&text), closed: false });
                }
                out.push(Change::Opened(doc));
            }
            ToGuest::Failed { message } => self.notes.push(message),
            ToGuest::Ack { doc } => {
                let Some(d) = self.docs.get_mut(&doc) else { return };
                if let Some(send) = d.client.ack() {
                    let rev = d.client.rev;
                    self.send(&ToHost::Edit { doc, rev, op: send });
                }
            }
            ToGuest::Edit { doc, op, by: _ } => {
                let Some(d) = self.docs.get_mut(&doc).filter(|d| !d.closed) else { return };
                match d.client.remote(&op).filter(|mine| mine.apply(&mut d.text)) {
                    Some(mine) => {
                        for c in self.cursors.values_mut().filter(|c| c.0 == doc) {
                            shift(&mut c.2, &mine);
                        }
                        out.push(Change::Apply(doc, mine));
                    }
                    None => self.end("This copy of the file is out of step with the host".into()),
                }
            }
            ToGuest::Cursor { doc, path, by, sels } => _ = self.cursors.insert(by, (doc, path, sels)),
            ToGuest::Closed { doc } => {
                if let Some(d) = self.docs.get_mut(&doc) {
                    d.closed = true;
                    out.push(Change::Closed(doc));
                }
            }
        }
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        if let Some(mut net) = self.net.take() {
            net.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct Disk(HashMap<u64, Rope>);

    impl Buffers for Disk {
        fn load(&mut self, doc: u64, path: &Path) -> Result<String, String> {
            let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
            self.0.insert(doc, Rope::from_str(&text));
            Ok(text)
        }

        fn apply(&mut self, doc: u64, op: &Op, text: &Rope) {
            assert!(op.apply(self.0.get_mut(&doc).unwrap()));
            assert_eq!(self.0[&doc], *text);
        }

        fn save(&mut self, _: u64) -> Result<(), String> {
            Ok(())
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-share-net-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "hello world\nsecond line\n").unwrap();
        std::fs::write(dir.join(".env"), "TOKEN=1").unwrap();
        dir
    }

    fn host(dir: &Path, read_only: bool) -> Host {
        let settings = Start { folder: dir.to_path_buf(), bind: IpAddr::from([127, 0, 0, 1]), read_only, name: "Host".into(), exclude: vec!["**/.git".into()], limit: 1 << 20 };
        Host::start(settings, None).unwrap()
    }

    fn until(host: &mut Host, disk: &mut Disk, guests: &mut [&mut Guest], mut done: impl FnMut(&Host, &[&mut Guest]) -> bool) {
        let start = Instant::now();
        while !done(host, guests) {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out; host log: {:?}", host.log);
            host.poll(disk);
            for g in guests.iter_mut() {
                g.poll();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn joined(dir: &Path, read_only: bool, names: &[&str]) -> (Host, Disk, Vec<Guest>) {
        let mut host = host(dir, read_only);
        let code = Code::decode(&host.code()).unwrap();
        let mut guests: Vec<Guest> = names.iter().map(|n| Guest::connect(&code, n, None).unwrap()).collect();
        let mut disk = Disk::default();
        let count = names.len();
        until(&mut host, &mut disk, &mut guests.iter_mut().collect::<Vec<_>>(), |h, g| h.people.len() == count && g.iter().all(|g| g.people.len() == count + 1));
        for g in guests.iter() {
            g.open("a.txt");
        }
        until(&mut host, &mut disk, &mut guests.iter_mut().collect::<Vec<_>>(), |_, g| g.iter().all(|g| g.docs.contains_key(&1)));
        (host, disk, guests)
    }

    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            if n == 0 { 0 } else { (self.0 % n as u64) as usize }
        }

        fn op(&mut self, len: usize) -> Op {
            let mut op = Op::default();
            let at = self.below(len + 1);
            op.retain(at);
            match self.below(3) {
                0 if at < len => op.delete((1 + self.below(3)).min(len - at)),
                1 if at < len => {
                    op.insert(["x", "é", "\n", "🙂"][self.below(4)]);
                    op.delete(1);
                }
                _ => op.insert(["ab", "Z", "\n", "ü"][self.below(4)]),
            }
            op.retain(len - op.base_len().unwrap());
            op
        }
    }

    #[test]
    fn host_and_two_guests_converge_over_loopback_tls() {
        let dir = folder("converge");
        let (mut host, mut disk, mut guests) = joined(&dir, false, &["Ann", "Bo\u{1b}b"]);
        assert!(host.people.iter().any(|p| p.name == "Bob"));
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        for step in 0..300 {
            match rng.below(3) {
                0 => {
                    let len = host.docs[&1].server.text.len_chars();
                    let op = rng.op(len);
                    assert!(op.apply(disk.0.get_mut(&1).unwrap()));
                    host.local_edit(1, op);
                }
                site => {
                    let g = &mut guests[site - 1];
                    let op = rng.op(g.docs[&1].text.len_chars());
                    assert!(g.edit(1, op));
                }
            }
            if step % 7 == 0 {
                host.poll(&mut disk);
                guests.iter_mut().for_each(|g| _ = g.poll());
            }
        }
        until(&mut host, &mut disk, &mut guests.iter_mut().collect::<Vec<_>>(), |h, g| {
            let text = &h.docs[&1].server.text;
            g.iter().all(|g| g.docs[&1].text == *text && g.docs[&1].client.rev == h.docs[&1].server.rev)
        });
        assert_eq!(disk.0[&1].to_string(), host.docs[&1].server.text.to_string());
        assert_ne!(host.docs[&1].server.text.to_string(), "hello world\nsecond line\n");
        guests[0].cursor(Some((1, vec![(2, 4)])));
        until(&mut host, &mut disk, &mut guests.iter_mut().collect::<Vec<_>>(), |_, g| g[1].cursors.get(&g[0].id).is_some_and(|c| c.2 == [(2, 4)]));
        guests[0].open(".env");
        guests[0].open("../a.txt");
        guests[0].list("..");
        until(&mut host, &mut disk, &mut guests.iter_mut().collect::<Vec<_>>(), |_, g| g[0].notes.len() == 3);
        assert_eq!(host.log.iter().filter(|l| l.starts_with("Refused Ann's")).count(), 3);
        assert_eq!(guests[0].tree[""], [("a.txt".to_owned(), false)]);
        host.stop();
        until(&mut host, &mut disk, &mut guests.iter_mut().collect::<Vec<_>>(), |_, g| g.iter().all(|g| g.ended.is_some()));
        assert_eq!(guests[0].ended.as_deref(), Some("The host ended the session."));
        drop(guests);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrong_fingerprint_and_wrong_secret_are_refused() {
        let dir = folder("refuse");
        let mut host = host(&dir, false);
        let mut disk = Disk::default();
        let code = Code::decode(&host.code()).unwrap();
        let forged = Code { fingerprint: [0; 32], ..code.clone() };
        let error = Guest::connect(&forged, "Mallory", None).err().unwrap();
        assert!(error.contains("certificate does not match"), "{error}");
        let mut wrong = Guest::connect(&Code { secret: [9; 16], ..code }, "Eve", None).unwrap();
        until(&mut host, &mut disk, &mut [&mut wrong], |_, g| g[0].ended.is_some());
        assert!(wrong.ended.as_deref().unwrap().contains("secret is wrong"));
        until(&mut host, &mut disk, &mut [], |h, _| h.log.iter().filter(|l| l.contains("was refused")).count() == 2);
        assert!(host.people.is_empty());
        drop(wrong);
        host.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_only_guests_cannot_edit_or_save() {
        let dir = folder("readonly");
        let (mut host, mut disk, mut guests) = joined(&dir, true, &["Ann"]);
        assert!(guests[0].read_only);
        let mut op = Op::default();
        op.insert("evil ");
        op.retain(guests[0].docs[&1].text.len_chars());
        assert!(!guests[0].edit(1, op.clone()));
        assert!(guests[0].net.as_ref().unwrap().link.as_ref().unwrap().send(&ToHost::Edit { doc: 1, rev: 0, op }));
        guests[0].save(1);
        until(&mut host, &mut disk, &mut guests.iter_mut().collect::<Vec<_>>(), |_, g| g[0].notes.len() == 2);
        assert!(guests[0].notes[0].contains("read-only"));
        assert_eq!(host.docs[&1].server.text.to_string(), "hello world\nsecond line\n");
        assert_eq!(disk.0[&1].to_string(), "hello world\nsecond line\n");
        host.stop();
        drop(guests);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_and_malformed_messages_drop_the_guest() {
        let dir = folder("oversized");
        let (mut host, mut disk, mut guests) = joined(&dir, false, &["Ann", "Bob"]);
        let raw = |g: &Guest, bytes: Vec<u8>| assert!(g.net.as_ref().unwrap().link.as_ref().unwrap().raw(bytes));
        raw(&guests[0], (wire::GUEST_CAP as u32 + 1).to_be_bytes().to_vec());
        raw(&guests[1], b"\0\0\0\x02{]".to_vec());
        until(&mut host, &mut disk, &mut guests.iter_mut().collect::<Vec<_>>(), |h, g| h.people.is_empty() && g.iter().all(|g| g.ended.is_some()));
        assert!(host.log.iter().any(|l| l.starts_with("Ann left") && l.contains("byte limit")), "{:?}", host.log);
        assert!(host.log.iter().any(|l| l.starts_with("Bob left") && l.contains("does not understand")), "{:?}", host.log);
        host.stop();
        drop(guests);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removed_guest_is_disconnected_and_stop_closes_the_port() {
        let dir = folder("remove");
        let (mut host, mut disk, mut guests) = joined(&dir, false, &["Ann", "Bob"]);
        let ann = guests[0].id;
        host.remove(ann);
        until(&mut host, &mut disk, &mut guests.iter_mut().collect::<Vec<_>>(), |h, g| g[0].ended.is_some() && h.people.len() == 1 && g[1].people.len() == 2);
        assert_eq!(guests[0].ended.as_deref(), Some("The host removed you from the session."));
        assert!(guests[1].ended.is_none());
        let changes = guests[0].poll();
        assert!(changes.is_empty() && guests[0].docs[&1].closed);
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], host.port()));
        assert!(std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_ok());
        host.stop();
        assert!(host.net.is_none());
        assert!(std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(2)).is_err());
        until(&mut host, &mut disk, &mut guests.iter_mut().collect::<Vec<_>>(), |_, g| g[1].ended.is_some());
        drop(guests);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
