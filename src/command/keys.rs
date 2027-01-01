use super::*;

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

pub(super) fn types_with_option(shortcut: &KeyboardShortcut) -> bool {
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

pub fn outranked(i: &egui::InputState, binding: &Binding, list: &[Binding], keys: &Map<String, Value>) -> bool {
    let (key, held) = (binding.shortcut.logical_key, i.modifiers);
    let exact = |b: &Binding| b.shortcut.logical_key == key && held.matches_exact(b.shortcut.modifiers);
    !held.matches_exact(binding.shortcut.modifiers) && i.key_pressed(key) && list.iter().any(|b| b.scope == Scope::Editor && b.chord.is_none() && exact(b) && b.active(keys))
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

pub(super) fn build(mut bindings: Vec<Binding>, user: &[Entry]) -> (Vec<Binding>, Vec<String>) {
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
