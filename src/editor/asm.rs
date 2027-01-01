use super::buffer::{Document, Sel};
use super::highlight::Highlighter;
use super::{Doc, Editors, Tab, layout};
use crate::bisect::{Control, Job};
use crate::theme::Theme;
use crate::ui::{self, icons};
use eframe::egui::{self, Align2, CornerRadius, FontId, Rect, Stroke, Ui, UiBuilder, pos2, vec2};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Once};
use std::time::{Duration, SystemTime};

const BAR: f32 = 28.0;
const LARGEST: usize = 64 << 20;
const TEMP: &str = "halo-asm-";
const LEFT_BEHIND: Duration = Duration::from_secs(60 * 60);
static RUNNING: AtomicUsize = AtomicUsize::new(0);
static CLOSING: AtomicBool = AtomicBool::new(false);
const METADATA: [&str; 14] = [
    ".debug", ".zdebug", ".note", ".comment", ".eh_frame", ".drectve", ".xdata", ".pdata", ".llvm", ".llvmbc", ".llvmcmd", "__dwarf", "__llvm", "__ld",
];
const WITH_VALUE: [&str; 19] = [
    "-o", "-MF", "-MT", "-MQ", "-MJ", "--output-file", "-odir", "--output-directory", "-keep-dir", "--keep-dir", "-dumpdir", "-dumpbase", "-dumpbase-ext",
    "-serialize-diagnostics", "--serialize-diagnostics", "-index-store-path", "-Xassembler", "-Xlinker", "-Xnvlink",
];
const WRITES: [&str; 39] = [
    "-M", "-o", "-save-temps", "--save-temps", "-keep", "--keep", "-time", "--time", "-ftime-trace", "-gsplit-dwarf", "--coverage", "-coverage", "-ftest-coverage",
    "-fcoverage-mapping", "-fprofile-arcs", "-fprofile-dir", "-fprofile-generate", "-fprofile-instr-generate", "-fcs-profile-generate", "-fdump", "-fsave-optimization-record",
    "-foptimization-record-file", "-fopt-info", "-fstack-usage", "-fcallgraph-info", "-fcrash-diagnostics", "-fmodule-output", "-fmodules-cache-path",
    "-fdiagnostics-add-output", "-fdiagnostics-set-output", "-fdiagnostics-format", "-dump", "-serialize-diagnostics", "--serialize-diagnostics", "-index-store",
    "-emit-", "-flto", "-Wa,", "-Wl,",
];
const REFUSED: &str = "The assembly view is off in Restricted Mode, because compiling can run programs the folder names. Trust the folder (Manage Workspace Trust), then compile again.";
const IN_WSL: &str = r#"IFS='
'
set -f
for c in $0; do command -v "$c" >/dev/null 2>&1 && break; c=; done
[ -n "$c" ] || exit 127
unset IFS
d=$(mktemp -d) || exit 1
trap 'rm -rf "$d"' EXIT
exec 3<&0
$(command -v setsid) "$c" "$@" -o "$d/out" </dev/null >&2 &
p=$!
(cat <&3; kill -TERM "-$p" || kill "$p") >/dev/null 2>&1 &
w=$!
wait "$p"
r=$?
kill "$w" 2>/dev/null
[ "$r" = 0 ] && cat "$d/out"
exit "$r""#;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Lang {
    C,
    Cpp,
    Cuda,
    Rust,
}

impl Lang {
    fn of(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "c" => Some(Self::C),
            "cpp" | "cc" | "cxx" | "c++" => Some(Self::Cpp),
            "cu" => Some(Self::Cuda),
            "rs" => Some(Self::Rust),
            _ => None,
        }
    }

    fn compilers(self) -> &'static [&'static str] {
        match self {
            Self::C => &["clang", "gcc", "cc"],
            Self::Cpp => &["clang++", "g++", "c++"],
            Self::Cuda => &["nvcc", "/usr/local/cuda/bin/nvcc"],
            Self::Rust => &["rustc"],
        }
    }

    fn missing(self) -> &'static str {
        match self {
            Self::C | Self::Cpp => "No C or C++ compiler was found. Install clang or gcc and put it on PATH, then compile again.",
            Self::Cuda => "nvcc was not found. Install the CUDA Toolkit and put nvcc on PATH, then compile again.",
            Self::Rust => "rustc was not found. Install Rust from rustup.rs, then compile again.",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    text: String,
    source: Option<usize>,
}

fn normal(path: &str, dir: &str) -> String {
    let absolute = path.starts_with(['/', '\\']) || path.as_bytes().get(1) == Some(&b':');
    let full = if absolute || dir.is_empty() { path.to_owned() } else { format!("{dir}/{path}") };
    let full = full.replace('\\', "/");
    let mut parts: Vec<&str> = vec![];
    for part in full.split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            part => parts.push(part),
        }
    }
    parts.join("/").to_lowercase()
}

fn quoted(text: &str) -> Vec<String> {
    let (mut out, mut open) = (vec![], None::<String>);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (&mut open, c) {
            (Some(word), '\\') => word.extend(chars.next()),
            (Some(_), '"') => out.extend(open.take()),
            (Some(word), c) => word.push(c),
            (None, '"') => open = Some(String::new()),
            _ => {}
        }
    }
    out
}

fn main_files(asm: &str, source: &str, dir: &str) -> HashSet<u32> {
    let mut files: HashMap<u32, String> = HashMap::new();
    for line in asm.lines().map(str::trim_start) {
        let (rest, codeview) = match (line.strip_prefix(".file"), line.strip_prefix(".cv_file")) {
            (Some(rest), _) => (rest, false),
            (_, Some(rest)) => (rest, true),
            _ => continue,
        };
        let Some(id) = rest.split_whitespace().next().and_then(|n| n.parse().ok()) else { continue };
        let full = match quoted(rest).as_slice() {
            [name, ..] if codeview => normal(name, dir),
            [folder, name, ..] => normal(name, &normal_dir(folder, dir)),
            [name] => normal(name, dir),
            [] => continue,
        };
        files.insert(id, full);
    }
    let wanted = normal(source, "");
    let exact: HashSet<u32> = files.iter().filter(|f| *f.1 == wanted).map(|f| *f.0).collect();
    if !exact.is_empty() {
        return exact;
    }
    let name = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
    files.iter().filter(|f| name(f.1) == name(&wanted)).map(|f| *f.0).collect()
}

