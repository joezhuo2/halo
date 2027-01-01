use eframe::egui;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};

const REPO: &str = env!("CARGO_PKG_REPOSITORY");

fn asset_suffix() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("windows-x64.exe"),
        ("linux", "x86_64") => Some("linux-x64.tar.gz"),
        ("macos", "aarch64") => Some("macos-arm64.tar.gz"),
        ("macos", "x86_64") => Some("macos-x64.tar.gz"),
        _ => None,
    }
}

fn numbers(version: &str) -> Vec<u64> {
    let core = version.trim_start_matches('v').split(['-', '+']).next().unwrap_or_default();
    core.split('.').map(|part| part.parse().unwrap_or(0)).collect()
}

fn pick(release: &Value, current: &str, suffix: &str) -> Option<(String, String, String)> {
    let version = release["tag_name"].as_str()?.trim_start_matches('v');
    if numbers(version) <= numbers(current) {
        return None;
    }
    let named = |asset: &&Value| asset["name"].as_str().is_some_and(|name| name.ends_with(suffix));
    let asset = release["assets"].as_array()?.iter().find(named)?;
    let url = asset["browser_download_url"].as_str().filter(|url| url.starts_with(&format!("{REPO}/releases/download/")))?;
    let digest = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    Some((version.to_owned(), url.to_owned(), digest.to_lowercase()))
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new(program);
    command.args(args).env_remove("PSModulePath");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().map_err(|e| format!("{program}: {e}"))?;
    match output.status.success() {
        true => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
        false => Err(format!("{program}: {}", String::from_utf8_lossy(&output.stderr).trim())),
    }
}

fn sha256(file: &Path) -> Result<String, String> {
    let path = file.to_string_lossy();
    let out = match cfg!(windows) {
        true => run("certutil", &["-hashfile", &path, "SHA256"])?,
        false => run("shasum", &["-a", "256", &path]).or_else(|_| run("sha256sum", &[&path]))?,
    };
    let words = out.lines().map(|line| line.replace(' ', "")).chain(out.split_whitespace().map(str::to_owned));
    let hash = words.into_iter().find(|word| word.len() == 64 && word.chars().all(|c| c.is_ascii_hexdigit()));
    hash.map(|hash| hash.to_lowercase()).ok_or_else(|| "the checksum of the download could not be computed".to_owned())
}

fn signature(file: &Path) -> Result<(String, String), String> {
    let path = file.to_string_lossy().replace('\'', "''");
    let script = format!("$s = Get-AuthenticodeSignature -LiteralPath '{path}'; [string]$s.Status; [string]$s.SignerCertificate.Subject");
    let out = run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &script])?;
    let mut lines = out.lines().map(str::trim).filter(|line| !line.is_empty());
    let status = lines.next().ok_or("the signature could not be read")?;
    Ok((status.to_owned(), lines.next().unwrap_or_default().to_owned()))
}

fn same_publisher(running: (&str, &str), download: (&str, &str)) -> Result<(), String> {
    match (running, download) {
        (("Valid", _), (status, _)) if status != "Valid" => Err("the download does not have a valid signature".to_owned()),
        (("Valid", mine), (_, theirs)) if mine != theirs => Err(format!("the download is signed by {theirs}, not by {mine}")),
        _ => Ok(()),
    }
}

fn swap(exe: &Path, fresh: &Path) -> Result<(), String> {
    let olds: Vec<PathBuf> = ["old", "old1", "old2", "old3", "old4", "old5", "old6", "old7"].iter().map(|ext| exe.with_extension(ext)).collect();
    olds.iter().for_each(|old| drop(std::fs::remove_file(old)));
    let old = olds.iter().find(|old| !old.exists()).ok_or("older versions of the program are still running")?;
    std::fs::rename(exe, old).map_err(|e| e.to_string())?;
    std::fs::rename(fresh, exe).map_err(|e| {
        let _ = std::fs::rename(old, exe);
        e.to_string()
    })
}

