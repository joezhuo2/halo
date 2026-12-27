mod engine;
mod env;
pub(crate) mod sql;

use crate::app::Halo;
use crate::command::Command;
use crate::editor::NULL;
use crate::settings::Settings;
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::{self, Align2, FontId, RichText, ScrollArea, Sense, TextEdit, Ui, pos2, vec2};
use engine::{Conn, Kind, Outcome};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    AddConnection,
    RunQuery,
    RunFile,
    SelectConnection,
    NewQuery,
    Refresh,
    CancelQuery,
    Connect,
    Disconnect,
    Edit,
    Remove,
    ShowRecords,
    Describe,
    CopyName,
    GenerateSelect,
    GenerateInsert,
}

impl Op {
    pub const PALETTE: &[Op] = &[Op::AddConnection, Op::RunQuery, Op::RunFile, Op::SelectConnection, Op::NewQuery, Op::Refresh, Op::CancelQuery, Op::Disconnect];

    pub fn label(self) -> &'static str {
        match self {
            Op::AddConnection => "Database: Add Connection...",
            Op::RunQuery => "Database: Run Query",
            Op::RunFile => "Database: Run File",
            Op::SelectConnection => "Database: Select Connection...",
            Op::NewQuery => "Database: New Query",
            Op::Refresh => "Database: Refresh",
            Op::CancelQuery => "Database: Cancel Query",
            Op::Connect => "Database: Connect",
            Op::Disconnect => "Database: Disconnect",
            Op::Edit => "Database: Edit Connection...",
            Op::Remove => "Database: Remove Connection...",
            Op::ShowRecords => "Database: Show Records",
            Op::Describe => "Database: Describe Table",
            Op::CopyName => "Database: Copy Name",
            Op::GenerateSelect => "Database: Generate SELECT Statement",
            Op::GenerateInsert => "Database: Generate INSERT Statement",
        }
    }

    pub fn id(self) -> String {
        let name = format!("{self:?}");
        name[..1].to_lowercase() + &name[1..]
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Saved {
    pub name: String,
    pub driver: String,
    pub server: String,
    pub port: Option<u16>,
    pub username: String,
    pub database: String,
    pub ssl_mode: String,
}

#[derive(Clone, PartialEq, Debug)]
enum Source {
    Env(PathBuf, String),
    Saved,
    File,
}

#[derive(Clone, Debug)]
struct Entry {
    id: String,
    label: String,
    conn: Conn,
    source: Source,
    dir: Option<PathBuf>,
}

#[derive(Clone, Debug)]
struct Table {
    schema: String,
    name: String,
    view: bool,
}

#[derive(Clone, Debug)]
struct Column {
    name: String,
    kind: String,
    nullable: bool,
    pk: bool,
}

#[derive(Default)]
struct Catalog {
    tables: Option<Result<Vec<Table>, String>>,
    columns: HashMap<(String, String), Result<Vec<Column>, String>>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Then {
    Nothing,
    Select,
    Insert,
}

#[derive(Clone, Debug)]
enum Ask {
    Query { title: String, path: Option<PathBuf>, lines: Vec<usize> },
    Tables,
    Columns(String, String, Then),
    Describe(String, String),
}

#[derive(Clone, Debug)]
struct Request {
    id: String,
    ask: Ask,
    statements: Vec<String>,
}

type Failure = (String, Option<(usize, usize)>);

fn refused(message: &str) -> bool {
    let message = message.to_lowercase();
    ["password", "access denied", "authentication", "login failed"].iter().any(|t| message.contains(t))
}

struct Done {
    id: String,
    ask: Ask,
    statements: Vec<String>,
    result: Result<Vec<Outcome>, Failure>,
    ms: u128,
}

struct Form {
    editing: Option<String>,
    saved: Saved,
    kind: Kind,
    port: String,
    workspace: bool,
}

enum Dialog {
    Form(Form),
    Password(String, String, Request),
    Confirm(String, Request),
    Remove(String),
}

type EnvFiles = (Vec<Option<SystemTime>>, Option<Vec<Entry>>);

pub struct Database {
    roots: Vec<PathBuf>,
    env_sig: Vec<Option<SystemTime>>,
    env_rx: Option<Receiver<EnvFiles>>,
    checked: Option<Instant>,
    env: Vec<Entry>,
    files: Option<Vec<PathBuf>>,
    files_rx: Option<Receiver<Vec<PathBuf>>>,
    active: Option<String>,
    catalogs: HashMap<String, Catalog>,
    open: HashSet<String>,
    passwords: HashMap<String, String>,
    channel: (Sender<Done>, Receiver<Done>),
    running: Vec<(Arc<AtomicBool>, bool)>,
    queue: Vec<Request>,
    dialog: Option<Dialog>,
    run_after_pick: Option<bool>,
    last: Option<String>,
}

impl Default for Database {
    fn default() -> Self {
        Self {
            roots: vec![],
            env_sig: vec![],
            env_rx: None,
            checked: None,
            env: vec![],
            files: None,
            files_rx: None,
            active: None,
            catalogs: HashMap::new(),
            open: HashSet::new(),
            passwords: HashMap::new(),
            channel: channel(),
            running: vec![],
            queue: vec![],
            dialog: None,
            run_after_pick: None,
            last: None,
        }
    }
}

fn sqlite_file(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 16];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"SQLite format 3\0"
}

fn sqlite_path(database: &str, dir: Option<&Path>, from_url: bool) -> Result<String, String> {
    let dir = dir.unwrap_or(Path::new(""));
    let rest = database.strip_prefix('/').filter(|_| from_url);
    let full = match rest {
        Some(rest) if rest.starts_with('/') => dir.join(rest),
        Some(rest) if dir.join(rest).is_file() => dir.join(rest),
        _ => dir.join(database),
    };
    match std::fs::symlink_metadata(&full) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(format!("The SQLite file {} does not exist. Check the path, or create an empty file there to start a new database.", full.display())),
        _ => Ok(crate::wsl::shell_path(&full)),
    }
}

fn locate(starts: &[usize], message: &str) -> Option<(usize, usize)> {
    let line = engine::error_line(message)?;
    let index = starts.iter().rposition(|s| *s <= line)?;
    let within = message.find("\nLINE ").and_then(|at| message[at + 6..].split(':').next()?.trim().parse::<usize>().ok());
    Some((index, within.map_or(line - starts[index], |n| n.saturating_sub(1))))
}

