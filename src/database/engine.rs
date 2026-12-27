use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const MARK: &str = "@@halo@@";
const MAX_BYTES: u64 = 64 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Postgres,
    Mysql,
    Mariadb,
    Sqlite,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Postgres, Kind::Mysql, Kind::Mariadb, Kind::Sqlite];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Postgres => "PostgreSQL",
            Kind::Mysql => "MySQL",
            Kind::Mariadb => "MariaDB",
            Kind::Sqlite => "SQLite",
        }
    }

    pub fn parse(text: &str) -> Option<Kind> {
        Some(match text.trim().to_ascii_lowercase().as_str() {
            "postgresql" | "postgres" | "pgsql" | "pg" => Kind::Postgres,
            "mysql" => Kind::Mysql,
            "mariadb" => Kind::Mariadb,
            "sqlite" | "sqlite3" => Kind::Sqlite,
            _ => return None,
        })
    }

    pub fn tools(self) -> &'static [&'static str] {
        match self {
            Kind::Postgres => &["psql"],
            Kind::Mysql => &["mysql", "mariadb"],
            Kind::Mariadb => &["mariadb", "mysql"],
            Kind::Sqlite => &["sqlite3"],
        }
    }

    pub fn port(self) -> u16 {
        match self {
            Kind::Postgres => 5432,
            _ => 3306,
        }
    }

    pub(super) fn mysql(self) -> bool {
        matches!(self, Kind::Mysql | Kind::Mariadb)
    }

    pub fn missing(self) -> String {
        match self {
            Kind::Postgres => "psql was not found. Install the PostgreSQL command-line tools (psql) and make sure psql is on PATH.".into(),
            Kind::Mysql | Kind::Mariadb => "mysql was not found. Install the MySQL or MariaDB command-line client (mysql or mariadb) and make sure it is on PATH.".into(),
            Kind::Sqlite => "sqlite3 was not found. Install the SQLite command-line shell (sqlite3) and make sure it is on PATH.".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Conn {
    pub kind: Kind,
    pub host: String,
    pub port: Option<u16>,
    pub user: String,
    pub password: Option<String>,
    pub database: String,
    pub ssl: String,
}

impl Conn {
    pub fn display(&self) -> String {
        if self.kind == Kind::Sqlite {
            return self.database.clone();
        }
        let user = if self.user.is_empty() { String::new() } else { format!("{}@", self.user) };
        let host = if self.host.is_empty() { "localhost" } else { &self.host };
        format!("{user}{host}:{}/{}", self.port.unwrap_or(self.kind.port()), self.database)
    }
}

pub fn invocation(conn: &Conn, tool: &str, file: &str, timeout: u64) -> (Vec<String>, Vec<(String, String)>) {
    let mut args: Vec<String> = vec![];
    let mut env = vec![];
    let mut pair = |flag: &str, value: &str| if !value.is_empty() { args.extend([flag.to_owned(), value.to_owned()]) };
    let port = conn.port.map(|p| p.to_string()).unwrap_or_default();
    match conn.kind {
        Kind::Postgres => {
            pair("-h", &conn.host);
            pair("-p", &port);
            pair("-U", &conn.user);
            pair("-d", &conn.database);
            args.splice(0..0, ["-X", "--csv", "-w", "-v", "ON_ERROR_STOP=1"].map(str::to_owned));
            env.extend(conn.password.clone().map(|p| ("PGPASSWORD".to_owned(), p)));
            env.extend((!conn.ssl.is_empty()).then(|| ("PGSSLMODE".to_owned(), conn.ssl.clone())));
            env.push(("PGCONNECT_TIMEOUT".into(), "10".into()));
            env.push(("PGCLIENTENCODING".into(), "UTF8".into()));
        }
        Kind::Mysql | Kind::Mariadb => {
            pair("-h", &conn.host);
            pair("-P", &port);
            pair("-u", &conn.user);
            pair("-D", &conn.database);
            args.splice(0..0, ["--batch", "--default-character-set=utf8mb4", "--connect-timeout=10"].map(str::to_owned));
            args.extend((conn.kind == Kind::Mariadb && timeout > 0).then(|| format!("--init-command=SET SESSION max_statement_time={timeout}")));
            match conn.ssl.to_ascii_lowercase().as_str() {
                "" | "disable" | "disabled" | "false" => {}
                _ if tool == "mariadb" => args.push("--ssl".into()),
                "require" | "true" => args.push("--ssl-mode=REQUIRED".into()),
                mode => args.push(format!("--ssl-mode={}", mode.to_ascii_uppercase().replace('-', "_"))),
            }
            env.extend(conn.password.clone().map(|p| ("MYSQL_PWD".to_owned(), p)));
        }
        Kind::Sqlite => args.extend(["-bail", "-csv", "-header", file].map(str::to_owned)),
    }
    (args, env)
}

pub fn script(kind: Kind, statements: &[String]) -> (String, Vec<usize>) {
    let (mut out, mut starts) = (String::new(), vec![]);
    for stmt in statements {
        out.push_str(&match kind {
            Kind::Postgres => format!("\\echo {MARK}\n"),
            Kind::Sqlite => format!(".print {MARK}\n"),
            _ => format!("SELECT '{MARK}' AS halo_marker;\n"),
        });
        starts.push(out.lines().count() + 1);
        out.push_str(stmt.trim_end());
        out.push_str(";\n");
        if kind != Kind::Postgres && !super::sql::is_query(kind, stmt) {
            out.push_str(if kind == Kind::Sqlite { "SELECT changes() AS halo_affected;\n" } else { "SELECT ROW_COUNT() AS halo_affected;\n" });
        }
    }
    (out, starts)
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Rows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Rows(Rows),
    Affected(Option<u64>),
}

pub fn csv(text: &str) -> Vec<Vec<Option<String>>> {
    let (mut rows, mut row, mut field) = (vec![], vec![], String::new());
    let (mut quoted, mut was_quoted, mut chars) = (false, false, text.chars().peekable());
    let end = |row: &mut Vec<Option<String>>, field: &mut String, was: &mut bool| {
        row.push((*was || !field.is_empty()).then(|| std::mem::take(field)));
        *was = false;
    };
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            (true, '"') => quoted = false,
            (true, c) => field.push(c),
            (false, '"') if field.is_empty() => (quoted, was_quoted) = (true, true),
            (false, ',') => end(&mut row, &mut field, &mut was_quoted),
            (false, '\r') if chars.peek() == Some(&'\n') => {}
            (false, '\n') => {
                end(&mut row, &mut field, &mut was_quoted);
                rows.push(std::mem::take(&mut row));
            }
            (false, c) => field.push(c),
        }
    }
    if was_quoted || !field.is_empty() || !row.is_empty() {
        end(&mut row, &mut field, &mut was_quoted);
        rows.push(row);
    }
    rows
}