// shortcut: curl, tar and the system hash tool do the network and archive work, upgrade to crates if a platform lacks them
fn install(exe: &Path, version: &str, url: &str, digest: &str) -> Result<(), String> {
    let dir = exe.parent().ok_or("the program has no folder")?;
    let part = |kind: &str| dir.join(format!(".halo-{version}.{kind}"));
    let (download, fresh, unpacked) = (part("download"), part("new"), part("unpacked"));
    let done = (|| {
        run("curl", &["-fsSL", "--max-time", "600", "-A", "halo-updater", "-o", &download.to_string_lossy(), url])?;
        if sha256(&download)? != digest {
            return Err("the download does not match the checksum of the release".to_owned());
        }
        if url.ends_with(".tar.gz") {
            std::fs::create_dir_all(&unpacked).map_err(|e| e.to_string())?;
            run("tar", &["-xzf", &download.to_string_lossy(), "-C", &unpacked.to_string_lossy()])?;
            std::fs::rename(unpacked.join("halo"), &fresh).map_err(|e| e.to_string())?;
        } else {
            std::fs::rename(&download, &fresh).map_err(|e| e.to_string())?;
        }
        if cfg!(windows) {
            let (running, fresh) = (signature(exe)?, signature(&fresh)?);
            same_publisher((&running.0, &running.1), (&fresh.0, &fresh.1))?;
        }
        swap(exe, &fresh)
    })();
    let _ = std::fs::remove_file(&download);
    let _ = std::fs::remove_file(&fresh);
    let _ = std::fs::remove_dir_all(&unpacked);
    done
}

static EXE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();

pub fn exe() -> std::io::Result<PathBuf> {
    let find = || std::env::current_exe().ok().map(|exe| if cfg!(target_os = "macos") { exe.canonicalize().unwrap_or(exe) } else { exe });
    EXE.get_or_init(find).clone().ok_or_else(|| std::io::Error::other("the program file could not be found"))
}

fn alone(config: &Path) -> Option<std::fs::File> {
    let _ = std::fs::create_dir_all(config);
    let lock = std::fs::File::create(config.join("update.lock")).ok()?;
    match lock.try_lock() {
        Err(std::fs::TryLockError::WouldBlock) => None,
        _ => Some(lock),
    }
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".halo-{}.write", std::process::id()));
    let made = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    made
}

fn put(exe: &Path, config: &Path, version: &str, install: impl FnOnce() -> Result<(), String>) -> Option<Result<String, String>> {
    let dir = exe.parent()?;
    if writable(dir) {
        return Some(install().map(|()| version.to_owned()));
    }
    let told = config.join("update-by-hand");
    if std::fs::read_to_string(&told).is_ok_and(|last| last == version) {
        return None;
    }
    let _ = std::fs::write(told, version);
    Some(Err(format!("it cannot write to {}. Download Halo {version} from {REPO}/releases/latest", dir.display())))
}

fn update() -> Option<Result<String, String>> {
    let suffix = asset_suffix()?;
    let exe = exe().ok()?;
    let config = crate::settings::dir();
    let _alone = alone(&config)?;
    let _ = std::fs::remove_file(exe.with_extension("old"));
    let api = REPO.replace("https://github.com/", "https://api.github.com/repos/") + "/releases/latest";
    let body = run("curl", &["-fsSL", "--max-time", "30", "-A", "halo-updater", "-H", "Accept: application/vnd.github+json", &api]).ok()?;
    let (version, url, digest) = pick(&serde_json::from_str(&body).ok()?, env!("CARGO_PKG_VERSION"), suffix)?;
    put(&exe, &config, &version, || install(&exe, &version, &url, &digest))
}

pub fn start(ctx: &egui::Context) -> Receiver<Result<String, String>> {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        if let Some(result) = update() {
            let _ = tx.send(result);
            ctx.request_repaint();
        }
    });
    rx
}