fn normal_dir(folder: &str, dir: &str) -> String {
    format!("/{}", normal(folder, dir))
}

fn located(rest: &str, main: &HashSet<u32>) -> Option<usize> {
    let at = |text: &str| {
        let mut numbers = text.split_whitespace().map_while(|n| n.trim_end_matches(',').parse::<u32>().ok());
        let (file, line) = (numbers.next()?, numbers.next()?);
        (main.contains(&file) && line > 0).then(|| line as usize - 1)
    };
    at(rest).or_else(|| at(rest.split_once("inlined_at")?.1))
}

fn is_data(line: &str) -> bool {
    let word = line.split_whitespace().next().unwrap_or_default();
    matches!(
        word,
        ".byte" | ".short" | ".value" | ".2byte" | ".4byte" | ".8byte" | ".long" | ".quad" | ".octa" | ".zero" | ".ascii" | ".asciz" | ".string" | ".single" | ".double" | ".float"
            | ".word" | ".hword" | ".xword" | ".dword" | ".space" | ".skip" | ".fill" | ".int"
    )
}

fn metadata(section: &str) -> bool {
    let name = section.trim_matches('"').to_ascii_lowercase();
    METADATA.iter().any(|m| name.strip_prefix(m).is_some_and(|rest| !rest.starts_with(char::is_alphanumeric)))
}

fn label_of(line: &str) -> Option<(&str, &str)> {
    let end = match line.strip_prefix('"') {
        Some(rest) => rest.find('"')? + 2,
        None => line.find(|c: char| c == ':' || c.is_whitespace() || c == '"' || c == ',')?,
    };
    let rest = line[end..].strip_prefix(':')?;
    (end > 0 && !rest.starts_with(':')).then(|| (&line[..end], rest.trim_start()))
}

fn instruction(line: &str) -> String {
    let (op, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    match rest.trim() {
        "" => format!("    {op}"),
        rest => format!("    {op:<7} {}", rest.replace('\t', " ")),
    }
}

enum Item<'a> {
    Label(&'a str),
    Data(&'a str),
    Code(&'a str, Option<usize>),
}

fn listing(asm: &str, source: &str, dir: &str) -> Vec<Row> {
    let main = main_files(asm, source, dir);
    let ptx = asm.lines().any(|l| l.trim_start().starts_with(".address_size"));
    let apple = asm.contains(".subsections_via_symbols") || asm.contains("__TEXT,__text");
    let local = |name: &str| {
        name.starts_with(".L") || name.starts_with("$L") || ((apple || ptx) && name.starts_with('L')) || (apple && name.starts_with("ltmp"))
    };
    let (mut items, mut at, mut hidden, mut depth) = (vec![], None, false, None::<usize>);
    for line in asm.lines() {
        let mut line = line.trim();
        if let Some(open) = &mut depth {
            *open = (*open + line.matches('{').count()).saturating_sub(line.matches('}').count());
            if *open == 0 && line.contains('}') {
                depth = None;
            }
            continue;
        }
        while let Some((name, rest)) = label_of(line) {
            if !hidden {
                if !local(name) {
                    at = None;
                }
                items.push(Item::Label(name));
            }
            line = rest;
        }
        if line.is_empty() || line.starts_with(['#', ';', '@']) || line.starts_with("//") {
            continue;
        }
        if let Some(rest) = line.strip_prefix(".loc").filter(|r| r.starts_with(char::is_whitespace)) {
            at = located(rest, &main);
            continue;
        }
        if let Some(rest) = line.strip_prefix(".cv_loc") {
            at = rest.trim_start().split_once(char::is_whitespace).and_then(|(_, rest)| located(rest, &main));
            continue;
        }
        if ptx {
            if line.starts_with(".section") {
                depth = Some(line.matches('{').count());
            } else if [".file", ".version", ".target", ".address_size"].iter().all(|d| !line.starts_with(d)) {
                let head = line.starts_with(['.', '{', '}', '(', ')']);
                if head && !line.starts_with(".reg") {
                    at = None;
                }
                items.push(Item::Code(line, at));
            }
            continue;
        }
        if !line.starts_with('.') {
            if !hidden && !line.split_once(char::is_whitespace).is_some_and(|(_, rest)| rest.starts_with("= ")) {
                items.push(Item::Code(line, at));
            }
            continue;
        }
        let mut words = line.split(|c: char| c.is_whitespace() || c == ',');
        match words.next().unwrap_or_default() {
            ".section" | ".pushsection" => {
                hidden = metadata(words.find(|w| !w.is_empty()).unwrap_or_default());
            }
            ".text" | ".data" | ".bss" | ".popsection" => hidden = false,
            _ if !hidden && is_data(line) => items.push(Item::Data(line)),
            _ => {}
        }
    }
    kept(&items, local)
}

fn kept(items: &[Item], local: impl Fn(&str) -> bool) -> Vec<Row> {
    let names = |text: &str| -> Vec<String> {
        text.split(|c: char| !(c.is_alphanumeric() || "_.$@".contains(c))).filter(|w| local(w)).map(str::to_owned).collect()
    };
    let mut used: HashSet<String> = items.iter().filter_map(|i| if let Item::Code(text, _) = i { Some(names(text)) } else { None }).flatten().collect();
    loop {
        let (before, mut open) = (used.len(), false);
        for item in items {
            match item {
                Item::Label(name) => open = !local(name) || used.contains(*name),
                Item::Data(text) if open => used.extend(names(text)),
                _ => {}
            }
        }
        if used.len() == before {
            break;
        }
    }
    let (mut rows, mut open) = (vec![], false);
    for item in items {
        match item {
            Item::Label(name) => {
                open = !local(name) || used.contains(*name);
                if open {
                    rows.push(Row { text: format!("{name}:"), source: None });
                }
            }
            Item::Data(text) if open => rows.push(Row { text: instruction(text), source: None }),
            Item::Data(_) => {}
            Item::Code(text, source) => {
                let flat = text.starts_with(['{', '}', '(', ')']) || (text.starts_with('.') && !text.starts_with(".reg") && !text.starts_with(".param") && !text.starts_with(".pragma"));
                let text = if flat { text.replace('\t', " ") } else { instruction(text) };
                rows.push(Row { text, source: *source });
            }
        }
    }
    rows
}

fn split(command: &str, windows: bool) -> Vec<String> {
    let (mut out, mut word, mut quote) = (vec![], None::<String>, None);
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some('\''), c) if c != '\'' => word.get_or_insert_default().push(c),
            (_, '\\') if !windows || chars.peek() == Some(&'"') => word.get_or_insert_default().extend(chars.next()),
            (Some(open), c) if c == open => quote = None,
            (None, '"') => (quote, word) = (Some('"'), Some(word.unwrap_or_default())),
            (None, '\'') if !windows => (quote, word) = (Some('\''), Some(word.unwrap_or_default())),
            (None, c) if c.is_whitespace() => out.extend(word.take()),
            (_, c) => word.get_or_insert_default().push(c),
        }
    }
    out.extend(word);
    out
}

