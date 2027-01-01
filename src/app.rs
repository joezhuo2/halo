use crate::accounts::Accounts;
use crate::ai::AiPanel;
use crate::command::{self, Command, Scope};
use crate::editor::Editors;
use crate::explorer::Explorer;
use crate::find::FindPanel;
use crate::git::Git;
use crate::lsp;
use crate::scm::Scm;
use crate::search::Search;
use crate::settings::{Session, Settings};
use crate::terminal::BottomPanel;
use crate::theme::Theme;
use crate::timeline::Timeline;
use crate::workbench::View;
use crate::wsl::{self, Wsl};
use crate::ui;
use crate::workspace::Workspace;
use eframe::egui::{
    self, Align2, CornerRadius, CursorIcon, FontId, Frame, Id, RichText, ScrollArea, Sense, Stroke, StrokeKind, Ui, ViewportCommand,
    pos2, vec2,
};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Editor,
    Terminal,
    Explorer,
    Ai,
}

pub struct Halo {
    pub theme: Theme,
    pub settings: Settings,
    pub session: Session,
    pub git: Git,
    pub explorer: Explorer,
    pub scm: Scm,
    pub(crate) timeline: Timeline,
    pub compare: crate::history::Compare,
    pub(crate) github: crate::github::GitHub,
    pub accounts: Accounts,
    pub editors: Editors,
    pub bottom: BottomPanel,
    pub(crate) python: crate::python::Python,
    pub tasks: crate::tasks::Tasks,
    watchers: crate::watchers::Watchers,
    pub ai: AiPanel,
    pub search: Search,
    pub find: FindPanel,
    pub wsl: Wsl,
    pub jobs: crate::theme_import::Jobs,
    pub page: crate::settings_page::SettingsPage,
    font: String,
    pub zone: Zone,
    pub cmds: Vec<Command>,
    about: bool,
    confirm_exit: bool,
    pub(crate) profiles: crate::profiles::Dialog,
    vscode: crate::vscode_import::Dialog,
    sync: crate::sync::Sync,
    edit_sessions: crate::edit_session::EditSessions,
    pub(crate) trust: crate::trust::Prompt,
    pub(crate) exiting: bool,
    focused: bool,
    unsaved: Option<(u64, std::time::Instant)>,
    backed_up: u64,
    pub chord: Option<egui::KeyboardShortcut>,
    cast: crate::screencast::Screencast,
    pub macros: crate::macros::Macro,
    run_form: Option<crate::run_form::Form>,
    auto_save_focus: (bool, bool),
    zoom_level: Option<f32>,
    theme_fade: Option<(f64, egui::Color32)>,
    icon_dark: Option<bool>,
    update: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    counted: Option<std::sync::mpsc::Receiver<PathBuf>>,
    pub updated: Option<String>,
    pub(crate) restart: Option<Vec<String>>,
    pub debug: crate::debug::Debug,
    pub testing: crate::testing::Testing,
    pub(crate) database: crate::database::Database,
    pub docker: crate::docker::Docker,
    pub(crate) remote: crate::remote::Remote,
    pub(crate) dev: crate::devcontainer::Dev,
    pub(crate) dragging: Option<crate::workbench::View>,
    pub(crate) seen_panel: (crate::terminal::PanelTab, bool),
    last_escape: f64,
    fullscreen: Option<bool>,
    pub inbox: Option<std::sync::mpsc::Receiver<crate::ipc::Request>>,
    pub waits: Vec<crate::ipc::Wait>,
    reveal_at: Option<u64>,
    uncover_at: Option<(u64, std::time::Instant)>,
    jump: Option<(Vec<PathBuf>, Vec<PathBuf>)>,
    pub(crate) startup: Option<Startup>,
    stored: Option<(PathBuf, serde_json::Value, crate::explorer::TreeState)>,
    pub(crate) live: Option<crate::live_server::Server>,
    pub(crate) share: crate::live_share::LiveShare,
    replay: Option<crate::replay::Replay>,
    releases: Vec<egui::Event>,
    drawn: (std::time::Instant, std::time::Duration),
    composing: bool,
}

pub(crate) struct Startup {
    pub(crate) arg: Option<PathBuf>,
    restore: bool,
    args: crate::cli::Args,
    cmds: Vec<Command>,
    pub(crate) tabs: bool,
    loaded: std::sync::mpsc::Receiver<()>,
}

impl Halo {
    pub fn new(cc: &eframe::CreationContext<'_>, mut args: crate::cli::Args, server: Option<crate::ipc::Server>, settings: Settings) -> Self {
        let ctx = &cc.egui_ctx;
        if cc.storage.and_then(|s| s.get_string(EGUI_MEMORY)).is_some_and(|text| text.contains(SCROLLING)) {
            ctx.memory_mut(|m| m.data = Default::default());
        }
        let session = Session::load();
        if server.is_some() {
            crate::remote::clear_cache();
        }
        std::thread::spawn(crate::crash::report);
        crate::login_path::start(ctx);
        crate::trust::seed(session.recent.iter().cloned().chain(session.folder.clone()));
        std::thread::spawn(crate::bisect::sweep);
        let mut app = Self::build(ctx, settings, session);
        app.explorer.background = true;
        app.reveal_at = Some(ctx.cumulative_frame_nr() + 3);
        if app.session.layout.zen.is_some() && !app.settings.zen_restore {
            app.toggle_zen();
        }
        if app.settings.auto_update && !crate::windows::secondary() && !cfg!(debug_assertions) && std::env::var_os("HALO_COMMANDS").is_none() {
            app.update = Some(crate::update::start(ctx));
        }

        let arg = args.paths.iter().position(|t| t.path.is_dir()).map(|i| args.paths.remove(i).path);
        let restore = app.settings.restore_session && !args.new_window;
        let startup = std::env::var("HALO_COMMANDS").unwrap_or_default();
        let mut cmds: Vec<Command> = command::all().into_iter().filter(|c| startup.split(',').any(|id| id == c.id())).collect();
        if crate::update::upgraded() && app.settings.show_release_notes {
            cmds.push(Command::ShowReleaseNotes);
        }
        if let Some(key) = app.session.workspace_key() {
            app.session.folder_states.entry(key).or_insert_with(|| crate::settings::FolderState {
                grid: app.session.grid.clone(), files: app.session.files.clone(), pinned: app.session.pinned.clone(), ..Default::default()
            });
        }
        let active = app.startup_active(arg.as_deref(), restore);
        let tabs = active.is_some() || !app.session.backups.is_empty() || !args.paths.is_empty() || args.diff.is_some() || args.stdin.is_some();
        let folder = app.session.workspace.file.clone().or(app.session.folder.clone()).filter(|_| restore && arg.is_none());
        let (wake, (tx, rx)) = (ctx.clone(), std::sync::mpsc::channel::<()>());
        std::thread::spawn(move || {
            let _ = folder.is_some_and(|f| f.exists());
            if tabs {
                crate::editor::warm();
            }
            drop(tx);
            wake.request_repaint();
            if let Some(path) = active {
                crate::editor::prime(&path);
            }
        });
        app.startup = Some(Startup { arg, restore, args, cmds, tabs, loaded: rx });
        let wake = ctx.clone();
        app.inbox = server.map(|server| crate::ipc::serve(server, move || wake.request_repaint()));
        app
    }

    fn finish_startup(&mut self, startup: Startup, ctx: &egui::Context) {
        let Startup { arg, restore, args, cmds, .. } = startup;
        let state = self.startup_state(arg.as_deref(), restore);
        let saved = self.session.workspace.clone();
        let last = match &saved.file {
            _ if !restore => Workspace::default(),
            Some(file) => Workspace::open(file).unwrap_or_else(|error| {
                ui::notify(error);
                Workspace::default()
            }),
            None if saved.folders.len() > 1 => saved,
            None => self.session.folder.clone().filter(|f| f.is_dir()).map(Workspace::single).unwrap_or_default(),
        };
        let workspace = arg.map_or(last, |path| Workspace::single(strip_unc(path)));
        self.configure_workspace(workspace, ctx);
        if let Some(state) = state {
            self.restore_folder_state(&state);
        }
        self.editors.restore(&self.session.backups);
        crate::terminal_restore::restore(&mut self.bottom, &mut self.editors, &self.settings, self.session.folder.as_deref(), ctx);
        self.open_args(args, None, ctx);
        self.cmds.extend(cmds);
        crate::windows::rest(true);
    }

    fn startup_state(&self, arg: Option<&Path>, restore: bool) -> Option<crate::settings::FolderState> {
        let key = match arg {
            Some(path) if self.settings.restore_session => Some(strip_unc(path.to_path_buf())),
            None if restore => self.session.workspace_key(),
            _ => return None,
        };
        key.and_then(|key| self.session.folder_states.get(&key).cloned()).or_else(|| arg.is_none().then(|| crate::settings::FolderState {
            grid: self.session.grid.clone(), files: self.session.files.clone(), pinned: self.session.pinned.clone(), ..Default::default()
        }))
    }

    fn startup_active(&self, arg: Option<&Path>, restore: bool) -> Option<PathBuf> {
        let state = self.startup_state(arg, restore)?;
        state.grid.as_ref().and_then(crate::editor::saved_active).or_else(|| state.files.last().cloned())
    }

    pub(crate) fn build(ctx: &egui::Context, settings: Settings, session: Session) -> Self {
        crate::a11y::configure(&settings);
        ctx.plugin_or_default::<ui::AtlasLimit>();
        ctx.plugin_or_default::<crate::script_fonts::ScriptFonts>();
        ctx.set_fonts(crate::theme::fonts(&settings.font_family, &settings.terminal_font_family));
        crate::terminal::configure(&settings);
        crate::editor::configure(&settings);
        let theme = Theme::of(&settings);
        theme.apply(ctx);
        crate::icon_theme::select(&settings.icon_theme, &crate::settings::dir());

        let font = format!("{}\n{}", settings.font_family, settings.terminal_font_family);
        let mut app = Self {
            theme,
            settings,
            session,
            git: Git::new(),
            explorer: Explorer::new(),
            scm: Scm::new(),
            timeline: Timeline::default(),
            compare: Default::default(),
            github: Default::default(),
            accounts: Accounts::default(),
            editors: Editors::new(),
            bottom: BottomPanel::new(),
            python: Default::default(),
            tasks: Default::default(),
            watchers: Default::default(),
            ai: AiPanel::default(),
            search: Search::default(),
            find: FindPanel::default(),
            wsl: Wsl::default(),
            jobs: Default::default(),
            page: Default::default(),
            font,
            zone: Zone::Editor,
            cmds: vec![],
            about: false,
            confirm_exit: false,
            profiles: Default::default(),
            vscode: Default::default(),
            sync: Default::default(),
            edit_sessions: Default::default(),
            trust: Default::default(),
            exiting: false,
            focused: true,
            unsaved: None,
            backed_up: 0,
            chord: None,
            cast: Default::default(),
            macros: Default::default(),
            run_form: None,
            auto_save_focus: (false, true),
            zoom_level: None,
            theme_fade: None,
            icon_dark: None,
            update: None,
            counted: None,
            updated: None,
            restart: None,
            debug: Default::default(),
            testing: Default::default(),
            database: Default::default(),
            docker: Default::default(),
            remote: Default::default(),
            dev: Default::default(),
            dragging: None,
            seen_panel: (crate::terminal::PanelTab::Terminal, false),
            last_escape: f64::NEG_INFINITY,
            fullscreen: None,
            inbox: None,
            waits: vec![],
            reveal_at: None,
            uncover_at: None,
            jump: None,
            startup: None,
            stored: None,
            live: None,
            share: Default::default(),
            replay: crate::replay::Replay::load(),
            releases: vec![],
            drawn: (std::time::Instant::now(), std::time::Duration::ZERO),
            composing: false,
        };
        app.editors.style_marks.clone_from(&app.session.style_marks);
        app.search.recent.clone_from(&app.session.recent_commands);
        app.editors.config = app.settings.clone();
        app
    }

    fn set_folder(&mut self, folder: Option<PathBuf>, ctx: &egui::Context) {
        self.open_workspace(folder.map(strip_unc).map(Workspace::single).unwrap_or_default(), ctx);
    }

