use crate::ai_watch::{Badge, Watch};
use crate::command::Command;
use crate::settings::Settings;
use crate::terminal::Terminal;
use crate::theme::Theme;
use crate::ui::{self, icons};
use crate::worktrees::{self, Held, Tree};
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Rect, RichText, Sense, Ui, UiBuilder, ViewportCommand, pos2, vec2};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

const BLOCK_ACTIONS: [(&str, &str); 4] = [(icons::CHECK, "Apply in Editor"), (icons::TEXT_INDENT, "Insert at Cursor"), (icons::COPY, "Copy"), (icons::FILE_PLUS, "New File")];

const CLIS: [(&str, &str, &str); 4] =
    [("Claude", "claude", ""), ("Codex", "codex", "@openai/codex"), ("Gemini", "gemini", "@google/gemini-cli"), ("OpenCode", "opencode", "opencode-ai")];
const TERMINAL_ID: u64 = 1 << 40;

pub(crate) fn locate(cli: &str) -> Option<PathBuf> {
    let exe = if cfg!(windows) { format!("{cli}.exe") } else { cli.to_owned() };
    // Claude's native installer puts it in ~/.local/bin, which this process's PATH may not have yet
    crate::lsp::find_program(cli).or_else(|| Some(dirs::home_dir()?.join(".local").join("bin").join(exe)).filter(|p| p.is_file()))
}

fn install(tab: usize) -> (String, Vec<String>) {
    let npm = format!("npm install -g {}", CLIS[tab].2);
    let (program, args): (&str, [&str; 3]) = match (tab, cfg!(windows)) {
        (0, true) => ("powershell.exe", ["-NoProfile", "-Command", "irm https://claude.ai/install.ps1 | iex"]),
        (0, false) => ("bash", ["-c", "curl -fsSL https://claude.ai/install.sh | bash", ""]),
        (_, true) => ("cmd.exe", ["/c", &npm, ""]),
        (_, false) => ("bash", ["-lc", &npm, ""]),
    };
    (program.into(), args.iter().filter(|a| !a.is_empty()).map(|a| a.to_string()).collect())
}

fn escape_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        out.extend(std::iter::repeat_n('\\', if c == '"' { slashes * 2 + 1 } else { slashes }));
        out.push(c);
        slashes = 0;
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

fn native(args: &[String]) -> Vec<String> {
    args.iter().map(|a| if cfg!(windows) { escape_arg(a) } else { a.clone() }).collect()
}

fn batch(script: &str, args: &[String]) -> Vec<String> {
    let line: Vec<String> = [format!("\"{script}\"")].into_iter().chain(args.iter().map(|a| escape_arg(a))).collect();
    vec!["/s".into(), "/c".into(), format!("\"{}\"", line.join(" "))]
}

type Launch = (String, Vec<String>, Vec<(String, String)>);

fn launch(cli: &str, folder: Option<&Path>, cwd: Option<&Path>, user: &Map<String, Value>) -> Launch {
    let (args, env) = crate::mcp::for_cli(cli, user, folder);
    if cwd.and_then(crate::wsl::parse).is_some() {
        let sh = |a: &str| format!("'{}'", a.replace('\'', r"'\''"));
        let line: String = env.iter().map(|(k, v)| format!("{k}={} ", sh(v))).chain([cli.to_owned()]).chain(args.iter().map(|a| format!(" {}", sh(a)))).collect();
        let (program, args) = crate::wsl::wrap(cwd, "bash", &["-lic".into(), line]);
        (program, native(&args), vec![])
    } else if let Some(exe) = locate(cli) {
        let program = exe.to_string_lossy().into_owned();
        match cfg!(windows) && exe.extension().is_none_or(|e| e != "exe") {
            true => ("cmd.exe".into(), batch(&program, &args), env),
            false => (program, native(&args), env),
        }
    } else if cfg!(windows) {
        ("cmd.exe".into(), ["/c".to_owned(), cli.to_owned()].into_iter().chain(native(&args)).collect(), env)
    } else {
        (cli.into(), args, env)
    }
}

pub enum Ref {
    Path(PathBuf),
    Lines(PathBuf, usize, usize),
    Snippet(String, String, String),
}

pub fn shown_path(path: &Path, root: Option<&Path>) -> String {
    if let Some(rel) = root.and_then(|r| path.strip_prefix(r).ok()) {
        return rel.to_string_lossy().replace('\\', "/");
    }
    if root.and_then(crate::wsl::parse).is_some() {
        if crate::wsl::parse(path).is_some() {
            return crate::wsl::shell_path(path);
        }
        if let Some((drive, rest)) = path.to_str().and_then(|p| p.split_once(":\\")).filter(|(d, _)| d.len() == 1) {
            return format!("/mnt/{}/{}", drive.to_lowercase(), rest.replace('\\', "/"));
        }
    }
    path.to_string_lossy().into_owned()
}

