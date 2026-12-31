use super::buffer::Document;
use crate::theme::Theme;
use crate::ui;
use eframe::egui::{self, Color32};
use ropey::Rope;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

const MAX_TEXT: u64 = 2 << 30;
const MAX_JSON: u64 = 256 << 20;
const MAX_LINE: u64 = 1 << 20;
const MAX_PLACES: usize = 1_000_000;
const MAX_STATES: usize = 64;
const PERF_LIMIT: Duration = Duration::from_secs(300);
const STOPPED: &str = "The profile was not read to the end.";
const UNKNOWN: &str = "Halo opens perf.data files, perf script text, collapsed stacks and .cpuprofile files.";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cost {
    pub own: f64,
    pub total: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Heat {
    pub line: usize,
    pub cost: Cost,
    pub function: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Frame {
    name: String,
    place: Option<(String, usize)>,
}

#[derive(Default)]
struct Wanted<'a> {
    any: Cost,
    owners: HashMap<&'a str, Cost>,
    crates: HashSet<&'a str>,
}

#[derive(Debug, Default)]
pub struct Profile {
    samples: u64,
    weight: f64,
    files: HashMap<String, HashMap<usize, Cost>>,
    names: HashMap<String, Cost>,
    places: usize,
}

impl Cost {
    fn plus(self, other: Self) -> Self {
        Self { own: self.own + other.own, total: self.total + other.total }
    }
}

impl Profile {
    fn add(&mut self, frames: &[Frame], weight: f64, samples: u64) {
        if frames.is_empty() || !weight.is_finite() || weight <= 0.0 {
            return;
        }
        self.samples = self.samples.saturating_add(samples);
        self.weight += weight;
        let mut seen = HashSet::new();
        for (index, frame) in frames.iter().enumerate() {
            let first = seen.insert(frame.place.as_ref().map_or((frame.name.as_str(), 0), |(file, line)| (file.as_str(), *line)));
            if !first || self.places >= MAX_PLACES {
                continue;
            }
            let cost = match &frame.place {
                Some((file, line)) => match self.files.get_mut(file) {
                    Some(lines) => lines.entry(*line).or_insert_with(|| { self.places += 1; Cost::default() }),
                    None => {
                        self.places += 1;
                        self.files.entry(file.clone()).or_default().entry(*line).or_default()
                    }
                },
                None if frame.name.is_empty() => continue,
                None => self.names.entry(frame.name.clone()).or_insert_with(|| { self.places += 1; Cost::default() }),
            };
            cost.total += weight;
            if index == 0 {
                cost.own += weight;
            }
        }
    }

    fn hottest(&self) -> Option<(String, f64)> {
        let lines = self.files.iter().flat_map(|(file, lines)| lines.iter().map(move |(line, cost)| (format!("{}:{line}", file.rsplit(['/', '\\']).next().unwrap_or(file)), cost.own)));
        let names = self.names.iter().map(|(name, cost)| (name.clone(), cost.own));
        lines.chain(names).max_by(|a, b| a.1.total_cmp(&b.1)).map(|(name, own)| (name, own / self.weight * 100.0))
    }

    fn share(&self, cost: Cost) -> Cost {
        Cost { own: cost.own / self.weight * 100.0, total: cost.total / self.weight * 100.0 }
    }

    fn lines(&self, path: &Path, buf: &Document) -> Vec<Heat> {
        let mut found: HashMap<usize, Heat> = HashMap::new();
        if !self.names.is_empty() {
            for (line, cost) in self.functions(path, buf) {
                found.insert(line, Heat { line, cost: self.share(cost), function: true });
            }
        }
        let target = clean(&crate::wsl::shell_path(path));
        let best = self.files.keys().map(|file| (likeness(&clean(file), &target), file)).filter(|f| f.0 > 0).max();
        for (line, cost) in best.and_then(|(_, file)| self.files.get(file)).into_iter().flatten() {
            if (1..=buf.lines()).contains(line) {
                found.insert(line - 1, Heat { line: line - 1, cost: self.share(*cost), function: false });
            }
        }
        let mut list: Vec<Heat> = found.into_values().collect();
        list.sort_by_key(|heat| heat.line);
        list
    }

    fn functions(&self, path: &Path, buf: &Document) -> Vec<(usize, Cost)> {
        let short: Vec<(Vec<String>, bool, Cost)> = self.names.iter().map(|(name, cost)| (segments(name), !name.starts_with('<') && !name.contains("<impl "), *cost)).collect();
        let mut wanted: HashMap<&str, Wanted> = HashMap::new();
        for (parts, plain, cost) in &short {
            let Some((last, rest)) = parts.split_last() else { continue };
            let want = wanted.entry(last.as_str()).or_default();
            let Some(owner) = rest.last() else {
                want.any = want.any.plus(*cost);
                continue;
            };
            let sum = want.owners.entry(owner.as_str()).or_default();
            *sum = sum.plus(*cost);
            if *plain && rest.len() == 1 && !["std", "core", "alloc"].contains(&owner.as_str()) {
                want.crates.insert(owner.as_str());
            }
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let rust = path.extension().is_some_and(|ext| ext == "rs");
        let root = matches!(stem.as_str(), "main" | "lib");
        let folder = path.ancestors().skip(1).filter_map(Path::file_name).find(|name| !root || *name != "src").filter(|_| root || stem == "mod");
        let folder = folder.map(|name| name.to_string_lossy().replace('-', "_"));
        let guess = rust && root && !short.iter().any(|(parts, ..)| parts.len() > 1 && parts.first() == folder.as_ref());
        let text = buf.rope.to_string();
        let known: HashSet<&str> = words(&text).collect();
        let mut above: Vec<(usize, &str)> = vec![];
        let mut found = vec![];
        for (at, line) in text.lines().enumerate() {
            let bare = line.trim();
            if bare.is_empty() || bare.starts_with(['#', '/', '*', '{']) || ["public:", "private:", "protected:"].contains(&bare) {
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            while above.last().is_some_and(|(depth, _)| *depth >= indent) {
                above.pop();
            }
            if let Some((name, want)) = defines(line).and_then(|name| wanted.get_key_value(name)) {
                let before = bare.split(*name).next().unwrap_or_default().trim_end();
                let before = if before.ends_with("::") || before.starts_with("func (") { before } else { "" };
                let around = above.iter().rev().take(16).map(|(_, line)| *line);
                let scope: HashSet<&str> = around.chain([before]).flat_map(words).filter(|word| !word.is_empty()).collect();
                let owners: Vec<&str> = scope.iter().copied().filter(|word| want.owners.contains_key(word)).collect();
                found.push((at, *name, want, owners, scope.is_empty()));
            }
            above.push((indent, line));
        }
        let taken: HashSet<(&str, &str)> = found.iter().flat_map(|(_, name, _, owners, _)| owners.iter().map(move |owner| (*name, *owner))).collect();
        let mut free: HashMap<&str, Cost> = HashMap::new();
        let mut out = vec![];
        for (at, name, want, owners, bare) in &found {
            let mut sum = owners.iter().fold(want.any, |sum, owner| sum.plus(want.owners[owner]));
            if *bare {
                sum = sum.plus(*free.entry(*name).or_insert_with(|| {
                    let sole = want.crates.iter().next().filter(|_| guess && want.crates.len() == 1);
                    let fits = |owner: &str| owner == stem || Some(owner) == folder.as_deref() || Some(owner) == sole.copied() || known.contains(owner);
                    want.owners.iter().filter(|(owner, _)| !taken.contains(&(*name, **owner)) && fits(owner)).fold(Cost::default(), |sum, (_, cost)| sum.plus(*cost))
                }));
            } else if let Some(cost) = want.owners.get(stem.as_str()).filter(|_| !rust && !taken.contains(&(*name, stem.as_str()))) {
                sum = sum.plus(*cost);
            }
            if sum.total > 0.0 {
                sum.total = sum.total.min(self.weight);
                out.push((*at, sum));
            }
        }
        out
    }
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
}

fn clean(path: &str) -> String {
    let url = path.strip_prefix("file://").map(|rest| crate::live_server::decode(rest).unwrap_or_else(|| rest.to_owned()));
    let path = url.as_deref().unwrap_or(path).replace('\\', "/");
    let path = if path.as_bytes().get(2) == Some(&b':') { path.trim_start_matches('/').to_owned() } else { path };
    let path = path.trim_start_matches("./").to_owned();
    if cfg!(windows) { path.to_lowercase() } else { path }
}

fn likeness(file: &str, target: &str) -> usize {
    if file == target {
        return usize::MAX;
    }
    let shared = file.split('/').rev().zip(target.split('/').rev()).take_while(|(a, b)| a == b && !a.is_empty()).count();
    let whole = !file.starts_with('/') && file.as_bytes().get(1) != Some(&b':') && shared == file.split('/').count();
    if whole || shared >= 3 { shared } else { 0 }
}

fn outside(text: &str, mark: &str) -> Option<usize> {
    let (mut depth, mut last) = (0usize, ' ');
    for (at, c) in text.char_indices() {
        if depth == 0 && text[at..].starts_with(mark) {
            return Some(at);
        }
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' if last == '-' => {}
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        last = c;
    }
    None
}

fn implementor(name: &str) -> Option<(&str, &str)> {
    let open = if name.starts_with('<') { 0 } else { name.find("::<impl ")? + 2 };
    let inner = &name[open + 1..];
    let close = outside(inner, ">::")?;
    let (kind, rest) = (&inner[..close], &inner[close + 1..]);
    let kind = match kind.strip_prefix("impl ") {
        Some(kind) => outside(kind, " for ").map_or(kind, |at| &kind[at + 5..]),
        None => outside(kind, " as ").map_or(kind, |at| &kind[..at]),
    };
    Some((kind, rest))
}

fn segments(name: &str) -> Vec<String> {
    let name = name.split("+0x").next().unwrap_or_default().trim_end_matches("_[k]").trim_end_matches("_[j]");
    let name = [".constprop.", ".isra.", ".part.", ".cold", ".lto_priv.", ".llvm."].iter().fold(name, |name, mark| name.split(mark).next().unwrap_or_default());
    match implementor(name) {
        Some((kind, rest)) => [path_parts(kind), path_parts(rest)].concat(),
        None => path_parts(name),
    }
}

fn path_parts(name: &str) -> Vec<String> {
    let name = name.replace("(anonymous namespace)::", "").replace("(*", "");
    let (mut out, mut depth, mut before) = (String::new(), 0usize, ' ');
    for c in name.chars() {
        match c {
            '<' | '{' => depth += 1,
            '>' if before == '-' => {}
            '>' | '}' => depth = depth.saturating_sub(1),
            '(' if depth == 0 && !out.trim().is_empty() => break,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
        before = c;
    }
    let last = out.split_whitespace().last().unwrap_or_default();
    let hash = |part: &str| part.len() == 17 && part.starts_with('h') && part[1..].bytes().all(|b| b.is_ascii_hexdigit());
    last.split([':', '.', '`', '$']).map(|part| part.trim_matches(|c: char| !c.is_alphanumeric() && c != '_')).filter(|part| !part.is_empty() && !hash(part)).map(str::to_owned).collect()
}

fn defines(line: &str) -> Option<&str> {
    const KEYWORDS: [&str; 5] = ["fn", "def", "func", "function", "sub"];
    const OTHER: [&str; 14] = ["return", "else", "if", "for", "while", "switch", "case", "new", "throw", "await", "delete", "goto", "using", "typedef"];
    let line = line.trim();
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut from = 0;
    for word in line.split_whitespace().take(8) {
        let at = from + line[from..].find(word)?;
        from = at + word.len();
        if KEYWORDS.contains(&word) {
            let mut rest = line[from..].trim_start();
            if word == "func" && rest.starts_with('(') {
                rest = rest.split_once(')')?.1.trim_start();
            }
            let end = rest.find(|c| !ident(c)).unwrap_or(rest.len());
            return (end > 0).then(|| &rest[..end]);
        }
    }
    if line.ends_with([';', ',']) || line.starts_with(['/', '*', '#']) {
        return None;
    }
    let head = line.split('(').next().filter(|head| head.len() < line.len())?.trim_end();
    let start = head.rfind(|c| !ident(c)).map_or(0, |at| at + head[at..].chars().next().map_or(1, char::len_utf8));
    let (before, name) = head.split_at(start);
    let typed = !before.trim().is_empty() && before.chars().all(|c| ident(c) || c.is_whitespace() || "*&:<>~,[]".contains(c));
    let keyword = before.split_whitespace().next().is_some_and(|word| OTHER.contains(&word)) || OTHER.contains(&name);
    (typed && !keyword && !name.is_empty()).then_some(name)
}

fn place(text: &str) -> Option<(String, usize)> {
    let (file, line) = text.split(" (discriminator").next()?.trim().rsplit_once(':')?;
    let number = |text: &str| text.parse::<usize>().ok().filter(|line| *line > 0);
    let last = number(line)?;
    let (file, line) = file.rsplit_once(':').and_then(|(file, line)| Some((file, number(line)?))).unwrap_or((file, last));
    (!file.is_empty() && !file.starts_with('?') && !file.ends_with(':')).then(|| (file.to_owned(), line))
}

fn collapsed_frame(text: &str) -> Frame {
    let text = text.trim();
    if let Some((name, inner)) = text.strip_suffix(')').and_then(|t| t.rsplit_once(" (")) {
        return Frame { name: name.to_owned(), place: place(inner) };
    }
    let (name, last) = text.rsplit_once(' ').unwrap_or(("", text));
    match place(last).filter(|(file, _)| file.contains(['.', '/', '\\'])) {
        Some(place) => Frame { name: name.to_owned(), place: Some(place) },
        None => Frame { name: text.to_owned(), place: None },
    }
}

fn collapsed(line: &str) -> Option<(Vec<Frame>, f64)> {
    let (stack, count) = line.trim_end().rsplit_once(' ')?;
    let count: f64 = count.parse().ok()?;
    let frames: Vec<Frame> = stack.split(';').rev().map(collapsed_frame).collect();
    (!stack.trim().is_empty()).then_some((frames, count))
}

fn symbol(text: &str) -> Option<Frame> {
    let (address, rest) = text.trim().split_once(' ')?;
    if address.is_empty() || !address.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let name = rest.trim().rsplit_once(" (").map_or(rest.trim(), |(name, _)| name);
    let name = name.rsplit_once("+0x").map_or(name, |(name, _)| name);
    Some(Frame { name: if name == "[unknown]" { String::new() } else { name.to_owned() }, place: None })
}

fn event(line: &str) -> Option<(f64, &str)> {
    let mut from = 0;
    let mut timed = false;
    let mut weight = 1.0;
    for word in line.split_whitespace() {
        let at = from + line[from..].find(word)?;
        from = at + word.len();
        match word.strip_suffix(':') {
            Some(time) if !timed && time.contains('.') && time.parse::<f64>().is_ok() => timed = true,
            Some(_) if timed => return Some((weight, &line[from..])),
            None if timed => weight = word.parse().unwrap_or(1.0),
            _ => {}
        }
    }
    None
}

#[derive(Default)]
struct Script {
    open: bool,
    weight: f64,
    frames: Vec<Frame>,
}

impl Script {
    fn line(&mut self, line: &str, into: &mut Profile) {
        if line.trim().is_empty() {
            return self.finish(into);
        }
        if line.starts_with('#') {
            return;
        }
        let header = event(line);
        if !line.starts_with([' ', '\t']) || header.is_some() {
            self.finish(into);
            if let Some((weight, rest)) = header {
                (self.open, self.weight) = (true, weight);
                self.frames.extend(symbol(rest));
            }
            return;
        }
        if !self.open {
            return;
        }
        match symbol(line) {
            Some(frame) if self.frames.len() < 4096 => self.frames.push(frame),
            Some(_) => {}
            None => {
                if let (Some(last), Some(found)) = (self.frames.last_mut().filter(|f| f.place.is_none()), place(line)) {
                    last.place = Some(found);
                }
            }
        }
    }

    fn finish(&mut self, into: &mut Profile) {
        if std::mem::take(&mut self.open) {
            into.add(&self.frames, self.weight, 1);
        }
        self.frames.clear();
    }
}

fn read_text(mut from: impl BufRead, cancel: &AtomicBool) -> std::io::Result<Profile> {
    let mut profile = Profile::default();
    let mut script = Script::default();
    let mut folded = None;
    let mut bytes = vec![];
    loop {
        bytes.clear();
        if cancel.load(Ordering::Relaxed) || from.by_ref().take(MAX_LINE).read_until(b'\n', &mut bytes)? == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&bytes);
        let line = line.trim_end_matches(['\n', '\r']);
        if folded.is_none() && !line.trim().is_empty() && !line.starts_with('#') {
            folded = Some(event(line).is_none() && collapsed(line).is_some());
        }
        match folded {
            Some(true) => {
                if let Some((frames, weight)) = collapsed(line) {
                    profile.add(&frames, weight, (weight.round() as u64).max(1));
                }
            }
            _ => script.line(line, &mut profile),
        }
    }
    script.finish(&mut profile);
    Ok(profile)
}

fn read_cpuprofile(text: &[u8]) -> Result<Profile, String> {
    let root: Value = serde_json::from_slice(text).map_err(|e| format!("The profile is damaged: {e}"))?;
    let nodes = root["nodes"].as_array().ok_or(UNKNOWN)?;
    let mut parents: HashMap<u64, usize> = HashMap::new();
    for (index, node) in nodes.iter().enumerate() {
        for child in node["children"].as_array().into_iter().flatten().filter_map(Value::as_u64) {
            parents.insert(child, index);
        }
    }
    let frame = |node: &Value, line: Option<u64>| {
        let call = &node["callFrame"];
        let line = line.or_else(|| call["lineNumber"].as_i64().and_then(|l| u64::try_from(l + 1).ok())).filter(|l| *l > 0);
        let place = call["url"].as_str().filter(|url| !url.is_empty()).and_then(|url| Some((url.to_owned(), line? as usize)));
        Frame { name: String::new(), place }
    };
    let mut profile = Profile::default();
    for node in nodes {
        let hits = node["hitCount"].as_u64().unwrap_or(0);
        if hits == 0 || node["callFrame"]["functionName"] == "(idle)" {
            continue;
        }
        let mut above = vec![];
        let mut at = node["id"].as_u64().and_then(|id| parents.get(&id));
        while let Some(index) = at.filter(|_| above.len() < 4096) {
            above.push(frame(&nodes[*index], None));
            at = nodes[*index]["id"].as_u64().and_then(|id| parents.get(&id));
        }
        let mut left = hits;
        for tick in node["positionTicks"].as_array().into_iter().flatten() {
            let ticks = tick["ticks"].as_u64().unwrap_or(0).min(left);
            left -= ticks;
            profile.add(&[&[frame(node, tick["line"].as_u64())][..], &above].concat(), ticks as f64, ticks);
        }
        profile.add(&[&[frame(node, None)][..], &above].concat(), left as f64, left);
    }
    Ok(profile)
}

fn perf(path: &Path, args: &[&str], cancel: &Arc<AtomicBool>) -> Result<Profile, String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let linux = crate::wsl::parse(path).is_some();
    if cfg!(windows) && !linux {
        return Err("perf.data can be read only where perf runs: open it in a WSL folder, or save the output of \"perf script\" and open that.".into());
    }
    let mut list: Vec<String> = ["script", "-i"].map(str::to_owned).to_vec();
    list.push(crate::wsl::shell_path(path));
    list.extend(args.iter().map(|a| (*a).to_owned()));
    let (program, list) = match linux {
        true => crate::wsl::wrap(Some(dir), "timeout", &[vec![(PERF_LIMIT.as_secs() + 5).to_string(), "perf".into()], list].concat()),
        false => ("perf".to_owned(), list),
    };
    let mut command = crate::terminal::hidden_command(&program);
    command.args(list);
    if !linux {
        command.current_dir(dir);
    }
    follow(command, PERF_LIMIT, cancel)
}

fn follow(mut command: std::process::Command, limit: Duration, cancel: &Arc<AtomicBool>) -> Result<Profile, String> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("perf could not be started: {e}"))?;
    let errors = child.stderr.take().map(|mut from| {
        std::thread::spawn(move || {
            let mut text = vec![];
            let _ = from.by_ref().take(64 << 10).read_to_end(&mut text);
            let _ = std::io::copy(&mut from, &mut std::io::sink());
            String::from_utf8_lossy(&text).replace('\0', "")
        })
    });
    let (from, flag) = (child.stdout.take().ok_or("perf could not be read.")?, cancel.clone());
    let reader = std::thread::spawn(move || read_text(BufReader::new(from).take(MAX_TEXT), &flag));
    let start = Instant::now();
    let status = loop {
        let ended = if reader.is_finished() { child.try_wait().map_err(|e| e.to_string())? } else { None };
        if let Some(status) = ended {
            break status;
        }
        let late = start.elapsed() >= limit;
        if late || cancel.load(Ordering::Relaxed) {
            super::asm::stop(&mut child);
            return Err(if late { format!("perf took longer than {} minutes.", limit.as_secs() / 60) } else { STOPPED.into() });
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let errors = errors.and_then(|thread| thread.join().ok()).unwrap_or_default();
    let profile = reader.join().map_err(|_| STOPPED)?.map_err(|e| e.to_string())?;
    if profile.samples > 0 {
        return Ok(profile);
    }
    let reason = errors.lines().map(str::trim).find(|line| !line.is_empty()).map_or_else(|| format!("it ended with {status}"), str::to_owned);
    Err(format!("perf script found no samples: {reason}"))
}

fn read(path: &Path, cancel: &Arc<AtomicBool>) -> Result<Profile, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut from = BufReader::with_capacity(1 << 16, file);
    let head = from.fill_buf().map_err(|e| e.to_string())?;
    if head.starts_with(b"PERFILE2") || head.starts_with(b"2ELIFREP") {
        let dir = path.parent().unwrap_or(Path::new("."));
        if !crate::trust::trusted(dir) {
            return Err("Halo runs perf only in a trusted folder. Trust the folder with Manage Workspace Trust, then open the profile again.".into());
        }
        return perf(path, &["-F", "+srcline", "--full-source-path"], cancel).or_else(|e| if cancel.load(Ordering::Relaxed) { Err(e) } else { perf(path, &[], cancel) });
    }
    let profile = match head.iter().find(|b| !b.is_ascii_whitespace()) {
        Some(b'{') if size > MAX_JSON => return Err(format!("The file is larger than {} MB.", MAX_JSON >> 20)),
        Some(b'{') => {
            let mut text = vec![];
            from.take(MAX_JSON).read_to_end(&mut text).map_err(|e| e.to_string())?;
            read_cpuprofile(&text)?
        }
        _ if size > MAX_TEXT => return Err(format!("The file is larger than {} GB.", MAX_TEXT >> 30)),
        _ => read_text(from, cancel).map_err(|e| e.to_string())?,
    };
    match profile.samples {
        0 => Err(format!("The file has no samples that Halo can read. {UNKNOWN}")),
        _ => Ok(profile),
    }
}

pub fn looks_like(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    name == "perf.data" || [".perf", ".folded", ".collapsed", ".cpuprofile"].iter().any(|end| name.ends_with(end))
}

type Loading = (PathBuf, Receiver<Result<Profile, String>>, crate::notifications::Progress, Arc<AtomicBool>);

struct Tints {
    version: u64,
    rope: Rope,
    heat: Vec<Heat>,
    before: Vec<(u64, Vec<Heat>)>,
}

#[derive(Default)]
pub struct Shown {
    loading: Option<Loading>,
    profile: Option<Profile>,
    cache: HashMap<PathBuf, Tints>,
}

impl Shown {
    pub fn open(&mut self, path: PathBuf, ctx: &egui::Context) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if let Some((_, _, progress, cancel)) = self.loading.take() {
            cancel.store(true, Ordering::Relaxed);
            progress.done("Stopped reading the last profile to open another one.");
        }
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let (from, ctx, flag) = (path.clone(), ctx.clone(), cancel.clone());
        std::thread::spawn(move || {
            let _ = tx.send(read(&from, &flag));
            ctx.request_repaint();
        });
        self.loading = Some((path, rx, ui::progress(format!("Reading the profile {name}")), cancel));
    }

    pub fn poll(&mut self) {
        let Some((_, rx, ..)) = &self.loading else { return };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The file could not be read.".into()),
            Ok(result) => result,
        };
        let Some((path, _, progress, _)) = self.loading.take() else { return };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match result {
            Ok(profile) => {
                let hot = profile.hottest().map_or(String::new(), |(place, share)| format!(" Hottest: {place} ({share:.1}%)."));
                progress.done(format!("{name}: {} samples. Hot lines are tinted beside their line numbers.{hot}", profile.samples));
                self.cache.clear();
                self.profile = Some(profile);
            }
            Err(error) => progress.failed(format!("The profile {name} could not be opened. {error}")),
        }
    }

    pub fn clear(&mut self) -> bool {
        self.cache.clear();
        self.profile.take().is_some()
    }

    pub fn shift(&mut self, path: &Path, edited: usize, delta: isize, buf: &Document) {
        let version = buf.version;
        let Some(tints) = self.cache.get_mut(path) else { return };
        let last = std::mem::replace(&mut tints.version, version);
        let old = std::mem::replace(&mut tints.rope, buf.rope.clone());
        if delta == 0 {
            return;
        }
        if tints.before.len() >= MAX_STATES {
            tints.before.remove(0);
        }
        tints.before.push((last, tints.heat.clone()));
        if let Some((_, heat)) = tints.before.iter().rev().find(|state| state.0 == version) {
            tints.heat.clone_from(heat);
            return;
        }
        let line = |rope: &Rope, at: usize| rope.get_line(at).map(|line| line.to_string().trim().to_owned()).unwrap_or_default();
        let (first, now) = (line(&old, edited), line(&buf.rope, edited));
        let far = edited + delta.unsigned_abs();
        if delta > 0 {
            let pushed = first != now && first == line(&buf.rope, far);
            for heat in tints.heat.iter_mut().filter(|heat| heat.line > edited || pushed && heat.line == edited) {
                heat.line += delta.unsigned_abs();
            }
            return;
        }
        let replaced = now == line(&old, far);
        let kept = now == first && !replaced;
        let gone = replaced || !kept && tints.heat.iter().any(|heat| heat.line == far);
        tints.heat.retain(|heat| heat.line < edited || heat.line == edited && !gone || heat.line == far && !kept || heat.line > far);
        for heat in tints.heat.iter_mut().filter(|heat| heat.line >= far) {
            heat.line -= delta.unsigned_abs();
        }
    }

    pub fn lines(&mut self, path: Option<&Path>, buf: &Document) -> &[Heat] {
        let (Some(profile), Some(path)) = (&self.profile, path.filter(|_| !buf.large)) else { return &[] };
        if !self.cache.contains_key(path) {
            self.cache.insert(path.to_path_buf(), Tints { version: buf.version, rope: buf.rope.clone(), heat: profile.lines(path, buf), before: vec![] });
        }
        &self.cache[path].heat
    }
}