    fn store_folder_state(&mut self) {
        if let Some(key) = self.session.workspace_key() {
            let now = (key.clone(), self.editors.folder_grid(), self.explorer.tree_state());
            if self.stored.as_ref() == Some(&now) { return; }
            self.session.folder_states.insert(key, crate::settings::FolderState {
                grid: Some(now.1.clone()), tree: Some(now.2.clone()),
                used: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64), ..Default::default()
            });
            self.stored = Some(now);
        }
    }

    fn restore_folder_state(&mut self, state: &crate::settings::FolderState) {
        if !self.editors.switch_grid(state.grid.as_ref()) || state.grid.is_none() {
            let pins: Vec<_> = state.pinned.iter().filter(|(_, f)| f.is_file()).cloned().collect();
            self.editors.restore_pins(&pins);
        }
        for path in state.files.iter().filter(|f| f.is_file()) {
            if !self.editors.open_paths().contains(path) { self.editors.open_restored(path); }
        }
        if let Some(tree) = &state.tree {
            self.explorer.restore_tree(tree, self.editors.active_path());
        }
    }

    fn open_workspace(&mut self, workspace: Workspace, ctx: &egui::Context) {
        if self.session.workspace == workspace { return; }
        let moved = self.session.folder != workspace.first();
        let had_folder = self.session.folder.is_some() || self.session.workspace.file.is_some();
        self.store_folder_state();
        self.session.sync_states();
        self.configure_workspace(workspace, ctx);
        if let Some(state) = self.session.workspace_key().and_then(|key| self.session.folder_states.get(&key)).cloned() {
            self.restore_folder_state(&state);
        } else if had_folder {
            self.editors.switch_grid(None);
        }
        self.session.files = self.editors.open_paths();
        self.session.pinned = self.editors.pinned_paths();
        self.session.grid = Some(self.editors.grid_state());
        self.session.save();
        if moved {
            crate::terminal_restore::restore(&mut self.bottom, &mut self.editors, &self.settings, self.session.folder.as_deref(), ctx);
        }
    }

    fn set_workspace(&mut self, workspace: Workspace, ctx: &egui::Context) {
        let moved = self.session.folder != workspace.first();
        self.store_folder_state();
        self.configure_workspace(workspace, ctx);
        self.session.save();
        if moved {
            crate::terminal_restore::restore(&mut self.bottom, &mut self.editors, &self.settings, self.session.folder.as_deref(), ctx);
        }
    }

    fn configure_workspace(&mut self, workspace: Workspace, ctx: &egui::Context) {
        let folder = workspace.first();
        if self.session.folder != folder {
            self.live = None;
            self.live_share_stop(false);
            crate::terminal_restore::save(&self.bottom, &self.editors, &self.settings, self.session.folder.as_deref());
            self.bottom.leave_folder();
        }
        crate::debug::store(&mut self.session, &self.editors.marks);
        self.session.style_marks.clone_from(&self.editors.style_marks);
        self.editors.bookmarks.store(&mut self.session.bookmarks);
        self.editors.hotkey_files.store(&mut self.session.hotkey_files);
        self.editors.layouts.store(&mut self.session.layouts);
        if let Some(remembered) = workspace.file.clone().or_else(|| folder.clone().filter(|_| !workspace.is_multi())) {
            self.session.remember(&remembered);
        }
        let title = match workspace.name() {
            Some(name) => format!("{name} - Halo"),
            None => "Halo".to_owned(),
        };
        ctx.send_viewport_cmd(ViewportCommand::Title(title));
        crate::workspace::set(&workspace);
        crate::layers::set_workspace(&workspace);
        self.reload_settings(ctx);
        self.explorer.set_roots(workspace.roots(), workspace.names(), workspace.name().filter(|_| workspace.is_multi()));
        self.editors.set_root(folder.clone());
        self.editors.lsp.set_folders(workspace.roots().into_iter().zip(workspace.names()).collect());
        self.git.set_roots(workspace.roots(), ctx);
        self.session.folder = folder;
        self.session.workspace = workspace;
        crate::debug::restore(&self.session, &mut self.editors.marks);
        self.editors.bookmarks.restore(&self.session.bookmarks, self.session.folder.clone());
        self.editors.hotkey_files.restore(&self.session.hotkey_files, self.session.folder.clone());
        self.editors.layouts.restore(&self.session.layouts, self.session.folder.clone());
    }

    fn edit_workspace(&mut self, edit: impl FnOnce(&mut Workspace), ctx: &egui::Context) {
        let mut workspace = self.session.workspace.clone();
        edit(&mut workspace);
        if let Err(error) = workspace.save() {
            ui::notify(error);
        }
        self.set_workspace(workspace, ctx);
    }

    fn workspace_command(&mut self, cmd: Command, ctx: &egui::Context) {
        use Command::*;
        let filter = |dialog: rfd::FileDialog| dialog.add_filter("Code Workspace", &["code-workspace"]);
        match cmd {
            AddFolderToWorkspace => {
                let folders = rfd::FileDialog::new().pick_folders().unwrap_or_default();
                if !folders.is_empty() {
                    self.edit_workspace(|w| folders.into_iter().for_each(|f| _ = w.add(strip_unc(f))), ctx);
                }
            }
            RemoveFolderFromWorkspace if self.session.workspace.folders.is_empty() => ui::notify("There are no folders in the workspace."),
            RemoveFolderFromWorkspace => {
                let names = self.session.workspace.names().into_iter();
                let items = names.zip(self.session.workspace.roots()).map(|(n, p)| (n, p.to_string_lossy().into_owned(), RemoveWorkspaceFolder(p)));
                self.search.pick("Select a folder to remove from the workspace", items.collect());
            }
            AddWorkspaceFolder(path) => self.edit_workspace(|w| _ = w.add(strip_unc(path)), ctx),
            RemoveWorkspaceFolder(path) => self.edit_workspace(|w| w.folders.retain(|f| f.path != path), ctx),
            MoveWorkspaceFolder(from, to) => self.edit_workspace(|w| w.reorder(from, to), ctx),
            SaveWorkspaceAs => {
                let dir = self.session.workspace.file.as_ref().and_then(|f| f.parent().map(PathBuf::from)).or(self.session.folder.clone());
                let dialog = filter(rfd::FileDialog::new()).set_file_name("workspace.code-workspace");
                let dialog = match dir {
                    Some(dir) => dialog.set_directory(dir),
                    None => dialog,
                };
                if let Some(file) = dialog.save_file() {
                    let mut workspace = self.session.workspace.clone();
                    match workspace.save_as(&strip_unc(file)) {
                        Ok(()) => self.set_workspace(workspace, ctx),
                        Err(error) => ui::notify(error),
                    }
                }
            }
            OpenWorkspaceFromFile => {
                if let Some(file) = filter(rfd::FileDialog::new()).pick_file() {
                    self.workspace_command(OpenWorkspace(strip_unc(file)), ctx);
                }
            }
            OpenWorkspace(file) => match Workspace::open(&file) {
                Ok(workspace) => self.open_workspace(workspace, ctx),
                Err(error) => ui::notify(error),
            },
            _ => self.set_folder(None, ctx),
        }
    }

    pub fn active_root(&self) -> Option<PathBuf> {
        let workspace = &self.session.workspace;
        self.editors.active_path().and_then(|p| workspace.owner_path(&p)).or_else(|| workspace.first())
    }

    pub fn folder_name(&self) -> Option<String> {
        self.session.workspace.name()
    }

    fn back_up_edits(&mut self, ctx: &egui::Context) {
        if !self.settings.hot_exit || self.startup.is_some() || crate::windows::secondary() {
            return;
        }
        let (edits, size) = self.editors.not_backed_up(self.session.backups.len());
        if edits == 0 || edits == self.backed_up {
            return;
        }
        let since = match self.unsaved {
            Some((known, at)) if known == edits => at,
            _ => self.unsaved.insert((edits, std::time::Instant::now())).1,
        };
        let left = std::time::Duration::from_secs(if size > 4 << 20 { 10 } else { 2 }).saturating_sub(since.elapsed());
        if left.is_zero() {
            self.backed_up = edits;
            self.save_session();
        } else {
            ctx.request_repaint_after(left);
        }
    }

    pub(crate) fn save_session(&mut self) {
        if self.startup.is_some() || std::env::var_os("HALO_COMMANDS").is_some() {
            return;
        }
        self.store_folder_state();
        self.editors.save_learned();
        self.editors.bookmarks.store(&mut self.session.bookmarks);
        self.editors.hotkey_files.store(&mut self.session.hotkey_files);
        if crate::windows::secondary() {
            return self.session.save();
        }
        let backups = crate::settings::dir().join("backups");
        self.session.files = self.editors.open_paths();
        self.session.pinned = self.editors.pinned_paths();
        self.session.grid = Some(self.editors.grid_state());
        self.session.backups = if self.settings.hot_exit { self.editors.backup(&backups) } else { vec![] };
        if !self.settings.hot_exit {
            let _ = std::fs::remove_dir_all(backups);
        }
        crate::debug::store(&mut self.session, &self.editors.marks);
        self.session.style_marks.clone_from(&self.editors.style_marks);
        self.editors.layouts.store(&mut self.session.layouts);
        self.session.save();
        crate::terminal_restore::save(&self.bottom, &self.editors, &self.settings, self.session.folder.as_deref());
    }

    fn profile_changed(&mut self, ctx: &egui::Context) {
        self.profiles.changed();
        self.reload_settings(ctx);
        command::reload();
        crate::editor::reload_snippets();
    }

    fn reload_settings(&mut self, ctx: &egui::Context) {
        self.settings = Settings::load();
        self.apply_settings(ctx);
    }

    pub(crate) fn apply_settings(&mut self, ctx: &egui::Context) {
        crate::a11y::configure(&self.settings);
        if self.zoom_level != Some(self.settings.zoom_level) {
            self.zoom_level = Some(self.settings.zoom_level);
            ctx.set_zoom_factor(1.2f32.powf(self.settings.zoom_level).clamp(0.5, 3.0));
        }
        self.theme = Theme::of(&self.settings);
        self.theme.apply(ctx);
        crate::icon_theme::select(&self.settings.icon_theme, &crate::settings::dir());
        crate::terminal::configure(&self.settings);
        crate::ui::configure_menu_keys(ctx, self.settings.menu_keys, &self.settings.menu_key_map);
        let font = format!("{}
{}", self.settings.font_family, self.settings.terminal_font_family);
        if self.font != font {
            self.font = font;
            ctx.set_fonts(crate::theme::fonts(&self.settings.font_family, &self.settings.terminal_font_family));
        }
    }

    fn dispatch(&mut self, cmd: Command, ctx: &egui::Context) {
        use Command::*;
        let cwd = self.active_root();
        match cmd {
            OpenFolder => {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    self.set_folder(Some(folder), ctx);
                }
            }
            OpenFolderIn(start) => {
                if let Some(folder) = rfd::FileDialog::new().set_directory(start).pick_folder() {
                    self.set_folder(Some(folder), ctx);
                }
            }
            OpenFile => {
                if let Some(file) = rfd::FileDialog::new().pick_file() {
                    self.editors.open(&file);
                }
            }
            OpenPath(path) => {
                if path.is_dir() {
                    self.set_folder(Some(path), ctx);
                } else {
                    self.editors.open(&path);
                    if crate::workspace::is_workspace_file(&path) {
                        offer_workspace(&path);
                    }
                }
            }
            AddFolderToWorkspace | AddWorkspaceFolder(_) | RemoveFolderFromWorkspace | RemoveWorkspaceFolder(_) | MoveWorkspaceFolder(..) | SaveWorkspaceAs
            | OpenWorkspaceFromFile | OpenWorkspace(_) | CloseWorkspace => self.workspace_command(cmd, ctx),
            OpenDiff(title, args) => {
                let inline = !self.settings.diff_side_by_side;
                match self.git.top().map(std::path::Path::to_path_buf) {
                    Some(top) if self.editors.compare(&title, &args, &top, inline, ctx) => {}
                    Some(top) => self.editors.open_multi_diff(&title, &args, &top, ctx),
                    None => self.git.diff(title, args),
                }
            }
            OpenDiffIn(top, title, args) => {
                let inline = !self.settings.diff_side_by_side;
                if !self.editors.compare(&title, &args, &top, inline, ctx) {
                    self.editors.open_multi_diff(&title, &args, &top, ctx);
                }
            }
            OpenFileHistory => self.editors.open_file_history(ctx),
            OpenProcessExplorer => self.editors.open_process_explorer(ctx),
            OpenRemoteRepository => self.editors.open_remote_repository(),
            OpenText(title, text, path) => self.editors.open_text(&title, &text, Some(&path)),
            SetLanguage(title, name) => self.editors.set_language_of(&title, &name),
            ToggleScreencastMode => self.cast.on ^= true,
            OpenAllChanges => match self.git.top().map(std::path::Path::to_path_buf).or_else(|| self.active_root()) {
                Some(top) => self.editors.open_multi_diff("All Changes", &["diff".into(), "HEAD".into()], &top, ctx),
                None => ui::notify_warning("Open a Git repository to see its changes."),
            },
            OpenMerge(path) => self.editors.open_merge(&path, ctx),
            ReviewPullRequest(number) => match self.git.top() {
                Some(top) => self.editors.review_pr(top.to_path_buf(), number, !self.settings.diff_side_by_side, ctx),
                None => ui::notify_warning("Open a Git repository to review a pull request."),
            },
            PickPullRequestReview => match self.git.prs() {
                Some(Ok(prs)) if !prs.is_empty() => {
                    let items = prs.iter().map(|pr| (format!("#{} {}", pr.number, pr.title), pr.head_ref_name.clone(), ReviewPullRequest(pr.number)));
                    self.search.pick("Select a pull request to review", items.collect());
                }
                Some(Ok(_)) => ui::notify_info("There are no open pull requests."),
                Some(Err(error)) => ui::notify_error(error.lines().next().unwrap_or_default().to_owned()),
                None => {
                    self.git.load_prs();
                    ui::notify_info("Loading pull requests. Run the command again in a moment.");
                }
            },
            CloseFolder => self.set_folder(None, ctx),
            OpenWithLiveServer | OpenWithLiveServerAt(_) | StopLiveServer => self.live_command(cmd),
            LiveShareStart | LiveShareStop | LiveShareJoin | LiveShareCopyCode | LiveShareFollow | LiveShareFollowId(_) | LiveShareRemove(_) => self.live_share_command(cmd, ctx),
            NewWindow | OpenFolderInNewWindow | DuplicateWorkspace => self.window_command(&cmd),
            OpenSettings => self.page.open = true,
            CustomizeMenus => self.page.show_menus(),
            ConfigureWatchers => self.page.show_watchers(),
            OpenSnippets => {
                crate::editor::write_sample_snippets();
                self.editors.open(&crate::editor::snippets_path());
            }
            OpenUserDictionary => {
                let path = crate::editor::prepare_user_dictionary();
                self.editors.open(&path);
            }
            OpenKeybindings => {
                if !command::path().exists() {
                    command::write_defaults();
                }
                self.editors.open(&command::path());
            }
            RunFile | RunTask(_) => {
                let line = match &cmd {
                    RunTask(name) => {
                        let task = self.settings.tasks.iter().find(|t| &t.name == name);
                        task.map(|t| t.command.clone()).ok_or_else(|| format!("There is no task named {name} in settings.json."))
                    }
                    _ => {
                        self.dispatch(Save, ctx);
                        match self.editors.active_path() {
                            Some(path) => {
                                let in_wsl = cwd.as_deref().and_then(wsl::parse).is_some();
                                let shown = if in_wsl { wsl::shell_path(&path) } else { path.to_string_lossy().into_owned() };
                                self.settings.run_command(&path, &shown).ok_or_else(|| {
                                    format!("No run command is set for {}. Add one under \"run\" in settings.json.", path.display())
                                })
                            }
                            None => Err("Open a saved file to run it.".to_owned()),
                        }
                    }
                };
                match line {
                    Ok(line) => {
                        self.session.panel = true;
                        self.bottom.run(&line, &self.settings, cwd.as_deref(), ctx);
                    }
                    Err(error) => ui::notify(error),
                }
            }
            RunTaskPicker | RunBuildTask | RunTestTask | RerunLastTask | TerminateTask | ShowRunningTasks | ConfigureDefaultBuildTask
            | OpenTasksJson | RunTaskLabel(_) | TerminateTaskLabel(_) | RevealTask(_) | SetDefaultBuild(_) => self.task_command(cmd, ctx),
            OpenSettingsJson => {
                let path = Settings::path();
                if !path.exists() {
                    self.settings.save();
                }
                self.editors.open(&path);
            }
            Exit => ctx.send_viewport_cmd(ViewportCommand::Close),
            ShowExplorer => self.toggle_view(View::Explorer),
            ShowSourceControl => {
                self.toggle_view(View::SourceControl);
                if *self.visible(self.session.layout.place(View::SourceControl)) {
                    ctx.memory_mut(|m| m.request_focus(egui::Id::new("scm_message")));
                }
            }
            ShowRunAndDebug => self.toggle_view(View::RunAndDebug),
            FindInFiles => {
                self.reveal(View::Search);
                self.find.focus();
            }
            NewSearchEditor | OpenSearchEditor => self.editors.open_search(self.find.editor_query(cmd == OpenSearchEditor), cmd == NewSearchEditor, ctx),
            ShowTesting => self.reveal(View::Testing),
            ShowDatabase => self.reveal(View::Database),
            Database(_) | DatabaseAt(..) => self.database_exec(&cmd, ctx),
            ShowDocker => self.reveal(View::Docker),
            Docker(_) | DockerOn(..) => self.docker_exec(cmd, ctx),
            ShowRemote => self.reveal(View::Remote),
            Remote(_) | RemoteAt(..) => self.remote_exec(cmd, ctx),
            DevContainer(_) => self.devcontainer_exec(cmd, ctx),
            RunAllTests | RunFailedTests | RunTestAtCursor | DebugTestAtCursor | RerunLastTestRun | CancelTestRun | RefreshTests | ShowTestOutput
            | RunAllTestsWithCoverage | ToggleCoverageDisplay => self.testing_exec(&cmd, ctx),
            StartDebugging | RunWithoutDebugging | StopDebugging | RestartDebugging | PauseDebugging | StepOver | StepInto | StepOut
            | RunToCursor | JumpToCursor | AddFunctionBreakpoint | BreakOnValueChange | RemoveAllBreakpoints | AddWatch | AddConfiguration | StartDebuggingWith(_) => {
                if matches!(cmd, AddWatch | AddFunctionBreakpoint | BreakOnValueChange) {
                    self.reveal(View::RunAndDebug);
                }
                if matches!(cmd, RunWithoutDebugging | StartDebuggingWith(_)) || (cmd == StartDebugging && !self.debug.paused()) {
                    self.editors.exec(&SaveAll, &self.settings, ctx);
                }
                self.debug_exec(&cmd, ctx);
            }
            OpenDisassembly | OpenMemory | OpenArrayView | AttachProcess(_) => _ = self.debug_exec(&cmd, ctx),
            ToggleSidebar => self.session.sidebar ^= true,
            TogglePanel => {
                self.session.panel ^= true;
                if self.session.panel {
                    self.bottom.focus();
                } else if self.bottom.has_focus() {
                    self.editors.focus();
                }
            }
            ToggleAi => self.toggle_view(View::Ai),
            AgentChangesKeepAll | AgentChangesUndoAll | AgentChangesShow | AgentChangesResetBaseline => {
                self.reveal(View::Ai);
                let folder = self.session.folder.clone();
                self.ai.review().exec(&cmd, folder.as_deref(), ctx);
            }
            AiNewWorktreeSession => {
                self.reveal(View::Ai);
                self.ai.new_worktree(None, self.session.folder.as_deref(), ctx);
            }
            AiMergeWorktree | AiRemoveWorktree => {
                self.reveal(View::Ai);
                self.ai.worktree_exec(&cmd, ctx);
            }
            AiShowSession(id) => {
                if self.ai.show(id) {
                    self.reveal(View::Ai);
                }
            }
            AiConfigureMcp => {
                self.reveal(View::Ai);
                self.ai.mcp.show(self.session.folder.as_deref(), &self.settings.ai_mcp_servers);
            }
            AiWriteMcpGemini => self.ai.write_gemini(&self.settings, self.session.folder.as_deref()),
            AiAddFileToChat | AiAddSelectionToChat | AiAddPathsToChat(_) => {
                let refs = match &cmd {
                    AiAddPathsToChat(paths) => paths.iter().cloned().map(crate::ai::Ref::Path).collect(),
                    _ => self.editors.chat_ref(cmd == AiAddSelectionToChat).into_iter().collect::<Vec<_>>(),
                };
                if refs.is_empty() {
                    crate::ui::notify_info("Open a file to add it to the chat.");
                } else {
                    self.reveal(View::Ai);
                    self.ai.attach(&refs, &self.settings, self.session.folder.as_deref(), ctx);
                }
            }
            AiApplyCodeBlock | AiInsertCodeBlock => match self.ai.last_block(&self.theme) {
                Some(text) => self.cmds.push(if cmd == AiApplyCodeBlock { AiApplyCode(text) } else { AiInsertCode(text) }),
                None => crate::ui::notify_info("No code block was found in the AI chat."),
            },
            AiApplyCode(text) => {
                if let Err(error) = self.editors.chat_apply(&text) {
                    crate::ui::notify(error);
                }
            }
            AiInsertCode(text) => {
                if !self.editors.chat_insert(&text) {
                    crate::ui::notify_info("Open a file to insert the code into.");
                }
            }
            AiNewFile(text) => self.editors.open_untitled(&text),
            ToggleFullScreen | ToggleZenMode | ToggleCenteredLayout | ToggleSidebarPosition | ToggleSecondarySidebar | MovePanelLeft
            | MovePanelRight | MovePanelBottom | MovePanelTop | TogglePanelPosition | ToggleMaximizedPanel | AlignPanelCenter
            | AlignPanelJustify | AlignPanelLeft | AlignPanelRight | ActivityBarSide | ActivityBarTop | ActivityBarHidden | MoveView
            | MoveViewTo(_) | MoveViewPlace(..) | MoveViewToNewWindow | MoveViewBackToMain | DetachView(_) | AttachView(_) | ResetViewLocations => self.layout_command(cmd),
            ToggleHideSecrets => {
                self.settings.hide_secrets ^= true;
                self.settings.save();
            }
            ToggleElasticTabstops => {
                self.settings.elastic_tabstops ^= true;
                self.settings.save();
            }
            ToggleSpellCheck => {
                self.settings.spell_check ^= true;
                self.settings.save();
            }
            ToggleMinimap => {
                self.settings.minimap ^= true;
                self.settings.save();
            }
            ToggleFileNesting => {
                self.settings.file_nesting ^= true;
                self.settings.save();
            }
            ToggleColumnSelection => {
                self.settings.column_selection ^= true;
                self.settings.save();
            }
            SwitchProfile => self.search.pick("Select a profile", crate::profiles::picks(&crate::settings::dir())),
            NewProfile => self.profiles.name(),
            ImportVsCode => self.vscode.open(ctx),
            CreateProfile(name, copy) => match crate::profiles::create(&crate::settings::dir(), &name, copy) {
                Ok(()) => {
                    self.profile_changed(ctx);
                    ui::notify_info(format!("Profile {name} created and active."));
                }
                Err(e) => ui::notify(e),
            },
            SwitchProfileTo(name) => match crate::profiles::switch(&crate::settings::dir(), &name) {
                Ok(()) => {
                    self.profile_changed(ctx);
                    ui::notify_info(format!("Switched to the {name} profile."));
                }
                Err(e) => ui::notify(format!("Could not switch profiles: {e}")),
            },
            DeleteProfile => {
                let base = crate::settings::dir();
                let active = crate::profiles::active(&base);
                let items: Vec<_> = crate::profiles::list(&base).into_iter().filter(|n| *n != active && n != crate::profiles::DEFAULT).map(|n| (n.clone(), String::new(), DeleteProfileNamed(n))).collect();
                match items.is_empty() {
                    true => ui::notify_info("There is no other profile to delete. The active and Default profiles are kept."),
                    false => self.search.pick("Select a profile to delete", items),
                }
            }
            DeleteProfileNamed(name) => self.profiles.delete(name),
            RemoveProfile(name) => match crate::profiles::delete(&crate::settings::dir(), &name) {
                Ok(()) => ui::notify_info(format!("Moved the {name} profile to the trash.")),
                Err(e) => ui::notify(format!("Could not delete the profile: {e}")),
            },
            SyncUpload | SyncDownload => self.sync.start(cmd == SyncDownload, ctx),
            StoreEditSession | ResumeEditSession => match self.git.top().map(std::path::Path::to_path_buf).or_else(|| self.active_root()) {
                Some(top) => self.edit_sessions.start(if cmd == StoreEditSession { crate::edit_session::Job::Store } else { crate::edit_session::Job::Resume }, top, ctx),
                None => ui::notify_warning("Open a Git repository to store or resume working changes."),
            },
            ManageWorkspaceTrust => match self.untrusted().or_else(|| self.session.workspace.first()) {
                Some(folder) if crate::trust::trusted(&folder) => self.search.pick(
                    "This folder is trusted",
                    vec![("Remove Trust".into(), "restricted mode: no Git, workspace settings, tasks, launch configurations, language servers or AI requests".into(), SetFolderTrust(folder, false))],
                ),
                Some(folder) => self.trust.folder = Some(folder),
                None => ui::notify_info("Open a folder to manage its trust."),
            },
            SetFolderTrust(folder, trust) => {
                crate::trust::set(&folder, trust);
                self.reload_settings(ctx);
                self.git.set_roots(self.session.workspace.roots(), ctx);
                self.editors.refresh_blame();
                self.timeline.reload();
                self.editors.reload_histories();
                self.explorer.rescan(ctx);
            }
            OpenProfile => {
                let folder = self.session.workspace.folders.first().map(|f| f.path.clone()).unwrap_or_default();
                let active = self.editors.active_path().filter(|path| crate::editor::profile::looks_like(path));
                if let Some(path) = active.or_else(|| rfd::FileDialog::new().set_directory(folder).pick_file()) {
                    self.editors.profile.open(path, ctx);
                }
            }
            ClearProfile => {
                if !self.editors.profile.clear() {
                    ui::notify_info("No profile is shown.");
                }
            }
            ReopenInHexEditor => {
                if !self.editors.hex_active() {
                    ui::notify("Save the file first: the hex editor reads the file from disk.".to_owned());
                }
            }
            ToggleTableView => {
                self.editors.toggle_table();
            }
            OpenInLogViewer => {
                if !self.editors.stream_active(ctx) {
                    ui::notify("Save the file first: the log viewer reads the file from disk.".to_owned());
                }
            }
            ToggleVimMode => {
                self.settings.vim ^= true;
                self.editors.vim.reset();
                self.settings.save();
            }
            ToggleInlineDiff => {
                self.settings.diff_side_by_side ^= true;
                self.settings.save();
            }
            ToggleIgnoreTrimWhitespace => {
                self.settings.diff_ignore_trim_whitespace ^= true;
                self.settings.save();
            }
            ToggleWordWrap => {
                self.settings.word_wrap = if self.settings.word_wrap == "off" { "on" } else { "off" }.into();
                self.settings.save();
            }
            ToggleTheme => {
                self.theme_fade = Some((ctx.input(|i| i.time), self.theme.bg));
                self.settings.theme = if self.theme.dark { "light" } else { "dark" }.into();
                self.settings.save();
                self.apply_settings(ctx);
            }
            SetTheme(name) => {
                self.theme_fade = Some((ctx.input(|i| i.time), self.theme.bg));
                self.settings.theme = name;
                self.settings.save();
                self.apply_settings(ctx);
            }
            ImportTheme | BrowseThemes | SelectTheme | ImportThemeFile(_) | ImportIconTheme | BrowseIconThemes | SelectIconTheme
            | ImportIconThemeFile(_) | SetIconTheme(_) => self.theme_command(cmd, ctx),
            ZoomIn | ZoomOut | ZoomReset if self.zone == Zone::Editor && self.editors.image_zoom(match cmd { ZoomIn => Some(1.25), ZoomOut => Some(0.8), _ => None }) => {}
            ZoomIn | ZoomOut | ZoomReset => {
                let steps = (ctx.zoom_factor().log(1.2) * 2.0).round();
                self.settings.zoom_level = match cmd {
                    ZoomIn => (steps + 1.0).min(12.0) / 2.0,
                    ZoomOut => (steps - 1.0).max(-7.0) / 2.0,
                    _ => 0.0,
                };
                self.settings.save();
                self.zoom_level = None;
                self.apply_settings(ctx);
            }
            About => self.about = true,
            RestartToUpdate => self.restart_to_update(ctx),
            ShowReleaseNotes => self.editors.open_markdown_text("Release Notes", &crate::update::release_notes()),
            InstallInPath | ConfirmInstallInPath => crate::cli::install(&cmd),
            GoToFile => self.search.open(""),
            ShowCommands => self.search.open(">"),
            GoToSymbol => self.search.open("@"),
            GoToWorkspaceSymbol => self.search.open("#"),
            ShowAllEditors => self.search.open("edt "),
            QuickOpenView => self.search.open("view "),
            QuickOpenTerminal => self.search.open("term "),
            SelectAndStartDebugging => self.search.open("debug "),
            ShowView(view) => {
                self.reveal(view);
                if view == View::Search {
                    self.find.focus();
                }
            }
            FocusTerminal(id) => {
                self.session.panel = true;
                self.bottom.reveal_task(id);
            }
            RestartLanguageServers => self.editors.lsp.restart(),
            InstallLanguageServer | InstallServer(..) | DeclineServer(_) => self.install_exec(&cmd, ctx),
            ShowProblems => self.toggle_view(View::Problems),
            ShowOutput | SelectOutputChannel(_) => {
                if let SelectOutputChannel(name) = cmd {
                    crate::output::select(name);
                }
                self.reveal(View::Output);
            }
            ShowOutputChannels => self.search.pick("Select an Output Channel", crate::output::picks()),
            UndoTree => match self.editors.undo_choices() {
                items if items.is_empty() => ui::notify_info("This file has no undo history yet."),
                items => self.search.pick("Select an undo state to restore", items),
            },
            ListBookmarks => match self.editors.bookmarks.choices() {
                items if items.is_empty() => ui::notify_info("There are no bookmarks yet."),
                items => self.search.pick("Select a bookmark", items),
            },
            NewScratch => {
                let kinds = crate::scratch::KINDS.iter().map(|(ext, name)| (name.to_string(), format!(".{ext}"), NewScratchAs(ext.to_string())));
                self.search.pick("Select the language of the scratch file", kinds.collect());
            }
            NewScratchAs(ext) => match crate::scratch::create(&crate::scratch::dir(self.session.folder.as_deref()), &ext) {
                Ok(path) => self.editors.open_kept(&path),
                Err(e) => ui::notify(format!("Could not create the scratch file: {e}")),
            },
            OpenScratch => match crate::scratch::list(&crate::scratch::dir(self.session.folder.as_deref())) {
                files if files.is_empty() => ui::notify_info("This folder has no scratch files yet. Use Scratch: New Scratch File..."),
                files => {
                    let item = |p: PathBuf| (crate::util::file_name(&p), p.to_string_lossy().into_owned(), OpenPath(p));
                    self.search.pick("Select a scratch file", files.into_iter().map(item).collect());
                }
            },
            ToggleOpenEditorsTree => {
                self.settings.open_editors_tree ^= true;
                self.settings.save();
            }
            EditLaunchForm | EditTaskForm => match self.active_root() {
                None => ui::notify_info("Open a folder to edit its run configurations."),
                Some(folder) => match crate::run_form::names(&folder, cmd == EditLaunchForm) {
                    Err(error) => ui::notify(error),
                    Ok(names) => {
                        let launch = cmd == EditLaunchForm;
                        let new = (if launch { "New Configuration..." } else { "New Task..." }.to_owned(), String::new(), RunForm(launch, None));
                        let items = names.into_iter().enumerate().map(|(i, name)| (name, String::new(), RunForm(launch, Some(i))));
                        self.search.pick(if launch { "Select a launch configuration to edit" } else { "Select a task to edit" }, std::iter::once(new).chain(items).collect());
                    }
                },
            },
            RunForm(launch, index) => match self.active_root().map(|folder| crate::run_form::Form::open(&folder, launch, index)) {
                Some(Ok(form)) => self.run_form = Some(form),
                Some(Err(error)) => ui::notify(error),
                None => ui::notify_info("Open a folder to edit its run configurations."),
            },
            ShowTodos => {
                self.reveal(View::Search);
                self.find.search_for(crate::find::Query { text: format!(r"\b(?:{})\b", crate::editor::TODO_TAGS.join("|")), case: true, regex: true, ..Default::default() });
            }
            SetWindowColor => {
                let colors = crate::titlebar::WINDOW_COLORS.iter().map(|(hex, name)| (name.to_string(), hex.to_string(), SetWindowColorTo(hex.to_string())));
                self.search.pick("Select a title bar color for this folder", colors.collect());
            }
            SetWindowColorTo(hex) => {
                let value = (!hex.is_empty()).then(|| serde_json::json!(hex));
                crate::layers::write(crate::layers::Layer::Workspace, None, &[("window_color".to_owned(), value)]);
                self.settings = Settings::load();
                self.apply_settings(ctx);
            }
            SwitchLayout | DeleteLayout => match self.editors.layouts.names() {
                names if names.is_empty() => ui::notify_info("No layouts are saved for this folder yet. Use Layouts: Save Open Editors As... first."),
                names => {
                    let (hint, pick): (&str, fn(String) -> Command) = match cmd {
                        SwitchLayout => ("Select a layout to switch to", OpenLayout),
                        _ => ("Select a layout to delete", RemoveLayout),
                    };
                    self.search.pick(hint, names.into_iter().map(|name| (name.clone(), String::new(), pick(name))).collect());
                }
            },
            PasteFromHistory => {
                let item = |text: String| {
                    let first: String = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().chars().take(80).collect();
                    let lines = text.lines().count();
                    (first, if lines > 1 { format!("{lines} lines") } else { String::new() }, PasteText(text))
                };
                match crate::editor::clip_history() {
                    clips if clips.is_empty() => ui::notify_info("Nothing has been copied in an editor yet."),
                    clips => self.search.pick("Select text to paste", clips.into_iter().map(item).collect()),
                }
            }
            ToggleMacroRecording => self.macros.toggle(),
            PlayMacro => self.macros.play(),
            ClearOutput => crate::output::clear_current(),
            OpenOutputInEditor => self.editors.open_untitled(&crate::output::current_text()),
            ShowNotifications | ClearNotifications | ToggleDoNotDisturb | FocusNotification => crate::notifications::exec(&cmd),
            FocusNextRegion | FocusPrevRegion => {
                if let Some(region) = crate::a11y::cycle(ctx, cmd == FocusNextRegion) {
                    if region == crate::a11y::Region::Editor {
                        self.editors.focus();
                    }
                    crate::a11y::announce(region.label(), false);
                }
            }
            ToggleTabFocus => crate::a11y::announce(if crate::a11y::toggle_tab_focus() { "Tab moves focus" } else { "Tab inserts a tab" }, true),
            ShowAccessibilityHelp => crate::a11y::show_help(),
            AnnounceCursorPosition => match self.editors.status() {
                Some(s) => {
                    let file = self.editors.active_path().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
                    let selected = if s.selected > 0 { format!(", {} selected", s.selected) } else { String::new() };
                    crate::a11y::announce(format!("Line {}, Column {}{selected} {file}", s.line, s.column), true);
                }
                None => crate::a11y::announce("No active editor", true),
            },
            ToggleScreenReaderMode => {
                self.settings.accessibility_support = if crate::a11y::optimized() { "off" } else { "on" }.into();
                self.settings.save();
                self.apply_settings(ctx);
                crate::a11y::announce(if crate::a11y::optimized() { "Screen reader optimized mode on" } else { "Screen reader optimized mode off" }, true);
            }
            Git(op) | GitAt(op, _) => {
                let target = if let GitAt(_, value) = cmd { Some(value) } else { None };
                self.reveal(View::SourceControl);
                self.scm.start(op, target, &mut self.git, ctx, &mut self.cmds);
            }
            GitSync => self.git.sync(),
            CutFiles | CopyFiles | PasteFiles => {
                self.explorer.exec(&cmd, ctx);
            }
            FilterExplorer | FocusOpenEditors => {
                self.reveal(View::Explorer);
                if cmd == FilterExplorer {
                    self.explorer.open_filter();
                } else {
                    self.explorer.focus_open_editors();
                }
            }
            ShowTab(group, tab) => self.editors.show_tab(group, tab),
            CloseTab(group, tab) => self.editors.close_open_tab(group, tab),
            CloseAllEditors => self.editors.close_all_tabs(),
            RefreshExplorer => {
                self.explorer.rescan(ctx);
                self.git.refresh(ctx);
            }
            PathChanged(old, new) => {
                self.editors.path_changed(&old, new.as_deref());
                self.explorer.rescan(ctx);
                self.git.refresh(ctx);
            }
            RunRecentLine => {
                let lines = match self.editors.active_terminal().filter(|_| self.zone == Zone::Editor) {
                    Some(terminal) => terminal.recent(),
                    None => self.bottom.recent(),
                };
                let items: Vec<_> = lines.into_iter().map(|line| (line.clone(), String::new(), RunCommandLine(line))).collect();
                match items.is_empty() {
                    true => ui::notify("No commands were seen in the active terminal yet. It needs shell integration."),
                    false => self.search.pick("Select a command to run", items),
                }
            }
            OpenRecent => {
                let item = |p: &PathBuf| (p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned(), p.to_string_lossy().into_owned(), open_recent(p));
                let items: Vec<_> = self.session.recent.iter().chain(&self.session.recent_files).map(item).collect();
                match items.is_empty() {
                    true => ui::notify("There are no recent folders or files yet."),
                    false => self.search.pick("Select a folder or file to open", items),
                }
            }
            ChangeTerminalColor => {
                let items = crate::terminal::color_names().map(|(color, name)| (name.to_owned(), String::new(), SetTerminalColor(color)));
                self.search.pick("Select a color for the terminal", items.into());
            }
            NewTerminalInEditor => match self.bottom.create(&self.settings, cwd.as_deref(), ctx) {
                Ok(terminal) => self.editors.add_terminal(terminal),
                Err(error) => ui::notify(error),
            },
            MoveTerminalToEditor => match self.bottom.take_active() {
                Some(terminal) => self.editors.add_terminal(terminal),
                None => ui::notify("There is no terminal in the panel to move. Task terminals stay in the panel."),
            },
            MoveTerminalToPanel => match self.editors.take_terminal() {
                Some(terminal) => {
                    self.bottom.adopt(terminal);
                    self.session.panel = true;
                }
                None => ui::notify("The active editor is not a terminal."),
            },
            NewTerminal if self.session.workspace.folders.len() > 1 => {
                let workspace = &self.session.workspace;
                let mut items: Vec<_> = workspace.names().into_iter().zip(workspace.roots()).map(|(n, p)| (n, p.to_string_lossy().into_owned(), NewTerminalIn(p))).collect();
                items.sort_by_key(|(_, path, _)| Some(std::path::Path::new(path)) != cwd.as_deref());
                self.search.pick("Select the working directory for the new terminal", items);
            }
            OpenInTerminal(dir) => match dir.or_else(|| self.explorer.target_dir()) {
                Some(dir) => self.dispatch(NewTerminalIn(dir), ctx),
                None => self.dispatch(NewTerminal, ctx),
            },
            CountLines(dir) => {
                let Some(dir) = dir.or_else(|| self.explorer.target_dir()).or(cwd.clone()) else { return ui::notify("Open a folder to count its lines.") };
                let (tx, rx) = std::sync::mpsc::channel();
                let progress = ui::progress(format!("Counting lines in {}", dir.display()));
                let wake = ctx.clone();
                std::thread::spawn(move || {
                    match crate::line_count::write(&dir) {
                        Ok(file) => {
                            progress.done(format!("Counted lines in {}", dir.display()));
                            let _ = tx.send(file);
                        }
                        Err(error) => progress.failed(format!("Could not write the line count: {error}")),
                    }
                    wake.request_repaint();
                });
                self.counted = Some(rx);
            }
            FindInFolder(dir) => {
                let rel = dir.or_else(|| self.explorer.target_dir()).and_then(|d| self.session.workspace.relative(&d)).filter(|r| !r.is_empty());
                self.reveal(View::Search);
                self.find.find_in(rel.map(|r| format!("./{r}")).unwrap_or_default());
            }
            RevealActiveFile => {
                if let Some(path) = self.editors.active_path() {
                    self.reveal(View::Explorer);
                    self.explorer.reveal_file(&path);
                }
            }
            NewTerminalIn(dir) => {
                self.session.panel = true;
                self.bottom.exec(&NewTerminal, &self.settings, Some(&dir), ctx);
            }
            NewTerminal | NewTerminalWith(_) | SplitTerminal => {
                self.session.panel = true;
                self.bottom.exec(&cmd, &self.settings, cwd.as_deref(), ctx);
            }
            Save | SaveAs | SaveAll => {
                self.editors.exec(&cmd, &self.settings, ctx);
                if cmd == SaveAll {
                    self.editors.save_untitled();
                }
                self.after_save(ctx);
            }
            other if self.exec_compare(&other, ctx) => {}
            other if self.exec_github(&other, ctx) => {}
            other if self.python_exec(&other, ctx) => {}
            other => {
                let _ = match self.zone {
                    Zone::Explorer if self.explorer.exec(&other, ctx) => true,
                    Zone::Ai => {
                        self.ai.exec(&other, ctx)
                            || self.editors.exec(&other, &self.settings, ctx)
                            || self.bottom.exec(&other, &self.settings, cwd.as_deref(), ctx)
                    }
                    Zone::Terminal => {
                        self.bottom.exec(&other, &self.settings, cwd.as_deref(), ctx) || self.editors.exec(&other, &self.settings, ctx)
                    }
                    _ => self.editors.exec(&other, &self.settings, ctx) || self.bottom.exec(&other, &self.settings, cwd.as_deref(), ctx),
                };
            }
        }
    }

    fn saved_files(&mut self, ctx: &egui::Context) {
        let saved = self.editors.take_saved_files();
        self.ai.saved(&saved, ctx);
        self.remote_saved(&saved, ctx);
        self.watchers.update(&saved, &self.settings, &self.session.workspace, &mut self.tasks, &mut self.bottom, ctx);
    }

    fn after_save(&mut self, ctx: &egui::Context) {
        crate::a11y::saved(ctx.input(|i| i.time));
        if let Some(live) = &self.live {
            live.poke();
        }
        self.git.refresh(ctx);
        self.explorer.rescan(ctx);
        let active = self.editors.active_path();
        if active.as_ref().is_some_and(|p| crate::layers::watches(p)) {
            self.reload_settings(ctx);
        }
        if active.as_ref().is_some_and(|p| *p == command::path()) {
            command::reload();
        }
        if active.as_ref().is_some_and(|p| *p == crate::editor::user_dictionary_path()) {
            crate::editor::reload_user_dictionary();
        }
        if active.is_some_and(|p| p == crate::editor::snippets_path()) {
            crate::editor::reload_snippets();
        }
    }

    pub(crate) fn global_shortcuts(&mut self, ctx: &egui::Context) {
        let bindings = command::bindings();
        let editor = self.zone == Zone::Editor && !self.editors.terminal_focused();
        let keys = command::context();
        ctx.input_mut(|i| {
            let Some(first) = self.chord else {
                for binding in bindings.iter() {
                    let chord = binding.chord.is_some();
                    if (binding.scope == Scope::Global || (chord && editor)) && binding.active(&keys) && command::consume(i, &binding.shortcut) {
                        match chord {
                            true => self.chord = Some(binding.shortcut),
                            false => self.cmds.push(binding.command.clone()),
                        }
                    }
                }
                return;
            };
            let second = bindings.iter().filter(|b| b.shortcut == first && b.active(&keys)).find(|b| b.chord.is_some_and(|c| command::consume(i, &c)));
            if let Some(binding) = second {
                self.cmds.push(binding.command.clone());
            } else if !i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. })) {
                return;
            }
            i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
            self.chord = None;
        });
    }

    fn when_keys(&self, ctx: &egui::Context) -> serde_json::Map<String, serde_json::Value> {
        let terminal = self.bottom.has_focus() || self.ai.has_focus() || self.editors.terminal_focused();
        let typing = ctx.memory(|m| m.focused().is_some()) && !terminal;
        let debug = match (self.debug.active(), self.editors.marks.stopped.is_some()) {
            (false, _) => "inactive",
            (true, true) => "stopped",
            (true, false) => "running",
        };
        let explorer = self.explorer.has_focus();
        let side = self.session.sidebar && (explorer || self.zone == Zone::Explorer);
        let mut keys: serde_json::Map<String, serde_json::Value> = [
            ("editorTextFocus", (self.editors.has_focus() && !terminal).into()),
            ("editorFocus", (self.zone == Zone::Editor && !self.editors.is_empty() && !terminal).into()),
            ("terminalFocus", terminal.into()),
            ("inDebugMode", self.debug.active().into()),
            ("debugState", debug.into()),
            ("filesExplorerFocus", explorer.into()),
            ("listFocus", explorer.into()),
            ("sideBarVisible", self.session.sidebar.into()),
            ("sideBarFocus", side.into()),
            ("panelVisible", self.session.panel.into()),
            ("panelFocus", self.bottom.has_focus().into()),
            ("auxiliaryBarVisible", self.session.ai.into()),
            ("panelPosition", format!("{:?}", self.panel_at()).to_lowercase().into()),
            ("panelMaximized", self.session.layout.panel_max.into()),
            ("inZenMode", self.session.layout.zen.is_some().into()),
            ("isCenteredLayout", self.session.layout.centered.into()),
            ("isFullscreen", self.session.layout.fullscreen.into()),
            ("inputFocus", typing.into()),
            ("textInputFocus", typing.into()),
            ("inQuickOpen", self.search.is_open().into()),
            ("searchViewletFocus", self.find.has_focus(ctx).into()),
            ("isWindows", cfg!(windows).into()),
            ("isLinux", cfg!(target_os = "linux").into()),
            ("isMac", cfg!(target_os = "macos").into()),
            ("config.terminal.integrated.sendKeybindingsToShell", self.settings.send_keybindings_to_shell.into()),
            ("config.halo.markdown.formatKeys", self.settings.markdown_format_keys.into()),
        ]
        .into_iter()
        .map(|(k, v): (&str, serde_json::Value)| (k.to_owned(), v))
        .collect();
        self.editors.when_keys(&mut keys);
        keys
    }

    fn handle_window_events(&mut self, ctx: &egui::Context) {
        let (close_requested, focused) = ctx.input(|i| {
            let v = i.viewport();
            (v.close_requested(), v.focused.unwrap_or(true))
        });
        let kept = close_requested && self.settings.hot_exit && !crate::windows::secondary() && !self.editors.hex_dirty() && {
            self.save_session();
            !self.editors.unbacked
        };
        if !kept && close_requested && !self.exiting && self.editors.any_dirty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.confirm_exit = true;
        }
        if focused && !self.focused {
            self.cmds.push(Command::RefreshExplorer);
        }
        if focused != self.focused {
            crate::windows::rest(!focused);
        }
        if !focused && self.focused {
            self.save_session();
        }
        self.focused = focused;
    }

    pub(crate) fn drop_files(&mut self, ui: &mut Ui, area: egui::Rect) {
        let ctx = ui.ctx().clone();
        let pointer = ctx.pointer_latest_pos();
        if self.explorer.dragging() && pointer.is_some_and(|p| area.contains(p)) {
            ui.painter().rect_stroke(area, 0, Stroke::new(1.0, self.theme.accent), StrokeKind::Inside);
        }
        let mut files = vec![];
        if let Some((paths, _)) = self.explorer.take_drop().filter(|(_, pos)| area.contains(*pos)) {
            files.extend(paths);
        }
        if pointer.is_none_or(|p| area.contains(p)) {
            let dropped = ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files));
            let dropped: Vec<PathBuf> = dropped.into_iter().map(|f| f.path().to_path_buf()).collect();
            files.extend(dropped.iter().cloned());
            if let [folder] = &dropped[..]
                && folder.is_dir()
            {
                self.cmds.push(Command::OpenPath(folder.clone()));
            }
        }
        for file in files.iter().filter(|f| f.is_file()) {
            self.editors.open_kept(file);
        }
    }

    pub(crate) fn welcome(&mut self, ui: &mut Ui) {
        let theme = &self.theme;
        let t = ui::fade_in(ui, Id::new("welcome_fade"));
        ui.set_opacity(t);
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.22).max(20.0));
            ui::logo(ui, 64.0, theme.dark);
            ui.add_space(6.0);
            ui.label(RichText::new("Halo").size(30.0).color(theme.text));
            ui.label(RichText::new("ultra-lightweight editor").color(theme.text_dim));
            ui.add_space(22.0);
            for cmd in [Command::OpenFolder, Command::OpenFile, Command::NewFile] {
                let shortcut = command::shortcut_text(ui.ctx(), &cmd).unwrap_or_default();
                let button = egui::Button::new(RichText::new(cmd.label()).color(theme.accent))
                    .shortcut_text(shortcut)
                    .min_size(vec2(260.0, 28.0));
                if ui.add(button).clicked() {
                    self.cmds.push(cmd);
                }
                ui.add_space(2.0);
            }
            if !self.session.recent.is_empty() {
                ui.add_space(18.0);
                ui.label(RichText::new("RECENT").size(ui::SMALL).color(theme.text_dim));
                ui.add_space(4.0);
                for folder in self.session.recent.iter().take(6) {
                    let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy();
                    let id = Id::new(("recent_hot", folder));
                    let hot = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
                    let text = match hot {
                        true => RichText::new(name).color(theme.accent).underline(),
                        false => RichText::new(name).color(theme.text),
                    };
                    let resp = ui.add(egui::Button::new(text).frame(false)).on_hover_cursor(egui::CursorIcon::PointingHand);
                    if resp.hovered() != hot {
                        ui.data_mut(|d| d.insert_temp(id, resp.hovered()));
                        ui.ctx().request_repaint();
                    }
                    let resp = resp.on_hover_text(folder.to_string_lossy());
                    if resp.clicked() {
                        self.cmds.push(open_recent(folder));
                    }
                }
            }
        });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(cmd) = self.profiles.ui(ctx, &self.theme) {
            self.cmds.push(cmd);
        }
        if let Some(report) = self.vscode.ui(ctx, &self.theme) {
            self.profile_changed(ctx);
            self.editors.open_markdown_text("VS Code Import", &report);
        }
        self.session.workspace.roots().iter().for_each(|root| self.trust.check(Some(root)));
        if let Some(cmd) = self.trust.ui(ctx, &self.theme) {
            self.cmds.push(cmd);
        }
        self.edit_sessions.ui(ctx, &self.theme);
        if self.sync.poll() == Some(true) {
            self.profile_changed(ctx);
        }
        if self.page.open {
            self.settings_dialog(ctx);
        }
        if self.about {
            let modal = ui::modal(ctx, "about", ui::Enter::Primary, |ui, keys| {
                ui::outline(ui);
                ui.set_width(280.0);
                ui.vertical_centered(|ui| {
                    ui::logo(ui, 48.0, self.theme.dark);
                    ui.heading("Halo");
                    ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                    ui.colored_label(self.theme.text_dim, "An ultra-lightweight native code editor.");
                    ui.add_space(8.0);
                    keys.primary(ui, "Close", true)
                })
                .inner
            });
            if modal.inner || modal.should_close() {
                self.about = false;
            }
        }
        self.restart_dialog(ctx);
        if self.confirm_exit {
            let mut choice = None;
            let modal = ui::modal(ctx, "confirm_exit", ui::Enter::Primary, |ui, keys| {
                ui::outline(ui);
                ui.set_width(340.0);
                ui.heading("Unsaved changes");
                ui.label("Some files have unsaved changes. Save them before closing?");
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if keys.primary(ui, "Save All", true) {
                        choice = Some(true);
                    }
                    if ui.button("Don't Save").clicked() {
                        choice = Some(false);
                    }
                    if ui.button("Cancel").clicked() {
                        self.confirm_exit = false;
                    }
                });
            });
            if modal.should_close() {
                self.confirm_exit = false;
            }
            if let Some(save) = choice {
                self.confirm_exit = false;
                if save {
                    self.editors.exec(&Command::SaveAll, &self.settings, ctx);
                    self.editors.save_untitled();
                    self.saved_files(ctx);
                }
                if !save {
                    self.editors.discard_all();
                }
                if !self.editors.any_dirty() {
                    self.exiting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
    }
}

