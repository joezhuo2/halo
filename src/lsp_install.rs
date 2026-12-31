use crate::app::Halo;
use crate::command::Command;
use crate::lsp::Lsp;
use crate::settings::Settings;
use crate::ui::{self, Severity};
use eframe::egui;
use std::path::{Path, PathBuf};

const CLANGD_LINUX: &str = "if command -v apt-get >/dev/null; then sudo apt-get install -y clangd; \
elif command -v dnf >/dev/null; then sudo dnf install -y clang-tools-extra; \
elif command -v pacman >/dev/null; then sudo pacman -S --needed clang; \
elif command -v zypper >/dev/null; then sudo zypper install -y clang-tools; \
else echo 'No known package manager was found. See https://clangd.llvm.org/installation'; exit 1; fi";
const WEB_SERVERS: &str = "npm install -g vscode-langservers-extracted";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Os {
    Windows,
    Mac,
    Linux,
}

impl Os {
    fn here() -> Self {
        match () {
            _ if cfg!(windows) => Self::Windows,
            _ if cfg!(target_os = "macos") => Self::Mac,
            _ => Self::Linux,
        }
    }

    fn of(folder: Option<&Path>) -> Self {
        if folder.and_then(crate::wsl::parse).is_some() { Self::Linux } else { Self::here() }
    }
}

struct Server {
    program: &'static str,
    languages: &'static str,
    windows: &'static str,
    mac: &'static str,
    linux: &'static str,
    page: &'static str,
}

const fn same(program: &'static str, languages: &'static str, line: &'static str, page: &'static str) -> Server {
    Server { program, languages, windows: line, mac: line, linux: line, page }
}

const SERVERS: [Server; 12] = [
    same("rust-analyzer", "Rust", "rustup component add rust-analyzer", "https://rust-analyzer.github.io/book/installation.html"),
    same("pyright-langserver", "Python", "npm install -g pyright", "https://microsoft.github.io/pyright/#/installation"),
    same("typescript-language-server", "TypeScript and JavaScript", "npm install -g typescript-language-server typescript@6", "https://github.com/typescript-language-server/typescript-language-server#installing"),
    same("gopls", "Go", "go install golang.org/x/tools/gopls@latest", "https://go.dev/gopls/#installation"),
    Server { program: "clangd", languages: "C, C++ and CUDA", windows: "winget install --exact --id LLVM.clangd", mac: "", linux: CLANGD_LINUX, page: "https://clangd.llvm.org/installation" },
    same("csharp-ls", "C#", "dotnet tool install --global csharp-ls", "https://github.com/razzmatazz/csharp-language-server#quick-start"),
    Server { program: "jdtls", languages: "Java", windows: "", mac: "brew install jdtls", linux: "", page: "https://github.com/eclipse-jdtls/eclipse.jdt.ls#installation" },
    Server { program: "lua-language-server", languages: "Lua", windows: "winget install --exact --id LuaLS.lua-language-server", mac: "brew install lua-language-server", linux: "", page: "https://luals.github.io/#install" },
    Server { program: "zls", languages: "Zig", windows: "winget install --exact --id zigtools.zls", mac: "brew install zls", linux: "", page: "https://zigtools.org/zls/install/" },
    same("vscode-json-language-server", "JSON", WEB_SERVERS, "https://github.com/hrsh7th/vscode-langservers-extracted#install"),
    same("vscode-html-language-server", "HTML", WEB_SERVERS, "https://github.com/hrsh7th/vscode-langservers-extracted#install"),
    same("vscode-css-language-server", "CSS", WEB_SERVERS, "https://github.com/hrsh7th/vscode-langservers-extracted#install"),
];