fn mention(cli: &str, item: &Ref, root: Option<&Path>) -> String {
    let at = |path: &Path| {
        let text = shown_path(path, root);
        match (text.contains(char::is_whitespace), cli) {
            (false, _) => format!("@{text}"),
            (true, "gemini") => format!("@{}", text.replace(' ', "\\ ")),
            (true, _) => format!("@\"{text}\""),
        }
    };
    match item {
        Ref::Path(path) => format!("{} ", at(path)),
        Ref::Lines(path, a, b) => {
            let range = if a == b { a.to_string() } else { format!("{a}-{b}") };
            match cli {
                "claude" => format!("{}#L{range} ", at(path)),
                _ => format!("{} lines {range} ", at(path)),
            }
        }
        Ref::Snippet(label, lang, text) => format!("{label}\n```{lang}\n{text}\n```\n"),
    }
}

struct Tab {
    cli: usize,
    n: usize,
    id: u64,
    session: Option<Terminal>,
    error: Option<String>,
    booting: bool,
    watch: Watch,
    badge: Option<Badge>,
    held: Option<Box<Held>>,
}

impl Tab {
    fn label(&self) -> String {
        match self.n {
            1 => CLIS[self.cli].0.to_owned(),
            n => format!("{} {n}", CLIS[self.cli].0),
        }
    }

    fn stop(&mut self) {
        self.session = None;
        self.watch = Watch::default();
    }
}

fn badge_color(theme: &Theme, badge: Badge) -> Color32 {
    match badge {
        Badge::Done => theme.added,
        Badge::Answer => theme.warning,
        Badge::Ended => theme.text_dim,
    }
}

type Job<T> = Receiver<Result<T, String>>;

#[derive(Default)]
pub struct AiPanel {
    tab: usize,
    tabs: Vec<Tab>,
    next: u64,
    found: [Option<bool>; 4],
    login_path: bool,
    focused: bool,
    review: crate::agent_changes::Review,
    looking: bool,
    making: Option<(usize, Job<Tree>)>,
    listing: Option<Job<Vec<Tree>>>,
    kept: Vec<Tree>,
    pub mcp: crate::mcp::Manager,
    pending: Option<(String, f64)>,
    menu: Option<String>,
    gemini: Option<(PathBuf, String, usize)>,
}

impl AiPanel {
    pub fn has_focus(&self) -> bool {
        self.focused
    }

    pub fn blur(&mut self) {
        self.focused = false;
    }

    pub fn running(&self) -> Vec<String> {
        self.tabs.iter().filter(|t| t.session.as_ref().is_some_and(Terminal::is_alive)).map(Tab::label).collect()
    }

    fn open(&mut self, cli: usize) {
        let n = (1..).find(|n| !self.tabs.iter().any(|t| t.cli == cli && t.n == *n)).unwrap_or(1);
        self.tabs.push(Tab { cli, n, id: self.next, session: None, error: None, booting: false, watch: Watch::default(), badge: None, held: None });
        self.next += 1;
        self.tab = self.tabs.len() - 1;
    }

    fn close(&mut self, index: usize) {
        if self.tabs[index].held.as_ref().is_some_and(|h| h.busy()) {
            return ui::notify_info("The worktree is still being merged or removed. Close the tab when that is done.");
        }
        let tab = self.tabs.remove(index);
        if let Some(held) = &tab.held {
            ui::notify_info(format!("The worktree {} is kept. Open it again from the + menu of the AI panel.", held.tree.branch));
        }
        if self.tab > index || self.tab >= self.tabs.len() {
            self.tab = self.tab.saturating_sub(1);
        }
        self.ensure();
    }

    fn ensure(&mut self) {
        if self.tabs.is_empty() {
            self.open(0);
        }
    }

    fn session(&self) -> Option<&Terminal> {
        self.tabs.get(self.tab)?.session.as_ref()
    }

    fn start(&mut self, settings: &Settings, cwd: Option<&Path>, ctx: &egui::Context) {
        self.review().started(cwd, ctx);
        let tab = &self.tabs[self.tab];
        let place = tab.held.as_ref().map(|h| h.tree.cwd.clone());
        let place = place.as_deref().or(cwd);
        self.spawn(launch(CLIS[tab.cli].1, cwd, place, &settings.ai_mcp_servers), place, ctx);
    }

    pub fn review(&mut self) -> &mut crate::agent_changes::Review {
        match self.tabs.get_mut(self.tab).and_then(|t| t.held.as_mut()) {
            Some(held) => &mut held.review,
            None => &mut self.review,
        }
    }

