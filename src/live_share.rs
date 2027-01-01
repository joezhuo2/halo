mod net;
pub mod ot;
mod session;
pub mod wire;

use crate::app::Halo;
use crate::command::Command;
use crate::editor::{Editors, Peer};
use crate::theme::Theme;
use crate::ui::{self, icons};
use crate::workbench::View;
use eframe::egui::{self, RichText, Ui, vec2};
use ropey::Rope;
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::Path;
use std::sync::mpsc::Receiver;

#[derive(Default)]
pub struct LiveShare {
    state: State,
    dialog: Option<Dialog>,
    joining: Option<Receiver<Result<session::Guest, String>>>,
    follow: Option<u32>,
    shown: Option<(u64, usize)>,
    asked: Option<String>,
    ended: bool,
    open: BTreeSet<String>,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Host(Box<session::Host>),
    Guest(Box<session::Guest>),
}

struct Dialog {
    join: bool,
    name: String,
    code: String,
    network: bool,
    address: String,
    read_only: bool,
    error: Option<String>,
}

struct Bridge<'a>(&'a mut Editors, &'a egui::Context);

impl session::Buffers for Bridge<'_> {
    fn load(&mut self, doc: u64, path: &Path, limit: u64) -> Result<Option<(String, wire::Look)>, String> {
        self.0.share_load(doc, path, limit)
    }

    fn apply(&mut self, doc: u64, op: &ot::Op, text: &Rope) {
        self.0.share_apply(doc, Some(op), text);
    }

    fn save(&mut self, doc: u64) -> Option<Result<(), String>> {
        self.0.share_save_host(doc, self.1)
    }
}

fn user_name() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_default()
}

fn lan_address() -> String {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).and_then(|s| s.connect(("192.0.2.1", 9)).and_then(|_| s.local_addr()));
    socket.map(|a| a.ip().to_string()).unwrap_or_default()
}

fn shown(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).collect()
}

fn open_shared(g: &session::Guest, editors: &mut Editors, path: &str) {
    match g.docs.iter().find(|(_, d)| d.path == path && !d.closed) {
        Some((doc, d)) => editors.share_open(*doc, &d.path, &d.text.to_string(), d.look.as_ref(), g.read_only),
        None => g.open(path),
    }
}

fn note(ui: &mut Ui, text: &str, color: egui::Color32) {
    ui.add(egui::Label::new(RichText::new(text).size(ui::NOTE).color(color)).wrap());
}

fn people(ui: &mut Ui, theme: &Theme, list: Vec<(u32, String, bool)>, removable: bool, follow: &mut Option<u32>, cmds: &mut Vec<Command>) {
    for (id, name, me) in list {
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(vec2(10.0, 18.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 4.0, if me { theme.text_dim } else { theme.mark_styles[id as usize % theme.mark_styles.len()] });
            let width = ui.available_width() - if me { 0.0 } else if removable { 60.0 } else { 32.0 };
            let galley = ui::elide(ui, &name, egui::FontId::proportional(ui::BODY), theme.text, width);
            let resp = ui.label(galley.clone());
            ui::elided_tip(ui, resp.rect, &galley, &name);
            if me {
                return;
            }
            let following = *follow == Some(id);
            let tip = if following { format!("Stop following {name}") } else { format!("Follow {name}") };
            if ui::icon_button(ui, theme, icons::CROSSHAIR, 24.0, following, &tip).clicked() {
                *follow = None;
                if !following {
                    cmds.push(Command::LiveShareFollowId(id));
                }
            }
            if removable && ui::icon_button(ui, theme, icons::USER_MINUS, 24.0, false, &format!("Remove {name} from the session")).clicked() {
                cmds.push(Command::LiveShareRemove(id));
            }
        });
    }
}

impl LiveShare {
    fn people(&self) -> Vec<(u32, String)> {
        match &self.state {
            State::Host(h) => h.people.iter().map(|p| (p.id, p.name.clone())).collect(),
            State::Guest(g) => g.people.iter().filter(|p| p.0 != g.id).map(|p| (p.0, wire::clean_name(&p.1))).collect(),
            State::Idle => vec![],
        }
    }

