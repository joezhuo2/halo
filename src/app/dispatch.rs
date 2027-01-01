use super::*;

impl Halo {
    pub(crate) fn dispatch(&mut self, cmd: Command, ctx: &egui::Context) {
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
            ReopenClosed if self.remote_closed() => {}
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
            RunFile | RunTask(_) if self.asks_trust(cwd.clone()) => {}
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
                                self.settings.run_command(&path, &shown, self.bottom.run_shell(&self.settings, cwd.as_deref())).unwrap_or_else(|| {
                                    Err(format!("No run command is set for {}. Add one under \"run\" in settings.json.", path.display()))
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
                if matches!(cmd, RunWithoutDebugging | StartDebuggingWith(_) | RestartDebugging) || (cmd == StartDebugging && !self.debug.paused()) {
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
                let items: Vec<_> = lines.into_iter().map(|line| (crate::terminal_suggest::one_line(&line), String::new(), RunCommandLine(line))).collect();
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
            RenameTerminal => {
                let first = self.zone != Zone::Terminal && self.editors.exec(&cmd, &self.settings, ctx);
                if !first && self.bottom.exec(&cmd, &self.settings, cwd.as_deref(), ctx) {
                    self.reveal(View::Terminal);
                } else if !first {
                    self.editors.exec(&cmd, &self.settings, ctx);
                }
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

    pub(super) fn after_save(&mut self, ctx: &egui::Context) {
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
                    if (binding.scope == Scope::Global || (chord && editor)) && binding.active(&keys) && !(editor && command::outranked(i, binding, &bindings, &keys)) && command::consume(i, &binding.shortcut) {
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

    pub(super) fn when_keys(&self, ctx: &egui::Context) -> serde_json::Map<String, serde_json::Value> {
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
}
