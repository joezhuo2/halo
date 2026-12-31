use crate::command::{self, Command, Entry};
use crate::layers::{self, Layer};
use crate::settings::{self, Settings};
use crate::theme::Theme;
use crate::when::Expr;
use crate::{jsonc, shortcuts, ui};
use eframe::egui::{self, FontId, RichText, ScrollArea, Sense, Ui, vec2};
use fancy_regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::mpsc::{Receiver, channel};

type Library = BTreeMap<String, BTreeMap<String, String>>;

const PRODUCTS: [(&str, &str, &str); 4] =
    [("VS Code", "Code", ".vscode"), ("VS Code Insiders", "Code - Insiders", ".vscode-insiders"), ("VSCodium", "VSCodium", ".vscode-oss"), ("Cursor", "Cursor", ".cursor")];

const SECTIONS: [&str; 3] = ["Settings", "Keyboard shortcuts", "Snippets"];

const CONTEXTS: &[&str] = &[
    "editorTextFocus", "editorFocus", "terminalFocus", "inDebugMode", "debugState", "filesExplorerFocus", "listFocus", "sideBarVisible", "sideBarFocus",
    "panelVisible", "panelFocus", "auxiliaryBarVisible", "panelPosition", "panelMaximized", "inZenMode", "isCenteredLayout", "isFullscreen", "inputFocus",
    "textInputFocus", "inQuickOpen", "searchViewletFocus", "isWindows", "isLinux", "isMac", "config.terminal.integrated.sendKeybindingsToShell",
    "editorHasSelection", "editorHasMultipleSelections", "editorReadonly", "editorLangId", "resourceFilename", "resourceExtname", "findWidgetVisible",
    "suggestWidgetVisible", "inDiffEditor", "inSearchEditor", "notebookEditorFocus", "jupyter.hascodecells",
];