fn results(outcomes: &[Outcome], statements: &[String]) -> (String, usize, bool) {
    let line = |fields: &mut dyn Iterator<Item = String>| fields.map(|f| crate::editor::quote_field(&f)).collect::<Vec<_>>().join(",");
    if let Some(rows) = outcomes.iter().rev().find_map(|o| if let Outcome::Rows(r) = o { Some(r) } else { None }) {
        let columns = if rows.columns.is_empty() { vec!["(no rows)".to_owned()] } else { rows.columns.clone() };
        let mut text = line(&mut columns.into_iter());
        for row in &rows.rows {
            text.push('\n');
            text.push_str(&line(&mut row.iter().map(|f| f.clone().unwrap_or_else(|| NULL.to_owned()))));
        }
        return (text + "\n", rows.rows.len(), rows.truncated);
    }
    let mut text = "Statement,Result".to_owned();
    for (stmt, outcome) in statements.iter().zip(outcomes) {
        let first = stmt.lines().next().unwrap_or_default();
        let result = match outcome {
            Outcome::Affected(Some(n)) => format!("{n} rows affected"),
            _ => "Done".into(),
        };
        text.push_str(&format!("\n{},{}", crate::editor::quote_field(first), result));
    }
    (text + "\n", 0, false)
}

fn generate(kind: Kind, schema: &str, table: &str, columns: &[Column], insert: bool) -> String {
    let name = engine::qualified(kind, schema, table);
    let quoted: Vec<String> = columns.iter().map(|c| engine::quote(kind, &c.name)).collect();
    match insert {
        false => format!("SELECT {}\nFROM {name}\nLIMIT 100;\n", if quoted.is_empty() { "*".into() } else { quoted.join(",\n  ") }),
        true => {
            let values: Vec<String> = columns.iter().map(|c| format!("/* {} */ NULL", c.name.replace("*/", "* /"))).collect();
            format!("INSERT INTO {name} ({})\nVALUES ({});\n", quoted.join(", "), values.join(", "))
        }
    }
}

fn read_env(roots: &[PathBuf], seen: &[Option<SystemTime>]) -> EnvFiles {
    let files: Vec<PathBuf> = roots.iter().flat_map(|r| env::FILES.map(|f| r.join(f))).collect();
    let sig: Vec<Option<SystemTime>> = files.iter().map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok()).collect();
    if sig == seen {
        return (sig, None);
    }
    let mut found = vec![];
    for file in files.iter().filter(|f| f.is_file()) {
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let place = match roots.len() > 1 {
            true => format!("{}/{name}", file.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy()),
            false => name,
        };
        for (key, mut conn) in env::discover(&env::parse(&std::fs::read_to_string(file).unwrap_or_default())) {
            conn.password = None;
            found.push(Entry { id: format!("env:{}:{key}", file.display()), label: format!("{key} ({place})"), conn, source: Source::Env(file.clone(), key), dir: file.parent().map(Path::to_path_buf) });
        }
    }
    (sig, Some(found))
}

impl Database {
    fn sync(&mut self, roots: Vec<PathBuf>, ctx: &egui::Context) {
        if roots != self.roots {
            *self = Database { passwords: std::mem::take(&mut self.passwords), channel: std::mem::replace(&mut self.channel, channel()), running: std::mem::take(&mut self.running), ..Default::default() };
            self.roots = roots;
        }
        match self.env_rx.as_ref().map(Receiver::try_recv) {
            Some(Ok((sig, found))) => {
                self.env_sig = sig;
                self.env = found.unwrap_or_else(|| std::mem::take(&mut self.env));
                self.env_rx = None;
            }
            Some(Err(TryRecvError::Disconnected)) => self.env_rx = None,
            _ => {}
        }
        if self.env_rx.is_some() || self.roots.is_empty() || self.checked.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.checked = Some(Instant::now());
        let (tx, rx) = channel();
        let (roots, seen, ctx) = (self.roots.clone(), self.env_sig.clone(), ctx.clone());
        self.env_rx = Some(rx);
        std::thread::spawn(move || {
            let read = read_env(&roots, &seen);
            let changed = read.1.is_some();
            let _ = tx.send(read);
            if changed {
                ctx.request_repaint();
            }
        });
    }

    fn list_files(&mut self, ctx: &egui::Context) {
        if self.files.is_some() || self.files_rx.is_some() || self.roots.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        let (roots, ctx) = (self.roots.clone(), ctx.clone());
        self.files_rx = Some(rx);
        std::thread::spawn(move || {
            let ext = |p: &str| [".sqlite", ".sqlite3", ".db"].iter().any(|e| p.to_ascii_lowercase().ends_with(e));
            let found = roots.iter().flat_map(|r| crate::search::list_files(r).into_iter().filter(|p| ext(p)).map(move |p| r.join(p))).filter(|p| sqlite_file(p)).take(200).collect();
            let _ = tx.send(found);
            ctx.request_repaint();
        });
    }

    fn entries(&self, settings: &Settings) -> Vec<Entry> {
        let mut out = self.env.clone();
        for saved in &settings.database_connections {
            let kind = Kind::parse(&saved.driver).unwrap_or_default();
            let conn = Conn { kind, host: saved.server.clone(), port: saved.port, user: saved.username.clone(), password: None, database: saved.database.clone(), ssl: saved.ssl_mode.clone() };
            out.push(Entry { id: format!("saved:{}", saved.name), label: saved.name.clone(), conn, source: Source::Saved, dir: self.roots.first().cloned() });
        }
        for path in self.files.iter().flatten() {
            let label = self.roots.iter().find_map(|r| path.strip_prefix(r).ok()).unwrap_or(path).to_string_lossy().replace('\\', "/");
            let conn = Conn { kind: Kind::Sqlite, database: path.to_string_lossy().into_owned(), ..Default::default() };
            out.push(Entry { id: format!("file:{}", path.display()), label, conn, source: Source::File, dir: path.parent().map(Path::to_path_buf) });
        }
        out
    }

    fn names(&self) -> Vec<String> {
        let Some(catalog) = self.active.as_ref().and_then(|id| self.catalogs.get(id)) else { return vec![] };
        let tables = catalog.tables.iter().flatten().flatten().map(|t| t.name.clone());
        let columns = catalog.columns.values().flatten().flatten().map(|c| c.name.clone());
        let set: std::collections::BTreeSet<String> = tables.chain(columns).collect();
        set.into_iter().collect()
    }

    fn trusted(&self) -> bool {
        self.roots.iter().all(|r| crate::trust::trusted(r))
    }

    fn busy(&self) -> bool {
        self.running.iter().any(|r| r.1)
    }