const CHANGELOG: &str = include_str!("../CHANGELOG.md");
static SINCE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

fn sections(changelog: &str, keep: impl Fn(&[u64]) -> bool) -> String {
    let (mut out, mut on) = (String::new(), false);
    for line in changelog.lines() {
        if let Some(rest) = line.strip_prefix("## [") {
            on = rest.split(']').next().is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()) && keep(&numbers(v)));
        } else if line.starts_with('[') && line.contains("]: ") {
            on = false;
        }
        if on {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn upgraded_from(file: &Path, current: &str) -> Option<String> {
    let last = std::fs::read_to_string(file).ok().map(|text| text.trim().to_owned());
    if last.as_deref() != Some(current) {
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(file, current);
    }
    last.filter(|last| numbers(last) < numbers(current))
}

pub fn upgraded() -> bool {
    std::env::var_os("HALO_COMMANDS").is_none()
        && upgraded_from(&crate::settings::dir().join("last-version"), env!("CARGO_PKG_VERSION")).is_some_and(|last| SINCE.set(last).is_ok())
}

pub fn release_notes() -> String {
    let current = numbers(env!("CARGO_PKG_VERSION"));
    let since = SINCE.get().map(|v| numbers(v));
    let text = sections(CHANGELOG, |v| v <= current.as_slice() && since.as_ref().map_or(v == current.as_slice(), |s| v > s.as_slice()));
    match text.is_empty() {
        true => format!("# Release Notes\n\nThere are no release notes for Halo {}.\n", env!("CARGO_PKG_VERSION")),
        false => format!("# Release Notes\n\n{text}"),
    }
}

pub fn detached(exe: &Path, args: &crate::cli::Args) -> Command {
    let mut command = Command::new(exe);
    command.env("HALO_ARGS", serde_json::to_string(args).unwrap_or_default());
    command.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x8 | 0x200);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command
}

pub fn restart(args: &crate::cli::Args) -> Result<(), String> {
    let mut command = detached(&exe().map_err(|e| e.to_string())?, args);
    command.env("HALO_RESTART", "1").stdin(std::process::Stdio::null());
    crate::cli::allow_foreground();
    command.spawn().map(drop).map_err(|e| e.to_string())
}

impl crate::app::Halo {
    pub(crate) fn restart_risks(&self) -> Vec<String> {
        let mut risks = vec![];
        let plural = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
        let dirty = self.editors.dirty_count();
        if dirty > 0 {
            let kept = self.settings.hot_exit && !crate::windows::secondary() && !self.editors.hex_dirty();
            risks.push(format!("{} with unsaved changes{}", plural(dirty, "file"), if kept { " (Hot Exit brings them back)" } else { "" }));
        }
        let ai = self.ai.running();
        if !ai.is_empty() {
            risks.push(format!("AI sessions: {}", ai.join(", ")));
        }
        let tasks = self.tasks.running_count();
        if tasks > 0 {
            risks.push(format!("{} running", plural(tasks, "task")));
        }
        if self.debug.active() {
            risks.push("The debug session".to_owned());
        }
        let busy = self.bottom.busy_terminals();
        if !busy.is_empty() {
            risks.push(format!("Terminals running a program: {}", busy.join(", ")));
        }
        risks
    }

    pub(crate) fn restart_to_update(&mut self, ctx: &egui::Context) {
        if self.updated.is_none() {
            return;
        }
        let risks = self.restart_risks();
        match risks.is_empty() {
            true => self.restart_now(None, ctx),
            false => self.restart = Some(risks),
        }
    }

