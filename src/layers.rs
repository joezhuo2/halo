use crate::settings::{Settings, font_files};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[cfg(windows)]
const OS: &str = "windows";
#[cfg(target_os = "macos")]
const OS: &str = "osx";
#[cfg(not(any(windows, target_os = "macos")))]
const OS: &str = "linux";

pub const VSCODE: &[(&str, &str)] = &[
    ("theme", "workbench.colorTheme"),
    ("icon_theme", "workbench.iconTheme"),
    ("shell_integration", "terminal.integrated.shellIntegration.enabled"),
    ("diff_side_by_side", "diffEditor.renderSideBySide"),
    ("diff_inline_when_limited", "diffEditor.useInlineViewWhenSpaceIsLimited"),
    ("diff_ignore_trim_whitespace", "diffEditor.ignoreTrimWhitespace"),
    ("files_exclude", "files.exclude"),
    ("compact_folders", "explorer.compactFolders"),
    ("confirm_drag_and_drop", "explorer.confirmDragAndDrop"),
    ("file_nesting", "explorer.fileNesting.enabled"),
    ("file_nesting_expand", "explorer.fileNesting.expand"),
    ("file_nesting_patterns", "explorer.fileNesting.patterns"),
    ("font_family", "editor.fontFamily"),
    ("font_size", "editor.fontSize"),
    ("tab_size", "editor.tabSize"),
    ("insert_spaces", "editor.insertSpaces"),
    ("minimap", "editor.minimap.enabled"),
    ("auto_save", "files.autoSave"),
    ("associations", "files.associations"),
    ("menus", "halo.menus"),
    ("menu_keys", "halo.contextMenuKeys.enabled"),
    ("menu_key_map", "halo.contextMenuKeys.keys"),
    ("font_ligatures", "editor.fontLigatures"),
    ("letter_spacing", "editor.letterSpacing"),
    ("cursor_smooth_caret_animation", "editor.cursorSmoothCaretAnimation"),
    ("copy_with_syntax_highlighting", "editor.copyWithSyntaxHighlighting"),
    ("hide_secrets", "halo.hideSecrets"),
    ("elastic_tabstops", "editor.elasticTabstops"),
    ("spell_check", "halo.spellCheck.enabled"),
    ("code_lens", "editor.codeLens"),
    ("lightbulb", "editor.lightbulb.enabled"),
    ("markdown_validate", "markdown.validate.enabled"),
    ("markdown_list_continuation", "halo.markdown.listContinuation"),
    ("markdown_format_keys", "halo.markdown.formatKeys"),
    ("markdown_toc_update_on_save", "halo.markdown.toc.updateOnSave"),
    ("markdown_toc_levels", "halo.markdown.toc.levels"),
    ("inlay_hints", "editor.inlayHints.enabled"),
    ("color_decorators", "editor.colorDecorators"),
    ("todo_highlight", "halo.todoHighlight.enabled"),
    ("better_comments", "halo.betterComments.enabled"),
    ("image_preview_hover", "halo.imagePreview.hover"),
    ("path_completion", "halo.pathCompletion.enabled"),
    ("path_completion_absolute", "halo.pathCompletion.absoluteToWorkspace"),
    ("unicode_invisible", "editor.unicodeHighlight.invisibleCharacters"),
    ("unicode_ambiguous", "editor.unicodeHighlight.ambiguousCharacters"),
    ("semantic_highlighting", "editor.semanticHighlighting.enabled"),
    ("breadcrumbs", "breadcrumbs.enabled"),
    ("inline_values", "debug.inlineValues"),
    ("inline_blame", "git.blame.editorDecoration.enabled"),
    ("github_checks", "halo.github.checks.enabled"),
    ("github_checks_notify", "halo.github.checks.notify"),
    ("local_history", "workbench.localHistory.enabled"),
    ("format_on_save", "editor.formatOnSave"),
    ("code_actions_on_save", "editor.codeActionsOnSave"),
    ("python_default_interpreter", "python.defaultInterpreterPath"),
    ("python_activate_environment", "python.terminal.activateEnvironment"),
    ("format_on_paste", "editor.formatOnPaste"),
    ("format_on_type", "editor.formatOnType"),
    ("linked_editing", "editor.linkedEditing"),
    ("inline_suggest", "editor.inlineSuggest.enabled"),
    ("inline_edits", "editor.inlineSuggest.edits.enabled"),
    ("inline_local_url", "halo.ai.localServerUrl"),
    ("inline_local_model", "halo.ai.localModel"),
    ("ai_mcp_servers", "halo.ai.mcpServers"),
    ("word_wrap", "editor.wordWrap"),
    ("auto_close", "editor.autoClosingBrackets"),
    ("auto_close_quotes", "editor.autoClosingQuotes"),
    ("auto_surround", "editor.autoSurround"),
    ("auto_indent", "editor.autoIndent"),
    ("trim_final_newlines", "files.trimFinalNewlines"),
    ("eol", "files.eol"),
    ("auto_save_delay", "files.autoSaveDelay"),
    ("trim_trailing_whitespace", "files.trimTrailingWhitespace"),
    ("insert_final_newline", "files.insertFinalNewline"),
    ("render_whitespace", "editor.renderWhitespace"),
    ("rulers", "editor.rulers"),
    ("sticky_scroll", "editor.stickyScroll.enabled"),
    ("bracket_colors", "editor.bracketPairColorization.enabled"),
    ("guides", "editor.guides.indentation"),
    ("word_wrap_column", "editor.wordWrapColumn"),
    ("line_numbers", "editor.lineNumbers"),
    ("cursor_style", "editor.cursorStyle"),
    ("cursor_blinking", "editor.cursorBlinking"),
    ("line_height", "editor.lineHeight"),
    ("render_line_highlight", "editor.renderLineHighlight"),
    ("scroll_beyond_last_line", "editor.scrollBeyondLastLine"),
    ("smooth_scrolling", "editor.smoothScrolling"),
    ("cursor_surrounding_lines", "editor.cursorSurroundingLines"),
    ("mouse_wheel_zoom", "editor.mouseWheelZoom"),
    ("window_color", "peacock.color"),
    ("show_tabs", "workbench.editor.showTabs"),
    ("multi_cursor_modifier", "editor.multiCursorModifier"),
    ("column_selection", "editor.columnSelection"),
    ("word_separators", "editor.wordSeparators"),
    ("match_brackets", "editor.matchBrackets"),
    ("selection_highlight", "editor.selectionHighlight"),
    ("minimap_side", "editor.minimap.side"),
    ("detect_indentation", "editor.detectIndentation"),
    ("hot_exit", "files.hotExit"),
    ("persistent_undo", "files.persistentUndo"),
    ("virtual_space", "editor.virtualSpace"),
    ("tab_close_button", "workbench.editor.tabCloseButton"),
    ("enable_preview", "workbench.editor.enablePreview"),
    ("language_detection", "workbench.editor.languageDetection"),
    ("wrap_tabs", "workbench.editor.wrapTabs"),
    ("confirm_delete", "explorer.confirmDelete"),
    ("explorer_sort", "explorer.sortOrder"),
    ("zoom_level", "window.zoomLevel"),
    ("auto_detect_high_contrast", "window.autoDetectHighContrast"),
    ("preferred_high_contrast_theme", "workbench.preferredHighContrastColorTheme"),
    ("preferred_high_contrast_light_theme", "workbench.preferredHighContrastLightColorTheme"),
    ("reduce_motion", "workbench.reduceMotion"),
    ("accessibility_support", "editor.accessibilitySupport"),
    ("signal_line_error", "accessibility.signals.lineHasError.sound"),
    ("signal_line_warning", "accessibility.signals.lineHasWarning.sound"),
    ("signal_line_breakpoint", "accessibility.signals.lineHasBreakpoint.sound"),
    ("signal_line_folded", "accessibility.signals.lineHasFoldedArea.sound"),
    ("signal_diff_inserted", "accessibility.signals.diffLineInserted.sound"),
    ("signal_diff_deleted", "accessibility.signals.diffLineDeleted.sound"),
    ("signal_volume", "accessibility.signalOptions.volume"),
    ("restore_session", "window.restoreWindows"),
    ("auto_update", "update.mode"),
    ("show_release_notes", "update.showReleaseNotes"),
    ("terminal_font_family", "terminal.integrated.fontFamily"),
    ("terminal_font_size", "terminal.integrated.fontSize"),
    ("terminal_line_height", "terminal.integrated.lineHeight"),
    ("terminal_cursor_style", "terminal.integrated.cursorStyle"),
    ("terminal_cursor_blinking", "terminal.integrated.cursorBlinking"),
    ("terminal_scrollback", "terminal.integrated.scrollback"),
    ("terminal_copy_on_selection", "terminal.integrated.copyOnSelection"),
    ("terminal_right_click", "terminal.integrated.rightClickBehavior"),
    ("terminal_suggest", "terminal.integrated.suggest.enabled"),
    ("terminal_sticky_scroll", "terminal.integrated.stickyScroll.enabled"),
    ("terminal_images", "terminal.integrated.enableImages"),
    ("send_keybindings_to_shell", "terminal.integrated.sendKeybindingsToShell"),
    ("terminal_persistent_sessions", "terminal.integrated.enablePersistentSessions"),
    ("terminal_persistent_scrollback", "terminal.integrated.persistentSessionScrollback"),
    ("sidebar_location", "workbench.sideBar.location"),
    ("panel_location", "workbench.panel.defaultLocation"),
    ("panel_alignment", "workbench.panel.alignment"),
    ("activity_bar_location", "workbench.activityBar.location"),
    ("zen_full_screen", "zenMode.fullScreen"),
    ("zen_center_layout", "zenMode.centerLayout"),
    ("zen_show_tabs", "zenMode.showTabs"),
    ("zen_hide_line_numbers", "zenMode.hideLineNumbers"),
    ("zen_restore", "zenMode.restore"),
    ("database_connections", "sqltools.connections"),
    ("database_query_timeout", "halo.database.queryTimeout"),
    ("database_max_rows", "halo.database.maxRows"),
    ("database_confirm_destructive", "halo.database.confirmDestructive"),
    ("remote_hosts", "halo.remote.hosts"),
    ("tunnel_client", "halo.tunnels.client"),
    ("live_host", "liveServer.settings.host"),
    ("live_port", "liveServer.settings.port"),
    ("live_ignore_files", "liveServer.settings.ignoreFiles"),
    ("live_full_reload", "liveServer.settings.fullReload"),
    ("live_no_browser", "liveServer.settings.noBrowser"),
];

