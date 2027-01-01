use crate::command::Command;
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::{self, Align, Align2, CornerRadius, FontId, Key, Layout, Rect, ScrollArea, Sense, TextEdit, Ui, UiBuilder, pos2, vec2};
use serde_json::Value;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

#[derive(Clone, Debug, PartialEq)]
pub struct Repo {
    pub owner: String,
    pub name: String,
    pub reference: Option<String>,
    pub page: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: String,
    pub dir: bool,
}

enum Msg {
    Tree(String, String, Vec<Entry>, bool),
    File(u64, String, Result<String, String>),
    Failed(String),
}

pub fn parse_repo(input: &str) -> Option<Repo> {
    let text = input.trim().trim_end_matches('/');
    let text = ["https://", "http://", "git@"].iter().fold(text, |t, p| t.strip_prefix(p).unwrap_or(t));
    let text = ["github.com/", "github.com:", "www.github.com/"].iter().fold(text, |t, p| t.strip_prefix(p).unwrap_or(t));
    let (text, at) = text.split_once('@').map_or((text, None), |(t, r)| (t, Some(r.to_owned())));
    let mut parts = text.splitn(4, '/');
    let owner = parts.next().filter(|s| !s.is_empty())?.to_owned();
    let name = parts.next().filter(|s| !s.is_empty())?.trim_end_matches(".git").to_owned();
    let (reference, page) = match (parts.next(), parts.next()) {
        (Some("tree" | "blob"), Some(rest)) => (Some(crate::util::percent_decode(rest.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/'))), true),
        _ => (at, false),
    };
    let valid = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (valid(&owner) && valid(&name)).then_some(Repo { owner, name, reference: reference.filter(|r| !r.is_empty()), page })
}

pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn entries(tree: &Value) -> (Vec<Entry>, bool) {
    let list = tree["tree"].as_array().into_iter().flatten();
    let mut out: Vec<Entry> = list
        .filter_map(|e| Some(Entry { path: e["path"].as_str()?.to_owned(), dir: e["type"].as_str()? == "tree" }))
        .collect();
    let key = |e: &Entry| {
        let parts: Vec<&str> = e.path.split('/').collect();
        let last = parts.len() - 1;
        parts.iter().enumerate().map(|(i, p)| (i == last && !e.dir, p.to_lowercase())).collect::<Vec<_>>()
    };
    out.sort_by_cached_key(key);
    (out, tree["truncated"].as_bool().unwrap_or(false))
}

fn gh(args: &[&str]) -> Result<String, String> {
    crate::git::command("gh", &std::env::temp_dir(), args).map_err(|e| match e.starts_with("Could not run") {
        true => "The GitHub CLI (gh) is needed. Install it and run gh auth login.".to_owned(),
        false => e.lines().next().unwrap_or_default().to_owned(),
    })
}

fn resolve(given: &str, page: bool, mut ask: impl FnMut(&str) -> Result<String, String>) -> Result<(String, String, String), String> {
    let cuts = given.match_indices('/').map(|(at, _)| at).filter(|_| page).chain([given.len()]);
    let mut missing = String::new();
    for at in cuts {
        match ask(&given[..at]) {
            Ok(text) => return Ok((given[..at].to_owned(), given[at..].trim_start_matches('/').to_owned(), text)),
            Err(error) if error.contains("404") || error.contains("Not Found") => missing = error,
            Err(error) => return Err(error),
        }
    }
    Err(missing)
}

fn load_tree(repo: &Repo) -> Result<(String, String, Vec<Entry>, bool), String> {
    let base = format!("repos/{}/{}", repo.owner, repo.name);
    let given = match &repo.reference {
        Some(r) => r.clone(),
        None => gh(&["api", &base, "--jq", ".default_branch"])?.trim().to_owned(),
    };
    let (reference, inside, text) = resolve(&given, repo.page, |r| gh(&["api", &format!("{base}/git/trees/{}?recursive=1", encode(r))]))?;
    let tree: Value = serde_json::from_str(&text).map_err(|e| format!("GitHub sent an unexpected reply: {e}"))?;
    let (list, truncated) = entries(&tree);
    Ok((reference, inside, list, truncated))
}

pub struct RemoteView {
    input: String,
    repo: Option<Repo>,
    reference: String,
    entries: Vec<Entry>,
    truncated: bool,
    open: HashSet<String>,
    filter: String,
    fetching: HashSet<String>,
    round: u64,
    loading: bool,
    error: Option<String>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    focus: bool,
}

impl RemoteView {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        let empty = HashSet::new();
        Self { input: String::new(), repo: None, reference: String::new(), entries: vec![], truncated: false, open: empty.clone(), filter: String::new(), fetching: empty, round: 0, loading: false, error: None, tx, rx, focus: true }
    }

    fn submit(&mut self, ctx: &egui::Context) {
        let Some(repo) = parse_repo(&self.input) else {
            self.error = Some("Type a repository as owner/name, optionally with @branch, or paste its GitHub URL.".into());
            return;
        };
        (self.repo, self.loading, self.error, self.entries, self.open) = (Some(repo.clone()), true, None, vec![], HashSet::new());
        self.round += 1;
        self.fetching.clear();
        let (tx, ctx) = (self.tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(match load_tree(&repo) {
                Ok((reference, inside, list, truncated)) => Msg::Tree(reference, inside, list, truncated),
                Err(e) => Msg::Failed(e),
            });
            ctx.request_repaint();
        });
    }

    fn fetch(&mut self, path: &str, ctx: &egui::Context) {
        let Some(repo) = self.repo.clone() else { return };
        if !self.fetching.insert(path.to_owned()) {
            return;
        }
        let (tx, ctx, path, reference, round) = (self.tx.clone(), ctx.clone(), path.to_owned(), self.reference.clone(), self.round);
        std::thread::spawn(move || {
            let url = format!("repos/{}/{}/contents/{}?ref={}", repo.owner, repo.name, encode(&path), encode(&reference));
            let text = gh(&["api", "-H", "Accept: application/vnd.github.raw", &url]);
            let text = text.and_then(|t| if t.contains('\0') || t.contains('\u{FFFD}') { Err("This is a binary file.".to_owned()) } else { Ok(t) });
            let _ = tx.send(Msg::File(round, path, text));
            ctx.request_repaint();
        });
    }

    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme, rect: Rect, font_size: f32, cmds: &mut Vec<Command>) {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, theme.bg);
        let ctx = ui.ctx().clone();
        for msg in self.rx.try_iter().collect::<Vec<_>>() {
            match msg {
                Msg::Tree(reference, inside, list, truncated) => {
                    self.open.extend(ancestors(&format!("{inside}/")).map(str::to_owned));
                    (self.reference, self.entries, self.truncated, self.loading) = (reference, list, truncated, false);
                }
                Msg::Failed(e) => (self.error, self.loading) = (Some(e), false),
                Msg::File(round, ..) if round != self.round => {}
                Msg::File(_, path, Ok(text)) => {
                    self.fetching.remove(&path);
                    let name = path.rsplit('/').next().unwrap_or(&path);
                    let repo = self.repo.as_ref().map_or(String::new(), |r| format!("{}/{}@{}", r.owner, r.name, self.reference));
                    cmds.push(Command::OpenText(format!("{name} ({repo})"), text, PathBuf::from(&path)));
                }
                Msg::File(_, path, Err(e)) => {
                    self.fetching.remove(&path);
                    ui::notify_error(format!("Could not open {path}: {e}"));
                }
            }
        }
        let bar = Rect::from_min_size(rect.min, vec2(rect.width(), 34.0));
        ui::bar_bg(ui.painter(), theme, bar);
        ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(vec2(10.0, 5.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
            let resp = ui.add(TextEdit::singleline(&mut self.input).margin(crate::ui::FIELD).hint_text("owner/name, owner/name@branch or a GitHub URL").desired_width((ui.available_width() - 260.0).max(160.0)));
            if std::mem::take(&mut self.focus) {
                resp.request_focus();
            }
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if (ui.add_enabled(!self.loading, egui::Button::new("Open")).clicked() || enter) && !self.loading {
                self.submit(&ctx);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(TextEdit::singleline(&mut self.filter).margin(crate::ui::FIELD).hint_text("Filter files").desired_width(160.0));
            });
        });
        let body = rect.with_min_y(bar.bottom());
        let message = |text: &str| {
            ui.painter().text(body.center(), Align2::CENTER_CENTER, text, FontId::proportional(ui::BODY), theme.text_dim);
        };
        if self.loading {
            return ui::spinner(ui, body.center(), 10.0, theme.text_dim);
        }
        if let Some(error) = &self.error {
            return message(error);
        }
        if self.repo.is_none() {
            return message("Browse a GitHub repository read-only, without cloning it. Files load when you open them.");
        }
        let needle = self.filter.to_lowercase();
        let shown: Vec<&Entry> = match needle.is_empty() {
            true => self.entries.iter().filter(|e| ancestors(&e.path).all(|a| self.open.contains(a))).collect(),
            false => self.entries.iter().filter(|e| !e.dir && e.path.to_lowercase().contains(&needle)).collect(),
        };
        let row_h = 22.0;
        let font = FontId::proportional(font_size.min(ui::BODY));
        let status = Rect::from_min_size(body.min, vec2(body.width(), 24.0));
        let count = self.entries.iter().filter(|e| !e.dir).count();
        let note = if self.truncated { "  ·  GitHub cut the listing short; some files are missing" } else { "" };
        let repo = self.repo.as_ref().map_or(String::new(), |r| format!("{}/{}", r.owner, r.name));
        ui.painter().text(status.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, format!("{repo} @ {}  ·  {count} files  ·  read-only{note}", self.reference), FontId::proportional(ui::NOTE), theme.text_dim);
        let mut clicked = None;
        ui.scope_builder(UiBuilder::new().max_rect(body.with_min_y(status.bottom())), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ScrollArea::vertical().id_salt(("remote_view", &repo)).auto_shrink(false).show_rows(ui, row_h, shown.len(), |ui, range| {
                for entry in &shown[range] {
                    let (r, resp) = ui::row(ui, theme, row_h, Sense::click(), false);
                    let depth = if needle.is_empty() { entry.path.matches('/').count() } else { 0 };
                    let x = r.left() + 12.0 + depth as f32 * 14.0;
                    let icon = match (entry.dir, self.open.contains(&entry.path)) {
                        (true, true) => icons::CARET_DOWN,
                        (true, false) => icons::CARET_RIGHT,
                        _ if self.fetching.contains(&entry.path) => icons::HOURGLASS,
                        _ => icons::FILE,
                    };
                    let painter = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                    painter.text(pos2(x, r.center().y), Align2::LEFT_CENTER, icon, font.clone(), theme.text_dim);
                    let label = if needle.is_empty() { entry.path.rsplit('/').next().unwrap_or(&entry.path) } else { &entry.path };
                    ui::fit(ui, pos2(x + 18.0, r.center().y), Align2::LEFT_CENTER, label, font.clone(), theme.text, r.right() - 12.0 - x - 18.0);
                    if resp.clicked() {
                        clicked = Some((*entry).clone());
                    }
                }
            });
        });
        match clicked {
            Some(Entry { path, dir: true }) if !self.open.remove(&path) => drop(self.open.insert(path)),
            Some(Entry { path, dir: false }) => self.fetch(&path, &ctx),
            _ => {}
        }
    }
}

