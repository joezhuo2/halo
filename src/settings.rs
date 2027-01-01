use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ShellProfile {
    pub name: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Task {
    pub name: String,
    pub command: String,
}

fn enabled() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Watcher {
    pub pattern: String,
    pub task: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
}

pub const WORD_SEPARATORS: &str = "`~!@#$%^&*()-=+[{]}\\|;:'\",.<>/?";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    pub icon_theme: String,
    pub font_family: String,
    pub font_size: f32,
    pub tab_size: usize,
    pub insert_spaces: bool,
    pub minimap: bool,
    pub auto_save: String,
    pub auto_save_delay: u64,
    pub colors: BTreeMap<String, BTreeMap<String, String>>,
    pub default_terminal: String,
    pub terminal_font_family: String,
    pub terminal_font_size: f32,
    pub terminal_line_height: f32,
    pub terminal_cursor_style: String,
    pub terminal_cursor_blinking: bool,
    pub terminal_scrollback: usize,
    pub terminal_copy_on_selection: bool,
    pub terminal_right_click: String,
    pub terminal_suggest: bool,
    pub terminal_sticky_scroll: bool,
    pub terminal_images: bool,
    pub send_keybindings_to_shell: bool,
    pub terminal_persistent_sessions: bool,
    pub terminal_persistent_scrollback: usize,
    pub terminal_keep_alive: bool,
    pub terminals: Vec<ShellProfile>,
    pub shell_integration: bool,
    pub grammars: String,
    pub associations: BTreeMap<String, String>,
    pub menus: BTreeMap<String, Vec<String>>,
    pub menu_keys: bool,
    pub menu_key_map: BTreeMap<String, String>,
    pub run: BTreeMap<String, String>,
    pub tasks: Vec<Task>,
    pub watchers: Vec<Watcher>,
    pub lsp: bool,
    pub servers: BTreeMap<String, String>,
    pub offer_language_servers: bool,
    pub declined_servers: Vec<String>,
    pub inline_values: bool,
    pub debug_adapters: BTreeMap<String, String>,
    pub python_default_interpreter: String,
    pub python_activate_environment: bool,
    pub diagnostics: bool,
    pub inline_diagnostics: bool,
    pub status_problems: bool,
    pub font_ligatures: bool,
    pub letter_spacing: f32,
    pub cursor_smooth_caret_animation: String,
    pub copy_with_syntax_highlighting: bool,
    pub markdown_validate: bool,
    pub markdown_list_continuation: bool,
    pub markdown_format_keys: bool,
    pub markdown_toc_update_on_save: bool,
    pub markdown_toc_levels: String,
    pub hide_secrets: bool,
    pub elastic_tabstops: bool,
    pub spell_check: bool,
    pub code_lens: bool,
    pub lightbulb: bool,
    pub inlay_hints: bool,
    pub color_decorators: bool,
    pub todo_highlight: bool,
    pub better_comments: bool,
    pub image_preview_hover: bool,
    pub path_completion: bool,
    pub path_completion_absolute: bool,
    pub unicode_invisible: bool,
    pub unicode_ambiguous: bool,
    pub semantic_highlighting: bool,
    pub suggest_rows: usize,
    pub breadcrumbs: bool,
    pub inline_blame: bool,
    pub github_checks: bool,
    pub github_checks_notify: bool,
    pub local_history: bool,
    pub format_on_save: bool,
    pub code_actions_on_save: BTreeMap<String, String>,
    pub format_on_paste: bool,
    pub format_on_type: bool,
    pub linked_editing: bool,
    pub inline_suggest: bool,
    pub inline_edits: bool,
    pub inline_local_url: String,
    pub inline_local_model: String,
    pub ai_mcp_servers: serde_json::Map<String, serde_json::Value>,
    pub word_wrap: String,
    pub word_wrap_column: usize,
    pub line_numbers: String,
    pub cursor_style: String,
    pub cursor_blinking: String,
    pub line_height: f32,
    pub render_line_highlight: String,
    pub scroll_beyond_last_line: bool,
    pub smooth_scrolling: bool,
    pub cursor_surrounding_lines: usize,
    pub peek_context_lines: usize,
    pub mouse_wheel_zoom: bool,
    pub window_color: String,
    pub show_tabs: String,
    pub open_editors_tree: bool,
    pub multi_cursor_modifier: String,
    pub column_selection: bool,
    pub vim: bool,
    pub word_separators: String,
    pub match_brackets: String,
    pub selection_highlight: bool,
    pub minimap_side: String,
    pub detect_indentation: bool,
    pub auto_close: bool,
    pub auto_close_quotes: bool,
    pub auto_surround: bool,
    pub auto_indent: String,
    pub trim_final_newlines: bool,
    pub eol: String,
    pub trim_trailing_whitespace: bool,
    pub insert_final_newline: bool,
    pub render_whitespace: String,
    pub rulers: Vec<usize>,
    pub sticky_scroll: bool,
    pub bracket_colors: bool,
    pub guides: bool,
    pub diff_side_by_side: bool,
    pub diff_inline_when_limited: bool,
    pub diff_ignore_trim_whitespace: bool,
    pub hot_exit: bool,
    pub persistent_undo: bool,
    pub virtual_space: bool,
    pub tab_close_button: String,
    pub enable_preview: bool,
    pub language_detection: bool,
    pub wrap_tabs: bool,
    pub confirm_delete: bool,
    pub explorer_sort: String,
    pub zoom_level: f32,
    pub restore_session: bool,
    pub large_mb: u64,
    pub auto_update: bool,
    pub show_release_notes: bool,
    pub files_exclude: Vec<String>,
    pub compact_folders: bool,
    pub confirm_drag_and_drop: bool,
    pub file_nesting: bool,
    pub file_nesting_expand: bool,
    pub file_nesting_patterns: BTreeMap<String, String>,
    pub auto_detect_high_contrast: bool,
    pub preferred_high_contrast_theme: String,
    pub preferred_high_contrast_light_theme: String,
    pub reduce_motion: String,
    pub accessibility_support: String,
    pub signal_line_error: String,
    pub signal_line_warning: String,
    pub signal_line_breakpoint: String,
    pub signal_line_folded: String,
    pub signal_diff_inserted: String,
    pub signal_diff_deleted: String,
    pub signal_volume: u32,
    pub sidebar_location: String,
    pub panel_location: String,
    pub panel_alignment: String,
    pub activity_bar_location: String,
    pub zen_full_screen: bool,
    pub zen_center_layout: bool,
    pub zen_show_tabs: String,
    pub zen_hide_line_numbers: bool,
    pub zen_restore: bool,
    pub database_connections: Vec<crate::database::Saved>,
    pub database_query_timeout: u64,
    pub database_max_rows: usize,
    pub database_confirm_destructive: bool,
    pub remote_hosts: Vec<String>,
    pub tunnel_client: String,
    pub live_host: String,
    pub live_port: u16,
    pub live_ignore_files: Vec<String>,
    pub live_full_reload: bool,
    pub live_no_browser: bool,
    #[serde(skip)]
    pub langs: BTreeMap<String, Settings>,
    #[serde(skip)]
    pub folders: BTreeMap<PathBuf, Settings>,
}