    fn sync(&mut self, editors: &mut Editors, ctx: &egui::Context) -> bool {
        match &mut self.state {
            State::Idle => false,
            State::Host(h) => {
                for (doc, result) in editors.take_share_saved() {
                    h.saved(doc, result);
                }
                let gone: Vec<u64> = h.docs.iter().filter(|(d, s)| !editors.share_holds(**d, &s.file)).map(|(d, _)| *d).collect();
                for doc in gone {
                    h.close_doc(doc);
                    editors.share_end(Some(doc), None, &[]);
                }
                for (doc, rope) in editors.share_changes() {
                    if let Some(op) = h.docs.get(&doc).map(|s| ot::diff(&s.server.text, &rope)) {
                        h.local_edit(doc, op);
                    }
                }
                let any = h.poll(&mut Bridge(editors, ctx));
                h.local_cursor(editors.share_active(), editors.active_path());
                editors.peers = h.people.iter().filter_map(|p| p.cursor.clone().map(|(doc, sels)| Peer { doc, name: p.name.clone(), color: p.id as usize, sels })).collect();
                any
            }
            State::Guest(g) => {
                for (doc, rope) in editors.share_changes() {
                    let Some(d) = g.docs.get(&doc).filter(|d| d.text != rope) else { continue };
                    let op = ot::diff(&d.text, &rope);
                    if !g.edit(doc, op) {
                        let text = g.docs[&doc].text.clone();
                        editors.share_apply(doc, None, &text);
                    }
                }
                let changes = g.poll();
                let any = !changes.is_empty();
                for change in changes {
                    match change {
                        session::Change::Opened(doc) => {
                            if let Some(d) = g.docs.get(&doc) {
                                editors.share_open(doc, &d.path, &d.text.to_string(), d.look.as_ref(), g.read_only);
                            }
                        }
                        session::Change::Apply(doc, op) => {
                            if let Some(d) = g.docs.get(&doc) {
                                editors.share_apply(doc, Some(&op), &d.text);
                            }
                        }
                        session::Change::Closed(doc) => editors.share_end(Some(doc), Some("The host closed this file, so it is read-only now. Use Save As to keep a copy."), &g.unsent()),
                    }
                }
                for text in std::mem::take(&mut g.fresh) {
                    ui::notify_warning(shown(&text));
                }
                if let Some(why) = g.ended.as_deref().filter(|_| !self.ended) {
                    self.ended = true;
                    self.follow = None;
                    let text = format!("Live Share ended: {why} Shared files are read-only now; use Save As to keep a copy.");
                    editors.share_end(None, Some(&text), &g.unsent());
                    ui::notify_warning(text);
                }
                for doc in editors.take_share_saves() {
                    g.save(doc);
                }
                g.cursor(editors.share_active());
                let name = |id: u32| g.people.iter().find(|p| p.0 == id).map_or_else(String::new, |p| wire::clean_name(&p.1));
                editors.peers = g.cursors.iter().filter(|c| *c.0 != g.id).map(|(id, (doc, _, sels))| Peer { doc: *doc, name: name(*id), color: *id as usize, sels: sels.clone() }).collect();
                any
            }
        }
    }

    fn follow(&mut self, editors: &mut Editors, ctx: &egui::Context) {
        let Some(id) = self.follow else { return };
        let typed = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::MouseWheel { .. } | egui::Event::Key { pressed: true, .. })));
        let here = self.people().iter().any(|p| p.0 == id);
        if typed || !here {
            (self.follow, self.shown, self.asked) = (None, None, None);
            return;
        }
        let target = match &self.state {
            State::Host(h) => h.people.iter().find(|p| p.id == id).and_then(|p| p.cursor.as_ref()).and_then(|(doc, sels)| Some((*doc, String::new(), sels.first()?.1))),
            State::Guest(g) => g.cursors.get(&id).and_then(|(doc, path, sels)| Some((*doc, path.clone(), sels.first()?.1))),
            State::Idle => None,
        };
        let Some((doc, path, at)) = target.filter(|t| self.shown != Some((t.0, t.2))) else { return };
        if editors.share_reveal(doc, at) {
            (self.shown, self.asked) = (Some((doc, at)), None);
        } else if let State::Guest(g) = &self.state
            && self.asked.as_deref() != Some(path.as_str())
        {
            open_shared(g, editors, &path);
            self.asked = Some(path);
        }
    }
}