#[derive(Debug, PartialEq)]
enum Plan {
    Run(&'static str),
    Page(&'static str),
}

fn server(program: &str) -> Option<&'static Server> {
    SERVERS.iter().find(|s| s.program == program)
}

fn plan(server: &Server, os: Os, has: impl Fn(&str) -> bool) -> Plan {
    let line = match os {
        Os::Windows => server.windows,
        Os::Mac => server.mac,
        Os::Linux => server.linux,
    };
    let tool = line.split(' ').next().unwrap_or_default();
    if line.is_empty() || (tool != "if" && !has(tool)) { Plan::Page(server.page) } else { Plan::Run(line) }
}

fn plan_in(server: &Server, folder: Option<&Path>) -> Plan {
    let wsl = folder.and_then(crate::wsl::parse).is_some();
    let alias = |tool: &str| dirs::data_local_dir().is_some_and(|d| d.join("Microsoft").join("WindowsApps").join(format!("{tool}.exe")).symlink_metadata().is_ok());
    plan(server, Os::of(folder), |tool| wsl || locate(tool).is_some() || (cfg!(windows) && alias(tool)))
}

fn launch(line: &str, folder: Option<&Path>) -> (String, Vec<String>) {
    let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    match folder.filter(|f| crate::wsl::parse(f).is_some()) {
        Some(folder) => crate::wsl::wrap(Some(folder), "sh", &words(&["-lc", crate::lsp::LINUX_PATH_ONLY, "sh", "-c", line])),
        None if cfg!(windows) => ("cmd.exe".into(), words(&["/c", line])),
        None => ("bash".into(), words(&["-lc", line])),
    }
}

pub fn locate(name: &str) -> Option<PathBuf> {
    let found = crate::lsp::find_program(name);
    if found.is_some() || name.contains(['/', '\\']) {
        return found;
    }
    let home = dirs::home_dir()?;
    let mut folders = vec![home.join(".cargo").join("bin"), home.join("go").join("bin"), home.join(".dotnet").join("tools"), home.join(".local").join("bin")];
    match cfg!(windows) {
        true => {
            folders.extend(dirs::config_dir().map(|d| d.join("npm")));
            folders.extend(dirs::data_local_dir().map(|d| d.join("Microsoft").join("WinGet").join("Links")));
        }
        false => folders.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from)),
    }
    let endings: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    folders.iter().find_map(|dir| endings.iter().map(|e| dir.join(format!("{name}{e}"))).find(|p| p.is_file()))
}

type Offer = (String, Vec<(String, Command)>);

fn offer(program: &str, folder: Option<&Path>, settings: &Settings) -> Option<Offer> {
    let server = server(program).filter(|s| settings.offer_language_servers && !settings.declined_servers.iter().any(|d| d == s.program))?;
    let place = folder.and_then(crate::wsl::parse).map(|(distro, _)| format!(" in {distro}")).unwrap_or_default();
    let button = if matches!(plan_in(server, folder), Plan::Run(_)) { "Install" } else { "Open Install Page" };
    let text = format!("{program}, the language server for {}, is not installed{place}. It adds completion, errors and navigation.", server.languages);
    let install = Command::InstallServer(program.to_owned(), folder.map(Path::to_path_buf));
    Some((text, vec![(button.into(), install), ("Do Not Ask Again".into(), Command::DeclineServer(program.to_owned()))]))
}

fn next(lsp: &mut Lsp, front: &Path) -> Option<(String, Option<PathBuf>)> {
    let distro = |path: &Path| crate::wsl::parse(path).map(|w| w.0);
    let program = lsp.program_for(front)?;
    let at = lsp.missing.iter().position(|m| m.0 == program && m.1.as_deref().and_then(distro) == distro(front))?;
    Some(lsp.missing.remove(at))
}

pub fn offer_missing(lsp: &mut Lsp, settings: &Settings, front: &Path) {
    if lsp.offered.is_some_and(crate::notifications::toasting) {
        return;
    }
    if let Some((program, folder)) = next(lsp, front)
        && let Some((text, actions)) = offer(&program, folder.as_deref(), settings)
    {
        lsp.offered = Some(crate::notifications::push(Severity::Warning, text, actions));
    }
}

impl Halo {
    pub(crate) fn install_exec(&mut self, cmd: &Command, ctx: &egui::Context) {
        match cmd {
            Command::InstallLanguageServer => {
                let folder = self.active_root().filter(|f| crate::wsl::parse(f).is_some());
                let choice = |s: &Server| (s.program.to_owned(), s.languages.to_owned(), Command::InstallServer(s.program.to_owned(), folder.clone()));
                self.search.pick("Select a language server to install", SERVERS.iter().map(choice).collect());
            }
            Command::DeclineServer(program) if !self.settings.declined_servers.contains(program) => {
                self.settings.declined_servers.push(program.clone());
                self.settings.save();
            }
            Command::InstallServer(program, folder) => self.install_server(program, folder.as_deref(), ctx),
            _ => {}
        }
    }

    fn install_server(&mut self, program: &str, folder: Option<&Path>, ctx: &egui::Context) {
        let Some(server) = server(program) else { return };
        if let Some(id) = self.editors.lsp.installing.iter().find(|i| i.1 == program).map(|i| i.0) {
            self.session.panel = true;
            return self.bottom.reveal_task(id);
        }
        let line = match plan_in(server, folder) {
            Plan::Page(page) => return ui::open_url(page),
            Plan::Run(line) => line,
        };
        let (exe, args) = launch(line, folder);
        let args = if exe == "wsl.exe" { crate::docker::native(args) } else { args };
        match self.bottom.run_task(&format!("Install {program}"), (exe.as_str(), args.as_slice()), &Default::default(), folder.filter(|f| crate::wsl::parse(f).is_none()), true, ctx) {
            Ok(id) => {
                self.session.panel = true;
                self.editors.lsp.installing.push((id, program.to_owned()));
            }
            Err(error) => ui::notify_error(error),
        }
    }