impl Default for Settings {
    fn default() -> Self {
        static TERMINALS: std::sync::OnceLock<Vec<ShellProfile>> = std::sync::OnceLock::new();
        let terminals = TERMINALS.get_or_init(default_terminals).clone();
        Self {
            theme: "dark".into(),
            icon_theme: "builtin".into(),
            font_family: String::new(),
            font_size: 13.0,
            tab_size: 4,
            insert_spaces: true,
            minimap: true,
            auto_save: "off".into(),
            auto_save_delay: 1000,
            colors: BTreeMap::new(),
            default_terminal: terminals.first().map(|p| p.name.clone()).unwrap_or_default(),
            terminal_font_family: String::new(),
            terminal_font_size: 0.0,
            terminal_line_height: 1.15,
            terminal_cursor_style: "block".into(),
            terminal_cursor_blinking: true,
            terminal_scrollback: 5000,
            terminal_copy_on_selection: false,
            terminal_right_click: "default".into(),
            terminal_suggest: true,
            terminal_sticky_scroll: true,
            terminal_images: true,
            send_keybindings_to_shell: false,
            terminal_persistent_sessions: true,
            terminal_persistent_scrollback: 1000,
            terminal_keep_alive: false,
            terminals,
            shell_integration: true,
            grammars: dir().join("grammars").to_string_lossy().into_owned(),
            associations: BTreeMap::new(),
            menus: BTreeMap::new(),
            menu_keys: true,
            menu_key_map: BTreeMap::new(),
            run: [
                ("py", r#"python "{file}""#),
                ("js", r#"node "{file}""#),
                ("mjs", r#"node "{file}""#),
                ("ts", r#"npx tsx "{file}""#),
                ("rs", "cargo run"),
                ("go", r#"go run "{file}""#),
                ("rb", r#"ruby "{file}""#),
                ("php", r#"php "{file}""#),
                ("lua", r#"lua "{file}""#),
                ("sh", r#"bash "{file}""#),
                ("ps1", r#"powershell -File "{file}""#),
                ("java", r#"java "{file}""#),
            ]
            .map(|(ext, command)| (ext.to_owned(), command.to_owned()))
            .into(),
            tasks: vec![],
            watchers: vec![],
            lsp: true,
            servers: [
                ("rs", "rust-analyzer"),
                ("py", "pyright-langserver --stdio"),
                ("ts", "typescript-language-server --stdio"),
                ("tsx", "typescript-language-server --stdio"),
                ("js", "typescript-language-server --stdio"),
                ("jsx", "typescript-language-server --stdio"),
                ("mjs", "typescript-language-server --stdio"),
                ("cjs", "typescript-language-server --stdio"),
                ("go", "gopls"),
                ("c", "clangd"),
                ("h", "clangd"),
                ("cpp", "clangd"),
                ("hpp", "clangd"),
                ("cc", "clangd"),
                ("cu", "clangd"),
                ("cuh", "clangd"),
                ("cs", "csharp-ls"),
                ("java", "jdtls"),
                ("lua", "lua-language-server"),
                ("zig", "zls"),
                ("json", "vscode-json-language-server --stdio"),
                ("html", "vscode-html-language-server --stdio"),
                ("css", "vscode-css-language-server --stdio"),
            ]
            .map(|(ext, command)| (ext.to_owned(), command.to_owned()))
            .into(),
            offer_language_servers: true,
            declined_servers: vec![],
            inline_values: true,
            debug_adapters: [
                ("lldb", "codelldb"),
                ("codelldb", "codelldb"),
                ("lldb-dap", "lldb-dap"),
                ("gdb", "gdb --interpreter=dap"),
                ("python", "python -m debugpy.adapter"),
                ("debugpy", "python -m debugpy.adapter"),
                ("go", "dlv dap --listen=127.0.0.1:{port}"),
            ]
            .map(|(kind, command)| (kind.to_owned(), command.to_owned()))
            .into(),
            python_default_interpreter: String::new(),
            python_activate_environment: true,
            diagnostics: true,
            inline_diagnostics: true,
            status_problems: true,
            font_ligatures: false,
            letter_spacing: 0.0,
            cursor_smooth_caret_animation: "off".into(),
            copy_with_syntax_highlighting: true,
            markdown_validate: true,
            markdown_list_continuation: true,
            markdown_format_keys: true,
            markdown_toc_update_on_save: true,
            markdown_toc_levels: "1..6".into(),
            hide_secrets: true,
            elastic_tabstops: false,
            spell_check: true,
            code_lens: true,
            lightbulb: true,
            inlay_hints: true,
            color_decorators: true,
            todo_highlight: true,
            better_comments: true,
            image_preview_hover: true,
            path_completion: true,
            path_completion_absolute: true,
            unicode_invisible: true,
            unicode_ambiguous: true,
            semantic_highlighting: true,
            suggest_rows: 5,
            breadcrumbs: true,
            inline_blame: false,
            github_checks: true,
            github_checks_notify: true,
            local_history: true,
            format_on_save: false,
            code_actions_on_save: BTreeMap::new(),
            format_on_paste: false,
            format_on_type: false,
            linked_editing: true,
            inline_suggest: false,
            inline_edits: false,
            inline_local_url: String::new(),
            inline_local_model: String::new(),
            ai_mcp_servers: Default::default(),
            word_wrap: "off".into(),
            word_wrap_column: 80,
            line_numbers: "on".into(),
            cursor_style: "line".into(),
            cursor_blinking: "smooth".into(),
            line_height: 0.0,
            render_line_highlight: "line".into(),
            scroll_beyond_last_line: true,
            smooth_scrolling: true,
            cursor_surrounding_lines: 0,
            peek_context_lines: 7,
            mouse_wheel_zoom: false,
            window_color: String::new(),
            show_tabs: "multiple".into(),
            open_editors_tree: false,
            multi_cursor_modifier: "alt".into(),
            column_selection: false,
            vim: false,
            word_separators: WORD_SEPARATORS.into(),
            match_brackets: "always".into(),
            selection_highlight: true,
            minimap_side: "right".into(),
            detect_indentation: true,
            auto_close: true,
            auto_close_quotes: true,
            auto_surround: true,
            auto_indent: "full".into(),
            trim_final_newlines: false,
            eol: "auto".into(),
            trim_trailing_whitespace: false,
            insert_final_newline: false,
            render_whitespace: "none".into(),
            rulers: vec![],
            sticky_scroll: true,
            bracket_colors: true,
            guides: true,
            diff_side_by_side: true,
            diff_inline_when_limited: true,
            diff_ignore_trim_whitespace: false,
            hot_exit: true,
            persistent_undo: false,
            virtual_space: false,
            tab_close_button: "right".into(),
            enable_preview: true,
            language_detection: true,
            wrap_tabs: false,
            confirm_delete: true,
            explorer_sort: "default".into(),
            zoom_level: 0.0,
            restore_session: true,
            large_mb: 20,
            auto_update: true,
            show_release_notes: true,
            files_exclude: ["**/.git", "**/.svn", "**/.hg", "**/.DS_Store", "**/Thumbs.db"].map(str::to_owned).into(),
            compact_folders: true,
            confirm_drag_and_drop: true,
            file_nesting: false,
            file_nesting_expand: true,
            file_nesting_patterns: [
                ("*.ts", "${capture}.js"),
                ("*.js", "${capture}.js.map, ${capture}.min.js, ${capture}.d.ts"),
                ("*.jsx", "${capture}.js"),
                ("*.tsx", "${capture}.ts"),
                ("tsconfig.json", "tsconfig.*.json"),
                ("package.json", "package-lock.json, yarn.lock, pnpm-lock.yaml, bun.lockb, bun.lock"),
                ("Cargo.toml", "Cargo.lock"),
            ]
            .map(|(parent, children)| (parent.to_owned(), children.to_owned()))
            .into(),
            auto_detect_high_contrast: true,
            preferred_high_contrast_theme: "hc-dark".into(),
            preferred_high_contrast_light_theme: "hc-light".into(),
            reduce_motion: "auto".into(),
            accessibility_support: "auto".into(),
            signal_line_error: "auto".into(),
            signal_line_warning: "auto".into(),
            signal_line_breakpoint: "auto".into(),
            signal_line_folded: "auto".into(),
            signal_diff_inserted: "auto".into(),
            signal_diff_deleted: "auto".into(),
            signal_volume: 70,
            sidebar_location: "left".into(),
            panel_location: "bottom".into(),
            panel_alignment: "center".into(),
            activity_bar_location: "default".into(),
            zen_full_screen: true,
            zen_center_layout: true,
            zen_show_tabs: "multiple".into(),
            zen_hide_line_numbers: true,
            zen_restore: true,
            database_connections: vec![],
            database_query_timeout: 30,
            database_max_rows: 1000,
            database_confirm_destructive: true,
            remote_hosts: vec![],
            tunnel_client: "auto".into(),
            live_host: "127.0.0.1".into(),
            live_port: 5500,
            live_ignore_files: [".git", "node_modules", ".vscode"].map(str::to_owned).into(),
            live_full_reload: false,
            live_no_browser: false,
            langs: BTreeMap::new(),
            folders: BTreeMap::new(),
        }
    }
}

fn on_path(name: &str) -> bool {
    crate::login_path::get()
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
        .unwrap_or(false)
}

fn profile(name: &str, program: &str, args: &[&str]) -> ShellProfile {
    ShellProfile {
        name: name.into(),
        program: program.into(),
        args: args.iter().map(|a| a.to_string()).collect(),
    }
}

#[cfg(windows)]
fn default_terminals() -> Vec<ShellProfile> {
    let mut out = vec![];
    if on_path("pwsh.exe") {
        out.push(profile("PowerShell", "pwsh.exe", &["-NoLogo"]));
    } else {
        out.push(profile("PowerShell", "powershell.exe", &["-NoLogo"]));
    }
    out.push(profile("Command Prompt", "cmd.exe", &[]));
    let git_bash = Path::new(r"C:\Program Files\Git\bin\bash.exe");
    if git_bash.is_file() {
        out.push(profile("Git Bash", &git_bash.to_string_lossy(), &["--login", "-i"]));
    }
    if on_path("wsl.exe") {
        out.push(profile("WSL", "wsl.exe", &[]));
    }
    out
}

#[cfg(not(windows))]
fn default_terminals() -> Vec<ShellProfile> {
    let mut out = vec![];
    if let Ok(shell) = std::env::var("SHELL") {
        let name = Path::new(&shell).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "shell".into());
        out.push(profile(&name, &shell, &["-l"]));
    }
    for (name, program) in [("bash", "bash"), ("zsh", "zsh")] {
        if on_path(program) && !out.iter().any(|p: &ShellProfile| p.name == name) {
            out.push(profile(name, program, &["-l"]));
        }
    }
    out
}

pub fn dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("halo-test-config-{}", std::process::id()));
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("halo")
}

fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    let text = std::fs::read_to_string(path).ok()?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| crate::ui::notify(format!("{name} could not be read, defaults are in use: {e}")))
        .ok()
}

pub(crate) fn write<T: Serialize>(path: &Path, value: &T) {
    if let Ok(text) = serde_json::to_string_pretty(value)
        && let Err(error) = store(path, &text)
    {
        crate::ui::notify(format!("{} could not be written: {error}", path.display()));
    }
}

pub(crate) fn store(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    replace(path, text).or_else(|_| std::fs::write(path, text))
}

pub(crate) fn update(path: &Path, text: &str, value: &serde_json::Map<String, serde_json::Value>) -> std::io::Result<()> {
    if let Some(text) = crate::jsonc::merge(text, value) {
        return store(path, &text);
    }
    if !text.trim_start_matches('\u{feff}').trim().is_empty() && path.exists() {
        let mut kept = path.as_os_str().to_owned();
        kept.push(".bak");
        std::fs::copy(path, kept)?;
    }
    store(path, &serde_json::to_string_pretty(value)?)
}

pub(crate) fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut temp = target.clone().into_os_string();
    temp.push(format!(".{}.tmp", std::process::id()));
    let done = std::fs::File::create(&temp)
        .and_then(|mut file| std::io::Write::write_all(&mut file, text.as_bytes()).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&temp, &target));
    if done.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    done
}

pub fn font_files() -> Vec<(&'static str, String)> {
    let windows = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_default().join("Fonts");
    [
        ("Consolas", windows.join("consola.ttf")),
        ("Cascadia Code", windows.join("CascadiaCode.ttf")),
        ("Cascadia Mono", windows.join("CascadiaMono.ttf")),
        ("Fira Code", windows.join("FiraCode-Regular.ttf")),
        ("Fira Code", "/usr/share/fonts/truetype/firacode/FiraCode-Regular.ttf".into()),
        ("Fira Code", "/Library/Fonts/FiraCode-Regular.ttf".into()),
        ("Courier New", windows.join("cour.ttf")),
        ("Lucida Console", windows.join("lucon.ttf")),
        ("Menlo", "/System/Library/Fonts/Menlo.ttc".into()),
        ("Monaco", "/System/Library/Fonts/Monaco.ttf".into()),
        ("DejaVu Sans Mono", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf".into()),
        ("Liberation Mono", "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf".into()),
        ("Ubuntu Mono", "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf".into()),
    ]
    .into_iter()
    .filter(|(_, file)| file.is_file())
    .map(|(name, file)| (name, file.to_string_lossy().into_owned()))
    .collect()
}

impl Settings {
    pub fn path() -> PathBuf {
        dir().join("settings.json")
    }

    pub fn load() -> Self {
        crate::layers::load()
    }

    pub fn save(&mut self) {
        *self = crate::layers::save(self);
    }

    pub fn lang(&self, id: &str) -> &Settings {
        self.langs.get(id).unwrap_or(self)
    }

    pub fn of(&self, path: Option<&Path>) -> &Settings {
        let folder = path.and_then(|p| self.folders.iter().filter(|(f, _)| p.starts_with(f)).max_by_key(|(f, _)| f.components().count()));
        let base = folder.map_or(self, |(_, s)| s);
        match path {
            Some(path) if !base.langs.is_empty() => base.lang(&crate::lsp::language_id(path)),
            _ => base,
        }
    }

    pub fn terminal(&self, name: &str) -> Option<&ShellProfile> {
        self.terminals.iter().find(|p| p.name == name)
    }

    pub fn default_profile(&self) -> Option<&ShellProfile> {
        self.terminal(&self.default_terminal).or_else(|| self.terminals.first())
    }

    pub fn run_command(&self, file: &Path, shell_path: &str, shell: crate::shell::Shell) -> Option<Result<String, String>> {
        let ext = file.extension()?.to_string_lossy().to_lowercase();
        Some(shell.fill(self.run.get(&ext)?, "{file}", shell_path))
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Backup {
    pub path: Option<PathBuf>,
    pub title: String,
    pub file: PathBuf,
    #[serde(default)]
    pub disk: Option<(usize, u64)>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct FolderState {
    pub grid: Option<serde_json::Value>,
    pub tree: Option<crate::explorer::TreeState>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pinned: Vec<(usize, PathBuf)>,
    pub used: u64,
}

const KEEP_FOLDER_STATES: usize = 50;

fn merge_changed<V: Clone + PartialEq>(mine: &mut BTreeMap<PathBuf, V>, known: &mut BTreeMap<PathBuf, V>, disk: &mut BTreeMap<PathBuf, V>, open: &Path) {
    let folders: std::collections::BTreeSet<_> = mine.keys().chain(known.keys()).cloned().collect();
    for folder in folders {
        match mine.get(&folder) {
            now if now == known.get(&folder) => {}
            Some(value) => drop(disk.insert(folder, value.clone())),
            None => drop(disk.remove(&folder)),
        }
    }
    let here = mine.remove(open);
    mine.clone_from(disk);
    match here {
        Some(value) => drop(mine.insert(open.to_path_buf(), value)),
        None => drop(mine.remove(open)),
    }
    known.clone_from(mine);
}

fn sync_changed<V: Clone + PartialEq>(mine: &mut BTreeMap<PathBuf, V>, known: &mut BTreeMap<PathBuf, V>, disk: BTreeMap<PathBuf, V>, open: &Path) {
    let here = (mine.remove(open), known.remove(open));
    merge_changed(mine, known, &mut disk.clone(), open);
    *known = disk;
    known.remove(open);
    mine.extend(here.0.map(|value| (open.to_path_buf(), value)));
    known.extend(here.1.map(|value| (open.to_path_buf(), value)));
}

fn merge_states(mine: &mut BTreeMap<PathBuf, FolderState>, theirs: BTreeMap<PathBuf, FolderState>) {
    for (key, state) in theirs {
        if mine.get(&key).is_none_or(|m| m.used < state.used) {
            mine.insert(key, state);
        }
    }
    while mine.len() > KEEP_FOLDER_STATES {
        let Some(oldest) = mine.iter().min_by_key(|(_, s)| s.used).map(|(k, _)| k.clone()) else { break };
        mine.remove(&oldest);
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Session {
    pub folder: Option<PathBuf>,
    pub workspace: crate::workspace::Workspace,
    pub folder_states: BTreeMap<PathBuf, FolderState>,
    pub files: Vec<PathBuf>,
    pub pinned: Vec<(usize, PathBuf)>,
    pub grid: Option<serde_json::Value>,
    pub backups: Vec<Backup>,
    pub remote_files: Vec<crate::remote::File>,
    pub recent: Vec<PathBuf>,
    pub recent_files: Vec<PathBuf>,
    pub sidebar: bool,
    pub panel: bool,
    pub ai: bool,
    pub outline: bool,
    pub outline_sort: u8,
    pub timeline: bool,
    pub explorer_sizes: [Option<f32>; 4],
    pub agent_changes: crate::agent_changes::Strip,
    pub breakpoints: BTreeMap<PathBuf, BTreeMap<PathBuf, Vec<crate::debug::Breakpoint>>>,
    pub function_breakpoints: BTreeMap<PathBuf, Vec<crate::debug::FunctionBreakpoint>>,
    pub watches: BTreeMap<PathBuf, Vec<String>>,
    pub style_marks: crate::editor::mark_style::Files,
    pub bookmarks: BTreeMap<PathBuf, crate::editor::bookmarks::Files>,
    pub hotkey_files: crate::editor::hotkey_files::Saved,
    #[serde(skip)]
    pub known_bookmarks: BTreeMap<PathBuf, crate::editor::bookmarks::Files>,
    #[serde(skip)]
    pub known_hotkey_files: crate::editor::hotkey_files::Saved,
    pub python: BTreeMap<PathBuf, PathBuf>,
    pub layouts: crate::editor::layouts::Saved,
    pub layout: crate::workbench::Workbench,
    pub recent_commands: Vec<String>,
    pub commit_message: String,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            folder: None,
            workspace: Default::default(),
            folder_states: BTreeMap::new(),
            files: vec![],
            pinned: vec![],
            grid: None,
            backups: vec![],
            remote_files: vec![],
            recent: vec![],
            recent_files: vec![],
            sidebar: true,
            panel: true,
            ai: false,
            outline: true,
            outline_sort: 0,
            timeline: false,
            explorer_sizes: [None; 4],
            agent_changes: Default::default(),
            breakpoints: BTreeMap::new(),
            function_breakpoints: BTreeMap::new(),
            watches: BTreeMap::new(),
            style_marks: BTreeMap::new(),
            bookmarks: BTreeMap::new(),
            hotkey_files: BTreeMap::new(),
            known_bookmarks: BTreeMap::new(),
            known_hotkey_files: BTreeMap::new(),
            python: BTreeMap::new(),
            layouts: BTreeMap::new(),
            layout: Default::default(),
            recent_commands: vec![],
            commit_message: String::new(),
        }
    }
}

impl Session {
    pub fn workspace_key(&self) -> Option<PathBuf> {
        self.workspace.file.clone().or_else(|| self.folder.clone().filter(|_| !self.workspace.is_multi()))
    }

    fn path() -> PathBuf {
        dir().join("session.json")
    }

    pub fn load() -> Self {
        let mut session: Self = read(&Self::path()).unwrap_or_default();
        session.known_bookmarks.clone_from(&session.bookmarks);
        session.known_hotkey_files.clone_from(&session.hotkey_files);
        session
    }

    fn on_disk() -> Option<Self> {
        let path = Self::path();
        if path.exists() { read(&path) } else { Some(Self::default()) }
    }

    pub fn save(&mut self) {
        if !Self::shares_recent() {
            return;
        }
        if let Some(mut disk) = Self::on_disk() {
            merge_states(&mut self.folder_states, std::mem::take(&mut disk.folder_states));
            (self.recent, self.recent_files) = (disk.recent.clone(), disk.recent_files.clone());
            let open = self.folder.clone().unwrap_or_default();
            merge_changed(&mut self.bookmarks, &mut self.known_bookmarks, &mut disk.bookmarks, &open);
            merge_changed(&mut self.hotkey_files, &mut self.known_hotkey_files, &mut disk.hotkey_files, &open);
            if crate::windows::secondary() {
                disk.folder_states = self.folder_states.clone();
                return write(&Self::path(), &disk);
            }
            return write(&Self::path(), &Self { bookmarks: disk.bookmarks, hotkey_files: disk.hotkey_files, ..self.clone() });
        }
        if !crate::windows::secondary() {
            write(&Self::path(), self);
        }
    }

    pub fn sync_states(&mut self) {
        if Self::shares_recent()
            && let Some(disk) = Self::on_disk()
        {
            merge_states(&mut self.folder_states, disk.folder_states);
            let open = self.folder.clone().unwrap_or_default();
            sync_changed(&mut self.bookmarks, &mut self.known_bookmarks, disk.bookmarks, &open);
            sync_changed(&mut self.hotkey_files, &mut self.known_hotkey_files, disk.hotkey_files, &open);
        }
    }

    fn shares_recent() -> bool {
        !cfg!(test) && std::env::var_os("HALO_COMMANDS").is_none()
    }

    // every window writes its recents straight to disk so the jump list and other windows see them
    fn update_recent(&mut self, update: impl Fn(&mut Session)) {
        update(self);
        if Self::shares_recent()
            && let Some(mut disk) = Self::on_disk()
        {
            update(&mut disk);
            (self.recent, self.recent_files) = (disk.recent.clone(), disk.recent_files.clone());
            write(&Self::path(), &disk);
        }
    }

    pub fn remember(&mut self, folder: &Path) {
        self.update_recent(|s| push_recent(&mut s.recent, folder));
    }

    pub fn remember_file(&mut self, file: &Path) {
        self.update_recent(|s| push_recent(&mut s.recent_files, file));
    }
}

fn push_recent(list: &mut Vec<PathBuf>, path: &Path) {
    list.retain(|p| p != path);
    list.insert(0, path.to_path_buf());
    list.truncate(10);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_run_commands_and_keeps_old_settings_files_readable() {
        let settings: Settings = serde_json::from_str(r#"{"theme":"light","tasks":[{"name":"build","command":"cargo build"}]}"#).unwrap();
        assert_eq!(settings.theme, "light");
        assert_eq!(settings.tasks[0].command, "cargo build");
        assert!(settings.lsp && settings.code_lens && !settings.format_on_save);
        assert_eq!(settings.servers.get("rs").map(String::as_str), Some("rust-analyzer"));
        assert_eq!(settings.run_command(Path::new("a/b.PY"), "x y.py", crate::shell::Shell::Cmd), Some(Ok("python \"x y.py\"".into())));
        assert_eq!(settings.run_command(Path::new("notes.txt"), "notes.txt", crate::shell::Shell::Cmd), None);
    }

    #[test]
    fn sessions_keep_pinned_tabs_and_old_files_still_load() {
        let session = Session { pinned: vec![(1, PathBuf::from("a.rs"))], ..Session::default() };
        let back: Session = serde_json::from_str(&serde_json::to_string(&session).unwrap()).unwrap();
        assert_eq!(back.pinned, vec![(1, PathBuf::from("a.rs"))]);
        let old: Session = serde_json::from_str(r#"{"folder":null,"files":["x.rs"],"sidebar":false}"#).unwrap();
        assert!(old.pinned.is_empty() && old.files.len() == 1 && !old.sidebar);
    }

    #[test]
    fn a_reader_never_sees_a_half_written_file() {
        let dir = std::env::temp_dir().join(format!("halo-write-{}", std::process::id()));
        let path = dir.join("session.json");
        let list: Vec<PathBuf> = (0..5000).map(|i| PathBuf::from(format!("some/folder/file-{i}.rs"))).collect();
        write(&path, &list);
        std::thread::scope(|scope| {
            let writer = scope.spawn(|| (0..50).for_each(|_| write(&path, &list)));
            while !writer.is_finished() {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    assert_eq!(serde_json::from_str::<Vec<PathBuf>>(&text).unwrap().len(), list.len());
                }
            }
        });
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pins_of_two_windows_are_all_kept() {
        let map = |list: &[(&str, u8)]| list.iter().map(|(f, v)| (PathBuf::from(f), *v)).collect::<BTreeMap<_, _>>();
        let mut disk = map(&[("a", 1), ("b", 1), ("gone", 1)]);
        let (mut one, mut two) = (disk.clone(), disk.clone());
        let (mut one_known, mut two_known) = (disk.clone(), disk.clone());
        two.insert("b".into(), 2);
        two.insert("new".into(), 2);
        two.remove(Path::new("gone"));
        merge_changed(&mut two, &mut two_known, &mut disk, Path::new("b"));
        assert_eq!(disk, map(&[("a", 1), ("b", 2), ("new", 2)]));
        one.insert("a".into(), 3);
        merge_changed(&mut one, &mut one_known, &mut disk, Path::new("a"));
        assert_eq!(disk, map(&[("a", 3), ("b", 2), ("new", 2)]));
        assert_eq!((&one, &one_known), (&disk, &disk));
        merge_changed(&mut two, &mut two_known, &mut disk, Path::new("b"));
        assert_eq!(two, map(&[("a", 3), ("b", 2), ("new", 2)]));
    }

    #[test]
    fn opening_a_folder_takes_the_pins_another_window_saved() {
        let map = |list: &[(&str, u8)]| list.iter().map(|(f, v)| (PathBuf::from(f), *v)).collect::<BTreeMap<_, _>>();
        let mut known = map(&[("x", 1), ("z", 1)]);
        let mut mine = map(&[("x", 1), ("z", 5)]);
        let mut disk = map(&[("x", 2), ("y", 2), ("z", 1)]);
        sync_changed(&mut mine, &mut known, disk.clone(), Path::new("x"));
        assert_eq!(mine, map(&[("x", 1), ("y", 2), ("z", 5)]));
        mine.insert("y".into(), 3);
        merge_changed(&mut mine, &mut known, &mut disk, Path::new("y"));
        assert_eq!(disk, map(&[("x", 2), ("y", 3), ("z", 5)]));
    }

    #[test]
    fn folder_states_of_two_windows_merge_newest_first_and_stay_bounded() {
        let state = |used, file: &str| FolderState { used, files: vec![PathBuf::from(file)], ..Default::default() };
        let mut mine = BTreeMap::from([("a".into(), state(5, "mine-a")), ("b".into(), state(1, "mine-b"))]);
        let theirs = BTreeMap::from([("a".into(), state(3, "their-a")), ("b".into(), state(4, "their-b")), ("c".into(), state(2, "their-c"))]);
        merge_states(&mut mine, theirs);
        let files: Vec<_> = mine.values().map(|s| s.files[0].to_string_lossy().into_owned()).collect();
        assert_eq!(files, ["mine-a", "their-b", "their-c"]);
        let many = (0..60).map(|i| (PathBuf::from(format!("f{i}")), state(i + 10, "x"))).collect();
        merge_states(&mut mine, many);
        assert_eq!(mine.len(), KEEP_FOLDER_STATES);
        assert!(!mine.contains_key(Path::new("a")) && mine.contains_key(Path::new("f59")) && !mine.contains_key(Path::new("f9")));
    }
}
