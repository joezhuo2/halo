use crate::theme::Theme;
use crate::ui;
use eframe::egui::{self, RichText, TextEdit, Ui};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

const MANAGED: [&str; 7] = ["type", "command", "args", "env", "url", "headers", "disabled"];

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    pub spec: Map<String, Value>,
    pub user: bool,
}

impl Server {
    pub fn enabled(&self) -> bool {
        self.spec.get("disabled").and_then(Value::as_bool) != Some(true)
    }

    fn text(&self, key: &str) -> &str {
        self.spec.get(key).and_then(Value::as_str).unwrap_or_default()
    }

    fn url(&self) -> Option<&str> {
        self.spec.get("url").and_then(Value::as_str)
    }

    pub fn transport(&self) -> &str {
        match self.url() {
            Some(_) if self.text("type") == "sse" => "sse",
            Some(_) => "http",
            None => "stdio",
        }
    }

    fn list(&self, key: &str) -> Vec<String> {
        let items = self.spec.get(key).and_then(Value::as_array).into_iter().flatten();
        items.map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).collect()
    }

    fn pairs(&self, key: &str) -> Vec<(String, String)> {
        let items = self.spec.get(key).and_then(Value::as_object).into_iter().flatten();
        items.map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_owned))).collect()
    }

    pub fn target(&self) -> String {
        let quote = |a: String| if a.contains(' ') { format!("\"{a}\"") } else { a };
        self.url().map_or_else(|| std::iter::once(self.text("command").to_owned()).chain(self.list("args")).map(quote).collect::<Vec<_>>().join(" "), str::to_owned)
    }

    fn launch_spec(&self) -> Map<String, Value> {
        let mut spec = self.spec.clone();
        spec.remove("disabled");
        spec
    }
}

pub fn file(root: &Path) -> PathBuf {
    root.join(".mcp.json")
}

pub fn gemini_file(root: &Path) -> PathBuf {
    root.join(".gemini").join("settings.json")
}

fn servers(map: &Map<String, Value>, user: bool) -> Vec<Server> {
    map.iter().filter_map(|(name, spec)| Some(Server { name: name.clone(), spec: spec.as_object()?.clone(), user })).collect()
}

pub fn check(doc: &Value) -> Result<(), String> {
    let object = doc.as_object().ok_or(".mcp.json must contain an object.")?;
    let Some(list) = object.get("mcpServers") else { return Ok(()) };
    let list = list.as_object().ok_or("\"mcpServers\" in .mcp.json must be an object.")?;
    for (name, spec) in list {
        let spec = spec.as_object().ok_or(format!("MCP server \"{name}\" must be an object."))?;
        let text = |key: &str| spec.get(key).is_none_or(Value::is_string);
        let strings = |key: &str| spec.get(key).is_none_or(|v| v.as_object().is_some_and(|m| m.values().all(Value::is_string)));
        if !matches!(spec.get("type").and_then(Value::as_str), None | Some("stdio" | "http" | "sse")) || !text("type") {
            return Err(format!("MCP server \"{name}\" has an unknown type; use stdio, http or sse."));
        }
        if !spec.get("command").or(spec.get("url")).is_some_and(Value::is_string) || !text("command") || !text("url") {
            return Err(format!("MCP server \"{name}\" needs a \"command\" or a \"url\" string."));
        }
        if !spec.get("args").is_none_or(|v| v.as_array().is_some_and(|a| a.iter().all(Value::is_string))) {
            return Err(format!("\"args\" of MCP server \"{name}\" must be a list of strings."));
        }
        if !strings("env") || !strings("headers") {
            return Err(format!("\"env\" and \"headers\" of MCP server \"{name}\" must map names to strings."));
        }
    }
    Ok(())
}

fn parse(text: &str) -> Result<Value, String> {
    let doc = crate::jsonc::parse(text.trim_start_matches('\u{feff}')).map_err(|e| format!(".mcp.json could not be read: {e}"))?;
    check(&doc)?;
    Ok(doc)
}

pub fn load(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{} could not be read: {e}.", path.display())),
    }
}

pub fn read(root: &Path) -> Result<Vec<Server>, String> {
    let Some(text) = load(&file(root))? else { return Ok(vec![]) };
    let doc = parse(&text)?;
    Ok(doc.get("mcpServers").and_then(Value::as_object).map(|m| servers(m, false)).unwrap_or_default())
}

