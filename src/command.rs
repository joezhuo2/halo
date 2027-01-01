use crate::util::variant_id;
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Global,
    Editor,
}

#[derive(Clone, Debug)]
pub struct Binding {
    pub command: Command,
    pub shortcut: KeyboardShortcut,
    pub chord: Option<KeyboardShortcut>,
    pub scope: Scope,
    pub when: String,
    pub user: Option<usize>,
    cond: Option<Arc<crate::when::Expr>>,
}

impl Binding {
    pub fn active(&self, keys: &Map<String, Value>) -> bool {
        self.cond.as_ref().is_none_or(|c| c.eval(keys))
    }

    pub fn keys(&self) -> Vec<KeyboardShortcut> {
        [Some(self.shortcut), self.chord].into_iter().flatten().collect()
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub key: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub when: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

pub const SEND_TO_SHELL: &str = "!terminalFocus || !config.terminal.integrated.sendKeybindingsToShell";
const NOT_TEXT: &str = "!editorTextFocus";
const TEXT: &str = "editorTextFocus";

pub(crate) fn defaults() -> Vec<Binding> {
    use Command::*;
    const C: Modifiers = Modifiers::COMMAND;
    const NONE: Modifiers = Modifiers::NONE;
    let cs = C | Modifiers::SHIFT;
    let ca = C | Modifiers::ALT;
    let key = KeyboardShortcut::new;
    let bind = |shortcut, chord, scope, command| Binding { command, shortcut, chord, scope, when: String::new(), user: None, cond: None };
    let g = |m, k, c| bind(key(m, k), None, Scope::Global, c);
    let e = |m, k, c| bind(key(m, k), None, Scope::Editor, c);
    let k = |m, k, c| bind(key(C, Key::K), Some(key(m, k)), Scope::Global, c);
    let t = |m, k, c| bind(key(C, Key::Semicolon), Some(key(m, k)), Scope::Global, c);
    let sa = Modifiers::SHIFT | Modifiers::ALT;
    let csa = cs | Modifiers::ALT;
    let slot = if cfg!(target_os = "macos") { ca } else { Modifiers::ALT };
    let mut list = vec![
        g(csa, Key::ArrowLeft, CursorColumnSelectLeft),
        g(csa, Key::ArrowRight, CursorColumnSelectRight),
        g(csa, Key::ArrowUp, CursorColumnSelectUp),
        g(csa, Key::ArrowDown, CursorColumnSelectDown),
        t(NONE, Key::A, RunAllTests),
        t(NONE, Key::E, RunFailedTests),
        t(NONE, Key::C, RunTestAtCursor),
        t(C, Key::C, DebugTestAtCursor),
        t(NONE, Key::L, RerunLastTestRun),
        t(C, Key::X, CancelTestRun),
        bind(key(C, Key::E), Some(key(C, Key::E)), Scope::Editor, Database(crate::database::Op::RunQuery)),
        k(C, Key::F, FormatSelection),
        k(NONE, Key::V, MarkdownPreviewSide),
        e(cs, Key::V, MarkdownPreview),
        k(C, Key::I, ShowHover),
        g(cs, Key::M, ShowProblems),
        g(cs, Key::U, ShowOutput),
        g(C, Key::T, GoToWorkspaceSymbol),
        e(cs, Key::Space, TriggerParameterHints),
        e(sa, Key::F, FormatDocument),
        e(sa, Key::O, OrganizeImports),
        e(sa, Key::H, ShowCallHierarchy),
        e(C, Key::F12, GoToImplementation),
        e(Modifiers::SHIFT, Key::F12, FindReferences),
        e(Modifiers::ALT, Key::F12, PeekDefinition),
        e(Modifiers::ALT, Key::ArrowLeft, GoBack),
        e(Modifiers::ALT, Key::ArrowRight, GoForward),
        g(cs, Key::T, ReopenClosed),
        g(sa, Key::F5, PrevChange),
        g(Modifiers::ALT, Key::F5, NextChange),
        e(Modifiers::SHIFT, Key::F7, PrevChange),
        e(NONE, Key::F7, NextChange),
        e(Modifiers::SHIFT, Key::F7, AccessibleDiffViewerPrev),
        e(NONE, Key::F7, AccessibleDiffViewerNext),
        e(sa, Key::F3, ShowPrevChange),
        e(Modifiers::ALT, Key::F3, ShowNextChange),
        k(NONE, Key::Enter, KeepEditor),
        k(NONE, Key::U, CloseSavedEditors),
        g(sa, Key::C, CopyActivePath),
        k(cs, Key::C, CopyActiveRelativePath),
        e(C, Key::Space, TriggerSuggest),
        e(Modifiers::ALT, Key::Backslash, TriggerInlineSuggestion),
        e(Modifiers::ALT, Key::CloseBracket, SuggestNextEdit),
        e(C, Key::Period, QuickFix),
        e(NONE, Key::F12, GoToDefinition),
        e(NONE, Key::F2, RenameSymbol),
        e(C, Key::I, InlineChat),
        k(C, Key::Num0, FoldAll),
        k(C, Key::J, UnfoldAll),
        k(C, Key::Num1, FoldLevel(1)),
        k(C, Key::Num2, FoldLevel(2)),
        k(C, Key::Num3, FoldLevel(3)),
        k(C, Key::Num4, FoldLevel(4)),
        k(C, Key::Num5, FoldLevel(5)),
        k(C, Key::Num6, FoldLevel(6)),
        k(C, Key::Num7, FoldLevel(7)),
        k(C, Key::OpenBracket, FoldRecursively),
        k(C, Key::CloseBracket, UnfoldRecursively),
        k(C, Key::Slash, FoldAllBlockComments),
        k(C, Key::D, MoveSelectionToNextFindMatch),
        k(C, Key::Q, GoToLastEditLocation),
        e(Modifiers::ALT, Key::ArrowUp, MoveLineUp),
        e(Modifiers::ALT, Key::ArrowDown, MoveLineDown),
        e(sa, Key::ArrowUp, CopyLineUp),
        e(sa, Key::ArrowDown, CopyLineDown),
        e(sa, Key::A, ToggleBlockComment),
        e(ca, Key::Backspace, DeleteWordPartLeft),
        e(ca, Key::Delete, DeleteWordPartRight),
        e(sa, Key::ArrowRight, ExpandSelection),
        e(sa, Key::ArrowLeft, ShrinkSelection),
        e(Modifiers::ALT, Key::O, SelectParentNode),
        e(Modifiers::ALT, Key::I, SelectFirstChildNode),
        e(Modifiers::ALT, Key::N, SelectNextSiblingNode),
        e(Modifiers::ALT, Key::P, SelectPrevSiblingNode),
        e(sa, Key::I, AddCursorsToLineEnds),
        e(cs, Key::Pipe, GoToBracket),
        e(cs, Key::Backslash, GoToBracket),
        e(cs, Key::L, SelectAllOccurrences),
        e(C, Key::U, CursorUndo),
        e(cs, Key::K, DeleteLine),
        e(cs, Key::Enter, InsertLineAbove),
        e(C, Key::Enter, InsertLineBelow),
        e(C, Key::Enter, NotebookRunCell),
        e(Modifiers::SHIFT, Key::Enter, NotebookRunCellAndSelectNext),
        e(Modifiers::SHIFT, Key::Enter, InteractiveRunCellAndAdvance),
        e(cs, Key::Minus, NotebookSplitCell),
        e(Modifiers::ALT, Key::ArrowUp, NotebookMoveCellUp),
        e(Modifiers::ALT, Key::ArrowDown, NotebookMoveCellDown),
        e(cs, Key::OpenBracket, Fold),
        e(cs, Key::CloseBracket, Unfold),
        k(C, Key::O, OpenFolder),
        k(C, Key::S, OpenKeybindings),
        k(C, Key::T, ToggleTheme),
        k(ca, Key::S, StageSelectedRanges),
        k(NONE, Key::S, SaveAll),
        k(NONE, Key::F, CloseFolder),
        k(NONE, Key::Z, ToggleZenMode),
        g(cs, Key::S, SaveAs),
        g(cs, Key::P, ShowCommands),
        g(cs, Key::F, FindInFiles),
        g(ca, Key::F, FilterExplorer),
        g(cs, Key::O, GoToSymbol),
        g(cs, Key::E, ShowExplorer),
        g(cs, Key::G, ShowSourceControl),
        g(cs, Key::D, ShowRunAndDebug),
        g(cs, Key::F5, RestartDebugging),
        g(C, Key::F5, RunWithoutDebugging),
        g(Modifiers::SHIFT, Key::F5, StopDebugging),
        g(Modifiers::SHIFT, Key::F11, StepOut),
        g(NONE, Key::F6, PauseDebugging),
        g(NONE, Key::F6, FocusNextRegion),
        g(Modifiers::SHIFT, Key::F6, FocusPrevRegion),
        e(C, Key::M, ToggleTabFocus),
        g(Modifiers::ALT, Key::F1, ShowAccessibilityHelp),
        g(NONE, Key::F9, ToggleBreakpoint),
        g(NONE, Key::F10, StepOver),
        g(NONE, Key::F11, StepInto),
        g(NONE, Key::F11, ToggleFullScreen),
        g(cs, Key::Backtick, NewTerminal),
        g(cs, Key::Tab, PrevEditor),
        g(ca, Key::B, ToggleSecondarySidebar),
        g(ca, Key::I, ToggleAi),
        e(cs, Key::Z, Redo),
        e(ca, Key::ArrowUp, AddCursorAbove),
        e(ca, Key::ArrowDown, AddCursorBelow),
        g(C, Key::N, NewFile),
        g(C, Key::O, OpenFile),
        g(C, Key::R, OpenRecent),
        g(C, Key::P, GoToFile),
        g(C, Key::S, Save),
        g(C, Key::W, CloseEditor),
        g(C, Key::Comma, OpenSettings),
        g(C, Key::B, ToggleSidebar),
        g(C, Key::J, TogglePanel),
        g(C, Key::Backtick, TogglePanel),
        g(C, Key::Backslash, SplitEditor),
        k(C, Key::Backslash, SplitEditorDown),
        k(C, Key::M, ToggleMaximizeGroup),
        k(C, Key::ArrowLeft, FocusGroupLeft),
        k(C, Key::ArrowRight, FocusGroupRight),
        k(C, Key::ArrowUp, FocusGroupUp),
        k(C, Key::ArrowDown, FocusGroupDown),
        k(NONE, Key::O, CopyEditorToNewWindow),
        g(ca, Key::ArrowLeft, MoveEditorLeft),
        g(ca, Key::ArrowRight, MoveEditorRight),
        g(ca, Key::ArrowUp, MoveEditorUp),
        g(ca, Key::ArrowDown, MoveEditorDown),
        g(cs, Key::N, NewWindow),
        g(C, Key::Tab, NextEditor),
        g(C, Key::Equals, ZoomIn),
        g(C, Key::Minus, ZoomOut),
        g(C, Key::Num0, ZoomReset),
        g(NONE, Key::F5, StartDebugging),
        g(cs, Key::B, RunBuildTask),
        g(Modifiers::ALT, Key::Z, ToggleWordWrap),
        e(C, Key::Z, Undo),
        e(C, Key::Y, Redo),
        e(C, Key::A, SelectAll),
        e(C, Key::F, Find),
        e(C, Key::H, Replace),
        e(C, Key::G, GoToLine),
        e(C, Key::D, SelectNextOccurrence),
        e(C, Key::Slash, ToggleComment),
        bind(crate::shortcuts::REWRAP, None, Scope::Editor, RewrapComment),
        e(ca, Key::K, ToggleBookmark),
        e(ca, Key::R, RestRequest),
        e(ca, Key::L, NextBookmark),
        e(ca, Key::J, PrevBookmark),
        g(ca, Key::P, PinFileToHotkey),
        g(slot, Key::Num0, EditHotkeyFiles),
        e(Modifiers::ALT, Key::J, JumpToVisible),
        k(C, Key::V, PasteFromHistory),
        k(C, Key::R, ToggleMacroRecording),
        k(C, Key::P, PlayMacro),
        k(C, Key::Equals, ZoomInEditor),
        k(C, Key::Minus, ZoomOutEditor),
        g(Modifiers::ALT, Key::Enter, OpenSearchEditor),
        e(cs, Key::R, RerunSearchEditorSearch),
        e(Modifiers::ALT, Key::L, ToggleSearchEditorContextLines),
        e(Modifiers::ALT, Key::C, ToggleSearchEditorCaseSensitive),
        e(Modifiers::ALT, Key::W, ToggleSearchEditorWholeWord),
        e(Modifiers::ALT, Key::R, ToggleSearchEditorRegex),
        bind(key(Modifiers::ALT, Key::L), Some(key(Modifiers::ALT, Key::O)), Scope::Global, OpenWithLiveServer),
        bind(key(Modifiers::ALT, Key::L), Some(key(Modifiers::ALT, Key::C)), Scope::Global, StopLiveServer),
        g(C, Key::B, MarkdownToggleBold),
        e(C, Key::I, MarkdownToggleItalic),
        g(Modifiers::ALT, Key::S, MarkdownToggleStrikethrough),
    ];
    let digits = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
    list.extend((1..).zip(digits).map(|(n, digit)| g(slot, digit, OpenHotkeyFile(n))));
    let shell = crate::when::parse(SEND_TO_SHELL).ok().map(Arc::new);
    for b in list.iter_mut().filter(|b| matches!(b.command, PinFileToHotkey | EditHotkeyFiles | OpenHotkeyFile(_))) {
        (b.when, b.cond) = (SEND_TO_SHELL.to_owned(), shell.clone());
    }
    for b in list.iter_mut().filter(|b| b.scope == Scope::Global && b.shortcut.modifiers == C) {
        if [Key::K, Key::B, Key::J, Key::W, Key::N, Key::O, Key::S].contains(&b.shortcut.logical_key) {
            (b.when, b.cond) = (SEND_TO_SHELL.to_owned(), shell.clone());
        }
    }
    for b in list.iter_mut().filter(|b| b.command == OpenRecent) {
        (b.when, b.cond) = ("!terminalFocus".to_owned(), crate::when::parse("!terminalFocus").ok().map(Arc::new));
    }
    for b in list.iter_mut().filter(|b| b.command == PauseDebugging) {
        (b.when, b.cond) = ("debugState == 'running'".to_owned(), crate::when::parse("debugState == 'running'").ok().map(Arc::new));
    }
    let text = crate::when::parse(NOT_TEXT).ok().map(Arc::new);
    for b in list.iter_mut().filter(|b| matches!(b.command, MoveEditorUp | MoveEditorDown)) {
        (b.when, b.cond) = (NOT_TEXT.to_owned(), text.clone());
    }
    let typing = crate::when::parse(TEXT).ok().map(Arc::new);
    for b in list.iter_mut().filter(|b| matches!(b.command, CursorColumnSelectLeft | CursorColumnSelectRight | CursorColumnSelectUp | CursorColumnSelectDown)) {
        (b.when, b.cond) = (TEXT.to_owned(), typing.clone());
    }
    for b in list.iter_mut().filter(|b| b.shortcut == key(NONE, Key::F11)) {
        b.when = if b.command == StepInto { "inDebugMode" } else { "!inDebugMode" }.to_owned();
        b.cond = crate::when::parse(&b.when).ok().map(Arc::new);
    }
    for b in list.iter_mut().filter(|b| b.shortcut.logical_key == Key::F7) {
        b.when = if matches!(b.command, AccessibleDiffViewerNext | AccessibleDiffViewerPrev) { "inDiffEditor" } else { "!inDiffEditor" }.to_owned();
        b.cond = crate::when::parse(&b.when).ok().map(Arc::new);
    }
    for b in list.iter_mut().filter(|b| b.command.label().starts_with("Search Editor:")) {
        b.when = if b.command == OpenSearchEditor { "searchViewletFocus" } else { "inSearchEditor" }.to_owned();
        b.cond = crate::when::parse(&b.when).ok().map(Arc::new);
    }
    for b in list.iter_mut().filter(|b| matches!(b.command, OpenWithLiveServer | StopLiveServer)) {
        (b.when, b.cond) = ("!inSearchEditor".to_owned(), crate::when::parse("!inSearchEditor").ok().map(Arc::new));
    }
    for b in list.iter_mut().filter(|b| b.command.category() == "Notebook") {
        (b.when, b.cond) = ("notebookEditorFocus".to_owned(), crate::when::parse("notebookEditorFocus").ok().map(Arc::new));
    }
    for b in list.iter_mut().filter(|b| b.command == InteractiveRunCellAndAdvance) {
        b.when = "editorTextFocus && jupyter.hascodecells && editorLangId == python".to_owned();
        b.cond = crate::when::parse(&b.when).ok().map(Arc::new);
    }
    for b in list.iter_mut().filter(|b| b.command == MarkdownPreview) {
        (b.when, b.cond) = ("editorLangId == markdown".to_owned(), crate::when::parse("editorLangId == markdown").ok().map(Arc::new));
    }
    for b in list.iter_mut().filter(|b| matches!(b.command, MarkdownToggleBold | MarkdownToggleItalic | MarkdownToggleStrikethrough)) {
        b.when = format!("editorTextFocus && editorLangId == markdown{}", if b.command == MarkdownToggleStrikethrough { "" } else { " && config.halo.markdown.formatKeys" });
        b.cond = crate::when::parse(&b.when).ok().map(Arc::new);
    }
    if cfg!(target_os = "macos") {
        list.retain(|b| !types_with_option(&b.shortcut));
    }
    list
}

fn types_with_option(shortcut: &KeyboardShortcut) -> bool {
    let (m, name) = (shortcut.modifiers, shortcut.logical_key.name());
    m.alt && !m.command && !m.ctrl && name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic()
}

static PASTED_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn consume(i: &mut egui::InputState, shortcut: &KeyboardShortcut) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    if shortcut.logical_key != Key::V || !shortcut.modifiers.command {
        let typed = i.events.windows(2).position(|pair| {
            matches!(pair, [egui::Event::Key { key, pressed: true, modifiers, .. }, egui::Event::Text(_)]
                if *key == shortcut.logical_key && modifiers.alt && modifiers.matches_logically(shortcut.modifiers))
        });
        let used = i.consume_shortcut(shortcut);
        if used && let Some(at) = typed.filter(|at| matches!(i.events.get(*at), Some(egui::Event::Text(_)))) {
            i.events.remove(at);
        }
        return used;
    }
    if i.modifiers.matches_exact(shortcut.modifiers) && let Some(at) = i.events.iter().position(|e| matches!(e, egui::Event::Paste(_))) {
        i.events.remove(at);
        PASTED_AT.store(i.time.to_bits(), Relaxed);
        return true;
    }
    let release = i.events.iter().position(|e| matches!(e, egui::Event::Key { key: Key::V, pressed: false, modifiers, .. } if modifiers.matches_exact(shortcut.modifiers)));
    let Some(at) = release.filter(|_| i.time - f64::from_bits(PASTED_AT.load(Relaxed)) > 2.0) else { return false };
    i.events.remove(at);
    true
}

pub fn all() -> Vec<Command> {
    use Command::*;
    use crate::editor::mark_style::Style as Mark;
    let mut commands = vec![
        NewFile, NewWindow, OpenFile, OpenFolder, OpenRecent, OpenFolderInNewWindow, DuplicateWorkspace, Save, SaveAs, SaveAll, CloseEditor, CloseFolder,
        AddFolderToWorkspace, RemoveFolderFromWorkspace, SaveWorkspaceAs, OpenWorkspaceFromFile, CloseWorkspace, OpenSettings, OpenSettingsJson,
        OpenKeybindings, CustomizeMenus, ConfigureWatchers, OpenSnippets, OpenUserDictionary, SwitchProfile, NewProfile, DeleteProfile, SyncUpload, SyncDownload, StoreEditSession, ResumeEditSession, ManageWorkspaceTrust, CompareFile, CompareClipboard, CompareSaved, SelectForCompare, CompareWithSelected, CompareFolders, CompareFoldersAgain,
        NewScratch, OpenScratch,
        SelectTheme, ImportTheme, ImportVsCode, BrowseThemes, SelectIconTheme, ImportIconTheme, BrowseIconThemes, CutFiles, CopyFiles, PasteFiles, CloseAllEditors, CopyActivePath, CopyActiveRelativePath, RevealActiveFile, Exit,
        Undo, Redo, UndoTree, Cut, Copy, Paste, Find, Replace, ToggleComment, RewrapComment, ToggleBlockComment, EmmetExpand, MoveLineUp, MoveLineDown,
        CopyLineUp, CopyLineDown, DeleteLine, JoinLines, InsertLineAbove, InsertLineBelow, Fold, Unfold, FoldAll, UnfoldAll,
        FoldRecursively, UnfoldRecursively, FoldAllBlockComments, FoldLevel(1), FoldLevel(2), FoldLevel(3), FoldLevel(4), FoldLevel(5),
        FoldLevel(6), FoldLevel(7), PasteFromHistory, ToggleMacroRecording, PlayMacro,
        MarkStyle(Mark::One), MarkStyle(Mark::Two), MarkStyle(Mark::Three), MarkStyle(Mark::Four), MarkStyle(Mark::Five),
        UnmarkStyle(Mark::One), UnmarkStyle(Mark::Two), UnmarkStyle(Mark::Three), UnmarkStyle(Mark::Four), UnmarkStyle(Mark::Five), UnmarkAtCursor, UnmarkAll, AddWordToDictionary, RemoveWordFromDictionary,
        SortLinesAscending, SortLinesDescending, RemoveDuplicateLines, ReverseLines, TransformToUppercase, TransformToLowercase,
        TransformToTitlecase, TransformToSnakecase, TransformToCamelcase, TransformToKebabcase,
        RenameSymbol, QuickFix, OrganizeImports, FixAll, FormatDocument, FormatSelection, InlineChat, DeleteWordPartLeft, DeleteWordPartRight,
        MarkdownToggleBold, MarkdownToggleItalic, MarkdownToggleStrikethrough, MarkdownToggleCodeSpan, MarkdownFormatTable, MarkdownCreateToc, MarkdownUpdateToc,
        SelectAll, AddCursorAbove, AddCursorBelow, AddCursorsToLineEnds, SelectNextOccurrence, MoveSelectionToNextFindMatch, SelectAllOccurrences, ExpandSelection, ShrinkSelection,
        SelectParentNode, SelectFirstChildNode, SelectNextSiblingNode, SelectPrevSiblingNode, SelectToNextFunction, SelectToPrevFunction, SelectToNextClass,
        SelectToPrevClass, SelectToNextParameter, SelectToPrevParameter, SelectToNextComment, SelectToPrevComment,
        CursorWordPartLeftSelect, CursorWordPartRightSelect,
        SelectToBracket, CursorUndo, ToggleColumnSelection, CursorColumnSelectLeft, CursorColumnSelectRight, CursorColumnSelectUp,
        CursorColumnSelectDown, ShowExplorer, ShowSourceControl, ShowRunAndDebug, ShowTesting, ShowDocker, ToggleSidebar, TogglePanel, ToggleAi, SplitEditor, ToggleMinimap, ToggleHideSecrets, ToggleElasticTabstops, ToggleSpellCheck, ToggleWordWrap, ToggleVimMode,
        SplitEditorDown, SplitEditorLeft, SplitEditorUp, LayoutSingle, LayoutTwoColumns, LayoutThreeColumns, LayoutTwoRows, LayoutThreeRows,
        LayoutGrid, LayoutTwoRowsRight, LayoutTwoColumnsBottom, ToggleMaximizeGroup, ToggleEditorGroupLock, ResetGroupSizes, FocusGroupLeft, FocusGroupRight,
        FocusGroupUp, FocusGroupDown, MoveEditorLeft, MoveEditorRight, MoveEditorUp, MoveEditorDown, CloseGroup, MoveEditorToNewWindow,
        CopyEditorToNewWindow, MoveEditorToMainWindow,
        AgentChangesKeepAll, AgentChangesUndoAll, AgentChangesShow, AgentChangesResetBaseline,
        AiConfigureMcp, AiWriteMcpGemini, AiAddFileToChat, AiAddSelectionToChat, AiApplyCodeBlock, AiInsertCodeBlock,
        AiNewWorktreeSession, AiMergeWorktree, AiRemoveWorktree,
        ToggleTheme, ZoomIn, ZoomOut, ZoomReset, ShowProblems, RefreshExplorer, ToggleInlineDiff, ToggleUnchangedRegions, ToggleIgnoreTrimWhitespace, FilterExplorer, ToggleFileNesting, FocusOpenEditors,
        MarkdownPreview, MarkdownPreviewSide, OpenInLogViewer, ReopenInHexEditor, ToggleTableView, ToggleFullScreen, ToggleZenMode, ToggleScreencastMode, ToggleCenteredLayout, ToggleSidebarPosition, ToggleSecondarySidebar,
        MovePanelLeft, MovePanelRight, MovePanelBottom, MovePanelTop, TogglePanelPosition, ToggleMaximizedPanel, AlignPanelCenter, AlignPanelJustify,
        AlignPanelLeft, AlignPanelRight, ActivityBarSide, ActivityBarTop, ActivityBarHidden, MoveView, MoveViewToNewWindow, MoveViewBackToMain, ResetViewLocations, ToggleOpenEditorsTree,
        SetWindowColor, ZoomInEditor, ZoomOutEditor, ZoomResetEditor, SaveLayout, SwitchLayout, DeleteLayout, CloseEditorsToTheRight, CloseSavedEditors, QuickOpenView,
        GoToFile, ShowCommands, FindInFiles, NewSearchEditor, OpenSearchEditor, RerunSearchEditorSearch, ToggleSearchEditorContextLines,
        ToggleSearchEditorCaseSensitive, ToggleSearchEditorWholeWord, ToggleSearchEditorRegex, GoToSymbol, GoToLine, GoToBracket, NextEditor, PrevEditor, GoBack, GoForward, GoToLastEditLocation,
        GoToNextFunction, GoToPrevFunction, GoToNextClass, GoToPrevClass, GoToNextParameter, GoToPrevParameter, GoToNextComment, GoToPrevComment,
        ToggleBookmark, LabelBookmark, NextBookmark, PrevBookmark, ListBookmarks, ClearBookmarks, PinFileToHotkey, EditHotkeyFiles, JumpToVisible, ShowTodos, ReopenClosed,
        KeepEditor, FindInFolder(None), CountLines(None), ShowAllEditors, NextChange, PrevChange, ShowNextChange, ShowPrevChange, AccessibleDiffViewerNext, AccessibleDiffViewerPrev, GoToDefinition, PeekDefinition, GoToDeclaration, GoToTypeDefinition, GoToImplementation, FindReferences,
        GoToWorkspaceSymbol, ShowCallHierarchy, ShowTypeHierarchy, CursorWordPartLeft, CursorWordPartRight,
        ShowHover, ShowColorPicker, TriggerSuggest, TriggerParameterHints, RestartLanguageServers, InstallLanguageServer, ShowAssembly, SelectPythonInterpreter,
        TriggerInlineSuggestion, SuggestNextEdit,
        RunFile, StartDebugging, RunWithoutDebugging, StopDebugging, RestartDebugging, PauseDebugging, StepOver, StepInto, StepOut, RunToCursor, JumpToCursor,
        ToggleBreakpoint, EditBreakpoint, AddFunctionBreakpoint, BreakOnValueChange, RemoveAllBreakpoints, AddWatch, AddConfiguration,
        EditLaunchForm, OpenDisassembly, OpenMemory, OpenArrayView, OpenProfile, ClearProfile, SelectAndStartDebugging,
        RunTaskPicker, RunBuildTask, RunTestTask, RerunLastTask, RestRequest, RestRerun, RestCancel, TerminateTask, ShowRunningTasks, ConfigureDefaultBuildTask,
        EditTaskForm, OpenTasksJson, RunAllTests, RunFailedTests, RunTestAtCursor, DebugTestAtCursor, RerunLastTestRun, CancelTestRun, RefreshTests,
        ShowTestOutput, RunAllTestsWithCoverage, ToggleCoverageDisplay, OpenWithLiveServer, StopLiveServer, NewTerminal, SplitTerminal, KillTerminal, ScrollToPrevMark, ScrollToNextMark, RunRecentLine,
        CopyLastCommandOutput, RenameTerminal, ChangeTerminalColor, NewTerminalInEditor, MoveTerminalToEditor, MoveTerminalToPanel, ClearRestoredHistory, OpenInTerminal(None), QuickOpenTerminal,
        GitSync, ToggleInlineBlame, ShowLineHistory, OpenFileHistory, OpenLineChanges, OpenLineCommitOnRemote, OpenAllChanges, OpenRemoteRepository,
        CopyPermalink(None), CopyFileLink(None), OpenFileOnGitHub(None), ShowChecks,
        StageHunk, RevertHunk, UnstageHunk, StageSelectedRanges, CommitSelectedLines, RevertSelectedRanges, UnstageSelectedRanges,
        MergeOpen, MergeAcceptIncoming, MergeAcceptCurrent, MergeAcceptBoth, MergeAcceptAllIncoming, MergeAcceptAllCurrent,
        MergeNextConflict, MergePrevConflict, MergeToggleBase, MergeComplete, PickPullRequestReview, AddReviewComment,
    ];
    let at = commands.iter().position(|c| *c == ShowDocker).unwrap_or_default() + 1;
    commands.splice(at..at, crate::docker::OPS.map(Docker));
    let at = commands.iter().position(|c| *c == EditHotkeyFiles).unwrap_or_default() + 1;
    commands.splice(at..at, (1..=crate::editor::hotkey_files::SLOTS as u8).map(OpenHotkeyFile));
    commands.extend(GitCommand::ALL.iter().copied().map(Git));
    commands.extend([LiveShareStart, LiveShareStop, LiveShareJoin, LiveShareCopyCode, LiveShareFollow]);
    commands.extend(std::iter::once(ShowDatabase).chain(crate::database::Op::PALETTE.iter().copied().map(Database)));
    commands.extend(std::iter::once(ShowRemote).chain(crate::remote::Op::PALETTE.iter().copied().map(Remote)));
    commands.extend(crate::devcontainer::Op::PALETTE.map(DevContainer));
    commands.extend([ShowOutput, ShowOutputChannels, ClearOutput, OpenOutputInEditor, ShowNotifications, ClearNotifications, ToggleDoNotDisturb, FocusNotification]);
    commands.extend([NotebookRunCell, NotebookRunCellAndSelectNext, NotebookRunAll, NotebookRunAbove, NotebookRunCellAndBelow, NotebookInterrupt, NotebookRestart, NotebookRestartRunAll, NotebookClearCellOutputs, NotebookClearAllOutputs, NotebookInsertAbove, NotebookInsertBelow, NotebookDeleteCell, NotebookMoveCellUp, NotebookMoveCellDown, NotebookToCode, NotebookToMarkdown, NotebookSplitCell, NotebookMergeNext, NotebookSelectNext, NotebookSelectPrev, InteractiveShow, InteractiveRunCell, InteractiveRunAbove, InteractiveRunBelow, InteractiveRunCellAndAdvance, InteractiveExport]);
    commands.extend([FocusNextRegion, FocusPrevRegion, ToggleTabFocus, ShowAccessibilityHelp, AnnounceCursorPosition, ToggleScreenReaderMode]);
    commands.extend([About, InstallInPath, OpenProcessExplorer, ShowReleaseNotes, RestartToUpdate]);
    commands
}

pub(crate) fn parse_key(text: &str) -> Option<KeyboardShortcut> {
    let mut modifiers = Modifiers::NONE;
    let mut key = None;
    for part in text.split('+') {
        match part.trim().to_lowercase().as_str() {
            "ctrl" | "cmd" | "meta" | "win" => modifiers |= Modifiers::COMMAND,
            "shift" => modifiers |= Modifiers::SHIFT,
            "alt" => modifiers |= Modifiers::ALT,
            name => {
                let named = |k: &&Key| k.name().eq_ignore_ascii_case(name) || k.symbol_or_name().eq_ignore_ascii_case(name);
                key = Some(*Key::ALL.iter().find(named)?);
            }
        }
    }
    Some(KeyboardShortcut::new(modifiers, key?))
}

pub fn key_text(shortcut: &KeyboardShortcut) -> String {
    let m = shortcut.modifiers;
    let mut text = String::new();
    for (on, name) in [(m.command || m.ctrl, "ctrl+"), (m.shift, "shift+"), (m.alt, "alt+")] {
        if on {
            text.push_str(name);
        }
    }
    text + &shortcut.logical_key.name().to_lowercase()
}

fn build(mut bindings: Vec<Binding>, user: &[Entry]) -> (Vec<Binding>, Vec<String>) {
    let commands = all();
    let editor: Vec<Command> = bindings.iter().filter(|b| b.scope == Scope::Editor).map(|b| b.command.clone()).collect();
    let mut errors = vec![];
    for (index, entry) in user.iter().enumerate() {
        let (remove, id) = entry.command.strip_prefix('-').map_or((false, entry.command.as_str()), |id| (true, id));
        let id = if id == "toggleInlineDiff" { "toggle.diff.renderSideBySide" } else { id };
        let Some(command) = commands.iter().find(|c| c.id() == id) else { continue };
        let name = format!("entry {} (\"{}\" for {})", index + 1, entry.key, entry.command);
        let keys: Option<Vec<KeyboardShortcut>> = entry.key.split_whitespace().map(parse_key).collect();
        let Some(keys) = keys.filter(|k| k.len() <= 2) else {
            errors.push(format!("keybindings.json {name}: the key is not understood, so the entry is not used."));
            continue;
        };
        let when = entry.when.trim().to_owned();
        let cond = match when.is_empty() {
            true => None,
            false => match crate::when::parse(&when) {
                Ok(expr) => Some(Arc::new(expr)),
                Err(error) => {
                    errors.push(format!("keybindings.json {name}: the when clause \"{when}\" is not understood ({error}), so the entry is not used."));
                    continue;
                }
            },
        };
        let same_keys = |b: &Binding| keys.is_empty() || b.keys() == keys;
        if remove || keys.is_empty() {
            bindings.retain(|b| !(b.command == *command && same_keys(b) && (when.is_empty() || b.when == when)));
            continue;
        }
        if bindings.iter().any(|b| b.command == *command && same_keys(b) && b.when == when) {
            continue;
        }
        let word_part = matches!(command, Command::CursorWordPartLeft | Command::CursorWordPartRight | Command::CursorWordPartLeftSelect | Command::CursorWordPartRightSelect);
        let scope = if editor.contains(command) || word_part { Scope::Editor } else { Scope::Global };
        bindings.push(Binding { command: command.clone(), shortcut: keys[0], chord: keys.get(1).copied(), scope, when, user: Some(index), cond });
    }
    let weight = |b: &Binding| {
        let m = b.shortcut.modifiers;
        b.chord.is_none() as u8 * 4 + 3 - (m.command || m.ctrl) as u8 - m.shift as u8 - m.alt as u8
    };
    bindings.reverse();
    bindings.sort_by_key(weight);
    (bindings, errors)
}

pub fn path() -> PathBuf {
    crate::settings::dir().join("keybindings.json")
}

pub fn write_defaults() {
    let mut text = String::from("// Entries here are added to the default key bindings, and later entries win.\n// \"-command\" removes a default binding. The defaults are:\n");
    for b in defaults() {
        let key = b.keys().iter().map(key_text).collect::<Vec<_>>().join(" ");
        let when = if b.when.is_empty() { String::new() } else { format!(", \"when\": \"{}\"", b.when) };
        text.push_str(&format!("// {{ \"key\": \"{key}\", \"command\": \"{}\"{when} }},\n", b.command.id()));
    }
    text.push_str("[\n]\n");
    let _ = std::fs::create_dir_all(crate::settings::dir());
    let _ = std::fs::write(path(), text);
}

pub fn entries() -> Result<Vec<Entry>, String> {
    match std::fs::read_to_string(path()) {
        Ok(text) => crate::jsonc::parse(&text).and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string())),
        Err(_) => Ok(vec![]),
    }
}