pub fn tsv(text: &str) -> Vec<Vec<Option<String>>> {
    let unescape = |field: &str| {
        let (mut out, mut chars) = (String::new(), field.chars());
        while let Some(c) = chars.next() {
            match (c, c == '\\') {
                (_, true) => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('0') => out.push('\0'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                },
                (c, false) => out.push(c),
            }
        }
        out
    };
    text.lines().map(|line| line.trim_end_matches('\r').split('\t').map(|f| (f != "NULL").then(|| unescape(f))).collect()).collect()
}

pub fn outcomes(kind: Kind, text: &str, queries: &[bool], max_rows: usize) -> Vec<Outcome> {
    let mut chunks: Vec<String> = vec![];
    let text = if cfg!(windows) && kind == Kind::Sqlite { text.replace("\r\n", "\n") } else { text.to_owned() };
    for line in text.split_inclusive('\n') {
        if line.trim_end() == MARK {
            if let Some(last) = chunks.last_mut().filter(|_| kind.mysql()) && last.ends_with("halo_marker\n") {
                last.truncate(last.len() - "halo_marker\n".len());
            }
            chunks.push(String::new());
        } else if let Some(last) = chunks.last_mut() {
            last.push_str(line);
        }
    }
    chunks.iter().zip(queries).map(|(chunk, query)| {
        let mut table = if kind.mysql() { tsv(chunk) } else { csv(chunk) };
        match (query, kind) {
            (false, Kind::Postgres) => Outcome::Affected(chunk.split_whitespace().last().and_then(|n| n.parse().ok())),
            (false, _) => Outcome::Affected(table.get(1).and_then(|r| r.first()).cloned().flatten().and_then(|n| n.parse().ok())),
            (true, _) if table.is_empty() => Outcome::Rows(Rows::default()),
            (true, _) => {
                let columns = table.remove(0).into_iter().map(Option::unwrap_or_default).collect();
                let truncated = table.len() > max_rows;
                table.truncate(max_rows);
                Outcome::Rows(Rows { columns, rows: table, truncated })
            }
        }
    }).collect()
}

pub fn error_line(message: &str) -> Option<usize> {
    let digits = |s: &str| s.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok();
    if let Some(at) = message.find(":<stdin>:") {
        return digits(&message[at + 9..]);
    }
    ["near line ", "at line "].iter().find_map(|p| message.find(p).and_then(|at| digits(&message[at + p.len()..])))
}

