use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shell {
    Posix,
    PowerShell,
    Cmd,
}

impl Shell {
    pub fn of(program: &str) -> Self {
        let name = program.trim_matches('"').rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
        match name.strip_suffix(".exe").unwrap_or(&name) {
            "cmd" => Self::Cmd,
            "powershell" | "pwsh" | "pwsh-preview" => Self::PowerShell,
            _ => Self::Posix,
        }
    }

    pub fn plain(self, text: &str) -> bool {
        text.chars().all(|c| c.is_alphanumeric() || " ._-/:+,=@".contains(c) || c == '\\' && self != Self::Posix)
    }

    pub fn quote(self, text: &str) -> String {
        match self {
            Self::Posix => crate::util::shell_quote(text),
            Self::PowerShell => {
                let doubled: String = text.chars().flat_map(|c| std::iter::repeat_n(c, if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') { 2 } else { 1 })).collect();
                format!("'{doubled}'")
            }
            Self::Cmd => format!("\"{text}\""),
        }
    }

    pub fn fill(self, template: &str, slot: &str, text: &str) -> Result<String, String> {
        if self.plain(text) {
            return Ok(template.replace(slot, text));
        }
        let quoted = self.quote(text);
        let line = template.replace(&format!("\"{slot}\""), slot).replace(&format!("'{slot}'"), slot);
        let inside = |at: usize| line[..at].matches('"').count() % 2 == 1 || line[..at].matches('\'').count() % 2 == 1;
        if text.contains(|c: char| c.is_control()) || line.match_indices(slot).any(|(at, _)| inside(at)) {
            return Err(format!("{text:?} has characters that cannot be put on the command line safely. Rename it first."));
        }
        Ok(line.replace(slot, &quoted))
    }
}

pub fn runnable(program: &str, paths: &std::ffi::OsStr) -> std::io::Result<String> {
    let program = program.trim();
    let quoted = |path: &str| if path.contains(char::is_whitespace) { format!("\"{path}\"") } else { path.to_owned() };
    if !cfg!(windows) || program.starts_with('"') {
        return Ok(program.to_owned());
    }
    if Path::new(program).is_absolute() && Path::new(program).is_file() {
        return Ok(quoted(program));
    }
    let (name, rest) = program.split_at(program.find(char::is_whitespace).unwrap_or(program.len()));
    if name.contains(['/', '\\', ':']) {
        return Ok(program.to_owned());
    }
    let file = if Path::new(name).extension().is_some() { name.to_owned() } else { format!("{name}.exe") };
    let found = crate::lsp::find_in(paths, &file).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, format!("{name} was not found on PATH")))?;
    Ok(quoted(&found.to_string_lossy()) + rest)
}

pub fn leave_folder() {
    if let (true, Some(home)) = (cfg!(all(windows, not(test))), std::env::current_exe().ok().as_deref().and_then(Path::parent)) {
        let _ = std::env::set_current_dir(home);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_quoted_for_the_shell_that_reads_them() {
        assert_eq!([Shell::of(r"C:\Program Files\PowerShell\7\pwsh.exe"), Shell::of("CMD.EXE"), Shell::of("/bin/zsh"), Shell::of("wsl.exe")], [Shell::PowerShell, Shell::Cmd, Shell::Posix, Shell::Posix]);
        let fill = |shell: Shell, name: &str| shell.fill(r#"python "{file}""#, "{file}", name);
        assert_eq!(fill(Shell::Posix, "/w/a b.py").unwrap(), r#"python "/w/a b.py""#);
        assert_eq!(fill(Shell::Posix, "/w/a$(x).py").unwrap(), "python '/w/a$(x).py'");
        assert_eq!(fill(Shell::PowerShell, r"C:\w\it’s $(x).py").unwrap(), r"python 'C:\w\it’’s $(x).py'");
        assert_eq!(fill(Shell::Cmd, r"C:\w\a & b.py").unwrap(), r#"python "C:\w\a & b.py""#);
        assert!(fill(Shell::Posix, "/w/a\nb.py").is_err());
        assert!(Shell::Posix.fill(r#"sh -c "run {file}""#, "{file}", "/w/$(x)").is_err());
    }

    #[test]
    fn a_quoted_name_is_one_word_for_a_real_shell() {
        assert_eq!(Shell::Posix.quote(r"a\"), r"'a'\\''", "fish reads a backslash inside single quotes as an escape");
        let sh = if cfg!(windows) { r"C:\Program Files\Git\bin\sh.exe" } else { "sh" };
        if cfg!(windows) && !Path::new(sh).exists() {
            return;
        }
        for name in [r"a\", r"a\'; echo no; '", "$(echo no)`echo no`", "it's \"x\"", r"a\\b"] {
            let script = format!("printf %s {}", Shell::Posix.quote(name));
            let mut child = std::process::Command::new(sh).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
            std::io::Write::write_all(&mut child.stdin.take().unwrap(), script.as_bytes()).unwrap();
            assert_eq!(String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout), name);
        }
    }

    #[test]
    #[cfg(windows)]
    fn programs_come_from_path_and_never_from_the_current_folder() {
        let dir = std::env::temp_dir().join(format!("halo-shell path-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("halo-planted.exe"), "").unwrap();
        let full = dir.join("halo-planted.exe");
        assert_eq!(runnable("halo-planted -x", dir.as_os_str()).unwrap(), format!("\"{}\" -x", full.display()));
        assert_eq!(runnable(&full.to_string_lossy(), "".as_ref()).unwrap(), format!("\"{}\"", full.display()));
        let near = Path::new("target").join(format!("halo-planted-{}", std::process::id()));
        std::fs::create_dir_all(&near).unwrap();
        std::fs::write(near.join("halo-planted.exe"), "").unwrap();
        assert!(near.join("halo-planted.exe").is_file());
        for paths in ["", ".", &near.to_string_lossy()] {
            assert!(runnable("halo-planted.exe", paths.as_ref()).is_err());
        }
        let _ = std::fs::remove_dir_all(&near);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