const COMMANDS: &[(&str, &str)] = &[
    ("workbench.action.files.newUntitledFile", "newFile"),
    ("workbench.action.newWindow", "newWindow"),
    ("workbench.action.files.openFile", "openFile"),
    ("workbench.action.files.openFolder", "openFolder"),
    ("workbench.action.openRecent", "openRecent"),
    ("workbench.action.files.save", "save"),
    ("workbench.action.files.saveAs", "saveAs"),
    ("workbench.action.files.saveAll", "saveAll"),
    ("saveAll", "saveAll"),
    ("workbench.action.closeActiveEditor", "closeEditor"),
    ("workbench.action.closeAllEditors", "closeAllEditors"),
    ("workbench.action.closeFolder", "closeFolder"),
    ("workbench.action.closeGroup", "closeGroup"),
    ("workbench.action.reopenClosedEditor", "reopenClosed"),
    ("workbench.action.keepEditor", "keepEditor"),
    ("workbench.action.openSettings", "openSettings"),
    ("workbench.action.openSettingsJson", "openSettingsJson"),
    ("workbench.action.openGlobalKeybindings", "openKeybindings"),
    ("workbench.action.openSnippets", "openSnippets"),
    ("workbench.action.selectTheme", "selectTheme"),
    ("workbench.action.quit", "exit"),
    ("editor.action.clipboardCutAction", "cut"),
    ("editor.action.clipboardCopyAction", "copy"),
    ("editor.action.clipboardPasteAction", "paste"),
    ("actions.find", "find"),
    ("editor.action.startFindReplaceAction", "replace"),
    ("editor.action.commentLine", "toggleComment"),
    ("editor.action.blockComment", "toggleBlockComment"),
    ("editor.action.moveLinesUpAction", "moveLineUp"),
    ("editor.action.moveLinesDownAction", "moveLineDown"),
    ("editor.action.copyLinesUpAction", "copyLineUp"),
    ("editor.action.copyLinesDownAction", "copyLineDown"),
    ("editor.action.deleteLines", "deleteLine"),
    ("editor.action.joinLines", "joinLines"),
    ("editor.action.insertLineBefore", "insertLineAbove"),
    ("editor.action.insertLineAfter", "insertLineBelow"),
    ("editor.fold", "fold"),
    ("editor.unfold", "unfold"),
    ("editor.foldAll", "foldAll"),
    ("editor.unfoldAll", "unfoldAll"),
    ("editor.foldRecursively", "foldRecursively"),
    ("editor.unfoldRecursively", "unfoldRecursively"),
    ("editor.foldAllBlockComments", "foldAllBlockComments"),
    ("editor.foldLevel1", "foldLevel1"),
    ("editor.foldLevel2", "foldLevel2"),
    ("editor.foldLevel3", "foldLevel3"),
    ("editor.foldLevel4", "foldLevel4"),
    ("editor.foldLevel5", "foldLevel5"),
    ("editor.foldLevel6", "foldLevel6"),
    ("editor.foldLevel7", "foldLevel7"),
    ("editor.action.sortLinesAscending", "sortLinesAscending"),
    ("editor.action.sortLinesDescending", "sortLinesDescending"),
    ("editor.action.removeDuplicateLines", "removeDuplicateLines"),
    ("editor.action.reverseLines", "reverseLines"),
    ("editor.action.transformToUppercase", "transformToUppercase"),
    ("editor.action.transformToLowercase", "transformToLowercase"),
    ("editor.action.transformToTitlecase", "transformToTitlecase"),
    ("editor.action.transformToSnakecase", "transformToSnakecase"),
    ("editor.action.transformToCamelcase", "transformToCamelcase"),
    ("editor.action.transformToKebabcase", "transformToKebabcase"),
    ("editor.action.rename", "renameSymbol"),
    ("editor.action.quickFix", "quickFix"),
    ("editor.action.organizeImports", "organizeImports"),
    ("editor.action.fixAll", "fixAll"),
    ("editor.action.formatDocument", "formatDocument"),
    ("editor.action.formatSelection", "formatSelection"),
    ("deleteWordPartLeft", "deleteWordPartLeft"),
    ("deleteWordPartRight", "deleteWordPartRight"),
    ("editor.action.selectAll", "selectAll"),
    ("editor.action.insertCursorAbove", "addCursorAbove"),
    ("editor.action.insertCursorBelow", "addCursorBelow"),
    ("editor.action.insertCursorAtEndOfEachLineSelected", "addCursorsToLineEnds"),
    ("editor.action.addSelectionToNextFindMatch", "selectNextOccurrence"),
    ("editor.action.moveSelectionToNextFindMatch", "moveSelectionToNextFindMatch"),
    ("editor.action.selectHighlights", "selectAllOccurrences"),
    ("editor.action.changeAll", "selectAllOccurrences"),
    ("editor.action.smartSelect.expand", "expandSelection"),
    ("editor.action.smartSelect.shrink", "shrinkSelection"),
    ("editor.action.selectToBracket", "selectToBracket"),
    ("editor.action.jumpToBracket", "goToBracket"),
    ("editor.action.toggleColumnSelection", "toggleColumnSelection"),
    ("workbench.view.explorer", "showExplorer"),
    ("workbench.view.scm", "showSourceControl"),
    ("workbench.view.debug", "showRunAndDebug"),
    ("workbench.view.testing.focus", "showTesting"),
    ("workbench.view.search", "findInFiles"),
    ("workbench.action.findInFiles", "findInFiles"),
    ("workbench.action.toggleSidebarVisibility", "toggleSidebar"),
    ("workbench.action.togglePanel", "togglePanel"),
    ("workbench.action.toggleAuxiliaryBar", "toggleSecondarySidebar"),
    ("workbench.action.toggleSidebarPosition", "toggleSidebarPosition"),
    ("workbench.action.toggleMaximizedPanel", "toggleMaximizedPanel"),
    ("workbench.action.toggleZenMode", "toggleZenMode"),
    ("workbench.action.toggleFullScreen", "toggleFullScreen"),
    ("workbench.action.toggleCenteredLayout", "toggleCenteredLayout"),
    ("workbench.action.splitEditor", "splitEditor"),
    ("workbench.action.splitEditorRight", "splitEditor"),
    ("workbench.action.splitEditorDown", "splitEditorDown"),
    ("workbench.action.splitEditorLeft", "splitEditorLeft"),
    ("workbench.action.splitEditorUp", "splitEditorUp"),
    ("workbench.action.focusLeftGroup", "focusGroupLeft"),
    ("workbench.action.focusRightGroup", "focusGroupRight"),
    ("workbench.action.focusAboveGroup", "focusGroupUp"),
    ("workbench.action.focusBelowGroup", "focusGroupDown"),
    ("workbench.action.moveEditorToLeftGroup", "moveEditorLeft"),
    ("workbench.action.moveEditorToRightGroup", "moveEditorRight"),
    ("workbench.action.moveEditorToAboveGroup", "moveEditorUp"),
    ("workbench.action.moveEditorToBelowGroup", "moveEditorDown"),
    ("workbench.action.toggleMaximizeEditorGroup", "toggleMaximizeGroup"),
    ("editor.action.toggleMinimap", "toggleMinimap"),
    ("editor.action.toggleWordWrap", "toggleWordWrap"),
    ("workbench.action.zoomIn", "zoomIn"),
    ("workbench.action.zoomOut", "zoomOut"),
    ("workbench.action.zoomReset", "zoomReset"),
    ("editor.action.fontZoomIn", "zoomInEditor"),
    ("editor.action.fontZoomOut", "zoomOutEditor"),
    ("editor.action.fontZoomReset", "zoomResetEditor"),
    ("workbench.actions.view.problems", "showProblems"),
    ("workbench.action.output.toggleOutput", "showOutput"),
    ("markdown.showPreview", "markdownPreview"),
    ("markdown.showPreviewToSide", "markdownPreviewSide"),
    ("workbench.action.quickOpen", "goToFile"),
    ("workbench.action.showCommands", "showCommands"),
    ("workbench.action.gotoSymbol", "goToSymbol"),
    ("workbench.action.showAllSymbols", "goToWorkspaceSymbol"),
    ("workbench.action.gotoLine", "goToLine"),
    ("workbench.action.nextEditor", "nextEditor"),
    ("workbench.action.previousEditor", "prevEditor"),
    ("workbench.action.nextEditorInGroup", "nextEditor"),
    ("workbench.action.previousEditorInGroup", "prevEditor"),
    ("workbench.action.navigateBack", "goBack"),
    ("workbench.action.navigateForward", "goForward"),
    ("workbench.action.navigateToLastEditLocation", "goToLastEditLocation"),
    ("editor.action.dirtydiff.next", "showNextChange"),
    ("editor.action.dirtydiff.previous", "showPrevChange"),
    ("workbench.action.editor.nextChange", "nextChange"),
    ("workbench.action.editor.previousChange", "prevChange"),
    ("editor.action.revealDefinition", "goToDefinition"),
    ("editor.action.peekDefinition", "peekDefinition"),
    ("editor.action.revealDeclaration", "goToDeclaration"),
    ("editor.action.goToTypeDefinition", "goToTypeDefinition"),
    ("editor.action.goToImplementation", "goToImplementation"),
    ("editor.action.goToReferences", "findReferences"),
    ("references-view.findReferences", "findReferences"),
    ("references-view.showCallHierarchy", "showCallHierarchy"),
    ("references-view.showTypeHierarchy", "showTypeHierarchy"),
    ("editor.action.showHover", "showHover"),
    ("editor.action.triggerSuggest", "triggerSuggest"),
    ("editor.action.triggerParameterHints", "triggerParameterHints"),
    ("workbench.action.debug.start", "startDebugging"),
    ("workbench.action.debug.run", "runWithoutDebugging"),
    ("workbench.action.debug.stop", "stopDebugging"),
    ("workbench.action.debug.restart", "restartDebugging"),
    ("workbench.action.debug.pause", "pauseDebugging"),
    ("workbench.action.debug.stepOver", "stepOver"),
    ("workbench.action.debug.stepInto", "stepInto"),
    ("workbench.action.debug.stepOut", "stepOut"),
    ("editor.debug.action.runToCursor", "runToCursor"),
    ("editor.debug.action.toggleBreakpoint", "toggleBreakpoint"),
    ("workbench.action.tasks.runTask", "runTaskPicker"),
    ("workbench.action.tasks.build", "runBuildTask"),
    ("workbench.action.tasks.test", "runTestTask"),
    ("workbench.action.tasks.reRunTask", "rerunLastTask"),
    ("workbench.action.tasks.terminate", "terminateTask"),
    ("testing.runAll", "runAllTests"),
    ("testing.reRunFailTests", "runFailedTests"),
    ("testing.runAtCursor", "runTestAtCursor"),
    ("testing.debugAtCursor", "debugTestAtCursor"),
    ("workbench.action.terminal.new", "newTerminal"),
    ("workbench.action.terminal.split", "splitTerminal"),
    ("workbench.action.terminal.kill", "killTerminal"),
    ("workbench.action.terminal.rename", "renameTerminal"),
    ("workbench.action.createTerminalEditor", "newTerminalInEditor"),
];

static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"-----BEGIN [A-Z ]*PRIVATE KEY|\b(?:sk|pk|rk)[-_][A-Za-z0-9_-]{16,}|\bgh[pousr]_[A-Za-z0-9]{20,}|\bgithub_pat_[A-Za-z0-9_]{20,}|\bglpat-[A-Za-z0-9_-]{16,}",
        r"|\bAKIA[0-9A-Z]{16}\b|\bxox[abprs]-[A-Za-z0-9-]{10,}|\bAIza[0-9A-Za-z_-]{30,}|\beyJ[A-Za-z0-9_-]{10,}\.eyJ|\bnpm_[A-Za-z0-9]{30,}|://[^/\s:@]+:[^/\s@$]+@",
        r#"|(?i)(?:password|passwd|secret|token|api[_-]?key)["']?\s*[=:]\s*["']?[A-Za-z0-9+/_-]{12,}|\bbearer\s+[A-Za-z0-9._~+/-]{16,}"#
    ))
    .unwrap()
});
static TRANSFORM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?<!\\)\$\{\w+/").unwrap());
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?<!\\)\$(?:([A-Za-z_]\w*)|\{([A-Za-z_]\w*)\})").unwrap());