pub(crate) fn store_entries(path: &std::path::Path, entries: &[Entry]) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(entries)?;
    let old = std::fs::read_to_string(path).unwrap_or_default();
    if !old.trim().is_empty() && serde_json::from_str::<Value>(&old).is_err() {
        std::fs::copy(path, path.with_extension("json.bak"))?;
    }
    crate::settings::store(path, &text)
}

pub fn write_entries(entries: &[Entry]) {
    if let Err(error) = store_entries(&path(), entries) {
        crate::ui::notify(format!("keybindings.json could not be written: {error}"));
    }
    reload();
}

static BINDINGS: Mutex<Option<Arc<Vec<Binding>>>> = Mutex::new(None);
thread_local! {
    static CONTEXT: std::cell::RefCell<Option<Arc<Map<String, Value>>>> = const { std::cell::RefCell::new(None) };
}

pub fn set_context(keys: Map<String, Value>) {
    CONTEXT.with_borrow_mut(|c| *c = Some(Arc::new(keys)));
}

pub fn context() -> Arc<Map<String, Value>> {
    CONTEXT.with_borrow_mut(|c| c.get_or_insert_with(Default::default).clone())
}

pub fn bindings() -> Arc<Vec<Binding>> {
    BINDINGS
        .lock()
        .unwrap()
        .get_or_insert_with(|| {
            let user = if cfg!(test) { Ok(vec![]) } else { entries() };
            let user = user.unwrap_or_else(|e| {
                crate::ui::notify(format!("keybindings.json could not be read, default keys are in use: {e}"));
                vec![]
            });
            let (bindings, errors) = build(defaults(), &user);
            errors.into_iter().for_each(crate::ui::notify);
            Arc::new(bindings)
        })
        .clone()
}