pub fn to_map<'a>(list: impl IntoIterator<Item = &'a Server>) -> Map<String, Value> {
    list.into_iter().map(|s| (s.name.clone(), Value::Object(s.spec.clone()))).collect()
}

pub fn write(root: &Path, list: &[Server]) -> Result<(), String> {
    let path = file(root);
    let doc = load(&path).and_then(|text| text.map_or(Ok(json!({})), |text| parse(&text)));
    let mut doc = doc.map_err(|e| format!("{e} It was not changed."))?;
    let object = doc.as_object_mut().ok_or(".mcp.json must contain an object.")?;
    object.insert("mcpServers".into(), Value::Object(to_map(list.iter().filter(|s| !s.user))));
    let text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n";
    std::fs::write(&path, text).map_err(|e| format!("{} could not be written: {e}", path.display()))
}

pub fn merged(user: &Map<String, Value>, workspace: &[Server], trusted: bool) -> Vec<Server> {
    let mut out = servers(user, true);
    if trusted {
        for server in workspace {
            out.retain(|s| s.name != server.name);
            out.push(server.clone());
        }
    }
    out.retain(Server::enabled);
    out
}

fn toml(value: &Value) -> String {
    match value {
        Value::Array(items) => format!("[{}]", items.iter().map(toml).collect::<Vec<_>>().join(",")),
        Value::Object(map) => format!("{{{}}}", map.iter().map(|(k, v)| format!("{}={}", Value::from(k.as_str()), toml(v))).collect::<Vec<_>>().join(",")),
        Value::Null => "\"\"".into(),
        other => other.to_string(),
    }
}

fn pick(server: &Server, keys: &[(&str, &str)]) -> Map<String, Value> {
    keys.iter().filter_map(|(from, to)| Some((to.to_string(), server.spec.get(*from)?.clone()))).collect()
}

pub fn claude_args(list: &[Server]) -> Vec<String> {
    let user: Map<String, Value> = list.iter().filter(|s| s.user).map(|s| (s.name.clone(), Value::Object(s.launch_spec()))).collect();
    if user.is_empty() {
        return vec![];
    }
    vec!["--mcp-config".into(), json!({ "mcpServers": user }).to_string()]
}

pub fn codex_args(list: &[Server]) -> Vec<String> {
    let bare = |s: &&Server| s.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    list.iter()
        .filter(bare)
        .flat_map(|s| {
            let table = match s.url() {
                Some(_) => pick(s, &[("url", "url"), ("headers", "http_headers")]),
                None => pick(s, &[("command", "command"), ("args", "args"), ("env", "env"), ("cwd", "cwd")]),
            };
            ["-c".to_owned(), format!("mcp_servers.{}={}", s.name, toml(&Value::Object(table)))]
        })
        .collect()
}

pub fn opencode_env(list: &[Server]) -> Vec<(String, String)> {
    if list.is_empty() {
        return vec![];
    }
    let mcp: Map<String, Value> = list
        .iter()
        .map(|s| {
            let spec = match s.url() {
                Some(url) => json!({"type": "remote", "url": url, "headers": s.spec.get("headers").cloned().unwrap_or(json!({})), "enabled": true}),
                None => {
                    let command: Vec<String> = std::iter::once(s.text("command").to_owned()).chain(s.list("args")).collect();
                    json!({"type": "local", "command": command, "environment": s.spec.get("env").cloned().unwrap_or(json!({})), "enabled": true})
                }
            };
            (s.name.clone(), spec)
        })
        .collect();
    vec![("OPENCODE_CONFIG_CONTENT".into(), json!({ "mcp": mcp }).to_string())]
}

fn gemini_spec(server: &Server) -> Value {
    Value::Object(match server.transport() {
        "stdio" => pick(server, &[("command", "command"), ("args", "args"), ("env", "env"), ("cwd", "cwd")]),
        "sse" => pick(server, &[("url", "url"), ("headers", "headers")]),
        _ => pick(server, &[("url", "httpUrl"), ("headers", "headers")]),
    })
}