fn secret(text: &str) -> bool {
    TOKENS.is_match(text).unwrap_or(true)
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Source {
    name: &'static str,
    user: PathBuf,
    extensions: PathBuf,
}

fn sources_in(config: &Path, home: &Path) -> Vec<Source> {
    let used = |user: &Path| ["settings.json", "keybindings.json", "snippets"].iter().any(|name| user.join(name).exists());
    PRODUCTS
        .iter()
        .map(|(name, folder, extensions)| Source { name, user: config.join(folder).join("User"), extensions: home.join(extensions).join("extensions") })
        .filter(|source| used(&source.user))
        .collect()
}

fn sources() -> Vec<Source> {
    dirs::config_dir().map(|config| sources_in(&config, &dirs::home_dir().unwrap_or_default())).unwrap_or_default()
}

pub(crate) fn new_user(base: &Path) -> bool {
    !["last-version", "session.json", "settings.json", "keybindings.json", "snippets.json"].iter().any(|name| base.join(name).exists())
}

pub(crate) fn offer(ctx: &egui::Context) {
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let Some(source) = sources().into_iter().next() else { return };
        let text = format!("Import your settings, hotkeys and snippets from {}?", source.name);
        ui::notify_with(crate::notifications::Severity::Info, text, vec![("Import...".into(), Command::ImportVsCode)]);
        ctx.request_repaint();
    });
}

#[derive(Clone, Debug, PartialEq)]
enum What {
    Setting { lang: Option<String>, key: String, value: Value, theme: Option<PathBuf> },
    Key(Entry),
    Snippet { ext: String, prefix: String, body: String },
}

#[derive(Clone, Debug, PartialEq)]
struct Item {
    name: String,
    clash: bool,
    what: What,
}

