use crate::lsp::Completion;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq)]
pub(super) struct Context {
    pub start: usize,
    pub dir: String,
    pub segment: String,
    pub import: bool,
    pub back: bool,
}

const SCRIPTS: [&str; 8] = ["js", "jsx", "ts", "tsx", "mjs", "cjs", "vue", "svelte"];
const KEYED: [&str; 7] = ["src=", "href=", "url(", "require(", "import(", "from", "#include"];

pub(super) fn context(line: &str, ext: &str) -> Option<Context> {
    let trimmed = line.trim_start();
    if ["//", "/*", "* ", "--", "<!--"].iter().any(|c| trimmed.starts_with(c)) || (trimmed.starts_with('#') && !trimmed.starts_with("#include")) {
        return None;
    }
    let mut open = None;
    for (i, c) in line.char_indices() {
        match open {
            None if matches!(c, '"' | '\'' | '`') => open = Some((c, i + 1)),
            Some((q, _)) if q == c => open = None,
            _ => {}
        }
    }
    let (from, quoted) = match open {
        Some((_, from)) => (from, true),
        None => (line.rfind(|c: char| c.is_whitespace() || "(=,;<>[]{}".contains(c)).map_or(0, |i| i + line[i..].chars().next().map_or(1, char::len_utf8)), false),
    };
    if !quoted && !line[..from].trim_end().ends_with(['(', '=']) {
        return None;
    }
    let token = &line[from..];
    let before = line[..from - usize::from(quoted)].trim_end();    let keyed = KEYED.iter().any(|k| before.ends_with(k)) || (quoted && trimmed.starts_with("import "));
    let prefixed = ["./", "../", "~/", ".\\", "..\\", "~\\"].iter().any(|p| token.starts_with(p));
    let pathy = keyed || prefixed || (quoted && token.contains(['/', '\\']));
    if !pathy || token.contains("://") || token.starts_with("data:") || token.contains(['#', '?']) || (!quoted && token.contains(char::is_whitespace)) {
        return None;
    }
    let script = SCRIPTS.contains(&ext);
    let import = script && quoted && (before.ends_with("from") || before.ends_with("require(") || before.ends_with("import(") || before.trim_start() == "import");
    let cut = token.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let back = token.contains('\\') && !token.contains('/');
    Some(Context { start: from + cut, dir: token[..cut].to_owned(), segment: token[cut..].to_owned(), import, back })
}

pub(super) fn resolve(dir: &str, file_dir: Option<&Path>, root: Option<&Path>, from_root: bool) -> Option<PathBuf> {
    if let Some(rest) = dir.strip_prefix("~/").or_else(|| dir.strip_prefix("~\\")) {
        return Some(dirs::home_dir()?.join(rest));
    }
    if let Some(rest) = dir.strip_prefix(['/', '\\']).filter(|_| from_root && root.is_some()) {
        return root.map(|r| r.join(rest));
    }
    if Path::new(dir).is_absolute() || dir.starts_with(['/', '\\']) {
        return Some(PathBuf::from(dir));
    }
    Some(file_dir.or(root)?.join(dir))
}

type Listing = Arc<Vec<(String, bool)>>;

fn list(dir: &Path) -> Listing {
    static CACHE: LazyLock<Mutex<HashMap<PathBuf, (Instant, Listing)>>> = LazyLock::new(Default::default);
    if let Some((_, found)) = CACHE.lock().unwrap().get(dir).filter(|(at, _)| at.elapsed() < Duration::from_secs(5)) {
        return found.clone();
    }
    if crate::wsl::network(dir) {
        return Listing::default();
    }
    let entries = std::fs::read_dir(dir).map(|r| r.flatten().take(5000).collect::<Vec<_>>()).unwrap_or_default();
    let found: Listing = Arc::new(
        entries
            .into_iter()
            .map(|e| {
                let symlink = e.file_type().is_ok_and(|k| k.is_symlink());
                (e.file_name().to_string_lossy().into_owned(), if symlink { e.path().is_dir() } else { e.file_type().is_ok_and(|k| k.is_dir()) })
            })
            .collect(),
    );
    let mut cache = CACHE.lock().unwrap();
    if cache.len() > 200 {
        cache.clear();
    }
    cache.insert(dir.to_path_buf(), (Instant::now(), found.clone()));
    found
}