pub fn gemini_merge(text: Option<&str>, list: &[Server]) -> Result<String, String> {
    let mut doc = match text {
        Some(text) => crate::jsonc::parse(text.trim_start_matches('\u{feff}')).map_err(|e| format!("The Gemini settings could not be read, so they were not changed: {e}"))?,
        None => json!({}),
    };
    let object = doc.as_object_mut().ok_or("The Gemini settings file must contain an object.")?;
    let servers = object.entry("mcpServers").or_insert(json!({})).as_object_mut().ok_or("\"mcpServers\" in the Gemini settings must be an object.")?;
    for server in list {
        servers.insert(server.name.clone(), gemini_spec(server));
    }
    Ok(serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())? + "\n")
}

pub fn for_cli(cli: &str, user: &Map<String, Value>, root: Option<&Path>) -> (Vec<String>, Vec<(String, String)>) {
    let workspace = match root.map(read) {
        Some(Err(error)) => {
            ui::notify(error);
            vec![]
        }
        Some(Ok(list)) => list,
        None => vec![],
    };
    let list = merged(user, &workspace, root.is_some_and(crate::trust::trusted));
    match cli {
        "claude" => (claude_args(&list), vec![]),
        "codex" => (codex_args(&list), vec![]),
        "opencode" => (vec![], opencode_env(&list)),
        _ => (vec![], vec![]),
    }
}

#[derive(Clone, Default)]
struct Form {
    index: Option<usize>,
    name: String,
    kind: usize,
    command: String,
    args: String,
    env: Vec<(String, String)>,
    url: String,
    headers: Vec<(String, String)>,
    user: bool,
    enabled: bool,
    extra: Map<String, Value>,
}

impl Form {
    fn of(index: usize, s: &Server) -> Form {
        let kind = ["stdio", "http", "sse"].iter().position(|k| *k == s.transport()).unwrap_or(0);
        let extra = s.spec.iter().filter(|(k, _)| !MANAGED.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        let (command, url) = (s.text("command").to_owned(), s.url().unwrap_or_default().to_owned());
        Form { index: Some(index), name: s.name.clone(), kind, command, args: s.list("args").join("\n"), env: s.pairs("env"), url, headers: s.pairs("headers"), user: s.user, enabled: s.enabled(), extra }
    }

    fn server(&self) -> Server {
        let mut spec = self.extra.clone();
        let pairs = |list: &[(String, String)]| Value::Object(list.iter().filter(|(k, _)| !k.trim().is_empty()).map(|(k, v)| (k.trim().to_owned(), json!(v))).collect());
        if self.kind == 0 {
            spec.insert("command".into(), json!(self.command.trim()));
            let args: Vec<&str> = self.args.lines().map(str::trim).filter(|a| !a.is_empty()).collect();
            if !args.is_empty() {
                spec.insert("args".into(), json!(args));
            }
            if self.env.iter().any(|(k, _)| !k.trim().is_empty()) {
                spec.insert("env".into(), pairs(&self.env));
            }
        } else {
            spec.insert("type".into(), json!(["stdio", "http", "sse"][self.kind]));
            spec.insert("url".into(), json!(self.url.trim()));
            if self.headers.iter().any(|(k, _)| !k.trim().is_empty()) {
                spec.insert("headers".into(), pairs(&self.headers));
            }
        }
        if !self.enabled {
            spec.insert("disabled".into(), json!(true));
        }
        Server { name: self.name.trim().to_owned(), spec, user: self.user }
    }

    fn problem(&self, list: &[Server]) -> Option<&'static str> {
        let name = self.name.trim();
        if name.is_empty() {
            Some("Give the server a name.")
        } else if list.iter().enumerate().any(|(i, s)| Some(i) != self.index && s.user == self.user && s.name == name) {
            Some("Another server in this scope has that name.")
        } else if self.kind == 0 && self.command.trim().is_empty() {
            Some("Enter the command that starts the server.")
        } else if self.kind > 0 && self.url.trim().is_empty() {
            Some("Enter the server URL.")
        } else {
            None
        }
    }
}

pub enum Act {
    Restart,
    Open(PathBuf),
    SaveUser(Map<String, Value>),
    WriteGemini,
}

#[derive(Default)]
pub struct Manager {
    pub open: bool,
    list: Vec<Server>,
    form: Option<Form>,
    remove: Option<usize>,
    error: Option<String>,
    changed: bool,
}