pub fn vscode_key(key: &str) -> Option<String> {
    match key {
        "default_terminal" => Some(format!("terminal.integrated.defaultProfile.{OS}")),
        "terminals" => Some(format!("terminal.integrated.profiles.{OS}")),
        _ => VSCODE.iter().find(|(halo, _)| *halo == key).map(|(_, code)| code.to_string()),
    }
}

pub fn halo_key(code: &str) -> Option<&'static str> {
    match code.strip_prefix("terminal.integrated.") {
        Some(rest) if rest == format!("defaultProfile.{OS}") => Some("default_terminal"),
        Some(rest) if rest == format!("profiles.{OS}") => Some("terminals"),
        _ => VSCODE.iter().find(|(_, c)| *c == code).map(|(halo, _)| *halo),
    }
}

fn font_path(name: &str) -> Value {
    if name.is_empty() || name.contains(['/', '\\']) {
        return json!(name);
    }
    let fonts = font_files();
    let found = name.split(',').map(|n| n.trim().trim_matches(['\'', '"'])).find_map(|n| fonts.iter().find(|f| f.0.eq_ignore_ascii_case(n)));
    json!(found.map(|f| f.1.clone()).unwrap_or_default())
}

pub fn to_halo(key: &str, value: Value) -> Value {
    match (key, value) {
        ("word_wrap", Value::Bool(b)) => json!(if b { "on" } else { "off" }),
        ("render_whitespace", Value::Bool(b)) => json!(if b { "all" } else { "none" }),
        ("auto_save", Value::Bool(b)) => json!(if b { "afterDelay" } else { "off" }),
        ("auto_close" | "auto_close_quotes" | "auto_surround", Value::String(s)) => json!(s != "never"),
        ("hot_exit", Value::String(s)) => json!(s != "off"),
        ("restore_session", Value::String(s)) => json!(s != "none"),
        ("auto_update", Value::String(s)) => json!(!matches!(s.as_str(), "none" | "manual")),
        ("inlay_hints", Value::String(s)) => json!(s.starts_with("on")),
        ("lightbulb", Value::String(s)) => json!(s != "off"),
        ("semantic_highlighting", Value::String(_)) => json!(true),
        ("code_actions_on_save", Value::Array(list)) => list.into_iter().filter_map(|kind| Some((kind.as_str()?.to_owned(), json!("explicit")))).collect(),
        ("code_actions_on_save", Value::Object(map)) => Value::Object(
            map.into_iter().map(|(kind, when)| (kind, if when.is_boolean() { json!(if when == true { "explicit" } else { "never" }) } else { when })).collect(),
        ),
        ("rulers", Value::Array(list)) => list.into_iter().map(|r| r.get("column").cloned().unwrap_or(r)).collect(),
        ("files_exclude", Value::Object(map)) => map.into_iter().filter(|(_, on)| on.as_bool() == Some(true)).map(|(k, _)| json!(k)).collect(),
        ("associations", Value::Object(map)) => Value::Object(map.into_iter().map(|(k, v)| (k.trim_start_matches("*.").to_owned(), v)).collect()),
        ("font_family" | "terminal_font_family", Value::String(s)) => font_path(&s),
        ("terminals", Value::Object(map)) => map
            .into_iter()
            .map(|(name, p)| {
                let program = p.get("path").map(|p| p.as_array().and_then(|a| a.first()).unwrap_or(p).clone()).unwrap_or(json!(""));
                json!({"name": name, "program": program, "args": p.get("args").cloned().unwrap_or(json!([]))})
            })
            .collect(),
        (_, value) => value,
    }
}