    fn cancel(&mut self) {
        self.running.iter().for_each(|r| r.0.store(true, Ordering::Relaxed));
    }

    fn submit(&mut self, req: Request, confirmed: bool, settings: &Settings, ctx: &egui::Context) {
        let Some(entry) = self.entries(settings).into_iter().find(|e| e.id == req.id) else { return ui::notify("The database connection is no longer available.") };
        if !self.trusted() {
            if matches!(req.ask, Ask::Tables) {
                self.catalogs.remove(&req.id);
                self.open.remove(&req.id);
            }
            return ui::notify("Database tools do not run in Restricted Mode. Trust this folder to connect.");
        }
        let query = matches!(req.ask, Ask::Query { .. });
        if query && !confirmed && settings.database_confirm_destructive && req.statements.iter().any(|s| sql::destructive(entry.conn.kind, s)) {
            if self.dialog.is_some() {
                return self.queue.push(req);
            }
            let message = format!("This runs DROP, TRUNCATE, or DELETE or UPDATE without WHERE on {} ({}). Run it?", entry.label, entry.conn.display());
            self.dialog = Some(Dialog::Confirm(message, req));
            return;
        }
        let mut conn = entry.conn.clone();
        match &entry.source {
            Source::Env(file, key) => {
                let vars = env::parse(&std::fs::read_to_string(file).unwrap_or_default());
                conn.password = env::discover(&vars).into_iter().find(|(k, _)| k == key).and_then(|(_, c)| c.password);
            }
            Source::Saved if conn.kind != Kind::Sqlite => match self.passwords.get(&req.id) {
                Some(p) => conn.password = (!p.is_empty()).then(|| p.clone()),
                None if self.dialog.is_some() => return self.queue.push(req),
                None => {
                    self.dialog = Some(Dialog::Password(req.id.clone(), String::new(), req));
                    return;
                }
            },
            _ => {}
        }
        let from_url = matches!(entry.source, Source::Env(..));
        let cancel = Arc::new(AtomicBool::new(false));
        self.running.push((cancel.clone(), query));
        let (tx, ctx) = (self.channel.0.clone(), ctx.clone());
        let (timeout, max_rows, dir) = (Duration::from_secs(settings.database_query_timeout.max(1)), settings.database_max_rows.max(1), entry.dir.clone());
        std::thread::spawn(move || {
            let (input, starts) = engine::script(conn.kind, &req.statements);
            let queries: Vec<bool> = req.statements.iter().map(|s| sql::is_query(conn.kind, s)).collect();
            let start = Instant::now();
            let file = match conn.kind {
                Kind::Sqlite => sqlite_path(&conn.database, dir.as_deref(), from_url),
                _ => Ok(String::new()),
            };
            let run = |file| engine::execute(&engine::Spec { conn: &conn, dir: dir.as_deref(), file, input, timeout, writes: queries.contains(&false) }, &cancel);
            let result = match file.and_then(run) {
                Err(e) => Err((e, None)),
                Ok((out, _, true)) => Ok(engine::outcomes(conn.kind, &out, &queries, max_rows)),
                Ok((_, err, false)) => Err((if err.trim().is_empty() { "The database tool failed without a message.".into() } else { err.trim().to_owned() }, locate(&starts, &err))),
            };
            cancel.store(true, Ordering::Relaxed);
            let _ = tx.send(Done { id: req.id, ask: req.ask, statements: req.statements, result, ms: start.elapsed().as_millis() });
            ctx.request_repaint();
        });
    }

    fn load(&mut self, id: &str, ask: Ask, kind: Kind) {
        let statements = match &ask {
            Ask::Tables => vec![engine::tables_sql(kind).to_owned()],
            Ask::Columns(schema, table, _) => vec![engine::columns_sql(kind, schema, table)],
            Ask::Describe(schema, table) => vec![engine::columns_sql(kind, schema, table), engine::indexes_sql(kind, schema, table)],
            Ask::Query { .. } => return,
        };
        self.queue.push(Request { id: id.to_owned(), ask, statements });
    }

    fn connect(&mut self, entry: &Entry) {
        self.active = Some(entry.id.clone());
        self.open.insert(entry.id.clone());
        if !self.catalogs.contains_key(&entry.id) {
            self.catalogs.insert(entry.id.clone(), Catalog::default());
            self.load(&entry.id, Ask::Tables, entry.conn.kind);
        }
    }