    pub fn saved(&mut self, paths: &[PathBuf], ctx: &egui::Context) {
        self.review.saved(paths, ctx);
        for held in self.tabs.iter_mut().filter_map(|t| t.held.as_mut()) {
            held.review.saved(paths, ctx);
        }
    }

    pub fn show(&mut self, id: u64) -> bool {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            ui::notify_info("This AI session is closed.");
            return false;
        };
        self.tab = index;
        if let Some(session) = &mut self.tabs[index].session {
            session.focus();
        }
        true
    }

    pub fn new_worktree(&mut self, cli: Option<usize>, cwd: Option<&Path>, ctx: &egui::Context) {
        self.ensure();
        let cli = cli.unwrap_or(self.tabs[self.tab].cli);
        let Some(dir) = cwd.map(Path::to_path_buf) else { return ui::notify_info("Open a Git folder to run a session in a worktree.") };
        if self.making.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(worktrees::create(&dir, CLIS[cli].1));
            ctx.request_repaint();
        });
        self.making = Some((cli, rx));
    }

    fn find_kept(&mut self, cwd: Option<&Path>, ctx: &egui::Context) {
        let Some(dir) = cwd.map(Path::to_path_buf).filter(|_| self.listing.is_none()) else { return };
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(worktrees::list(&dir));
            ctx.request_repaint();
        });
        self.listing = Some(rx);
    }

    fn open_tree(&mut self, cli: usize, tree: Tree) {
        self.kept.retain(|k| k.root != tree.root);
        self.open(cli);
        self.tabs[self.tab].held = Some(Box::new(Held::new(tree)));
    }

    pub fn worktree_exec(&mut self, cmd: &Command, ctx: &egui::Context) {
        let Some(tab) = self.tabs.get_mut(self.tab) else { return };
        let Some(held) = &mut tab.held else { return ui::notify_info("The current AI session does not run in its own worktree.") };
        match cmd {
            Command::AiMergeWorktree if tab.watch.working() => ui::notify_info("The session is still working. Merge when it is done, or stop it first."),
            Command::AiMergeWorktree => held.merge(ctx),
            _ => held.ask(ctx),
        }
    }

    pub fn watch(&mut self, settings: &Settings, cwd: Option<&Path>, ctx: &egui::Context, cmds: &mut Vec<Command>) {
        let looking = std::mem::take(&mut self.looking).then_some(self.tab);
        let now = Instant::now();
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if looking == Some(i) {
                tab.badge = None;
            }
            let Some(session) = &tab.session else { continue };
            let badge = tab.watch.step(now, session.signs(), || session.text());
            if tab.watch.working() {
                ctx.request_repaint_after(crate::ai_watch::QUIET);
            }
            let Some(badge) = badge.filter(|_| looking != Some(i)) else { continue };
            tab.badge = Some(badge);
            let action = ("Show".to_owned(), Command::AiShowSession(tab.id));
            ui::notify_with(crate::notifications::Severity::Info, format!("{} {}.", tab.label(), badge.text()), vec![action]);
            if !ctx.input(|i| i.viewport().focused.unwrap_or(true)) {
                ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
            }
        }
        self.poll_trees(settings, cwd, ctx, cmds);
    }

    fn poll_trees(&mut self, settings: &Settings, cwd: Option<&Path>, ctx: &egui::Context, cmds: &mut Vec<Command>) {
        let stopped = || Err("Creating the worktree stopped unexpectedly.".to_owned());
        let made = self.making.as_ref().and_then(|(cli, rx)| match rx.try_recv() {
            Ok(made) => Some((*cli, made)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some((*cli, stopped())),
        });
        if let Some((cli, made)) = made {
            self.making = None;
            match made {
                Ok(tree) => {
                    let wsl = crate::wsl::parse(&tree.top).is_some();
                    self.open_tree(cli, tree);
                    if wsl || locate(CLIS[cli].1).is_some() {
                        self.start(settings, cwd, ctx);
                    }
                }
                Err(error) => ui::notify(format!("The worktree session could not start. {error}")),
            }
        }
        match self.listing.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => {}
            Some(found) => {
                self.listing = None;
                self.kept = found.ok().and_then(Result::ok).unwrap_or_default();
                self.kept.retain(|k| !self.tabs.iter().any(|t| t.held.as_ref().is_some_and(|h| h.tree.root == k.root)));
            }
        }
        let mut gone = None;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            let Some(held) = &mut tab.held else { continue };
            match held.poll() {
                None => {}
                Some(Ok(worktrees::Done::Merged(0))) => ui::notify_info("There is nothing to merge: your checkout already has this session's changes."),
                Some(Ok(worktrees::Done::Merged(n))) => {
                    let commits = if n == 1 { "1 commit".to_owned() } else { format!("{n} commits") };
                    ui::notify_info(format!("Merged {commits} from {} into your checkout.", held.tree.branch));
                    held.review.merged(ctx);
                    cmds.push(Command::RefreshExplorer);
                }
                Some(Ok(worktrees::Done::Asked(loss))) => held.confirm = Some(loss),
                Some(Ok(worktrees::Done::Removed)) => gone = Some(i),
                Some(Err(error)) => ui::notify(error),
            }
        }
        if let Some(index) = gone {
            let branch = self.tabs[index].held.take().map(|h| h.tree.branch).unwrap_or_default();
            ui::notify_info(format!("Removed the worktree of {branch}."));
            self.close(index);
        }
    }

    pub fn attach(&mut self, refs: &[Ref], settings: &Settings, cwd: Option<&Path>, ctx: &egui::Context) {
        self.ensure();
        let cli = CLIS[self.tabs[self.tab].cli].1;
        let text: String = refs.iter().map(|r| mention(cli, r, cwd)).collect();
        let now = ctx.input(|i| i.time);
        let mut wait = 0.0;
        if !self.session().is_some_and(Terminal::is_alive) {
            if cwd.and_then(crate::wsl::parse).is_none() && locate(cli).is_none() {
                ui::notify(format!("The {cli} CLI is not installed. Install it from the AI panel first."));
                return;
            }
            self.start(settings, cwd, ctx);
            wait = 1.5;
        }
        self.pending = Some((text, now + wait));
        ctx.request_repaint();
    }

    pub fn last_block(&self, theme: &Theme) -> Option<String> {
        let session = self.session()?;
        session.selection().or_else(|| crate::ai_blocks::detect(&session.rows(theme, None).2).pop().map(|b| b.text))
    }

    pub fn write_gemini(&mut self, settings: &Settings, cwd: Option<&Path>) {
        let Some(root) = cwd else { return ui::notify_info("Open a folder to write its Gemini settings.") };
        let workspace = crate::mcp::read(root).unwrap_or_else(|e| {
            ui::notify(e);
            vec![]
        });
        let list = crate::mcp::merged(&settings.ai_mcp_servers, &workspace, crate::trust::trusted(root));
        if list.is_empty() {
            return ui::notify_info("There are no enabled MCP servers to write.");
        }
        let path = crate::mcp::gemini_file(root);
        match crate::mcp::load(&path).and_then(|text| crate::mcp::gemini_merge(text.as_deref(), &list)) {
            Ok(text) => self.gemini = Some((path, text, list.len())),
            Err(error) => ui::notify(error),
        }
    }

    fn gemini_dialog(&mut self, ctx: &egui::Context) {
        let Some((path, text, count)) = self.gemini.clone() else { return };
        let mut choice = None;
        let modal = ui::modal(ctx, "mcp_gemini", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(420.0);
            ui.heading("Write MCP servers to Gemini");
            ui.label(format!("Add {count} MCP servers to {}? Its other settings are kept, but comments in it are removed.", path.display()));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if keys.primary(ui, "Write", true) {
                    choice = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    choice = Some(false);
                }
            });
        });
        if choice.is_none() && modal.should_close() {
            choice = Some(false);
        }
        if let Some(write) = choice {
            self.gemini = None;
            if write {
                let result = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&path, text));
                match result {
                    Ok(()) => ui::notify_info(format!("Wrote {count} MCP servers to {}. Restart the Gemini session to apply.", path.display())),
                    Err(error) => ui::notify(format!("{} could not be written: {error}", path.display())),
                }
            }
        }
    }

    fn tree_ui(&mut self, ui: &mut Ui, theme: &Theme, body: &mut Rect, cmds: &mut Vec<Command>) {
        let tab = &mut self.tabs[self.tab];
        let Some(held) = &mut tab.held else { return };
        let bar = Rect::from_min_size(body.min, vec2(body.width(), worktrees::BAR));
        body.min.y = bar.bottom();
        match held.bar(ui, theme, bar) {
            Some(worktrees::Click::Merge) => cmds.push(Command::AiMergeWorktree),
            Some(worktrees::Click::Remove) => cmds.push(Command::AiRemoveWorktree),
            None => {}
        }
        if let Some(agreed) = held.dialog(ui) {
            held.remove(agreed, ui.ctx());
            tab.stop();
        }
    }

    fn blocks_ui(&mut self, ui: &mut Ui, theme: &Theme, cmds: &mut Vec<Command>) {
        let Some(session) = self.tabs.get(self.tab).and_then(|t| t.session.as_ref()) else { return };
        let Some((resp, cell)) = session.hit.clone() else { return };
        let rect = resp.rect;
        let pointer = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p));
        if pointer.is_none() && self.menu.is_none() {
            return;
        }
        let (from, offset, rows) = session.rows(theme, Some(200));
        let top = |row: usize| rect.top() + (from + row as i32 + offset) as f32 * cell.y;
        let blocks = crate::ai_blocks::detect(&rows);
        let under = pointer.and_then(|p| blocks.iter().find(|b| (top(b.first)..top(b.last + 1)).contains(&p.y)));
        if resp.secondary_clicked() {
            self.menu = session.selection().or_else(|| under.map(|b| b.text.clone()));
        }
        let mut chosen = None;
        if let Some(text) = self.menu.clone() {
            let shown = resp.context_menu(|ui| {
                ui.set_min_width(170.0);
                ui::menu_pad(ui);
                for (i, (_, label)) in BLOCK_ACTIONS.iter().enumerate() {
                    if ui::menu_item(ui, label).clicked() {
                        chosen = Some((i, text.clone()));
                        ui.close();
                    }
                }
            });
            if shown.is_none() {
                self.menu = None;
            }
        } else if let Some(block) = under {
            let width = BLOCK_ACTIONS.len() as f32 * 24.0 + 4.0;
            let bar = Rect::from_min_size(pos2(rect.right() - width, top(block.first).max(rect.top())), vec2(width, 26.0));
            ui.painter().rect_filled(bar, CornerRadius::same(4), theme.panel);
            ui.scope_builder(UiBuilder::new().max_rect(bar.shrink(2.0)), |ui| {
                ui.horizontal(|ui| {
                    for (i, (icon, label)) in BLOCK_ACTIONS.iter().enumerate() {
                        if ui::icon_button(ui, theme, icon, 22.0, false, label).clicked() {
                            chosen = Some((i, block.text.clone()));
                        }
                    }
                });
            });
        }
        match chosen {
            Some((0, text)) => cmds.push(Command::AiApplyCode(text)),
            Some((1, text)) => cmds.push(Command::AiInsertCode(text)),
            Some((2, text)) => ui.ctx().copy_text(text),
            Some((_, text)) => cmds.push(Command::AiNewFile(text)),
            None => {}
        }
    }

    fn spawn(&mut self, (program, args, mut env): Launch, cwd: Option<&Path>, ctx: &egui::Context) {
        self.found = Default::default();
        env.push((crate::trust::NO_PLANTED.0.into(), crate::trust::NO_PLANTED.1.into()));
        let tab = &mut self.tabs[self.tab];
        match Terminal::spawn_with(TERMINAL_ID + tab.id, &tab.label(), &program, &args, cwd, &env, ctx.clone()) {
            Ok(terminal) => {
                tab.stop();
                tab.session = Some(terminal);
                tab.error = None;
                tab.booting = true;
            }
            Err(error) => tab.error = Some(format!("Could not start {program}: {error}")),
        }
    }

    pub fn exec(&mut self, cmd: &Command, ctx: &egui::Context) -> bool {
        let Some(session) = self.tabs.get_mut(self.tab).and_then(|t| t.session.as_mut()) else { return false };
        match cmd {
            Command::Paste => {
                session.focus();
                ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
            }
            Command::Copy => {
                if let Some(text) = session.selection() {
                    ctx.copy_text(text);
                }
            }
            _ => return false,
        }
        true
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, settings: &mut Settings, cwd: Option<&Path>, strip: &mut crate::agent_changes::Strip, cmds: &mut Vec<Command>) {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        let ctx = ui.ctx().clone();
        let font_size = settings.font_size;
        let full = ui.max_rect();
        let header = Rect::from_min_size(full.min, vec2(full.width(), 32.0));
        let mut body = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);
        ui.allocate_rect(full, Sense::hover());

        self.ensure();
        self.looking = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        let before = self.tab;
        let (mut start, mut setup, mut closed, mut added, mut parted, mut reopened) = (false, false, None, None, None, None);
        ui.scope_builder(UiBuilder::new().max_rect(header.shrink2(vec2(10.0, 0.0))), |ui| {
            ui.horizontal_centered(|ui| {
                let labels: Vec<String> = self.tabs.iter().map(Tab::label).collect();
                let badges: Vec<Option<Color32>> = self.tabs.iter().map(|t| t.badge.map(|b| badge_color(theme, b))).collect();
                closed = ui::tab_row(ui, theme, Id::new("ai_tab"), &labels.iter().map(String::as_str).collect::<Vec<_>>(), &mut self.tab, true, &badges).1;
                let icon = if self.making.is_some() { "" } else { icons::PLUS };
                let plus = ui::icon_button(ui, theme, icon, 24.0, false, if self.making.is_some() { "Creating a worktree" } else { "New AI Session" });
                if self.making.is_some() {
                    ui::spinner(ui, plus.rect.center(), 5.0, theme.text_dim);
                }
                if plus.clicked() {
                    self.find_kept(cwd, &ctx);
                }
                egui::Popup::menu(&plus).show(|ui| {
                    ui::menu_pad(ui);
                    for (i, cli) in CLIS.iter().enumerate() {
                        if ui::menu_item(ui, cli.0).clicked() {
                            added = Some(i);
                        }
                    }
                    ui.separator();
                    for (i, cli) in CLIS.iter().enumerate() {
                        if ui::menu_item(ui, &format!("{} in New Worktree", cli.0)).clicked() {
                            parted = Some(i);
                        }
                    }
                    if !self.kept.is_empty() {
                        ui.separator();
                    }
                    for tree in &self.kept {
                        if ui::menu_item(ui, &format!("Open {}", tree.branch)).clicked() {
                            reopened = Some(tree.clone());
                        }
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let close = crate::command::shortcut_text(ui.ctx(), &Command::ToggleAi).map_or("Close AI Panel".to_owned(), |k| format!("Close AI Panel ({k})"));
                    if ui::icon_button(ui, theme, icons::X, 24.0, false, &close).clicked() {
                        cmds.push(Command::ToggleAi);
                    }
                    if ui::icon_button(ui, theme, icons::PLUGS, 24.0, false, "MCP Servers").clicked() {
                        cmds.push(Command::AiConfigureMcp);
                    }
                    if self.tabs[self.tab].session.is_some() {
                        if ui::icon_button(ui, theme, icons::STOP, 24.0, false, "Stop Session").clicked() {
                            self.tabs[self.tab].stop();
                        }
                        start |= ui::icon_button(ui, theme, icons::ARROW_CLOCKWISE, 24.0, false, "Restart Session").clicked();
                    }
                });
            });
        });
        if let Some(index) = closed {
            self.close(index);
        }
        if let Some(cli) = added {
            self.open(cli);
            start |= cwd.and_then(crate::wsl::parse).is_some() || locate(CLIS[cli].1).is_some();
        }
        if let Some(cli) = parted {
            self.new_worktree(Some(cli), cwd, &ctx);
        }
        if let Some(tree) = reopened {
            let cli = CLIS.iter().position(|c| c.1 == worktrees::cli_of(&tree)).unwrap_or(0);
            self.open_tree(cli, tree);
            self.review().track(&ctx);
        }
        if self.tab != before
            && let Some(session) = &mut self.tabs[self.tab].session
        {
            session.focus();
        }

        self.tree_ui(ui, theme, &mut body, cmds);
        let current = &self.tabs[self.tab];
        let live = |t: &Tab| t.session.as_ref().is_some_and(Terminal::is_alive);
        let alive = if current.held.is_some() { live(current) } else { self.tabs.iter().any(|t| t.held.is_none() && live(t)) };
        let review = self.review();
        review.tick(alive, &ctx, cmds);
        let max = body.height();
        let height = review.height(max, strip);
        if height > 0.0 {
            let rect = Rect::from_min_size(body.min, vec2(body.width(), height));
            body.min.y = rect.bottom();
            ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| review.ui(ui, theme, strip, cmds));
            review.splitter(ui, theme, rect, strip, max);
        }
        review.dialog(ui);
        let running = self.session().is_some_and(Terminal::is_alive);
        for act in self.mcp.ui(&ctx, theme, cwd, running) {
            match act {
                crate::mcp::Act::Restart => start = true,
                crate::mcp::Act::Open(path) => cmds.push(Command::OpenPath(path)),
                crate::mcp::Act::WriteGemini => cmds.push(Command::AiWriteMcpGemini),
                crate::mcp::Act::SaveUser(list) => {
                    settings.ai_mcp_servers = list;
                    settings.save();
                }
            }
        }
        self.gemini_dialog(&ctx);
        if let Some((text, at)) = self.pending.take() {
            match &mut self.tabs[self.tab].session {
                Some(s) if s.is_alive() && (s.bracketed() && ctx.input(|i| i.time) >= at || ctx.input(|i| i.time) > at + 20.0) => {
                    s.paste(&text);
                    s.focus();
                }
                Some(s) if s.is_alive() => {
                    self.pending = Some((text, at));
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                _ => {}
            }
        }

        let (kind, id) = (self.tabs[self.tab].cli, self.tabs[self.tab].id);
        let (name, cli, _) = CLIS[kind];
        let ended = self.session().is_some_and(|s| !s.is_alive());
        let note = match &self.tabs[self.tab].error {
            Some(error) => Some((error.clone(), theme.error)),
            None => ended.then(|| (format!("The {name} session ended."), theme.text_dim)),
        };
        if let Some((text, color)) = note {
            let bar = Rect::from_min_max(pos2(body.left(), body.bottom() - 28.0), body.max);
            body.max.y = bar.top();
            ui.painter().rect_filled(bar, CornerRadius::ZERO, ui::mix(theme.panel, color, 0.18));
            ui::fit(ui, pos2(bar.left() + 12.0, bar.center().y), Align2::LEFT_CENTER, &text, FontId::proportional(ui::BODY), color, bar.width() - 24.0);
        }

        self.focused = false;
        ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
            ui.set_clip_rect(body.intersect(ui.clip_rect()));
            let parted = self.tabs[self.tab].held.is_some();
            let current = &mut self.tabs[self.tab];
            match &mut current.session {
                Some(session) => {
                    current.booting &= session.is_alive() && session.text().trim().is_empty();
                    session.ui(ui, theme, font_size, cmds);
                    self.focused = session.has_focus();
                    if current.booting {
                        starting(ui, theme, body, name);
                    }
                    self.blocks_ui(ui, theme, cmds);
                }
                None => {
                    let wsl = cwd.and_then(crate::wsl::parse).is_some();
                    if !self.login_path && crate::login_path::found() {
                        (self.login_path, self.found) = (true, Default::default());
                    }
                    let found = wsl || *self.found[kind].get_or_insert_with(|| locate(cli).is_some());
                    ui.set_opacity(ui::fade_in(ui, Id::new(("ai_start", id))));
                    ui.vertical_centered(|ui| {
                        ui.add_space(28.0);
                        ui.label(RichText::new(icons::ROBOT).size(30.0).color(theme.text_dim));
                        ui.add_space(4.0);
                        if found {
                            ui.label(RichText::new(if parted { format!("Runs the {cli} CLI in this worktree.") } else { format!("Runs the {cli} CLI in the open folder.") }).color(theme.text_dim));
                            ui.add_space(10.0);
                            start |= ui.button(RichText::new("Start session").color(theme.accent)).clicked();
                        } else {
                            ui.label(RichText::new(format!("The {cli} CLI is not installed.")).color(theme.text_dim));
                            ui.add_space(10.0);
                            setup |= ui.button(RichText::new(format!("Install {name} CLI")).color(theme.accent)).clicked();
                        }
                    });
                }
            }
        });
        if start {
            self.start(settings, cwd, &ctx);
        } else if setup {
            let (program, args) = install(kind);
            self.spawn((program, args, vec![]), cwd, &ctx);
        }
    }
}