pub fn to_vscode(key: &str, value: Value) -> Value {
    let on = |v: &Value, yes: &str, no: &str| json!(if v.as_bool().unwrap_or(false) { yes } else { no });
    match key {
        "auto_close" | "auto_close_quotes" | "auto_surround" => on(&value, "languageDefined", "never"),
        "hot_exit" => on(&value, "onExit", "off"),
        "restore_session" => on(&value, "all", "none"),
        "auto_update" => on(&value, "default", "none"),
        "inlay_hints" => on(&value, "on", "off"),
        "lightbulb" => on(&value, "onCode", "off"),
        "files_exclude" => match value {
            Value::Array(list) => Value::Object(list.into_iter().filter_map(|p| Some((p.as_str()?.to_owned(), json!(true)))).collect()),
            other => other,
        },
        "associations" => match value {
            Value::Object(map) => Value::Object(map.into_iter().map(|(k, v)| (format!("*.{k}"), v)).collect()),
            other => other,
        },
        "font_family" | "terminal_font_family" => match value.as_str().and_then(|path| font_files().into_iter().find(|f| f.1 == path)) {
            Some((name, _)) => json!(name),
            None => value,
        },
        "terminals" => match value {
            Value::Array(list) => Value::Object(
                list.iter().map(|p| (p["name"].as_str().unwrap_or_default().to_owned(), json!({"path": p["program"], "args": p["args"]}))).collect(),
            ),
            other => other,
        },
        _ => value,
    }
}

