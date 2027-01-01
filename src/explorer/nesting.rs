use std::collections::HashMap;

fn capture<'a>(pattern: &str, name: &'a str) -> Option<&'a str> {
    match pattern.split_once('*') {
        None => (pattern == name).then_some(""),
        Some((head, tail)) => name.strip_prefix(head)?.strip_suffix(tail),
    }
}

fn wild(parts: &[String], name: &str) -> bool {
    let [head, middle @ .., tail] = parts else { return parts.first().is_some_and(|part| part == name) };
    let Some(mut rest) = name.strip_prefix(head.as_str()).and_then(|rest| rest.strip_suffix(tail.as_str())) else { return false };
    middle.iter().all(|part| match rest.find(part.as_str()) {
        Some(at) => {
            rest = &rest[at + part.len()..];
            true
        }
        None => false,
    })
}

pub fn nest(files: &[&str], dirname: &str, patterns: &[(&str, &str)]) -> Vec<Option<usize>> {
    let names: Vec<String> = files.iter().map(|f| f.to_lowercase()).collect();
    let dirname = dirname.to_lowercase();
    let mut owner = vec![None; names.len()];
    let mut index: HashMap<&str, Vec<usize>> = HashMap::new();
    names.iter().enumerate().for_each(|(i, n)| index.entry(n).or_default().push(i));
    for (parent, children) in patterns {
        let (parent, children) = (parent.trim().to_lowercase(), children.to_lowercase());
        for p in 0..names.len() {
            let Some(capture) = capture(&parent, &names[p]) else { continue };
            let (base, ext) = names[p].rsplit_once('.').filter(|(b, _)| !b.is_empty()).unwrap_or((&names[p], ""));
            for child in children.split(',').map(str::trim).filter(|c| !c.is_empty()) {
                let fill = |part: &str| part.replace("${capture}", capture).replace("${basename}", base).replace("${extname}", ext).replace("${dirname}", &dirname);
                let parts: Vec<String> = child.split('*').map(fill).collect();
                let hits: Vec<usize> = match parts.as_slice() {
                    [whole] => index.get(whole.as_str()).cloned().unwrap_or_default(),
                    _ => (0..names.len()).filter(|c| wild(&parts, &names[*c])).collect(),
                };
                for c in hits {
                    if c != p && owner[c].is_none() && !std::iter::successors(Some(p), |a| owner[*a]).any(|a| a == c) {
                        owner[c] = Some(p);
                    }
                }
            }
        }
    }
    owner
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(files: &[&str], patterns: &[(&str, &str)]) -> Vec<Option<usize>> {
        nest(files, "src", patterns)
    }

    #[test]
    fn variables_and_stars() {
        assert_eq!(run(&["a.ts", "a.js", "b.js"], &[("*.ts", "${capture}.js")]), [None, Some(0), None]);
        assert_eq!(run(&["x.config.ts", "x.config.d.ts"], &[("*.ts", "${basename}.d.ts")]), [None, Some(0)]);
        assert_eq!(run(&["a.vue", "a.vue.css", "a.css"], &[("a.*", "a.${extname}.css")]), [None, Some(0), None]);
        assert_eq!(run(&["index.ts", "src.ts", "other.ts"], &[("index.ts", "${dirname}.ts")]), [None, Some(0), None]);
        assert_eq!(run(&["README.md", "README.de.md", "readme.txt", "notes.md"], &[("readme.md", "readme.*.md, *.txt")]), [None, Some(0), Some(0), None]);
        assert_eq!(run(&["tsconfig.json", "tsconfig.base.json", "tsconfig.json.bak"], &[("tsconfig.json", "tsconfig.*.json")]), [None, Some(0), None]);
        assert_eq!(run(&[".eslintrc", ".eslintrc.json"], &[(".eslintrc", "${basename}.json")]), [None, Some(0)]);
    }

    #[test]
    fn first_claim_wins_in_pattern_order() {
        let files = ["a.js", "a.ts", "a.map"];
        assert_eq!(run(&files, &[("*.js", "${capture}.map"), ("*.ts", "${capture}.map")]), [None, None, Some(0)]);
        assert_eq!(run(&files, &[("*.ts", "${capture}.map"), ("*.js", "${capture}.map")]), [None, None, Some(1)]);
    }

    #[test]
    fn chains_nest_but_never_under_themselves_or_in_a_cycle() {
        let patterns = [("*.ts", "${capture}.js"), ("*.js", "${capture}.js.map")];
        assert_eq!(run(&["a.ts", "a.js", "a.js.map"], &patterns), [None, Some(0), Some(1)]);
        assert_eq!(run(&["x.a", "x.b"], &[("*.a", "${capture}.b"), ("*.b", "${capture}.a")]), [None, Some(0)]);
        assert_eq!(run(&["a.ts", "b.ts"], &[("*.ts", "*.ts")]), [None, Some(0)]);
        assert_eq!(run(&["a.ts"], &[("*.ts", "*")]), [None]);
    }

    #[test]
    fn many_stars_match_in_linear_time_and_stars_in_names_are_plain_text() {
        let long = format!("{}c", "a".repeat(250));
        let stars = format!("{}b", "a*".repeat(40));
        let started = std::time::Instant::now();
        assert_eq!(run(&["a.ts", &long], &[("a.ts", &stars)]), [None, None]);
        assert_eq!(run(&[&format!("{}b.ts", "a*".repeat(40)), &long], &[("*.ts", "${capture}")]), [None, None]);
        assert!(started.elapsed().as_secs() < 5);
        assert_eq!(run(&["a*.ts", "a*.js", "abc.js"], &[("*.ts", "${capture}.js")]), [None, Some(0), None]);
        assert_eq!(run(&["p", "a.x.b.y.c", "a.b", "aXc"], &[("p", "a*.b*c, a*b.b")]), [None, Some(0), None, None]);
    }

    #[test]
    fn matching_ignores_case_and_unmatched_files_stay_top_level() {
        assert_eq!(run(&["Foo.TS", "foo.js"], &[("*.ts", "${capture}.JS")]), [None, Some(0)]);
        assert_eq!(run(&["Cargo.toml", "CARGO.LOCK"], &[("cargo.toml", "Cargo.lock")]), [None, Some(0)]);
        assert_eq!(run(&["main.rs", "lib.rs"], &[("*.ts", "${capture}.js")]), [None, None]);
        assert_eq!(run(&[], &[("*.ts", "${capture}.js")]), Vec::<Option<usize>>::new());
    }
}