const EGUI_MEMORY: &str = "egui";
const SCROLLING: &str = "Some((animation_time_span:";

fn settled(memory: &str) -> String {
    let mut parts = memory.split(SCROLLING);
    let mut text = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        text.push_str("None");
        text.push_str(part.split_once("))").map_or(part, |p| p.1));
    }
    text
}

impl eframe::App for Halo {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
        self.drawn.1 = self.drawn.0.elapsed();
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        let line = ctx.options(|o| o.input_options.line_scroll_speed);
        crate::windows::drop_alt_codes(&mut raw_input.events);
        if self.startup.is_none() && let Some(replay) = &mut self.replay {
            let run = replay.feed(ctx, raw_input);
            self.cmds.extend(command::all().into_iter().filter(|c| run.contains(&c.id())));
        }
        crate::ui::direct_wheel(&mut raw_input.events, line, self.settings.smooth_scrolling && !crate::a11y::reduced());
        if cfg!(target_os = "macos") {
            crate::ui::option_text(&mut raw_input.events);
        }
        crate::ui::quiet_ime(&mut raw_input.events, &mut self.composing);
        if raw_input.viewport_id == egui::ViewportId::ROOT {
            crate::ui::hold_releases(&mut raw_input.events, &mut self.releases);
            let moving = ctx.input(|i| i.pointer.any_down() || i.time_since_last_scroll() < 0.5);
            let still = self.startup.is_none() && self.reveal_at.is_none() && !moving && raw_input.viewports.len() == 1;
            if let Some(wait) = crate::windows::spare(self.drawn.0.elapsed(), &raw_input.events, self.drawn.1).filter(|_| still) {
                let start = std::time::Instant::now();
                crate::windows::wait_for_input(wait);
                raw_input.time = raw_input.time.map(|time| time + start.elapsed().as_secs_f64());
            }
            self.drawn.0 = std::time::Instant::now();
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Some(text) = storage.get_string(EGUI_MEMORY).filter(|text| text.contains(SCROLLING)) {
            storage.set_string(EGUI_MEMORY, settled(&text));
        }
        self.save_session();
    }
}