pub fn split(raw: &Map<String, Value>) -> (Map<String, Value>, BTreeMap<String, Map<String, Value>>) {
    let defaults = defaults();
    let (mut plain, mut langs) = (Map::new(), BTreeMap::<String, Map<String, Value>>::new());
    for (key, value) in raw {
        if let Some(ids) = key.strip_prefix('[').and_then(|k| k.strip_suffix(']')) {
            let inner = value.as_object().map(|o| split(o).0).unwrap_or_default();
            for id in ids.split("][") {
                langs.entry(id.trim().to_owned()).or_default().extend(inner.clone());
            }
        } else if let Some(halo) = halo_key(key) {
            plain.entry(halo.to_owned()).or_insert_with(|| to_halo(halo, value.clone()));
        } else if defaults.contains_key(key) {
            plain.insert(key.clone(), to_halo(key, value.clone()));
        }
    }
    (plain, langs)
}

fn defaults() -> Map<String, Value> {
    match serde_json::to_value(Settings::default()) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

pub fn is_default(key: &str, value: &Value) -> bool {
    let read = |value: &Value| value.as_f64().map_or_else(|| value.clone(), |number| Value::from(number as f32));
    defaults().remove(key).is_some_and(|default| read(&to_halo(key, default)) == read(value))
}

fn same_kind(default: &Value, value: &Value) -> bool {
    match (default, value) {
        (Value::Number(d), Value::Number(v)) => d.is_f64() || v.is_u64(),
        (d, v) => std::mem::discriminant(d) == std::mem::discriminant(v),
    }
}

pub fn valid(map: Map<String, Value>, origin: &str, errors: &mut Vec<String>) -> Map<String, Value> {
    let defaults = defaults();
    let fits = |map: Map<String, Value>| serde_json::from_value::<Settings>(Value::Object(map)).is_ok();
    let (mut good, mut bad): (Map<String, Value>, Map<String, Value>) =
        map.into_iter().partition(|(k, v)| defaults.get(k).is_some_and(|d| same_kind(d, v)));
    if !fits(good.clone()) {
        let (kept, wrong): (Map<String, Value>, Map<String, Value>) =
            good.into_iter().partition(|(k, v)| fits(Map::from_iter([(k.clone(), v.clone())])));
        good = kept;
        bad.extend(wrong);
    }
    for key in bad.keys() {
        let name = vscode_key(key).unwrap_or_else(|| key.clone());
        errors.push(format!("{origin}: the value of \"{name}\" is not valid, so it is not used."));
    }
    good
}

fn build(map: Map<String, Value>) -> Settings {
    serde_json::from_value(Value::Object(map)).unwrap_or_default()
}

type Langs = BTreeMap<String, Map<String, Value>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layer {
    User,
    Workspace,
    Folder,
}

#[derive(Default)]
struct Layers {
    folder: Option<PathBuf>,
    multi: bool,
    file: Option<PathBuf>,
    untitled: Map<String, Value>,
    roots: Vec<PathBuf>,
    target: usize,
    plain: [Map<String, Value>; 3],
    langs: [Langs; 3],
    effective: Map<String, Value>,
    scoped: BTreeMap<(usize, String), Settings>,
}

impl Layers {
    fn trusted(&self) -> bool {
        self.folder.iter().chain(&self.file).chain(&self.roots).all(|path| crate::trust::trusted(path))
    }
}

static LAYERS: Mutex<Option<Layers>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Layers) -> R) -> R {
    f(LAYERS.lock().unwrap().get_or_insert_with(Default::default))
}

fn settings_file(folder: &Path) -> PathBuf {
    folder.join(".vscode").join("settings.json")
}

pub fn path(layer: Layer) -> Option<PathBuf> {
    with(|l| match (layer, l.multi) {
        (Layer::User, _) => Some(Settings::path()),
        (Layer::Workspace, false) => l.folder.as_deref().map(settings_file),
        (Layer::Workspace, true) => l.file.clone(),
        (Layer::Folder, true) => l.roots.get(l.target).map(|f| settings_file(f)),
        (Layer::Folder, false) => None,
    })
}

pub fn workspace_path() -> Option<PathBuf> {
    path(Layer::Workspace)
}

pub fn watches(file: &Path) -> bool {
    file == Settings::path() || Some(file) == workspace_path().as_deref() || with(|l| l.roots.iter().any(|r| settings_file(r) == file))
}

pub fn set_workspace(workspace: &crate::workspace::Workspace) {
    with(|l| {
        (l.multi, l.file, l.untitled, l.target) = (workspace.is_multi(), workspace.file.clone(), workspace.settings(), 0);
        l.folder = workspace.first();
        l.roots = if l.multi { workspace.roots() } else { vec![] };
    });
}

pub fn folders() -> Vec<PathBuf> {
    with(|l| l.roots.clone())
}

pub fn target() -> usize {
    with(|l| l.target)
}

pub fn set_target(index: usize) {
    with(|l| l.target = index);
    load();
}

fn read_file(path: &Path, errors: &mut Vec<String>) -> Option<Map<String, Value>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(Map::new()),
        Err(e) => {
            errors.push(format!("{} could not be read, so it is not used and Halo will not change it: {e}", path.display()));
            return None;
        }
    };
    if text.trim_start_matches('\u{feff}').trim().is_empty() {
        return Some(Map::new());
    }
    match crate::jsonc::parse(&text) {
        Ok(Value::Object(map)) => Some(map),
        Ok(_) => {
            errors.push(format!("{} must hold an object, so it is not used and Halo will not change it.", path.display()));
            None
        }
        Err(e) => {
            errors.push(format!("{} could not be read, so it is not used and Halo will not change it: {e}", path.display()));
            None
        }
    }
}

