use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanelTab {
    Problems,
    Output,
    Debug,
    Terminal,
    Ports,
    Tests,
}

pub(super) struct Group {
    pub(super) panes: Vec<Terminal>,
    pub(super) active: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PortRow {
    pub(super) port: u16,
    pub(super) address: String,
    pub(super) pid: String,
    pub(super) process: String,
}

pub(super) const PORTS_EVERY: Duration = Duration::from_secs(5);

pub(super) fn one_per_process(mut rows: Vec<PortRow>) -> Vec<PortRow> {
    rows.sort_by(|a, b| (a.port, &a.pid).cmp(&(b.port, &b.pid)));
    rows.dedup_by(|a, b| (a.port, &a.pid) == (b.port, &b.pid));
    rows
}

#[cfg(any(windows, test))]
pub(super) fn parse_netstat(text: &str) -> Vec<(String, u16, String)> {
    text.lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 4 || parts[0] != "TCP" || !parts[2].ends_with(":0") {
                return None;
            }
            let (address, port) = parts[1].rsplit_once(':')?;
            Some((address.to_owned(), port.parse().ok()?, parts[parts.len() - 1].to_owned()))
        })
        .collect()
}

#[cfg(windows)]
pub(super) fn list_ports() -> Vec<PortRow> {
    let names: HashMap<String, String> = crate::editor::process_view::running().into_iter().map(|p| (p.pid.to_string(), p.name)).collect();
    let rows = parse_netstat(&output_of("netstat", &["-ano"])).into_iter();
    one_per_process(rows.map(|(address, port, pid)| PortRow { port, address, process: names.get(&pid).cloned().unwrap_or_default(), pid }).collect())
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn parse_lsof(text: &str) -> Vec<PortRow> {
    let rows = text
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.split_whitespace().collect();
            let (address, port) = parts.get(8)?.rsplit_once(':')?;
            Some(PortRow { port: port.parse().ok()?, address: address.to_owned(), pid: parts[1].to_owned(), process: parts[0].replace("\\x20", " ") })
        })
        .collect();
    one_per_process(rows)
}