impl Heat {
    pub fn color(&self, theme: &Theme) -> Color32 {
        let hot = (self.cost.own as f32 / 25.0).clamp(0.0, 1.0).sqrt();
        match self.cost.own > 0.0 {
            true => ui::with_alpha(ui::mix(theme.warning, theme.error, hot), 0.18 + 0.5 * hot),
            false => ui::with_alpha(theme.warning, 0.08 + 0.1 * (self.cost.total as f32 / 100.0).clamp(0.0, 1.0)),
        }
    }

    pub fn tip(&self) -> String {
        let what = if self.function { "function" } else { "line" };
        format!("{:.1}% of samples in this {what}, {:.1}% with the calls it makes", self.cost.own, self.cost.total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "# captured\napp 12 100.5:     300 cycles:u: \n\t    55d0 work+0x12 (/w/app)\n  /w/src/main.c:7\n\t    55e0 main+0x4 (/w/app)\n  /w/src/main.c:12\n\napp 12 [001] 100.6:     100 cycles:u: \n\t    55e4 main+0x8 (/w/app)\n  /w/src/main.c:12\n\t    7f00 [unknown] (/lib/libc.so)\n\n";

    fn text(text: &str) -> Profile {
        read_text(text.as_bytes(), &AtomicBool::new(false)).unwrap()
    }

    fn doc(text: &str) -> Document {
        Document::from_text(text, "x".into())
    }

    #[test]
    fn reads_perf_script_with_periods_and_source_lines() {
        let profile = text(SCRIPT);
        assert_eq!((profile.samples, profile.weight), (2, 400.0));
        assert_eq!(profile.hottest(), Some(("main.c:7".to_owned(), 75.0)));
        let lines = profile.lines(Path::new("/w/src/main.c"), &doc(&"x\n".repeat(20)));
        assert_eq!(lines, [
            Heat { line: 6, cost: Cost { own: 75.0, total: 75.0 }, function: false },
            Heat { line: 11, cost: Cost { own: 25.0, total: 100.0 }, function: false },
        ]);
        assert!(lines[0].tip().starts_with("75.0% of samples in this line"));
        assert!(profile.lines(Path::new("/w/src/other.c"), &doc("x\n")).is_empty());
        let flat = text("app 1 5.5: 7 cycles: ffff main+0x1 (/w/app)\napp 1 5.6: 3 cycles: fffe work+0x1 (/w/app)\n");
        assert_eq!((flat.samples, flat.names["main"].own), (2, 7.0));
    }

    #[test]
    fn reads_collapsed_stacks_with_and_without_lines() {
        let spy = text("main (app.py:3);work (app.py:9) 30\nmain (app.py:3) 10\nmain (app.py:3);main (app.py:3) 10\n");
        let lines = spy.lines(Path::new("/x/app.py"), &doc(&"x\n".repeat(9)));
        assert_eq!(lines.iter().map(|h| (h.line, h.cost.own, h.cost.total)).collect::<Vec<_>>(), [(2, 40.0, 100.0), (8, 60.0, 60.0)]);
        let folded = text("app;main;Shape::area(int) 3\napp;main;crate::other::Thing::area::h0123456789abcdef 1\n");
        let source = doc("int main() {\n  area(2);\n}\nint Shape::area(int x) {\n}\n");
        let lines = folded.lines(Path::new("/x/shape.cc"), &source);
        assert_eq!(lines.iter().map(|h| (h.line, h.cost.own, h.cost.total, h.function)).collect::<Vec<_>>(), [(0, 0.0, 100.0, true), (3, 75.0, 75.0, true)]);
    }

    #[test]
    fn finds_function_definitions_but_not_calls() {
        let found = ["pub fn work(x: u8) {", "def run(self):", "func (r *Tree) Walk() {", "static int *find(const char *s)", "async function load() {", "void Foo::bar() const {"].map(defines);
        assert_eq!(found, [Some("work"), Some("run"), Some("Walk"), Some("find"), Some("load"), Some("bar")]);
        for line in ["return work(x)", "} else if (x) {", "work(x);", "x = work(2)", "// int work(int)", "if (ready) {", ""] {
            assert_eq!(defines(line), None, "{line}");
        }
        assert_eq!(segments("<alloc::vec::Vec<T> as Trait>::push::h0123456789abcdef"), ["alloc", "vec", "Vec", "push"]);
        assert_eq!(segments("app::main::{{closure}}"), ["app", "main"]);
        assert_eq!(segments("work.constprop.0"), ["work"]);
        assert_eq!(segments("std::vector<int, std::allocator<int> >::size() const"), ["std", "vector", "size"]);
    }

    #[test]
    fn reads_node_profiles_and_refuses_other_files() {
        let json = br#"{"nodes":[{"id":1,"callFrame":{"functionName":"(root)","url":"","lineNumber":-1},"hitCount":0,"children":[2]},
            {"id":2,"callFrame":{"functionName":"run","url":"file:///w/app.js","lineNumber":0},"hitCount":4,"positionTicks":[{"line":3,"ticks":3}]}]}"#;
        let profile = read_cpuprofile(json).unwrap();
        let lines = profile.lines(Path::new("/w/app.js"), &doc("a\nb\nc\n"));
        assert_eq!(lines.iter().map(|h| (h.line, h.cost.own)).collect::<Vec<_>>(), [(0, 25.0), (2, 75.0)]);
        assert!(read_cpuprofile(b"{\"a\":1}").is_err() && read_cpuprofile(b"{").is_err());
        assert!(read_cpuprofile(br#"{"nodes":[{"id":1,"children":[1],"hitCount":1,"callFrame":{"url":"a.js","lineNumber":1}}]}"#).is_ok());
        assert_eq!(text("hello world\nthis is prose\n").samples, 0);
        assert_eq!(text("").samples, 0);
    }

    #[test]
    fn matches_paths_from_other_places_and_follows_edits() {
        assert_eq!(likeness("/w/a.c", "/w/a.c"), usize::MAX);
        assert_eq!((likeness("src/a.c", "/w/src/a.c"), likeness("a.c", "/w/src/a.c"), likeness("/build/w/src/a.c", "/w/src/a.c")), (2, 1, 3));
        assert_eq!((likeness("/home/x/registry/regex/src/lib.rs", "c:/me/proj/src/lib.rs"), likeness("other/src/lib.rs", "/w/src/lib.rs")), (0, 0));
        assert_eq!((likeness("/build/lib/a.c", "/w/src/a.c"), likeness("lib/a.c", "/w/src/a.c")), (0, 0));
        assert_eq!(clean("file:///C:/w/a.js").to_lowercase(), "c:/w/a.js");
        assert_eq!(clean("file:///w/my%20dir/%C3%A9.js"), "/w/my dir/\u{e9}.js");
        assert_eq!((clean("file:///w/100%.js"), clean("/w/a%20b.js")), ("/w/100%.js".into(), "/w/a%20b.js".into()));
        let path = Path::new("/w/src/main.c");
        let mut shown = Shown { profile: Some(text(SCRIPT)), ..Default::default() };
        let mut buf = doc(&"x\n".repeat(20));
        assert_eq!(shown.lines(Some(path), &buf).len(), 2);
        buf.version = u64::MAX;
        shown.shift(path, 8, 3, &buf);
        assert_eq!(shown.lines(Some(path), &buf).iter().map(|h| h.line).collect::<Vec<_>>(), [6, 14]);
        assert!(shown.clear() && !shown.clear());
        assert!(shown.lines(Some(path), &buf).is_empty());
    }

    #[test]
    fn reads_places_with_and_without_a_column() {
        assert_eq!(place("/w/app.js:7:14"), Some(("/w/app.js".into(), 7)));
        assert_eq!(place("C:\\w\\app.js:7:14"), Some(("C:\\w\\app.js".into(), 7)));
        assert_eq!(place("C:\\w\\app.js:7"), Some(("C:\\w\\app.js".into(), 7)));
        assert_eq!(place("/w/main.c:7 (discriminator 2)"), Some(("/w/main.c".into(), 7)));
        assert_eq!((place("/w/main.c:0"), place("main.c"), place("??:3")), (None, None, None));
        let node = text("main /w/app.js:2:5;run /w/app.js:7:14 50\n");
        assert_eq!(node.lines(Path::new("/w/app.js"), &doc(&"x\n".repeat(9))).iter().map(|h| (h.line, h.cost.own)).collect::<Vec<_>>(), [(1, 0.0), (6, 100.0)]);
        assert_eq!(node.samples, 50);
    }

    #[test]
    fn tints_only_the_definition_in_the_named_type() {
        let lines = |stacks: &str, source: &str| text(stacks).lines(Path::new("/x/lib.rs"), &doc(source)).iter().map(|h| (h.line, h.cost.own)).collect::<Vec<_>>();
        let source = "struct Foo;\nimpl Foo {\n    fn new() {\n    }\n}\nimpl Bar {\n    fn new() {\n    }\n}\nfn new() {}\n";
        assert_eq!(lines("app;app::Foo::new 90\napp;other 10\n", source), [(2, 90.0)]);
        assert_eq!(lines("app;lib::new 1\n", "impl Foo {\n    fn run() {}\n}\nfn new() {}\n"), [(3, 100.0)]);
        assert_eq!(lines("app;Foo::run 1\n", "class Foo\n{\npublic:\n    void run() {}\n};\nclass Bar {\n    void run() {}\n};\n"), [(3, 100.0)]);
        assert_eq!(lines("app;main.Tree.Walk 1\n", "func (r *Tree) Walk() {\n}\nfunc (r *List) Walk() {\n}\n"), [(0, 100.0)]);
        assert_eq!(lines("app;main.(*Tree).Walk 1\n", "func main() {\n}\nfunc (r *Tree) Walk() {\n}\nfunc (r *List) Walk() {\n}\n"), [(2, 100.0)]);
        assert_eq!(lines("app;app::(anonymous namespace)::area(int) 1\n", "namespace app {\nnamespace {\n    int area(int side) {\n    }\n}\n}\n"), [(2, 100.0)]);
    }

    #[test]
    fn brings_tints_back_when_a_cut_is_undone() {
        let path = Path::new("/w/edit.py");
        let mut buf = doc(&"line\n".repeat(30));
        let mut shown = Shown { profile: Some(text("main (edit.py:4) 50\nmain (edit.py:6) 30\nmain (edit.py:8) 20\n")), ..Default::default() };
        let lines = |shown: &mut Shown, buf: &Document| shown.lines(Some(path), buf).iter().map(|h| (h.line, h.cost.own)).collect::<Vec<_>>();
        let all = [(3, 50.0), (5, 30.0), (7, 20.0)];
        assert_eq!(lines(&mut shown, &buf), all);
        let first = buf.version;
        let mut shift = |shown: &mut Shown, line, delta, version| {
            buf.version = version;
            shown.shift(path, line, delta, &buf);
            lines(shown, &buf)
        };
        assert_eq!(shift(&mut shown, 3, -4, u64::MAX - 1), [(3, 20.0)]);
        shift(&mut shown, 9, 0, u64::MAX);
        shift(&mut shown, 9, 0, u64::MAX - 1);
        assert_eq!(shift(&mut shown, 3, 4, first), all);
        assert_eq!(shift(&mut shown, 3, -4, u64::MAX - 1), [(3, 20.0)]);
    }

    #[test]
    fn moves_tints_with_the_text_of_their_line() {
        let path = Path::new("/w/edit.py");
        let source: Vec<String> = (1..=12).map(|n| format!("    line{n}")).collect();
        let after = |stacks: &str, line: usize, delta: isize, range: std::ops::Range<usize>, with: &[&str]| {
            let mut shown = Shown { profile: Some(text(stacks)), ..Default::default() };
            shown.lines(Some(path), &doc(&source.join("\n")));
            let mut edited = source.clone();
            edited.splice(range, with.iter().map(|line| (*line).to_owned()));
            let mut buf = doc(&edited.join("\n"));
            buf.version = u64::MAX;
            shown.shift(path, line, delta, &buf);
            shown.lines(Some(path), &buf).iter().map(|h| h.line).collect::<Vec<_>>()
        };
        let (one, two) = ("main (edit.py:4) 1\n", "main (edit.py:4) 1\nmain (edit.py:9) 1\n");
        assert_eq!(after(one, 3, -5, 3..8, &[]), [0usize; 0]);
        assert_eq!(after(two, 3, -5, 3..8, &[]), [3]);
        assert_eq!(after(two, 3, -5, 4..9, &[]), [3]);
        assert_eq!(after(one, 3, -1, 3..5, &["    line4line5"]), [3]);
        assert_eq!(after(two, 3, 1, 3..4, &["", "    line4"]), [4, 9]);
        assert_eq!(after(two, 3, 1, 3..4, &["    line4", ""]), [3, 9]);
        assert_eq!(after(two, 3, 1, 3..4, &["    li", "ne4"]), [3, 9]);
    }

    #[test]
    fn tints_trait_methods_only_in_the_implementing_type() {
        let source = "impl Draw for Foo {\n    fn draw() {}\n}\nimpl Draw for Bar {\n    fn draw() {}\n}\n";
        for name in ["<app::Foo as app::Draw>::draw", "<app::Foo<fn() -> u8> as app::Draw<app::Bar>>::draw::h0123456789abcdef", "<&mut app::Foo>::draw", "app::art::<impl app::Draw for app::Foo>::draw"] {
            let found = text(&format!("main;{name} 90\n")).lines(Path::new("/x/art.rs"), &doc(source));
            assert_eq!(found.iter().map(|h| h.line).collect::<Vec<_>>(), [1], "{name}");
        }
        assert_eq!(segments("std::vector<int>::push_back(int const&)"), ["std", "vector", "push_back"]);
    }

    #[test]
    fn tints_free_functions_of_crate_roots_and_module_folders() {
        let lines = |stacks: &str, path: &str, source: &str| text(stacks).lines(Path::new(path), &doc(source)).iter().map(|h| h.line).collect::<Vec<_>>();
        let compute = "fn compute() {}\nimpl Foo {\n    fn compute() {}\n}\n";
        let none = [0usize; 0];
        assert_eq!(lines("app::compute 1\n", "/w/my-app/src/main.rs", compute), [0]);
        assert_eq!(lines("my_app::compute 1\nother::compute 1\n", "/w/my-app/src/lib.rs", compute), [0]);
        assert_eq!(lines("my_app::run 1\nother::compute 1\n", "/w/my-app/src/lib.rs", compute), none);
        assert_eq!(lines("app::net::compute 1\n", "/w/app/src/main.rs", compute), none);
        assert_eq!(lines("<u8 as app::Sum>::compute 1\nstd::compute 1\n", "/w/app/src/main.rs", compute), none);
        assert_eq!(lines("app::net::send 1\n", "/w/app/src/net/mod.rs", "pub fn send() {}\nimpl Conn {\n    fn send() {}\n}\n"), [0]);
        assert_eq!(lines("app::disk::send 1\n", "/w/app/src/net/mod.rs", "pub fn send() {}\n"), none);
    }

    #[test]
    fn matches_many_owners_against_many_definitions_quickly() {
        let stacks: String = (0..20_000).map(|n| format!("app::T{n}::new 1\n")).collect();
        let source: String = (0..2_000).map(|n| format!("impl T{n} {{\n    fn new() {{}}\n}}\n")).collect();
        let (profile, buf) = (text(&stacks), doc(&source));
        let start = Instant::now();
        assert_eq!(profile.lines(Path::new("/w/app/src/lib.rs"), &buf).len(), 2_000);
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    }

    #[test]
    fn stops_a_slow_command_and_drops_a_profile_that_is_replaced() {
        let slow = || {
            let (program, args) = if cfg!(windows) { ("ping", vec!["-n", "30", "127.0.0.1"]) } else { ("sleep", vec!["30"]) };
            let mut command = crate::terminal::hidden_command(program);
            command.args(args);
            command
        };
        let start = Instant::now();
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(follow(slow(), Duration::ZERO, &cancel).unwrap_err().contains("longer than"));
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(follow(slow(), PERF_LIMIT, &cancel).unwrap_err(), STOPPED);
        assert!(start.elapsed() < Duration::from_secs(20));
        let path = std::env::temp_dir().join(format!("halo-profile-next-{}.folded", std::process::id()));
        std::fs::write(&path, "a;b 3\n").unwrap();
        let old = Arc::new(AtomicBool::new(false));
        let (_tx, rx) = channel();
        let mut shown = Shown { loading: Some(("old.data".into(), rx, ui::progress("Reading"), old.clone())), ..Default::default() };
        shown.open(path.clone(), &egui::Context::default());
        assert!(old.load(Ordering::Relaxed));
        while shown.loading.is_some() {
            assert!(start.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(5));
            shown.poll();
        }
        assert_eq!(shown.profile.as_ref().unwrap().samples, 3);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn opens_a_file_in_the_background_and_reports_a_bad_one() {
        let on = Arc::new(AtomicBool::new(false));
        let read = |path: &Path| read(path, &on);
        let path = std::env::temp_dir().join(format!("halo-profile-{}.folded", std::process::id()));
        std::fs::write(&path, "a;b 3\n").unwrap();
        assert!(looks_like(&path) && looks_like(Path::new("/x/perf.data")) && !looks_like(Path::new("/x/a.txt")));
        assert_eq!(read(&path).unwrap().samples, 3);
        std::fs::write(&path, b"\0\x01\x02").unwrap();
        assert!(read(&path).unwrap_err().contains("no samples"));
        #[cfg(windows)]
        {
            std::fs::write(&path, b"PERFILE2rest").unwrap();
            assert!(read(&path).unwrap_err().contains("WSL"));
        }
        let _ = std::fs::remove_file(path);
    }
}