fn layered(plain: &[Map<String, Value>], langs: &[Langs], lang: Option<&str>) -> Map<String, Value> {
    let mut map = defaults();
    plain.iter().for_each(|p| map.extend(p.clone()));
    for block in lang.map(|id| langs.iter().filter_map(move |l| l.get(id))).into_iter().flatten() {
        map.extend(block.clone());
    }
    map
}

pub fn resolve(raws: &[(&Map<String, Value>, &str)], errors: &mut Vec<String>) -> (Settings, Vec<Map<String, Value>>, Vec<Langs>) {
    let mut plain = vec![Map::new(); raws.len()];
    let mut langs = vec![Langs::new(); raws.len()];
    for (index, (raw, origin)) in raws.iter().enumerate() {
        let (p, l) = split(raw);
        plain[index] = valid(p, origin, errors);
        langs[index] = l.into_iter().map(|(id, m)| (id.clone(), valid(m, &format!("{origin} [{id}]"), errors))).collect();
    }
    let mut settings = build(layered(&plain, &langs, None));
    for id in langs.iter().flat_map(|l| l.keys()) {
        settings.langs.insert(id.clone(), build(layered(&plain, &langs, Some(id))));
    }
    (settings, plain, langs)
}

pub fn load() -> Settings {
    let path = Settings::path();
    if !path.exists() {
        crate::settings::write(&path, &Settings::default());
    }
    let mut errors = vec![];
    let (multi, file, untitled, roots, target, trusted) = with(|l| (l.multi, l.file.clone(), l.untitled.clone(), l.roots.clone(), l.target, l.trusted()));
    let user = read_file(&path, &mut errors);
    let workspace = match (multi, &file) {
        (false, _) => workspace_path().and_then(|p| read_file(&p, &mut errors)),
        (true, Some(file)) => read_file(file, &mut errors).map(|m| m.get("settings").and_then(Value::as_object).cloned().unwrap_or_default()),
        (true, None) => Some(untitled),
    }
    .filter(|_| trusted);
    let empty = Map::new();
    let origin = if multi { "workspace settings" } else { ".vscode/settings.json" };
    let base = [(user.as_ref().unwrap_or(&empty), "settings.json"), (workspace.as_ref().unwrap_or(&empty), origin)];
    let (mut settings, plain, langs) = resolve(&base, &mut errors);
    let (mut folder_plain, mut folder_langs) = (Map::new(), Langs::new());
    let shared = settings.clone();
    for (index, root) in roots.iter().enumerate().filter(|_| trusted) {
        let raw = read_file(&settings_file(root), &mut errors);
        let (scoped, p, l) = match raw.as_ref().filter(|m| !m.is_empty()) {
            None => (shared.clone(), Map::new(), Langs::new()),
            Some(map) => {
                let origin = settings_file(root).display().to_string();
                let mut found = vec![];
                let (scoped, mut p, mut l) = resolve(&[base[0], base[1], (map, &origin)], &mut found);
                errors.extend(found.into_iter().filter(|e| e.starts_with(&origin)));
                (scoped, p.remove(2), l.remove(2))
            }
        };
        settings.folders.insert(root.clone(), scoped);
        if index == target {
            (folder_plain, folder_langs) = (p, l);
        }
    }
    errors.into_iter().for_each(crate::ui::notify);
    let [user_plain, workspace_plain]: [Map<String, Value>; 2] = plain.try_into().unwrap_or_default();
    let [user_langs, workspace_langs]: [Langs; 2] = langs.try_into().unwrap_or_default();
    with(|l| {
        l.effective = serde_json::to_value(&settings).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
        l.plain = [user_plain, workspace_plain, folder_plain];
        l.langs = [user_langs, workspace_langs, folder_langs];
        l.scoped = BTreeMap::new();
    });
    settings
}

pub fn changes(before: &Map<String, Value>, after: &Settings) -> Vec<(String, Option<Value>)> {
    let Ok(Value::Object(after)) = serde_json::to_value(after) else { return vec![] };
    after.into_iter().filter(|(k, v)| before.get(k) != Some(v)).map(|(k, v)| (k, Some(v))).collect()
}

pub fn save(settings: &Settings) -> Settings {
    let edits = with(|l| changes(&l.effective, settings));
    write(Layer::User, None, &edits);
    load()
}

pub fn apply(raw: &mut Map<String, Value>, layer: Layer, lang: Option<&str>, edits: &[(String, Option<Value>)]) {
    let block = lang.map(|id| format!("[{id}]"));
    let target = match &block {
        Some(name) => {
            let entry = raw.entry(name.clone()).or_insert_with(|| json!({}));
            if !entry.is_object() {
                *entry = json!({});
            }
            entry.as_object_mut().unwrap()
        }
        None => &mut *raw,
    };
    for (key, value) in edits {
        let code = vscode_key(key);
        let names: Vec<String> = [Some(key.clone()), code.clone()].into_iter().flatten().collect();
        let existing = names.iter().find(|n| target.contains_key(*n)).cloned();
        let Some(value) = value else {
            names.iter().for_each(|n| drop(target.remove(n)));
            continue;
        };
        let name = existing.unwrap_or_else(|| if layer != Layer::User { code.clone().unwrap_or(key.clone()) } else { key.clone() });
        let value = if Some(&name) == code.as_ref() { to_vscode(key, value.clone()) } else { value.clone() };
        target.insert(name, value);
    }
    if let Some(name) = block
        && raw.get(&name).and_then(Value::as_object).is_some_and(Map::is_empty)
    {
        raw.remove(&name);
    }
}