#[cfg(target_os = "macos")]
pub(super) fn list_ports() -> Vec<PortRow> {
    parse_lsof(&output_of("lsof", &["+c0", "-nP", "-iTCP", "-sTCP:LISTEN"]))
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(super) fn parse_ss(text: &str) -> Vec<PortRow> {
    let mut rows = vec![];
    for line in text.lines() {
        let (socket, users) = line.split_once("users:((").unwrap_or((line, ""));
        let Some((address, port)) = socket.split_whitespace().nth(3).and_then(|a| a.rsplit_once(':')) else { continue };
        let Ok(port) = port.parse() else { continue };
        let owner = |user: &str| {
            let (name, rest) = user.rsplit_once("\",pid=")?;
            Some((name.trim_start_matches('"').to_owned(), rest.split(',').next()?.to_owned()))
        };
        let mut owners: Vec<(String, String)> = users.split("),(").filter_map(owner).collect();
        if owners.is_empty() {
            owners.push(Default::default());
        }
        rows.extend(owners.into_iter().map(|(process, pid)| PortRow { port, address: address.to_owned(), pid, process }));
    }
    one_per_process(rows)
}

#[cfg(all(unix, not(target_os = "macos")))]
pub(super) fn list_ports() -> Vec<PortRow> {
    parse_ss(&output_of("ss", &["-ltnpH"]))
}

pub(super) fn default_profile(settings: &Settings, cwd: Option<&Path>) -> Option<ShellProfile> {
    match cwd.and_then(crate::wsl::parse) {
        Some((distro, dir)) => Some(ShellProfile { name: distro.clone(), program: "wsl.exe".into(), args: crate::docker::native(vec!["-d".into(), distro, "--cd".into(), dir]) }),
        None => settings.default_profile().cloned(),
    }
}

pub struct BottomPanel {
    pub tab: PanelTab,
    pub(super) groups: Vec<Group>,
    pub(super) active: usize,
    next_id: u64,
    pub(super) started: bool,
    error: Option<String>,
    focused: bool,
    pub(super) ports: Vec<PortRow>,
    ports_rx: Option<Receiver<Vec<PortRow>>>,
    ports_loaded: bool,
    pub(super) ports_at: Option<Instant>,
    pub inside: Option<crate::devcontainer::Inside>,
    run_id: Option<u64>,
    mirrored: Option<u64>,
    pub(super) run_line: String,
    pub(super) debug: String,
    pub console: crate::debug::Console,
    pub test_output: String,
    integrate: bool,
    pub(super) renaming: Option<(u64, String, bool, String)>,
    pub(super) problems: ProblemFilter,
    pub env: Vec<(String, String)>,
    pub hosts: Option<PathBuf>,
    keep_alive: Option<usize>,
    lost: Vec<Saved>,
}

#[derive(Default)]
pub(super) struct ProblemFilter {
    pub(super) text: String,
    pub(super) hide: [bool; 3],
    active_only: bool,
}

impl ProblemFilter {
    pub(super) fn shows(&self, path: &Path, problem: &Diagnostic) -> bool {
        let needle = self.text.trim().to_lowercase();
        let found = |text: &str| text.to_lowercase().contains(&needle);
        problem.severity <= 3
            && !self.hide[(problem.severity as usize).clamp(1, 3) - 1]
            && (needle.is_empty() || found(&problem.message) || found(&problem.source) || found(&path.to_string_lossy()))
    }
}



impl BottomPanel {
    pub fn new() -> Self {
        Self {
            tab: PanelTab::Terminal,
            groups: vec![],
            active: 0,
            next_id: 1,
            started: false,
            error: None,
            focused: false,
            ports: vec![],
            ports_rx: None,
            ports_loaded: false,
            ports_at: None,
            inside: None,
            run_id: None,
            mirrored: None,
            run_line: String::new(),
            debug: String::new(),
            console: Default::default(),
            test_output: String::new(),
            integrate: true,
            renaming: None,
            problems: ProblemFilter::default(),
            env: vec![],
            hosts: None,
            keep_alive: None,
            lost: vec![],
        }
    }

    pub fn has_focus(&self) -> bool {
        self.focused
    }

    fn configure(&mut self, settings: &Settings) {
        self.integrate = settings.shell_integration;
        self.keep_alive = crate::terminal_restore::keep_alive(settings);
    }

    fn link(&self) -> Backend<'_> {
        match (self.hosts.as_deref(), self.keep_alive) {
            (Some(dir), Some(lines)) => Backend::Start(dir, lines),
            _ => Backend::Local,
        }
    }

    pub fn focus(&mut self) {
        if let Some(pane) = self.active_pane() {
            pane.focus();
        }
    }

    pub fn blur(&mut self) {
        self.focused = false;
    }

    fn profile(&self, settings: &Settings, cwd: Option<&Path>) -> Option<ShellProfile> {
        match &self.inside {
            Some(inside) => Some(inside.profile(cwd)),
            None => default_profile(settings, cwd),
        }
    }

    pub fn listening(&self) -> Option<Vec<(u16, String, String)>> {
        self.ports_loaded.then(|| self.ports.iter().map(|r| (r.port, r.process.clone(), r.pid.clone())).collect())
    }

    pub fn show_tests(&mut self) {
        self.tab = PanelTab::Tests;
    }

    pub fn show_debug(&mut self) {
        self.tab = PanelTab::Debug;
    }

    pub fn launch(&mut self, name: &str, program: &str, args: &[String], cwd: Option<&Path>, env: &[(String, String)], ctx: &egui::Context) -> Result<Option<u32>, String> {
        let id = self.next_id;
        self.next_id += 1;
        let mut terminal = Terminal::spawn_with(id, name, program, args, cwd, env, ctx.clone()).map_err(|e| format!("Could not start {program}: {e}"))?;
        terminal.home.clone_from(&self.hosts);
        let pid = terminal.pid;
        let old = self.task_position(|p| p.task.is_none() && p.profile.is_none() && !p.is_alive() && p.name == name);
        (self.active, self.started, self.tab) = (self.place(terminal, old), true, PanelTab::Terminal);
        Ok(pid)
    }

    fn spawn(&mut self, profile: &ShellProfile, cwd: Option<&Path>, ctx: &egui::Context) -> Option<Terminal> {
        let id = self.next_id;
        self.next_id += 1;
        match Terminal::spawn_shell(id, profile, cwd, self.integrate, "", &self.env, self.link(), ctx.clone()) {
            Ok(mut terminal) => {
                self.error = None;
                terminal.home.clone_from(&self.hosts);
                Some(terminal)
            }
            Err(error) => {
                self.error = Some(format!("Could not start {} ({}): {error}", profile.name, profile.program));
                None
            }
        }
    }

    fn new_group(&mut self, profile: Option<&ShellProfile>, cwd: Option<&Path>, ctx: &egui::Context) {
        self.tab = PanelTab::Terminal;
        self.started = true;
        let Some(profile) = profile.cloned() else {
            self.error = Some("No terminal profile is configured in settings.json.".into());
            return;
        };
        if let Some(terminal) = self.spawn(&profile, cwd, ctx) {
            self.active = self.place(terminal, None);
        }
    }

    fn split(&mut self, settings: &Settings, cwd: Option<&Path>, ctx: &egui::Context) {
        let Some(pane) = self.groups.get(self.active).filter(|g| g.panes.iter().all(|p| p.task.is_none())).and_then(|g| g.panes.get(g.active)) else {
            self.new_group(self.profile(settings, cwd).as_ref(), cwd, ctx);
            return;
        };
        let here = pane.cwd().filter(|d| crate::wsl::reachable(d, cwd)).or_else(|| cwd.map(Path::to_path_buf));
        let Some(profile) = self.split_profile(pane, settings, here.as_deref()) else { return };
        if let Some(terminal) = self.spawn(&profile, here.as_deref(), ctx) {
            let group = &mut self.groups[self.active];
            group.panes.push(terminal);
            group.active = group.panes.len() - 1;
        }
    }

    pub(super) fn split_profile(&self, pane: &Terminal, settings: &Settings, here: Option<&Path>) -> Option<ShellProfile> {
        let start = pane.start_dir.as_deref();
        let made = self.profile(settings, start).filter(|_| self.inside.is_some() || start.is_some_and(|d| crate::wsl::parse(d).is_some()));
        let alike = |a: &ShellProfile, b: &ShellProfile| {
            (&a.name, &a.program, a.args.len()) == (&b.name, &b.program, b.args.len()) && a.args.iter().zip(&b.args).filter(|(a, b)| a != b).count() <= 1
        };
        if let Some(own) = pane.profile.as_ref().filter(|own| !made.is_some_and(|made| alike(own, &made))) {
            return Some(own.clone());
        }
        let reported = pane.integration.lock().unwrap().cwd.clone().filter(|dir| dir.starts_with('/'));
        match (&self.inside, reported) {
            (Some(inside), Some(dir)) => Some(inside.profile_at(&dir)),
            _ => self.profile(settings, here),
        }
    }

    pub fn run_shell(&self, settings: &Settings, cwd: Option<&Path>) -> crate::shell::Shell {
        let running = self.groups.iter().flat_map(|g| &g.panes).find(|p| Some(p.id) == self.run_id && p.is_alive() && p.running() != Some(true)).and_then(|p| p.profile.clone());
        running.or_else(|| self.profile(settings, cwd)).map_or(crate::shell::Shell::Posix, |p| crate::shell::Shell::of(&p.program))
    }

    pub fn run(&mut self, line: &str, settings: &Settings, cwd: Option<&Path>, ctx: &egui::Context) {
        let find = |groups: &[Group], id: Option<u64>| {
            let pane = |g: &Group| g.panes.iter().position(|p| Some(p.id) == id && p.is_alive() && p.running() != Some(true));
            groups.iter().enumerate().find_map(|(index, g)| Some((index, pane(g)?)))
        };
        self.configure(settings);
        if find(&self.groups, self.run_id).is_none() {
            self.run_id = Some(self.next_id);
            self.new_group(self.profile(settings, cwd).as_ref(), cwd, ctx);
        }
        let Some((index, pane)) = find(&self.groups, self.run_id) else { return };
        self.tab = PanelTab::Terminal;
        self.active = index;
        self.groups[index].active = pane;
        self.groups[index].panes[pane].write(format!("{line}\r"));
        self.groups[index].panes[pane].focus();
        self.mirror(self.groups[index].panes[pane].id, line);
        self.console.shown = false;
    }

    fn mirror(&mut self, id: u64, line: &str) {
        (self.mirrored, self.run_line, self.debug) = (Some(id), line.to_owned(), String::new());
    }

    fn task_position(&self, matches: impl Fn(&Terminal) -> bool) -> Option<(usize, usize)> {
        self.groups.iter().enumerate().find_map(|(g, group)| Some((g, group.panes.iter().position(&matches)?)))
    }

    pub fn run_task(
        &mut self,
        label: &str,
        (program, args): (&str, &[String]),
        env: &std::collections::BTreeMap<String, String>,
        cwd: Option<&Path>,
        reveal: bool,
        ctx: &egui::Context,
    ) -> Result<u64, String> {
        let id = self.next_id;
        self.next_id += 1;
        let env: HashMap<String, String> = env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let terminal = Terminal::start(id, label, program, args, &env, cwd, Some(label), "", Backend::Local, ctx.clone())
            .map_err(|e| format!("Could not start task {label} ({program}): {e}"))?;
        self.started = true;
        let old = self.task_position(|p| p.task.as_deref() == Some(label));
        let group = self.place(terminal, old);
        if reveal {
            (self.active, self.tab) = (group, PanelTab::Terminal);
            self.mirror(id, label);
        }
        Ok(id)
    }

    fn place(&mut self, mut terminal: Terminal, old: Option<(usize, usize)>) -> usize {
        let Some((g, p)) = old else {
            self.groups.push(Group { panes: vec![terminal], active: 0 });
            return self.groups.len() - 1;
        };
        let group = &mut self.groups[g];
        let was = &group.panes[p];
        (terminal.label, terminal.color) = (was.label.clone(), was.color);
        terminal.want_focus |= self.focused && was.focused;
        (group.panes[p], group.active) = (terminal, p);
        g
    }

    pub fn reveal_task(&mut self, id: u64) {
        if let Some((g, p)) = self.task_position(|t| t.id == id) {
            (self.tab, self.active, self.groups[g].active) = (PanelTab::Terminal, g, p);
            self.groups[g].panes[p].focus();
        }
    }

    pub fn busy_terminals(&self) -> Vec<String> {
        self.groups.iter().flat_map(|g| &g.panes).filter(|p| p.task.is_none() && p.running() != Some(false)).map(Terminal::title).collect()
    }

    pub fn leave_folder(&mut self) {
        self.keep(|p| if p.task.is_some() { !p.settled } else { p.running() != Some(false) });
        self.prune();
        self.lost.clear();
        self.started = false;
    }

    pub fn terminals_of_folder(&self) -> impl Iterator<Item = u64> + '_ {
        self.groups.iter().flat_map(|g| &g.panes).filter(|p| self.owns(p)).map(|p| p.id)
    }

    pub fn terminal_list(&self) -> Vec<(u64, String)> {
        self.groups.iter().flat_map(|g| &g.panes).map(|p| (p.id, p.title())).collect()
    }

    pub fn task_pane(&self, id: u64) -> Option<&Terminal> {
        self.groups.iter().flat_map(|g| &g.panes).find(|p| p.id == id)
    }

    pub fn finish_task(&mut self, id: u64, label: &str, code: Option<i32>) {
        let Some((g, p)) = self.task_position(|t| t.id == id) else { return };
        let pane = &mut self.groups[g].panes[p];
        let status = code.map_or("terminated".to_owned(), |c| format!("exit {c}"));
        (pane.name, pane.settled) = (format!("{label} ({status})"), true);
        pane.note(&format!("\r\n\x1b[2m[Task {label} finished: {status}]\x1b[0m\r\n"));
    }

    pub fn kill_task(&mut self, id: u64) {
        if let Some(at) = self.task_position(|t| t.id == id) {
            self.remove(at);
        }
    }

    fn debug_ui(&mut self, ui: &mut Ui, body: Rect, theme: &Theme, font_size: f32) {
        if self.console.shown {
            return self.console.ui(ui, body, theme, font_size);
        }
        if let Some(pane) = self.groups.iter().flat_map(|g| &g.panes).find(|p| Some(p.id) == self.mirrored) {
            self.debug = pane.text();
        }
        if self.run_line.is_empty() {
            return empty(ui, theme, "Output of Run File and tasks is mirrored here.");
        }
        ui.scope_builder(UiBuilder::new().max_rect(body.shrink2(vec2(14.0, 4.0))), |ui| {
            ui.label(RichText::new(format!("{}  {}", icons::PLAY, self.run_line)).color(theme.accent));
            ui.add_space(4.0);
            ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
                ui.label(RichText::new(&self.debug).font(FontId::monospace(font_size)).color(theme.text));
            });
        });
    }

    fn kill_active(&mut self) {
        if let Some(group) = self.groups.get(self.active)
            && group.active < group.panes.len()
        {
            let others = group.panes.len() > 1;
            self.remove((self.active, group.active)).kill();
            if others {
                self.focus();
            }
        }
        self.prune();
    }

    fn remove(&mut self, (g, p): (usize, usize)) -> Terminal {
        let group = &mut self.groups[g];
        let pane = group.panes.remove(p);
        if p <= group.active {
            group.active = group.active.saturating_sub(1);
        }
        self.prune();
        pane
    }

    fn prune(&mut self) {
        self.keep(Terminal::settle);
    }

    fn keep(&mut self, mut stays: impl FnMut(&mut Terminal) -> bool) {
        for group in &mut self.groups {
            let (mut at, mut gone) = (0, 0);
            group.panes.retain_mut(|pane| {
                let stay = stays(pane);
                gone += usize::from(!stay && at < group.active);
                at += 1;
                stay
            });
            group.active = (group.active - gone).min(group.panes.len().saturating_sub(1));
        }
        let gone = self.groups.iter().take(self.active).filter(|g| g.panes.is_empty()).count();
        self.groups.retain(|g| !g.panes.is_empty());
        self.active = (self.active - gone).min(self.groups.len().saturating_sub(1));
    }

    pub(super) fn active_pane(&mut self) -> Option<&mut Terminal> {
        let group = self.groups.get_mut(self.active)?;
        group.panes.get_mut(group.active)
    }

    pub fn recent(&mut self) -> Vec<String> {
        self.active_pane().map(|p| p.recent()).unwrap_or_default()
    }

    pub fn owns(&self, terminal: &Terminal) -> bool {
        terminal.home == self.hosts
    }

    pub fn persisted(&self, limit: usize) -> Vec<Saved> {
        let panes = self.groups.iter().enumerate().flat_map(|(g, group)| group.panes.iter().enumerate().map(move |(p, pane)| (g, p, group.active == p, pane)));
        let lost = self.lost.iter().map(|saved| {
            let place = if let Place::Panel(g, p) = saved.place { Place::Panel(self.groups.len() + g, p) } else { saved.place };
            Saved { place, active: false, ..saved.clone() }
        });
        panes.filter(|pane| self.owns(pane.3)).filter_map(|(g, p, active, pane)| Some(Saved { place: Place::Panel(g, p), active: active && g == self.active, ..pane.persist(limit)? })).chain(lost).collect()
    }

    pub fn create(&mut self, settings: &Settings, cwd: Option<&Path>, ctx: &egui::Context) -> Result<Terminal, String> {
        self.configure(settings);
        let profile = self.profile(settings, cwd).ok_or("No terminal profile is configured in settings.json.")?;
        self.spawn(&profile, cwd, ctx).ok_or_else(|| self.error.take().unwrap_or_default())
    }

    pub fn take_active(&mut self) -> Option<Terminal> {
        let group = self.groups.get(self.active).filter(|g| g.panes.get(g.active).is_some_and(|p| p.task.is_none()))?;
        Some(self.remove((self.active, group.active)))
    }

    pub fn adopt(&mut self, mut terminal: Terminal) {
        terminal.focus();
        (self.active, self.started, self.tab) = (self.place(terminal, None), true, PanelTab::Terminal);
    }

    fn lose(&mut self, saved: &Saved, why: &str) {
        ui::notify_error(format!("{why} Its history is kept and is tried again the next time this folder opens."));
        self.lost.push(Saved { id: 0, ..saved.clone() });
    }

    fn revive_one(&mut self, saved: &Saved, settings: &Settings, root: Option<&Path>, ctx: &egui::Context) -> Option<Terminal> {
        let cwd = saved.cwd.clone().filter(|dir| crate::wsl::reachable(dir, root)).or_else(|| root.map(Path::to_path_buf));
        let wanted = saved.profile.as_ref().map(|p| p.name.as_str());
        let Some(profile) = wanted.and_then(|name| settings.terminal(name)).cloned().or_else(|| self.profile(settings, cwd.as_deref())) else {
            self.lose(saved, "A terminal could not be restored because no terminal profile is configured in settings.json.");
            return None;
        };
        let note = match (wanted.filter(|name| *name != profile.name), &saved.launched) {
            (Some(name), _) => format!("{} (the profile {name} no longer exists, {} is used)", crate::terminal_restore::MARKER, profile.name),
            (None, Some(name)) => format!("{} ({name} ended, this is a new {} on this computer)", crate::terminal_restore::MARKER, profile.name),
            (None, None) => crate::terminal_restore::MARKER.to_owned(),
        };
        let id = self.next_id;
        self.next_id += 1;
        let hosted = saved.host.as_deref().zip(self.hosts.as_deref()).filter(|_| self.keep_alive.is_some());
        let attached = hosted.map(|(host, dir)| crate::termhost::attach(dir, host, START).map_err(|e| (e, dir.join(format!("{host}.json")))));
        if let Some(Err((error, file))) = &attached
            && !matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput)
            && file.exists()
        {
            let name = saved.label.as_deref().unwrap_or(&profile.name);
            self.lose(saved, &format!("Could not reconnect to the terminal {name}, which was left running: {error}."));
            return None;
        }
        let (prelude, link) = match attached.and_then(Result::ok) {
            Some((remote, hosted)) => (format!("\x1b[0;2m{} (the shell kept running)\x1b[0m\r\n", crate::terminal_restore::MARKER), Backend::Attach(remote, hosted)),
            None => (format!("{}\x1b[0;2m{note}\x1b[0m\r\n", saved.text), self.link()),
        };
        let mut terminal = match Terminal::spawn_shell(id, &profile, cwd.as_deref(), self.integrate, &prelude, &self.env, link, ctx.clone()) {
            Ok(terminal) => terminal,
            Err(error) => {
                self.lose(saved, &format!("Could not restore {} ({}): {error}.", profile.name, profile.program));
                return None;
            }
        };
        (terminal.label, terminal.color, terminal.want_focus) = (saved.label.clone().filter(|_| saved.launched.is_none()), saved.color, false);
        terminal.home.clone_from(&self.hosts);
        if terminal.host.as_ref().is_some_and(|h| Some(&h.id) == saved.host.as_ref()) {
            *terminal.shared.title.lock().unwrap() = Some(saved.title.clone()).filter(|t| !t.is_empty());
        }
        terminal.integration.lock().unwrap().restored = saved.recent.clone();
        Some(terminal)
    }

    pub fn revive(&mut self, all: &[Saved], settings: &Settings, root: Option<&Path>, ctx: &egui::Context) -> Vec<(Place, bool, Terminal)> {
        self.configure(settings);
        let (mut elsewhere, mut last) = (vec![], None);
        for saved in all {
            let Some(terminal) = self.revive_one(saved, settings, root, ctx) else { continue };
            let Place::Panel(group, _) = saved.place else {
                elsewhere.push((saved.place, saved.active, terminal));
                continue;
            };
            match self.groups.last_mut().filter(|_| last == Some(group)) {
                Some(open) => open.panes.push(terminal),
                None => _ = self.place(terminal, None),
            }
            (last, self.started) = (Some(group), true);
            let (g, p) = (self.groups.len() - 1, self.groups.last().map_or(0, |g| g.panes.len() - 1));
            if saved.active {
                (self.active, self.groups[g].active) = (g, p);
            }
        }
        elsewhere
    }

    pub fn exec(&mut self, cmd: &Command, settings: &Settings, cwd: Option<&Path>, ctx: &egui::Context) -> bool {
        self.configure(settings);
        match cmd {
            Command::ScrollToPrevMark | Command::ScrollToNextMark | Command::CopyLastCommandOutput | Command::RunCommandLine(_) | Command::SetTerminalColor(_) | Command::ClearRestoredHistory => {
                let Some(pane) = self.active_pane() else { return false };
                pane.exec(cmd, ctx);
                self.tab = PanelTab::Terminal;
            }
            Command::RenameTerminal => {
                let Some(pane) = self.active_pane() else { return false };
                (self.renaming, self.tab) = (Some(pane.rename(pane.id)), PanelTab::Terminal);
            }
            Command::NewTerminal => self.new_group(self.profile(settings, cwd).as_ref(), cwd, ctx),
            Command::NewTerminalWith(name) => self.new_group(settings.terminal(name), cwd, ctx),
            Command::SplitTerminal => {
                self.tab = PanelTab::Terminal;
                self.split(settings, cwd, ctx);
            }
            Command::KillTerminal => self.kill_active(),
            Command::Copy | Command::Paste if self.focused => {
                let paste = *cmd == Command::Paste;
                let Some(pane) = self.active_pane() else { return false };
                if paste {
                    pane.focus();
                    ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
                } else if let Some(text) = pane.selection() {
                    ctx.copy_text(text);
                }
            }
            _ => return false,
        }
        ctx.request_repaint();
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn header(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        settings: &Settings,
        cwd: Option<&Path>,
        labels: &[&str],
        index: &mut usize,
        tab: Option<PanelTab>,
        cmds: &mut Vec<Command>,
    ) -> (Rect, Option<usize>) {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let ctx = ui.ctx().clone();
        let header = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), 32.0));
        let body = Rect::from_min_max(pos2(header.left(), header.bottom()), ui.max_rect().max);
        ui.allocate_rect(ui.max_rect(), Sense::hover());
        let mut dragged = None;

        ui.scope_builder(UiBuilder::new().max_rect(header.shrink2(vec2(10.0, 0.0))), |ui| {
            ui.horizontal_centered(|ui| {
                let buttons = match tab {
                    Some(PanelTab::Terminal) => 130.0,
                    Some(PanelTab::Ports) => 60.0,
                    _ => 36.0,
                };
                dragged = ui::tabs_within(ui, theme, Id::new("panel_tab"), labels, index, header.width() - 20.0 - buttons);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let behind = ui.painter().add(egui::Shape::Noop);
                    if ui::icon_button(ui, theme, icons::X, 24.0, false, "Close Panel (Ctrl+J)").clicked() {
                        cmds.push(Command::TogglePanel);
                    }
                    if tab == Some(PanelTab::Terminal) {
                        if ui::icon_button(ui, theme, icons::TRASH, 24.0, false, "Kill Terminal").clicked() {
                            self.kill_active();
                        }
                        if ui::icon_button(ui, theme, icons::SQUARE_SPLIT_HORIZONTAL, 24.0, false, "Split Terminal").clicked() {
                            self.split(settings, cwd, &ctx);
                        }
                        ui.spacing_mut().button_padding = vec2(5.0, 5.0);
                        ui.menu_button(RichText::new(icons::CARET_DOWN).size(ui::NOTE).color(theme.text_dim), |ui| {
                            ui.set_min_width(200.0);
                            ui::menu_pad(ui);
                            for profile in &settings.terminals {
                                if ui.button(&profile.name).on_hover_text(format!("{} {}", profile.program, profile.args.join(" "))).clicked() {
                                    cmds.push(Command::NewTerminalWith(profile.name.clone()));
                                    ui.close();
                                }
                            }
                        })
                        .response
                        .on_hover_text("Launch Profile...");
                        if ui::icon_button(ui, theme, icons::PLUS, 24.0, false, "New Terminal (Ctrl+Shift+`)").clicked() {
                            self.new_group(self.profile(settings, cwd).as_ref(), cwd, &ctx);
                        }
                    } else if tab == Some(PanelTab::Ports)
                        && ui::icon_button(ui, theme, icons::ARROWS_CLOCKWISE, 24.0, false, "Refresh Ports").clicked()
                    {
                        self.ports_loaded = false;
                    }
                    let used = ui.min_rect().expand2(vec2(8.0, 0.0));
                    ui.painter().set(behind, egui::Shape::rect_filled(used, CornerRadius::ZERO, theme.panel));
                });
            });
        });
        (body, dragged)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn body(
        &mut self,
        ui: &mut Ui,
        body: Rect,
        tab: PanelTab,
        theme: &Theme,
        settings: &Settings,
        cwd: Option<&Path>,
        lsp: &Lsp,
        task_files: &[(PathBuf, Vec<Diagnostic>)],
        active: Option<&Path>,
        cmds: &mut Vec<Command>,
    ) {
        self.configure(settings);
        self.prune();
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            ui.set_clip_rect(body.intersect(ui.clip_rect()));
            match tab {
                PanelTab::Terminal => self.terminals(ui, body, theme, settings, cwd, cmds),
                PanelTab::Ports => self.ports_ui(ui, body, theme, cmds),
                PanelTab::Problems => problems_ui(ui, theme, lsp, task_files, cwd, active, &mut self.problems, cmds),
                PanelTab::Output => crate::output::ui(ui, theme, settings.font_size, cmds),
                PanelTab::Debug => self.debug_ui(ui, body, theme, settings.font_size),
                PanelTab::Tests => test_output_ui(ui, theme, &self.test_output, settings.font_size),
            }
        });
    }

    fn terminals(&mut self, ui: &mut Ui, body: Rect, theme: &Theme, settings: &Settings, cwd: Option<&Path>, cmds: &mut Vec<Command>) {
        let ctx = ui.ctx().clone();
        if !self.started {
            self.new_group(self.profile(settings, cwd).as_ref(), cwd, &ctx);
        }
        let mut area = body;
        if let Some(error) = self.error.clone() {
            let bar = Rect::from_min_max(pos2(body.left(), body.bottom() - 28.0), body.max);
            area.max.y = bar.top();
            ui.painter().rect_filled(bar, CornerRadius::ZERO, ui::mix(theme.panel, theme.error, 0.18));
            ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(vec2(10.0, 2.0))).layout(Layout::right_to_left(Align::Center)), |ui| {
                if ui::icon_button(ui, theme, icons::X, 22.0, false, "Dismiss").clicked() {
                    self.error = None;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&error).color(theme.error)).truncate());
                });
            });
        }
        if self.groups.is_empty() {
            ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(18.0);
                    ui.label(RichText::new("No terminal is open.").color(theme.text_dim));
                    ui.add_space(6.0);
                    if ui.button(RichText::new("New Terminal").color(theme.accent)).clicked() {
                        self.new_group(self.profile(settings, cwd).as_ref(), cwd, &ctx);
                    }
                });
            });
            return;
        }

        let tasks = self.groups.iter().flat_map(|g| &g.panes).any(|p| p.task.is_some());
        if tasks || self.renaming.is_some() || self.groups.iter().map(|g| g.panes.len()).sum::<usize>() > 1 {
            let list = Rect::from_min_max(pos2(area.right() - 190.0, area.top()), area.max);
            area.max.x = list.left();
            ui.painter().vline(list.left(), list.y_range(), Stroke::new(1.0, theme.border));
            let mut kill = None;
            ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    for (index, group) in self.groups.iter_mut().enumerate() {
                        let count = group.panes.len();
                        for at in 0..count {
                            let (r, resp) = ui::row(ui, theme, 24.0, Sense::click(), index == self.active && at == group.active);
                            ui::item(ui, &resp, ui::Role::ListItem, &group.panes[at].title(), index == self.active && at == group.active);
                            let (icon, font) = match at {
                                _ if count == 1 => (icons::TERMINAL_WINDOW, FontId::proportional(ui::LARGE)),
                                0 => ("┌", FontId::monospace(13.0)),
                                _ if at + 1 == count => ("└", FontId::monospace(13.0)),
                                _ => ("├", FontId::monospace(13.0)),
                            };
                            let pane = &mut group.panes[at];
                            let failed = pane.failed();
                            ui.painter().text(pos2(r.left() + 12.0, r.center().y), Align2::LEFT_CENTER, icon, font, pane.tint(theme));
                            match self.renaming.as_mut().filter(|rename| rename.0 == pane.id) {
                                Some((_, text, focus, before)) => {
                                    let field = ui.put(r.shrink2(vec2(28.0, 2.0)).translate(vec2(2.0, 0.0)), TextEdit::singleline(text).margin(ui::FIELD));
                                    if std::mem::take(focus) {
                                        field.request_focus();
                                    }
                                    if field.lost_focus() {
                                        let back = pane.renamed(ui, text, before);
                                        self.renaming = None;
                                        if back {
                                            pane.focus();
                                        }
                                    }
                                }
                                None => {
                                    ui::fit(ui, pos2(r.left() + 32.0, r.center().y), Align2::LEFT_CENTER, &pane.title(), FontId::proportional(ui::BODY), theme.text, r.width() - 74.0);
                                }
                            }
                            let mut to_editor = false;
                            resp.context_menu(|ui| {
                                ui::menu_pad(ui);
                                if ui::menu_item(ui, "Rename...").clicked() {
                                    self.renaming = Some(pane.rename(pane.id));
                                }
                                ui.menu_button("Change Color", |ui| {
                                    for (color, name) in color_names() {
                                        if ui::menu_item(ui, name).clicked() {
                                            pane.color = color;
                                        }
                                    }
                                });
                                if pane.task.is_none() && ui::menu_item(ui, "Move Terminal into Editor Area").clicked() {
                                    to_editor = true;
                                }
                                if ui::menu_item(ui, "Kill Terminal").clicked() {
                                    kill = Some((index, at));
                                }
                            });
                            if to_editor {
                                (self.active, group.active) = (index, at);
                                cmds.push(Command::MoveTerminalToEditor);
                            }
                            let trash = Rect::from_center_size(pos2(r.right() - 16.0, r.center().y), vec2(20.0, 20.0));
                            if resp.hovered() {
                                let over = ui.rect_contains_pointer(trash);
                                ui.painter().text(trash.center(), Align2::CENTER_CENTER, icons::TRASH, FontId::proportional(ui::BODY), if over { theme.text } else { theme.text_dim });
                                if resp.clicked() && over {
                                    kill = Some((index, at));
                                }
                            }
                            if resp.clicked() && kill.is_none() {
                                self.active = index;
                                group.active = at;
                                group.panes[at].focus();
                            }
                            let mut tip = group.panes[at].cwd().map(|dir| dir.display().to_string()).unwrap_or_default();
                            if failed {
                                tip += "\nThe last command failed";
                            }
                            resp.on_hover_text(tip.trim());
                        }
                    }
                });
            });
            if let Some(at) = kill {
                self.remove(at).kill();
            }
        }

        let Some(group) = self.groups.get_mut(self.active) else { return };
        let count = group.panes.len();
        let width = area.width() / count as f32;
        for (index, pane) in group.panes.iter_mut().enumerate() {
            let rect = Rect::from_min_size(pos2(area.left() + index as f32 * width, area.top()), vec2(width, area.height()));
            ui.scope_builder(UiBuilder::new().max_rect(rect).id_salt(("terminal_pane", pane.id)), |ui| {
                pane.ui(ui, theme, settings.font_size, cmds);
            });
            if index > 0 {
                ui.painter().vline(rect.left(), rect.y_range(), Stroke::new(1.0, theme.border));
            }
            if pane.has_focus() {
                group.active = index;
                self.focused = true;
            }
        }
        if count > 1 {
            let left = area.left() + group.active as f32 * width;
            let color = if self.focused { theme.accent } else { theme.text_dim };
            ui.painter().hline(left..=left + width, area.top() + 1.0, Stroke::new(2.0, color));
        }
    }

    pub(super) fn ports_ui(&mut self, ui: &mut Ui, body: Rect, theme: &Theme, cmds: &mut Vec<Command>) {
        let old = self.ports_at.is_none_or(|at| at.elapsed() >= PORTS_EVERY) && ui.input(|i| i.focused);
        if (!self.ports_loaded || old) && self.ports_rx.is_none() {
            self.ports_rx = Some(background(ui.ctx(), list_ports));
        }
        if let Some(rows) = self.ports_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.ports = rows;
            self.ports_rx = None;
            self.ports_loaded = true;
            self.ports_at = Some(Instant::now());
        }
        ui.ctx().request_repaint_after(PORTS_EVERY);
        if !self.ports_loaded {
            empty(ui, theme, "Looking for listening ports...");
            return;
        }
        if self.ports.is_empty() {
            empty(ui, theme, "No listening TCP ports were found.");
            return;
        }
        let columns = [(0.0, "PORT"), (90.0, "ADDRESS"), (290.0, "PID"), (380.0, "PROCESS")];
        ui.scope_builder(UiBuilder::new().max_rect(body.shrink2(vec2(14.0, 2.0))), |ui| {
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
            for (x, title) in columns {
                ui.painter().text(pos2(head.left() + x, head.center().y), Align2::LEFT_CENTER, title, FontId::proportional(ui::SMALL), theme.text_dim);
            }
            ScrollArea::vertical().auto_shrink(false).show_rows(ui, 22.0, self.ports.len(), |ui, range| {
                for row in &self.ports[range] {
                    let (r, resp) = ui::row(ui, theme, 22.0, Sense::hover(), false);
                    let values = [row.port.to_string(), row.address.clone(), row.pid.clone(), row.process.clone()];
                    ui::item(ui, &resp, ui::Role::ListItem, &format!("Port {} {}", row.port, row.process), false);
                    for ((x, _), value) in columns.iter().zip(values) {
                        let color = if *x == 0.0 { theme.accent } else { theme.text };
                        ui.painter().text(pos2(r.left() + x, r.center().y), Align2::LEFT_CENTER, value, FontId::proportional(ui::BODY), color);
                    }
                    if ui::hover_button(ui, theme, r, 0, icons::SHARE_NETWORK, "Share Publicly...") {
                        cmds.push(Command::RemoteAt(crate::remote::Op::Share, crate::remote::Node { host: row.process.clone(), path: row.pid.clone(), dir: false, line: row.port as usize }));
                    }
                }
            });
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn problems_ui(
    ui: &mut Ui,
    theme: &Theme,
    lsp: &Lsp,
    task_files: &[(PathBuf, Vec<Diagnostic>)],
    cwd: Option<&Path>,
    active: Option<&Path>,
    filter: &mut ProblemFilter,
    cmds: &mut Vec<Command>,
) {
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.add(TextEdit::singleline(&mut filter.text).margin(crate::ui::FIELD).hint_text("Filter (e.g. text, path, source)").desired_width(220.0));
        ui.add_space(4.0);
        for (index, (icon, tip)) in [(icons::X_CIRCLE, "Show Errors"), (icons::WARNING, "Show Warnings"), (icons::INFO, "Show Infos")].into_iter().enumerate() {
            if ui::icon_button(ui, theme, icon, 22.0, !filter.hide[index], tip).clicked() {
                filter.hide[index] ^= true;
            }
        }
        if ui::icon_button(ui, theme, icons::FILE, 22.0, filter.active_only, "Show Active File Only").clicked() {
            filter.active_only ^= true;
        }
    });
    let from_tasks = task_files.iter().map(|(path, items)| (path, items, false));
    let all: Vec<_> = lsp.problems().map(|file| (&file.path, &file.items, true)).chain(from_tasks).filter(|(_, items, _)| items.iter().any(|d| d.severity <= 3)).collect();
    let within = |path: &Path| cwd.and_then(|root| path.strip_prefix(root).ok()).unwrap_or(path).to_path_buf();
    if all.is_empty() {
        return empty(ui, theme, "No problems have been detected in the workspace.");
    }
    let active = active.map(crate::lsp::key);
    let files: Vec<_> = all
        .into_iter()
        .filter(|(path, ..)| !filter.active_only || active.as_ref().is_some_and(|a| *a == crate::lsp::key(crate::lsp::notebook_of(path).as_ref().unwrap_or(path))))
        .map(|(path, items, utf16)| (path, items.iter().filter(|d| filter.shows(&within(path), d)).collect::<Vec<_>>(), utf16))
        .filter(|(_, items, _)| !items.is_empty())
        .collect();
    if files.is_empty() {
        return empty(ui, theme, "No results found with provided filter criteria.");
    }
    ScrollArea::vertical().id_salt("problems").auto_shrink(false).show(ui, |ui| {
        ui.add_space(4.0);
        for (path, items, utf16) in files {
            let notebook = crate::lsp::notebook_of(path);
            let shown = within(notebook.as_ref().unwrap_or(path));
            let name = shown.file_name().unwrap_or(shown.as_os_str()).to_string_lossy();
            let folder = shown.parent().map(|dir| dir.to_string_lossy()).unwrap_or_default();
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            let max = r.right() - 12.0;
            let title = format!("{}  {name}", icons::FILE_CODE);
            let end = ui::fit(ui, r.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, &title, FontId::proportional(ui::BODY), theme.text, max - r.left() - 12.0);
            ui::fit(ui, pos2(end.right() + 10.0, r.center().y), Align2::LEFT_CENTER, &folder, FontId::proportional(ui::NOTE), theme.text_dim, max - end.right() - 10.0);
            for problem in items {
                let (r, row) = ui::row(ui, theme, 22.0, Sense::click(), false);
                ui::tree_item(ui, &row, &format!("{}: {}, line {}", ["Error", "Warning", "Info"][(problem.severity as usize).clamp(1, 3) - 1], problem.message.lines().next().unwrap_or_default(), problem.start.0 + 1), false, 1, None);
                let (icon, color) = match problem.severity {
                    1 => (icons::X_CIRCLE, theme.error),
                    2 => (icons::WARNING, theme.warning),
                    _ => (icons::INFO, theme.accent),
                };
                let painter = ui.painter().with_clip_rect(r);
                painter.text(r.left_center() + vec2(30.0, 0.0), Align2::LEFT_CENTER, icon, FontId::proportional(ui::BODY), color);
                let message = problem.message.lines().next().unwrap_or_default();
                // the row's own tooltip already shows the whole message
                let max = r.right() - 12.0;
                let galley = ui::elide(ui, message, FontId::proportional(ui::BODY), theme.text, max - r.left() - 50.0);
                let end = r.left() + 50.0 + galley.size().x;
                painter.galley(pos2(r.left() + 50.0, r.center().y - galley.size().y / 2.0), galley, theme.text);
                let place = match &notebook {
                    Some(_) => problem.source.clone(),
                    None => format!("{}  [Ln {}, Col {}]", problem.source, problem.start.0 + 1, problem.start.1 + 1),
                };
                ui::fit(ui, pos2(end + 10.0, r.center().y), Align2::LEFT_CENTER, &place, FontId::proportional(ui::NOTE), theme.text_dim, max - end - 10.0);
                if row.clicked() {
                    cmds.push(Command::OpenPath(path.clone()));
                    let go = if utf16 { Command::GoToUtf16 } else { Command::GoTo };
                    cmds.push(go(problem.start.0 + 1, problem.start.1 + 1));
                }
                row.on_hover_text(&problem.message);
            }
        }
    });
}

fn test_output_ui(ui: &mut Ui, theme: &Theme, text: &str, font_size: f32) {
    if text.is_empty() {
        return empty(ui, theme, "The output of the last test run appears here.");
    }
    ScrollArea::both().id_salt("test_output").auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(RichText::new(text).font(FontId::monospace(font_size - 1.0)).color(theme.text));
        });
    });
}

fn empty(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(18.0);
        ui.label(RichText::new(text).color(theme.text_dim));
    });
}
