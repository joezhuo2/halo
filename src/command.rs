mod labels;
pub mod keys;
use crate::util::variant_id;
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
pub use keys::{Binding, Entry, Scope, all, bindings, consume, context, entries, key_text, outranked, path, reload, set_context, shortcut_text, write_defaults, write_entries};
pub(crate) use keys::{defaults, parse_key, store_entries};

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    NewFile,
    OpenFile,
    OpenFolder,
    OpenFolderIn(PathBuf),
    OpenRecent,
    OpenPath(PathBuf),
    OpenDiff(String, Vec<String>),
    OpenDiffIn(PathBuf, String, Vec<String>),
    CompareFile,
    CompareClipboard,
    CompareSaved,
    SelectForCompare,
    CompareWithSelected,
    SelectComparePath(PathBuf),
    ComparePath(PathBuf),
    CompareFolders,
    CompareFoldersAgain,
    ToggleInlineBlame,
    ShowLineHistory,
    OpenFileHistory,
    OpenLineChanges,
    OpenLineCommitOnRemote,
    OpenAllChanges,
    OpenProcessExplorer,
    OpenRemoteRepository,
    CopyPermalink(Option<PathBuf>),
    CopyFileLink(Option<PathBuf>),
    OpenFileOnGitHub(Option<PathBuf>),
    ShowChecks,
    CheckItem(usize),
    CheckRun(crate::github::CheckOp, usize, bool),
    OpenText(String, String, PathBuf),
    SetLanguage(String, String),
    RestoreSnapshot(PathBuf, PathBuf),
    Save,
    SaveAs,
    SaveAll,
    CloseEditor,
    CloseFolder,
    AddFolderToWorkspace,
    RemoveFolderFromWorkspace,
    RemoveWorkspaceFolder(PathBuf),
    AddWorkspaceFolder(PathBuf),
    MoveWorkspaceFolder(usize, usize),
    SaveWorkspaceAs,
    OpenWorkspaceFromFile,
    OpenWorkspace(PathBuf),
    CloseWorkspace,
    NewTerminalIn(PathBuf),
    OpenSettings,
    OpenSettingsJson,
    OpenKeybindings,
    CustomizeMenus,
    ConfigureWatchers,
    OpenSnippets,
    OpenUserDictionary,
    SwitchProfile,
    SwitchProfileTo(String),
    NewProfile,
    CreateProfile(String, bool),
    DeleteProfile,
    DeleteProfileNamed(String),
    RemoveProfile(String),
    SyncUpload,
    SyncDownload,
    StoreEditSession,
    ResumeEditSession,
    ManageWorkspaceTrust,
    SetFolderTrust(PathBuf, bool),
    ImportTheme,
    ImportVsCode,
    BrowseThemes,
    SelectTheme,
    ImportThemeFile(PathBuf),
    SetTheme(String),
    ImportIconTheme,
    BrowseIconThemes,
    SelectIconTheme,
    ImportIconThemeFile(PathBuf),
    SetIconTheme(String),
    Exit,

    Undo,
    Redo,
    UndoTree,
    UndoGoto(usize),
    Cut,
    Copy,
    Paste,
    Find,
    Replace,
    ToggleComment,
    RewrapComment,
    ToggleBlockComment,
    EmmetExpand,
    MoveLineUp,
    MoveLineDown,
    CopyLineUp,
    CopyLineDown,
    DeleteLine,
    JoinLines,
    InsertLineAbove,
    InsertLineBelow,
    SortLinesAscending,
    SortLinesDescending,
    RemoveDuplicateLines,
    ReverseLines,
    TransformToUppercase,
    TransformToLowercase,
    TransformToTitlecase,
    TransformToSnakecase,
    TransformToCamelcase,
    TransformToKebabcase,
    Fold,
    Unfold,
    FoldAll,
    UnfoldAll,
    FoldLevel(u8),
    FoldRecursively,
    UnfoldRecursively,
    FoldAllBlockComments,
    PasteFromHistory,
    PasteText(String),
    ToggleMacroRecording,
    PlayMacro,

    SelectAll,
    AddCursorAbove,
    AddCursorBelow,
    AddCursorsToLineEnds,
    SelectNextOccurrence,
    MoveSelectionToNextFindMatch,
    SelectAllOccurrences,
    CursorWordPartLeft,
    CursorWordPartRight,
    CursorWordPartLeftSelect,
    CursorWordPartRightSelect,
    DeleteWordPartLeft,
    DeleteWordPartRight,
    ExpandSelection,
    ShrinkSelection,
    SelectToBracket,
    CursorUndo,
    ToggleColumnSelection,
    CursorColumnSelectLeft,
    CursorColumnSelectRight,
    CursorColumnSelectUp,
    CursorColumnSelectDown,
    SelectParentNode,
    SelectFirstChildNode,
    SelectNextSiblingNode,
    SelectPrevSiblingNode,
    SelectToNextFunction,
    SelectToPrevFunction,
    SelectToNextClass,
    SelectToPrevClass,
    SelectToNextParameter,
    SelectToPrevParameter,
    SelectToNextComment,
    SelectToPrevComment,

    ShowExplorer,
    ShowSourceControl,
    ShowRunAndDebug,
    ShowTesting,
    ShowDatabase,
    Database(crate::database::Op),
    DatabaseAt(crate::database::Op, String),
    ShowDocker,
    Docker(crate::docker::Op),
    DockerOn(crate::docker::Op, crate::docker::Target),
    ShowRemote,
    Remote(crate::remote::Op),
    RemoteAt(crate::remote::Op, crate::remote::Node),
    DevContainer(crate::devcontainer::Op),
    ToggleSidebar,
    TogglePanel,
    ToggleAi,
    AgentChangesKeepAll,
    AgentChangesUndoAll,
    AgentChangesShow,
    AgentChangesResetBaseline,
    AiConfigureMcp,
    AiWriteMcpGemini,
    AiAddFileToChat,
    AiAddSelectionToChat,
    AiAddPathsToChat(Vec<PathBuf>),
    AiApplyCodeBlock,
    AiInsertCodeBlock,
    AiApplyCode(String),
    AiInsertCode(String),
    AiNewFile(String),
    AiNewWorktreeSession,
    AiMergeWorktree,
    AiRemoveWorktree,
    AiShowSession(u64),
    SplitEditor,
    SplitEditorDown,
    SplitEditorLeft,
    SplitEditorUp,
    LayoutSingle,
    LayoutTwoColumns,
    LayoutThreeColumns,
    LayoutTwoRows,
    LayoutThreeRows,
    LayoutGrid,
    LayoutTwoRowsRight,
    LayoutTwoColumnsBottom,
    ToggleMaximizeGroup,
    ToggleEditorGroupLock,
    ResetGroupSizes,
    FocusGroupLeft,
    FocusGroupRight,
    FocusGroupUp,
    FocusGroupDown,
    MoveEditorLeft,
    MoveEditorRight,
    MoveEditorUp,
    MoveEditorDown,
    CloseGroup,
    MoveEditorToNewWindow,
    CopyEditorToNewWindow,
    MoveEditorToMainWindow,
    NewWindow,
    OpenFolderInNewWindow,
    DuplicateWorkspace,
    ToggleMinimap,
    ToggleHideSecrets,
    ToggleElasticTabstops,
    ToggleSpellCheck,
    AddWordToDictionary,
    RemoveWordFromDictionary,
    NotebookRunCell,
    NotebookRunCellAndSelectNext,
    NotebookRunAll,
    NotebookRunAbove,
    NotebookRunCellAndBelow,
    NotebookInterrupt,
    NotebookRestart,
    NotebookRestartRunAll,
    NotebookClearCellOutputs,
    NotebookClearAllOutputs,
    NotebookInsertAbove,
    NotebookInsertBelow,
    NotebookDeleteCell,
    NotebookMoveCellUp,
    NotebookMoveCellDown,
    NotebookToCode,
    NotebookToMarkdown,
    NotebookSplitCell,
    NotebookMergeNext,
    NotebookSelectNext,
    NotebookSelectPrev,
    InteractiveShow,
    InteractiveRunCell,
    InteractiveRunAbove,
    InteractiveRunBelow,
    InteractiveRunCellAndAdvance,
    InteractiveExport,
    ToggleWordWrap,
    ToggleVimMode,
    ToggleTheme,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleFullScreen,
    ToggleZenMode,
    ToggleScreencastMode,
    ToggleCenteredLayout,
    ToggleSidebarPosition,
    ToggleSecondarySidebar,
    MovePanelLeft,
    MovePanelRight,
    MovePanelBottom,
    MovePanelTop,
    TogglePanelPosition,
    ToggleMaximizedPanel,
    AlignPanelCenter,
    AlignPanelJustify,
    AlignPanelLeft,
    AlignPanelRight,
    ActivityBarSide,
    ActivityBarTop,
    ActivityBarHidden,
    MoveView,
    MoveViewTo(crate::workbench::View),
    MoveViewToNewWindow,
    MoveViewBackToMain,
    DetachView(crate::workbench::View),
    AttachView(crate::workbench::View),
    MoveViewPlace(crate::workbench::View, crate::workbench::Place),
    ResetViewLocations,

    GoToFile,
    ShowCommands,
    FindInFiles,
    NewSearchEditor,
    OpenSearchEditor,
    RerunSearchEditorSearch,
    ToggleSearchEditorContextLines,
    ToggleSearchEditorCaseSensitive,
    ToggleSearchEditorWholeWord,
    ToggleSearchEditorRegex,
    GoToSymbol,
    GoToLine,
    GoToBracket,
    GoToNextFunction,
    GoToPrevFunction,
    GoToNextClass,
    GoToPrevClass,
    GoToNextParameter,
    GoToPrevParameter,
    GoToNextComment,
    GoToPrevComment,
    GoTo(usize, usize),
    GoToUtf16(usize, usize),
    NextEditor,
    PrevEditor,
    GoBack,
    GoForward,
    GoToLastEditLocation,
    MarkStyle(crate::editor::mark_style::Style),
    UnmarkStyle(crate::editor::mark_style::Style),
    UnmarkAll,
    UnmarkAtCursor,
    ToggleBookmark,
    LabelBookmark,
    NextBookmark,
    PrevBookmark,
    ListBookmarks,
    ClearBookmarks,
    GoToBookmark(PathBuf, usize),
    PinFileToHotkey,
    EditHotkeyFiles,
    OpenHotkeyFile(u8),
    JumpToVisible,
    ShowTodos,
    SetWindowColor,
    SetWindowColorTo(String),
    ZoomInEditor,
    ZoomOutEditor,
    ZoomResetEditor,
    SaveLayout,
    SwitchLayout,
    DeleteLayout,
    OpenLayout(String),
    RemoveLayout(String),
    ReopenClosed,
    KeepEditor,
    CloseEditorsToTheRight,
    CloseSavedEditors,
    CopyActivePath,
    CopyActiveRelativePath,
    RevealActiveFile,
    FindInFolder(Option<PathBuf>),
    CountLines(Option<PathBuf>),
    OpenInTerminal(Option<PathBuf>),
    ShowAllEditors,
    QuickOpenView,
    QuickOpenTerminal,
    SelectAndStartDebugging,
    FocusTerminal(u64),
    ShowView(crate::workbench::View),
    StartDebuggingWith(String),
    NextChange,
    PrevChange,
    ShowNextChange,
    ShowPrevChange,
    AccessibleDiffViewerNext,
    AccessibleDiffViewerPrev,
    ToggleInlineDiff,
    ToggleUnchangedRegions,
    ToggleIgnoreTrimWhitespace,
    MarkdownPreview,
    OpenInLogViewer,
    ReopenInHexEditor,
    ToggleTableView,
    MarkdownPreviewSide,
    MarkdownToggleBold,
    MarkdownToggleItalic,
    MarkdownToggleStrikethrough,
    MarkdownToggleCodeSpan,
    MarkdownFormatTable,
    MarkdownCreateToc,
    MarkdownUpdateToc,
    StageHunk,
    RevertHunk,
    UnstageHunk,
    StageSelectedRanges,
    CommitSelectedLines,
    RevertSelectedRanges,
    UnstageSelectedRanges,
    MergeOpen,
    OpenMerge(PathBuf),
    MergeAcceptIncoming,
    MergeAcceptCurrent,
    MergeAcceptBoth,
    MergeAcceptAllIncoming,
    MergeAcceptAllCurrent,
    MergeNextConflict,
    MergePrevConflict,
    MergeToggleBase,
    MergeComplete,
    ReviewPullRequest(u64),
    PickPullRequestReview,
    AddReviewComment,

    GoToDefinition,
    PeekDefinition,
    GoToDeclaration,
    GoToTypeDefinition,
    GoToImplementation,
    FindReferences,
    GoToWorkspaceSymbol,
    ShowCallHierarchy,
    ShowTypeHierarchy,
    ShowHover,
    ShowColorPicker,
    TriggerSuggest,
    TriggerParameterHints,
    TriggerInlineSuggestion,
    SuggestNextEdit,
    RenameSymbol,
    QuickFix,
    OrganizeImports,
    FixAll,
    FormatDocument,
    FormatSelection,
    InlineChat,
    ShowProblems,
    RestartLanguageServers,
    InstallLanguageServer,
    InstallServer(String, Option<PathBuf>),
    DeclineServer(String),
    ShowAssembly,
    SelectPythonInterpreter,
    SetPythonInterpreter(Option<PathBuf>),
    BrowsePythonInterpreter,

    NewTerminal,
    NewTerminalWith(String),
    SplitTerminal,
    KillTerminal,
    ScrollToPrevMark,
    ScrollToNextMark,
    RunRecentLine,
    RunCommandLine(String),
    CopyLastCommandOutput,
    RenameTerminal,
    ChangeTerminalColor,
    SetTerminalColor(Option<usize>),
    NewTerminalInEditor,
    MoveTerminalToEditor,
    MoveTerminalToPanel,
    ClearRestoredHistory,

    RunFile,
    RunTask(String),
    RunTaskPicker,
    RunBuildTask,
    RunTestTask,
    RerunLastTask,
    RestRequest,
    RestRerun,
    RestCancel,
    TerminateTask,
    ShowRunningTasks,
    ConfigureDefaultBuildTask,
    OpenTasksJson,
    RunTaskLabel(String),
    TerminateTaskLabel(String),
    RevealTask(String),
    SetDefaultBuild(String),
    StartDebugging,
    RunWithoutDebugging,
    StopDebugging,
    RestartDebugging,
    PauseDebugging,
    StepOver,
    StepInto,
    RunToCursor,
    JumpToCursor,
    StepOut,
    ToggleBreakpoint,
    EditBreakpoint,
    AddFunctionBreakpoint,
    BreakOnValueChange,
    RemoveAllBreakpoints,
    AddWatch,
    AddConfiguration,
    EditLaunchForm,
    EditTaskForm,
    RunForm(bool, Option<usize>),
    NewScratch,
    NewScratchAs(String),
    OpenScratch,
    ToggleOpenEditorsTree,
    OpenDisassembly,
    OpenMemory,
    OpenArrayView,
    OpenProfile,
    ClearProfile,
    AttachProcess(u32),
    RunAllTests,
    RunFailedTests,
    RunTestAtCursor,
    DebugTestAtCursor,
    RerunLastTestRun,
    CancelTestRun,
    RefreshTests,
    ShowTestOutput,
    RunAllTestsWithCoverage,
    ToggleCoverageDisplay,

    ShowOutput,
    ShowOutputChannels,
    ClearOutput,
    OpenOutputInEditor,
    SelectOutputChannel(String),
    ShowNotifications,
    ClearNotifications,
    ToggleDoNotDisturb,
    FocusNotification,
    FocusNextRegion,
    FocusPrevRegion,
    ToggleTabFocus,
    ShowAccessibilityHelp,
    AnnounceCursorPosition,
    ToggleScreenReaderMode,

    GitSync,
    Git(GitCommand),
    GitAt(GitCommand, String),
    RefreshExplorer,
    CutFiles,
    CopyFiles,
    PasteFiles,
    FilterExplorer,
    ToggleFileNesting,
    FocusOpenEditors,
    CloseAllEditors,
    ShowTab(usize, usize),
    CloseTab(usize, usize),
    PathChanged(PathBuf, Option<PathBuf>),
    About,
    InstallInPath,
    ConfirmInstallInPath,
    RestartToUpdate,
    ShowReleaseNotes,
    OpenWithLiveServer,
    OpenWithLiveServerAt(PathBuf),
    StopLiveServer,
    LiveShareStart,
    LiveShareStop,
    LiveShareJoin,
    LiveShareCopyCode,
    LiveShareFollow,
    LiveShareFollowId(u32),
    LiveShareRemove(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GitCommand {
    Amend,
    AmendMessage,
    UndoCommit,
    Merge,
    Rebase,
    Continue,
    Abort,
    Skip,
    CherryPick,
    BranchAt,
    Tags,
    CreateTag,
    DeleteTag,
    PushTag,
    PushTags,
    Remotes,
    AddRemote,
    RemoveRemote,
    RemoteUrl,
    Fetch,
    FetchPrune,
    FetchAll,
    Pull,
    Push,
    Clone,
    Init,
    Worktrees,
    AddWorktree,
    RemoveWorktree,
    OpenWorktree,
    Stash,
    ApplyStash,
    PopStash,
    DropStash,
    ShowStash,
    InteractiveRebase,
    Compare,
    GenerateMessage,
    Bisect,
    BisectGood,
    BisectBad,
    BisectSkip,
    BisectStop,
}

impl GitCommand {
    pub const ALL: &[Self] = &[
        Self::Amend, Self::AmendMessage, Self::UndoCommit, Self::Merge, Self::Rebase, Self::Continue,
        Self::Abort, Self::Skip, Self::CherryPick, Self::BranchAt, Self::Tags, Self::CreateTag,
        Self::DeleteTag, Self::PushTag, Self::PushTags, Self::Remotes, Self::AddRemote, Self::RemoveRemote,
        Self::RemoteUrl, Self::Fetch, Self::FetchPrune, Self::FetchAll, Self::Pull, Self::Push, Self::Clone,
        Self::Init, Self::Worktrees, Self::AddWorktree, Self::RemoveWorktree, Self::OpenWorktree,
        Self::Stash, Self::ApplyStash, Self::PopStash, Self::DropStash, Self::ShowStash, Self::GenerateMessage,
        Self::InteractiveRebase, Self::Compare, Self::Bisect, Self::BisectGood, Self::BisectBad, Self::BisectSkip, Self::BisectStop,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Amend => "Git: Commit (Amend)",
            Self::AmendMessage => "Git: Use Last Commit Message",
            Self::UndoCommit => "Git: Undo Last Commit",
            Self::Merge => "Git: Merge Branch into Current...",
            Self::Rebase => "Git: Rebase Current onto...",
            Self::Continue => "Git: Continue Operation",
            Self::Abort => "Git: Abort Operation...",
            Self::Skip => "Git: Skip Rebase Commit",
            Self::CherryPick => "Git: Cherry Pick...",
            Self::BranchAt => "Git: Create Branch Here...",
            Self::Tags => "Git: Tags...",
            Self::CreateTag => "Git: Create Tag...",
            Self::DeleteTag => "Git: Delete Tag...",
            Self::PushTag => "Git: Push Tag...",
            Self::PushTags => "Git: Push All Tags...",
            Self::Remotes => "Git: Remotes...",
            Self::AddRemote => "Git: Add Remote...",
            Self::RemoveRemote => "Git: Remove Remote...",
            Self::RemoteUrl => "Git: Change Remote URL...",
            Self::Fetch => "Git: Fetch",
            Self::FetchPrune => "Git: Fetch (Prune)",
            Self::FetchAll => "Git: Fetch All",
            Self::Pull => "Git: Pull",
            Self::Push => "Git: Push",
            Self::Clone => "Git: Clone...",
            Self::Init => "Git: Initialize Repository",
            Self::Worktrees => "Git: Worktrees...",
            Self::AddWorktree => "Git: Add Worktree...",
            Self::RemoveWorktree => "Git: Remove Worktree...",
            Self::OpenWorktree => "Git: Open Worktree...",
            Self::Stash => "Git: Stash Changes",
            Self::ApplyStash => "Git: Apply Stash...",
            Self::PopStash => "Git: Pop Stash...",
            Self::DropStash => "Git: Drop Stash...",
            Self::ShowStash => "Git: Show Stash Changes...",
            Self::InteractiveRebase => "Git: Interactive Rebase...",
            Self::Compare => "Git: Compare References...",
            Self::GenerateMessage => "Git: Generate Commit Message",
            Self::Bisect => "Git: Find the Commit That Broke It (Bisect)...",
            Self::BisectGood => "Git: Bisect: Mark as Good",
            Self::BisectBad => "Git: Bisect: Mark as Bad",
            Self::BisectSkip => "Git: Bisect: Skip Commit",
            Self::BisectStop => "Git: Bisect: Stop",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::keys::{SEND_TO_SHELL, build, types_with_option};
    use super::*;

    #[test]
    fn an_alt_shortcut_takes_its_letter_and_altgr_is_only_text() {
        let key = |key, modifiers| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        let text = |t: &str| egui::Event::Text(t.into());
        let shortcut = KeyboardShortcut::new(Modifiers::ALT, Key::L);
        let left = |events: Vec<egui::Event>| {
            let mut out = (false, vec![]);
            let input = egui::RawInput { events, ..Default::default() };
            egui::Context::default().run_ui(input, |ui| out = ui.input_mut(|i| (consume(i, &shortcut), i.events.clone()))).textures_delta.clear();
            out
        };
        assert_eq!(left(vec![key(Key::A, Modifiers::NONE), text("a"), key(Key::L, Modifiers::ALT), text("l")]), (true, vec![key(Key::A, Modifiers::NONE), text("a")]));
        let german = vec![key(Key::L, Modifiers::NONE), text("@")];
        assert_eq!(left(german.clone()), (false, german));
        assert_eq!(left(vec![key(Key::L, Modifiers::ALT), key(Key::L, Modifiers::ALT), text("l")]), (true, vec![text("l")]));
    }

    #[test]
    fn commands_are_grouped_in_category_order() {
        let mut groups: Vec<_> = all().iter().map(Command::category).collect();
        groups.dedup();
        assert_eq!(groups, ["File", "Edit", "Selection", "View", "Go", "Language", "Run", "Terminal", "Source Control", "Live Share", "Database", "Remote", "Output", "Notifications", "Notebook", "Interactive", "Help"]);
    }

    #[test]
    fn notebook_and_cell_keys_apply_only_where_they_belong() {
        let enter = KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter);
        let shift = KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter);
        let list = defaults();
        let active = |keys: &Map<String, Value>, shortcut: KeyboardShortcut| -> Vec<Command> { list.iter().filter(|b| b.shortcut == shortcut && b.active(keys)).map(|b| b.command.clone()).collect() };
        let mut keys = Map::new();
        assert_eq!(active(&keys, enter), [Command::InsertLineBelow]);
        assert!(active(&keys, shift).is_empty());
        keys.insert("notebookEditorFocus".into(), true.into());
        assert_eq!(active(&keys, enter), [Command::InsertLineBelow, Command::NotebookRunCell]);
        assert_eq!(active(&keys, shift), [Command::NotebookRunCellAndSelectNext]);
        keys.clear();
        keys.extend([("editorTextFocus".to_owned(), true.into()), ("jupyter.hascodecells".to_owned(), true.into()), ("editorLangId".to_owned(), "python".into())]);
        assert_eq!(active(&keys, shift), [Command::InteractiveRunCellAndAdvance]);
        keys.insert("editorLangId".into(), "rust".into());
        assert!(active(&keys, shift).is_empty());
    }

    #[test]
    fn a_longer_editor_shortcut_wins_over_a_shorter_global_one() {
        let list = defaults();
        let zoom = list.iter().find(|b| b.command == Command::ZoomOut).unwrap();
        let mut keys = Map::new();
        let shift = Modifiers::COMMAND | Modifiers::SHIFT;
        let hidden = |modifiers: Modifiers, keys: &Map<String, Value>| {
            let ctx = egui::Context::default();
            let event = egui::Event::Key { key: Key::Minus, physical_key: None, pressed: true, repeat: false, modifiers };
            let mut found = false;
            let input = egui::RawInput { events: vec![egui::Event::ModifiersChanged(modifiers), event], ..Default::default() };
            ctx.run_ui(input, |ui| found = ui.input(|i| outranked(i, zoom, &list, keys))).textures_delta.clear();
            found
        };
        assert!(!hidden(shift, &keys), "outside a notebook the key still zooms");
        keys.insert("notebookEditorFocus".into(), true.into());
        assert!(hidden(shift, &keys));
        assert!(!hidden(Modifiers::COMMAND, &keys));
    }

    #[test]
    fn keys_round_trip_and_user_entries_rebind() {
        for binding in defaults() {
            assert_eq!(parse_key(&key_text(&binding.shortcut)), Some(binding.shortcut));
        }
        assert_eq!(parse_key("Ctrl+Shift+`"), Some(KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, Key::Backtick)));
        assert_eq!(parse_key("ctrl+nothing"), None);
        assert_eq!(Command::OpenFolder.id(), "openFolder");

        let entry = |key: &str, command: &str| Entry { key: key.into(), command: command.into(), ..Default::default() };
        let user = [
            entry("ctrl+k ctrl+u", "undo"),
            entry("", "save"),
            entry("f9", "noSuchCommand"),
            entry("alt+p", "goToFile"),
            entry("ctrl+z", "-undo"),
            entry("ctrl+p", "goToFile"),
        ];
        let (built, errors) = build(defaults(), &user);
        assert!(errors.is_empty());
        let of = |c: Command| built.iter().filter(|b| b.command == c).cloned().collect::<Vec<_>>();
        let undo = of(Command::Undo);
        assert_eq!(undo.len(), 1);
        assert_eq!(undo[0].chord, parse_key("ctrl+u"));
        assert_eq!((undo[0].scope, undo[0].user), (Scope::Editor, Some(0)));
        assert!(of(Command::Save).is_empty());
        let go = of(Command::GoToFile);
        assert_eq!(go.len(), 2);
        assert_eq!((go[0].shortcut, go[0].user), (parse_key("alt+p").unwrap(), Some(3)));
        assert_eq!(go[1].user, None);
        assert_eq!(of(Command::Redo).len(), 2);
        let first_single = built.iter().position(|b| b.chord.is_none()).unwrap();
        assert!(built[first_single..].iter().all(|b| b.chord.is_none()));
        let pos = |c: Command| built.iter().position(|b| b.command == c).unwrap();
        assert!(pos(Command::GoToSymbol) < pos(Command::OpenFile));
        assert!(of(Command::Save).is_empty() && of(Command::SaveAll)[0].when == SEND_TO_SHELL);
    }

    #[test]
    fn ctrl_b_and_ctrl_i_format_markdown_only_in_a_markdown_editor() {
        let (built, _) = build(defaults(), &[]);
        let pick = |k: &str, keys: serde_json::Value| {
            let shortcut = parse_key(k).unwrap();
            built.iter().find(|b| b.shortcut == shortcut && b.active(keys.as_object().unwrap())).map(|b| b.command.clone())
        };
        let md = |on: bool| serde_json::json!({"editorTextFocus": true, "editorLangId": "markdown", "config.halo.markdown.formatKeys": on});
        assert_eq!(pick("ctrl+b", md(true)), Some(Command::MarkdownToggleBold));
        assert_eq!(pick("ctrl+i", md(true)), Some(Command::MarkdownToggleItalic));
        assert_eq!(pick("alt+s", md(false)), Some(Command::MarkdownToggleStrikethrough));
        assert_eq!(pick("ctrl+b", md(false)), Some(Command::ToggleSidebar));
        assert_eq!(pick("ctrl+i", md(false)), Some(Command::InlineChat));
        assert_eq!(pick("ctrl+b", serde_json::json!({"editorTextFocus": true, "editorLangId": "rust", "config.halo.markdown.formatKeys": true})), Some(Command::ToggleSidebar));
    }

    #[test]
    fn option_with_a_letter_types_on_macos_unless_the_user_binds_it() {
        let gone: Vec<String> = defaults().iter().filter(|b| types_with_option(&b.shortcut)).map(|b| key_text(&b.shortcut)).collect();
        if cfg!(target_os = "macos") {
            assert!(gone.is_empty());
        } else {
            for key in ["alt+l", "alt+z", "alt+s", "alt+q", "alt+o", "shift+alt+f"] {
                assert!(gone.iter().any(|g| g == key), "{key}");
            }
        }
        let typing = |b: &Binding| b.shortcut.modifiers.alt && !b.shortcut.modifiers.command && b.chord.is_none();
        assert!(defaults().iter().any(|b| typing(b) && b.command == Command::MoveLineUp));
        let kept: Vec<Binding> = defaults().into_iter().filter(|b| !types_with_option(&b.shortcut)).collect();
        assert!(kept.iter().any(|b| b.command == Command::ToggleBookmark));
        assert!(!kept.iter().any(|b| b.command == Command::ToggleWordWrap));
        let user = Entry { key: "alt+z".into(), command: Command::ToggleWordWrap.id(), ..Entry::default() };
        assert!(build(kept, &[user]).0.iter().any(|b| b.command == Command::ToggleWordWrap));
    }

    #[test]
    fn later_entries_win_by_when_and_bad_entries_are_reported() {
        let entry = |key: &str, command: &str, when: &str| Entry { key: key.into(), command: command.into(), when: when.into(), ..Default::default() };
        let user = [
            entry("ctrl+alt+u", "find", "editorLangId == rust"),
            entry("ctrl+alt+u", "replace", "editorTextFocus"),
            entry("ctrl+alt+u", "-replace", "other"),
            entry("ctrl+nope", "find", ""),
            entry("ctrl+e", "find", "a &&"),
            entry("ctrl+b", "-toggleSidebar", ""),
            entry("ctrl+b", "toggleSidebar", "sideBarVisible"),
        ];
        let (built, errors) = build(defaults(), &user);
        assert_eq!(errors.len(), 2);
        assert!(errors[0].contains("entry 4") && errors[0].contains("key"));
        assert!(errors[1].contains("entry 5") && errors[1].contains("a &&"));
        let pick = |keys: serde_json::Value| {
            let keys = keys.as_object().unwrap().clone();
            let shortcut = parse_key("ctrl+alt+u").unwrap();
            built.iter().find(|b| b.shortcut == shortcut && b.active(&keys)).map(|b| b.command.clone())
        };
        assert_eq!(pick(serde_json::json!({"editorTextFocus": true, "editorLangId": "rust"})), Some(Command::Replace));
        assert_eq!(pick(serde_json::json!({"editorLangId": "rust"})), Some(Command::Find));
        assert_eq!(pick(serde_json::json!({})), None);
        let sidebar: Vec<_> = built.iter().filter(|b| b.command == Command::ToggleSidebar).collect();
        assert_eq!(sidebar.len(), 1);
        assert_eq!((sidebar[0].when.as_str(), sidebar[0].user), ("sideBarVisible", Some(6)));
        let focus = |terminal: bool, send: bool| serde_json::json!({"terminalFocus": terminal, "config.terminal.integrated.sendKeybindingsToShell": send});
        let save = built.iter().find(|b| b.command == Command::Save).unwrap();
        assert!(save.active(focus(false, true).as_object().unwrap()) && save.active(focus(true, false).as_object().unwrap()));
        assert!(!save.active(focus(true, true).as_object().unwrap()));
        let recent = built.iter().find(|b| b.command == Command::OpenRecent).unwrap();
        assert_eq!(recent.shortcut, parse_key("ctrl+r").unwrap());
        assert!(recent.active(focus(false, false).as_object().unwrap()) && !recent.active(focus(true, false).as_object().unwrap()));
    }

    #[test]
    fn ctrl_shift_v_fires_once_with_or_without_clipboard_text() {
        let ctx = egui::Context::default();
        let shortcut = parse_key("ctrl+shift+v").unwrap();
        let mods = Modifiers { ctrl: true, shift: true, command: true, ..Default::default() };
        let release = egui::Event::Key { key: Key::V, physical_key: Some(Key::V), pressed: false, repeat: false, modifiers: mods };
        let fired = |time: f64, mut events: Vec<egui::Event>| {
            let mut out = (false, 0);
            events.insert(0, egui::Event::ModifiersChanged(mods));
            let input = egui::RawInput { time: Some(time), events, ..Default::default() };
            ctx.run_ui(input, |ui| out = ui.input_mut(|i| (consume(i, &shortcut), i.events.iter().filter(|e| matches!(e, egui::Event::Paste(_))).count()))).textures_delta.clear();
            out
        };
        assert_eq!(fired(10.0, vec![egui::Event::Paste("text".into())]), (true, 0));
        assert_eq!(fired(10.1, vec![release.clone()]), (false, 0));
        assert_eq!(fired(20.0, vec![release]), (true, 0));
        assert_eq!(fired(20.1, vec![]), (false, 0));
    }
}