pub fn reload() {
    *BINDINGS.lock().unwrap() = None;
}

pub fn shortcut_text(ctx: &egui::Context, command: &Command) -> Option<String> {
    let bindings = bindings();
    let find = |command: &Command| bindings.iter().find(|b| &b.command == command);
    let stage = || find(&Command::StageSelectedRanges).filter(|_| *command == Command::UnstageSelectedRanges);
    let binding = find(command).or_else(stage)?;
    Some([Some(binding.shortcut), binding.chord].iter().flatten().map(|s| ctx.format_shortcut(s)).collect::<Vec<_>>().join(" "))
}

impl Command {
    pub fn id(&self) -> String {
        if let Self::Git(op) | Self::GitAt(op, _) = self {
            return format!("git{op:?}");
        }
        if let Self::Database(op) | Self::DatabaseAt(op, _) = self {
            return format!("database.{}", variant_id(op));
        }
        if let Self::Remote(op) | Self::RemoteAt(op, _) = self {
            return format!("remote.{}", variant_id(op));
        }
        if let Self::Docker(op) | Self::DockerOn(op, _) = self {
            return format!("docker{op:?}");
        }
        if let Self::DevContainer(op) = self {
            return format!("devcontainer.{}", variant_id(op));
        }
        match self {
            Self::MarkStyle(s) => return format!("halo.markStyle{}", *s as usize + 1),
            Self::UnmarkStyle(s) => return format!("halo.unmarkStyle{}", *s as usize + 1),
            Self::UnmarkAll => return "halo.unmarkAll".into(),
            Self::UnmarkAtCursor => return "halo.unmarkAtCursor".into(),
            Self::ToggleHideSecrets => return "halo.toggleHideSecrets".into(),
            Self::ToggleElasticTabstops => return "halo.toggleElasticTabstops".into(),
            Self::ToggleInlineDiff => return "toggle.diff.renderSideBySide".into(),
            Self::ToggleIgnoreTrimWhitespace => return "toggle.diff.ignoreTrimWhitespace".into(),
            Self::NewSearchEditor => return "search.action.openNewEditor".into(),
            Self::OpenSearchEditor => return "search.action.openInEditor".into(),
            Self::TriggerInlineSuggestion => return "editor.action.inlineSuggest.trigger".into(),
            Self::RewrapComment => return "rewrap.rewrapComment".into(),
            Self::MoveViewToNewWindow => return "workbench.action.moveViewToNewWindow".into(),
            Self::MoveViewBackToMain => return "workbench.action.moveViewBackToMainWindow".into(),
            Self::CustomizeMenus => return "halo.customizeMenus".into(),
            Self::ConfigureWatchers => return "halo.configureWatchers".into(),
            Self::RestRequest => return "rest-client.request".into(),
            Self::RestRerun => return "rest-client.rerun-last-request".into(),
            Self::RestCancel => return "rest-client.cancel-request".into(),
            Self::OpenHotkeyFile(slot) => return format!("halo.openHotkeyFile{slot}"),
            Self::FoldLevel(level) => return format!("foldLevel{level}"),
            Self::InlineChat => return "inlineChat.start".into(),
            Self::CloseEditorsToTheRight => return "workbench.action.closeEditorsToTheRight".into(),
            Self::CloseSavedEditors => return "workbench.action.closeUnmodifiedEditors".into(),
            Self::CopyActivePath => return "copyFilePath".into(),
            Self::CopyActiveRelativePath => return "copyRelativeFilePath".into(),
            Self::RevealActiveFile => return "workbench.files.action.showActiveFileInExplorer".into(),
            Self::FindInFolder(_) => return "filesExplorer.findInFolder".into(),
            Self::CountLines(_) => return "countLines".into(),
            Self::OpenInTerminal(_) => return "openInIntegratedTerminal".into(),
            Self::CopyPermalink(_) => return "issue.copyGithubPermalink".into(),
            Self::CopyFileLink(_) => return "issue.copyGithubHeadLink".into(),
            Self::OpenFileOnGitHub(_) => return "issue.openGithubPermalink".into(),
            Self::ShowChecks => return "github.showChecks".into(),
            Self::ShowAllEditors => return "workbench.action.showAllEditorsByMostRecentlyUsed".into(),
            Self::QuickOpenView => return "workbench.action.openView".into(),
            Self::QuickOpenTerminal => return "workbench.action.quickOpenTerm".into(),
            Self::SelectAndStartDebugging => return "workbench.action.debug.selectandstart".into(),
            Self::SelectPythonInterpreter => return "python.setInterpreter".into(),
            Self::OpenWithLiveServer => return "extension.liveServer.goOnline".into(),
            Self::StopLiveServer => return "extension.liveServer.goOffline".into(),
            Self::MarkdownToggleBold => return "markdown.extension.editing.toggleBold".into(),
            Self::MarkdownToggleItalic => return "markdown.extension.editing.toggleItalic".into(),
            Self::MarkdownToggleStrikethrough => return "markdown.extension.editing.toggleStrikethrough".into(),
            Self::MarkdownToggleCodeSpan => return "markdown.extension.editing.toggleCodeSpan".into(),
            Self::MarkdownCreateToc => return "markdown.extension.toc.create".into(),
            Self::MarkdownUpdateToc => return "markdown.extension.toc.update".into(),
            _ => {}
        }
        let name = format!("{self:?}");
        name[..1].to_lowercase() + &name[1..]
    }