pub fn write(layer: Layer, lang: Option<&str>, edits: &[(String, Option<Value>)]) {
    if edits.is_empty() {
        return;
    }
    let multi = with(|l| l.multi);
    let Some(path) = path(layer) else {
        return crate::ui::notify(match multi {
            true => "Save the workspace (File: Save Workspace As...) to change workspace settings.".to_owned(),
            false => "Open a folder to change workspace settings.".to_owned(),
        });
    };
    if !change(&path, multi && layer == Layer::Workspace, layer, lang, edits) {
        crate::ui::notify(format!("{} could not be read, so it was not changed.", path.display()));
    }
}

fn change(path: &Path, nested: bool, layer: Layer, lang: Option<&str>, edits: &[(String, Option<Value>)]) -> bool {
    let Some(mut whole) = read_file(path, &mut vec![]) else { return false };
    if nested {
        let mut raw = whole.get("settings").and_then(Value::as_object).cloned().unwrap_or_default();
        apply(&mut raw, layer, lang, edits);
        whole.insert("settings".into(), Value::Object(raw));
    } else {
        apply(&mut whole, layer, lang, edits);
    }
    let text = std::fs::read_to_string(path).unwrap_or_default();
    if let Err(error) = crate::settings::update(path, &text, &whole) {
        crate::ui::notify(format!("{} could not be written: {error}", path.display()));
    }
    true
}

pub fn scoped(layer: Layer, lang: Option<&str>) -> Settings {
    with(|l| {
        let upto = layer as usize + 1;
        let key = (upto, lang.unwrap_or_default().to_owned());
        if !l.scoped.contains_key(&key) {
            let settings = build(layered(&l.plain[..upto], &l.langs[..upto], lang));
            l.scoped.insert(key.clone(), settings);
        }
        l.scoped[&key].clone()
    })
}

pub fn sets(layer: Layer, lang: Option<&str>, key: &str) -> bool {
    with(|l| match lang {
        Some(id) => l.langs[layer as usize].get(id).is_some_and(|m| m.contains_key(key)),
        None => l.plain[layer as usize].contains_key(key),
    })
}

fn dig(map: &Map<String, Value>, name: &str) -> Option<Value> {
    let nested = |(at, _): (usize, &str)| dig(map.get(&name[..at])?.as_object()?, &name[at + 1..]);
    map.get(name).cloned().or_else(|| name.match_indices('.').find_map(nested))
}

pub fn lookup(folder: Option<&Path>, name: &str) -> Option<Value> {
    let read = |path: &Path| read_file(path, &mut vec![]);
    let shared = match with(|l| (l.multi, l.file.clone(), l.untitled.clone())) {
        (true, Some(file), _) => read(&file).filter(|_| crate::trust::trusted(&file)).and_then(|m| m.get("settings")?.as_object().cloned()),
        (true, None, untitled) => Some(untitled),
        _ => None,
    };
    let halo = halo_key(name);
    let other = halo.map(str::to_owned).or_else(|| vscode_key(name));
    let shown = |value: Value| match halo {
        Some(key) => to_vscode(key, value),
        None => to_halo(name, value),
    };
    let maps = [folder.filter(|f| crate::trust::trusted(f)).and_then(|f| read(&settings_file(f))), shared, read(&Settings::path())];
    let found = maps.iter().flatten().find_map(|map| dig(map, name).or_else(|| other.as_deref().and_then(|other| dig(map, other)).map(shown)));
    found.or_else(|| defaults().remove(halo.unwrap_or(name)).map(|value| if halo.is_some() { shown(value) } else { value }))
}