    fn ui(&mut self, ui: &mut Ui, theme: &Theme, settings: &Settings, cmds: &mut Vec<Command>) {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        ui::section_header(ui, theme, "Database");
        self.list_files(ui.ctx());
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            for (icon, op) in [(icons::PLUS, Op::AddConnection), (icons::FILE_PLUS, Op::NewQuery), (icons::ARROWS_CLOCKWISE, Op::Refresh)] {
                if ui::icon_button(ui, theme, icon, 22.0, false, op.label().trim_start_matches("Database: ")).clicked() {
                    cmds.push(Command::Database(op));
                }
            }
            if self.busy() && ui::icon_button(ui, theme, icons::STOP, 22.0, false, "Cancel Query").clicked() {
                cmds.push(Command::Database(Op::CancelQuery));
            }
        });
        if !self.trusted() {
            note(ui, theme, "Restricted Mode: no database tool runs until this folder is trusted.");
        }
        let entries = self.entries(settings);
        if entries.is_empty() {
            note(ui, theme, "No connections. Add one, or put DATABASE_URL in a .env file of the folder.");
        }
        ScrollArea::vertical().id_salt("database").auto_shrink(false).show(ui, |ui| {
            for entry in &entries {
                self.connection_ui(ui, theme, entry, cmds);
            }
            if self.files_rx.is_some() {
                note(ui, theme, "Looking for SQLite files...");
            }
        });
    }

    fn connection_ui(&mut self, ui: &mut Ui, theme: &Theme, entry: &Entry, cmds: &mut Vec<Command>) {
        let open = self.open.contains(&entry.id);
        let active = self.active.as_deref() == Some(&entry.id);
        let resp = row(ui, theme, 0, Some(open), icons::DATABASE, &entry.label, &entry.conn.display(), active);
        let resp = resp.on_hover_text(format!("{} {}", entry.conn.kind.name(), entry.conn.display()));
        if resp.clicked() {
            match open {
                true => drop(self.open.remove(&entry.id)),
                false => cmds.push(Command::DatabaseAt(Op::Connect, entry.id.clone())),
            }
        }
        resp.context_menu(|ui| {
            ui::menu_pad(ui);
            let mut ops = vec![if self.catalogs.contains_key(&entry.id) { Op::Disconnect } else { Op::Connect }, Op::NewQuery, Op::Refresh];
            if entry.source == Source::Saved {
                ops.extend([Op::Edit, Op::Remove]);
            }
            for op in ops {
                if ui::menu_item(ui, op.label().trim_start_matches("Database: ")).clicked() {
                    cmds.push(Command::DatabaseAt(op, entry.id.clone()));
                    ui.close();
                }
            }
        });
        if !open {
            return;
        }
        let tables = match self.catalogs.get(&entry.id).and_then(|c| c.tables.as_ref()) {
            None => return note_at(ui, theme, 1, "Loading..."),
            Some(Err(e)) => return error(ui, theme, e),
            Some(Ok(tables)) => tables.clone(),
        };
        if tables.is_empty() {
            return note_at(ui, theme, 1, "No tables.");
        }
        let mut schemas: Vec<&str> = tables.iter().map(|t| t.schema.as_str()).collect();
        schemas.dedup();
        let nested = entry.conn.kind == Kind::Postgres;
        for schema in schemas {
            let mut depth = 1;
            if nested {
                let key = format!("{}\n{schema}", entry.id);
                let open = self.open.contains(&key);
                if row(ui, theme, depth, Some(open), icons::FOLDER, schema, "", false).clicked() {
                    toggle(&mut self.open, key);
                }
                if !open {
                    continue;
                }
                depth += 1;
            }
            for (view, group) in [(false, "Tables"), (true, "Views")] {
                let list: Vec<&Table> = tables.iter().filter(|t| t.schema == schema && t.view == view).collect();
                if list.is_empty() {
                    continue;
                }
                let key = format!("{}\n{schema}\n{group}", entry.id);
                let open = self.open.contains(&key);
                if row(ui, theme, depth, Some(open), icons::FOLDER_SIMPLE, group, &list.len().to_string(), false).clicked() {
                    toggle(&mut self.open, key);
                }
                if open {
                    for table in list {
                        self.table_ui(ui, theme, entry, table, depth + 1, cmds);
                    }
                }
            }
        }
    }

    fn table_ui(&mut self, ui: &mut Ui, theme: &Theme, entry: &Entry, table: &Table, depth: usize, cmds: &mut Vec<Command>) {
        let key = format!("{}\n{}\n{}", entry.id, table.schema, table.name);
        let open = self.open.contains(&key);
        let resp = row(ui, theme, depth, Some(open), if table.view { icons::EYE } else { icons::TABLE }, &table.name, "", false);
        if resp.clicked() {
            toggle(&mut self.open, key.clone());
            let cached = self.catalogs.get(&entry.id).is_some_and(|c| c.columns.contains_key(&(table.schema.clone(), table.name.clone())));
            if !open && !cached {
                self.load(&entry.id, Ask::Columns(table.schema.clone(), table.name.clone(), Then::Nothing), entry.conn.kind);
            }
        }
        resp.context_menu(|ui| {
            ui::menu_pad(ui);
            for op in [Op::ShowRecords, Op::Describe, Op::CopyName, Op::GenerateSelect, Op::GenerateInsert] {
                if ui::menu_item(ui, op.label().trim_start_matches("Database: ")).clicked() {
                    cmds.push(Command::DatabaseAt(op, key.clone()));
                    ui.close();
                }
            }
        });
        if !open {
            return;
        }
        match self.catalogs.get(&entry.id).and_then(|c| c.columns.get(&(table.schema.clone(), table.name.clone()))) {
            None => note_at(ui, theme, depth + 1, "Loading..."),
            Some(Err(e)) => error(ui, theme, e),
            Some(Ok(columns)) => {
                for c in columns {
                    let marks = [(c.pk, "PK"), (!c.nullable, "NOT NULL")].iter().filter(|m| m.0).map(|m| m.1).collect::<Vec<_>>().join(" ");
                    let resp = row(ui, theme, depth + 1, None, if c.pk { icons::KEY } else { icons::COLUMNS }, &c.name, &format!("{}  {marks}", c.kind), false);
                    resp.context_menu(|ui| {
                        ui::menu_pad(ui);
                        if ui::menu_item(ui, "Copy Name").clicked() {
                            ui.ctx().copy_text(c.name.clone());
                            ui.close();
                        }
                    });
                }
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) -> Option<DialogResult> {
        let mut dialog = self.dialog.take()?;
        let mut result = None;
        let mut done = false;
        match &mut dialog {
            Dialog::Confirm(message, req) => {
                if let Some(ok) = confirm(ctx, "Run destructive statement", message, "Run") {
                    done = true;
                    result = ok.then(|| DialogResult::Run(req.clone()));
                }
            }
            Dialog::Remove(name) => {
                if let Some(ok) = confirm(ctx, "Remove connection", &format!("Remove the saved connection {name}?"), "Remove") {
                    done = true;
                    result = ok.then(|| DialogResult::Remove(name.clone()));
                }
            }
            Dialog::Password(id, text, req) => {
                let mut choice = None;
                let modal = ui::modal(ctx, "database_password", ui::Enter::Primary, |ui, keys| {
                    ui::outline(ui);
                    ui.set_width(340.0);
                    ui.heading("Password");
                    ui.label(format!("Enter the password for {}. It is kept for this session only.", id.trim_start_matches("saved:")));
                    ui.add_space(6.0);
                    let resp = ui.add(TextEdit::singleline(text).password(true).margin(ui::FIELD).desired_width(f32::INFINITY));
                    if ui.memory(|m| m.focused().is_none()) {
                        resp.request_focus();
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if keys.primary(ui, "Connect", true) {
                            choice = Some(true);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(false);
                        }
                    });
                });
                if let Some(ok) = choice.or(modal.should_close().then_some(false)) {
                    done = true;
                    if ok {
                        self.passwords.insert(id.clone(), std::mem::take(text));
                        result = Some(DialogResult::Run(req.clone()));
                    } else {
                        self.queue.retain(|r| r.id != *id);
                        if self.catalogs.get(id).is_some_and(|c| c.tables.is_none()) {
                            self.catalogs.remove(id);
                            self.open.remove(id);
                        }
                    }
                }
            }
            Dialog::Form(form) => {
                if let Some(ok) = form_ui(ctx, form) {
                    done = true;
                    result = ok.then(|| DialogResult::Save(form.editing.clone(), form.saved.clone(), form.workspace));
                }
            }
        }
        if !done {
            self.dialog = Some(dialog);
        }
        result
    }
}