impl Item {
    fn section(&self) -> usize {
        match self.what {
            What::Setting { .. } => 0,
            What::Key(_) => 1,
            What::Snippet { .. } => 2,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Plan {
    items: Vec<Item>,
    skipped: Vec<(usize, String, String)>,
    same: usize,
}

impl Plan {
    fn skip(&mut self, section: usize, name: impl Into<String>, why: impl Into<String>) {
        self.skipped.push((section, name.into(), why.into()));
    }

    fn put(&mut self, name: String, mine: Option<bool>, what: What) {
        match mine {
            Some(true) => self.same += 1,
            _ => self.items.push(Item { name, clash: mine.is_some(), what }),
        }
    }

    fn count(&self, section: usize) -> usize {
        self.items.iter().filter(|item| item.section() == section).count()
    }
}

fn object(text: Option<&str>) -> Result<Map<String, Value>, String> {
    match text.filter(|text| !text.trim_start_matches('\u{feff}').trim().is_empty()).map(jsonc::parse).transpose()? {
        Some(Value::Object(map)) => Ok(map),
        Some(_) => Err("it does not hold a JSON object".into()),
        None => Ok(Map::new()),
    }
}

fn list(text: Option<&str>) -> Result<Vec<Value>, String> {
    match text.filter(|text| !text.trim_start_matches('\u{feff}').trim().is_empty()).map(jsonc::parse).transpose()? {
        Some(Value::Array(list)) => Ok(list),
        Some(_) => Err("it does not hold a JSON list".into()),
        None => Ok(vec![]),
    }
}

fn builtin_theme(name: &str) -> Option<&'static str> {
    match name {
        "Default Dark Modern" | "Default Dark+" | "Visual Studio Dark" | "Dark Modern" | "Dark+" | "Dark (Visual Studio)" | "VS Code Dark" => Some("dark"),
        "Default Light Modern" | "Default Light+" | "Visual Studio Light" | "Light Modern" | "Light+" | "Light (Visual Studio)" | "VS Code Light" => Some("light"),
        "Default High Contrast" | "Dark High Contrast" => Some("hc-dark"),
        "Default High Contrast Light" | "Light High Contrast" => Some("hc-light"),
        _ => None,
    }
}

type Themes<'a> = &'a dyn Fn(&str) -> Result<(String, PathBuf), String>;

fn setting(code: &str, value: &Value, themes: Themes) -> Result<(String, Value, Option<PathBuf>), String> {
    const NONE: &str = "Halo has no such setting";
    let key = layers::halo_key(code).ok_or(NONE)?;
    match key {
        "ai_mcp_servers" | "database_connections" => return Err("it can hold passwords or keys, so it is never imported".into()),
        "auto_update" | "show_release_notes" => return Err("it is about updates of VS Code itself".into()),
        "terminals" => return Err("add terminal profiles in Halo's settings".into()),
        "icon_theme" => return Err("use Preferences: Import VS Code Icon Theme".into()),
        _ => {}
    }
    if secret(&value.to_string()) {
        return Err("the value looks like it holds a secret".into());
    }
    if key.ends_with("theme") {
        let name = value.as_str().unwrap_or_default();
        if let Some(name) = builtin_theme(name) {
            return Ok((key.into(), json!(name), None));
        }
        let (name, file) = themes(name)?;
        return Ok((key.into(), json!(name), Some(file)));
    }
    let new = layers::to_halo(key, value.clone());
    if key.ends_with("font_family") && new == "" && *value != "" {
        return Err("Halo did not find that font on this computer".into());
    }
    if key == "default_terminal" && Settings::default().terminal(new.as_str().unwrap_or_default()).is_none() {
        return Err("Halo has no terminal profile with that name".into());
    }
    let mut errors = vec![];
    match layers::valid(Map::from_iter([(key.to_owned(), new)]), "", &mut errors).remove(key) {
        Some(new) => Ok((key.into(), new, None)),
        None => Err("Halo does not support its value".into()),
    }
}

fn plan_settings(plan: &mut Plan, theirs: &Map<String, Value>, mine: &Map<String, Value>, themes: Themes) {
    let (plain, langs) = layers::split(mine);
    let mut one = |lang: Option<&str>, code: &str, value: &Value| {
        let name = lang.map_or(code.to_owned(), |lang| format!("[{lang}] {code}"));
        match setting(code, value, themes) {
            Ok((key, new, theme)) => {
                let old = lang.map_or(Some(&plain), |lang| langs.get(lang)).and_then(|map| map.get(&key));
                let mine = old.filter(|old| **old == new || lang.is_some() || !layers::is_default(&key, old)).map(|old| *old == new);
                plan.put(name, mine, What::Setting { lang: lang.map(str::to_owned), key, value: new, theme });
            }
            Err(why) => plan.skip(0, name, why),
        }
    };
    for (code, value) in theirs {
        match (code.strip_prefix('[').and_then(|code| code.strip_suffix(']')), value) {
            (Some(ids), Value::Object(block)) => ids.split("][").for_each(|id| block.iter().for_each(|(code, value)| one(Some(id.trim()), code, value))),
            _ => one(None, code, value),
        }
    }
}

fn unknown(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Const(_) => None,
        Expr::Key(key) | Expr::Eq(key, ..) | Expr::Matches(key, _) => (!CONTEXTS.contains(&key.as_str())).then_some(key),
        Expr::In(..) => Some("in"),
        Expr::Not(inner) => unknown(inner),
        Expr::And(a, b) | Expr::Or(a, b) => unknown(a).or_else(|| unknown(b)),
    }
}

fn keys_of(text: &str) -> Option<String> {
    let odd = |part: &str| if cfg!(target_os = "macos") { part == "ctrl" } else { matches!(part, "win" | "meta" | "cmd") };
    if text.to_lowercase().split(['+', ' ']).any(odd) {
        return None;
    }
    let keys: Option<Vec<_>> = text.split_whitespace().map(command::parse_key).collect();
    keys.filter(|keys| (1..=2).contains(&keys.len())).map(|keys| shortcuts::keys_text(&keys))
}

fn plan_keys(plan: &mut Plan, theirs: &[Value], mine: &[Entry]) {
    let commands: BTreeSet<String> = command::all().iter().map(Command::id).collect();
    let bound: BTreeSet<(String, String)> = command::defaults().iter().map(|b| (shortcuts::keys_text(&b.keys()), b.command.id())).collect();
    let mut lost = BTreeSet::new();
    for value in theirs {
        let text = |name: &str| value.get(name).and_then(Value::as_str).unwrap_or_default().trim().to_owned();
        let (key, id, when) = (text("key"), text("command"), text("when"));
        let name = format!("{key} for {id}");
        let (minus, id) = id.strip_prefix('-').map_or(("", id.as_str()), |id| ("-", id));
        let Some(id) = commands.get(id).map(String::as_str).or_else(|| COMMANDS.iter().find(|(code, _)| *code == id).map(|(_, halo)| *halo)) else {
            plan.skip(1, name, "Halo has no such command");
            continue;
        };
        let Some(key) = keys_of(&key) else {
            if minus.is_empty() {
                lost.insert(id.to_owned());
            }
            plan.skip(1, name, "Halo cannot use that key");
            continue;
        };
        if minus == "-" {
            if !bound.contains(&(key.clone(), id.to_owned())) {
                plan.skip(1, name, "that is not a default key in Halo");
                continue;
            }
        } else {
            if value.get("args").is_some_and(|args| !args.is_null()) {
                lost.insert(id.to_owned());
                plan.skip(1, name, "Halo's keys cannot pass arguments");
                continue;
            }
            match (when.is_empty(), crate::when::parse(&when)) {
                (true, _) => {}
                (_, Err(_)) => {
                    lost.insert(id.to_owned());
                    plan.skip(1, name, "Halo does not understand its \"when\" condition");
                    continue;
                }
                (_, Ok(expr)) => {
                    if let Some(key) = unknown(&expr) {
                        lost.insert(id.to_owned());
                        plan.skip(1, name, format!("its \"when\" condition uses {key}, which Halo does not have"));
                        continue;
                    }
                }
            }
        }
        let entry = Entry { key, command: format!("{minus}{id}"), when: if minus == "-" { String::new() } else { when }, ..Default::default() };
        let twin = |old: &Entry| old.command == entry.command && old.when.trim() == entry.when && keys_of(&old.key).as_ref() == Some(&entry.key);
        let same = mine.iter().any(twin) || plan.items.iter().any(|item| matches!(&item.what, What::Key(old) if twin(old)));
        let on_key = |old: &Entry| keys_of(&old.key).as_ref() == Some(&entry.key);
        let taken = |old: &Entry| old.command.strip_prefix('-').map_or_else(|| on_key(old), |id| id == entry.command && (old.key.trim().is_empty() || on_key(old)));
        let taken = minus.is_empty() && mine.iter().any(taken);
        plan.put(name, (same || taken).then_some(same), What::Key(entry));
    }
    let clash: BTreeSet<String> = plan.items.iter().filter(|item| item.clash).filter_map(|item| if let What::Key(entry) = &item.what { Some(entry.command.clone()) } else { None }).collect();
    for mut item in std::mem::take(&mut plan.items) {
        if let What::Key(entry) = &item.what
            && let Some(id) = entry.command.strip_prefix('-')
        {
            if lost.contains(id) {
                plan.skip(1, item.name, "the new key of this command was not imported, so the old one stays");
                continue;
            }
            item.clash |= clash.contains(id);
        }
        plan.items.push(item);
    }
}

fn extensions(lang: &str) -> Vec<String> {
    let list: &[&str] = match lang {
        "rust" => &["rs"],
        "python" => &["py"],
        "typescript" => &["ts"],
        "typescriptreact" => &["tsx"],
        "javascript" => &["js", "mjs", "cjs"],
        "javascriptreact" => &["jsx"],
        "cpp" => &["cpp", "cc", "cxx", "hpp", "hh", "h"],
        "cuda-cpp" => &["cu", "cuh"],
        "csharp" => &["cs"],
        "fsharp" => &["fs"],
        "ruby" => &["rb"],
        "html" => &["html", "htm"],
        "markdown" => &["md"],
        "shellscript" => &["sh", "bash"],
        "yaml" => &["yaml", "yml"],
        "plaintext" => &["txt"],
        "powershell" => &["ps1"],
        "kotlin" => &["kt", "kts"],
        "perl" => &["pl"],
        "haskell" => &["hs"],
        "elixir" => &["ex", "exs"],
        "julia" => &["jl"],
        "latex" => &["tex"],
        "objective-c" => &["m"],
        other => return vec![other.to_owned()],
    };
    list.iter().map(|ext| ext.to_string()).collect()
}

fn plan_snippets(plan: &mut Plan, lang: Option<&str>, theirs: &Map<String, Value>, mine: &Library) {
    let lines = |value: Option<&Value>| match value {
        Some(Value::String(text)) => vec![text.clone()],
        Some(Value::Array(list)) => list.iter().filter_map(|line| line.as_str().map(str::to_owned)).collect(),
        _ => vec![],
    };
    for (title, value) in theirs {
        let (prefixes, body) = (lines(value.get("prefix")), lines(value.get("body")).join("\n"));
        if prefixes.is_empty() || body.is_empty() {
            plan.skip(2, title, "it has no prefix or no body");
            continue;
        }
        let variable = VARIABLE.captures(&body).ok().flatten().and_then(|found| found.get(1).or(found.get(2)).map(|name| name.as_str().to_owned()));
        let why = if secret(&body) {
            Some("it looks like it holds a secret".to_owned())
        } else if TRANSFORM.is_match(&body).unwrap_or(true) {
            Some("Halo's snippets have no regular expression transforms".to_owned())
        } else {
            variable.map(|name| format!("Halo does not fill in ${name}"))
        };
        if let Some(why) = why {
            plan.skip(2, title, why);
            continue;
        }
        let scope = value.get("scope").and_then(Value::as_str).unwrap_or_default();
        let langs: Vec<&str> = lang.into_iter().chain(scope.split(',').map(str::trim).filter(|id| lang.is_none() && !id.is_empty())).collect();
        let exts = if langs.is_empty() { vec!["*".to_owned()] } else { langs.into_iter().flat_map(extensions).collect() };
        for ext in exts {
            for prefix in &prefixes {
                let twin = |item: &&Item| matches!(&item.what, What::Snippet { ext: e, prefix: p, .. } if *e == ext && p == prefix);
                if plan.items.iter().find(twin).is_some() {
                    plan.skip(2, format!("{prefix} ({ext})"), "another snippet has the same prefix");
                    continue;
                }
                let old = mine.get(&ext).and_then(|map| map.get(prefix)).map(|old| *old == body);
                plan.put(format!("{prefix} ({ext})"), old, What::Snippet { ext: ext.clone(), prefix: prefix.clone(), body: body.clone() });
            }
        }
    }
}

fn my_settings(base: &Path) -> Result<(String, Map<String, Value>), String> {
    let text = jsonc::load(&base.join("settings.json"))?.unwrap_or_default();
    object(Some(&text)).map(|map| (text, map)).map_err(|error| format!("Halo's settings.json could not be read: {error}"))
}

fn my_keys(base: &Path) -> Result<Vec<Entry>, String> {
    let text = jsonc::load(&base.join("keybindings.json"))?;
    let value = list(text.as_deref()).map(Value::Array);
    value.and_then(|value| serde_json::from_value(value).map_err(|error| error.to_string())).map_err(|error| format!("Halo's keybindings.json could not be read: {error}"))
}

fn my_snippets(base: &Path) -> Result<(String, Library), String> {
    let text = jsonc::load(&base.join("snippets.json"))?.unwrap_or_default();
    let map = object(Some(&text)).and_then(|map| serde_json::from_value(Value::Object(map)).map_err(|error| error.to_string()));
    map.map(|map| (text, map)).map_err(|error| format!("Halo's snippets.json could not be read: {error}"))
}

fn make_plan(source: &Source, base: &Path) -> Plan {
    let mut plan = Plan::default();
    let read = |path: &Path| jsonc::load(path);
    let found = std::cell::OnceCell::new();
    let themes = |name: &str| {
        let list = found.get_or_init(|| crate::theme_import::contributions(&source.extensions, "themes"));
        let (.., path) = list.iter().find(|(label, ..)| label == name).ok_or("the theme was not found in the installed extensions")?;
        let theme = crate::theme_import::resolve(path).and_then(|theme| crate::theme_import::build(&theme).map(|_| theme)).map_err(|error| format!("the theme could not be read: {error}"))?;
        Ok((crate::theme_import::free_name(&theme, name, base), path.clone()))
    };
    let theirs = read(&source.user.join("settings.json")).and_then(|text| object(text.as_deref()));
    match theirs.and_then(|theirs| Ok((theirs, my_settings(base)?.1))) {
        Ok((theirs, mine)) => plan_settings(&mut plan, &theirs, &mine, &themes),
        Err(error) => plan.skip(0, "settings.json", error),
    }
    let theirs = read(&source.user.join("keybindings.json")).and_then(|text| list(text.as_deref()));
    match theirs.and_then(|theirs| Ok((theirs, my_keys(base)?))) {
        Ok((theirs, mine)) => plan_keys(&mut plan, &theirs, &mine),
        Err(error) => plan.skip(1, "keybindings.json", error),
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(source.user.join("snippets")).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
    files.sort();
    let mine = my_snippets(base);
    for file in files {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let lang = match name.rsplit_once('.') {
            Some((lang, "json")) => Some(lang),
            Some((_, "code-snippets")) => None,
            _ => continue,
        };
        let theirs = read(&file).and_then(|text| object(text.as_deref()));
        match (theirs, &mine) {
            (Ok(theirs), Ok((_, mine))) => plan_snippets(&mut plan, lang, &theirs, mine),
            (Err(error), _) => plan.skip(2, name, error),
            (_, Err(error)) => plan.skip(2, name, error.clone()),
        }
    }
    plan
}

fn write_settings(base: &Path, items: &[&Item]) -> Result<(), String> {
    let (text, mut raw) = my_settings(base)?;
    for item in items {
        let What::Setting { lang, key, value, theme } = &item.what else { continue };
        if let (Some(file), Some(name)) = (theme, value.as_str()) {
            crate::theme_import::import_as(file, base, name.to_owned())?;
        }
        layers::apply(&mut raw, Layer::User, lang.as_deref(), &[(key.clone(), Some(value.clone()))]);
    }
    settings::update(&base.join("settings.json"), &text, &raw).map_err(|error| format!("settings.json could not be written: {error}"))
}

fn write_keys(base: &Path, items: &[&Item]) -> Result<(), String> {
    let mut mine = my_keys(base)?;
    let new: Vec<&Entry> = items.iter().filter_map(|item| if let What::Key(entry) = &item.what { Some(entry) } else { None }).collect();
    mine.retain(|old| old.command.starts_with('-') || !new.iter().any(|entry| !entry.command.starts_with('-') && keys_of(&old.key).as_ref() == Some(&entry.key)));
    let undoes_new = |old: &Entry| {
        let same = |entry: &&Entry| old.key.trim().is_empty() || keys_of(&old.key).as_ref() == Some(&entry.key);
        old.command.strip_prefix('-').is_some_and(|id| new.iter().filter(|entry| entry.command == id).any(same))
    };
    let (mut all, rest): (Vec<Entry>, Vec<Entry>) = new.iter().copied().cloned().chain(mine).partition(undoes_new);
    all.extend(rest);
    command::store_entries(&base.join("keybindings.json"), &all).map_err(|error| format!("keybindings.json could not be written: {error}"))
}

fn write_snippets(base: &Path, items: &[&Item]) -> Result<(), String> {
    let (text, mut mine) = my_snippets(base)?;
    for item in items {
        if let What::Snippet { ext, prefix, body } = &item.what {
            mine.entry(ext.clone()).or_default().insert(prefix.clone(), body.clone());
        }
    }
    let map = mine.into_iter().map(|(ext, list)| (ext, json!(list))).collect();
    settings::update(&base.join("snippets.json"), &text, &map).map_err(|error| format!("snippets.json could not be written: {error}"))
}

fn apply(source: &str, plan: &Plan, base: &Path, on: [bool; 3], replace: bool) -> String {
    let code = |text: &str| format!("`{}`", text.replace(['`', '\n', '\r'], " "));
    let mut report = format!("# Imported from {source}\n");
    for (section, title) in SECTIONS.iter().enumerate() {
        let items: Vec<&Item> = plan.items.iter().filter(|item| item.section() == section).collect();
        let (take, kept): (Vec<&Item>, Vec<&Item>) = items.into_iter().partition(|item| on[section] && (replace || !item.clash));
        let write = [write_settings, write_keys, write_snippets][section];
        let done = if take.is_empty() { Ok(()) } else { write(base, &take) };
        report += &format!("\n## {title}\n\n");
        match &done {
            Ok(()) if take.is_empty() => report += "Nothing was imported.\n",
            Ok(()) => take.iter().for_each(|item| report += &format!("- {}\n", code(&item.name))),
            Err(error) => report += &format!("**Nothing was imported.** {error}\n"),
        }
        let left = kept.iter().map(|item| {
            let removal = matches!(&item.what, What::Key(entry) if entry.command.starts_with('-'));
            (item.name.as_str(), if !on[section] { "not selected" } else if removal { "the new key of this command was kept back" } else { "you already set this in Halo" })
        });
        let skipped: Vec<_> = left.chain(plan.skipped.iter().filter(|skip| skip.0 == section).map(|skip| (skip.1.as_str(), skip.2.as_str()))).collect();
        if !skipped.is_empty() {
            report += "\nSkipped:\n\n";
            skipped.iter().for_each(|(name, why)| report += &format!("- {}: {why}\n", code(name)));
        }
    }
    if plan.same > 0 {
        report += &format!("\n{} already the same in Halo.\n", if plan.same == 1 { "1 entry was".to_owned() } else { format!("{} entries were", plan.same) });
    }
    report
}

#[derive(Default)]
enum State {
    #[default]
    Closed,
    Looking(Receiver<Vec<Source>>),
    Reading(Receiver<Plan>),
    Ready(Plan),
    Writing(Receiver<String>),
}

#[derive(Default)]
pub(crate) struct Dialog {
    state: State,
    sources: Vec<Source>,
    at: usize,
    on: [bool; 3],
    replace: bool,
}

fn background<T: Send + 'static>(ctx: &egui::Context, work: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(work());
        ctx.request_repaint();
    });
    rx
}