fn pairs_ui(ui: &mut Ui, id: &str, list: &mut Vec<(String, String)>, hint: &str) {
    let mut drop = None;
    for (i, (key, value)) in list.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(key).margin(crate::ui::FIELD).id_salt((id, i, 0)).hint_text("NAME").desired_width(150.0));
            ui.add(TextEdit::singleline(value).margin(crate::ui::FIELD).id_salt((id, i, 1)).hint_text("value").password(true).desired_width(220.0));
            if ui.small_button(ui::icons::X).on_hover_text("Remove").clicked() {
                drop = Some(i);
            }
        });
    }
    if let Some(i) = drop {
        list.remove(i);
    }
    if ui.small_button(format!("{} {hint}", ui::icons::PLUS)).clicked() {
        list.push(Default::default());
    }
}

impl Manager {
    pub fn show(&mut self, root: Option<&Path>, user: &Map<String, Value>) {
        let (workspace, error) = match root.map(read) {
            Some(Err(error)) => (vec![], Some(error)),
            Some(Ok(list)) => (list, None),
            None => (vec![], None),
        };
        self.list = workspace.into_iter().chain(servers(user, true)).collect();
        (self.open, self.form, self.remove, self.error, self.changed) = (true, None, None, error, false);
    }

    fn put(&mut self, root: Option<&Path>, acts: &mut Vec<Act>, index: Option<usize>, server: Server) -> bool {
        let (before, error, user) = (self.list.clone(), self.error.take(), server.user);
        let old = index.map(|i| self.list[i].user).filter(|old| *old != user);
        match index {
            Some(i) => self.list[i] = server,
            None => self.list.push(server),
        }
        self.save(root, acts, user);
        if self.error.is_some() {
            self.list = before;
            return false;
        }
        if user {
            self.error = error;
        }
        if let Some(old) = old {
            self.save(root, acts, old);
        }
        true
    }

    fn save(&mut self, root: Option<&Path>, acts: &mut Vec<Act>, user: bool) {
        self.changed = true;
        if user {
            acts.push(Act::SaveUser(to_map(self.list.iter().filter(|s| s.user))));
        } else if let Some(root) = root {
            self.error = write(root, &self.list).err();
        } else {
            self.error = Some("Workspace servers need an open folder.".into());
        }
    }