enum DialogResult {
    Run(Request),
    Remove(String),
    Save(Option<String>, Saved, bool),
}

fn toggle(set: &mut HashSet<String>, key: String) {
    if !set.remove(&key) {
        set.insert(key);
    }
}

#[allow(clippy::too_many_arguments)]
fn row(ui: &mut Ui, theme: &Theme, depth: usize, open: Option<bool>, icon: &str, label: &str, detail: &str, strong: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
    ui::row_bg(ui, theme, r, resp.id, resp.hovered(), false);
    ui::tree_item(ui, &resp, label, false, depth, open);
    let painter = ui.painter().with_clip_rect(r);
    let x = r.left() + 10.0 + depth as f32 * 14.0;
    if let Some(open) = open {
        ui::caret(&painter, pos2(x + 4.0, r.center().y), if open { 1.0 } else { 0.0 }, theme.text_dim);
    }
    painter.text(pos2(x + 14.0, r.center().y), Align2::LEFT_CENTER, icon, FontId::proportional(ui::BODY), if strong { theme.accent } else { theme.text_dim });
    let max = r.right() - 12.0;
    let end = ui::fit(ui, pos2(x + 32.0, r.center().y), Align2::LEFT_CENTER, label, FontId::proportional(ui::BODY), if strong { theme.accent } else { theme.text }, max - x - 32.0).right();
    ui::fit(ui, pos2(end + 8.0, r.center().y), Align2::LEFT_CENTER, detail, FontId::proportional(ui::NOTE), theme.text_dim, max - end - 8.0);
    resp
}

fn note(ui: &mut Ui, theme: &Theme, text: &str) {
    note_at(ui, theme, 0, text);
}

fn note_at(ui: &mut Ui, theme: &Theme, depth: usize, text: &str) {
    egui::Frame::new().inner_margin(egui::Margin { left: 12 + depth as i8 * 14, right: 8, top: 4, bottom: 4 }).show(ui, |ui| {
        ui.add(egui::Label::new(RichText::new(text).size(ui::NOTE).color(theme.text_dim)).wrap());
    });
}

fn error(ui: &mut Ui, theme: &Theme, text: &str) {
    egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 4)).show(ui, |ui| {
        ui.add(egui::Label::new(RichText::new(text).size(ui::NOTE).color(theme.error)).wrap());
    });
}

fn confirm(ctx: &egui::Context, heading: &str, message: &str, ok: &str) -> Option<bool> {
    let mut choice = None;
    let modal = ui::modal(ctx, ("database_confirm", heading), ui::Enter::Primary, |ui, keys| {
        ui::outline(ui);
        ui.set_width(380.0);
        ui.heading(heading);
        ui.label(message);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if keys.primary(ui, ok, true) {
                choice = Some(true);
            }
            if ui.button("Cancel").clicked() {
                choice = Some(false);
            }
        });
    });
    choice.or(modal.should_close().then_some(false))
}

fn form_ui(ctx: &egui::Context, form: &mut Form) -> Option<bool> {
    let mut choice = None;
    let modal = ui::modal(ctx, "database_form", ui::Enter::Primary, |ui, keys| {
        ui::outline(ui);
        ui.set_width(380.0);
        ui.heading(if form.editing.is_some() { "Edit connection" } else { "Add connection" });
        ui.label("The password is not saved. Halo asks for it when it connects.");
        egui::Grid::new("database_form_grid").num_columns(2).spacing(vec2(8.0, 6.0)).show(ui, |ui| {
            let field = |ui: &mut Ui, label: &str, text: &mut String, hint: &str| {
                ui.label(label);
                ui.add(TextEdit::singleline(text).hint_text(hint).margin(ui::FIELD).desired_width(260.0));
                ui.end_row();
            };
            field(ui, "Name", &mut form.saved.name, "Required");
            ui.label("Kind");
            egui::ComboBox::from_id_salt("database_kind").selected_text(form.kind.name()).show_ui(ui, |ui| {
                for kind in Kind::ALL {
                    ui.selectable_value(&mut form.kind, kind, kind.name());
                }
            });
            ui.end_row();
            if form.kind == Kind::Sqlite {
                field(ui, "File", &mut form.saved.database, "Path, relative to the folder");
            } else {
                field(ui, "Host", &mut form.saved.server, "localhost");
                field(ui, "Port", &mut form.port, &form.kind.port().to_string());
                field(ui, "User", &mut form.saved.username, "");
                field(ui, "Database", &mut form.saved.database, "");
                field(ui, "SSL mode", &mut form.saved.ssl_mode, "Optional, for example require");
            }
            ui.label("Save in");
            ui.horizontal(|ui| {
                ui.radio_value(&mut form.workspace, true, "Workspace");
                ui.radio_value(&mut form.workspace, false, "User");
            });
            ui.end_row();
        });
        let valid = !form.saved.name.trim().is_empty() && (form.port.trim().is_empty() || form.port.trim().parse::<u16>().is_ok());
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if keys.primary(ui, "Save", valid) {
                choice = Some(true);
            }
            if ui.button("Cancel").clicked() {
                choice = Some(false);
            }
        });
    });
    if choice == Some(true) {
        form.saved.name = form.saved.name.trim().to_owned();
        form.saved.driver = form.kind.name().to_owned();
        form.saved.port = form.port.trim().parse().ok();
    }
    choice.or(modal.should_close().then_some(false))
}

impl Halo {
    pub(crate) fn database_frame(&mut self, ctx: &egui::Context) {
        self.database.sync(self.session.workspace.roots(), ctx);
        if let Some(rx) = &self.database.files_rx
            && let Ok(files) = rx.try_recv()
        {
            (self.database.files, self.database.files_rx) = (Some(files), None);
        }
        self.database.running.retain(|r| !r.0.load(Ordering::Relaxed));
        while let Ok(done) = self.database.channel.1.try_recv() {
            self.database_done(done);
        }
        match self.database.dialogs(ctx) {
            Some(DialogResult::Run(req)) => self.database.submit(req, true, &self.settings, ctx),
            Some(DialogResult::Remove(name)) => self.database_save(|list| list.retain(|s| s.name != name), None, ctx),
            Some(DialogResult::Save(editing, saved, workspace)) => {
                let name = saved.name.clone();
                if editing.as_deref() != Some(&name) && self.settings.database_connections.iter().any(|s| s.name == name) {
                    return ui::notify(format!("A connection named {name} already exists."));
                }
                self.database.passwords.remove(&format!("saved:{name}"));
                self.database_save(move |list| match list.iter().position(|s| Some(&s.name) == editing.as_ref()) {
                    Some(at) => list[at] = saved,
                    None => list.push(saved),
                }, Some(workspace), ctx);
            }
            None => {}
        }
        for req in std::mem::take(&mut self.database.queue) {
            self.database.submit(req, false, &self.settings, ctx);
        }
        let names = if self.database_status().is_some() { self.database.names() } else { vec![] };
        if self.editors.sql_names != names {
            self.editors.sql_names = names;
        }
    }