impl Dialog {
    pub(crate) fn open(&mut self, ctx: &egui::Context) {
        if matches!(self.state, State::Closed) {
            *self = Self { state: State::Looking(background(ctx, sources)), on: [true; 3], ..Default::default() };
        }
    }

    fn read(&mut self, ctx: &egui::Context) {
        self.replace = false;
        self.state = match self.sources.get(self.at).cloned() {
            Some(source) => State::Reading(background(ctx, move || make_plan(&source, &settings::dir()))),
            None => State::Ready(Plan::default()),
        };
    }

    pub(crate) fn ui(&mut self, ctx: &egui::Context, theme: &Theme) -> Option<String> {
        match &self.state {
            State::Closed => return None,
            State::Looking(rx) => {
                if let Ok(found) = rx.try_recv() {
                    self.sources = found;
                    self.read(ctx);
                }
            }
            State::Reading(rx) => {
                if let Ok(plan) = rx.try_recv() {
                    self.state = State::Ready(plan);
                }
            }
            State::Writing(rx) => {
                if let Ok(report) = rx.try_recv() {
                    self.state = State::Closed;
                    return Some(report);
                }
            }
            State::Ready(_) => {}
        }
        let (mut choice, mut switch) = (None, None);
        let modal = ui::modal(ctx, "vscode_import", ui::Enter::Primary, |ui, keys| {
            ui::outline(ui);
            ui.set_width(400.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            let from = self.sources.get(self.at).map_or("VS Code", |source| source.name);
            ui.heading(format!("Import from {from}"));
            if self.sources.len() > 1 {
                egui::ComboBox::from_id_salt("vscode_import_source").selected_text(from).show_ui(ui, |ui| {
                    for (at, source) in self.sources.iter().enumerate() {
                        if ui.selectable_label(at == self.at, source.name).clicked() && at != self.at {
                            switch = Some(at);
                        }
                    }
                });
            }
            let mut total = 0;
            match &self.state {
                State::Ready(_) if self.sources.is_empty() => {
                    ui.label("No settings were found. Halo looked for VS Code, VS Code Insiders, VSCodium and Cursor in their default folders.");
                }
                State::Ready(plan) => total = choices(ui, theme, plan, &mut self.on, &mut self.replace),
                state => {
                    let text = if matches!(state, State::Writing(_)) { "Importing..." } else { "Reading..." };
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                        ui::spinner(ui, rect.center(), 6.0, theme.accent);
                        ui.label(text);
                    });
                }
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if matches!(self.state, State::Writing(_)) {
                    return;
                }
                if !self.sources.is_empty() && keys.primary(ui, "Import", total > 0) {
                    choice = Some(true);
                }
                if ui.button(if self.sources.is_empty() { "Close" } else { "Cancel" }).clicked() {
                    choice = Some(false);
                }
            });
        });
        if modal.should_close() && !matches!(self.state, State::Writing(_)) {
            choice = Some(false);
        }
        if let Some(at) = switch {
            self.at = at;
            self.read(ctx);
        }
        match choice {
            Some(true) => {
                if let State::Ready(plan) = std::mem::take(&mut self.state) {
                    let (name, on, replace) = (self.sources[self.at].name, self.on, self.replace);
                    self.state = State::Writing(background(ctx, move || apply(name, &plan, &settings::dir(), on, replace)));
                }
            }
            Some(false) => self.state = State::Closed,
            None => {}
        }
        None
    }
}