impl Halo {
    pub(crate) fn frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        crate::terminal::begin_frame();
        if let Some(at) = self.reveal_at {
            if ctx.cumulative_frame_nr() >= at {
                crate::windows::conceal(false);
                self.reveal_at = None;
                self.uncover_at = Some((ctx.cumulative_frame_nr() + 3, std::time::Instant::now() + std::time::Duration::from_millis(60)));
            }
            ctx.request_repaint();
        }
        if let Some((frame, time)) = self.uncover_at {
            if ctx.cumulative_frame_nr() >= frame && std::time::Instant::now() >= time {
                crate::windows::uncover();
                self.uncover_at = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
            }
        }
        if let Some(startup) = self.startup.take_if(|s| self.reveal_at.is_none() && s.loaded.try_recv() != Err(std::sync::mpsc::TryRecvError::Empty)) {
            self.finish_startup(startup, &ctx);
        }
        if let Some(path) = self.editors.active_path().filter(|p| self.session.recent_files.first() != Some(p) && !self.editors.remote.contains_key(p)) {
            self.session.remember_file(&path);
        }
        if self.jump.as_ref().is_none_or(|(folders, files)| *folders != self.session.recent || *files != self.session.recent_files) {
            let jump = (self.session.recent.clone(), self.session.recent_files.clone());
            if std::env::var_os("HALO_COMMANDS").is_none() && !cfg!(test) {
                crate::jumplist::update(jump.0.clone(), jump.1.clone());
            }
            self.jump = Some(jump);
        }
        let window = ui.max_rect();
        if crate::shell_integration::take_finished() {
            self.git.refresh(&ctx);
            self.explorer.rescan(&ctx);
        }
        if self.git.poll() {
            self.explorer.rescan(&ctx);
            self.editors.reload_clean();
            self.editors.refresh_blame();
            self.timeline.reload();
            self.editors.reload_histories();
        }
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        self.git.watch((!minimized).then_some(std::time::Duration::from_secs(if self.focused { 1 } else { 3 })), &ctx);
        if self.git.take_outside() {
            self.explorer.rescan(&ctx);
        }
        if self.editors.watch_disk(&ctx) {
            self.git.refresh(&ctx);
        }
        if self.session.workspace.is_multi() {
            let active = self.editors.active_path();
            self.git.follow(active.as_deref(), &ctx);
        }
        self.tasks.poll(&mut self.bottom, &ctx);
        self.saved_files(&ctx);
        self.ai.watch(&self.settings, self.session.folder.as_deref(), &ctx, &mut self.cmds);
        if self.editors.history.changed() {
            self.timeline.reload();
            self.editors.reload_histories();
        }
        self.poll_compare(&ctx);
        self.poll_github(&ctx);
        if self.startup.is_none() {
            self.poll_ipc(&ctx);
        }
        self.poll_imports();
        if self.accounts.poll() {
            self.git.refresh_prs();
        }
        self.cmds.extend(self.git.take_trashed().into_iter().map(|path| Command::PathChanged(path, None)));
        for (title, text) in self.git.take_texts() {
            self.editors.open_text(&title, &text, Some(std::path::Path::new("changes.diff")));
        }
        if self.editors.take_saved() {
            self.after_save(&ctx);
        }
        if let Some(file) = self.counted.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.counted = None;
            self.editors.open(&file);
            self.cmds.push(Command::MarkdownPreview);
        }
        if let Some(result) = self.update.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.update = None;
            match result {
                Ok(version) => (self.updated, self.search.update_ready) = (Some(version), true),
                Err(error) => ui::notify(format!("Halo could not update itself: {error}")),
            }
        }
        self.handle_window_events(&ctx);
        self.back_up_edits(&ctx);
        let dark = ctx.system_theme() == Some(egui::Theme::Dark);
        if self.icon_dark != Some(dark) {
            self.icon_dark = Some(dark);
            let rgba = ui::logo_image(128, dark).pixels.iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
            ctx.send_viewport_cmd(ViewportCommand::Icon(Some(std::sync::Arc::new(egui::IconData { rgba, width: 128, height: 128 }))));
        }
        command::set_context(self.when_keys(&ctx));
        self.cast.frame(&ctx, &self.theme);
        if crate::a11y::frame(&ctx, self.editors.lsp.counts()) {
            self.apply_settings(&ctx);
        }
        crate::a11y::watch("tests", self.testing.status().map(|s| s.1).unwrap_or_default().split(" (").next().unwrap_or_default());
        self.page.find_key(&ctx);
        if self.session.layout.zen.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            let now = ctx.input(|i| i.time);
            self.last_escape = if now - self.last_escape < 0.5 { f64::NEG_INFINITY } else { now };
            if self.last_escape == f64::NEG_INFINITY {
                self.cmds.push(Command::ToggleZenMode);
            }
        }
        if !self.page.keys.recording() {
            self.global_shortcuts(&ctx);
        }
        self.macros.frame(&ctx, &mut self.cmds);
        self.python_frame(&ctx);
        let delay = self.settings.auto_save_delay as f64 / 1000.0;
        let focus = (self.editors.has_focus() && self.focused, self.focused);
        let now = ctx.input(|i| i.time);
        let save = auto_save(&self.settings.auto_save, || self.editors.auto_save_due(now, delay), self.auto_save_focus, focus);
        self.auto_save_focus = focus;
        if save && self.editors.any_dirty() {
            self.editors.auto_save(&self.settings, &ctx);
            self.git.refresh(&ctx);
        } else if self.settings.auto_save == "afterDelay" && self.editors.auto_save_waits() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(delay.max(0.05)));
        }

        let overlay = egui::Popup::is_any_open(&ctx) || ctx.memory(|m| m.top_modal_layer().is_some()) || self.search.is_open();
        crate::notifications::show(&ctx, &self.theme, &mut self.cmds);
        if self.run_form.as_mut().is_some_and(|form| form.ui(ui)) {
            self.run_form = None;
        }
        self.titlebar(ui);
        if self.session.layout.zen.is_none() {
            crate::a11y::region(&ctx, Some(crate::a11y::Region::Status));
            self.statusbar(ui);
            crate::a11y::region(&ctx, None);
        }
        self.workbench(ui);
        crate::a11y::region(&ctx, None);
        self.floating(&ctx);
        self.debug_frame(&ctx, window.top() + 44.0);
        self.testing_frame(&ctx);
        self.installs_frame();
        if self.find.replacing() {
            self.find.replace_step(std::time::Duration::from_millis(8), &self.session.workspace.prefixed(), &mut self.editors, &mut self.cmds, &ctx);
        }
        self.database_frame(&ctx);
        self.docker_frame(&ctx);
        self.remote_frame(&ctx);
        self.devcontainer_frame(&ctx);
        self.live_share_frame(&ctx);
        self.dialogs(&ctx);
        if std::mem::take(&mut self.editors.escaped) && !overlay && self.showing(View::Explorer)
            && let Some(path) = self.editors.active_path()
            && self.explorer.focus_file(&path)
        {
            ctx.request_repaint();
        }
        crate::a11y::help_ui(&ctx, &self.theme);

        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false));
        if !maximized && !cfg!(target_os = "macos") {
            ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::new("window_border"))).rect_stroke(
                window,
                CornerRadius::ZERO,
                Stroke::new(1.0, self.theme.border),
                StrokeKind::Inside,
            );
            resize_edges(&ctx, window);
        }

        if let Some((start, color)) = self.theme_fade {
            let t = if crate::a11y::reduced() { 1.0 } else { ((ctx.input(|i| i.time) - start) / 0.3) as f32 };
            if t < 1.0 {
                let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::new("theme_fade")));
                painter.rect_filled(window, CornerRadius::ZERO, ui::with_alpha(color, (1.0 - t).powi(2)));
                ctx.request_repaint();
            } else {
                self.theme_fade = None;
            }
        }

        if self.ai.has_focus() {
            self.zone = Zone::Ai;
        } else if self.bottom.has_focus() {
            self.zone = Zone::Terminal;
        } else if self.editors.has_focus() {
            self.zone = Zone::Editor;
        } else if self.explorer.has_focus() {
            self.zone = Zone::Explorer;
        } else if self.zone == Zone::Ai {
            self.zone = Zone::Editor;
        }

        self.macros.commands(&self.cmds);
        for cmd in std::mem::take(&mut self.cmds) {
            self.dispatch(cmd, &ctx);
        }
        self.macros.derived(self.cmds.len());
        if self.fullscreen != Some(self.session.layout.fullscreen) {
            self.fullscreen = Some(self.session.layout.fullscreen);
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.session.layout.fullscreen));
        }
    }
}