    pub(crate) fn installs_frame(&mut self) {
        for (id, program) in std::mem::take(&mut self.editors.lsp.installing) {
            let code = match self.bottom.task_pane(id) {
                Some(pane) if pane.is_alive() => {
                    self.editors.lsp.installing.push((id, program));
                    continue;
                }
                Some(pane) => pane.exit_code(),
                None => continue,
            };
            self.bottom.finish_task(id, &format!("Install {program}"), code);
            match code {
                Some(0) => self.editors.lsp.installed(&program),
                _ => ui::notify_error(format!("{program} was not installed. The terminal shows why.")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_default_server_can_be_offered_on_every_system() {
        for command in Settings::default().servers.values() {
            let program = command.split(' ').next().unwrap();
            let server = server(program).unwrap_or_else(|| panic!("{program} has no install entry"));
            for os in [Os::Windows, Os::Mac, Os::Linux] {
                assert_ne!(plan(server, os, |_| true), Plan::Run(""), "{program}");
            }
            assert!(server.page.starts_with("https://"));
        }
    }

    #[test]
    fn picks_the_command_of_the_system_or_the_install_page() {
        let clangd = server("clangd").unwrap();
        assert_eq!(plan(clangd, Os::Windows, |tool| tool == "winget"), Plan::Run("winget install --exact --id LLVM.clangd"));
        assert_eq!(plan(clangd, Os::Mac, |_| true), Plan::Page("https://clangd.llvm.org/installation"));
        assert_eq!(plan(clangd, Os::Linux, |_| false), Plan::Run(CLANGD_LINUX));
        let pyright = server("pyright-langserver").unwrap();
        assert_eq!(plan(pyright, Os::Windows, |_| true), Plan::Run("npm install -g pyright"));
        assert!(matches!(plan(pyright, Os::Windows, |_| false), Plan::Page(_)), "without npm the command cannot work");
        assert!(server("my-own-server").is_none());
        let Plan::Run(line) = plan(server("typescript-language-server").unwrap(), Os::Linux, |_| true) else { panic!("npm installs it") };
        assert!(line.ends_with(" typescript@6"), "typescript 7 has no tsserver.js");
    }

    #[test]
    fn a_wsl_folder_installs_inside_its_distro() {
        let folder = Path::new(r"\\wsl.localhost\Ubuntu\home\joe");
        assert_eq!(Os::of(Some(folder)), Os::Linux);
        let (program, args) = launch("npm install -g pyright", Some(folder));
        assert_eq!(program, "wsl.exe");
        assert_eq!(args[..6], ["-d", "Ubuntu", "--cd", "/home/joe", "-e", "sh"]);
        assert_eq!(args.last().unwrap(), "npm install -g pyright");
    }

    #[test]
    fn only_the_server_of_the_file_in_front_is_offered() {
        let mut lsp = Lsp::default();
        lsp.configure(&Settings::default(), None);
        let ubuntu = PathBuf::from(r"\\wsl.localhost\Ubuntu");
        lsp.missing = vec![("gopls".into(), None), ("clangd".into(), Some(ubuntu.clone())), ("clangd".into(), None)];
        assert_eq!(next(&mut lsp, Path::new("notes.txt")), None);
        assert_eq!(next(&mut lsp, Path::new("a.cpp")), Some(("clangd".into(), None)));
        assert_eq!(next(&mut lsp, Path::new("b.cpp")), None);
        assert_eq!(next(&mut lsp, Path::new(r"\\wsl.localhost\Ubuntu\a.cpp")), Some(("clangd".into(), Some(ubuntu))));
        assert_eq!(lsp.missing, [("gopls".to_owned(), None)], "the others wait until their file is in front");
    }

    #[test]
    fn declined_servers_and_the_setting_stop_the_offer() {
        let mut settings = Settings::default();
        let folder = Path::new(r"\\wsl.localhost\Ubuntu\home\joe");
        let (text, actions) = offer("clangd", Some(folder), &settings).unwrap();
        assert!(text.contains("C++") && text.contains("in Ubuntu"));
        assert_eq!(actions[0], ("Install".into(), Command::InstallServer("clangd".into(), Some(folder.into()))));
        assert_eq!(actions[1].1, Command::DeclineServer("clangd".into()));
        settings.declined_servers = vec!["clangd".into()];
        assert!(offer("clangd", Some(folder), &settings).is_none());
        assert!(offer("gopls", None, &settings).is_some());
        settings.offer_language_servers = false;
        assert!(offer("gopls", None, &settings).is_none());
    }
}