pub(super) fn items(dir: &Path, ctx: &Context, root: Option<&Path>, exclude: &[String]) -> Vec<Completion> {
    let dotted = ctx.segment.starts_with('.');
    let sep = if ctx.back { "\\" } else { "/" };
    list(dir)
        .iter()
        .filter(|(name, _)| dotted || !(name.starts_with('.') || name == "node_modules"))
        .filter(|(name, _)| {
            let path = dir.join(name);
            let relative = root.and_then(|r| path.strip_prefix(r).ok()).unwrap_or(Path::new(name)).to_string_lossy().replace('\\', "/");
            dotted || !crate::glob::excluded(exclude, &relative)
        })
        .map(|(name, folder)| {
            let stem = Path::new(name).extension().filter(|e| ctx.import && !folder && ["js", "ts", "jsx", "tsx"].contains(&&*e.to_string_lossy())).map(|_| &name[..name.rfind('.').unwrap_or(name.len())]);
            Completion {
                label: name.clone(),
                detail: String::new(),
                kind: if *folder { 19 } else { 17 },
                filter: name.clone(),
                sort: format!("\u{1}{}{name}", u8::from(!folder)),
                text: if *folder { format!("{name}{sep}") } else { stem.unwrap_or(name).to_owned() },
                range: None,
                extra: vec![],
                snippet: false,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: &str, ext: &str) -> Option<(String, String, bool)> {
        context(line, ext).map(|c| (c.dir, c.segment, c.import))
    }

    #[test]
    fn wide_spaces_before_the_caret_are_cut_whole() {
        for line in ["a\u{a0}", "你\u{3000}b", "f(\u{a0}./x"] {
            at(line, "txt");
        }
        assert_eq!(at("x =\u{a0}./sr", "txt"), Some(("./".into(), "sr".into(), false)));
    }

    #[test]
    fn detects_paths_in_strings_imports_css_and_links() {
        let some = |dir: &str, seg: &str, import: bool| Some((dir.to_owned(), seg.to_owned(), import));
        assert_eq!(at("let p = \"./src/ma", "rs"), some("./src/", "ma", false));
        assert_eq!(at("open('../", "py"), some("../", "", false));
        assert_eq!(at("x = \"assets/img/", "rs"), some("assets/img/", "", false));
        assert_eq!(at("import { a } from '", "ts"), some("", "", true));
        assert_eq!(at("import b from './lib/", "js"), some("./lib/", "", true));
        assert_eq!(at("const c = require(\"./c", "js"), some("./", "c", true));
        assert_eq!(at("  background: url(img/", "css"), some("img/", "", false));
        assert_eq!(at("  background: url('./img/", "css"), some("./img/", "", false));
        assert_eq!(at("<img src=\"", "html"), some("", "", false));
        assert_eq!(at("[doc](./docs/", "md"), some("./docs/", "", false));
        assert_eq!(at("x = ~/notes/", "sh"), some("~/notes/", "", false));
        assert_eq!(at("p = \"..\\data\\", "py"), some("..\\data\\", "", false));
        assert!(context("p = \"..\\data\\", "py").unwrap().back);
        assert_eq!(at("let a = b / c", "rs"), None);
        assert_eq!(at("let a = x.y", "rs"), None);
        assert_eq!(at("let s = \"hello wor", "rs"), None);
        assert_eq!(at("// see ./src/", "rs"), None);
        assert_eq!(at("# open(\"./data/", "py"), None);
        assert_eq!(at("fetch(\"https://x.io/", "js"), None);
        assert_eq!(at("let s = \"done\"; ./", "rs"), None);
    }

    #[test]
    fn lists_folders_first_without_hidden_entries_and_inserts_paths() {
        let dir = std::env::temp_dir().join(format!("halo-path-complete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for folder in ["src", "node_modules", ".git", "out"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        for file in ["a.ts", "b.md", ".env"] {
            std::fs::write(dir.join(file), "").unwrap();
        }
        let ctx = |line: &str, ext: &str| context(line, ext).unwrap();
        let shown = |c: &Context, exclude: &[String]| {
            let mut found: Vec<(String, String, String)> = items(&dir, c, Some(&dir), exclude).into_iter().map(|i| (i.sort, i.label, i.text)).collect();
            found.sort();
            found.into_iter().map(|f| (f.1, f.2)).collect::<Vec<_>>()
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        let plain = shown(&ctx("x = \"./", "rs"), &["**/out".to_owned()]);
        assert_eq!(plain, [pair("src", "src/"), pair("a.ts", "a.ts"), pair("b.md", "b.md")]);
        let import = shown(&ctx("import a from './", "ts"), &[]);
        assert_eq!(import, [pair("out", "out/"), pair("src", "src/"), pair("a.ts", "a"), pair("b.md", "b.md")]);
        let dotted = shown(&ctx("x = \"./.", "rs"), &[]);
        assert!(dotted.contains(&pair(".git", ".git/")) && dotted.contains(&pair(".env", ".env")));
        assert_eq!(shown(&ctx("x = \".\\", "rs"), &[])[0], pair("out", "out\\"));
        assert_eq!(resolve("./src/", Some(&dir), None, true), Some(dir.join("./src/")));
        assert_eq!(resolve("/src/", None, Some(&dir), true), Some(dir.join("src/")));
        assert_eq!(resolve("/src/", None, Some(&dir), false), Some(PathBuf::from("/src/")));
        let _ = std::fs::remove_dir_all(dir);
    }
}