pub fn languages() -> Vec<String> {
    with(|l| l.langs.iter().flat_map(|m| m.keys().cloned()).collect::<std::collections::BTreeSet<_>>().into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn a_workspace_file_needs_trust_of_its_own() {
        let dir = std::env::temp_dir().join(format!("halo-layers-trust-{}", std::process::id()));
        let file = dir.join("all.code-workspace");
        let workspace = crate::workspace::Workspace::parse(r#"{"folders": [], "settings": {}, "tasks": {"tasks": []}, "launch": {}}"#, &file).unwrap();
        let layers = Layers { multi: true, file: Some(file.clone()), ..Default::default() };
        let sections = || ["tasks", "launch"].map(|key| workspace.section(key).is_some());
        assert!(layers.trusted() && workspace.untrusted().is_none() && sections() == [true; 2]);
        crate::trust::DISTRUSTED.lock().unwrap().push(file.clone());
        assert!(!layers.trusted() && workspace.untrusted() == Some(file.clone()) && sections() == [false; 2]);
        crate::trust::DISTRUSTED.lock().unwrap().retain(|d| *d != file);
    }

    #[test]
    fn layers_apply_in_order_with_language_blocks_from_both_files() {
        let user = obj(json!({
            "tab_size": 3, "editor.fontSize": 15, "editor.insertSpaces": false, "unknown.key": 1,
            "[rust]": {"editor.tabSize": 8, "rulers": [100]}, "[markdown][plaintext]": {"word_wrap": true},
        }));
        let workspace = obj(json!({
            "editor.tabSize": 2, "editor.rulers": [{"column": 80}], "files.autoSave": "afterDelay", "editor.insertSpaces": "no",
            "[rust]": {"editor.rulers": [120]}, "[python]": {"editor.tabSize": 4},
        }));
        let mut errors = vec![];
        let (s, _, langs) = resolve(&[(&user, "settings.json"), (&workspace, ".vscode/settings.json")], &mut errors);
        assert_eq!((s.tab_size, s.font_size, s.insert_spaces, s.auto_save.as_str()), (2, 15.0, false, "afterDelay"));
        assert_eq!(s.rulers, [80]);
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("editor.insertSpaces"));
        let rust = s.lang("rust");
        assert_eq!((rust.tab_size, rust.rulers.clone(), rust.auto_save.as_str()), (8, vec![120], "afterDelay"));
        assert_eq!(s.lang("python").tab_size, 4);
        assert_eq!((s.lang("markdown").word_wrap.as_str(), s.lang("plaintext").word_wrap.as_str(), s.word_wrap.as_str()), ("on", "on", "off"));
        assert_eq!(s.lang("go").tab_size, 2);
        assert_eq!(langs[0]["rust"]["tab_size"], json!(8));

        let folder = obj(json!({"editor.tabSize": 6, "[rust]": {"editor.tabSize": 7}, "bad": 1, "editor.minimap.enabled": "x"}));
        let (f, plain, _) = resolve(&[(&user, "settings.json"), (&workspace, "workspace"), (&folder, "api")], &mut errors);
        assert_eq!((f.tab_size, f.auto_save.as_str(), f.font_size), (6, "afterDelay", 15.0));
        assert_eq!((f.lang("rust").tab_size, f.lang("python").tab_size), (7, 4));
        assert_eq!(plain[2].len(), 1);
        assert!(errors.last().unwrap().starts_with("api:"));
        let mut s = s;
        s.folders.insert(PathBuf::from("/w/api"), f);
        assert_eq!(s.of(Some(Path::new("/w/api/src/main.rs"))).tab_size, 7);
        assert_eq!(s.of(Some(Path::new("/w/api/notes.txt"))).tab_size, 6);
        assert_eq!(s.of(Some(Path::new("/w/web/main.rs"))).tab_size, 8);
        assert_eq!(s.of(None).tab_size, 2);
        let (e, ..) = resolve(&[(&user, "settings.json"), (&workspace, "workspace"), (&Map::new(), "empty")], &mut errors);
        assert_eq!(serde_json::to_value(&e).unwrap(), serde_json::to_value(&s).unwrap());
        assert_eq!((e.langs.keys().collect::<Vec<_>>(), e.lang("rust").rulers.clone()), (s.langs.keys().collect(), vec![120]));
    }

    #[test]
    fn a_setting_is_found_by_its_dotted_or_nested_name() {
        let map = obj(json!({"a.b": 1, "python": {"linting": {"enabled": true}}, "x": {"y.z": "q"}}));
        assert_eq!(["a.b", "python.linting.enabled", "x.y.z", "a", "python.other"].map(|name| dig(&map, name)), [Some(json!(1)), Some(json!(true)), Some(json!("q")), None, None]);
        let dir = std::env::temp_dir().join(format!("halo-lookup-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".vscode")).unwrap();
        std::fs::write(settings_file(&dir), r#"{"my.tool": {"port": 90}, "tab_size": 7}"#).unwrap();
        assert_eq!(["my.tool.port", "editor.tabSize", "halo.noSuch"].map(|name| lookup(Some(&dir), name)), [Some(json!(90)), Some(json!(7)), None]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_number_out_of_range_only_loses_its_own_setting() {
        let mut errors = vec![];
        let user = obj(json!({"tab_size": 3, "liveServer.settings.port": 70000, "terminals": [1], "editor.fontSize": 15}));
        let (s, ..) = resolve(&[(&user, "settings.json")], &mut errors);
        assert_eq!((s.tab_size, s.font_size, s.live_port), (3, 15.0, Settings::default().live_port));
        assert_eq!(errors.len(), 2);
        assert!(errors.iter().any(|e| e.contains("liveServer.settings.port")) && errors.iter().any(|e| e.contains("terminal.integrated.profiles")));
    }

    #[test]
    fn a_change_keeps_what_others_wrote_and_leaves_an_unreadable_file_alone() {
        let dir = std::env::temp_dir().join(format!("halo-layers-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("settings.json");
        let edits = [("tab_size".to_owned(), Some(json!(3)))];
        let read = || Value::Object(read_file(&file, &mut vec![]).unwrap());
        assert!(change(&file, false, Layer::User, None, &edits));
        std::fs::write(&file, r#"{"tab_size": 3, "theme": "light"}"#).unwrap();
        assert!(change(&file, false, Layer::User, None, &[("minimap".to_owned(), Some(json!(false)))]));
        assert_eq!(read(), json!({"tab_size": 3, "theme": "light", "minimap": false}));
        std::fs::write(&file, r#"{"folders": [], "settings": {"editor.fontSize": 15}}"#).unwrap();
        assert!(change(&file, true, Layer::Workspace, None, &edits));
        assert_eq!(read(), json!({"folders": [], "settings": {"editor.fontSize": 15, "editor.tabSize": 3}}));
        let text = "{\r\n    // \"tab_size\": 9\r\n    \"theme\": \"light\", // mine\r\n    \"[rust]\": { \"tab_size\": 8 }, /* rust */\r\n}";
        std::fs::write(&file, text).unwrap();
        assert!(change(&file, false, Layer::User, None, &edits));
        let added = text.replace("/* rust */", "/* rust */\r\n    \"tab_size\": 3,");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), added);
        assert!(change(&file, false, Layer::User, Some("rust"), &edits));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), added.replace("\"tab_size\": 8", "\"tab_size\": 3"));
        assert!(change(&file, false, Layer::User, None, &[("tab_size".to_owned(), None)]));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text.replace("\"tab_size\": 8", "\"tab_size\": 3"));
        assert!(!dir.join("settings.json.bak").exists());
        for blank in ["", "\r\n", "\u{feff}"] {
            std::fs::write(&file, blank).unwrap();
            assert!(change(&file, false, Layer::User, None, &edits));
            assert_eq!(read(), json!({"tab_size": 3}));
        }
        crate::settings::update(&file, "not json", &obj(json!({"a": 1}))).unwrap();
        assert_eq!(read(), json!({"a": 1}));
        assert!(std::fs::read_to_string(dir.join("settings.json.bak")).unwrap().contains("tab_size"));
        let latin = b"{\"theme\": \"light\"} // caf\xe9";
        std::fs::write(&file, latin).unwrap();
        let mut errors = vec![];
        assert!(read_file(&file, &mut errors).is_none() && errors.len() == 1);
        assert!(!change(&file, false, Layer::User, None, &edits));
        assert_eq!(std::fs::read(&file).unwrap(), latin);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn maps_vs_code_keys_both_ways() {
        let defaults = defaults();
        for (halo, code) in VSCODE {
            assert_eq!(halo_key(code), Some(*halo));
            assert_eq!(vscode_key(halo).as_deref(), Some(*code));
            let mut value = defaults[*halo].clone();
            if let Value::Array(list) = &mut value
                && *halo == "files_exclude"
            {
                list.sort_by_key(|v| v.to_string());
            }
            assert_eq!(to_halo(halo, to_vscode(halo, value.clone())), value, "{halo}");
            for flipped in [json!(true), json!(false)].into_iter().filter(|_| value.is_boolean()) {
                assert_eq!(to_halo(halo, to_vscode(halo, flipped.clone())), flipped, "{halo}");
            }
        }
        assert_eq!(halo_key(&format!("terminal.integrated.defaultProfile.{OS}")), Some("default_terminal"));
        let profiles = json!([{"name": "a", "program": "a.exe", "args": ["-x"]}, {"name": "b", "program": "b", "args": []}]);
        assert_eq!(to_halo("terminals", to_vscode("terminals", profiles.clone())), profiles);
        assert_eq!(to_vscode("associations", json!({"h": "cpp"})), json!({"*.h": "cpp"}));
        assert_eq!(to_vscode("files_exclude", json!(["**/.git", "out"])), json!({"**/.git": true, "out": true}));
        assert_eq!(to_halo("files_exclude", json!({"**/.git": true, "dist": false, "out": true})), json!(["**/.git", "out"]));
        assert_eq!(to_halo("word_wrap", json!("bounded")), json!("bounded"));
        assert_eq!(to_halo("word_wrap", json!(true)), json!("on"));
        assert_eq!(to_halo("render_whitespace", json!(false)), json!("none"));
        assert_eq!(to_halo("auto_close", json!("never")), json!(false));
        assert_eq!(to_halo("auto_save", json!(true)), json!("afterDelay"));
        assert_eq!(to_halo("eol", json!("\r\n")), json!("\r\n"));
        assert_eq!(to_halo("font_family", json!("C:/fonts/x.ttf")), json!("C:/fonts/x.ttf"));
        assert_eq!(to_halo("font_family", json!("'No Such Font', monospace")), json!(""));
    }

    #[test]
    fn writes_keep_unknown_keys_and_pick_the_existing_name() {
        let mut raw = obj(json!({"unknown": {"x": 1}, "editor.tabSize": 2, "minimap": true, "[rust]": {"tab_size": 8}}));
        let edits = [("tab_size".to_owned(), Some(json!(3))), ("minimap".to_owned(), None), ("word_wrap".to_owned(), Some(json!(true)))];
        apply(&mut raw, Layer::User, None, &edits);
        assert_eq!(Value::Object(raw.clone()), json!({"unknown": {"x": 1}, "editor.tabSize": 3, "word_wrap": true, "[rust]": {"tab_size": 8}}));
        apply(&mut raw, Layer::Workspace, None, &[("auto_save".to_owned(), Some(json!("afterDelay")))]);
        assert_eq!(raw["files.autoSave"], json!("afterDelay"));
        apply(&mut raw, Layer::Workspace, Some("rust"), &[("tab_size".to_owned(), None)]);
        assert!(!raw.contains_key("[rust]"));
        apply(&mut raw, Layer::Workspace, Some("go"), &[("tab_size".to_owned(), Some(json!(4)))]);
        assert_eq!(raw["[go]"], json!({"editor.tabSize": 4}));
        let mut before = defaults();
        before.insert("tab_size".into(), json!(9));
        let after = Settings { tab_size: 4, minimap: false, ..Settings::default() };
        let mut found = changes(&before, &after);
        found.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(found, [("minimap".to_owned(), Some(json!(false))), ("tab_size".to_owned(), Some(json!(4)))]);
    }
}