    pub(crate) fn restart_dialog(&mut self, ctx: &egui::Context) {
        let (Some(risks), Some(version)) = (self.restart.clone(), self.updated.clone()) else { return };
        let unsaved = self.editors.any_dirty() && !(self.settings.hot_exit && !crate::windows::secondary() && !self.editors.hex_dirty());
        let mut choice = None;
        let modal = crate::ui::modal(ctx, "confirm_restart", crate::ui::Enter::Primary, |ui, keys| {
            crate::ui::outline(ui);
            ui.set_width(380.0);
            ui.heading(format!("Restart to update to {version}?"));
            ui.label("Restarting Halo stops:");
            for risk in &risks {
                ui.label(format!("  •  {risk}"));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if keys.primary(ui, if unsaved { "Save All and Restart" } else { "Restart" }, true) {
                    choice = Some(unsaved.then_some(true));
                }
                if unsaved && ui.button("Restart Without Saving").clicked() {
                    choice = Some(Some(false));
                }
                if ui.button("Cancel").clicked() {
                    self.restart = None;
                }
            });
        });
        if modal.should_close() {
            self.restart = None;
        }
        if let Some(save) = choice {
            self.restart = None;
            self.restart_now(save, ctx);
        }
    }

    fn restart_now(&mut self, save: Option<bool>, ctx: &egui::Context) {
        match save {
            Some(true) => {
                self.editors.exec(&crate::command::Command::SaveAll, &self.settings, ctx);
                self.saved_files(ctx);
            }
            Some(false) => self.editors.discard_all(),
            None => {}
        }
        if save != Some(false) && self.remote.pending() {
            return crate::ui::notify("Files are still being uploaded to the remote host, so Halo did not restart. Restart again when they are saved.".to_owned());
        }
        if save.is_some() && self.editors.any_dirty() {
            return crate::ui::notify("Some files could not be saved, so Halo did not restart.".to_owned());
        }
        self.save_session();
        if save.is_none() && self.editors.unbacked {
            return;
        }
        let secondary = crate::windows::secondary();
        let folder = self.session.folder.clone().filter(|_| secondary).map(|path| crate::cli::Target { path, ..Default::default() });
        let args = crate::cli::Args { new_window: secondary, paths: folder.into_iter().collect(), ..Default::default() };
        match restart(&args) {
            Ok(()) => {
                self.exiting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(error) => crate::ui::notify(format!("Halo could not restart: {error}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn picks_newer_releases_checks_hashes_and_swaps_files() {
        assert!(numbers("v0.10.0") > numbers("0.9.3") && numbers("1.0.0-beta") == numbers("1.0.0") && numbers("0.2") > numbers("0.1.9"));
        let asset = |name: &str, digest: &str| json!({"name": name, "browser_download_url": format!("{REPO}/releases/download/v0.2.0/{name}"), "digest": digest});
        let release = json!({"tag_name": "v0.2.0", "assets": [
            asset("halo-0.2.0-windows-x64-setup.exe", "sha256:AA"),
            asset("halo-0.2.0-windows-x64.exe", "sha256:BB"),
            {"name": "halo-0.2.0-linux-x64.tar.gz", "browser_download_url": "https://example.com/halo.tar.gz", "digest": "sha256:CC"},
        ]});
        let found = pick(&release, "0.1.1", "windows-x64.exe").unwrap();
        assert_eq!(found, ("0.2.0".to_owned(), format!("{REPO}/releases/download/v0.2.0/halo-0.2.0-windows-x64.exe"), "bb".to_owned()));
        assert_eq!(pick(&release, "0.2.0", "windows-x64.exe"), None);
        assert_eq!(pick(&release, "0.1.1", "linux-x64.tar.gz"), None);
        assert_eq!(pick(&release, "0.1.1", "macos-x64.tar.gz"), None);

        let dir = std::env::temp_dir().join(format!("halo-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, fresh) = (dir.join("halo.exe"), dir.join(".halo-0.2.0.new"));
        std::fs::write(&exe, "old").unwrap();
        std::fs::write(&fresh, "abc").unwrap();
        assert_eq!(sha256(&fresh).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        swap(&exe, &fresh).unwrap();
        assert_eq!((std::fs::read_to_string(&exe).unwrap().as_str(), std::fs::read_to_string(dir.join("halo.old")).unwrap().as_str()), ("abc", "old"));
        std::fs::remove_file(dir.join("halo.old")).unwrap();
        std::fs::create_dir(dir.join("halo.old")).unwrap();
        std::fs::create_dir(dir.join("halo.old1")).unwrap();
        std::fs::write(&fresh, "new").unwrap();
        swap(&exe, &fresh).unwrap();
        assert_eq!((std::fs::read_to_string(&exe).unwrap().as_str(), std::fs::read_to_string(dir.join("halo.old2")).unwrap().as_str()), ("new", "abc"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_program_path_stays_the_same_after_a_swap() {
        let dir = std::env::temp_dir().join(format!("halo-update-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (program, fresh) = (dir.join("halo"), dir.join("fresh"));
        std::fs::write(&program, "old").unwrap();
        std::fs::write(&fresh, "new").unwrap();
        assert_eq!(exe().unwrap(), std::env::current_exe().unwrap());
        swap(&program, &fresh).unwrap();
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
        assert_eq!(EXE.get().cloned().flatten(), Some(exe().unwrap()));
        assert!(swap(&program, &fresh).is_err());
        assert_eq!(std::fs::read_to_string(&program).unwrap(), "new");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_without_write_access_is_left_alone_and_reported_once_per_version() {
        let dir = std::env::temp_dir().join(format!("halo-update-locked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (config, program) = (dir.join("config"), dir.join("program"));
        std::fs::create_dir_all(&config).unwrap();
        std::fs::create_dir_all(&program).unwrap();
        let exe = program.join("halo.exe");
        std::fs::write(&exe, "old").unwrap();
        assert_eq!(put(&exe, &config, "9.0.0", || Ok(())), Some(Ok("9.0.0".to_owned())));
        assert_eq!(put(&exe, &config, "9.0.0", || Err("no".into())), Some(Err("no".to_owned())));
        assert_eq!(std::fs::read_dir(&program).unwrap().count(), 1);
        #[cfg(windows)]
        run("icacls", &[&program.to_string_lossy(), "/deny", "*S-1-1-0:(WD,AD)"]).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o555)).unwrap();
        let locked = |version: &str| put(&exe, &config, version, || panic!("nothing may be downloaded"));
        assert!(!writable(&program));
        assert!(locked("9.0.0").unwrap().unwrap_err().contains("Download Halo 9.0.0 from https://"));
        assert_eq!(locked("9.0.0"), None);
        assert!(locked("9.0.1").is_some());
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old");
        #[cfg(windows)]
        run("icacls", &[&program.to_string_lossy(), "/remove:d", "*S-1-1-0"]).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_one_of_two_updaters_swaps_the_program() {
        let dir = std::env::temp_dir().join(format!("halo-update-two-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("halo.exe");
        std::fs::write(&exe, "old").unwrap();
        let tried = std::sync::Barrier::new(2);
        let swapped: Vec<bool> = std::thread::scope(|scope| {
            let updaters: Vec<_> = ["one", "two"]
                .map(|name| {
                    let (dir, exe, tried) = (&dir, &exe, &tried);
                    scope.spawn(move || {
                        let lock = alone(&dir.join("config"));
                        tried.wait();
                        let fresh = dir.join(name);
                        std::fs::write(&fresh, name).unwrap();
                        lock.is_some() && put(exe, &dir.join("config"), "9.0.0", || swap(exe, &fresh)).is_some_and(|done| done.is_ok())
                    })
                })
                .into_iter()
                .collect();
            updaters.into_iter().map(|updater| updater.join().unwrap()).collect()
        });
        assert_eq!(swapped.iter().filter(|done| **done).count(), 1);
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), if swapped[0] { "one" } else { "two" });
        assert_eq!(std::fs::read_to_string(dir.join("halo.old")).unwrap(), "old");
        assert!(alone(&dir.join("config")).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn release_notes_pick_the_versions_newer_than_the_last_run() {
        let log = "# Changelog\n\n## [Unreleased]\n\n- soon\n\n## [0.10.0] - 2026-12-01\n\n- ten\n\n## [0.9.1] - 2026-11-30\n\n- nine one\n\n## [0.9.0] - 2026-11-29\n\n- nine\n\n[0.10.0]: https://example.com/a\n[0.9.0]: https://example.com/b\n";
        let since = |last: &str, current: &str| sections(log, |v| v <= numbers(current).as_slice() && v > numbers(last).as_slice());
        assert_eq!(since("0.9.0", "0.10.0"), "## [0.10.0] - 2026-12-01\n\n- ten\n\n## [0.9.1] - 2026-11-30\n\n- nine one\n\n");
        assert_eq!(since("0.9.1", "0.9.1"), "");
        assert!(since("0.1.0", "0.9.1").starts_with("## [0.9.1]") && since("0.1.0", "0.9.1").trim_end().ends_with("- nine"));
        assert_eq!(sections(log, |v| v == [0, 9, 0]), "## [0.9.0] - 2026-11-29\n\n- nine\n\n");
        assert!(release_notes().starts_with("# Release Notes"));
        assert!(CHANGELOG.contains(&format!("## [{}]", env!("CARGO_PKG_VERSION"))) == release_notes().contains(&format!("## [{}]", env!("CARGO_PKG_VERSION"))));

        let dir = std::env::temp_dir().join(format!("halo-last-version-{}", std::process::id()));
        let file = dir.join("last-version");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(upgraded_from(&file, "0.2.7"), None);
        assert_eq!(upgraded_from(&file, "0.2.7"), None);
        assert_eq!(upgraded_from(&file, "0.2.10"), Some("0.2.7".to_owned()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "0.2.10");
        assert_eq!(upgraded_from(&file, "0.2.9"), None);
        assert_eq!(upgraded_from(&file, "0.2.10"), Some("0.2.9".to_owned()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restart_needs_a_waiting_update_and_lists_what_it_would_stop() {
        let ctx = egui::Context::default();
        let mut app = crate::app::Halo::build(&ctx, crate::settings::Settings::default(), crate::settings::Session::default());
        app.restart_to_update(&ctx);
        assert!(app.restart.is_none() && !app.exiting);
        assert!(app.restart_risks().is_empty());
        app.editors.open_untitled("draft");
        app.editors.exec(&crate::command::Command::PasteText("more".into()), &app.settings, &ctx);
        app.settings.hot_exit = false;
        assert_eq!(app.restart_risks(), ["1 file with unsaved changes"]);
        app.settings.hot_exit = true;
        assert_eq!(app.restart_risks(), ["1 file with unsaved changes (Hot Exit brings them back)"]);
        app.updated = Some("9.9.9".into());
        app.restart_to_update(&ctx);
        assert!(app.restart.is_some() && !app.exiting);
    }

    #[test]
    fn a_signed_build_only_accepts_a_download_from_the_same_signer() {
        let me = "CN=Halo Publisher, O=Halo";
        assert_eq!(same_publisher(("NotSigned", ""), ("NotSigned", "")), Ok(()));
        assert_eq!(same_publisher(("NotSigned", ""), ("Valid", "CN=Someone")), Ok(()));
        assert_eq!(same_publisher(("HashMismatch", me), ("NotSigned", "")), Ok(()));
        assert_eq!(same_publisher(("Valid", me), ("Valid", me)), Ok(()));
        assert!(same_publisher(("Valid", me), ("NotSigned", "")).is_err());
        assert!(same_publisher(("Valid", me), ("HashMismatch", me)).is_err());
        assert!(same_publisher(("Valid", me), ("Valid", "CN=Someone Else")).unwrap_err().contains("CN=Someone Else"));
        #[cfg(windows)]
        assert_eq!(signature(&std::env::current_exe().unwrap()).unwrap(), ("NotSigned".to_owned(), String::new()));
    }
}
