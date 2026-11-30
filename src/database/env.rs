use super::engine::{Conn, Kind};
use std::collections::HashMap;

pub const FILES: [&str; 3] = [".env", ".env.local", ".env.development"];

fn expand(value: &str, vars: &HashMap<String, String>) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('}') else { break };
        let name = &rest[at + 2..at + end];
        out.push_str(&vars.get(name).cloned().or_else(|| std::env::var(name).ok()).unwrap_or_default());
        rest = &rest[at + end + 1..];
    }
    out + rest
}

pub fn parse(text: &str) -> Vec<(String, String)> {
    let (mut out, mut vars) = (vec![], HashMap::new());
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let line = line.trim();
        let line = line.strip_prefix("export ").map_or(line, str::trim_start);
        let Some((key, raw)) = line.split_once('=').filter(|_| !line.starts_with('#')) else { continue };
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let raw = raw.trim_start();
        let value = match raw.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let mut body = raw[1..].to_owned();
                while !body.contains(q) && let Some(next) = lines.next() {
                    body.push('\n');
                    body.push_str(next);
                }
                let body = &body[..body.find(q).unwrap_or(body.len())];
                match q {
                    '"' => expand(&body.replace("\\n", "\n").replace("\\\"", "\""), &vars),
                    _ => body.to_owned(),
                }
            }
            _ => expand(raw.split(" #").next().unwrap_or_default().trim_end(), &vars),
        };
        vars.insert(key.to_owned(), value.clone());
        out.push((key.to_owned(), value));
    }
    out
}