fn starting(ui: &Ui, theme: &Theme, body: Rect, name: &str) {
    let center = body.center() - vec2(0.0, 14.0);
    let reduced = crate::a11y::reduced();
    let time = if reduced { 0.3 } else { ui.input(|i| i.time) };
    crate::orb::paint(ui.painter(), center, 1.5, time, theme.dark);
    let below = center + vec2(0.0, crate::orb::SIZE * 0.75 + 14.0);
    ui.painter().text(below, Align2::CENTER_TOP, format!("Starting {name}…"), FontId::proportional(ui::BODY), theme.text_dim);
    if !reduced {
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_an_ended_session_and_starts_nothing_unasked() {
        let ctx = egui::Context::default();
        let mut panel = AiPanel::default();
        let mut cmds = vec![];
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| panel.ui(ui, &Theme::dark(), &mut Settings::default(), None, &mut Default::default(), &mut cmds));
        out.textures_delta.clear();
        assert!(panel.tabs.len() == 1 && panel.tabs[0].session.is_none());
        assert!(!panel.exec(&Command::Copy, &ctx));

        assert!(locate("halo-no-such-cli-xyz").is_none());
        panel.spawn(launch("halo-no-such-cli-xyz", None, None, &Map::new()), None, &ctx);
        let started = std::time::Instant::now();
        let ended = |p: &AiPanel| p.tabs[0].error.is_some() || p.tabs[0].session.as_ref().is_some_and(|s| !s.is_alive());
        while !ended(&panel) && started.elapsed() < std::time::Duration::from_secs(15) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(ended(&panel));
        assert_eq!(panel.tabs[0].session.is_some(), cfg!(windows));
        assert_eq!(install(2).1.last().unwrap().split(' ').next_back(), Some("@google/gemini-cli"));
        assert!(install(3).1.iter().any(|a| a.ends_with("opencode-ai")));
    }

    #[test]
    fn a_stopped_session_is_no_longer_working() {
        let mut panel = AiPanel::default();
        panel.ensure();
        let signs = crate::ai_watch::Signs { written: 1, bells: 0, typed: None, entered: true, alive: true };
        panel.tabs[0].watch.step(Instant::now(), signs, String::new);
        assert!(panel.tabs[0].watch.working());
        panel.tabs[0].stop();
        assert!(!panel.tabs[0].watch.working());
    }

    #[test]
    fn opens_numbered_session_tabs_and_keeps_one_after_closing() {
        let mut panel = AiPanel::default();
        panel.ensure();
        panel.open(0);
        panel.open(1);
        let labels = |p: &AiPanel| p.tabs.iter().map(Tab::label).collect::<Vec<_>>();
        assert_eq!(labels(&panel), ["Claude", "Claude 2", "Codex"]);
        assert_eq!(panel.tab, 2);
        panel.close(0);
        assert_eq!((labels(&panel), panel.tab), (vec!["Claude 2".to_owned(), "Codex".to_owned()], 1));
        panel.open(0);
        assert_eq!(labels(&panel)[2], "Claude");
        let ids: Vec<u64> = panel.tabs.iter().map(|t| t.id).collect();
        assert!(ids.windows(2).all(|w| w[0] != w[1]));
        for _ in 0..3 {
            panel.close(panel.tab);
        }
        assert_eq!((labels(&panel), panel.tab), (vec!["Claude".to_owned()], 0));
    }

    #[test]
    fn types_cli_mentions_for_files_selections_and_snippets() {
        let root = PathBuf::from(if cfg!(windows) { r"C:\work\app" } else { "/work/app" });
        let file = root.join("src").join("app.rs");
        let spaced = root.join("my docs").join("a b.md");
        let lines = Ref::Lines(file.clone(), 10, 20);
        assert_eq!(mention("claude", &Ref::Path(file.clone()), Some(&root)), "@src/app.rs ");
        assert_eq!(mention("claude", &lines, Some(&root)), "@src/app.rs#L10-20 ");
        assert_eq!(mention("claude", &Ref::Lines(file.clone(), 4, 4), Some(&root)), "@src/app.rs#L4 ");
        for cli in ["codex", "gemini", "opencode"] {
            assert_eq!(mention(cli, &lines, Some(&root)), "@src/app.rs lines 10-20 ");
        }
        assert_eq!(mention("claude", &Ref::Path(spaced.clone()), Some(&root)), "@\"my docs/a b.md\" ");
        assert_eq!(mention("gemini", &Ref::Path(spaced.clone()), Some(&root)), "@my\\ docs/a\\ b.md ");
        let outside = PathBuf::from(if cfg!(windows) { r"D:\notes\x.txt" } else { "/notes/x.txt" });
        assert_eq!(mention("codex", &Ref::Path(outside.clone()), Some(&root)), format!("@{} ", outside.display()));
        let snippet = Ref::Snippet("Untitled-1:1-2".into(), "rust".into(), "fn a() {}\nfn b() {}".into());
        assert_eq!(mention("opencode", &snippet, None), "Untitled-1:1-2\n```rust\nfn a() {}\nfn b() {}\n```\n");
        let wsl = PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\app");
        assert_eq!(shown_path(&PathBuf::from(r"C:\Users\me\x.rs"), Some(&wsl)), "/mnt/c/Users/me/x.rs");
        assert_eq!(shown_path(&PathBuf::from(r"\\wsl.localhost\Ubuntu\etc\hosts"), Some(&wsl)), "/etc/hosts");
    }

    #[test]
    fn escapes_arguments_for_the_windows_command_line() {
        assert_eq!(escape_arg("plain"), "plain");
        assert_eq!(escape_arg(""), "\"\"");
        assert_eq!(escape_arg("a b"), "\"a b\"");
        assert_eq!(escape_arg(r#"x={"k"="v"}"#), r#""x={\"k\"=\"v\"}""#);
        assert_eq!(escape_arg(r"C:\dir with space\"), r#""C:\dir with space\\""#);
        assert_eq!(batch(r"C:\a b\codex.cmd", &["-c".into(), "x y".into()]), ["/s", "/c", r#"""C:\a b\codex.cmd" -c "x y"""#]);
        let user = serde_json::json!({"web": {"type": "http", "url": "https://h/mcp"}});
        let (_, args, env) = launch("halo-no-such-cli-xyz", None, None, user.as_object().unwrap());
        assert!(env.is_empty() && args.iter().all(|a| !a.contains("mcp")));
    }

    #[test]
    fn queues_attached_text_until_the_session_runs() {
        let ctx = egui::Context::default();
        let mut panel = AiPanel { pending: Some(("@a.rs ".into(), 0.0)), ..Default::default() };
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| panel.ui(ui, &Theme::dark(), &mut Settings::default(), None, &mut Default::default(), &mut vec![]));
        out.textures_delta.clear();
        assert!(panel.pending.is_none());
    }
}