    pub fn ui(&mut self, ctx: &egui::Context, theme: &Theme, root: Option<&Path>, running: bool) -> Vec<Act> {
        let mut acts = vec![];
        if !self.open {
            return acts;
        }
        let trusted = root.is_some_and(crate::trust::trusted);
        let mut close = false;
        let modal = ui::modal(ctx, "mcp_servers", ui::Enter::Widget, |ui, _| {
            ui::outline(ui);
            ui.set_width(600.0);
            if let Some(mut form) = self.form.take() {
                let mut keep = true;
                ui.heading(if form.index.is_some() { "Edit MCP Server" } else { "Add MCP Server" });
                ui.add_space(6.0);
                egui::Grid::new("mcp_form").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label("Name");
                    ui.add(TextEdit::singleline(&mut form.name).margin(crate::ui::FIELD).desired_width(300.0));
                    ui.end_row();
                    ui.label("Scope");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut form.user, false, "Workspace (.mcp.json)");
                        ui.radio_value(&mut form.user, true, "User (all folders)");
                    });
                    ui.end_row();
                    ui.label("Type");
                    egui::ComboBox::from_id_salt("mcp_kind").selected_text(["stdio", "http", "sse"][form.kind]).show_ui(ui, |ui| {
                        for (i, kind) in ["stdio", "http", "sse"].iter().enumerate() {
                            ui.selectable_value(&mut form.kind, i, *kind);
                        }
                    });
                    ui.end_row();
                    if form.kind == 0 {
                        ui.label("Command");
                        ui.add(TextEdit::singleline(&mut form.command).margin(crate::ui::FIELD).hint_text("npx").desired_width(400.0));
                        ui.end_row();
                        ui.label("Arguments");
                        ui.add(TextEdit::multiline(&mut form.args).margin(crate::ui::FIELD).hint_text("One per line").desired_rows(3).desired_width(400.0));
                        ui.end_row();
                        ui.label("Environment");
                        ui.vertical(|ui| pairs_ui(ui, "mcp_env", &mut form.env, "Variable"));
                    } else {
                        ui.label("URL");
                        ui.add(TextEdit::singleline(&mut form.url).margin(crate::ui::FIELD).hint_text("https://").desired_width(400.0));
                        ui.end_row();
                        ui.label("Headers");
                        ui.vertical(|ui| pairs_ui(ui, "mcp_headers", &mut form.headers, "Header"));
                    }
                    ui.end_row();
                });
                ui.checkbox(&mut form.enabled, "Enabled");
                let secrets = form.env.iter().chain(&form.headers).any(|(_, v)| !v.is_empty());
                if !form.user && secrets {
                    ui.add_space(4.0);
                    ui.colored_label(theme.warning, ".mcp.json is a workspace file that may be committed. Put servers with secrets in the User scope.");
                    if ui.small_button("Use User scope").clicked() {
                        form.user = true;
                    }
                }
                let problem = form.problem(&self.list);
                if let Some(problem) = problem {
                    ui.colored_label(theme.text_dim, problem);
                }
                if let Some(error) = &self.error {
                    ui.colored_label(theme.warning, error);
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(problem.is_none(), egui::Button::new("Save")).clicked() {
                        keep = !self.put(root, &mut acts, form.index, form.server());
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
                if keep {
                    self.form = Some(form);
                }
                return;
            }
            ui.heading("MCP Servers");
            ui.label(RichText::new("Every AI CLI that Halo starts gets these servers. Claude Code reads .mcp.json itself and asks before starting its servers; Gemini needs AI: Write MCP Servers to Gemini Config.").color(theme.text_dim));
            if root.is_some() && !trusted {
                ui.colored_label(theme.warning, "This folder is not trusted, so its .mcp.json servers are not given to the CLIs.");
            }
            if let Some(error) = &self.error {
                ui.colored_label(theme.error, error);
            }
            ui.add_space(6.0);
            let (mut toggle, mut edit) = (None, None);
            if self.list.is_empty() {
                ui.label(RichText::new("No MCP servers yet.").color(theme.text_dim));
            }
            egui::Grid::new("mcp_list").num_columns(6).spacing([10.0, 4.0]).show(ui, |ui| {
                for (i, server) in self.list.iter().enumerate() {
                    let mut on = server.enabled();
                    if ui.checkbox(&mut on, "").on_hover_text("Enabled").changed() {
                        toggle = Some(i);
                    }
                    ui.label(&server.name);
                    ui.label(RichText::new(server.transport()).color(theme.text_dim));
                    let target: String = server.target().chars().take(48).collect();
                    let masked: Vec<String> = server.pairs("env").into_iter().chain(server.pairs("headers")).map(|(k, _)| format!("{k}=••••••")).collect();
                    let label = ui.label(target);
                    if !masked.is_empty() {
                        label.on_hover_text(masked.join("\n"));
                    }
                    ui.label(RichText::new(if server.user { "User" } else { "Workspace" }).color(theme.text_dim));
                    ui.horizontal(|ui| {
                        if ui.small_button("Edit").clicked() {
                            edit = Some(i);
                        }
                        if ui.small_button("Remove").clicked() {
                            self.remove = Some(i);
                        }
                    });
                    ui.end_row();
                }
            });
            if let Some(i) = toggle {
                let server = &mut self.list[i];
                match server.enabled() {
                    true => _ = server.spec.insert("disabled".into(), json!(true)),
                    false => _ = server.spec.remove("disabled"),
                }
                let user = server.user;
                self.save(root, &mut acts, user);
            }
            if let Some(i) = edit {
                self.form = Some(Form::of(i, &self.list[i]));
            }
            if let Some(i) = self.remove.filter(|i| *i < self.list.len()) {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(format!("Remove {}?", self.list[i].name));
                    if ui.button("Remove").clicked() {
                        let user = self.list.remove(i).user;
                        self.save(root, &mut acts, user);
                        self.remove = None;
                    }
                    if ui.button("Cancel").clicked() {
                        self.remove = None;
                    }
                });
            }
            if self.changed && running {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.colored_label(theme.text_dim, "Restart the session to apply.");
                    if ui.button("Restart").clicked() {
                        acts.push(Act::Restart);
                        self.changed = false;
                    }
                });
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button(format!("{} Add", ui::icons::PLUS)).clicked() {
                    self.form = Some(Form { user: root.is_none(), enabled: true, ..Default::default() });
                }
                if let Some(root) = root {
                    if ui.button("Open .mcp.json").clicked() {
                        let path = file(root);
                        if !path.exists() {
                            self.error = std::fs::write(&path, "{\n  \"mcpServers\": {}\n}\n").err().map(|e| format!("{} could not be written: {e}", path.display()));
                        }
                        acts.push(Act::Open(path));
                        close = true;
                    }
                    if ui.button("Write to Gemini Config...").clicked() {
                        acts.push(Act::WriteGemini);
                    }
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
        if close || modal.should_close() {
            self.open = false;
        }
        acts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("halo-mcp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_failed_move_to_the_workspace_keeps_the_user_server() {
        let root = dir("move");
        std::fs::write(file(&root), "{ broken").unwrap();
        let mine = Server { name: "mine".into(), spec: json!({"command": "x"}).as_object().unwrap().clone(), user: true };
        let mut manager = Manager { list: vec![mine.clone()], ..Default::default() };
        let mut acts = vec![];
        let moved = Server { user: false, ..mine };
        assert!(!manager.put(Some(&root), &mut acts, Some(0), moved.clone()));
        assert!(acts.is_empty() && manager.list[0].user && manager.error.is_some());
        std::fs::remove_file(file(&root)).unwrap();
        assert!(manager.put(Some(&root), &mut acts, Some(0), moved));
        assert!(matches!(&acts[..], [Act::SaveUser(left)] if left.is_empty()) && manager.error.is_none());
        assert_eq!(read(&root).unwrap()[0].name, "mine");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_replaced() {
        let root = dir("utf16");
        let bytes: Vec<u8> = "\u{feff}{\"mcpServers\": {}}".encode_utf16().flat_map(u16::to_le_bytes).collect();
        std::fs::write(file(&root), &bytes).unwrap();
        assert!(read(&root).is_err() && write(&root, &[]).unwrap_err().ends_with("It was not changed."));
        assert_eq!(std::fs::read(file(&root)).unwrap(), bytes);
        assert_eq!(load(&root.join("none.json")), Ok(None));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_and_writes_mcp_json_keeping_unknown_fields() {
        let root = dir("rw");
        assert!(read(&root).unwrap().is_empty());
        std::fs::write(file(&root), r#"{"other": 1, "mcpServers": {"fs": {"command": "npx", "args": ["-y", "fs"], "timeout": 5}, "web": {"type": "http", "url": "https://x/mcp"}}}"#).unwrap();
        let mut list = read(&root).unwrap();
        assert_eq!(list.iter().map(|s| (s.name.as_str(), s.transport())).collect::<Vec<_>>(), [("fs", "stdio"), ("web", "http")]);
        assert_eq!(list[0].target(), "npx -y fs");
        let mut form = Form::of(0, &list[0]);
        form.env.push(("TOKEN".into(), "s3cret".into()));
        form.enabled = false;
        list[0] = form.server();
        list.push(Server { name: "mine".into(), spec: json!({"command": "x"}).as_object().unwrap().clone(), user: true });
        write(&root, &list).unwrap();
        let doc: Value = serde_json::from_str(&std::fs::read_to_string(file(&root)).unwrap()).unwrap();
        assert_eq!(doc["other"], 1);
        assert_eq!(doc["mcpServers"]["fs"]["timeout"], 5);
        assert_eq!(doc["mcpServers"]["fs"]["env"]["TOKEN"], "s3cret");
        assert_eq!(doc["mcpServers"]["fs"]["disabled"], true);
        assert!(doc["mcpServers"].get("mine").is_none());
        std::fs::write(file(&root), r#"{"mcpServers": {"bad": {"args": "x"}}}"#).unwrap();
        assert!(read(&root).unwrap_err().contains("bad"));
        assert!(write(&root, &list).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn merges_lists_behind_the_trust_gate_and_builds_each_cli_launch() {
        let user = json!({"shared": {"command": "user-one"}, "remote": {"type": "sse", "url": "https://u/sse", "headers": {"Authorization": "Bearer t"}}, "off": {"command": "x", "disabled": true}});
        let user = user.as_object().unwrap();
        let spec = |v: Value| v.as_object().unwrap().clone();
        let workspace = vec![
            Server { name: "shared".into(), spec: spec(json!({"command": "ws-one"})), user: false },
            Server { name: "fs".into(), spec: spec(json!({"command": "npx", "args": ["-y", "a b"], "env": {"K": "v\"q"}})), user: false },
        ];
        let names = |list: &[Server]| list.iter().map(|s| (s.name.clone(), s.user)).collect::<Vec<_>>();
        assert_eq!(names(&merged(user, &workspace, false)), [("remote".into(), true), ("shared".into(), true)]);
        let list = merged(user, &workspace, true);
        assert_eq!(names(&list), [("remote".into(), true), ("shared".into(), false), ("fs".into(), false)]);

        let claude = claude_args(&list);
        assert_eq!(claude[0], "--mcp-config");
        let config: Value = serde_json::from_str(&claude[1]).unwrap();
        assert_eq!(config, json!({"mcpServers": {"remote": {"type": "sse", "url": "https://u/sse", "headers": {"Authorization": "Bearer t"}}}}));
        assert!(claude_args(&list[1..]).is_empty());

        assert_eq!(
            codex_args(&list),
            [
                "-c",
                r#"mcp_servers.remote={"http_headers"={"Authorization"="Bearer t"},"url"="https://u/sse"}"#,
                "-c",
                r#"mcp_servers.shared={"command"="ws-one"}"#,
                "-c",
                r#"mcp_servers.fs={"args"=["-y","a b"],"command"="npx","env"={"K"="v\"q"}}"#,
            ]
        );
        let odd = Server { name: "a.b".into(), spec: spec(json!({"command": "x"})), user: true };
        assert!(codex_args(&[odd]).is_empty());

        let env = opencode_env(&list);
        assert_eq!(env[0].0, "OPENCODE_CONFIG_CONTENT");
        let config: Value = serde_json::from_str(&env[0].1).unwrap();
        assert_eq!(config["mcp"]["fs"], json!({"type": "local", "command": ["npx", "-y", "a b"], "environment": {"K": "v\"q"}, "enabled": true}));
        assert_eq!(config["mcp"]["remote"]["type"], "remote");
        assert!(opencode_env(&[]).is_empty());

        let merged_text = gemini_merge(Some("{\n  // mine\n  \"theme\": \"x\", \"mcpServers\": {\"keep\": {\"command\": \"k\"}}\n}"), &list).unwrap();
        let gemini: Value = serde_json::from_str(&merged_text).unwrap();
        assert_eq!(gemini["theme"], "x");
        assert_eq!(gemini["mcpServers"]["keep"]["command"], "k");
        assert_eq!(gemini["mcpServers"]["remote"], json!({"url": "https://u/sse", "headers": {"Authorization": "Bearer t"}}));
        assert_eq!(gemini_spec(&Server { name: "h".into(), spec: spec(json!({"type": "http", "url": "https://h"})), user: true }), json!({"httpUrl": "https://h"}));
        assert!(gemini_merge(Some("[1]"), &list).is_err());
    }

    #[test]
    fn form_checks_names_and_round_trips() {
        let list = vec![Server { name: "a".into(), spec: Map::new(), user: true }];
        let mut form = Form { user: true, enabled: true, ..Default::default() };
        assert!(form.problem(&list).is_some());
        form.name = "a".into();
        assert_eq!(form.problem(&list), Some("Another server in this scope has that name."));
        form.user = false;
        assert_eq!(form.problem(&list), Some("Enter the command that starts the server."));
        form.command = "npx".into();
        form.args = "-y\n\n pkg \n".into();
        assert_eq!(form.problem(&list), None);
        assert_eq!(form.server().spec, *json!({"command": "npx", "args": ["-y", "pkg"]}).as_object().unwrap());
        form.kind = 1;
        form.url = "https://h".into();
        form.headers = vec![("X".into(), "y".into()), (" ".into(), "dropped".into())];
        assert_eq!(form.server().spec, *json!({"type": "http", "url": "https://h", "headers": {"X": "y"}}).as_object().unwrap());
    }
}