fn auto_save(mode: &str, due: impl FnOnce() -> bool, was: (bool, bool), now: (bool, bool)) -> bool {
    match mode {
        "afterDelay" => due(),
        "onFocusChange" => was.0 && !now.0,
        "onWindowChange" => was.1 && !now.1,
        _ => false,
    }
}

pub(crate) fn offer_workspace(file: &std::path::Path) {
    let text = format!("{} is a workspace file. Open the workspace?", file.file_name().unwrap_or_default().to_string_lossy());
    ui::notify_with(crate::notifications::Severity::Info, text, vec![("Open Workspace".into(), Command::OpenWorkspace(file.to_path_buf()))]);
}

fn open_recent(path: &std::path::Path) -> Command {
    match crate::workspace::is_workspace_file(path) {
        true => Command::OpenWorkspace(path.to_path_buf()),
        false => Command::OpenPath(path.to_path_buf()),
    }
}

pub(crate) fn strip_unc(path: PathBuf) -> PathBuf {
    match path.to_str().map(|s| (s.strip_prefix(r"\\?\UNC\"), s.strip_prefix(r"\\?\"))) {
        Some((Some(share), _)) => PathBuf::from(format!(r"\\{share}")),
        Some((_, Some(rest))) => PathBuf::from(rest),
        _ => path,
    }
}

pub fn note(ui: &mut Ui, theme: &Theme, text: &str) {
    Frame::new().inner_margin(egui::Margin::symmetric(14, 5)).show(ui, |ui| {
        ui.add(egui::Label::new(RichText::new(text).size(ui::NOTE).color(theme.text_dim)).truncate());
    });
}

fn outline_order(symbols: &[lsp::Symbol], sort: u8) -> Vec<usize> {
    let key = |i: usize| {
        let s = &symbols[i];
        match sort {
            1 => (0, s.name.to_lowercase(), i),
            2 => (s.kind, s.name.to_lowercase(), i),
            _ => (0, String::new(), i),
        }
    };
    let mut stack = vec![];
    let paths: Vec<Vec<_>> = symbols
        .iter()
        .enumerate()
        .map(|(i, s)| {
            stack.truncate(s.depth);
            stack.push(i);
            stack.iter().map(|&j| key(j)).collect()
        })
        .collect();
    let mut order: Vec<usize> = (0..symbols.len()).collect();
    order.sort_by(|a, b| paths[*a].cmp(&paths[*b]));
    order
}

pub(crate) fn outline(
    ui: &mut Ui,
    theme: &Theme,
    symbols: Option<(&[lsp::Symbol], usize)>,
    active: bool,
    loading: bool,
    session: &mut Session,
    cmds: &mut Vec<Command>,
) {
    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
    let rect = ui::section(ui, theme, "OUTLINE", &mut session.outline).on_hover_text("Symbols of the active file, from its language server").rect;
    if session.outline {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_center_size(pos2(rect.right() - 14.0, rect.center().y), vec2(20.0, 20.0))));
        child.spacing_mut().button_padding = vec2(3.0, 2.0);
        child
            .menu_button(RichText::new(ui::icons::SORT_ASCENDING).size(ui::BODY).color(theme.text_dim), |ui| {
                ui.set_min_width(160.0);
                ui::menu_pad(ui);
                for (value, label) in [(0, "Sort By: Position"), (1, "Sort By: Name"), (2, "Sort By: Kind")] {
                    if ui.radio(session.outline_sort == value, label).clicked() {
                        session.outline_sort = value;
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text("Sort Outline");
    }
    if loading {
        ui::spinner(ui, pos2(rect.right() - 36.0, rect.center().y), 5.0, theme.text_dim);
    }
    if ui.available_height() < 1.0 {
        return;
    }
    let Some((symbols, line)) = symbols else {
        return match (active, loading) {
            (false, _) => note(ui, theme, "No active editor."),
            (true, true) => ui::skeleton(ui, theme, 4),
            _ => note(ui, theme, "No symbols found in this file."),
        };
    };
    let current = symbols.iter().rposition(|s| s.line <= line && line <= s.end_line);
    let order = outline_order(symbols, session.outline_sort);
    let followed = Id::new("outline_followed");
    let seen = current.map(|c| (c, symbols.len()));
    let reveal = current.filter(|_| ui.data(|d| d.get_temp(followed)) != seen);
    ui.data_mut(|d| d.insert_temp(followed, seen));
    ScrollArea::vertical().id_salt("outline").auto_shrink(false).show_rows(ui, 22.0, symbols.len(), |ui, range| {
        if let Some(row) = reveal.and_then(|c| order.iter().position(|&i| i == c)) {
            let top = ui.cursor().top() + (row as f32 - range.start as f32) * 22.0;
            ui.scroll_to_rect(egui::Rect::from_min_size(pos2(ui.cursor().left(), top), vec2(1.0, 22.0)), None);
        }
        for (index, symbol) in order[range.clone()].iter().map(|&i| (i, &symbols[i])) {
            let (r, row) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
            ui::row_bg(ui, theme, r, row.id, row.hovered(), current == Some(index));
            ui::tree_item(ui, &row, &symbol.name, current == Some(index), symbol.depth, None);
            let x = r.left() + 12.0 + symbol.depth as f32 * 12.0;
            ui.painter().with_clip_rect(r).text(pos2(x, r.center().y), Align2::LEFT_CENTER, lsp::symbol_icon(symbol.kind), FontId::proportional(ui::BODY), theme.accent);
            ui::fit(ui, pos2(x + 20.0, r.center().y), Align2::LEFT_CENTER, &symbol.name, FontId::proportional(ui::BODY), theme.text, r.right() - 12.0 - x - 20.0);
            if row.clicked() {
                cmds.push(Command::GoTo(symbol.line + 1, symbol.col + 1));
            }
        }
    });
}

fn resize_edges(ctx: &egui::Context, window: egui::Rect) {
    use egui::viewport::ResizeDirection as D;
    let Some(pos) = ctx.pointer_hover_pos() else { return };
    let margin = 5.0;
    let left = pos.x <= window.left() + margin;
    let right = pos.x >= window.right() - margin;
    let top = pos.y <= window.top() + margin;
    let bottom = pos.y >= window.bottom() - margin;
    let (direction, cursor) = match (left, right, top, bottom) {
        (true, _, true, _) => (D::NorthWest, CursorIcon::ResizeNorthWest),
        (_, true, true, _) => (D::NorthEast, CursorIcon::ResizeNorthEast),
        (true, _, _, true) => (D::SouthWest, CursorIcon::ResizeSouthWest),
        (_, true, _, true) => (D::SouthEast, CursorIcon::ResizeSouthEast),
        (true, ..) => (D::West, CursorIcon::ResizeWest),
        (_, true, ..) => (D::East, CursorIcon::ResizeEast),
        (_, _, true, _) => (D::North, CursorIcon::ResizeNorth),
        (_, _, _, true) => (D::South, CursorIcon::ResizeSouth),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

#[cfg(test)]
mod tests {
    #[derive(Default)]
    struct Saved(std::collections::HashMap<String, String>);

    impl eframe::Storage for Saved {
        fn get_string(&self, key: &str) -> Option<String> { self.0.get(key).cloned() }
        fn set_string(&mut self, key: &str, value: String) { self.0.insert(key.into(), value); }
        fn remove_string(&mut self, key: &str) { self.0.remove(key); }
        fn flush(&mut self) {}
    }

    #[test]
    fn a_half_finished_scroll_is_not_saved_for_the_next_start() {
        use eframe::{Storage, egui};
        let ctx = egui::Context::default();
        for frame in 0..3 {
            let input = egui::RawInput { time: Some(100.0 + frame as f64 * 0.01), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                egui::ScrollArea::vertical().max_height(50.0).show(ui, |ui| {
                    ui.allocate_space(egui::vec2(10.0, 5000.0));
                    let last = ui.label("last");
                    if frame == 1 { last.scroll_to_me(None); }
                });
            });
            out.textures_delta.clear();
        }
        let mut storage = Saved::default();
        ctx.memory(|m| eframe::set_value(&mut storage, super::EGUI_MEMORY, m));
        let text = storage.get_string(super::EGUI_MEMORY).unwrap();
        assert!(text.contains(super::SCROLLING), "egui names its saved scroll animation differently now");
        storage.set_string(super::EGUI_MEMORY, super::settled(&text));
        assert!(!storage.get_string(super::EGUI_MEMORY).unwrap().contains("animation_time_span"));
        assert!(eframe::get_value::<egui::Memory>(&storage, super::EGUI_MEMORY).is_some());
    }

    #[test]
    fn sorts_outline_siblings_inside_their_parents() {
        let symbol = |name: &str, kind, depth| crate::lsp::Symbol { name: name.into(), kind, line: 0, col: 0, end_line: 0, depth, container: String::new(), path: None };
        let symbols = [symbol("Zed", 23, 0), symbol("run", 6, 1), symbol("Alpha", 8, 1), symbol("beta", 12, 0), symbol("Ace", 5, 0)];
        assert_eq!(super::outline_order(&symbols, 0), [0, 1, 2, 3, 4]);
        assert_eq!(super::outline_order(&symbols, 1), [4, 3, 0, 2, 1]);
        assert_eq!(super::outline_order(&symbols, 2), [4, 3, 0, 1, 2]);
    }

    #[test]
    fn auto_save_follows_the_mode() {
        let save = |mode: &str, was, now| super::auto_save(mode, || true, was, now);
        assert!(save("afterDelay", (true, true), (true, true)));
        assert!(!super::auto_save("afterDelay", || false, (true, true), (true, true)));
        assert!(save("onFocusChange", (true, true), (false, true)) && save("onFocusChange", (true, true), (false, false)));
        assert!(!save("onFocusChange", (false, true), (false, true)) && !save("onFocusChange", (true, true), (true, true)));
        assert!(save("onWindowChange", (true, true), (true, false)) && !save("onWindowChange", (true, true), (false, true)));
        assert!(!save("off", (true, true), (false, false)));
    }

    #[test]
    fn startup_restore_waits_for_the_window_and_keeps_the_session() {
        use eframe::egui::{self, Rect, pos2, vec2};
        let files = vec![std::path::PathBuf::from("a.txt"), std::path::PathBuf::from("b.txt")];
        let ctx = egui::Context::default();
        let session = crate::settings::Session { files: files.clone(), ..Default::default() };
        let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), session);
        let (tx, loaded) = std::sync::mpsc::channel();
        let cmds = vec![crate::command::Command::ToggleAi];
        app.startup = Some(super::Startup { arg: None, restore: true, args: Default::default(), cmds, tabs: true, loaded });
        let run = |app: &mut super::Halo| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
        };
        (0..3).for_each(|_| run(&mut app));
        assert!(app.startup.is_some(), "still loading in the background");
        drop(tx);
        app.reveal_at = Some(u64::MAX);
        (0..3).for_each(|_| run(&mut app));
        assert!(app.startup.is_some() && app.editors.is_empty() && !app.session.ai, "loaded but the window is not shown yet");
        app.save_session();
        assert_eq!(app.session.files, files);
        assert_eq!(app.session.grid, None);
    }

    #[test]
    fn switching_and_restarting_restores_each_folders_editors_and_explorer() {
        use crate::settings::{Session, Settings};
        use eframe::egui;
        let base = std::env::temp_dir().join(format!("halo-folder-state-{}", std::process::id()));
        let a = base.join("a");
        let b = base.join("b");
        let nested = a.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let [first, second, other] = [a.join("first.txt"), nested.join("second.txt"), b.join("other.txt")];
        for path in [&first, &second, &other] { std::fs::write(path, "hello").unwrap(); }

        let ctx = egui::Context::default();
        let mut app = super::Halo::build(&ctx, Settings::default(), Session::default());
        app.set_folder(Some(a.clone()), &ctx);
        app.editors.restore_pins(&[(0, first.clone())]);
        app.editors.open_kept(&second);
        app.editors.open_kept(&first);
        let tree = serde_json::from_value(serde_json::json!({
            "expanded": [&nested], "flipped": [], "cursor": &second, "collapsed": false, "open_editors": false
        })).unwrap();
        app.explorer.restore_tree(&tree, Some(first.clone()));
        app.set_folder(Some(b.clone()), &ctx);
        assert!(app.editors.is_empty());
        app.editors.open_kept(&other);
        app.set_folder(Some(a.clone()), &ctx);
        assert_eq!(app.editors.open_paths(), [first.clone(), second.clone()]);
        assert_eq!(app.editors.active_path(), Some(first.clone()));
        assert_eq!(app.editors.pinned_paths(), [(0, first.clone())]);
        assert_eq!(serde_json::to_value(app.explorer.tree_state()).unwrap(), serde_json::to_value(&tree).unwrap());

        app.set_folder(Some(b), &ctx);
        assert_eq!(app.editors.open_paths(), [other]);
        app.save_session();
        let saved = serde_json::to_vec(&app.session).unwrap();
        drop(app);
        for restore in [true, false] {
            let mut restarted = super::Halo::build(&ctx, Settings::default(), serde_json::from_slice(&saved).unwrap());
            assert_eq!(restarted.startup_active(Some(&a), restore), Some(first.clone()), "the folder argument warms the grammar of its active tab");
            let (_, loaded) = std::sync::mpsc::channel();
            restarted.finish_startup(super::Startup { arg: Some(a.clone()), restore, args: Default::default(), cmds: vec![], tabs: true, loaded }, &ctx);
            assert_eq!(restarted.editors.active_path(), Some(first.clone()));
            assert_eq!(restarted.editors.open_paths(), [first.clone(), second.clone()]);
            assert_eq!(restarted.editors.pinned_paths(), [(0, first.clone())]);
            assert_eq!(serde_json::to_value(restarted.explorer.tree_state()).unwrap(), serde_json::to_value(&tree).unwrap());
        }
        let mut session: Session = serde_json::from_slice(&saved).unwrap();
        (session.folder, session.workspace) = (Some(a.clone()), crate::workspace::Workspace::single(a.clone()));
        let plain = super::Halo::build(&ctx, Settings::default(), session);
        assert_eq!(plain.startup_active(None, true), plain.startup_active(Some(&a), true));
        for _ in 0..100 {
            if std::fs::remove_dir_all(&base).is_ok() { return; }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn a_start_with_a_file_keeps_the_last_folders_layout() {
        use crate::settings::{Session, Settings};
        let base = std::env::temp_dir().join(format!("halo-file-start-{}", std::process::id()));
        let (folder, nested) = (base.join("a"), base.join("a").join("nested"));
        std::fs::create_dir_all(&nested).unwrap();
        let [first, second, loose] = [folder.join("first.txt"), nested.join("second.txt"), base.join("loose.txt")];
        for path in [&first, &second, &loose] { std::fs::write(path, "hello").unwrap(); }
        let ctx = eframe::egui::Context::default();
        let mut app = super::Halo::build(&ctx, Settings::default(), Session::default());
        app.set_folder(Some(folder.clone()), &ctx);
        app.editors.open_kept(&first);
        app.editors.open_kept(&second);
        let tree = serde_json::from_value(serde_json::json!({
            "expanded": [&nested], "flipped": [], "cursor": &second, "collapsed": false, "open_editors": false
        })).unwrap();
        app.explorer.restore_tree(&tree, Some(second.clone()));
        app.save_session();
        let mut restarted = super::Halo::build(&ctx, Settings::default(), serde_json::from_slice(&serde_json::to_vec(&app.session).unwrap()).unwrap());
        let (_, loaded) = std::sync::mpsc::channel();
        let args = crate::cli::Args { paths: vec![crate::cli::Target { path: loose.clone(), line: None, column: None }], ..Default::default() };
        restarted.finish_startup(super::Startup { arg: None, restore: true, args, cmds: vec![], tabs: true, loaded }, &ctx);
        assert_eq!(restarted.editors.active_path(), Some(loose.clone()));
        restarted.save_session();
        let mut open = restarted.editors.open_paths();
        open.sort();
        assert_eq!(open, [first, second, loose]);
        assert_eq!(serde_json::to_value(&restarted.session.folder_states[&folder].tree).unwrap()["expanded"], serde_json::json!([&nested]));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn unsaved_text_is_backed_up_when_typing_stops() {
        use crate::settings::{Session, Settings};
        use eframe::egui;
        let ctx = egui::Context::default();
        let mut app = super::Halo::build(&ctx, Settings::default(), Session::default());
        let run = |app: &mut super::Halo| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)));
            ctx.run_ui(egui::RawInput { screen_rect, focused: true, ..Default::default() }, |ui| app.frame(ui)).textures_delta.clear();
        };
        let wait = |app: &mut super::Halo, count: usize| {
            for _ in 0..100 {
                run(app);
                if app.session.backups.len() == count {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            false
        };
        app.editors.exec(&crate::command::Command::NewFile, &app.settings.clone(), &ctx);
        app.editors.exec(&crate::command::Command::PasteText("words".into()), &app.settings.clone(), &ctx);
        run(&mut app);
        assert!(app.session.backups.is_empty());
        assert!(wait(&mut app, 1));
        assert_eq!(std::fs::read_to_string(&app.session.backups[0].file).unwrap(), "words");
        app.editors.exec(&crate::command::Command::Undo, &app.settings.clone(), &ctx);
        assert!(wait(&mut app, 0));
    }

    #[test]
    fn losing_focus_saves_the_layout_and_an_idle_window_does_not_renew_it() {
        use crate::settings::{Session, Settings};
        use eframe::egui;
        let dir = std::env::temp_dir().join(format!("halo-idle-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "hello").unwrap();
        let ctx = egui::Context::default();
        let mut app = super::Halo::build(&ctx, Settings::default(), Session::default());
        app.set_folder(Some(dir.clone()), &ctx);
        app.editors.open_kept(&file);
        let run = |app: &mut super::Halo, focused: bool| {
            let mut input = egui::RawInput { focused, ..Default::default() };
            input.viewports.entry(egui::ViewportId::ROOT).or_default().focused = Some(focused);
            ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
        };
        run(&mut app, true);
        assert!(!app.session.folder_states.contains_key(&dir));
        run(&mut app, false);
        let saved = app.session.folder_states[&dir].clone();
        assert!(serde_json::to_string(&saved.grid).unwrap().contains("a.txt"));
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.save_session();
        assert_eq!(app.session.folder_states[&dir].used, saved.used);
        app.editors.open_kept(&dir.join("b.txt"));
        app.save_session();
        assert!(app.session.folder_states[&dir].used > saved.used);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn headless_quick_explorer_clicks_reuse_one_preview_tab() {
        use eframe::egui::{self, Event, Id, PointerButton, Rect, pos2, vec2};
        let dir = std::env::temp_dir().join(format!("halo-quick-clicks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(dir.join(name), name).unwrap();
        }
        let ctx = egui::Context::default();
        let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
        let mut time = 0.0;
        let mut run = |app: &mut super::Halo, events: Vec<Event>| {
            time += 0.05;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), time: Some(time), events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.frame(ui));
            out.textures_delta.clear();
        };
        app.set_folder(Some(dir.clone()), &ctx);
        for _ in 0..40 {
            run(&mut app, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        for name in ["a.txt", "b.txt", "c.txt"] {
            let pos = ctx.read_response(Id::new(("explorer_row", dir.join(name)))).unwrap().rect.center();
            let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
            run(&mut app, vec![Event::PointerMoved(pos), button(true)]);
            run(&mut app, vec![button(false)]);
        }
        assert_eq!(app.editors.active_path(), Some(dir.join("c.txt")));
        assert_eq!(app.editors.open_paths(), Vec::<std::path::PathBuf>::new());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn headless_file_history_steps_with_the_arrow_keys_and_the_slider() {
        use crate::command::Command;
        use eframe::egui::{self, Event, Id, Key, PointerButton, Rect, pos2, vec2};
        let dir = std::env::temp_dir().join(format!("halo-history-steps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        let git = |args: &[&str]| {
            let mut all = vec!["-c", "user.name=a", "-c", "user.email=a@b.c", "-c", "commit.gpgsign=false"];
            all.extend(args);
            crate::git::command("git", &dir, &all).unwrap()
        };
        git(&["init", "-q"]);
        for n in 0..6 {
            std::fs::write(&file, format!("one\n{n}\n")).unwrap();
            git(&["add", "."]);
            git(&["commit", "-q", "-m", &format!("Step {n}")]);
        }
        let ctx = egui::Context::default();
        let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
        let mut time = 0.0;
        let mut run = |app: &mut super::Halo, events: Vec<Event>| {
            time += 0.05;
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), time: Some(time), events, focused: true, ..Default::default() };
            ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
        };
        app.set_folder(Some(dir.clone()), &ctx);
        app.editors.open_kept(&file);
        for _ in 0..20 {
            run(&mut app, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        app.dispatch(Command::OpenFileHistory, &ctx);
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while app.editors.history_step().is_none() {
            assert!(std::time::Instant::now() < limit);
            run(&mut app, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let (doc, at, count) = app.editors.history_step().unwrap();
        assert_eq!((at, count), (5, 6));
        run(&mut app, vec![]);
        run(&mut app, vec![]);
        let key = |key| [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }).to_vec();
        run(&mut app, key(Key::ArrowLeft));
        run(&mut app, vec![]);
        assert_eq!(app.editors.history_step(), Some((doc, 4, 6)));
        let body = ctx.read_response(Id::new(("file_history", 0usize, doc))).unwrap().rect;
        let y = body.top() - 50.0;
        let button = |x, pressed| Event::PointerButton { pos: pos2(x, y), button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let (from, to) = (body.left() + 60.0, body.center().x);
        run(&mut app, vec![Event::PointerMoved(pos2(from, y))]);
        run(&mut app, vec![button(from, true)]);
        run(&mut app, vec![]);
        assert_eq!(app.editors.history_step(), Some((doc, 0, 6)));
        run(&mut app, vec![Event::PointerMoved(pos2(to, y))]);
        run(&mut app, vec![button(to, false)]);
        run(&mut app, vec![]);
        let dragged = app.editors.history_step().unwrap().1;
        assert!((2..=3).contains(&dragged), "{dragged}");
        run(&mut app, key(Key::ArrowRight));
        run(&mut app, vec![]);
        assert_eq!(app.editors.history_step(), Some((doc, dragged + 1, 6)));
        let (x, y) = (body.right() - 49.0, body.top() - 20.0);
        let click = |pressed| Event::PointerButton { pos: pos2(x, y), button: PointerButton::Primary, pressed, modifiers: Default::default() };
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !app.editors.has_title(") ↔ a.txt") {
            assert!(std::time::Instant::now() < limit);
            run(&mut app, vec![Event::PointerMoved(pos2(x, y))]);
            run(&mut app, vec![click(true)]);
            run(&mut app, vec![click(false)]);
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn headless_escape_in_the_editor_moves_focus_to_the_file_in_the_explorer() {
        use crate::command::Command;
        use eframe::egui::{self, Event, Key, Rect, pos2, vec2};
        let dir = std::env::temp_dir().join(format!("halo-escape-explorer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
        let ctx = egui::Context::default();
        let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
        let time = std::cell::Cell::new(0.0);
        let run = |app: &mut super::Halo, events: Vec<Event>| {
            time.set(time.get() + 0.05);
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 900.0))), time: Some(time.get()), events, focused: true, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.frame(ui));
            out.textures_delta.clear();
        };
        let escape = || vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        app.set_folder(Some(dir.clone()), &ctx);
        app.editors.open_kept(&file);
        for _ in 0..20 {
            run(&mut app, vec![]);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let focus_editor = |app: &mut super::Halo, cmd: Option<Command>| {
            app.editors.focus();
            run(app, vec![]);
            run(app, vec![]);
            if let Some(cmd) = &cmd {
                app.editors.exec(cmd, &app.settings, &ctx);
            }
            assert!(app.editors.has_focus() && !app.explorer.has_focus(), "{cmd:?} {} {}", app.editors.has_focus(), app.explorer.has_focus());
        };
        for cmd in [Command::SelectAll, Command::AddCursorAbove] {
            focus_editor(&mut app, Some(cmd));
            run(&mut app, escape());
            run(&mut app, vec![]);
            assert!(app.editors.has_focus() && !app.explorer.has_focus());
            run(&mut app, escape());
            run(&mut app, vec![]);
            run(&mut app, vec![]);
            assert!(app.explorer.has_focus() && !app.editors.has_focus());
            assert_eq!(serde_json::to_value(app.explorer.tree_state()).unwrap()["cursor"], serde_json::json!(&file));
        }
        focus_editor(&mut app, None);
        app.session.sidebar = false;
        run(&mut app, vec![]);
        run(&mut app, escape());
        run(&mut app, vec![]);
        run(&mut app, vec![]);
        assert!(app.editors.has_focus() && !app.explorer.has_focus());
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn zoom_commands_are_kept_in_the_settings() {
        use crate::command::Command;
        let ctx = eframe::egui::Context::default();
        let mut app = super::Halo::build(&ctx, crate::settings::Settings::load(), crate::settings::Session::default());
        for (cmd, level) in [(Command::ZoomIn, 0.5), (Command::ZoomIn, 1.0), (Command::ZoomOut, 0.5), (Command::ZoomReset, 0.0)] {
            app.dispatch(cmd, &ctx);
            assert_eq!(app.settings.zoom_level, level);
            let mut out = ctx.run_ui(Default::default(), |_| {});
            out.textures_delta.clear();
            assert!((ctx.zoom_factor() - 1.2f32.powf(level)).abs() < 0.001, "{}", ctx.zoom_factor());
        }
    }

    #[test]
    fn find_in_folder_fills_the_include_box_and_reveal_selects_the_active_file() {
        use crate::command::Command;
        use crate::workbench::View;
        let dir = std::env::temp_dir().join(format!("halo-find-in-folder-{}", std::process::id()));
        let file = dir.join("sub").join("deep").join("a.txt");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "one\n").unwrap();
        let ctx = eframe::egui::Context::default();
        let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
        app.set_folder(Some(dir.clone()), &ctx);
        app.dispatch(Command::FindInFolder(Some(dir.join("sub").join("deep"))), &ctx);
        assert_eq!(app.find.include(), "./sub/deep");
        assert!(app.showing(View::Search));
        app.dispatch(Command::FindInFolder(Some(dir.clone())), &ctx);
        assert_eq!(app.find.include(), "");
        app.editors.open_kept(&file);
        app.dispatch(Command::RevealActiveFile, &ctx);
        assert!(app.showing(View::Explorer));
        assert_eq!(serde_json::to_value(app.explorer.tree_state()).unwrap()["cursor"], serde_json::json!(&file));
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quick_open_prefixes_list_editors_terminals_tasks_launch_configs_and_views() {
        use crate::command::Command;
        let dir = std::env::temp_dir().join(format!("halo-quick-open-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        std::fs::write(dir.join(".vscode").join("tasks.json"), r#"{"version":"2.0.0","tasks":[{"label":"build it","type":"shell","command":"echo hi"}]}"#).unwrap();
        std::fs::write(dir.join(".vscode").join("launch.json"), r#"{"version":"0.2.0","configurations":[{"name":"Run Main","type":"node","request":"launch","program":"main.js"}]}"#).unwrap();
        for name in ["a.txt", "b.txt"] {
            std::fs::write(dir.join(name), "x\n").unwrap();
        }
        let ctx = eframe::egui::Context::default();
        let mut app = super::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
        app.set_folder(Some(dir.clone()), &ctx);
        app.editors.open_kept(&dir.join("a.txt"));
        app.editors.open_kept(&dir.join("b.txt"));
        let labels = |items: Vec<crate::search::Choice>| items.into_iter().map(|(label, _, cmd)| (label, cmd)).collect::<Vec<_>>();
        let editors = labels(app.quick_open_source("edt ", &ctx));
        assert_eq!(editors.iter().map(|e| e.0.as_str()).collect::<Vec<_>>(), ["a.txt", "b.txt"]);
        assert_eq!(editors[1].1, Command::ShowTab(0, 1));
        assert_eq!(labels(app.quick_open_source("term ", &ctx)), [("Create New Terminal".to_owned(), Command::NewTerminal)]);
        assert_eq!(labels(app.quick_open_source("task ", &ctx)), [("build it".to_owned(), Command::RunTaskLabel("build it".into()))]);
        assert_eq!(labels(app.quick_open_source("debug ", &ctx)), [("Run Main".to_owned(), Command::StartDebuggingWith("Run Main".into()))]);
        let views = labels(app.quick_open_source("view ", &ctx));
        assert!(views.contains(&("Explorer".to_owned(), Command::ShowView(crate::workbench::View::Explorer))));
        assert_eq!(views.len(), crate::workbench::ALL.len());
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