impl Halo {
    pub(crate) fn live_share_command(&mut self, cmd: Command, ctx: &egui::Context) {
        use Command::*;
        if matches!(cmd, LiveShareStart | LiveShareJoin) && matches!(&self.share.state, State::Guest(g) if g.ended.is_some()) {
            self.live_share_stop(false);
        }
        let busy = !matches!(self.share.state, State::Idle) || self.share.joining.is_some();
        match cmd {
            LiveShareStart | LiveShareJoin if busy => ui::notify_info("A Live Share session is already running. Stop it first."),
            LiveShareStart if self.session.folder.is_none() => ui::notify_info("Open a folder to share it with Live Share."),
            LiveShareStart | LiveShareJoin => {
                let name = user_name();
                self.share.dialog = Some(Dialog { join: cmd == LiveShareJoin, name, code: String::new(), network: false, address: String::new(), read_only: false, error: None });
            }
            LiveShareStop => self.live_share_stop(true),
            LiveShareCopyCode => match &self.share.state {
                State::Host(h) => {
                    ctx.copy_text(h.code());
                    ui::notify_info("The join code is copied. Anyone who has it can edit the files in the shared folder.");
                }
                _ => ui::notify_info("Start a Live Share session to get a join code."),
            },
            LiveShareFollow => {
                let items: Vec<_> = self.share.people().into_iter().map(|(id, name)| (name, String::new(), LiveShareFollowId(id))).collect();
                match items.is_empty() {
                    true => ui::notify_info("Nobody else is in a Live Share session with you."),
                    false => self.search.pick("Select a participant to follow", items),
                }
            }
            LiveShareFollowId(id) => (self.share.follow, self.share.shown, self.share.asked) = (Some(id), None, None),
            LiveShareRemove(id) => {
                if let State::Host(h) = &mut self.share.state {
                    h.remove(id);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn live_share_stop(&mut self, tell: bool) {
        let share = &mut self.share;
        (share.follow, share.shown, share.asked, share.ended, share.joining) = (None, None, None, false, None);
        share.open.clear();
        match std::mem::take(&mut share.state) {
            State::Host(mut h) => {
                h.stop();
                self.editors.share_end(None, None, &[]);
                if tell {
                    ui::notify_info("The Live Share session ended and the port is closed.");
                }
            }
            State::Guest(mut g) => {
                let ended = g.ended.is_some();
                g.leave();
                if !ended {
                    self.editors.share_end(None, Some("You left the Live Share session. Shared files are read-only now; use Save As to keep a copy."), &g.unsent());
                }
            }
            State::Idle if tell => ui::notify_info("There is no Live Share session to stop."),
            State::Idle => {}
        }
    }

    fn live_share_go(&mut self, d: &Dialog, ctx: &egui::Context) -> Result<(), String> {
        let name = wire::clean_name(&d.name);
        if d.join {
            let code = wire::Code::decode(&d.code)?;
            let (tx, rx) = std::sync::mpsc::channel();
            let wake = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(session::Guest::connect(&code, &name, Some(wake.clone())));
                wake.request_repaint();
            });
            self.share.joining = Some(rx);
            return Ok(());
        }
        let folder = self.session.folder.clone().ok_or("Open a folder to share it with Live Share.")?;
        let bind = match d.network {
            true => d.address.trim().parse::<IpAddr>().ok().filter(|ip| !ip.is_unspecified()).ok_or("Enter this computer's address on the network, such as 192.168.1.20.")?,
            false => IpAddr::from([127, 0, 0, 1]),
        };
        let start = session::Start { folder, bind, read_only: d.read_only, name, exclude: self.settings.files_exclude.clone(), limit: (self.settings.large_mb << 20).min(32 << 20) };
        let host = session::Host::start(start, Some(ctx.clone()))?;
        ctx.copy_text(host.code());
        ui::notify_info("Live Share started and the join code is copied. Send it only to the people you invite: anyone who has it can edit the shared files.");
        self.share.state = State::Host(Box::new(host));
        self.reveal(View::LiveShare);
        Ok(())
    }

    fn live_share_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.share.dialog.take() else { return };
        let theme = self.theme.clone();
        let folder = self.session.folder.as_deref().and_then(Path::file_name).map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let mut done = None;
        let modal = ui::modal(ctx, "live_share_dialog", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(420.0);
            ui.heading(if d.join { "Join a Live Share session" } else { "Start a Live Share session" });
            ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
            let field = |ui: &mut Ui, hint: &str, text: &mut String, first: bool| {
                let resp = ui.add(egui::TextEdit::singleline(text).hint_text(hint).margin(ui::FIELD).desired_width(f32::INFINITY));
                if first && ui.memory(|m| m.focused().is_none()) {
                    resp.request_focus();
                }
            };
            if d.join {
                note(ui, "Paste the join code the host sent you. Your edits go straight to the host's files.", theme.text_dim);
                field(ui, "Join code (halo-share:...)", &mut d.code, true);
                field(ui, "Your name", &mut d.name, false);
            } else {
                note(ui, &format!("Share the folder {folder}. Guests can list, open, edit and save its text files. Files hidden from the Explorer, .git and secret files such as .env are never shared."), theme.text_dim);
                field(ui, "Your name", &mut d.name, true);
                ui::checkbox(ui, &theme, &mut d.read_only, "Guests can only read");
                if ui::checkbox(ui, &theme, &mut d.network, "Share on the local network").changed() && d.network && d.address.is_empty() {
                    d.address = lan_address();
                }
                if d.network {
                    field(ui, "Address to listen on", &mut d.address, false);
                    note(ui, "Anyone on the network who has the join code can edit the files in this folder.", theme.warning);
                } else {
                    note(ui, "Only this computer can connect. To invite someone else, forward the port over SSH or a tunnel; the README explains how.", theme.text_dim);
                }
            }
            if let Some(error) = &d.error {
                note(ui, error, theme.error);
            }
            ui.horizontal(|ui| {
                if keys.primary(ui, if d.join { "Join" } else { "Start" }, !d.join || !d.code.trim().is_empty()) {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        if done.is_none() && modal.should_close() {
            done = Some(false);
        }
        match done {
            Some(true) => {
                if let Err(error) = self.live_share_go(&d, ctx) {
                    d.error = Some(error);
                    self.share.dialog = Some(d);
                }
            }
            Some(false) => {}
            None => self.share.dialog = Some(d),
        }
    }

    pub(crate) fn live_share_frame(&mut self, ctx: &egui::Context) {
        self.live_share_dialog(ctx);
        if let Some(result) = self.share.joining.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.share.joining = None;
            match result {
                Ok(guest) => {
                    self.share.state = State::Guest(Box::new(guest));
                    self.reveal(View::LiveShare);
                }
                Err(error) => ui::notify(error),
            }
        }
        if self.share.sync(&mut self.editors, ctx) {
            ctx.request_repaint();
        }
        self.share.follow(&mut self.editors, ctx);
    }

    pub(crate) fn live_share_status(&self) -> Option<String> {
        let what = match &self.share.state {
            State::Idle if self.share.joining.is_some() => "connecting".to_owned(),
            State::Idle => return None,
            State::Host(h) => match h.people.len() {
                0 => "hosting, no guests yet".to_owned(),
                1 => "hosting, 1 guest".to_owned(),
                n => format!("hosting, {n} guests"),
            },
            State::Guest(g) if g.ended.is_some() => "ended".to_owned(),
            State::Guest(_) => "joined".to_owned(),
        };
        Some(format!("{} Live Share: {what}", icons::USERS_THREE))
    }

    pub(crate) fn live_share_view(&mut self, ui: &mut Ui) {
        let Self { share, editors, cmds, theme, .. } = self;
        ui::section_header(ui, theme, "Live Share");
        egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            egui::ScrollArea::vertical().id_salt("live_share").auto_shrink(false).show(ui, |ui| {
                let LiveShare { state, follow, open, joining, .. } = share;
                match state {
                    State::Idle => {
                        note(ui, "Edit files together in real time. Guests connect straight to this computer, with no server in between.", theme.text_dim);
                        if joining.is_some() {
                            note(ui, "Connecting to the host...", theme.text);
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Start Session").clicked() {
                                cmds.push(Command::LiveShareStart);
                            }
                            if ui.button("Join Session").clicked() {
                                cmds.push(Command::LiveShareJoin);
                            }
                        });
                    }
                    State::Host(h) => {
                        let access = if h.settings.read_only { "Guests can only read." } else { "Guests can edit and save." };
                        note(ui, &format!("Sharing {} on port {}. {access}", h.settings.folder.display(), h.port()), theme.text_dim);
                        ui.horizontal(|ui| {
                            if ui.button("Copy Join Code").clicked() {
                                cmds.push(Command::LiveShareCopyCode);
                            }
                            if ui.button("Stop Session").clicked() {
                                cmds.push(Command::LiveShareStop);
                            }
                        });
                        ui.label(RichText::new("PARTICIPANTS").size(ui::SMALL).color(theme.text_dim));
                        let list = std::iter::once((0, format!("{} (you, host)", h.settings.name), true)).chain(h.people.iter().map(|p| (p.id, p.name.clone(), false))).collect();
                        people(ui, theme, list, true, follow, cmds);
                        ui.label(RichText::new("ACTIVITY").size(ui::SMALL).color(theme.text_dim));
                        for line in h.log.iter().rev().take(50) {
                            note(ui, &shown(line), theme.text_dim);
                        }
                    }
                    State::Guest(g) => {
                        match &g.ended {
                            Some(why) => note(ui, &format!("The session ended: {}", shown(why)), theme.warning),
                            None if g.read_only => note(ui, &format!("Joined {} (read-only).", shown(&g.root)), theme.text_dim),
                            None => note(ui, &format!("Joined {}.", shown(&g.root)), theme.text_dim),
                        }
                        if ui.button(if g.ended.is_some() { "Close" } else { "Leave Session" }).clicked() {
                            cmds.push(Command::LiveShareStop);
                        }
                        ui.label(RichText::new("PARTICIPANTS").size(ui::SMALL).color(theme.text_dim));
                        let list = g.people.iter().map(|p| (p.0, wire::clean_name(&p.1) + if p.0 == 0 { " (host)" } else { "" }, p.0 == g.id)).collect();
                        people(ui, theme, list, false, follow, cmds);
                        ui.label(RichText::new("SHARED FILES").size(ui::SMALL).color(theme.text_dim));
                        tree(ui, theme, g, editors, open, "", 0);
                        for line in g.notes.iter().rev().take(20) {
                            note(ui, &shown(line), theme.warning);
                        }
                    }
                }
            });
        });
    }
}