fn entry(database: &str, source: &str, windows: bool) -> Result<Option<(String, Vec<String>)>, String> {
    let all: Vec<Value> = serde_json::from_str(database).map_err(|e| format!("compile_commands.json could not be read: {e}"))?;
    let wanted = normal(source, "");
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    Ok(all.iter().find(|e| normal(&text(&e["file"]), &text(&e["directory"])) == wanted).map(|e| {
        let args = match e["arguments"].as_array() {
            Some(list) => list.iter().map(text).collect(),
            None => split(&text(&e["command"]), windows),
        };
        (text(&e["directory"]), args)
    }))
}

fn stem(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_owned()
}

fn writes(flag: &str) -> bool {
    WRITES.iter().any(|w| flag.starts_with(w)) && flag != "-optf"
}

fn flags(args: &[String], source: &str, dir: &str) -> (Option<String>, Vec<String>) {
    let mut args = args.iter().skip_while(|a| matches!(stem(a).as_str(), "ccache" | "sccache" | "distcc"));
    let compiler = args.next().cloned();
    let name = compiler.as_deref().map(stem).unwrap_or_default();
    let (microsoft, nvcc) = (name == "cl" || name.starts_with("clang-cl"), name == "nvcc");
    let (wanted, mut out, mut arch) = (normal(source, ""), vec![], false);
    while let Some(arg) = args.next() {
        if microsoft {
            let Some(body) = arg.strip_prefix(['/', '-']) else { continue };
            match body {
                "I" | "D" => out.extend(args.next().map(|value| format!("-{body}{value}"))),
                "O1" | "O2" => out.push(format!("-{body}")),
                _ if body.starts_with(['I', 'D']) => out.push(format!("-{body}")),
                _ => out.extend(body.strip_prefix("std:").map(|std| format!("-std={std}"))),
            }
            continue;
        }
        let generate = arg.strip_prefix("--generate-code").or_else(|| arg.strip_prefix("-gencode")).filter(|_| nvcc);
        if let Some(rest) = generate {
            let value = if rest.is_empty() { args.next().cloned().unwrap_or_default() } else { rest.trim_start_matches('=').to_owned() };
            let virtual_arch = value.trim_matches('"').split(',').find_map(|part| part.strip_prefix("arch=")).map(str::to_owned);
            if let Some(found) = virtual_arch.filter(|_| !std::mem::replace(&mut arch, true)) {
                out.push(format!("-arch={found}"));
            }
            continue;
        }
        if let Some(parts) = arg.strip_prefix("-Wp,") {
            out.extend(parts.split(',').filter(|p| p.starts_with("-D") || p.starts_with("-U")).map(str::to_owned));
            continue;
        }
        if let Some(rest) = ["-Xcompiler", "--compiler-options"].iter().find_map(|x| arg.strip_prefix(x)).filter(|_| nvcc) {
            let value = if rest.is_empty() { args.next().map_or("", String::as_str) } else { rest.trim_start_matches('=') };
            let harmless = value.split(',').filter(|part| !writes(part)).collect::<Vec<_>>().join(",");
            out.extend((!harmless.is_empty()).then(|| format!("-Xcompiler={harmless}")));
            continue;
        }
        match arg.as_str() {
            flag if WITH_VALUE.contains(&flag) => drop(args.next()),
            "-Xpreprocessor" => out.extend(args.next().filter(|v| v.starts_with("-D") || v.starts_with("-U")).cloned()),
            "-c" | "-S" | "-E" | "-dc" | "-dw" | "--compile" | "--device-c" | "-fsyntax-only" | "--" => {}
            flag if writes(flag) => {}
            _ if !arg.starts_with('-') && normal(arg, dir) == wanted => {}
            _ => out.push(arg.clone()),
        }
    }
    (compiler.filter(|_| !microsoft), out)
}

#[derive(Debug, PartialEq)]
struct Plan {
    dir: String,
    compilers: Vec<String>,
    args: Vec<String>,
}

fn plan(lang: Lang, source: &str, found: Option<(String, Vec<String>)>, rust: &[String]) -> Plan {
    let folder = source.rfind(['/', '\\']).map_or("", |i| &source[..i.max(1)]).to_owned();
    let own = |lang: Lang| lang.compilers().iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
    let (dir, compilers, mut args) = match found {
        Some((dir, args)) => {
            let (compiler, args) = flags(&args, source, &dir);
            (dir, compiler.map_or_else(|| own(lang), |c| vec![c]), args)
        }
        None => (folder, own(lang), if matches!(lang, Lang::C | Lang::Cpp) { vec!["-O2".to_owned()] } else { vec![] }),
    };
    let more: &[&str] = match lang {
        Lang::Rust => &["--emit=asm", "-Cdebuginfo=1", "-Copt-level=2", "--crate-name=halo_asm"],
        Lang::Cuda if stem(&compilers[0]) == "nvcc" => &["--ptx", "--generate-line-info"],
        Lang::Cuda => &["-S", "-g1", "--cuda-device-only"],
        _ => &["-S", "-g1"],
    };
    args.extend(more.iter().map(|a| (*a).to_owned()));
    args.extend_from_slice(rust);
    args.push(source.to_owned());
    Plan { dir, compilers, args }
}

