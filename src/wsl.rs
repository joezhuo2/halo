use crate::command::Command;
use crate::theme::Theme;
use eframe::egui::{self, RichText, Ui};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

pub fn parse(path: &Path) -> Option<(String, String)> {
    let text = path.to_str()?;
    let lower = text.to_ascii_lowercase();
    let rest = [r"\\wsl.localhost\", r"\\wsl$\"].iter().find_map(|p| lower.starts_with(p).then(|| &text[p.len()..]))?;
    let (distro, tail) = rest.split_once('\\').unwrap_or((rest, ""));
    let linux = format!("/{}", tail.trim_end_matches('\\').replace('\\', "/"));
    (!distro.is_empty()).then(|| (distro.to_owned(), linux))
}

pub fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    match std::fs::File::create(path) {
        Ok(mut file) => file.write_all(bytes),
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
            let (tx, rx) = channel();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = tx.send(distros());
                ctx.request_repaint();
            });
            self.rx = Some(rx);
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