fn ancestors(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(move |(at, _)| &path[..at])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_repositories_from_names_and_urls() {
        let repo = |owner: &str, name: &str, reference: Option<&str>| Some(Repo { owner: owner.into(), name: name.into(), reference: reference.map(Into::into), page: false });
        let page = |reference: &str| repo("a", "b", Some(reference)).map(|r| Repo { page: true, ..r });
        assert_eq!(parse_repo("rust-lang/rust"), repo("rust-lang", "rust", None));
        assert_eq!(parse_repo("rust-lang/rust@beta"), repo("rust-lang", "rust", Some("beta")));
        assert_eq!(parse_repo("https://github.com/a/b.git"), repo("a", "b", None));
        assert_eq!(parse_repo("github.com/a/b/tree/feature/x"), page("feature/x"));
        assert_eq!(parse_repo("https://github.com/a/b/blob/main/src/my%20file.rs?plain=1#L10"), page("main/src/my file.rs"));
        assert_eq!(parse_repo("git@github.com:a/b.git"), repo("a", "b", None));
        assert_eq!(parse_repo("just-a-name"), None);
        assert_eq!(parse_repo("a/b c"), None);
        assert_eq!(encode("src/a b+c.rs"), "src/a%20b%2Bc.rs");
    }

    #[test]
    fn a_page_address_is_split_into_the_branch_and_the_path() {
        let ask = |known: &'static str| move |r: &str| if r == known { Ok("tree".to_owned()) } else { Err("gh: Not Found (HTTP 404)".to_owned()) };
        let found = |reference: &str, inside: &str| Ok((reference.to_owned(), inside.to_owned(), "tree".to_owned()));
        assert_eq!(resolve("main/src/a.rs", true, ask("main")), found("main", "src/a.rs"));
        assert_eq!(resolve("feature/x/src", true, ask("feature/x")), found("feature/x", "src"));
        assert_eq!(resolve("feature/x", false, ask("feature/x")), found("feature/x", ""));
        assert!(resolve("main/src", false, ask("main")).is_err() && resolve("gone/src", true, ask("main")).is_err());
        let mut asked = 0;
        assert_eq!(resolve("main/src", true, |_| { asked += 1; Err("rate limit".into()) }), Err("rate limit".into()));
        assert_eq!(asked, 1);
    }

    #[test]
    fn a_file_of_the_previous_repository_is_not_opened() {
        let ctx = egui::Context::default();
        let mut view = RemoteView::new();
        (view.repo, view.round) = (parse_repo("a/new"), 2);
        view.fetching.insert("README.md".into());
        view.tx.send(Msg::File(1, "README.md".into(), Ok("old".into()))).unwrap();
        view.tx.send(Msg::Tree("main".into(), "src/a.rs".into(), vec![], false)).unwrap();
        let mut cmds = vec![];
        let mut draw = |view: &mut RemoteView| ctx.run_ui(Default::default(), |ui| view.ui(ui, &Theme::dark(), Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 400.0)), 13.0, &mut cmds)).textures_delta.clear();
        draw(&mut view);
        assert!(view.fetching.contains("README.md") && view.open.contains("src"));
        view.tx.send(Msg::File(2, "README.md".into(), Ok("new".into()))).unwrap();
        draw(&mut view);
        assert_eq!(cmds, [Command::OpenText("README.md (a/new@main)".into(), "new".into(), "README.md".into())]);
    }

    #[test]
    fn sorts_folders_before_files_at_every_level() {
        let tree = serde_json::json!({"truncated": false, "tree": [
            {"path": "README.md", "type": "blob"}, {"path": "src", "type": "tree"}, {"path": "src/z.rs", "type": "blob"},
            {"path": "src/a", "type": "tree"}, {"path": "src/a/m.rs", "type": "blob"}, {"path": "Cargo.toml", "type": "blob"}]});
        let (list, truncated) = entries(&tree);
        let paths: Vec<&str> = list.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["src", "src/a", "src/a/m.rs", "src/z.rs", "Cargo.toml", "README.md"]);
        assert!(!truncated);
        assert_eq!(ancestors("a/b/c").collect::<Vec<_>>(), ["a", "a/b"]);
    }
}