pub fn quote(kind: Kind, name: &str) -> String {
    match kind.mysql() {
        true => format!("`{}`", name.replace('`', "``")),
        false => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

pub fn qualified(kind: Kind, schema: &str, table: &str) -> String {
    match schema.is_empty() || kind != Kind::Postgres {
        true => quote(kind, table),
        false => format!("{}.{}", quote(kind, schema), quote(kind, table)),
    }
}

fn literal(kind: Kind, text: &str) -> String {
    let text = text.replace('\'', "''");
    format!("'{}'", if kind.mysql() { text.replace('\\', "\\\\") } else { text })
}

pub fn tables_sql(kind: Kind) -> &'static str {
    match kind {
        Kind::Postgres => "SELECT table_schema, table_name, table_type FROM information_schema.tables WHERE table_schema NOT IN ('pg_catalog', 'information_schema') ORDER BY 1, 2",
        Kind::Mysql | Kind::Mariadb => "SELECT table_schema, table_name, table_type FROM information_schema.tables WHERE table_schema = DATABASE() ORDER BY 2",
        Kind::Sqlite => "SELECT 'main', name, upper(type) FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY name",
    }
}

pub fn columns_sql(kind: Kind, schema: &str, table: &str) -> String {
    let (s, t) = (literal(kind, schema), literal(kind, table));
    match kind {
        Kind::Sqlite => format!("SELECT name, type, CASE \"notnull\" WHEN 0 THEN 'YES' ELSE 'NO' END, pk > 0 FROM pragma_table_info({t})"),
        _ => format!(
            "SELECT c.column_name, c.data_type, c.is_nullable, EXISTS (SELECT 1 FROM information_schema.table_constraints tc JOIN information_schema.key_column_usage k \
             ON k.constraint_name = tc.constraint_name AND k.table_schema = tc.table_schema AND k.table_name = tc.table_name \
             WHERE tc.constraint_type = 'PRIMARY KEY' AND tc.table_schema = c.table_schema AND tc.table_name = c.table_name AND k.column_name = c.column_name) \
             FROM information_schema.columns c WHERE c.table_schema = {s} AND c.table_name = {t} ORDER BY c.ordinal_position"
        ),
    }
}

pub fn indexes_sql(kind: Kind, schema: &str, table: &str) -> String {
    let (s, t) = (literal(kind, schema), literal(kind, table));
    match kind {
        Kind::Postgres => format!("SELECT indexname, indexdef FROM pg_indexes WHERE schemaname = {s} AND tablename = {t} ORDER BY 1"),
        Kind::Mysql | Kind::Mariadb => format!(
            "SELECT index_name, GROUP_CONCAT(column_name ORDER BY seq_in_index) FROM information_schema.statistics WHERE table_schema = {s} AND table_name = {t} GROUP BY index_name ORDER BY 1"
        ),
        Kind::Sqlite => format!("SELECT name, coalesce(sql, '(automatic)') FROM sqlite_master WHERE type = 'index' AND tbl_name = {t} ORDER BY 1"),
    }
}

pub struct Spec<'a> {
    pub conn: &'a Conn,
    pub dir: Option<&'a Path>,
    pub file: String,
    pub input: String,
    pub timeout: Duration,
    pub writes: bool,
}

fn spawn(spec: &Spec, tool: &str) -> std::io::Result<std::process::Child> {
    let (args, env) = invocation(spec.conn, tool, &spec.file, spec.timeout.as_secs());
    let (program, args) = crate::wsl::wrap(spec.dir, tool, &args);
    let mut command = crate::terminal::hidden_command(&program);
    command.args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(dir) = spec.dir.filter(|d| crate::wsl::parse(d).is_none()) {
        command.current_dir(dir);
    }
    if program == "wsl.exe" && !env.is_empty() {
        let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
        let joined = std::env::var("WSLENV").ok().filter(|v| !v.is_empty()).into_iter().chain([names.join(":")]).collect::<Vec<_>>().join(":");
        command.env("WSLENV", joined);
    }
    command.envs(env).spawn()
}

fn wsl_missing(stderr: &str) -> bool {
    stderr.contains("execvpe") || stderr.contains("command not found") || stderr.contains("No such file or directory")
}

fn stopped(spec: &Spec, cancelled: bool) -> String {
    let what = if cancelled { "The query was cancelled.".to_owned() } else { format!("The query timed out after {} s.", spec.timeout.as_secs()) };
    match spec.writes && spec.conn.kind != Kind::Sqlite {
        true => format!("{what} The server may still finish it, so check the data before you run it again."),
        false => what,
    }
}