fn decode(text: &str) -> String {
    let b = text.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        match (b[i], text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_url(url: &str) -> Option<Conn> {
    let url = url.trim();
    let (scheme, rest) = url.split_once(':')?;
    let kind = match scheme.split('+').next()?.to_ascii_lowercase().as_str() {
        "postgres" | "postgresql" => Kind::Postgres,
        "mysql" => Kind::Mysql,
        "mariadb" => Kind::Mariadb,
        "sqlite" | "sqlite3" | "file" => {
            let path = rest.split('?').next()?;
            let path = path.strip_prefix("//").unwrap_or(path);
            let path = match path.as_bytes() {
                [b'/', _, b':', ..] => &path[1..],
                _ => path,
            };
            return (!path.is_empty()).then(|| Conn { kind: Kind::Sqlite, database: decode(path), ..Default::default() });
        }
        _ => return None,
    };
    let rest = rest.strip_prefix("//")?;
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (authority, database) = rest.split_once('/').unwrap_or((rest, ""));
    let (userinfo, hostport) = authority.rsplit_once('@').unwrap_or(("", authority));
    let (user, password) = userinfo.split_once(':').map_or((userinfo, None), |(u, p)| (u, Some(decode(p))));
    let (host, port) = match hostport.strip_prefix('[') {
        Some(v6) => v6.split_once(']').map(|(h, p)| (h, p.trim_start_matches(':')))?,
        None => hostport.rsplit_once(':').unwrap_or((hostport, "")),
    };
    let mut conn = Conn { kind, host: decode(host), port: port.parse().ok(), user: decode(user), password, database: decode(database), ..Default::default() };
    for (key, value) in query.split('&').filter_map(|p| p.split_once('=')) {
        match key {
            "sslmode" | "ssl-mode" | "ssl_mode" => conn.ssl = decode(value),
            "ssl" if value == "true" => conn.ssl = "require".into(),
            "host" if conn.host.is_empty() => conn.host = decode(value),
            "user" if conn.user.is_empty() => conn.user = decode(value),
            "password" if conn.password.is_none() => conn.password = Some(decode(value)),
            _ => {}
        }
    }
    Some(conn)
}

pub fn url_key(key: &str) -> bool {
    matches!(key, "DATABASE_URL" | "POSTGRES_URL" | "MYSQL_URL") || key.ends_with("_DATABASE_URL") || key.ends_with("_DB_URL")
}

pub fn discover(vars: &[(String, String)]) -> Vec<(String, Conn)> {
    let map: HashMap<&str, &str> = vars.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let get = |names: &[&str]| names.iter().find_map(|n| map.get(n).filter(|v| !v.is_empty())).map(|v| v.to_string());
    let has = |names: &[&str]| get(names).is_some();
    let mut out: Vec<(String, Conn)> = vec![];
    for (key, value) in vars {
        if url_key(key) && !out.iter().any(|(k, _)| k == key) && let Some(conn) = parse_url(value) {
            out.push((key.clone(), conn));
        }
    }
    let split = |kind, label: &str, host: &[&str], port: &[&str], user: &[&str], password: &[&str], db: &[&str]| {
        let user = get(user).unwrap_or_default();
        (label.to_owned(), Conn { kind, host: get(host).unwrap_or_else(|| "localhost".into()), port: get(port).and_then(|p| p.parse().ok()), database: get(db).unwrap_or_else(|| user.clone()), user, password: get(password), ssl: String::new() })
    };
    if has(&["PGHOST", "PGDATABASE", "PGUSER"]) {
        let mut found = split(Kind::Postgres, "PGHOST", &["PGHOST"], &["PGPORT"], &["PGUSER"], &["PGPASSWORD"], &["PGDATABASE"]);
        found.1.ssl = get(&["PGSSLMODE"]).unwrap_or_default();
        out.push(found);
    }
    if has(&["POSTGRES_USER", "POSTGRES_DB", "POSTGRES_HOST"]) {
        out.push(split(Kind::Postgres, "POSTGRES_DB", &["POSTGRES_HOST"], &["POSTGRES_PORT"], &["POSTGRES_USER"], &["POSTGRES_PASSWORD"], &["POSTGRES_DB"]));
    }
    if has(&["MYSQL_HOST", "MYSQL_USER", "MYSQL_DATABASE"]) {
        out.push(split(Kind::Mysql, "MYSQL_DATABASE", &["MYSQL_HOST"], &["MYSQL_PORT"], &["MYSQL_USER"], &["MYSQL_PASSWORD"], &["MYSQL_DATABASE"]));
    }
    if has(&["DB_HOST", "DB_NAME", "DB_DATABASE"]) {
        let named = get(&["DB_CONNECTION", "DB_DRIVER"]).and_then(|d| Kind::parse(&d));
        let kind = named.unwrap_or(if get(&["DB_PORT"]).as_deref() == Some("3306") { Kind::Mysql } else { Kind::Postgres });
        let mut found = split(kind, "DB_HOST", &["DB_HOST"], &["DB_PORT"], &["DB_USER", "DB_USERNAME"], &["DB_PASSWORD"], &["DB_NAME", "DB_DATABASE"]);
        if kind == Kind::Sqlite {
            found.1 = Conn { kind, database: found.1.database, ..Default::default() };
        }
        out.push(found);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_env_files() {
        let text = "# comment\nexport A=1\nB = \"two words\" \nC='${A} raw'\nD=${A}-${B} # trailing\nE=\"x${A}\\ny\"\nF=\"multi\nline\"\n bad key=1\n=x\nG=\nH=a#b\n";
        let vars = parse(text);
        let get = |k: &str| vars.iter().rev().find(|v| v.0 == k).map(|v| v.1.as_str());
        assert_eq!(get("A"), Some("1"));
        assert_eq!(get("B"), Some("two words"));
        assert_eq!(get("C"), Some("${A} raw"));
        assert_eq!(get("D"), Some("1-two words"));
        assert_eq!(get("E"), Some("x1\ny"));
        assert_eq!(get("F"), Some("multi\nline"));
        assert_eq!((get("G"), get("H")), (Some(""), Some("a#b")));
        assert_eq!(vars.len(), 8);
    }

    #[test]
    fn parses_urls() {
        let pg = parse_url("postgresql://me:p%40ss%3Aw@db.example.com:6543/app%20db?sslmode=require&application_name=x").unwrap();
        assert_eq!((pg.kind, pg.host.as_str(), pg.port, pg.user.as_str(), pg.password.as_deref(), pg.database.as_str(), pg.ssl.as_str()),
            (Kind::Postgres, "db.example.com", Some(6543), "me", Some("p@ss:w"), "app db", "require"));
        let my = parse_url("mysql+pymysql://root@[::1]:3307/shop").unwrap();
        assert_eq!((my.kind, my.host.as_str(), my.port, my.user.as_str(), my.password, my.database.as_str()), (Kind::Mysql, "::1", Some(3307), "root", None, "shop"));
        let bare = parse_url("postgres://localhost/app").unwrap();
        assert_eq!((bare.host.as_str(), bare.port, bare.user.as_str()), ("localhost", None, ""));
        assert_eq!(parse_url("mariadb://u:x@h/d").unwrap().kind, Kind::Mariadb);
        assert_eq!(parse_url("sqlite:./data/app.db").unwrap().database, "./data/app.db");
        assert_eq!(parse_url("file:dev.db?connection_limit=1").unwrap().database, "dev.db");
        assert_eq!(parse_url("sqlite:///C:/x/app.db").unwrap().database, "C:/x/app.db");
        assert_eq!(parse_url("sqlite:///var/app.db").unwrap().database, "/var/app.db");
        assert!(parse_url("redis://localhost").is_none() && parse_url("nonsense").is_none());
    }

    #[test]
    fn discovers_connections_from_every_form() {
        let text = "DATABASE_URL=postgres://a:b@h/db\nANALYTICS_DATABASE_URL=mysql://u@m/x\nCACHE_DB_URL=sqlite:cache.db\nPOSTGRES_URL=${DATABASE_URL}\nMYSQL_URL=notaurl\nOTHER_URL=postgres://x/y\n\
            PGHOST=pg\nPGPORT=5433\nPGUSER=pu\nPGPASSWORD=pp\nPGDATABASE=pd\n\
            POSTGRES_USER=su\nPOSTGRES_PASSWORD=sp\n\
            MYSQL_HOST=mh\nMYSQL_USER=mu\nMYSQL_PASSWORD=mp\nMYSQL_DATABASE=md\n\
            DB_CONNECTION=mysql\nDB_HOST=dh\nDB_PORT=3306\nDB_USERNAME=du\nDB_PASSWORD=dp\nDB_DATABASE=dd\n";
        let found = discover(&parse(text));
        let keys: Vec<&str> = found.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(keys, ["DATABASE_URL", "ANALYTICS_DATABASE_URL", "CACHE_DB_URL", "POSTGRES_URL", "PGHOST", "POSTGRES_DB", "MYSQL_DATABASE", "DB_HOST"]);
        assert_eq!(found[3].1, found[0].1);
        assert_eq!(found[2].1.kind, Kind::Sqlite);
        let pg = &found[4].1;
        assert_eq!((pg.host.as_str(), pg.port, pg.user.as_str(), pg.password.as_deref(), pg.database.as_str()), ("pg", Some(5433), "pu", Some("pp"), "pd"));
        let docker = &found[5].1;
        assert_eq!((docker.host.as_str(), docker.user.as_str(), docker.database.as_str(), docker.password.as_deref()), ("localhost", "su", "su", Some("sp")));
        assert_eq!((found[6].1.kind, found[6].1.database.as_str()), (Kind::Mysql, "md"));
        let laravel = &found[7].1;
        assert_eq!((laravel.kind, laravel.user.as_str(), laravel.database.as_str(), laravel.port), (Kind::Mysql, "du", "dd", Some(3306)));
        let sqlite = discover(&parse("DB_CONNECTION=sqlite\nDB_DATABASE=database/app.sqlite"));
        assert_eq!((sqlite[0].1.kind, sqlite[0].1.database.as_str()), (Kind::Sqlite, "database/app.sqlite"));
        let pg = discover(&parse("DB_HOST=x\nDB_NAME=y\nDB_DRIVER=pgsql"));
        assert_eq!(pg[0].1.kind, Kind::Postgres);
    }
}