fn tree(ui: &mut Ui, theme: &Theme, g: &session::Guest, editors: &mut Editors, open: &mut BTreeSet<String>, dir: &str, depth: usize) {
    let Some(entries) = g.tree.get(dir) else {
        return note(ui, "Loading...", theme.text_dim);
    };
    for (name, is_dir) in entries {
        let is_dir = *is_dir;
        let path = if dir.is_empty() { name.clone() } else { format!("{dir}/{name}") };
        let expanded = is_dir && open.contains(&path);
        let icon = match (is_dir, expanded) {
            (true, true) => icons::FOLDER_OPEN,
            (true, false) => icons::FOLDER,
            _ => icons::FILE,
        };
        let resp = ui.horizontal(|ui| {
            ui.add_space(depth as f32 * 12.0);
            ui.add(egui::Button::new(RichText::new(format!("{icon}  {}", shown(name))).size(ui::BODY).color(theme.text)).frame(false))
        });
        if resp.inner.clicked() {
            match is_dir {
                true if expanded => _ = open.remove(&path),
                true => {
                    if !g.tree.contains_key(&path) {
                        g.list(&path);
                    }
                    open.insert(path.clone());
                }
                false => open_shared(g, editors, &path),
            }
        }
        if expanded {
            tree(ui, theme, g, editors, open, &path, depth + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn pump(a: &mut LiveShare, ea: &mut Editors, b: &mut LiveShare, eb: &mut Editors, done: impl Fn(&LiveShare, &Editors, &LiveShare, &Editors) -> bool) {
        let start = Instant::now();
        while !done(a, ea, b, eb) {
            assert!(start.elapsed() < Duration::from_secs(20), "timed out");
            let ctx = egui::Context::default();
            a.sync(ea, &ctx);
            b.sync(eb, &ctx);
            b.follow(eb, &ctx);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn texts(ea: &Editors, eb: &Editors) -> (Option<String>, Option<String>) {
        let one = |e: &Editors| e.share_docs().first().map(|doc| e.share_text(*doc));
        (one(ea), one(eb))
    }

    #[test]
    fn editors_on_both_sides_stay_in_step_over_loopback_tls() {
        let dir = std::env::temp_dir().join(format!("halo-share-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        let start = session::Start { folder: dir.clone(), bind: IpAddr::from([127, 0, 0, 1]), read_only: false, name: "Host".into(), exclude: vec![], limit: 1 << 20 };
        let host = session::Host::start(start, None).unwrap();
        let code = wire::Code::decode(&host.code()).unwrap();
        let mut a = LiveShare { state: State::Host(Box::new(host)), ..Default::default() };
        let mut b = LiveShare { state: State::Guest(Box::new(session::Guest::connect(&code, "Ann", None).unwrap())), ..Default::default() };
        let (mut ea, mut eb) = (Editors::new(), Editors::new());
        let guest = |s: &LiveShare| match &s.state {
            State::Guest(g) => g.tree.contains_key(""),
            _ => false,
        };
        pump(&mut a, &mut ea, &mut b, &mut eb, |_, _, b, _| guest(b));
        if let State::Guest(g) = &b.state {
            open_shared(g, &mut eb, "a.txt");
        }
        pump(&mut a, &mut ea, &mut b, &mut eb, |_, _, _, eb| !eb.share_docs().is_empty());
        let (ctx, settings) = (egui::Context::default(), crate::settings::Settings::default());
        ea.exec(&Command::PasteText("host ".into()), &settings, &ctx);
        eb.exec(&Command::PasteText("guest ".into()), &settings, &ctx);
        pump(&mut a, &mut ea, &mut b, &mut eb, |_, ea, _, eb| {
            let (x, y) = texts(ea, eb);
            x == y && x.is_some_and(|t| t.contains("host ") && t.contains("guest ") && t.ends_with("one\n"))
        });
        assert_eq!(b.people().len(), 1);
        eb.exec(&Command::Save, &settings, &ctx);
        let want = texts(&ea, &eb).0.unwrap();
        pump(&mut a, &mut ea, &mut b, &mut eb, |_, _, _, _| std::fs::read_to_string(dir.join("a.txt")).is_ok_and(|t| t.replace("\r\n", "\n") == want));
        if let State::Host(h) = &mut a.state {
            h.stop();
        }
        pump(&mut a, &mut ea, &mut b, &mut eb, |_, _, b, _| b.ended);
        assert!(eb.share_docs().is_empty());
        drop((a, b));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn following_opens_the_hosts_file_and_reopens_a_closed_one() {
        let dir = std::env::temp_dir().join(format!("halo-share-follow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.txt", "b.txt"] {
            std::fs::write(dir.join(name), name.repeat(3)).unwrap();
        }
        let start = session::Start { folder: dir.clone(), bind: IpAddr::from([127, 0, 0, 1]), read_only: false, name: "Host".into(), exclude: vec![], limit: 1 << 20 };
        let host = session::Host::start(start, None).unwrap();
        let code = wire::Code::decode(&host.code()).unwrap();
        let mut a = LiveShare { state: State::Host(Box::new(host)), ..Default::default() };
        let mut b = LiveShare { state: State::Guest(Box::new(session::Guest::connect(&code, "Ann", None).unwrap())), ..Default::default() };
        let (mut ea, mut eb) = (Editors::new(), Editors::new());
        let (ctx, settings) = (egui::Context::default(), crate::settings::Settings::default());
        pump(&mut a, &mut ea, &mut b, &mut eb, |a, _, b, _| !a.people().is_empty() && !b.people().is_empty());
        b.follow = Some(0);
        let shown = |e: &Editors| e.share_active().map(|(doc, _)| e.share_text(doc));
        let show = |ea: &mut Editors, name: &str| {
            ea.open_kept(&dir.join(name));
            let start = Instant::now();
            while ea.status().is_none() {
                ea.poll_background(&ctx);
                assert!(start.elapsed() < Duration::from_secs(20));
            }
        };
        show(&mut ea, "b.txt");
        pump(&mut a, &mut ea, &mut b, &mut eb, |_, _, _, eb| shown(eb).is_some_and(|t| t.starts_with("b.txt")));
        eb.exec(&Command::CloseEditor, &settings, &ctx);
        assert!(eb.share_docs().is_empty());
        ea.exec(&Command::GoTo(1, 4), &settings, &ctx);
        pump(&mut a, &mut ea, &mut b, &mut eb, |_, _, _, eb| shown(eb).is_some_and(|t| t.starts_with("b.txt")));
        show(&mut ea, "a.txt");
        pump(&mut a, &mut ea, &mut b, &mut eb, |_, _, _, eb| shown(eb).is_some_and(|t| t.starts_with("a.txt")));
        ea.path_changed(&dir.join("a.txt"), Some(&dir.join(".env")));
        pump(&mut a, &mut ea, &mut b, &mut eb, |_, ea, _, eb| ea.share_docs().len() == 1 && eb.share_docs().len() == 1);
        drop((a, b));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