pub fn execute(spec: &Spec, cancel: &AtomicBool) -> Result<(String, String, bool), String> {
    let tools = spec.conn.kind.tools();
    for (n, tool) in tools.iter().enumerate() {
        let mut child = match spawn(spec, tool) {
            Ok(child) => child,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{tool} could not be started: {e}")),
        };
        let input = spec.input.clone();
        let mut stdin = child.stdin.take();
        std::thread::spawn(move || stdin.as_mut().map(|s| s.write_all(input.as_bytes())));
        let pipe = |r: Option<Box<dyn Read + Send>>| std::thread::spawn(move || {
            let mut bytes = vec![];
            r.map(|r| r.take(MAX_BYTES).read_to_end(&mut bytes));
            String::from_utf8_lossy(&bytes).into_owned()
        });
        let out = pipe(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
        let err = pipe(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break Some(status);
            }
            if cancel.load(Ordering::Relaxed) || start.elapsed() > spec.timeout {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let (stdout, stderr) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
        let Some(status) = status else {
            return Err(stopped(spec, cancel.load(Ordering::Relaxed)));
        };
        if !status.success() && spec.dir.and_then(crate::wsl::parse).is_some() && wsl_missing(&stderr) && stdout.is_empty() {
            if n + 1 == tools.len() {
                return Err(format!("{} (inside WSL)", spec.conn.kind.missing()));
            }
            continue;
        }
        return Ok((stdout, stderr, status.success()));
    }
    Err(spec.conn.kind.missing())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_arguments_with_the_password_only_in_the_environment() {
        let conn = Conn { kind: Kind::Postgres, host: "h".into(), port: Some(5433), user: "u".into(), password: Some("s3cret".into()), database: "d".into(), ssl: "require".into() };
        let (args, env) = invocation(&conn, "psql", "", 0);
        assert_eq!(args, ["-X", "--csv", "-w", "-v", "ON_ERROR_STOP=1", "-h", "h", "-p", "5433", "-U", "u", "-d", "d"]);
        assert!(env.contains(&("PGPASSWORD".into(), "s3cret".into())) && env.contains(&("PGSSLMODE".into(), "require".into())));
        let my = Conn { kind: Kind::Mysql, host: "m".into(), user: "root".into(), password: Some("pw".into()), database: "shop".into(), ssl: "required".into(), ..Default::default() };
        let (args, env) = invocation(&my, "mysql", "", 0);
        assert_eq!(args, ["--batch", "--default-character-set=utf8mb4", "--connect-timeout=10", "-h", "m", "-u", "root", "-D", "shop", "--ssl-mode=REQUIRED"]);
        assert_eq!(env, [("MYSQL_PWD".to_owned(), "pw".to_owned())]);
        let maria = Conn { kind: Kind::Mariadb, ..Default::default() };
        assert!(invocation(&maria, "mariadb", "", 30).0.contains(&"--init-command=SET SESSION max_statement_time=30".to_owned()));
        assert!(!invocation(&my, "mysql", "", 30).0.iter().any(|a| a.contains("init-command")));
        assert!(invocation(&my, "mariadb", "", 0).0.ends_with(&["--ssl".to_owned()]));
        let lite = Conn { kind: Kind::Sqlite, database: "x.db".into(), ..Default::default() };
        assert_eq!(invocation(&lite, "sqlite3", "/w/x.db", 0), (vec!["-bail".into(), "-csv".into(), "-header".into(), "/w/x.db".into()], vec![]));
        for (conn, tool) in [(&conn, "psql"), (&my, "mysql")] {
            assert!(!invocation(conn, tool, "", 0).0.iter().any(|a| a.contains("s3cret") || a == "pw"));
        }
        assert_eq!(conn.display(), "u@h:5433/d");
        assert_eq!(Conn { kind: Kind::Mysql, database: "x".into(), ..Default::default() }.display(), "localhost:3306/x");
    }

    #[test]
    fn writes_scripts_with_markers_and_maps_error_lines() {
        let (text, starts) = script(Kind::Sqlite, &["select 1".into(), "update t\nset a = 1".into()]);
        assert_eq!(text, ".print @@halo@@\nselect 1;\n.print @@halo@@\nupdate t\nset a = 1;\nSELECT changes() AS halo_affected;\n");
        assert_eq!(starts, [2, 4]);
        assert!(script(Kind::Postgres, &["delete from t".into()]).0.starts_with("\\echo @@halo@@\ndelete from t;"));
        assert!(script(Kind::Mysql, &["delete from t".into()]).0.ends_with("SELECT ROW_COUNT() AS halo_affected;\n"));
        assert_eq!(error_line("psql:<stdin>:7: ERROR:  syntax error at or near \"x\""), Some(7));
        assert_eq!(error_line("ERROR 1064 (42000) at line 3: You have an error"), Some(3));
        assert_eq!(error_line("Parse error near line 5: no such column: nope"), Some(5));
        assert_eq!(error_line("could not connect"), None);
    }

    #[test]
    fn parses_tool_output() {
        assert_eq!(csv("a,b\n,\"\"\n\"x,\"\"y\"\"\",\"l1\nl2\"\r\n"), [
            vec![Some("a".into()), Some("b".into())],
            vec![None, Some(String::new())],
            vec![Some("x,\"y\"".into()), Some("l1\nl2".into())],
        ]);
        assert_eq!(tsv("a\tb\nNULL\tx\\ty\\nz\\\\\n"), [vec![Some("a".into()), Some("b".into())], vec![None, Some("x\ty\nz\\".into())]]);
        let pg = format!("{MARK}\nid,name\n1,a\n2,\n3,c\n{MARK}\nUPDATE 4\n{MARK}\nCREATE TABLE\n");
        let out = outcomes(Kind::Postgres, &pg, &[true, false, false], 2);
        let rows = Rows { columns: vec!["id".into(), "name".into()], rows: vec![vec![Some("1".into()), Some("a".into())], vec![Some("2".into()), None]], truncated: true };
        assert_eq!(out, [Outcome::Rows(rows), Outcome::Affected(Some(4)), Outcome::Affected(None)]);
        let my = format!("halo_marker\n{MARK}\nn\nNULL\nhalo_marker\n{MARK}\nhalo_affected\n2\n");
        let out = outcomes(Kind::Mysql, &my, &[true, false], 10);
        assert_eq!(out, [Outcome::Rows(Rows { columns: vec!["n".into()], rows: vec![vec![None]], truncated: false }), Outcome::Affected(Some(2))]);
        assert_eq!(outcomes(Kind::Sqlite, &format!("{MARK}\n"), &[true], 10), [Outcome::Rows(Rows::default())]);
    }

    #[test]
    fn quotes_names_and_builds_catalogue_queries() {
        assert_eq!(qualified(Kind::Postgres, "public", "my\"t"), "\"public\".\"my\"\"t\"");
        assert_eq!(qualified(Kind::Mysql, "shop", "a`b"), "`a``b`");
        assert!(columns_sql(Kind::Mysql, "s", "o'k\\").contains("'o''k\\\\'"));
        assert!(columns_sql(Kind::Sqlite, "main", "t").contains("pragma_table_info('t')"));
    }

    #[test]
    fn runs_against_a_temporary_sqlite_file() {
        let dir = std::env::temp_dir().join(format!("halo-db-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let conn = Conn { kind: Kind::Sqlite, database: "t.db".into(), ..Default::default() };
        let statements: Vec<String> = ["create table t (id integer primary key, name text not null, note text)", "insert into t (name, note) values ('a', null), ('b,\"c\"', 'x\ny')", "select * from t order by id", "select nope"].map(str::to_owned).into();
        let (input, starts) = script(Kind::Sqlite, &statements);
        let spec = Spec { conn: &conn, dir: Some(&dir), file: dir.join("t.db").to_string_lossy().into_owned(), input, timeout: Duration::from_secs(20), writes: true };
        assert_eq!(stopped(&spec, true), "The query was cancelled.");
        let my = Conn { kind: Kind::Mysql, ..Default::default() };
        let server = Spec { conn: &my, dir: None, file: String::new(), input: String::new(), ..spec };
        assert!(stopped(&server, false).starts_with("The query timed out after 20 s. The server may still finish it"));
        assert_eq!(stopped(&Spec { writes: false, ..server }, true), "The query was cancelled.");
        let result = execute(&spec, &AtomicBool::new(false));
        let _ = std::fs::remove_dir_all(&dir);
        let Ok((out, err, ok)) = result else { return };
        assert!(!ok && error_line(&err) == Some(starts[3]), "{err}");
        let queries: Vec<bool> = statements.iter().map(|s| crate::database::sql::is_query(Kind::Sqlite, s)).collect();
        let found = outcomes(Kind::Sqlite, &out, &queries, 100);
        assert_eq!(found[1], Outcome::Affected(Some(2)));
        let Outcome::Rows(rows) = &found[2] else { panic!("{found:?}") };
        assert_eq!(rows.columns, ["id", "name", "note"]);
        assert_eq!(rows.rows, [vec![Some("1".into()), Some("a".into()), None], vec![Some("2".into()), Some("b,\"c\"".into()), Some("x\ny".into())]]);
    }
}