fn choices(ui: &mut Ui, theme: &Theme, plan: &Plan, on: &mut [bool; 3], replace: &mut bool) -> usize {
    for (section, title) in SECTIONS.iter().enumerate() {
        let count = plan.count(section);
        let mut off = false;
        let value = if count > 0 { &mut on[section] } else { &mut off };
        ui.add_enabled_ui(count > 0, |ui| ui::checkbox(ui, theme, value, format!("{title} ({count})")));
    }
    let clashes: Vec<&Item> = plan.items.iter().filter(|item| item.clash && on[item.section()]).collect();
    if !clashes.is_empty() {
        ui.add_space(4.0);
        ui::checkbox(ui, theme, replace, format!("Replace what you already set in Halo ({})", clashes.len()));
        let row = 20.0;
        ScrollArea::vertical().id_salt("vscode_import_clashes").max_height(row * 6.0).show_rows(ui, row - ui.spacing().item_spacing.y, clashes.len(), |ui, range| {
            for item in &clashes[range] {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), row - ui.spacing().item_spacing.y), Sense::hover());
                let at = rect.left_center() + vec2(24.0, 0.0);
                ui::fit(ui, at, egui::Align2::LEFT_CENTER, &item.name, FontId::proportional(ui::NOTE), theme.text_dim, rect.width() - 36.0);
            }
        });
    }
    let total = plan.items.iter().filter(|item| on[item.section()] && (*replace || !item.clash)).count();
    let note = match (plan.items.is_empty(), plan.skipped.len()) {
        (true, 0) => "There is nothing new to import.".to_owned(),
        (true, n) => format!("There is nothing new to import. Halo cannot use {n} of the entries."),
        (_, 0) => String::new(),
        (_, 1) => "Halo cannot use 1 other entry. A report lists it after the import.".to_owned(),
        (_, n) => format!("Halo cannot use {n} other entries. A report lists them after the import."),
    };
    if !note.is_empty() {
        ui.label(RichText::new(note).size(ui::NOTE).color(theme.text_dim));
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("halo-vscode-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("halo")).unwrap();
            Self(dir)
        }

        fn put(&self, name: &str, text: &str) {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn read(&self, name: &str) -> Value {
            jsonc::parse(&std::fs::read_to_string(self.0.join("halo").join(name)).unwrap()).unwrap()
        }

        fn halo(&self) -> PathBuf {
            self.0.join("halo")
        }

        fn plan(&self) -> (Source, Plan) {
            let source = sources_in(&self.0, &self.0).remove(0);
            let plan = make_plan(&source, &self.halo());
            (source, plan)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn why<'a>(plan: &'a Plan, name: &str) -> &'a str {
        plan.skipped.iter().find(|skip| skip.1.contains(name)).map_or_else(|| panic!("{name} is not skipped: {:?}", plan.skipped), |skip| skip.2.as_str())
    }

    #[test]
    fn every_mapped_command_and_context_exists() {
        let ids: Vec<String> = command::all().iter().map(Command::id).collect();
        for (code, halo) in COMMANDS {
            assert!(ids.iter().any(|id| id == halo), "{code} -> {halo}");
        }
        let names: BTreeSet<&str> = COMMANDS.iter().map(|(code, _)| *code).collect();
        assert_eq!(names.len(), COMMANDS.len());
    }

    #[test]
    fn finds_the_editors_that_have_settings_and_offers_only_to_new_users() {
        let folder = Folder::new("sources");
        assert!(sources_in(&folder.0, &folder.0).is_empty());
        folder.put("Cursor/User/settings.json", "{}");
        folder.put("VSCodium/User/snippets/rust.json", "{}");
        std::fs::create_dir_all(folder.0.join("Code/User")).unwrap();
        assert_eq!(sources_in(&folder.0, &folder.0).iter().map(|source| source.name).collect::<Vec<_>>(), ["VSCodium", "Cursor"]);
        assert!(new_user(&folder.halo()));
        folder.put("halo/session.json", "{}");
        assert!(!new_user(&folder.halo()), "an update of an older Halo is not a first start");
    }

    #[test]
    fn imports_settings_and_keeps_what_was_set_in_halo() {
        let folder = Folder::new("settings");
        folder.put(
            "Code/User/settings.json",
            r#"{ // mine
                "editor.tabSize": 2, "editor.fontSize": 16, "editor.wordWrap": "on", "workbench.colorTheme": "Default Light Modern",
                "[python][rust]": { "editor.tabSize": 8, "editor.quickSuggestions": false },
                "editor.minimap.enabled": "maybe", "http.proxy": "http://me:hunter2hunter2@host", "halo.ai.mcpServers": {"a": {"env": {"KEY": "topsecretvalue"}}},
                "python.defaultInterpreterPath": "sk-abcdefghijklmnopqrstuvwxyz",
            }"#,
        );
        folder.put("halo/settings.json", "{\n  // keep me\n  \"editor.fontSize\": 12,\n  \"word_wrap\": \"on\"\n}\n");
        let (source, plan) = folder.plan();
        assert_eq!((plan.count(0), plan.same), (5, 1), "{:?}", plan.items);
        assert_eq!(plan.items.iter().filter(|item| item.clash).map(|item| item.name.as_str()).collect::<Vec<_>>(), ["editor.fontSize"]);
        assert!(why(&plan, "minimap").contains("value") && why(&plan, "http.proxy").contains("no such") && why(&plan, "mcpServers").contains("never"));
        assert!(why(&plan, "defaultInterpreterPath").contains("secret") && why(&plan, "[rust] editor.quickSuggestions").contains("no such"));

        let report = apply(source.name, &plan, &folder.halo(), [true; 3], false);
        let now = folder.read("settings.json");
        assert_eq!((&now["editor.fontSize"], &now["tab_size"], &now["theme"], &now["[rust]"]["tab_size"], &now["[python]"]["tab_size"]), (&json!(12), &json!(2), &json!("light"), &json!(8), &json!(8)));
        assert!(std::fs::read_to_string(folder.halo().join("settings.json")).unwrap().contains("// keep me"));
        assert!(report.contains("- `editor.tabSize`") && report.contains("- `editor.fontSize`: you already set this in Halo"), "{report}");
        for hidden in ["hunter2", "topsecret", "sk-abc"] {
            assert!(!report.contains(hidden) && !now.to_string().contains(hidden), "{hidden}");
        }
        apply(source.name, &folder.plan().1, &folder.halo(), [true; 3], true);
        assert_eq!(folder.read("settings.json")["editor.fontSize"], 16);
        assert!(folder.plan().1.items.is_empty(), "a second import finds nothing new");
    }

    #[test]
    fn the_defaults_halo_writes_on_a_first_start_do_not_count_as_set_by_the_user() {
        let folder = Folder::new("defaults");
        folder.put("Code/User/settings.json", r#"{"editor.tabSize": 3, "editor.fontSize": 17, "workbench.colorTheme": "Default Light Modern"}"#);
        settings::write(&folder.halo().join("settings.json"), &Settings::default());
        assert!(!new_user(&folder.halo()));
        let raw = my_settings(&folder.halo()).unwrap().1;
        let set: Vec<String> = layers::split(&raw).0.into_iter().filter(|(key, value)| !layers::is_default(key, value)).map(|(key, _)| key).collect();
        assert!(set.is_empty(), "{set:?}");
        let (source, plan) = folder.plan();
        assert_eq!((plan.count(0), plan.items.iter().filter(|item| item.clash).count()), (3, 0), "{:?}", plan.items);
        apply(source.name, &plan, &folder.halo(), [true; 3], false);
        assert_eq!(folder.read("settings.json")["tab_size"], 3);
    }

    #[test]
    fn a_theme_with_the_file_name_of_another_one_gets_its_own_name() {
        let folder = Folder::new("same-theme");
        let theme = |color: &str| format!(r##"{{"type": "dark", "colors": {{"editor.background": "{color}", "editor.foreground": "#eeeeee"}}}}"##);
        folder.put("Code/User/settings.json", r#"{"workbench.colorTheme": "GitHub Dark"}"#);
        folder.put(".vscode/extensions/a.github/package.json", r#"{"contributes": {"themes": [{"label": "GitHub Dark", "path": "./dark.json"}]}}"#);
        folder.put(".vscode/extensions/a.github/dark.json", &theme("#101018"));
        folder.put("halo/themes/dark imported.json", &theme("#222222"));
        folder.put("halo/themes/GitHub Dark.json", &theme("#333333"));
        let (source, plan) = folder.plan();
        apply(source.name, &plan, &folder.halo(), [true; 3], false);
        assert_eq!(folder.read("settings.json")["theme"], "GitHub Dark 2");
        assert_eq!(folder.read("themes/GitHub Dark 2.json")["colors"]["editor.background"], "#101018");
        assert_eq!(folder.read("themes/GitHub Dark.json")["colors"]["editor.background"], "#333333");
        assert_eq!(folder.plan().1.same, 1, "the same theme is not imported again");
    }

    #[test]
    fn a_removed_key_stays_when_its_new_key_is_not_imported() {
        let folder = Folder::new("removed");
        let rebind = |when: &str| format!(r#"[{{"key": "f6", "command": "editor.action.rename", "when": "{when}"}}, {{"key": "f2", "command": "-editor.action.rename", "when": "{when}"}}]"#);
        folder.put("Code/User/keybindings.json", &rebind("editorHasRenameProvider && editorTextFocus"));
        let plan = folder.plan().1;
        assert!(plan.items.is_empty() && plan.skipped.len() == 2 && why(&plan, "f2").contains("old one stays"), "{plan:?}");
        folder.put("Code/User/keybindings.json", &rebind("editorTextFocus"));
        assert_eq!((folder.plan().1.count(1), folder.plan().1.items.iter().any(|item| item.clash)), (2, false));
        folder.put("halo/keybindings.json", r#"[{"key": "f6", "command": "toggleWordWrap"}]"#);
        let (source, plan) = folder.plan();
        assert!(plan.count(1) == 2 && plan.items.iter().all(|item| item.clash), "{plan:?}");
        apply(source.name, &plan, &folder.halo(), [true; 3], false);
        assert_eq!(folder.read("keybindings.json").as_array().unwrap().len(), 1);
        apply(source.name, &plan, &folder.halo(), [true; 3], true);
        assert_eq!(folder.read("keybindings.json").as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_key_whose_when_was_changed_keeps_its_new_entry() {
        let folder = Folder::new("same-key");
        let entries = r#"[{"key": "f2", "command": "editor.action.rename", "when": "editorTextFocus"}, {"key": "f2", "command": "-editor.action.rename", "when": "editorHasRenameProvider && editorTextFocus"}]"#;
        folder.put("Code/User/keybindings.json", entries);
        for mine in ["[]", r#"[{"key": "f2", "command": "-renameSymbol"}]"#, r#"[{"key": "", "command": "-renameSymbol"}]"#] {
            folder.put("halo/keybindings.json", mine);
            let (source, plan) = folder.plan();
            apply(source.name, &plan, &folder.halo(), [true; 3], false);
            assert_eq!(folder.read("keybindings.json").as_array().unwrap().len(), if mine == "[]" { 2 } else { 1 });
            apply(source.name, &plan, &folder.halo(), [true; 3], true);
            let now = folder.read("keybindings.json");
            let commands: Vec<&str> = now.as_array().unwrap().iter().map(|entry| entry["command"].as_str().unwrap()).collect();
            assert_eq!(commands.iter().rposition(|id| *id == "-renameSymbol").map(|at| at + 1), commands.iter().position(|id| *id == "renameSymbol"), "{commands:?}");
        }
    }

    #[test]
    fn imports_a_theme_from_the_installed_extensions() {
        let folder = Folder::new("theme");
        folder.put("Code/User/settings.json", r#"{"workbench.colorTheme": "Night"}"#);
        assert!(why(&folder.plan().1, "colorTheme").contains("not found"));
        folder.put(".vscode/extensions/a.night/package.json", r#"{"contributes": {"themes": [{"label": "Night", "path": "./night-color.json"}]}}"#);
        folder.put(".vscode/extensions/a.night/night-color.json", r##"{"type": "dark", "colors": {"editor.background": "#101018", "editor.foreground": "#eeeeee"}}"##);
        let (source, plan) = folder.plan();
        apply(source.name, &plan, &folder.halo(), [true; 3], false);
        let name = folder.read("settings.json")["theme"].as_str().unwrap().to_owned();
        assert!(crate::theme_import::installed(&folder.halo()).contains(&name), "{name}");
    }

    #[test]
    fn imports_keys_and_never_takes_a_key_the_user_gave_to_something_else() {
        let folder = Folder::new("keys");
        folder.put(
            "Code/User/keybindings.json",
            r#"// Place your key bindings in this file
            [
                {"key": "alt+shift+d", "command": "editor.action.copyLinesDownAction", "when": "editorTextFocus && !editorReadonly"},
                {"key": "ctrl+k ctrl+9", "command": "workbench.action.files.save"},
                {"key": "alt+z", "command": "workbench.action.quickOpen"},
                {"key": "f9", "command": "workbench.action.terminal.sendSequence", "args": {"text": "TOKEN=abcdefghijklmnop"}},
                {"key": "f8", "command": "workbench.action.files.save", "args": {"text": "x"}},
                {"key": "f7", "command": "workbench.action.files.save", "when": "vim.active"},
                {"key": "ctrl+[Nothing]", "command": "workbench.action.files.save"},
                {"key": "ctrl+shift+f12", "command": "-workbench.action.files.save"},
            ]"#
            .replace("ctrl", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" })
            .as_str(),
        );
        folder.put("halo/keybindings.json", r#"[{"key": "alt+z", "command": "toggleWordWrap", "note": 1}]"#);
        let (source, plan) = folder.plan();
        assert_eq!((plan.count(1), plan.items.iter().filter(|item| item.clash).count()), (3, 1), "{:?}", plan);
        assert!(why(&plan, "sendSequence").contains("command") && why(&plan, "f8").contains("arguments") && why(&plan, "f7 ").contains("vim.active"));
        assert!(why(&plan, "Nothing").contains("key") && why(&plan, "f12").contains("default"));
        let report = apply(source.name, &plan, &folder.halo(), [true; 3], false);
        assert!(!report.contains("abcdefgh"));
        let now = folder.read("keybindings.json");
        assert_eq!(now.as_array().unwrap().len(), 3);
        assert_eq!((&now[0]["command"], &now[1]["command"], &now[2]["command"], &now[2]["note"]), (&json!("copyLineDown"), &json!("save"), &json!("toggleWordWrap"), &json!(1)));
        apply(source.name, &folder.plan().1, &folder.halo(), [true; 3], true);
        let now = folder.read("keybindings.json");
        assert!(now.as_array().unwrap().iter().any(|entry| entry["command"] == "goToFile") && !now.to_string().contains("toggleWordWrap"));
    }

    #[test]
    fn imports_snippets_by_language_and_skips_what_halo_cannot_fill_in() {
        let folder = Folder::new("snippets");
        folder.put(
            "Code/User/snippets/python.json",
            r#"{ /* py */ "Main": {"prefix": ["main", "ifmain"], "body": ["if __name__ == \"__main__\":", "\t${1:pass}"]}, "Old": {"prefix": "old", "body": "new"},
                "File": {"prefix": "file", "body": "$TM_FILENAME"}, "Up": {"prefix": "up", "body": "${1/(.*)/${1:/upcase}/}"}, "Key": {"prefix": "key", "body": "api_key = 'abcdefghijklmnop1234'"},
                "Bare": {"body": "x"} }"#,
        );
        folder.put("Code/User/snippets/all.code-snippets", r#"{"Todo": {"prefix": "td", "body": "TODO: $0"}, "Log": {"scope": "typescript, rust", "prefix": "log", "body": "log(\\$x, $1)"}}"#);
        folder.put("Code/User/snippets/broken.json", "{");
        folder.put("halo/snippets.json", r#"{"py": {"old": "mine"}}"#);
        let (source, plan) = folder.plan();
        assert!(why(&plan, "File").contains("$TM_FILENAME") && why(&plan, "Up").contains("transforms") && why(&plan, "Key").contains("secret") && why(&plan, "Bare").contains("prefix"));
        assert!(plan.skipped.iter().any(|skip| skip.1 == "broken.json"));
        let report = apply(source.name, &plan, &folder.halo(), [true, true, true], false);
        assert_eq!(
            folder.read("snippets.json"),
            json!({"*": {"td": "TODO: $0"}, "py": {"old": "mine", "main": "if __name__ == \"__main__\":\n\t${1:pass}", "ifmain": "if __name__ == \"__main__\":\n\t${1:pass}"}, "rs": {"log": "log(\\$x, $1)"}, "ts": {"log": "log(\\$x, $1)"}})
        );
        assert!(!report.contains("abcdefgh"));
    }

    #[test]
    fn a_broken_halo_file_is_left_alone() {
        let folder = Folder::new("broken");
        folder.put("Code/User/settings.json", r#"{"editor.tabSize": 2}"#);
        folder.put("halo/settings.json", "{ \"theme\": ");
        let (source, plan) = folder.plan();
        assert!(plan.items.is_empty() && why(&plan, "settings.json").contains("Halo's settings.json"));
        apply(source.name, &plan, &folder.halo(), [true; 3], true);
        assert_eq!(std::fs::read_to_string(folder.halo().join("settings.json")).unwrap(), "{ \"theme\": ");
    }
}
