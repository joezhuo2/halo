use std::ffi::OsString;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::channel;
use std::time::Duration;

const MARK: &str = "__halo_login_path__";
const LIMIT: Duration = Duration::from_secs(15);

static FOUND: OnceLock<String> = OnceLock::new();

pub fn found() -> bool {
    FOUND.get().is_some()
}

pub fn get() -> Option<OsString> {
    FOUND.get().map(OsString::from).or_else(|| std::env::var_os("PATH"))
}

pub fn text() -> String {
    get().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn apply(command: &mut Command) {
    if let Some(path) = FOUND.get() {
        command.env("PATH", path);
    }
}

pub fn start(ctx: &eframe::egui::Context) {
    let terminal = std::env::var("TERM").is_ok_and(|term| !matches!(term.as_str(), "" | "linux" | "dumb"));
    if cfg!(windows) || cfg!(test) || terminal {
        return;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
        match read(&shell, LIMIT) {
            Some(path) => {
                let _ = FOUND.set(merge(&path, &std::env::var("PATH").unwrap_or_default()));
                ctx.request_repaint();
            }
            None => crate::output::log("Halo", format!("PATH could not be read from {shell}, so the one Halo was started with is used.")),
        }
    });
}

fn read(shell: &str, limit: Duration) -> Option<String> {
    let mut child = crate::terminal::hidden_command(shell)
        .args(["-lic", &format!("echo {MARK}; printenv PATH; echo {MARK}")])
        .current_dir(dirs::home_dir()?)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let (mut all, mut chunk) = (vec![], [0u8; 4096]);
        while let Ok(n @ 1..) = out.read(&mut chunk) {
            all.extend_from_slice(&chunk[..n]);
            if let Some(path) = parse(&String::from_utf8_lossy(&all)) {
                let _ = tx.send(path);
                return;
            }
        }
    });
    let path = rx.recv_timeout(limit).ok();
    let _ = child.kill();
    let _ = child.wait();
    path
}

fn parse(output: &str) -> Option<String> {
    let parts: Vec<&str> = output.split(MARK).map(str::trim).collect();
    let between = parts.get(1..parts.len().max(2) - 1)?;
    between.iter().find(|part| part.starts_with('/') && !part.contains('\n')).map(|part| part.to_string())
}

fn merge(login: &str, own: &str) -> String {
    let mut dirs: Vec<&str> = vec![];
    for dir in login.split(':').chain(own.split(':')).filter(|dir| !dir.is_empty()) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs.join(":")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_path_between_the_marks() {
        let good = format!("Welcome!\n/etc/motd\n{MARK}\n/opt/homebrew/bin:/usr/bin\n{MARK}\nbye\n");
        assert_eq!(parse(&good).as_deref(), Some("/opt/homebrew/bin:/usr/bin"));
        assert_eq!(parse(&good[..good.rfind(MARK).unwrap()]), None);
        assert_eq!((parse(""), parse("/usr/bin"), parse(&format!("{MARK}\n\n{MARK}\n"))), (None, None, None));
        assert_eq!(parse(&format!("echo {MARK}; printenv PATH; echo {MARK}\n{MARK}\n/bin\n{MARK}\n")).as_deref(), Some("/bin"));
        assert_eq!(merge("/a:/b", "/b::/c"), "/a:/b:/c");
    }

    #[test]
    fn asks_a_real_shell_and_gives_up_in_time() {
        if cfg!(windows) {
            return;
        }
        assert!(read("/bin/sh", Duration::from_secs(20)).unwrap().contains("/bin"));
        assert_eq!(read("/halo/no/such/shell", Duration::from_secs(1)), None);
    }
}