    fn database_save(&mut self, edit: impl FnOnce(&mut Vec<Saved>), workspace: Option<bool>, ctx: &egui::Context) {
        use crate::layers::{self, Layer};
        let set = layers::sets(Layer::Workspace, None, "database_connections");
        let layer = match workspace.unwrap_or(set) && !self.database.roots.is_empty() {
            true => Layer::Workspace,
            false => Layer::User,
        };
        let mut list = layers::scoped(layer, None).database_connections;
        edit(&mut list);
        layers::write(layer, None, &[("database_connections".to_owned(), serde_json::to_value(list).ok())]);
        self.settings = Settings::load();
        self.apply_settings(ctx);
    }

    fn database_done(&mut self, done: Done) {
        let Some(entry) = self.database.entries(&self.settings).into_iter().find(|e| e.id == done.id) else { return };
        let kind = entry.conn.kind;
        if let Err((message, _)) = &done.result
            && refused(message)
        {
            self.database.passwords.remove(&done.id);
        }
        let catalog = self.database.catalogs.entry(done.id.clone()).or_default();
        let rows = |out: &[Outcome], at: usize| match out.get(at) {
            Some(Outcome::Rows(r)) => r.rows.iter().map(|r| r.iter().map(|f| f.clone().unwrap_or_default()).collect::<Vec<_>>()).collect(),
            _ => vec![],
        };
        let columns = |out: &[Outcome]| rows(out, 0).into_iter().map(|r| Column {
            name: r.first().cloned().unwrap_or_default(),
            kind: r.get(1).cloned().unwrap_or_default(),
            nullable: r.get(2).is_none_or(|n| n == "YES"),
            pk: r.get(3).is_some_and(|p| matches!(p.as_str(), "t" | "true" | "1")),
        }).collect::<Vec<_>>();
        match (done.ask, done.result) {
            (Ask::Tables, result) => catalog.tables = Some(result.map(|out| rows(&out, 0).into_iter().map(|r| Table {
                schema: r.first().cloned().unwrap_or_default(),
                name: r.get(1).cloned().unwrap_or_default(),
                view: r.get(2).is_some_and(|t| t.contains("VIEW")),
            }).collect()).map_err(|e| e.0)),
            (Ask::Columns(schema, table, then), result) => {
                let result = result.map(|out| columns(&out)).map_err(|e| e.0);
                if let (Ok(list), true) = (&result, then != Then::Nothing) {
                    self.editors.open_untitled(&generate(kind, &schema, &table, list, then == Then::Insert));
                    self.editors.set_language("SQL");
                }
                catalog.columns.insert((schema, table), result);
            }
            (Ask::Describe(schema, table), Ok(out)) => {
                let list = columns(&out);
                let mut text = format!("{}  ({})\n\nColumns\n", engine::qualified(kind, &schema, &table), entry.label);
                for c in &list {
                    text.push_str(&format!("  {:<28} {:<20} {}{}\n", c.name, c.kind, if c.pk { "PK " } else { "" }, if c.nullable { "" } else { "NOT NULL" }));
                }
                text.push_str("\nIndexes\n");
                for r in rows(&out, 1) {
                    text.push_str(&format!("  {:<28} {}\n", r.first().cloned().unwrap_or_default(), r.get(1).cloned().unwrap_or_default()));
                }
                catalog.columns.insert((schema, table.clone()), Ok(list));
                self.editors.open_text(&format!("Describe {table}"), &text, None);
            }
            (Ask::Query { title, .. }, Ok(out)) => {
                let (text, count, truncated) = results(&out, &done.statements);
                let max = self.settings.database_max_rows;
                let summary = match (count, truncated) {
                    (_, true) => format!("showing first {max} rows, {} ms", done.ms),
                    (0, false) if !out.iter().any(|o| matches!(o, Outcome::Rows(_))) => format!("{} statements, {} ms", out.len(), done.ms),
                    (n, false) => format!("{n} rows, {} ms", done.ms),
                };
                if truncated {
                    ui::notify_info(format!("The result has more rows: showing first {max}. Change halo.database.maxRows to see more."));
                }
                self.database.last = Some(summary);
                self.editors.open_table(&format!("Results: {title}"), &text);
            }
            (Ask::Query { path, lines, .. }, Err((message, at))) => {
                self.database.last = None;
                ui::notify_error(message);
                if let Some((index, within)) = at
                    && let Some(line) = lines.get(index)
                    && path.is_some()
                    && self.editors.active_path() == path
                {
                    self.cmds.push(Command::GoTo(line + within + 1, 1));
                }
            }
            (_, Err((message, _))) => ui::notify_error(message),
        }
    }

    pub(crate) fn database_view(&mut self, ui: &mut Ui) {
        let theme = self.theme.clone();
        self.database.ui(ui, &theme, &self.settings, &mut self.cmds);
    }

