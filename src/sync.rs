use crate::profiles::{self, FILES};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};

const DESCRIPTION: &str = "Halo Settings Sync";
const ACTIVE: &str = "active-profile";
pub const SESSION_PREFIX: &str = "edit-session-";

const SERVERS: &str = "ai_mcp_servers";

fn servers(text: &str) -> Result<Option<Value>, String> {
    if !text.contains(SERVERS) {
        return Ok(None);
    }
    crate::jsonc::parse(text.trim_start_matches('\u{feff}')).map(Some)
}

fn secrets(doc: &mut Value, mut change: impl FnMut(&str, &str, &str, &mut Value)) {
    for (server, spec) in doc.get_mut(SERVERS).and_then(Value::as_object_mut).into_iter().flatten() {
        for group in ["env", "headers"] {
            for (name, value) in spec.get_mut(group).and_then(Value::as_object_mut).into_iter().flatten() {
                change(server, group, name, value);
            }
        }
    }
}

fn blank(files: &mut BTreeMap<String, String>) -> Result<(), String> {
    for (name, text) in files.iter_mut().filter(|(name, _)| name.ends_with("settings.json")) {
        let Some(mut doc) = servers(text).map_err(|e| format!("{name} could not be read, so nothing was uploaded: {e}"))? else { continue };
        let mut found = false;
        secrets(&mut doc, |_, _, _, value| {
            found = true;
            *value = json!("");
        });
        if found {
            *text = serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn keep(text: &str, local: &[Value]) -> Option<String> {
    let mut doc = servers(text).ok()??;
    let mut found = false;
    secrets(&mut doc, |server, group, name, value| {
        if let Some(mine) = local.iter().find_map(|l| l.get(SERVERS)?.get(server)?.get(group)?.get(name)).filter(|mine| *mine != value) {
            found = true;
            *value = mine.clone();
        }
    });
    found.then(|| serde_json::to_string_pretty(&doc).ok())?
}

pub fn gather(base: &Path) -> BTreeMap<String, String> {
    let read = |path: &Path| std::fs::read_to_string(path).ok().filter(|t| !t.trim().is_empty());
    let mut files = BTreeMap::new();
    for file in FILES {
        if let Some(text) = read(&base.join(file)) {
            files.insert(file.to_owned(), text);
        }
    }
    files.insert(ACTIVE.to_owned(), profiles::active(base));
    for name in profiles::list(base) {
        for file in FILES {
            if let Some(text) = read(&profiles::root(base).join(&name).join(file)) {
                files.insert(format!("profiles__{name}__{file}"), text);
            }
        }
    }
    files
}

pub fn scatter(base: &Path, files: &BTreeMap<String, String>) -> Result<usize, String> {
    let backup = base.join("sync-backup");
    std::fs::create_dir_all(&backup).map_err(|e| e.to_string())?;
    for file in FILES.iter().chain(["profile"].iter()) {
        if base.join(file).is_file() {
            std::fs::copy(base.join(file), backup.join(file)).map_err(|e| e.to_string())?;
        }
    }
    let mut written = 0;
    let active = profiles::active(base);
    let incoming = files.get(ACTIVE).map_or(active.clone(), |name| name.trim().to_owned());
    for (name, text) in files {
        let target = match name.strip_prefix("profiles__").and_then(|rest| rest.rsplit_once("__")) {
            Some((profile, file)) if profiles::valid(profile).is_ok() && FILES.contains(&file) => profiles::root(base).join(profile).join(file),
            Some(_) => continue,
            None if name == ACTIVE && profiles::valid(text.trim()).is_ok() => base.join("profile"),
            None if FILES.contains(&name.as_str()) => base.join(name),
            None => continue,
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let profile = name.strip_prefix("profiles__").and_then(|rest| rest.rsplit_once("__")).map_or(incoming.as_str(), |(profile, _)| profile);
        let sources = [(profile == active).then(|| base.join("settings.json")), Some(profiles::root(base).join(profile).join("settings.json"))];
        let kept = name.ends_with("settings.json").then(|| {
            let local: Vec<Value> = sources.into_iter().flatten().filter_map(|path| servers(&std::fs::read_to_string(path).ok()?).ok()?).collect();
            keep(text, &local)
        });
        std::fs::write(&target, kept.flatten().as_ref().unwrap_or(text)).map_err(|e| format!("{}: {e}", target.display()))?;
        written += 1;
    }
    Ok(written)
}

fn gh(base: &Path, args: &[&str], body: Option<&Value>) -> Result<String, String> {
    let input = std::env::temp_dir().join(format!("halo-sync-{}-{:?}.json", std::process::id(), std::thread::current().id()));
    let input_text = input.to_string_lossy().into_owned();
    let mut all: Vec<&str> = args.to_vec();
    if let Some(body) = body {
        std::fs::write(&input, body.to_string()).map_err(|e| e.to_string())?;
        all.extend(["--input", &input_text]);
    }
    let out = crate::git::command("gh", base, &all);
    let _ = std::fs::remove_file(&input);
    out.map_err(|e| match e.contains("gh auth login") || e.contains("not logged") {
        true => "Sign in to GitHub first: run gh auth login, or use the Accounts menu.".to_owned(),
        false => e,
    })
}

fn gist_id(base: &Path) -> Result<Option<String>, String> {
    let stored = std::fs::read_to_string(base.join("sync.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v["gist"].as_str().map(str::to_owned));
    if stored.is_some() {
        return Ok(stored);
    }
    let found = gh(base, &["api", "gists", "--paginate", "--jq", &format!(".[] | select(.description == \"{DESCRIPTION}\") | .id")], None)?;
    Ok(found.lines().next().map(|id| id.trim().to_owned()).filter(|id| !id.is_empty()))
}

fn remember(base: &Path, id: &str) {
    crate::settings::write(&base.join("sync.json"), &json!({ "gist": id }));
}

pub fn upload(base: &Path) -> Result<String, String> {
    let mut local = gather(base);
    blank(&mut local)?;
    let mut files: Map<String, Value> = local.iter().map(|(name, text)| (name.clone(), json!({ "content": text }))).collect();
    match gist_id(base)? {
        Some(id) => {
            let remote = gh(base, &["api", &format!("gists/{id}"), "--jq", ".files | keys[]"], None)?;
            for name in remote.lines().map(str::trim).filter(|n| !n.is_empty() && !n.starts_with(SESSION_PREFIX) && !local.contains_key(*n)) {
                files.insert(name.to_owned(), Value::Null);
            }
            gh(base, &["api", "--method", "PATCH", &format!("gists/{id}"), "--jq", ".id"], Some(&json!({ "files": files })))?;
            remember(base, &id);
        }
        None => {
            let id = gh(base, &["api", "--method", "POST", "gists", "--jq", ".id"], Some(&json!({ "description": DESCRIPTION, "public": false, "files": files })))?;
            remember(base, id.trim());
        }
    }
    Ok(format!("Uploaded {} settings files to a secret gist.", local.len()))
}

pub fn download(base: &Path) -> Result<String, String> {
    let Some(id) = gist_id(base)? else { return Err("No synced settings yet. Run Settings Sync: Upload Settings on the other machine first.".into()) };
    let text = gh(base, &["api", &format!("gists/{id}")], None)?;
    let gist: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut files = BTreeMap::new();
    for (name, file) in gist["files"].as_object().into_iter().flatten().filter(|(name, _)| !name.starts_with(SESSION_PREFIX)) {
        if file["truncated"].as_bool() == Some(true) {
            return Err(format!("{name} is too large to sync."));
        }
        files.insert(name.clone(), file["content"].as_str().unwrap_or_default().to_owned());
    }
    remember(base, &id);
    let written = scatter(base, &files)?;
    Ok(format!("Downloaded {written} settings files. The previous ones are in sync-backup in the settings folder."))
}

pub fn read_file(base: &Path, name: &str) -> Result<Option<String>, String> {
    let Some(id) = gist_id(base)? else { return Ok(None) };
    let gist: Value = serde_json::from_str(&gh(base, &["api", &format!("gists/{id}")], None)?).map_err(|e| e.to_string())?;
    let Some(file) = gist["files"].get(name) else { return Ok(None) };
    if file["truncated"].as_bool() == Some(true) {
        return Err(format!("{name} is too large to read back from the gist."));
    }
    Ok(file["content"].as_str().map(str::to_owned))
}

pub fn write_file(base: &Path, name: &str, text: &str) -> Result<(), String> {
    let id = match gist_id(base)? {
        Some(id) => id,
        None => {
            upload(base)?;
            gist_id(base)?.ok_or("Could not set up the Settings Sync gist.")?
        }
    };
    gh(base, &["api", "--method", "PATCH", &format!("gists/{id}"), "--jq", ".id"], Some(&json!({ "files": { name: { "content": text } } })))?;
    remember(base, &id);
    Ok(())
}

#[derive(Default)]
pub struct Sync {
    rx: Option<Receiver<(bool, Result<String, String>)>>,
}

impl Sync {
    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }

    pub fn start(&mut self, pull: bool, ctx: &eframe::egui::Context) {
        if self.busy() {
            return crate::ui::notify_info("Settings Sync is already running.");
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let base = crate::settings::dir();
            let _ = tx.send((pull, if pull { download(&base) } else { upload(&base) }));
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    pub fn poll(&mut self) -> Option<bool> {
        let (pull, result) = self.rx.as_ref()?.try_recv().ok()?;
        self.rx = None;
        match result {
            Ok(message) => crate::ui::notify_info(message),
            Err(error) => crate::ui::notify(format!("Settings Sync: {error}")),
        }
        Some(pull)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_secrets_stay_on_their_computer() {
        let dir = std::env::temp_dir().join(format!("halo-sync-secrets-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        let _ = std::fs::remove_dir_all(&dir);
        let text = |key: &str| format!(r#"{{ "ai_mcp_servers": {{ "gh": {{ "command": "x", "env": {{ "TOKEN": "{key}" }} }}, "web": {{ "url": "u", "headers": {{ "Auth": "{key}" }} }} }} }}"#);
        for (base, key) in [(&a, "secret-a"), (&b, "secret-b")] {
            std::fs::create_dir_all(base).unwrap();
            std::fs::write(base.join("settings.json"), text(key)).unwrap();
        }
        profiles::create(&a, "Work", true).unwrap();
        let mut files = gather(&a);
        files.insert("settings.json".into(), format!("// mine\n{}", text("secret-a")));
        blank(&mut files).unwrap();
        assert!(files.values().all(|t| !t.contains("secret")) && files["settings.json"].contains("TOKEN"));
        scatter(&b, &files).unwrap();
        let read = |path: &str| serde_json::from_str::<Value>(&std::fs::read_to_string(b.join(path)).unwrap()).unwrap()[SERVERS].clone();
        let default = read("profiles/Default/settings.json");
        assert_eq!((&default["gh"]["env"]["TOKEN"], &default["web"]["headers"]["Auth"]), (&json!("secret-b"), &json!("secret-b")));
        assert_eq!(read("settings.json")["gh"]["env"]["TOKEN"], "");
        files.insert("settings.json".into(), format!("{{ {}", text("secret-a")));
        assert!(blank(&mut files).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gathers_and_scatters_profiles_with_a_backup() {
        let dir = std::env::temp_dir().join(format!("halo-sync-{}", std::process::id()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("settings.json"), "{\"theme\":\"light\"}").unwrap();
        profiles::create(&a, "Work", true).unwrap();
        std::fs::write(a.join("keybindings.json"), "[1]").unwrap();
        let files = gather(&a);
        assert_eq!(files.keys().collect::<Vec<_>>(), ["active-profile", "keybindings.json", "profiles__Default__settings.json", "profiles__Work__settings.json", "settings.json"]);
        assert_eq!(files["active-profile"], "Work");
        std::fs::write(b.join("settings.json"), "{\"theme\":\"dark\"}").unwrap();
        let mut hostile = files.clone();
        hostile.insert("profiles__..__settings.json".into(), "x".into());
        hostile.insert("evil.txt".into(), "x".into());
        assert_eq!(scatter(&b, &hostile).unwrap(), 5);
        assert_eq!(std::fs::read_to_string(b.join("sync-backup").join("settings.json")).unwrap(), "{\"theme\":\"dark\"}");
        assert_eq!(std::fs::read_to_string(b.join("settings.json")).unwrap(), "{\"theme\":\"light\"}");
        assert_eq!(profiles::active(&b), "Work");
        assert!(profiles::root(&b).join("Default").join("settings.json").is_file() && !b.join("evil.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