fn database(source: &Path, root: Option<&Path>) -> Option<PathBuf> {
    let root = root?;
    let near = |dir: &Path| [dir.join("compile_commands.json"), dir.join("build").join("compile_commands.json")].into_iter().find(|p| p.is_file());
    source.parent()?.ancestors().take_while(|dir| dir.starts_with(root)).find_map(near)
}

fn crate_type(source: &str) -> String {
    let main = source.lines().any(|l| ["fn main(", "pub fn main(", "async fn main(", "pub async fn main("].iter().any(|m| l.starts_with(m)));
    format!("--crate-type={}", if main { "bin" } else { "lib" })
}

fn edition(source: &Path) -> String {
    let manifest = source.ancestors().skip(1).take(12).find_map(|dir| std::fs::read_to_string(dir.join("Cargo.toml")).ok()).unwrap_or_default();
    let year = manifest.lines().find_map(|l| l.trim().strip_prefix("edition")?.trim_start().strip_prefix('=').map(|v| v.trim().trim_matches('"').to_owned()));
    format!("--edition={}", year.filter(|y| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit())).unwrap_or_else(|| "2021".into()))
}

struct Outcome {
    note: String,
    result: Result<Vec<Row>, String>,
}

pub(super) fn stop(child: &mut std::process::Child) {
    #[cfg(windows)]
    let _ = crate::terminal::hidden_command("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).output();
    #[cfg(not(windows))]
    let _ = std::process::Command::new("kill").args(["-TERM", &format!("-{}", child.id())]).output();
    let _ = child.kill();
    let _ = child.wait();
}

fn absent(plan: &Plan, lang: Lang) -> String {
    match plan.compilers.as_slice() {
        [named] if lang != Lang::Rust => format!("{named}, the compiler named in compile_commands.json, was not found. Install it or create compile_commands.json again, then compile again."),
        _ => lang.missing().into(),
    }
}

fn sweep(temp: &Path, age: Duration) {
    let old = |e: &std::fs::DirEntry| e.metadata().and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d >= age));
    for entry in std::fs::read_dir(temp).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(TEMP) && old(e)) {
        let _ = std::fs::remove_dir_all(entry.path());
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        static SWEPT: Once = Once::new();
        let temp = std::env::temp_dir();
        SWEPT.call_once(|| sweep(&temp, LEFT_BEHIND));
        let path = temp.join(format!("{TEMP}{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&path)?;
        RUNNING.fetch_add(1, Ordering::SeqCst);
        Ok(Self(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        for _ in 0..20 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        RUNNING.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn finish() {
    CLOSING.store(true, Ordering::SeqCst);
    let started = std::time::Instant::now();
    while RUNNING.load(Ordering::SeqCst) > 0 && started.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn run(plan: &Plan, lang: Lang, source: &Path, control: &Control) -> Option<Result<String, String>> {
    let wsl = crate::wsl::parse(source).is_some();
    let folder = match Folder::new() {
        Ok(folder) => folder,
        Err(error) => return Some(Err(format!("A temporary folder could not be made: {error}"))),
    };
    let out = folder.0.join("out.s");
    let mut command = if wsl {
        let args: Vec<String> = ["-lc".to_owned(), IN_WSL.to_owned(), plan.compilers.join("\n")].into_iter().chain(plan.args.iter().cloned()).collect();
        let dir = crate::wsl::local(source, &plan.dir);
        let (program, args) = crate::wsl::wrap(Some(&dir), "sh", &args);
        let mut command = crate::terminal::hidden_command(&program);
        command.args(args);
        command
    } else {
        let find = |name: &String| crate::lsp::find_program(name).or_else(|| Some(Path::new(&plan.dir).join(name)).filter(|p| name.contains(['/', '\\']) && p.is_file()));
        let Some(program) = plan.compilers.iter().find_map(find) else { return Some(Err(absent(plan, lang))) };
        let mut command = crate::terminal::hidden_command(&program.to_string_lossy());
        command.args(&plan.args).arg("-o").arg(&out).current_dir(&plan.dir);
        command
    };
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.env(crate::trust::NO_PLANTED.0, crate::trust::NO_PLANTED.1);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return Some(Err(format!("The compiler could not be started: {error}"))),
    };
    control.hold(Some(Job::new(&child, None)));
    let stdin = child.stdin.take().filter(|_| wsl);
    let reader = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = vec![];
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let printed = reader(child.stdout.take().map(|p| Box::new(p) as _));
    let errors = reader(child.stderr.take().map(|p| Box::new(p) as _));
    let status = loop {
        if control.cancelled() || CLOSING.load(Ordering::SeqCst) {
            drop(stdin);
            stop(&mut child);
            return None;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Some(Err(format!("The compiler could not be followed: {error}"))),
        }
    };
    drop(stdin);
    control.hold(None);
    let (printed, errors) = (printed.join().unwrap_or_default(), errors.join().unwrap_or_default());
    let text = if wsl { Ok(printed.clone()) } else { std::fs::read(&out).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()) };
    Some(match text {
        _ if wsl && status.code() == Some(127) && errors.trim().is_empty() => Err(absent(plan, lang)),
        Ok(text) if status.success() && text.len() > LARGEST => Err("The assembly is larger than 64 MB, so it is not shown.".into()),
        Ok(text) if status.success() => Ok(text),
        Err(error) if status.success() => Err(format!("The compiler's output could not be read: {error}")),
        _ => {
            let said = if wsl { errors } else { format!("{errors}{printed}") };
            Err(if said.trim().is_empty() { format!("The compiler stopped without a message ({status}).") } else { said.trim_end().to_owned() })
        }
    })
}

fn compile(source: &Path, root: Option<&Path>, control: &Control) -> Option<Outcome> {
    let lang = Lang::of(source)?;
    let wsl = crate::wsl::parse(source).is_some();
    let shown = crate::wsl::shell_path(source);
    let fail = |error: String| Some(Outcome { note: String::new(), result: Err(error) });
    let mut found = None;
    if let Some(file) = database(source, root).filter(|_| lang != Lang::Rust) {
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) => return fail(format!("{} could not be read: {error}", file.display())),
        };
        match entry(&text, &shown, cfg!(windows) && !wsl) {
            Ok(entry) => found = entry,
            Err(error) => return fail(error),
        }
    }
    let from = if found.is_some() { "compile_commands.json" } else { "" };
    let rust = match lang {
        Lang::Rust => vec![edition(source), crate_type(&std::fs::read_to_string(source).unwrap_or_default())],
        _ => vec![],
    };
    let plan = plan(lang, &shown, found, &rust);
    let words = plan.args[..plan.args.len() - 1].join(" ");
    let note = format!("{} {words}{}{from}", stem(&plan.compilers[0]), if from.is_empty() { "" } else { "  ·  " });
    let result = run(&plan, lang, source, control)?.map(|asm| listing(&asm, &shown, &plan.dir));
    Some(Outcome { note, result })
}

pub(super) struct View {
    pub source: PathBuf,
    rx: Option<Receiver<Outcome>>,
    control: Arc<Control>,
    pub stale: bool,
    lines: Vec<Option<usize>>,
    colors: HashMap<usize, Vec<(usize, usize, u8)>>,
    note: String,
    failed: bool,
    followed: Option<usize>,
    led: Option<usize>,
}

impl Drop for View {
    fn drop(&mut self) {
        self.stop();
    }
}

impl View {
    fn stop(&self) {
        if let Some(job) = self.control.stop() {
            job.kill(false);
        }
    }

    fn new(source: PathBuf) -> Self {
        Self { source, rx: None, control: Arc::default(), stale: true, lines: vec![], colors: HashMap::new(), note: String::new(), failed: false, followed: None, led: None }
    }

    fn start(&mut self, ctx: &egui::Context) {
        self.stale = false;
        self.stop();
        self.control = Arc::default();
        let (tx, rx) = channel();
        self.rx = Some(rx);
        if self.source.parent().is_some_and(crate::trust::locked) {
            let _ = tx.send(Outcome { note: String::new(), result: Err(REFUSED.into()) });
            return;
        }
        let (source, control, ctx) = (self.source.clone(), self.control.clone(), ctx.clone());
        let root = crate::workspace::current().owner_path(&source);
        std::thread::spawn(move || {
            if let Some(outcome) = compile(&source, root.as_deref(), &control) {
                let _ = tx.send(outcome);
            }
            ctx.request_repaint();
        });
    }

    fn rows_of(&self, line: usize) -> Vec<usize> {
        self.lines.iter().enumerate().filter(|(_, l)| **l == Some(line)).map(|(row, _)| row).collect()
    }
}

fn colored(rows: &[Row]) -> HashMap<usize, Vec<(usize, usize, u8)>> {
    let token = |row: &Row| {
        let lead = row.text.len() - row.text.trim_start().len();
        match row.text.split_whitespace().next() {
            Some(word) if lead > 0 => vec![(lead, word.encode_utf16().count(), 1)],
            Some(word) if word.ends_with(':') => vec![(0, word.encode_utf16().count(), 2)],
            _ => vec![],
        }
    };
    rows.iter().enumerate().map(|(n, row)| (n, token(row))).filter(|(_, tokens)| !tokens.is_empty()).collect()
}

#[derive(Default)]
pub(super) struct Link {
    pub on: bool,
    pub now: Vec<usize>,
    hover: Option<(u64, usize)>,
    reveal: Option<(u64, usize)>,
}

impl Link {
    pub fn over(&mut self, doc: u64, line: Option<usize>, ctx: &egui::Context) {
        let next = match line {
            Some(line) => Some((doc, line)),
            None if self.hover.is_some_and(|h| h.0 == doc) => None,
            None => return,
        };
        if self.hover != next {
            self.hover = next;
            ctx.request_repaint();
        }
    }
}

impl Editors {
    pub(super) fn open_assembly(&mut self) {
        let Some(path) = self.active_path() else { return ui::notify_info("Save the file first, then open its assembly.") };
        let Some(lang) = Lang::of(&path) else {
            return ui::notify_info("The assembly view works for C, C++, CUDA (.cu) and Rust files.");
        };
        if path.parent().is_some_and(crate::trust::locked) {
            return ui::notify_warning(REFUSED);
        }
        let known = self.docs.iter().find(|(_, d)| d.asm.as_ref().is_some_and(|v| v.source == path)).map(|(id, _)| *id);
        let id = known.unwrap_or_else(|| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let mut buf = Document::from_text("", format!("{}: {name}", if lang == Lang::Cuda { "PTX" } else { "Assembly" }));
            buf.read_only = true;
            let id = self.insert_doc(buf);
            if let Some(doc) = self.docs.get_mut(&id) {
                doc.asm = Some(Box::new(View::new(path)));
            }
            id
        });
        if let Some(view) = self.docs.get_mut(&id).and_then(|d| d.asm.as_mut()) {
            view.stale = true;
        }
        let from = self.active.min(self.groups.len() - 1);
        let shown = self.groups.iter().position(|g| g.tabs.iter().any(|t| t.doc == id));
        self.active = shown.unwrap_or_else(|| self.neighbor(from, layout::Dir::Right).unwrap_or_else(|| self.split_group(from, layout::Dir::Right)));
        self.show_doc(id, false);
        self.active = from;
        self.want_focus = true;
    }

    pub(super) fn assembly_saved(&mut self, path: &Path) {
        self.docs.values_mut().filter_map(|d| d.asm.as_mut()).filter(|v| v.source == path).for_each(|v| v.stale = true);
    }

    fn caret_line(&self, id: u64) -> Option<usize> {
        let sel = self.groups.iter().flat_map(|g| &g.tabs).find(|t| t.doc == id && t.md.is_none() && t.diff.is_none())?.sels.first()?;
        Some(self.docs.get(&id)?.buf.line_of(sel.head))
    }

    pub(super) fn assembly_ui(&mut self, ui: &mut Ui, g: usize, body: &mut Rect, theme: &Theme, doc: &mut Doc, tab: &mut Tab) -> bool {
        (self.asm.on, self.asm.now) = (false, vec![]);
        let Some(view) = doc.asm.as_mut() else {
            self.assembly_source(doc, tab);
            return false;
        };
        if view.stale {
            view.start(ui.ctx());
        }
        let outcome = match view.rx.as_ref().map(Receiver::try_recv) {
            Some(Ok(outcome)) => Some(outcome),
            Some(Err(TryRecvError::Disconnected)) => Some(Outcome { note: String::new(), result: Err("The compile ended unexpectedly. Compile again.".into()) }),
            _ => None,
        };
        if let Some(Outcome { note, result }) = outcome {
            (view.rx, view.note, view.failed, view.followed) = (None, note, result.is_err(), None);
            let rows = result.unwrap_or_else(|error| error.lines().map(|l| Row { text: l.to_owned(), source: None }).collect());
            view.lines = rows.iter().map(|r| r.source).collect();
            view.colors = if view.failed { HashMap::new() } else { colored(&rows) };
            let text = rows.into_iter().map(|r| r.text).collect::<Vec<_>>().join("\n");
            doc.buf = Document::from_text(&text, doc.buf.title.clone());
            doc.buf.read_only = true;
            doc.hl = Highlighter::new(None, &doc.buf.rope);
            doc.hl.language = "Assembly".into();
            doc.max_cols = (0, 0);
            doc.lang.tokens = view.colors.clone();
            tab.sels = vec![Sel::caret(tab.sels.first().map_or(0, |s| s.head).min(doc.buf.len()))];
        }
        if doc.lang.tokens.is_empty() && !view.colors.is_empty() {
            doc.lang.tokens = view.colors.clone();
        }
        let bar = Rect::from_min_size(body.min, vec2(body.width(), BAR));
        body.min.y = bar.bottom();
        ui.painter().rect_filled(bar, CornerRadius::ZERO, theme.panel);
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1.0, theme.border));
        let button = Rect::from_center_size(pos2(bar.right() - 20.0, bar.center().y), vec2(24.0, 24.0));
        if view.rx.is_some() {
            ui::spinner(ui, button.center(), 6.0, theme.text_dim);
        } else if ui.scope_builder(UiBuilder::new().max_rect(button), |ui| ui::icon_button(ui, theme, icons::ARROW_CLOCKWISE, 24.0, false, "Compile again").clicked()).inner {
            view.stale = true;
            ui.ctx().request_repaint();
        }
        let source = self.find_doc(&view.source);
        let (text, color) = match source.and_then(|id| self.docs.get(&id)).is_some_and(|d| d.buf.is_dirty()) {
            _ if view.failed => ("Compile failed".to_owned(), theme.error),
            true => (format!("Save {} to compile the changes", crate::util::file_name(&view.source)), theme.warning),
            false => (view.note.clone(), theme.text_dim),
        };
        ui::fit(ui, pos2(bar.left() + 12.0, bar.center().y), Align2::LEFT_CENTER, &text, FontId::proportional(ui::NOTE), color, button.left() - bar.left() - 24.0);
        if view.lines.is_empty() {
            ui.painter().rect_filled(*body, CornerRadius::ZERO, theme.bg);
            if view.rx.is_some() || view.stale {
                ui::spinner(ui, body.center(), 10.0, theme.text_dim);
            } else {
                ui.painter().text(body.center(), Align2::CENTER_CENTER, "The compiler generated no code for this file.", FontId::proportional(ui::BODY), theme.text_dim);
            }
            return true;
        }
        let Some(source) = source else { return false };
        self.asm.on = true;
        let active = g == self.active;
        let caret = self.caret_line(source).filter(|_| !active);
        let hover = self.asm.hover.filter(|h| h.0 == source).map(|h| h.1);
        if let Some(line) = hover.or(caret) {
            self.asm.now = view.rows_of(line);
        }
        if caret.is_some() && view.followed != caret {
            view.followed = caret;
            tab.reveal = caret.and_then(|line| view.rows_of(line).first().copied()).map(|row| doc.buf.line_start(row)).or(tab.reveal);
        }
        let own = tab.sels.first().map(|s| doc.buf.line_of(s.head)).filter(|_| active);
        if own.is_some() && view.led != own {
            view.led = own;
            self.asm.reveal = own.and_then(|row| *view.lines.get(row)?).map(|line| (source, line));
            ui.ctx().request_repaint();
        }
        false
    }

    fn assembly_source(&mut self, doc: &Doc, tab: &mut Tab) {
        let Some(path) = doc.buf.path.as_deref() else { return };
        let Some((id, view)) = self.docs.iter().find_map(|(id, d)| Some((*id, d.asm.as_ref().filter(|v| v.source == path)?))) else { return };
        let leads = self.active_tab().is_some_and(|(g, t)| self.groups[g].tabs[t].doc == id);
        let row = self.asm.hover.filter(|h| h.0 == id).map(|h| h.1).or_else(|| self.caret_line(id).filter(|_| leads));
        let line = row.and_then(|row| *view.lines.get(row)?).filter(|line| *line < doc.buf.lines());
        (self.asm.on, self.asm.now) = (true, line.into_iter().collect());
        if let Some((_, line)) = self.asm.reveal.take_if(|r| r.0 == tab.doc) {
            tab.reveal = Some(doc.buf.line_start(line.min(doc.buf.lines().saturating_sub(1))));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GCC: &str = r#"	.file	"a.cpp"
	.text
.Ltext0:
	.file 0 "/tmp/hasm" "a.cpp"
	.p2align 4
	.globl	_Z6squarei
	.type	_Z6squarei, @function
_Z6squarei:
.LFB1289:
	.file 1 "a.cpp"
	.loc 1 4 19
	.cfi_startproc
	endbr64
	.loc 1 5 16
	imull	%edi, %edi
	.loc 1 6 1
	movl	%edi, %eax
	ret
	.cfi_endproc
.LFE1289:
	.size	_Z6squarei, .-_Z6squarei
_Z3sumRKSt6vectorIiSaIiEE:
.LFB1290:
	.loc 1 8 36
	endbr64
	.file 2 "/usr/include/c++/13/bits/stl_iterator.h"
	.loc 2 1077 9
	movq	(%rdi), %rdx
	.loc 1 10 18 discriminator 1
	je	.L3
	.p2align 4,,10
.L5:
	.loc 1 10 18 is_stmt 0 discriminator 3
	movl	(%rdx), %eax
	jne	.L5
.L3:
.LBE38:
	.loc 1 13 1
	ret
	.section	.rodata.str1.1,"aMS",@progbits,1
.LC0:
	.string	"hello"
	.text
_Z5hellov:
	.loc 1 16 14
	leaq	.LC0(%rip), %rdi
	jmp	puts@PLT
.Letext0:
	.section	.debug_info,"",@progbits
.Ldebug_info0:
	.long	0x1d2
	.section	.debug_str,"MS",@progbits,1
.LASF3:
	.string	"unsigned int"
"#;

    const PTX: &str = r#"//
// Generated by NVIDIA NVVM Compiler
//

.version 8.5
.target sm_75
.address_size 64

	// .globl	_Z4axpyfPKfPfi

.visible .entry _Z4axpyfPKfPfi(
	.param .f32 _Z4axpyfPKfPfi_param_0,
	.param .u64 _Z4axpyfPKfPfi_param_1
)
{
	.reg .pred 	%p<2>;
	.reg .f32 	%f<5>;
	.loc	1 3 0
Lfunc_begin0:
	.loc	1 3 0


	ld.param.f32 	%f1, [_Z4axpyfPKfPfi_param_0];
	.loc	1 4 13
	mov.u32 	%r3, %tid.x;
	.loc	2 110 5, function_name Linfo_string0, inlined_at 1 5 9
	setp.ge.s32 	%p1, %r3, %r2;
	.loc	1 5 5
	bra.uni 	$L__BB0_2;

$L__BB0_2:
	.loc	1 7 1
	ret;
Lfunc_end0:

}
	.file	1 "/home/joe/axpy.cu"
	.file	2 "/usr/local/cuda/include/cuda_device_runtime_api.h"
	.section	.debug_str
	{
Linfo_string0:
.b8 95
	}
"#;

    fn lines(rows: &[Row]) -> Vec<(&str, Option<usize>)> {
        rows.iter().map(|r| (r.text.as_str(), r.source)).collect()
    }

    #[test]
    fn maps_gcc_output_to_source_lines_and_drops_directives() {
        let rows = listing(GCC, "/tmp/hasm/a.cpp", "/tmp/hasm");
        assert_eq!(
            lines(&rows),
            [
                ("_Z6squarei:", None),
                ("    endbr64", Some(3)),
                ("    imull   %edi, %edi", Some(4)),
                ("    movl    %edi, %eax", Some(5)),
                ("    ret", Some(5)),
                ("_Z3sumRKSt6vectorIiSaIiEE:", None),
                ("    endbr64", Some(7)),
                ("    movq    (%rdi), %rdx", None),
                ("    je      .L3", Some(9)),
                (".L5:", None),
                ("    movl    (%rdx), %eax", Some(9)),
                ("    jne     .L5", Some(9)),
                (".L3:", None),
                ("    ret", Some(12)),
                (".LC0:", None),
                ("    .string \"hello\"", None),
                ("_Z5hellov:", None),
                ("    leaq    .LC0(%rip), %rdi", Some(15)),
                ("    jmp     puts@PLT", Some(15)),
            ]
        );
    }

    #[test]
    fn maps_ptx_lines_with_the_file_table_at_the_end_and_inlined_calls() {
        let rows = listing(PTX, "/home/joe/axpy.cu", "/home/joe");
        let rows = lines(&rows);
        assert_eq!(rows[0], (".visible .entry _Z4axpyfPKfPfi(", None));
        assert!(rows.contains(&("    ld.param.f32 %f1, [_Z4axpyfPKfPfi_param_0];", Some(2))), "{rows:?}");
        assert!(rows.contains(&("    mov.u32 %r3, %tid.x;", Some(3))));
        assert!(rows.contains(&("    setp.ge.s32 %p1, %r3, %r2;", Some(4))), "an inlined call belongs to the line that calls it");
        assert!(rows.contains(&("$L__BB0_2:", None)) && rows.contains(&("    ret;", Some(6))));
        assert!(rows.iter().all(|r| !r.0.contains(".loc") && !r.0.contains("Lfunc") && !r.0.contains(".b8") && !r.0.contains("Linfo")), "{rows:?}");
        assert_eq!(rows.last(), Some(&("}", None)));
    }

    #[test]
    fn reads_windows_file_tables_and_codeview_lines() {
        let dwarf = "\t.file 0 \"C:/Users/Joe/x\" \"a.cpp\"\nf:\n\t.loc 0 2 1\n\tret\n";
        assert_eq!(listing(dwarf, r"C:\Users\Joe\x\a.cpp", "")[1].source, Some(1));
        let codeview = "\t.cv_file\t1 \"C:\\\\x\\\\a.cpp\" \"00FF\" 1\n\"?f@@YAXXZ\":\n\t.cv_loc\t0 1 7 0\n\tretq\n";
        assert_eq!(lines(&listing(codeview, r"C:\x\a.cpp", "")), [("\"?f@@YAXXZ\":", None), ("    retq", Some(6))]);
    }

    #[test]
    fn takes_the_flags_of_the_file_from_the_compile_database() {
        let database = r#"[
            {"directory": "/w/build", "file": "../src/b.cpp", "command": "g++ -c ../src/b.cpp"},
            {"directory": "/w/build", "file": "../src/a.cpp", "command": "ccache /usr/bin/g++ -DNAME=\\\"x\\\" -I../inc -O3 -flto -MD -MF a.d -o a.o -c ../src/a.cpp"}
        ]"#;
        let found = entry(database, "/w/src/a.cpp", false).unwrap();
        assert_eq!(found.as_ref().unwrap().0, "/w/build");
        let plan = plan(Lang::Cpp, "/w/src/a.cpp", found, &[]);
        assert_eq!(plan.compilers, ["/usr/bin/g++"]);
        assert_eq!(plan.args, ["-DNAME=\"x\"", "-I../inc", "-O3", "-S", "-g1", "/w/src/a.cpp"]);
        assert_eq!(entry(database, "/w/src/c.cpp", false), Ok(None));
        assert!(entry("[", "/w/src/c.cpp", false).is_err());
    }

    #[test]
    fn turns_nvcc_and_msvc_commands_into_ones_that_print_assembly() {
        let words = |text: &str| split(text, true);
        let nvcc = words("nvcc -std=c++17 --generate-code=arch=compute_80,code=[compute_80,sm_80] -gencode arch=compute_90,code=sm_90 -x cu -dc a.cu -o a.o");
        let made = plan(Lang::Cuda, r"C:\w\a.cu", Some((r"C:\w".into(), nvcc)), &[]);
        assert_eq!(made.args, ["-std=c++17", "-arch=compute_80", "-x", "cu", "--ptx", "--generate-line-info", r"C:\w\a.cu"]);
        let (compiler, args) = flags(&words(r#""C:\VS\cl.exe" /nologo /IC:\inc /D X=1 /std:c++20 /O2 /Foa.obj /c a.cpp"#), r"C:\w\a.cpp", r"C:\w");
        assert_eq!((compiler, args), (None, vec![r"-IC:\inc".into(), "-DX=1".into(), "-std=c++20".into(), "-O2".into()]));
    }

    #[test]
    fn a_running_compile_stops_when_it_is_cancelled() {
        let dir = std::env::temp_dir().join(format!("halo-asm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (program, args) = if cfg!(windows) { ("cmd", vec!["/c", "ping", "-n", "30", "127.0.0.1", ">nul", "&", "rem"]) } else { ("sh", vec!["-c", "sleep 30"]) };
        let plan = Plan { dir: dir.to_string_lossy().into_owned(), compilers: vec![program.into()], args: args.into_iter().map(str::to_owned).collect() };
        let started = std::time::Instant::now();
        let control = Arc::<Control>::default();
        let other = control.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            if let Some(job) = other.stop() {
                job.kill(false);
            }
        });
        assert!(run(&plan, Lang::Cpp, &dir.join("a.cpp"), &control).is_none());
        stopper.join().unwrap();
        assert!(run(&plan, Lang::Cpp, &dir.join("a.cpp"), &control).is_none(), "a compile cancelled before it starts ends at once");
        assert!(started.elapsed() < Duration::from_secs(10));
        let missing = Plan { compilers: vec!["halo-no-such-compiler".into()], ..plan };
        let error = run(&missing, Lang::Cuda, &dir.join("a.cu"), &Control::default()).unwrap().unwrap_err();
        assert!(error.starts_with("halo-no-such-compiler, the compiler named in compile_commands.json, was not found"), "{error}");
        assert_eq!(absent(&super::plan(Lang::Cuda, "/a.cu", None, &[]), Lang::Cuda), Lang::Cuda.missing());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn flags_that_write_files_are_dropped() {
        let kept = |command: &str| flags(&split(command, false), "/w/a.cpp", "/w").1;
        let writing = "g++ -Wp,-MMD,wp.d -Wp,-D_FORTIFY_SOURCE=2 -oobj.o -MFdep.d -MTx -MF d -save-temps=obj -ftime-trace=t.json -gsplit-dwarf --coverage -fprofile-arcs -fdump-tree-all -dumpdir x -Wa,-al=l.txt -Xlinker -Map=m -Iinc -fopenmp -march=native a.cpp";
        assert_eq!(kept(writing), ["-D_FORTIFY_SOURCE=2", "-Iinc", "-fopenmp", "-march=native"]);
        assert_eq!(kept("nvcc --keep --keep-dir k -Xcompiler -Wall,-save-temps -Xcompiler=-MD -optf a.rsp -O3 a.cpp"), ["-Xcompiler=-Wall", "-optf", "a.rsp", "-O3"]);
        assert_eq!(kept("clang-cl-18 /Foa.obj /Fdx.pdb /DX /c a.cpp"), ["-DX"]);
    }

    #[test]
    fn a_rust_file_with_a_main_function_is_a_program() {
        assert_eq!(crate_type("use std::fmt;\n\nfn main() {\n}\n"), "--crate-type=bin");
        assert_eq!(crate_type("#[tokio::main]\nasync fn main() {}"), "--crate-type=bin");
        assert_eq!(crate_type("mod a {\n    fn main() {}\n}\npub fn mainly() {}"), "--crate-type=lib");
        let args = plan(Lang::Rust, "/w/main.rs", None, &["--edition=2024".into(), "--crate-type=bin".into()]).args;
        assert!(args.contains(&"--emit=asm".to_owned()) && args.ends_with(&["--crate-type=bin".to_owned(), "/w/main.rs".to_owned()]));
    }

    #[test]
    fn only_metadata_sections_are_hidden() {
        for name in [".note.GNU-stack", "\".note.gnu.property\"", ".debug_info", ".debug$S", ".comment", ".eh_frame", ".xdata$f", ".llvm_addrsig", ".llvmbc", "__DWARF"] {
            assert!(metadata(name), "{name}");
        }
        for name in [".text.add_note", ".text._ZN4demo5debug17h0E", ".text$comment", ".rodata.llvm_names", ".notebook", "__TEXT"] {
            assert!(!metadata(name), "{name}");
        }
        let asm = "\t.section\t.text.add_note,\"ax\",@progbits\nadd_note:\n\tret\n\t.section\t.note.GNU-stack,\"\",@progbits\nhidden:\n\t.long 1\n";
        assert_eq!(lines(&listing(asm, "a.c", "")), [("add_note:", None), ("    ret", None)]);
    }

    #[test]
    fn a_compile_leaves_no_files_behind() {
        let folder = Folder::new().unwrap();
        let path = folder.0.clone();
        std::fs::write(path.join("out.s"), "x").unwrap();
        std::fs::write(path.join("a.gcno"), "x").unwrap();
        drop(folder);
        assert!(!path.exists());
    }

    #[test]
    fn files_of_an_interrupted_compile_are_swept_later() {
        let temp = std::env::temp_dir().join(format!("halo-asmsweep-{}", std::process::id()));
        let left = temp.join(format!("{TEMP}1-0"));
        std::fs::create_dir_all(&left).unwrap();
        std::fs::write(left.join("out.s"), "x").unwrap();
        std::fs::write(temp.join("other.s"), "x").unwrap();
        sweep(&temp, LEFT_BEHIND);
        assert!(left.exists(), "a compile that may still run keeps its folder");
        std::thread::sleep(Duration::from_millis(50));
        sweep(&temp, Duration::ZERO);
        assert!(!left.exists() && temp.join("other.s").exists());
        std::fs::remove_dir_all(&temp).unwrap();
    }
}
