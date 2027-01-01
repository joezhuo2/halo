use crate::command::Command;
use crate::theme::Theme;
use crate::util::background;
use eframe::egui::{self, RichText, Ui};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

pub fn parse(path: &Path) -> Option<(String, String)> {
    let text = path.to_str()?;
    let lower = text.to_ascii_lowercase();
    let rest = [r"\\wsl.localhost\", r"\\wsl$\"].iter().find_map(|p| lower.starts_with(p).then(|| &text[p.len()..]))?;
    let (distro, tail) = rest.split_once('\\').unwrap_or((rest, ""));
    let linux = format!("/{}", tail.trim_end_matches('\\').replace('\\', "/"));
    (!distro.is_empty()).then(|| (distro.to_owned(), linux))
}

pub fn network(path: &Path) -> bool {
    let text = path.to_string_lossy().replace('/', r"\");
    let text = match [r"\\?\", r"\\.\", r"\??\"].iter().find_map(|device| text.strip_prefix(device)) {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') || rest.starts_with("Volume{") => return false,
        Some(rest) => match rest.get(..4) {
            Some(unc) if unc.eq_ignore_ascii_case(r"UNC\") => format!(r"\\{}", &rest[4..]),
            _ => return cfg!(windows),
        },
        None => text,
    };
    cfg!(windows) && text.starts_with(r"\\") && parse(Path::new(&text)).is_none()
}

pub fn reachable(dir: &Path, near: Option<&Path>) -> bool {
    (!network(dir) || near.is_some_and(|n| n.components().next() == dir.components().next())) && dir.is_dir()
}

pub fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    write_over(path, bytes, |file, bytes| file.write_all(bytes))
}

fn write_over(path: &Path, bytes: &[u8], write: impl Fn(&mut std::fs::File, &[u8]) -> std::io::Result<()>) -> std::io::Result<()> {
    use std::io::{Error, ErrorKind};
    let old = std::fs::read(path);
    match std::fs::File::create(path) {
        Ok(mut file) => {
            let Err(error) = write(&mut file, bytes) else { return Ok(()) };
            drop(file);
            let restored = match &old {
                Ok(old) => std::fs::File::create(path).and_then(|mut file| write(&mut file, old)).is_ok(),
                Err(e) => e.kind() == ErrorKind::NotFound && std::fs::remove_file(path).is_ok(),
            };
            Err(if restored { error } else { Error::new(error.kind(), format!("{error}. The file on disk may be incomplete, so keep this tab open and save it somewhere else.")) })
        }
        #[cfg(windows)]
        Err(error) if error.raw_os_error() == Some(1224) => {
            let Some((distro, linux)) = parse(&crate::app::strip_unc(path.to_owned())) else { return Err(error) };
            write_mapped(&distro, &linux, bytes)
        }
        Err(error) => Err(error),
    }
}

#[cfg(windows)]
fn write_mapped(distro: &str, path: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::{Error, Write};
    use std::process::Stdio;
    let script = r#"set -eu
stage=$(mktemp)
trap 'rm -f -- "$stage"' EXIT
cat > "$stage"
test "$(wc -c < "$stage")" -eq "$2"
dd if="$stage" of="$1" bs=65536 conv=notrunc status=none
truncate -s "$2" -- "$1""#;
    let mut child = crate::terminal::hidden_command("wsl.exe")
        .args(["-d", distro, "-e", "sh", "-c", script, "halo-save", path, &bytes.len().to_string()])
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    let written = child.stdin.take().expect("piped stdin").write_all(bytes);
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(Error::other(format!("WSL save failed ({}): {}", output.status, String::from_utf8_lossy(&output.stderr).trim())));
    }
    written
}

pub fn to_windows(distro: &str, linux: &str) -> PathBuf {
    PathBuf::from(format!(r"\\wsl.localhost\{distro}{}", linux.trim_end_matches('/').replace('/', "\\")))
}

pub fn shell_path(path: &Path) -> String {
    parse(path).map_or_else(|| path.to_string_lossy().into_owned(), |(_, linux)| linux)
}

pub fn local(dir: &Path, shell_path: &str) -> PathBuf {
    match parse(dir) {
        Some((distro, _)) => {
            let text = dir.to_string_lossy();
            let host = text[2..].split('\\').next().unwrap_or_default();
            PathBuf::from(format!(r"\\{host}\{distro}{}", shell_path.trim_end_matches('/').replace('/', "\\")))
        }
        None => PathBuf::from(shell_path),
    }
}

pub fn wrap(dir: Option<&Path>, program: &str, args: &[String]) -> (String, Vec<String>) {
    let Some((distro, linux)) = dir.and_then(parse) else { return (program.to_owned(), args.to_vec()) };
    let head = ["-d", &distro, "--cd", &linux, "-e", program].map(str::to_owned);
    ("wsl.exe".to_owned(), head.into_iter().chain(args.iter().cloned()).collect())
}

#[cfg(windows)]
pub mod pool {
    use crate::util::shell_quote;
    use std::io::{BufRead, BufReader, Error, Result, Write};
    use std::os::windows::process::ExitStatusExt;
    use std::path::Path;
    use std::process::{Child, ChildStdin, ExitStatus, Output, Stdio};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    const LIMIT: usize = 3;
    const LOOP: &str = r#"t=$(mktemp -d) || exit 1
trap 'rm -rf "$t"' EXIT
export GIT_TERMINAL_PROMPT=0 SSH_ASKPASS_REQUIRE=force
while IFS= read -r line; do
eval "$line" >"$t/o" 2>"$t/e" </dev/null
c=$?
echo "$c" $(wc -c <"$t/o") $(wc -c <"$t/e")
cat "$t/o" "$t/e"
done"#;

    struct Shell {
        distro: String,
        child: Child,
        stdin: ChildStdin,
        replies: Receiver<Result<Output>>,
    }

    #[derive(Default)]
    struct Pool {
        idle: Vec<Shell>,
        live: usize,
    }

    static POOL: Mutex<Pool> = Mutex::new(Pool { idle: vec![], live: 0 });
    static FREED: Condvar = Condvar::new();

    impl Drop for Shell {
        fn drop(&mut self) {
            let _ = self.child.kill();
            POOL.lock().unwrap().live -= 1;
            FREED.notify_one();
        }
    }

    fn reply(out: &mut impl BufRead) -> Result<Output> {
        let mut head = String::new();
        out.read_line(&mut head)?;
        let parts: Vec<usize> = head.split_whitespace().filter_map(|p| p.parse().ok()).collect();
        let [code, stdout, stderr] = parts[..] else { return Err(Error::other("the WSL shell stopped")) };
        let (mut stdout, mut stderr) = (vec![0; stdout], vec![0; stderr]);
        out.read_exact(&mut stdout)?;
        out.read_exact(&mut stderr)?;
        Ok(Output { status: ExitStatus::from_raw(code as u32), stdout, stderr })
    }

    fn spawn(distro: &str) -> Result<Shell> {
        let mut child = crate::terminal::hidden_command("wsl.exe")
            .args(["-d", distro, "-e", "sh", "-c", LOOP])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let (stdin, stdout) = (child.stdin.take().expect("piped stdin"), child.stdout.take().expect("piped stdout"));
        let (tx, replies) = channel();
        std::thread::spawn(move || {
            let mut out = BufReader::new(stdout);
            loop {
                let reply = reply(&mut out);
                let failed = reply.is_err();
                if tx.send(reply).is_err() || failed {
                    return;
                }
            }
        });
        Ok(Shell { distro: distro.to_owned(), child, stdin, replies })
    }

    fn take(distro: &str, wait: bool) -> Option<Shell> {
        let mut dropped = vec![];
        let mut pool = POOL.lock().unwrap();
        loop {
            while let Some(at) = pool.idle.iter().position(|s| s.distro == distro) {
                let mut shell = pool.idle.swap_remove(at);
                if matches!(shell.child.try_wait(), Ok(None)) {
                    drop(pool);
                    return Some(shell);
                }
                dropped.push(shell);
            }
            if pool.live < LIMIT + dropped.len() {
                pool.live += 1;
                drop(pool);
                drop(dropped);
                return spawn(distro).inspect_err(|_| POOL.lock().unwrap().live -= 1).ok();
            }
            if let Some(shell) = pool.idle.pop() {
                dropped.push(shell);
            } else if wait {
                pool = FREED.wait(pool).unwrap();
            } else {
                drop(pool);
                return None;
            }
        }
    }

    pub fn run(dir: &Path, program: &str, args: &[String], limit: Option<Duration>) -> Option<Result<Option<Output>>> {
        let (distro, linux) = super::parse(dir)?;
        let words: Vec<String> = std::iter::once(program).chain(args.iter().map(String::as_str)).map(shell_quote).collect();
        let line = format!("(cd {} && exec {})\n", shell_quote(&linux), words.join(" "));
        if line.matches('\n').count() > 1 {
            return None;
        }
        let mut shell = take(&distro, limit.is_some())?;
        shell.stdin.write_all(line.as_bytes()).ok()?;
        let reply = match limit {
            Some(limit) => shell.replies.recv_timeout(limit),
            None => shell.replies.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match reply {
            Ok(Ok(output)) => {
                POOL.lock().unwrap().idle.push(shell);
                FREED.notify_one();
                Some(Ok(Some(output)))
            }
            Err(RecvTimeoutError::Timeout) => Some(Ok(None)),
            _ if limit.is_some() => None,
            _ => Some(Err(Error::other("WSL stopped while the command was running"))),
        }
    }
}

pub fn mount(distro: &str, path: &Path) -> Option<PathBuf> {
    let (drive, rest) = path.to_str()?.split_once(":\\")?;
    (drive.len() == 1).then(|| to_windows(distro, &format!("/mnt/{}/{}", drive.to_lowercase(), rest.replace('\\', "/"))))
}

pub fn unmount(path: &Path) -> Option<PathBuf> {
    let (_, linux) = parse(path)?;
    let rest = linux.strip_prefix("/mnt/")?;
    let (drive, tail) = rest.split_once('/').unwrap_or((rest, ""));
    (drive.len() == 1).then(|| PathBuf::from(format!("{}:\\{}", drive.to_uppercase(), tail.replace('/', "\\"))))
}

fn decode(bytes: &[u8]) -> Vec<String> {
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
    let text = String::from_utf16_lossy(&units);
    text.lines().map(|l| l.trim().trim_start_matches('\u{feff}').to_owned()).filter(|l| !l.is_empty()).collect()
}

fn distros() -> Vec<String> {
    let output = crate::terminal::hidden_command("wsl.exe").args(["-l", "-q"]).output();
    output.map(|o| decode(&o.stdout)).unwrap_or_default()
}

#[derive(Default)]
pub struct Wsl {
    distros: Option<Vec<String>>,
    rx: Option<Receiver<Vec<String>>>,
}

impl Wsl {
    pub fn menu(&mut self, ui: &mut Ui, folder: Option<&Path>, cmds: &mut Vec<Command>) {
        crate::ui::menu_pad(ui);
        if let Some(list) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.distros = Some(list);
            self.rx = None;
        }
        if self.distros.is_none() && self.rx.is_none() {
            self.rx = Some(background(ui.ctx(), distros));
        }
        ui.set_min_width(260.0);
        ui.label(RichText::new("WSL").size(crate::ui::SMALL).weak());
        let mut pick = None;
        if let Some(windows) = folder.and_then(unmount)
            && ui.button("Reopen Folder in Windows").clicked()
        {
            pick = Some(Command::OpenPath(windows));
        }
        match &self.distros {
            None => {
                let theme = if ui.visuals().dark_mode { Theme::dark() } else { Theme::light() };
                let rows = ui.scope(|ui| crate::ui::skeleton(ui, &theme, 3)).response;
                rows.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, ui.is_enabled(), "Loading WSL distributions"));
            }
            Some(list) if list.is_empty() => {
                ui.label("No WSL distributions are installed.");
            }
            Some(list) => {
                for distro in list {
                    let mounted = folder.filter(|f| parse(f).is_none()).and_then(|f| mount(distro, f));
                    if let Some(path) = mounted
                        && ui.button(format!("Reopen Folder in {distro}")).clicked()
                    {
                        pick = Some(Command::OpenPath(path));
                    }
                    if ui.button(format!("Open Folder in {distro}...")).clicked() {
                        pick = Some(Command::OpenFolderIn(to_windows(distro, "/home")));
                    }
                }
            }
        }
        ui.separator();
        if ui.button("Refresh").clicked() {
            self.distros = None;
        }
        if let Some(command) = pick {
            cmds.push(command);
            ui.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_puts_the_old_bytes_back() {
        use std::io::{Error, Write};
        let dir = std::env::temp_dir().join(format!("halo-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, fresh) = (dir.join("a.txt"), dir.join("b.txt"));
        write_file(&file, b"old text").unwrap();
        let full = |file: &mut std::fs::File, bytes: &[u8]| match bytes.starts_with(b"new") {
            true => file.write_all(&bytes[..3]).and(Err(Error::other("disk full"))),
            false => file.write_all(bytes),
        };
        assert_eq!(write_over(&file, b"new text", full).unwrap_err().to_string(), "disk full");
        assert_eq!(std::fs::read(&file).unwrap(), b"old text");
        assert_eq!(write_over(&fresh, b"new text", full).unwrap_err().to_string(), "disk full");
        assert!(!fresh.exists());
        let gone = |_: &mut std::fs::File, _: &[u8]| Err(Error::other("share lost"));
        assert!(write_over(&file, b"new text", gone).unwrap_err().to_string().contains("incomplete"));
        write_file(&file, b"new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn a_path_printed_in_a_terminal_never_reaches_another_computer() {
        for path in [r"\\10.0.0.1\share\a.txt", "//10.0.0.1/share/a.txt", r"\\?\UNC\10.0.0.1\share\a.txt", r"\\.\UNC\10.0.0.1\share\a.txt", r"\??\UNC\10.0.0.1\share\a.txt", "/??/unc/10.0.0.1/share/a.txt", r"\\?\Global\UNC\10.0.0.1\share\a.txt", r"\\?\GLOBALROOT\Device\Mup\10.0.0.1\share\a.txt", r"\\.\pipe\x"] {
            assert!(network(Path::new(path)), "{path}");
        }
        for path in [r"C:\a.txt", r"\\?\C:\a.txt", r"\\wsl.localhost\Ubuntu\home\a.txt", r"\\?\UNC\wsl.localhost\Ubuntu\a.txt", r"\??\C:\a.txt", r"\??\UNC\wsl$\Ubuntu\a.txt", r"\a.txt", "a.txt"] {
            assert!(!network(Path::new(path)), "{path}");
        }
        let (share, temp) = (Path::new(r"\\192.0.2.1\share\a"), std::env::temp_dir());
        assert!(!reachable(share, None) && !reachable(share, Some(&temp)) && reachable(&temp, None));
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "requires a running WSL distribution"]
    fn runs_commands_in_pooled_shells() {
        use std::time::{Duration, Instant};
        let dir = to_windows("Ubuntu-24.04", "/tmp");
        let run = |program: &str, args: &[&str], limit| pool::run(&dir, program, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), limit);
        let second = Some(Duration::from_secs(10));
        let odd = "it's \"$HOME\" `x` \\ é";
        let out = run("printf", &["%s\\0%s", odd, "b"], second).unwrap().unwrap().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), format!("{odd}\0b"));
        let started = Instant::now();
        let failed = run("sh", &["-c", "pwd; echo oops >&2; exit 3"], second).unwrap().unwrap().unwrap();
        assert!(started.elapsed() < Duration::from_millis(150), "{:?}", started.elapsed());
        assert_eq!((failed.status.code(), &failed.stdout[..], &failed.stderr[..]), (Some(3), &b"/tmp\n"[..], &b"oops\n"[..]));
        assert!(run("sleep", &["5"], Some(Duration::from_millis(200))).unwrap().unwrap().is_none());
        std::thread::scope(|s| {
            for n in 0..12 {
                s.spawn(move || {
                    let out = pool::run(&to_windows("Ubuntu-24.04", "/tmp"), "echo", &[n.to_string()], second).unwrap().unwrap().unwrap();
                    assert_eq!(out.stdout, format!("{n}\n").into_bytes());
                });
            }
        });
        assert!(run("echo", &["two\nlines"], second).is_none());
    }

    #[test]
    #[cfg(windows)]
    #[ignore = "requires a running WSL distribution"]
    fn saves_through_a_live_windows_mapping_on_wsl() {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateFileMappingW(file: RawHandle, attrs: *const std::ffi::c_void, protect: u32, high: u32, low: u32, name: *const u16) -> RawHandle;
        }
        let out = crate::terminal::hidden_command("wsl.exe").args(["-e", "sh", "-c", r#"printf '%s\n' "$WSL_DISTRO_NAME"; mktemp -d /tmp/halo-save.XXXXXXXX"#]).output().unwrap();
        assert!(out.status.success());
        let info = String::from_utf8(out.stdout).unwrap();
        let mut lines = info.lines();
        let dir = to_windows(lines.next().unwrap(), lines.next().unwrap());
        let path = dir.join("sample '$HOME' file.cu");
        std::fs::write(&path, b"original contents").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let handle = unsafe { CreateFileMappingW(file.as_raw_handle(), std::ptr::null(), 2, 0, 0, std::ptr::null()) };
        assert!(!handle.is_null());
        let section = unsafe { OwnedHandle::from_raw_handle(handle) };
        assert_eq!(std::fs::File::create(&path).unwrap_err().raw_os_error(), Some(1224));
        for bytes in [b"short".as_slice(), b"a longer value with \xff and \x00", b""] {
            write_file(&path, bytes).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        drop((section, file));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn maps_paths_and_wraps_commands() {
        let unc = Path::new(r"\\wsl.localhost\Ubuntu\home\joe\proj");
        assert_eq!(parse(unc), Some(("Ubuntu".into(), "/home/joe/proj".into())));
        assert_eq!(parse(Path::new(r"\\WSL$\Debian\")), Some(("Debian".into(), "/".into())));
        assert_eq!(parse(Path::new(r"C:\Users\joe")), None);
        assert_eq!(to_windows("Ubuntu", "/home/joe/proj"), unc);
        assert_eq!(shell_path(&unc.join("src").join("a.rs")), "/home/joe/proj/src/a.rs");
        assert_eq!(shell_path(Path::new(r"C:\a b\c.py")), r"C:\a b\c.py");
        assert_eq!(local(unc, "/srv/x"), Path::new(r"\\wsl.localhost\Ubuntu\srv\x"));
        assert_eq!(local(Path::new(r"\\wsl$\Ubuntu\home\joe"), "/home/joe/proj/"), Path::new(r"\\wsl$\Ubuntu\home\joe\proj"));
        assert_eq!(local(Path::new(r"\\WSL$\Ubuntu"), "/"), Path::new(r"\\WSL$\Ubuntu"));
        assert_eq!(local(Path::new(r"C:\x"), "C:/x/y"), Path::new("C:/x/y"));

        let args = ["status".to_owned()];
        let wrapped = wrap(Some(unc), "git", &args);
        assert_eq!(wrapped.0, "wsl.exe");
        assert_eq!(wrapped.1, ["-d", "Ubuntu", "--cd", "/home/joe/proj", "-e", "git", "status"]);
        assert_eq!(wrap(Some(Path::new(r"C:\x")), "git", &args), ("git".to_owned(), args.to_vec()));

        let mounted = mount("Ubuntu", Path::new(r"C:\Users\joe\proj")).unwrap();
        assert_eq!(mounted, Path::new(r"\\wsl.localhost\Ubuntu\mnt\c\Users\joe\proj"));
        assert_eq!(unmount(&mounted), Some(PathBuf::from(r"C:\Users\joe\proj")));
        assert_eq!(unmount(unc), None);

        let utf16: Vec<u8> = "Ubuntu-24.04\r\n\r\nDebian\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(&utf16), ["Ubuntu-24.04", "Debian"]);
    }
}