    pub(crate) fn database_status(&self) -> Option<(String, String)> {
        let sql = self.editors.active_path().is_some_and(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sql"))) || self.editors.status().is_some_and(|s| s.language == "SQL");
        if !sql {
            return None;
        }
        let entry = self.database.active.as_ref().and_then(|id| self.database.entries(&self.settings).into_iter().find(|e| &e.id == id));
        let name = entry.as_ref().map_or("Select Connection".to_owned(), |e| e.label.clone());
        let label = match (self.database.busy(), &self.database.last) {
            (true, _) => format!("{} {name}  {} Running...", icons::DATABASE, icons::SPINNER),
            (false, Some(last)) => format!("{} {name}  ({last})", icons::DATABASE),
            (false, None) => format!("{} {name}", icons::DATABASE),
        };
        let tip = entry.map_or("No database connection is active (click to pick one)".to_owned(), |e| format!("Database connection {} (click to pick another)", e.conn.display()));
        Some((label, tip))
    }

    fn database_run(&mut self, file: bool) {
        let Some((path, title, text, start, end)) = self.editors.sql_source() else { return ui::notify("Open a .sql file to run a query.") };
        let Some(id) = self.database.active.clone() else {
            self.database.run_after_pick = Some(file);
            return self.cmds.push(Command::Database(Op::SelectConnection));
        };
        let kind = self.database.entries(&self.settings).into_iter().find(|e| e.id == id).map_or(Kind::default(), |e| e.conn.kind);
        let spans = match (file, start != end) {
            (true, _) => sql::split(kind, &text),
            (false, true) => sql::split(kind, &text[start..end]).into_iter().map(|(a, b)| (a + start, b + start)).collect(),
            (false, false) => sql::at(kind, &text, start).into_iter().collect(),
        };
        if spans.is_empty() {
            return ui::notify("There is no SQL statement to run.");
        }
        let lines = spans.iter().map(|s| text[..s.0].matches('\n').count()).collect();
        let statements = spans.iter().map(|s| text[s.0..s.1].to_owned()).collect();
        let title = path.as_deref().and_then(Path::file_name).map_or(title, |n| n.to_string_lossy().into_owned());
        self.database.queue.push(Request { id, ask: Ask::Query { title, path, lines }, statements });
    }

    pub(crate) fn database_exec(&mut self, cmd: &Command, ctx: &egui::Context) {
        let (op, target) = match cmd {
            Command::Database(op) => (*op, None),
            Command::DatabaseAt(op, target) => (*op, Some(target.clone())),
            _ => return,
        };
        let entries = self.database.entries(&self.settings);
        let id = target.as_deref().map(|t| t.split('\n').next().unwrap_or_default().to_owned()).or_else(|| self.database.active.clone());
        let entry = id.as_ref().and_then(|id| entries.iter().find(|e| &e.id == id)).cloned();
        let table = target.as_deref().and_then(|t| {
            let mut parts = t.splitn(3, '\n').skip(1);
            Some((parts.next()?.to_owned(), parts.next()?.to_owned()))
        });
        match (op, entry, table) {
            (Op::AddConnection, ..) => {
                let workspace = !self.database.roots.is_empty();
                self.database.dialog = Some(Dialog::Form(Form { editing: None, saved: Saved::default(), kind: Kind::Postgres, port: String::new(), workspace }));
            }
            (Op::RunQuery | Op::RunFile, ..) => self.database_run(op == Op::RunFile),
            (Op::SelectConnection, ..) => {
                let items = entries.iter().map(|e| (e.label.clone(), format!("{}  {}", e.conn.kind.name(), e.conn.display()), Command::DatabaseAt(Op::Connect, e.id.clone())));
                match items.len() {
                    0 => ui::notify("No database connections were found. Use Database: Add Connection... or add DATABASE_URL to a .env file."),
                    _ => self.search.pick("Select a database connection", items.collect()),
                }
            }
            (Op::CancelQuery, ..) => self.database.cancel(),
            (Op::Refresh, Some(entry), _) if target.is_some() => {
                self.database.catalogs.remove(&entry.id);
                if self.database.open.contains(&entry.id) {
                    self.database.connect(&entry);
                }
            }
            (Op::Refresh, ..) => {
                self.database.catalogs.clear();
                (self.database.env_sig, self.database.checked, self.database.files) = (vec![], None, None);
                self.database.open.retain(|k| !k.contains('\n'));
                let open: Vec<&Entry> = entries.iter().filter(|e| self.database.open.contains(&e.id)).collect();
                for entry in open {
                    self.database.connect(entry);
                }
            }
            (Op::NewQuery, entry, _) => {
                if let Some(entry) = entry.filter(|_| target.is_some()) {
                    self.database.active = Some(entry.id);
                }
                self.editors.open_untitled("");
                self.editors.set_language("SQL");
            }
            (Op::Connect, Some(entry), _) => {
                self.database.connect(&entry);
                if let Some(file) = self.database.run_after_pick.take() {
                    self.database_run(file);
                }
            }
            (Op::Disconnect, Some(entry), _) => {
                self.database.catalogs.remove(&entry.id);
                self.database.open.retain(|k| k.split('\n').next() != Some(&entry.id));
                if self.database.active.as_deref() == Some(&entry.id) {
                    self.database.active = None;
                }
            }
            (Op::Edit, Some(entry), _) => {
                let Some(saved) = self.settings.database_connections.iter().find(|s| s.name == entry.label).cloned() else { return };
                let workspace = crate::layers::sets(crate::layers::Layer::Workspace, None, "database_connections");
                let port = saved.port.map(|p| p.to_string()).unwrap_or_default();
                self.database.dialog = Some(Dialog::Form(Form { editing: Some(saved.name.clone()), kind: entry.conn.kind, port, saved, workspace }));
            }
            (Op::Remove, Some(entry), _) => self.database.dialog = Some(Dialog::Remove(entry.label)),
            (Op::ShowRecords, Some(entry), Some((schema, table))) => {
                let statements = vec![format!("SELECT * FROM {} LIMIT 200", engine::qualified(entry.conn.kind, &schema, &table))];
                self.database.queue.push(Request { id: entry.id, ask: Ask::Query { title: table, path: None, lines: vec![0] }, statements });
            }
            (Op::Describe, Some(entry), Some((schema, table))) => self.database.load(&entry.id, Ask::Describe(schema, table), entry.conn.kind),
            (Op::CopyName, Some(entry), Some((schema, table))) => ctx.copy_text(engine::qualified(entry.conn.kind, &schema, &table)),
            (Op::GenerateSelect | Op::GenerateInsert, Some(entry), Some((schema, table))) => {
                let insert = op == Op::GenerateInsert;
                match self.database.catalogs.get(&entry.id).and_then(|c| c.columns.get(&(schema.clone(), table.clone()))).cloned() {
                    Some(Ok(list)) => {
                        self.editors.open_untitled(&generate(entry.conn.kind, &schema, &table, &list, insert));
                        self.editors.set_language("SQL");
                    }
                    _ => self.database.load(&entry.id, Ask::Columns(schema, table, if insert { Then::Insert } else { Then::Select }), entry.conn.kind),
                }
            }
            (Op::Disconnect, None, _) => ui::notify("No database connection is active."),
            _ => ui::notify("Select a connection or table in the Database view first."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_wait_while_a_question_is_open() {
        let saved = |name: &str| Saved { name: name.into(), driver: "postgres".into(), ..Default::default() };
        let settings = Settings { database_connections: vec![saved("a"), saved("b")], ..Default::default() };
        let ctx = egui::Context::default();
        let mut db = Database::default();
        let query = |statement: &str| Request { id: "saved:a".into(), ask: Ask::Query { title: String::new(), path: None, lines: vec![0] }, statements: vec![statement.into()] };
        db.submit(Request { id: "saved:a".into(), ask: Ask::Tables, statements: vec![] }, false, &settings, &ctx);
        db.submit(query("select 1"), false, &settings, &ctx);
        db.submit(query("drop table t"), false, &settings, &ctx);
        assert!(matches!(&db.dialog, Some(Dialog::Password(_, _, Request { ask: Ask::Tables, .. }))));
        assert_eq!(db.queue.iter().map(|r| r.statements[0].as_str()).collect::<Vec<_>>(), ["select 1", "drop table t"]);
        assert!(db.running.is_empty());
    }

    #[test]
    fn a_sqlite_url_opens_the_project_file_and_never_a_missing_one() {
        let dir = std::env::temp_dir().join(format!("halo-db-path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app.db"), "").unwrap();
        let found = Ok(crate::wsl::shell_path(&dir.join("app.db")));
        assert_eq!(sqlite_path("/app.db", Some(&dir), true), found);
        assert_eq!(sqlite_path("app.db", Some(&dir), false), found);
        for (name, from_url) in [("/app.db", false), ("//app.db", true), ("/halo-missing.db", true), ("halo-missing.db", false)] {
            assert!(sqlite_path(name, Some(&dir), from_url).unwrap_err().contains("does not exist"), "{name}");
        }
        assert!(!dir.join("halo-missing.db").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_result_tables_and_statements() {
        let rows = engine::Rows { columns: vec!["id".into(), "note".into()], rows: vec![vec![Some("1".into()), None], vec![Some("2".into()), Some("a,b".into())]], truncated: false };
        let (text, count, truncated) = results(&[Outcome::Affected(Some(1)), Outcome::Rows(rows)], &["update t set a = 1 where b".into(), "select * from t".into()]);
        assert_eq!((text.as_str(), count, truncated), (format!("id,note\n1,{NULL}\n2,\"a,b\"\n").as_str(), 2, false));
        let (text, ..) = results(&[Outcome::Affected(Some(3)), Outcome::Affected(None)], &["delete from t\nwhere x".into(), "create table u (a int)".into()]);
        assert_eq!(text, "Statement,Result\ndelete from t,3 rows affected\ncreate table u (a int),Done\n");
        let cols = vec![Column { name: "id".into(), kind: "int".into(), nullable: false, pk: true }, Column { name: "name".into(), kind: "text".into(), nullable: true, pk: false }];
        assert_eq!(generate(Kind::Postgres, "public", "t", &cols, false), "SELECT \"id\",\n  \"name\"\nFROM \"public\".\"t\"\nLIMIT 100;\n");
        assert_eq!(generate(Kind::Mysql, "shop", "t", &cols, true), "INSERT INTO `t` (`id`, `name`)\nVALUES (/* id */ NULL, /* name */ NULL);\n");
        assert_eq!(locate(&[2, 4], "Parse error near line 5: x"), Some((1, 1)));
        assert_eq!(locate(&[2, 6], "psql:<stdin>:7: ERROR:  syntax error\nLINE 2:   from x\n"), Some((1, 1)));
        assert_eq!(locate(&[2], "connection refused"), None);
        let run = crate::command::bindings().iter().find(|b| b.command == Command::Database(Op::RunQuery)).map(|b| b.keys());
        assert_eq!(run.map(|k| k.iter().map(crate::command::key_text).collect::<Vec<_>>()), Some(vec!["ctrl+e".to_owned(), "ctrl+e".to_owned()]));
        assert!(crate::command::all().iter().any(|c| c.id() == "database.runFile" && c.label() == "Database: Run File"));
        let mut db = Database::default();
        let catalog = Catalog { tables: Some(Ok(vec![Table { schema: "main".into(), name: "users".into(), view: false }])), columns: HashMap::from([(("main".into(), "users".into()), Ok(cols))]) };
        db.catalogs.insert("c".into(), catalog);
        assert!(refused("FATAL:  password authentication failed for user \"a\"") && refused("ERROR 1045 (28000): Access denied for user") && !refused("could not connect to server"));
        assert!(db.names().is_empty());
        db.active = Some("c".into());
        assert_eq!(db.names(), ["id", "name", "users"]);
    }

    #[test]
    fn discovers_env_connections_and_reads_the_password_late() {
        let dir = std::env::temp_dir().join(format!("halo-db-env-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join(".env"), "DATABASE_URL=postgres://me:secret@db/app\n").unwrap();
        std::fs::write(dir.join(".env.example"), "DATABASE_URL=postgres://x@y/z\n").unwrap();
        let mut db = Database::default();
        let ctx = egui::Context::default();
        let read = |db: &mut Database| {
            db.sync(vec![dir.clone()], &ctx);
            while db.env_rx.is_some() {
                std::thread::sleep(Duration::from_millis(5));
                db.sync(vec![dir.clone()], &ctx);
            }
        };
        read(&mut db);
        let entries = db.entries(&Settings::default());
        assert_eq!(entries.len(), 1);
        assert_eq!((entries[0].label.as_str(), entries[0].conn.display(), entries[0].conn.password.clone()), ("DATABASE_URL (.env)", "me@db:5432/app".to_owned(), None));
        std::fs::write(dir.join(".env.local"), "PGHOST=local\nPGDATABASE=dev\n").unwrap();
        read(&mut db);
        assert_eq!(db.entries(&Settings::default()).len(), 1, "the files are looked at once a second, not in every frame");
        db.checked = None;
        read(&mut db);
        assert_eq!(db.entries(&Settings::default()).len(), 2);
        let theme = Theme::of(&Settings::default());
        let frame = |db: &mut Database, events: Vec<egui::Event>| {
            let mut cmds = vec![];
            let input = egui::RawInput { events, screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(300.0, 600.0))), ..Default::default() };
            ctx.run_ui(input, |ui| db.ui(ui, &theme, &Settings::default(), &mut cmds)).textures_delta.clear();
            cmds
        };
        frame(&mut db, vec![]);
        let id = db.entries(&Settings::default())[0].id.clone();
        let mut clicked = vec![];
        for y in (0..400).step_by(11) {
            let p = egui::pos2(80.0, y as f32);
            let press = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            frame(&mut db, vec![egui::Event::PointerMoved(p), press(true)]);
            clicked = frame(&mut db, vec![press(false)]);
            if !clicked.is_empty() && !matches!(clicked[0], Command::Database(_)) {
                break;
            }
        }
        assert_eq!(clicked, [Command::DatabaseAt(Op::Connect, id)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