    pub fn category(&self) -> &'static str {
        use Command::*;
        match self {
            NewFile | OpenFile | OpenFolder | OpenFolderIn(_) | OpenRecent | OpenPath(_) | Save | SaveAs | SaveAll | CloseEditor
            | CloseFolder | AddFolderToWorkspace | RemoveFolderFromWorkspace | RemoveWorkspaceFolder(_) | AddWorkspaceFolder(_) | MoveWorkspaceFolder(..)
            | SaveWorkspaceAs | OpenWorkspaceFromFile | OpenWorkspace(_) | CloseWorkspace | OpenSettings | OpenSettingsJson | OpenKeybindings | CustomizeMenus | ConfigureWatchers | OpenSnippets | OpenUserDictionary | PathChanged(..) | Exit | ImportTheme | ImportVsCode
            | SwitchProfile | SwitchProfileTo(_) | NewProfile | CreateProfile(..) | DeleteProfile | DeleteProfileNamed(_) | RemoveProfile(_)
            | SyncUpload | SyncDownload | StoreEditSession | ResumeEditSession | ManageWorkspaceTrust | SetFolderTrust(..)
            | BrowseThemes | SelectTheme | ImportThemeFile(_) | SetTheme(_) | ImportIconTheme | BrowseIconThemes | SelectIconTheme
            | ImportIconThemeFile(_) | SetIconTheme(_) | CutFiles | CopyFiles | PasteFiles | CloseAllEditors | ShowTab(..) | CloseTab(..)
            | NewWindow | OpenFolderInNewWindow | DuplicateWorkspace | CopyActivePath | CopyActiveRelativePath | RevealActiveFile => "File",
            Undo | Redo | UndoTree | UndoGoto(_) | Cut | Copy | Paste | Find | Replace | ToggleComment | RewrapComment | ToggleBlockComment | EmmetExpand | MoveLineUp
            | MoveLineDown | CopyLineUp | CopyLineDown | DeleteLine | JoinLines | InsertLineAbove | InsertLineBelow | Fold
            | Unfold | FoldAll | UnfoldAll | FoldLevel(_) | FoldRecursively | UnfoldRecursively | FoldAllBlockComments
            | PasteFromHistory | PasteText(_) | ToggleMacroRecording | PlayMacro
            | RenameSymbol | QuickFix | OrganizeImports | FixAll | FormatDocument | FormatSelection
            | MarkStyle(_) | UnmarkStyle(_) | UnmarkAll | UnmarkAtCursor | AddWordToDictionary | RemoveWordFromDictionary | InlineChat
            | SortLinesAscending | SortLinesDescending | RemoveDuplicateLines | ReverseLines | TransformToUppercase | TransformToLowercase
            | TransformToTitlecase | TransformToSnakecase | TransformToCamelcase | TransformToKebabcase | DeleteWordPartLeft | DeleteWordPartRight
            | MarkdownToggleBold | MarkdownToggleItalic | MarkdownToggleStrikethrough | MarkdownToggleCodeSpan | MarkdownFormatTable | MarkdownCreateToc | MarkdownUpdateToc => "Edit",
            SelectAll | AddCursorAbove | AddCursorBelow | AddCursorsToLineEnds | SelectNextOccurrence | MoveSelectionToNextFindMatch | SelectAllOccurrences
            | CursorWordPartLeftSelect | CursorWordPartRightSelect
            | ExpandSelection | ShrinkSelection | SelectToBracket | CursorUndo | ToggleColumnSelection | CursorColumnSelectLeft
            | CursorColumnSelectRight | CursorColumnSelectUp | CursorColumnSelectDown
            | SelectParentNode | SelectFirstChildNode | SelectNextSiblingNode | SelectPrevSiblingNode | SelectToNextFunction | SelectToPrevFunction
            | SelectToNextClass | SelectToPrevClass | SelectToNextParameter | SelectToPrevParameter | SelectToNextComment | SelectToPrevComment => "Selection",
            ShowExplorer | ShowSourceControl | ShowRunAndDebug | ShowTesting | ShowDocker | Docker(_) | DockerOn(..) | ToggleSidebar | TogglePanel | ToggleAi | SplitEditor | ToggleMinimap | ToggleHideSecrets | ToggleElasticTabstops | ToggleSpellCheck
            | AgentChangesKeepAll | AgentChangesUndoAll | AgentChangesShow | AgentChangesResetBaseline
            | AiConfigureMcp | AiWriteMcpGemini | AiAddFileToChat | AiAddSelectionToChat | AiAddPathsToChat(_) | AiApplyCodeBlock | AiInsertCodeBlock | AiApplyCode(_) | AiInsertCode(_) | AiNewFile(_)
            | AiNewWorktreeSession | AiMergeWorktree | AiRemoveWorktree | AiShowSession(_)
            | ToggleWordWrap | ToggleVimMode | ToggleTheme | ZoomIn | ZoomOut | ZoomReset | ShowProblems | RefreshExplorer | ToggleInlineDiff | ToggleUnchangedRegions | ToggleIgnoreTrimWhitespace | FilterExplorer | ToggleFileNesting
            | FocusOpenEditors | MarkdownPreview | MarkdownPreviewSide | OpenInLogViewer | ReopenInHexEditor | ToggleTableView | SplitEditorDown | SplitEditorLeft | SplitEditorUp | LayoutSingle
            | LayoutTwoColumns | LayoutThreeColumns | LayoutTwoRows | LayoutThreeRows | LayoutGrid | LayoutTwoRowsRight | LayoutTwoColumnsBottom
            | ToggleMaximizeGroup | ToggleEditorGroupLock | ResetGroupSizes | FocusGroupLeft | FocusGroupRight | FocusGroupUp | FocusGroupDown | MoveEditorLeft
            | MoveEditorRight | MoveEditorUp | MoveEditorDown | CloseGroup | MoveEditorToNewWindow | CopyEditorToNewWindow
            | MoveEditorToMainWindow | ToggleFullScreen | ToggleZenMode | ToggleScreencastMode | ToggleCenteredLayout
            | ToggleSidebarPosition | ToggleSecondarySidebar | MovePanelLeft | MovePanelRight | MovePanelBottom | MovePanelTop
            | TogglePanelPosition | ToggleMaximizedPanel | AlignPanelCenter | AlignPanelJustify | AlignPanelLeft | AlignPanelRight
            | ActivityBarSide | ActivityBarTop | ActivityBarHidden | MoveView | MoveViewTo(_) | MoveViewPlace(..) | MoveViewToNewWindow | MoveViewBackToMain | DetachView(_) | AttachView(_) | ResetViewLocations
            | SetWindowColor | SetWindowColorTo(_) | ZoomInEditor | ZoomOutEditor | ZoomResetEditor | SaveLayout | SwitchLayout | DeleteLayout
            | OpenLayout(_) | RemoveLayout(_) | ToggleOpenEditorsTree | CloseEditorsToTheRight | CloseSavedEditors | QuickOpenView | ShowView(_) => "View",
            GoToFile | ShowCommands | FindInFiles | GoToSymbol | GoToLine | CursorWordPartLeft | CursorWordPartRight | GoToBracket | GoTo(..) | NextEditor | PrevEditor | GoBack
            | GoForward | GoToLastEditLocation | ToggleBookmark | LabelBookmark | NextBookmark | PrevBookmark | ListBookmarks | ClearBookmarks
            | GoToBookmark(..) | PinFileToHotkey | EditHotkeyFiles | OpenHotkeyFile(_) | JumpToVisible | ShowTodos | ReopenClosed | KeepEditor | NextChange | PrevChange | ShowNextChange | ShowPrevChange | AccessibleDiffViewerNext | AccessibleDiffViewerPrev | GoToDefinition | PeekDefinition | GoToDeclaration | GoToTypeDefinition
            | GoToImplementation | FindReferences | GoToWorkspaceSymbol | ShowCallHierarchy | ShowTypeHierarchy | FindInFolder(_) | CountLines(_) | ShowAllEditors
            | GoToNextFunction | GoToPrevFunction | GoToNextClass | GoToPrevClass | GoToNextParameter | GoToPrevParameter | GoToNextComment | GoToPrevComment => "Go",
            NewSearchEditor | OpenSearchEditor | RerunSearchEditorSearch | ToggleSearchEditorContextLines | ToggleSearchEditorCaseSensitive
            | ToggleSearchEditorWholeWord | ToggleSearchEditorRegex => "Go",
            ShowHover | ShowColorPicker | TriggerSuggest | TriggerParameterHints | RestartLanguageServers | InstallLanguageServer | InstallServer(..) | DeclineServer(_) | ShowAssembly
            | SelectPythonInterpreter | SetPythonInterpreter(_) | BrowsePythonInterpreter => "Language",
            TriggerInlineSuggestion | SuggestNextEdit => "Language",
            RunFile | RunTask(_) | RunTaskPicker | RunBuildTask | RunTestTask | RerunLastTask | RestRequest | RestRerun | RestCancel | TerminateTask | ShowRunningTasks
            | ConfigureDefaultBuildTask | OpenTasksJson | RunTaskLabel(_) | TerminateTaskLabel(_) | RevealTask(_) | SetDefaultBuild(_)
            | StartDebugging | RunWithoutDebugging | StopDebugging | RestartDebugging | PauseDebugging | StepOver
            | StepInto | StepOut | RunToCursor | JumpToCursor | ToggleBreakpoint | EditBreakpoint | AddFunctionBreakpoint | BreakOnValueChange | RemoveAllBreakpoints | AddWatch | AddConfiguration | RunAllTests
            | RunFailedTests | RunTestAtCursor | DebugTestAtCursor | RerunLastTestRun | CancelTestRun | RefreshTests | ShowTestOutput
            | RunAllTestsWithCoverage | ToggleCoverageDisplay | SelectAndStartDebugging | StartDebuggingWith(_) | OpenWithLiveServer | OpenWithLiveServerAt(_) | StopLiveServer => "Run",
            OpenDisassembly | OpenMemory | OpenArrayView | OpenProfile | ClearProfile | AttachProcess(_) | EditLaunchForm | EditTaskForm | RunForm(..) => "Run",
            NewTerminal | NewTerminalWith(_) | NewTerminalIn(_) | SplitTerminal | KillTerminal | ScrollToPrevMark | ScrollToNextMark | RunRecentLine
            | RunCommandLine(_) | CopyLastCommandOutput | RenameTerminal | ChangeTerminalColor | SetTerminalColor(_)
            | NewTerminalInEditor | MoveTerminalToEditor | MoveTerminalToPanel | ClearRestoredHistory | OpenInTerminal(_) | QuickOpenTerminal | FocusTerminal(_) => "Terminal",
            CompareFile | CompareClipboard | CompareSaved | SelectForCompare | CompareWithSelected | SelectComparePath(_) | ComparePath(_)
            | CompareFolders | CompareFoldersAgain | NewScratch | NewScratchAs(_) | OpenScratch => "File",
            OpenDiff(..) | OpenDiffIn(..) | GitSync | Git(_) | GitAt(..) | ToggleInlineBlame | ShowLineHistory | OpenFileHistory | OpenLineChanges | OpenLineCommitOnRemote | OpenAllChanges | OpenRemoteRepository | OpenText(..) | SetLanguage(..) | RestoreSnapshot(..) | StageHunk | RevertHunk
            | CopyPermalink(_) | CopyFileLink(_) | OpenFileOnGitHub(_) | ShowChecks | CheckItem(_) | CheckRun(..)
            | UnstageHunk | StageSelectedRanges | CommitSelectedLines | RevertSelectedRanges | UnstageSelectedRanges | MergeOpen | OpenMerge(_)
            | MergeAcceptIncoming | MergeAcceptCurrent | MergeAcceptBoth | MergeAcceptAllIncoming | MergeAcceptAllCurrent
            | MergeNextConflict | MergePrevConflict | MergeToggleBase | MergeComplete | ReviewPullRequest(_) | PickPullRequestReview
            | AddReviewComment => "Source Control",
            LiveShareStart | LiveShareStop | LiveShareJoin | LiveShareCopyCode | LiveShareFollow | LiveShareFollowId(_) | LiveShareRemove(_) => "Live Share",
            ShowDatabase | Database(_) | DatabaseAt(..) => "Database",
            ShowRemote | Remote(_) | RemoteAt(..) | DevContainer(_) => "Remote",
            ShowOutput | ShowOutputChannels | ClearOutput | OpenOutputInEditor | SelectOutputChannel(_) => "Output",
            ShowNotifications | ClearNotifications | ToggleDoNotDisturb | FocusNotification => "Notifications",
            FocusNextRegion | FocusPrevRegion | ToggleTabFocus | ShowAccessibilityHelp | AnnounceCursorPosition | ToggleScreenReaderMode => "Help",
            NotebookRunCell | NotebookRunCellAndSelectNext | NotebookRunAll | NotebookRunAbove | NotebookRunCellAndBelow | NotebookInterrupt | NotebookRestart | NotebookRestartRunAll | NotebookClearCellOutputs | NotebookClearAllOutputs | NotebookInsertAbove | NotebookInsertBelow | NotebookDeleteCell | NotebookMoveCellUp | NotebookMoveCellDown | NotebookToCode | NotebookToMarkdown | NotebookSplitCell | NotebookMergeNext | NotebookSelectNext | NotebookSelectPrev => "Notebook",
            InteractiveShow | InteractiveRunCell | InteractiveRunAbove | InteractiveRunBelow | InteractiveRunCellAndAdvance | InteractiveExport => "Interactive",
            About | InstallInPath | ConfirmInstallInPath | OpenProcessExplorer | RestartToUpdate | ShowReleaseNotes => "Help",
        }
    }

    pub fn label(&self) -> &'static str {
        use Command::*;
        match self {
            NewFile => "New File",
            OpenFile => "Open File...",
            OpenFolder | OpenFolderIn(_) => "Open Folder...",
            OpenRecent => "Open Recent...",
            OpenPath(_) => "Open",
            OpenDiff(..) | OpenDiffIn(..) => "Open Changes",
            CompareFile => "Compare Active File With…",
            CompareClipboard => "Compare Active File with Clipboard",
            CompareSaved => "Compare Active File with Saved",
            SelectForCompare | SelectComparePath(_) => "Select for Compare",
            CompareWithSelected | ComparePath(_) => "Compare with Selected",
            CompareFolders => "Compare Folders...",
            CompareFoldersAgain => "Compare Folders: Show Last Comparison",
            ToggleInlineBlame => "Git: Toggle Inline Blame",
            ShowLineHistory => "Git: Show History of Selected Lines",
            OpenFileHistory => "Go Through File History",
            OpenLineChanges => "Git: Open Changes of Current Line's Commit",
            OpenAllChanges => "Git: Open All Changes",
            OpenProcessExplorer => "Developer: Open Process Explorer",
            OpenRemoteRepository => "GitHub: Open Repository Without Cloning...",
            CopyPermalink(_) => "GitHub: Copy Permalink",
            CopyFileLink(_) => "GitHub: Copy Link to File",
            OpenFileOnGitHub(_) => "GitHub: Open File on GitHub",
            ShowChecks => "GitHub: Show Checks",
            CheckItem(_) => "GitHub: Check Actions",
            CheckRun(op, ..) => op.label(),
            OpenText(..) => "Open Text",
            SetLanguage(..) => "Change Language Mode",
            OpenLineCommitOnRemote => "Git: Open Current Line's Commit on Remote",
            RestoreSnapshot(..) => "Restore Contents",
            Save => "Save",
            SaveAs => "Save As...",
            SaveAll => "Save All",
            CloseEditor => "Close Editor",
            CloseFolder => "Close Folder",
            AddFolderToWorkspace => "Add Folder to Workspace...",
            AddWorkspaceFolder(_) => "Add Folder to Workspace",
            RemoveFolderFromWorkspace | RemoveWorkspaceFolder(_) => "Remove Folder from Workspace",
            MoveWorkspaceFolder(..) => "Move Workspace Folder",
            SaveWorkspaceAs => "Save Workspace As...",
            OpenWorkspaceFromFile => "Open Workspace from File...",
            OpenWorkspace(_) => "Open Workspace",
            CloseWorkspace => "Close Workspace",
            NewTerminalIn(_) => "Terminal: Create New Terminal",
            OpenSettings => "Settings",
            OpenSettingsJson => "Open settings.json",
            OpenKeybindings => "Keyboard Shortcuts (keybindings.json)",
            CustomizeMenus => "Customize Menus and Toolbars",
            ConfigureWatchers => "Tasks: Configure File Watchers",
            ImportTheme => "Preferences: Import VS Code Theme...",
            ImportVsCode => "Preferences: Import from VS Code...",
            BrowseThemes => "Preferences: Browse Installed VS Code Themes...",
            SelectTheme => "Preferences: Color Theme",
            ImportThemeFile(_) => "Preferences: Import VS Code Theme",
            SetTheme(_) => "Preferences: Set Color Theme",
            ImportIconTheme => "Preferences: Import VS Code Icon Theme...",
            BrowseIconThemes => "Preferences: Browse Installed VS Code Icon Themes...",
            SelectIconTheme => "Preferences: File Icon Theme",
            ImportIconThemeFile(_) => "Preferences: Import VS Code Icon Theme",
            SetIconTheme(_) => "Preferences: Set File Icon Theme",
            Exit => "Exit",
            Undo => "Undo",
            Redo => "Redo",
            UndoTree => "Edit: Show Undo Tree...",
            UndoGoto(_) => "Edit: Restore Undo State",
            Cut => "Cut",
            Copy => "Copy",
            Paste => "Paste",
            Find => "Find",
            Replace => "Replace",
            ToggleComment => "Toggle Line Comment",
            RewrapComment => "Rewrap Comment / Text",
            ToggleBlockComment => "Toggle Block Comment",
            EmmetExpand => "Emmet: Expand Abbreviation",
            OpenSnippets => "Snippets (snippets.json)",
            OpenUserDictionary => "Open User Dictionary",
            SwitchProfile => "Profiles: Switch Profile...",
            SwitchProfileTo(_) => "Switch Profile",
            NewProfile => "Profiles: New Profile...",
            CreateProfile(..) => "Create Profile",
            DeleteProfile => "Profiles: Delete Profile...",
            DeleteProfileNamed(_) | RemoveProfile(_) => "Delete Profile",
            SyncUpload => "Settings Sync: Upload Settings",
            SyncDownload => "Settings Sync: Download Settings",
            StoreEditSession => "Edit Sessions: Store Working Changes",
            ResumeEditSession => "Edit Sessions: Resume Latest Changes",
            ManageWorkspaceTrust => "Workspaces: Manage Workspace Trust",
            SetFolderTrust(..) => "Trust Folder",
            MoveLineUp => "Move Line Up",
            MoveLineDown => "Move Line Down",
            CopyLineUp => "Copy Line Up",
            CopyLineDown => "Copy Line Down",
            DeleteLine => "Delete Line",
            JoinLines => "Join Lines",
            InsertLineAbove => "Insert Line Above",
            InsertLineBelow => "Insert Line Below",
            SortLinesAscending => "Sort Lines Ascending",
            SortLinesDescending => "Sort Lines Descending",
            RemoveDuplicateLines => "Delete Duplicate Lines",
            ReverseLines => "Reverse Lines",
            TransformToUppercase => "Transform to Uppercase",
            TransformToLowercase => "Transform to Lowercase",
            TransformToTitlecase => "Transform to Title Case",
            TransformToSnakecase => "Transform to Snake Case",
            TransformToCamelcase => "Transform to Camel Case",
            TransformToKebabcase => "Transform to Kebab Case",
            Fold => "Fold",
            Unfold => "Unfold",
            FoldAll => "Fold All",
            UnfoldAll => "Unfold All",
            FoldLevel(level) => {
                ["Fold Level 1", "Fold Level 2", "Fold Level 3", "Fold Level 4", "Fold Level 5", "Fold Level 6", "Fold Level 7"][(*level as usize).clamp(1, 7) - 1]
            }
            FoldRecursively => "Fold Recursively",
            UnfoldRecursively => "Unfold Recursively",
            FoldAllBlockComments => "Fold All Block Comments",
            PasteFromHistory => "Paste from Clipboard History...",
            PasteText(_) => "Paste",
            ToggleMacroRecording => "Macro: Start/Stop Recording",
            PlayMacro => "Macro: Play",
            SelectAll => "Select All",
            AddCursorAbove => "Add Cursor Above",
            AddCursorBelow => "Add Cursor Below",
            AddCursorsToLineEnds => "Add Cursors to Line Ends",
            SelectNextOccurrence => "Add Next Occurrence",
            MoveSelectionToNextFindMatch => "Move Last Selection to Next Find Match",
            SelectAllOccurrences => "Select All Occurrences",
            CursorWordPartLeft => "Move Word Part Left",
            CursorWordPartRight => "Move Word Part Right",
            CursorWordPartLeftSelect => "Select Word Part Left",
            CursorWordPartRightSelect => "Select Word Part Right",
            DeleteWordPartLeft => "Delete Word Part Left",
            DeleteWordPartRight => "Delete Word Part Right",
            ExpandSelection => "Expand Selection",
            ShrinkSelection => "Shrink Selection",
            SelectToBracket => "Select to Bracket",
            CursorUndo => "Cursor Undo",
            ToggleColumnSelection => "Toggle Column Selection Mode",
            CursorColumnSelectLeft => "Column Select Left",
            CursorColumnSelectRight => "Column Select Right",
            CursorColumnSelectUp => "Column Select Up",
            CursorColumnSelectDown => "Column Select Down",
            SelectParentNode => "Select Parent Syntax Node",
            SelectFirstChildNode => "Select First Child Syntax Node",
            SelectNextSiblingNode => "Select Next Sibling Syntax Node",
            SelectPrevSiblingNode => "Select Previous Sibling Syntax Node",
            SelectToNextFunction => "Select to Next Function",
            SelectToPrevFunction => "Select to Previous Function",
            SelectToNextClass => "Select to Next Class or Type",
            SelectToPrevClass => "Select to Previous Class or Type",
            SelectToNextParameter => "Select to Next Parameter or Argument",
            SelectToPrevParameter => "Select to Previous Parameter or Argument",
            SelectToNextComment => "Select to Next Comment",
            SelectToPrevComment => "Select to Previous Comment",
            GoToNextFunction => "Go to Next Function",
            GoToPrevFunction => "Go to Previous Function",
            GoToNextClass => "Go to Next Class or Type",
            GoToPrevClass => "Go to Previous Class or Type",
            GoToNextParameter => "Go to Next Parameter or Argument",
            GoToPrevParameter => "Go to Previous Parameter or Argument",
            GoToNextComment => "Go to Next Comment",
            GoToPrevComment => "Go to Previous Comment",
            ShowExplorer => "Explorer",
            ShowSourceControl => "Source Control",
            ShowRunAndDebug => "Run and Debug",
            ShowTesting => "Test: Focus on Test Explorer View",
            ShowDatabase => "View: Show Database",
            ShowRemote => "View: Show Remote",
            Remote(op) | RemoteAt(op, _) => op.label(),
            DevContainer(op) => op.label(),
            Database(op) | DatabaseAt(op, _) => op.label(),
            ShowDocker => "View: Show Docker",
            Docker(op) | DockerOn(op, _) => op.label(),
            ToggleSidebar => "Toggle Side Bar",
            TogglePanel => "Toggle Panel",
            ToggleAi => "Toggle AI Panel",
            AgentChangesKeepAll => "Agent Changes: Keep All",
            AgentChangesUndoAll => "Agent Changes: Undo All",
            AgentChangesShow => "Agent Changes: Show",
            AgentChangesResetBaseline => "Agent Changes: Reset Baseline",
            AiConfigureMcp => "AI: Configure MCP Servers",
            AiWriteMcpGemini => "AI: Write MCP Servers to Gemini Config",
            AiAddFileToChat | AiAddPathsToChat(_) => "AI: Add File to Chat",
            AiAddSelectionToChat => "AI: Add Selection to Chat",
            AiApplyCodeBlock | AiApplyCode(_) => "AI: Apply Code Block in Editor",
            AiInsertCodeBlock | AiInsertCode(_) => "AI: Insert Code Block at Cursor",
            AiNewFile(_) => "New File",
            AiNewWorktreeSession => "AI: New Session in Worktree",
            AiMergeWorktree => "AI: Merge Session Worktree",
            AiRemoveWorktree => "AI: Remove Session Worktree",
            AiShowSession(_) => "AI: Show Session",
            SplitEditor => "Split Editor Right",
            SplitEditorDown => "Split Editor Down",
            SplitEditorLeft => "Split Editor Left",
            SplitEditorUp => "Split Editor Up",
            LayoutSingle => "Editor Layout: Single",
            LayoutTwoColumns => "Editor Layout: Two Columns",
            LayoutThreeColumns => "Editor Layout: Three Columns",
            LayoutTwoRows => "Editor Layout: Two Rows",
            LayoutThreeRows => "Editor Layout: Three Rows",
            LayoutGrid => "Editor Layout: Grid (2x2)",
            LayoutTwoRowsRight => "Editor Layout: Two Rows Right",
            LayoutTwoColumnsBottom => "Editor Layout: Two Columns Bottom",
            ToggleMaximizeGroup => "Toggle Maximize Editor Group",
            ToggleEditorGroupLock => "View: Toggle Editor Group Lock",
            ResetGroupSizes => "Reset Editor Group Sizes",
            FocusGroupLeft => "Focus Editor Group Left",
            FocusGroupRight => "Focus Editor Group Right",
            FocusGroupUp => "Focus Editor Group Above",
            FocusGroupDown => "Focus Editor Group Below",
            MoveEditorLeft => "Move Editor into Group Left",
            MoveEditorRight => "Move Editor into Group Right",
            MoveEditorUp => "Move Editor into Group Above",
            MoveEditorDown => "Move Editor into Group Below",
            CloseGroup => "Close Editor Group",
            MoveEditorToNewWindow => "Move Editor into New Window",
            CopyEditorToNewWindow => "Copy Editor into New Window",
            MoveEditorToMainWindow => "Move Editor into Main Window",
            NewWindow => "New Window",
            OpenFolderInNewWindow => "Open Folder in New Window...",
            DuplicateWorkspace => "Duplicate Workspace in New Window",
            ToggleMinimap => "Toggle Minimap",
            ToggleHideSecrets => "Toggle Hide Secrets on Screen",
            ToggleElasticTabstops => "Toggle Elastic Tabstops",
            ToggleSpellCheck => "Toggle Spell Checking",
            AddWordToDictionary => "Add Word to Dictionary",
            RemoveWordFromDictionary => "Remove Word from Dictionary",
            NotebookRunCell => "Notebook: Run Cell",
            NotebookRunCellAndSelectNext => "Notebook: Run Cell and Select Next",
            NotebookRunAll => "Notebook: Run All Cells",
            NotebookRunAbove => "Notebook: Run All Cells Above",
            NotebookRunCellAndBelow => "Notebook: Run Cell and Below",
            NotebookInterrupt => "Notebook: Interrupt",
            NotebookRestart => "Notebook: Restart Kernel",
            NotebookRestartRunAll => "Notebook: Restart Kernel and Run All Cells",
            NotebookClearCellOutputs => "Notebook: Clear Cell Outputs",
            NotebookClearAllOutputs => "Notebook: Clear All Outputs",
            NotebookInsertAbove => "Notebook: Insert Cell Above",
            NotebookInsertBelow => "Notebook: Insert Cell Below",
            NotebookDeleteCell => "Notebook: Delete Cell",
            NotebookMoveCellUp => "Notebook: Move Cell Up",
            NotebookMoveCellDown => "Notebook: Move Cell Down",
            NotebookToCode => "Notebook: Change Cell to Code",
            NotebookToMarkdown => "Notebook: Change Cell to Markdown",
            NotebookSplitCell => "Notebook: Split Cell",
            NotebookMergeNext => "Notebook: Merge Cell with Next",
            NotebookSelectNext => "Notebook: Select Next Cell",
            NotebookSelectPrev => "Notebook: Select Previous Cell",
            InteractiveShow => "Python Interactive: Open Window",
            InteractiveRunCell => "Python Interactive: Run Cell",
            InteractiveRunAbove => "Python Interactive: Run Cells Above",
            InteractiveRunBelow => "Python Interactive: Run Cell and Below",
            InteractiveRunCellAndAdvance => "Python Interactive: Run Cell and Advance",
            InteractiveExport => "Python Interactive: Export as Notebook",
            ToggleWordWrap => "Toggle Word Wrap",
            ToggleVimMode => "Toggle Vim Mode",
            ToggleTheme => "Toggle Light/Dark Theme",
            ZoomIn => "Zoom In",
            ZoomOut => "Zoom Out",
            ZoomReset => "Reset Zoom",
            ToggleFullScreen => "View: Toggle Full Screen",
            ToggleZenMode => "View: Toggle Zen Mode",
            ToggleScreencastMode => "Developer: Toggle Screencast Mode",
            ToggleCenteredLayout => "View: Toggle Centered Layout",
            ToggleSidebarPosition => "View: Toggle Primary Side Bar Position",
            ToggleSecondarySidebar => "View: Toggle Secondary Side Bar Visibility",
            MovePanelLeft => "View: Move Panel Left",
            MovePanelRight => "View: Move Panel Right",
            MovePanelBottom => "View: Move Panel To Bottom",
            MovePanelTop => "View: Move Panel To Top",
            TogglePanelPosition => "View: Toggle Panel Position",
            ToggleMaximizedPanel => "View: Toggle Maximized Panel",
            AlignPanelCenter => "View: Set Panel Alignment to Center",
            AlignPanelJustify => "View: Set Panel Alignment to Justify",
            AlignPanelLeft => "View: Set Panel Alignment to Left",
            AlignPanelRight => "View: Set Panel Alignment to Right",
            ActivityBarSide => "View: Show Activity Bar at the Side",
            ActivityBarTop => "View: Show Activity Bar at the Top",
            ActivityBarHidden => "View: Hide Activity Bar",
            MoveView => "View: Move View...",
            MoveViewTo(_) => "View: Move View To...",
            MoveViewToNewWindow => "View: Move View into New Window",
            MoveViewBackToMain => "View: Move View Back to Main Window",
            DetachView(_) => "Move into New Window",
            AttachView(_) => "Move Back to Main Window",
            MoveViewPlace(..) => "View: Move View",
            ResetViewLocations => "View: Reset View Locations",
            GoToFile => "Go to File...",
            ShowCommands => "Show All Commands",
            FindInFiles => "Find in Files",
            NewSearchEditor => "Search Editor: New Search Editor",
            OpenSearchEditor => "Search Editor: Open Results in Editor",
            RerunSearchEditorSearch => "Search Editor: Search Again",
            ToggleSearchEditorContextLines => "Search Editor: Toggle Context Lines",
            ToggleSearchEditorCaseSensitive => "Search Editor: Toggle Match Case",
            ToggleSearchEditorWholeWord => "Search Editor: Toggle Match Whole Word",
            ToggleSearchEditorRegex => "Search Editor: Toggle Use Regular Expression",
            GoToSymbol => "Go to Symbol in Editor...",
            GoToLine => "Go to Line...",
            GoToBracket => "Go to Bracket",
            GoTo(..) => "Go to Position",
            NextEditor => "Next Editor",
            PrevEditor => "Previous Editor",
            GoBack => "Go Back",
            GoForward => "Go Forward",
            GoToLastEditLocation => "Go to Last Edit Location",
            MarkStyle(s) => s.mark_label(),
            UnmarkStyle(s) => s.clear_label(),
            UnmarkAtCursor => "Clear Mark at Cursor",
            UnmarkAll => "Clear All Style Marks",
            ToggleBookmark => "Bookmarks: Toggle",
            LabelBookmark => "Bookmarks: Label...",
            NextBookmark => "Bookmarks: Jump to Next",
            PrevBookmark => "Bookmarks: Jump to Previous",
            ListBookmarks => "Bookmarks: List...",
            ClearBookmarks => "Bookmarks: Clear All",
            GoToBookmark(..) => "Bookmarks: Jump",
            PinFileToHotkey => "File Hotkeys: Pin Current File",
            EditHotkeyFiles => "File Hotkeys: Edit List...",
            OpenHotkeyFile(slot) => match slot {
                1 => "File Hotkeys: Open File 1",
                2 => "File Hotkeys: Open File 2",
                3 => "File Hotkeys: Open File 3",
                4 => "File Hotkeys: Open File 4",
                5 => "File Hotkeys: Open File 5",
                6 => "File Hotkeys: Open File 6",
                7 => "File Hotkeys: Open File 7",
                8 => "File Hotkeys: Open File 8",
                _ => "File Hotkeys: Open File 9",
            },
            JumpToVisible => "Jump to Visible Word",
            ShowTodos => "Search: Find TODO and FIXME Comments",
            SetWindowColor => "Window: Set Color...",
            SetWindowColorTo(_) => "Window: Set Color",
            ZoomInEditor => "View: Zoom In Editor Group",
            ZoomOutEditor => "View: Zoom Out Editor Group",
            ZoomResetEditor => "View: Reset Editor Group Zoom",
            SaveLayout => "Layouts: Save Open Editors As...",
            SwitchLayout => "Layouts: Switch...",
            DeleteLayout => "Layouts: Delete...",
            OpenLayout(_) => "Layouts: Switch",
            RemoveLayout(_) => "Layouts: Delete",
            ReopenClosed => "Reopen Closed Editor",
            KeepEditor => "Keep Editor Open",
            CloseEditorsToTheRight => "View: Close Editors to the Right in Group",
            CloseSavedEditors => "View: Close Saved Editors in Group",
            CopyActivePath => "File: Copy Path of Active File",
            CopyActiveRelativePath => "File: Copy Relative Path of Active File",
            RevealActiveFile => "Reveal Active File in Explorer",
            FindInFolder(_) => "Find in Folder...",
            CountLines(_) => "Count Lines",
            OpenInTerminal(_) => "Open in Integrated Terminal",
            ShowAllEditors => "View: Show All Editors By Most Recently Used",
            QuickOpenView => "View: Open View...",
            QuickOpenTerminal => "Terminal: Switch Active Terminal",
            SelectAndStartDebugging => "Debug: Select and Start Debugging",
            FocusTerminal(_) => "Focus Terminal",
            ShowView(_) => "Open View",
            StartDebuggingWith(_) => "Start Debugging",
            NextChange => "Go to Next Change",
            PrevChange => "Go to Previous Change",
            ShowNextChange => "Show Next Change",
            ShowPrevChange => "Show Previous Change",
            AccessibleDiffViewerNext => "Accessible Diff Viewer: Go to Next Difference",
            AccessibleDiffViewerPrev => "Accessible Diff Viewer: Go to Previous Difference",
            ToggleInlineDiff => "Toggle Inline View",
            ToggleIgnoreTrimWhitespace => "Toggle Ignore Trim Whitespace",
            ToggleUnchangedRegions => "Diff: Toggle Collapse Unchanged Regions",
            MarkdownPreview => "Markdown: Open Preview",
            OpenInLogViewer => "View: Open Active File in Log Viewer",
            ReopenInHexEditor => "View: Reopen Active File in Hex Editor",
            ToggleTableView => "CSV: Toggle Table View",
            MarkdownPreviewSide => "Markdown: Open Preview to the Side",
            MarkdownToggleBold => "Markdown: Toggle Bold",
            MarkdownToggleItalic => "Markdown: Toggle Italic",
            MarkdownToggleStrikethrough => "Markdown: Toggle Strikethrough",
            MarkdownToggleCodeSpan => "Markdown: Toggle Code Span",
            MarkdownFormatTable => "Markdown: Format Table",
            MarkdownCreateToc => "Markdown: Create Table of Contents",
            MarkdownUpdateToc => "Markdown: Update Table of Contents",
            StageHunk => "Stage Hunk",
            RevertHunk => "Revert Hunk",
            UnstageHunk => "Unstage Hunk",
            StageSelectedRanges => "Stage Selected Lines",
            RevertSelectedRanges => "Revert Selected Lines",
            UnstageSelectedRanges => "Unstage Selected Lines",
            CommitSelectedLines => "Commit Selected Lines...",
            MergeOpen | OpenMerge(_) => "Merge Editor: Open",
            MergeAcceptIncoming => "Merge Editor: Accept Incoming",
            MergeAcceptCurrent => "Merge Editor: Accept Current",
            MergeAcceptBoth => "Merge Editor: Accept Both",
            MergeAcceptAllIncoming => "Merge Editor: Accept All Incoming",
            MergeAcceptAllCurrent => "Merge Editor: Accept All Current",
            MergeNextConflict => "Merge Editor: Go to Next Unresolved Conflict",
            MergePrevConflict => "Merge Editor: Go to Previous Unresolved Conflict",
            MergeToggleBase => "Merge Editor: Show Base",
            MergeComplete => "Merge Editor: Complete Merge",
            ReviewPullRequest(_) | PickPullRequestReview => "Pull Request: Review in Diff",
            AddReviewComment => "Pull Request: Add Comment on Line",
            GoToDefinition => "Go to Definition",
            PeekDefinition => "Peek Definition",
            GoToDeclaration => "Go to Declaration",
            GoToTypeDefinition => "Go to Type Definition",
            GoToImplementation => "Go to Implementations",
            FindReferences => "Find All References",
            GoToWorkspaceSymbol => "Go to Symbol in Workspace...",
            ShowCallHierarchy => "Show Call Hierarchy",
            ShowTypeHierarchy => "Show Type Hierarchy",
            ShowHover => "Show Hover",
            ShowColorPicker => "Show Color Picker",
            TriggerSuggest => "Trigger Suggest",
            TriggerParameterHints => "Trigger Parameter Hints",
            TriggerInlineSuggestion => "Trigger Inline Suggestion",
            SuggestNextEdit => "Suggest Next Edit",
            RenameSymbol => "Rename Symbol",
            QuickFix => "Quick Fix...",
            OrganizeImports => "Organize Imports",
            FixAll => "Fix All",
            FormatDocument => "Format Document",
            FormatSelection => "Format Selection",
            InlineChat => "Inline Chat: Start",
            ShowProblems => "Problems",
            RestartLanguageServers => "Restart Language Servers",
            InstallLanguageServer | InstallServer(..) => "Install Language Server...",
            DeclineServer(_) => "Do Not Offer This Language Server",
            ShowAssembly => "View: Open Assembly to the Side",
            SelectPythonInterpreter => "Python: Select Interpreter",
            SetPythonInterpreter(_) => "Python: Use Interpreter",
            BrowsePythonInterpreter => "Python: Enter Interpreter Path...",
            NewTerminal => "New Terminal",
            NewTerminalWith(_) => "New Terminal",
            SplitTerminal => "Split Terminal",
            KillTerminal => "Kill Terminal",
            ScrollToPrevMark => "Terminal: Scroll to Previous Command",
            ScrollToNextMark => "Terminal: Scroll to Next Command",
            RunRecentLine => "Terminal: Run Recent Command...",
            RunCommandLine(_) => "Terminal: Run Command",
            CopyLastCommandOutput => "Terminal: Copy Last Command Output",
            RenameTerminal => "Terminal: Rename...",
            ChangeTerminalColor => "Terminal: Change Color...",
            SetTerminalColor(_) => "Terminal: Set Color",
            NewTerminalInEditor => "Terminal: Create New Terminal in Editor Area",
            MoveTerminalToEditor => "Terminal: Move Terminal into Editor Area",
            MoveTerminalToPanel => "Terminal: Move Terminal into Panel",
            ClearRestoredHistory => "Terminal: Clear Restored History",
            RunFile => "Run File",
            RunTask(_) => "Run Task",
            RunTaskPicker => "Tasks: Run Task...",
            RunBuildTask => "Tasks: Run Build Task",
            RunTestTask => "Tasks: Run Test Task",
            RerunLastTask => "Tasks: Rerun Last Task",
            RestRequest => "Rest Client: Send Request",
            RestRerun => "Rest Client: Rerun Last Request",
            RestCancel => "Rest Client: Cancel Request",
            TerminateTask => "Tasks: Terminate Task...",
            ShowRunningTasks => "Tasks: Show Running Tasks",
            ConfigureDefaultBuildTask => "Tasks: Configure Default Build Task...",
            OpenTasksJson => "Tasks: Open tasks.json",
            RunTaskLabel(_) => "Tasks: Run Task",
            TerminateTaskLabel(_) => "Tasks: Terminate Task",
            RevealTask(_) => "Tasks: Show Task",
            SetDefaultBuild(_) => "Tasks: Set Default Build Task",
            Git(op) | GitAt(op, _) => op.label(),
            StartDebugging => "Start Debugging",
            RunWithoutDebugging => "Run Without Debugging",
            StopDebugging => "Stop Debugging",
            RestartDebugging => "Restart Debugging",
            PauseDebugging => "Pause",
            StepOver => "Step Over",
            StepInto => "Step Into",
            RunToCursor => "Debug: Run to Cursor",
            JumpToCursor => "Debug: Jump to Cursor",
            StepOut => "Step Out",
            ToggleBreakpoint => "Toggle Breakpoint",
            EditBreakpoint => "Edit Breakpoint Condition...",
            AddFunctionBreakpoint => "Debug: Add Function Breakpoint…",
            BreakOnValueChange => "Debug: Break on Value Change",
            RemoveAllBreakpoints => "Remove All Breakpoints",
            AddWatch => "Debug: Add Watch Expression",
            AddConfiguration => "Debug: Add Configuration...",
            EditLaunchForm => "Debug: Edit Configuration in a Form...",
            EditTaskForm => "Tasks: Edit Task in a Form...",
            RunForm(..) => "Run: Edit in a Form",
            NewScratch => "Scratch: New Scratch File...",
            NewScratchAs(_) => "Scratch: New",
            OpenScratch => "Scratch: Open Scratch File...",
            ToggleOpenEditorsTree => "View: Toggle Open Editors Tree",
            OpenDisassembly => "Debug: Open Disassembly View",
            OpenMemory => "Debug: Open Memory View...",
            OpenArrayView => "Debug: Open Array View",
            OpenProfile => "Profile: Open Results File...",
            ClearProfile => "Profile: Clear Results",
            AttachProcess(_) => "Debug: Attach to Process",
            RunAllTests => "Test: Run All Tests",
            RunFailedTests => "Test: Run Failed Tests",
            RunTestAtCursor => "Test: Run Test at Cursor",
            DebugTestAtCursor => "Test: Debug Test at Cursor",
            RerunLastTestRun => "Test: Rerun Last Run",
            CancelTestRun => "Test: Cancel Test Run",
            RefreshTests => "Test: Refresh Tests",
            ShowTestOutput => "Test: Show Output",
            RunAllTestsWithCoverage => "Test: Run All Tests with Coverage",
            ToggleCoverageDisplay => "Test: Toggle Coverage Display",
            ShowOutput => "Output: Show Output",
            ShowOutputChannels => "Output: Show Output Channels...",
            ClearOutput => "Output: Clear Output",
            OpenOutputInEditor => "Output: Open Output in Editor",
            SelectOutputChannel(_) => "Output: Select Output Channel",
            ShowNotifications => "Notifications: Show Notifications",
            ClearNotifications => "Notifications: Clear All Notifications",
            ToggleDoNotDisturb => "Notifications: Toggle Do Not Disturb",
            FocusNotification => "Notifications: Focus Notification Toast",
            FocusNextRegion => "View: Focus Next Part",
            FocusPrevRegion => "View: Focus Previous Part",
            ToggleTabFocus => "Toggle Tab Key Moves Focus",
            ShowAccessibilityHelp => "Accessibility: Show Accessibility Help",
            AnnounceCursorPosition => "Accessibility: Announce Cursor Position",
            ToggleScreenReaderMode => "Accessibility: Toggle Screen Reader Optimized Mode",
            GitSync => "Synchronize Changes",
            RefreshExplorer => "Refresh Explorer",
            CutFiles => "File: Cut",
            CopyFiles => "File: Copy",
            PasteFiles => "File: Paste",
            CloseAllEditors => "File: Close All Editors",
            ShowTab(..) => "Show Editor",
            CloseTab(..) => "Close Editor",
            FilterExplorer => "Explorer: Filter",
            ToggleFileNesting => "Explorer: Toggle File Nesting",
            FocusOpenEditors => "Explorer: Focus on Open Editors View",
            PathChanged(..) => "Path Changed",
            About => "About Halo",
            RestartToUpdate => "Restart to Update",
            ShowReleaseNotes => "Help: Show Release Notes",
            InstallInPath | ConfirmInstallInPath => "Shell Command: Install 'halo' command in PATH",
            OpenWithLiveServer | OpenWithLiveServerAt(_) => "Live Server: Open with Live Server",
            StopLiveServer => "Live Server: Stop Live Server",
            LiveShareStart => "Live Share: Start Session",
            LiveShareStop => "Live Share: Stop Session",
            LiveShareJoin => "Live Share: Join Session...",
            LiveShareCopyCode => "Live Share: Copy Join Code",
            LiveShareFollow | LiveShareFollowId(_) => "Live Share: Follow Participant...",
            LiveShareRemove(_) => "Live Share: Remove Participant",
        }
    }
}

#[cfg(test)]
mod tests {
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
