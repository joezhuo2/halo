#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    Run(String),
    Open(String),
    FreePort(u16),
    Stop { port: u16, pid: String, process: String },
}

fn name(text: &str) -> bool {
    !text.is_empty() && !text.starts_with('-') && text.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
}

fn push(line: &str) -> bool {
    match line.split(' ').collect::<Vec<_>>()[..] {
        ["git", "push", "--set-upstream" | "-u", remote, branch] => name(remote) && branch.split(['/', '+', '#', '@', '=']).all(|part| part.is_empty() || name(part)) && !branch.starts_with(['/', '#', '@', '=', '+']),
        _ => false,
    }
}

fn port_in(line: &str) -> Option<u16> {
    let after = |key: &str| line.find(key).map(|i| &line[i + key.len()..]);
    let digits = |text: &str| text.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok().filter(|p| *p > 0);
    after("port ").and_then(digits).or_else(|| line.rmatch_indices(':').find_map(|(i, _)| digits(&line[i + 1..])))
}

fn wrong_word(line: &str, output: &[&str]) -> Option<(usize, usize)> {
    let typo = output.iter().find_map(|l| Some(l.strip_prefix("git: '")?.split_once("' is not a git command")?.0)).filter(|t| !t.is_empty())?;
    let alone = |&(at, _): &(usize, &str)| line[..at].chars().next_back().is_none_or(char::is_whitespace) && line[at + typo.len()..].chars().next().is_none_or(char::is_whitespace);
    let (at, _) = line.match_indices(typo).filter(alone).min_by_key(|(at, _)| !line[..*at].trim_end().ends_with("git"))?;
    Some((at, at + typo.len()))
}

pub fn find(line: &str, output: &str) -> Vec<(String, Fix)> {
    let mut fixes = vec![];
    let lines: Vec<&str> = output.lines().map(str::trim).collect();
    if let Some(push) = lines.iter().find(|l| push(l)) {
        fixes.push((format!("Run: {push}"), Fix::Run(push.to_string())));
    }
    if output.contains("is not a git command")
        && !line.contains('\n')
        && let Some(at) = lines.iter().position(|l| l.starts_with("The most similar command"))
        && let Some((start, end)) = wrong_word(line, &lines)
    {
        for similar in lines[at + 1..].iter().take_while(|l| name(l)).take(3) {
            let fixed = [&line[..start], similar, &line[end..]].concat();
            fixes.push((format!("Run: {fixed}"), Fix::Run(fixed)));
        }
    }
    for l in lines.iter().filter(|l| l.starts_with("remote:")) {
        let url = l.split_whitespace().find(|w| w.starts_with("https://") || w.starts_with("http://"));
        if let Some(url) = url.filter(|u| u.contains("/pull/new/") || u.contains("/merge_requests/new") || u.contains("/pull-requests/new")) {
            fixes.push(("Open pull request page".to_owned(), Fix::Open(url.to_owned())));
            break;
        }
    }
    let busy = ["eaddrinuse", "address already in use", "only one usage of each socket address", "port is already allocated"];
    if let Some(port) = lines.iter().filter(|l| busy.iter().any(|b| l.to_lowercase().contains(b))).find_map(|l| port_in(l)) {
        fixes.push((format!("Free port {port}"), Fix::FreePort(port)));
    }
    fixes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_quick_fixes_in_command_output() {
        let upstream = "fatal: The current branch topic has no upstream branch.\nTo push the current branch and set the remote as upstream, use\n\n    git push --set-upstream origin topic\n";
        assert_eq!(find("git push", upstream), vec![("Run: git push --set-upstream origin topic".into(), Fix::Run("git push --set-upstream origin topic".into()))]);
        let typo = "git: 'stauts' is not a git command. See 'git --help'.\n\nThe most similar command is\n\tstatus\n";
        assert_eq!(find("git stauts -s", typo), vec![("Run: git status -s".into(), Fix::Run("git status -s".into()))]);
        let pr = "remote: Create a pull request for 'topic' on GitHub by visiting:\nremote:      https://github.com/o/r/pull/new/topic\nremote:\n";
        assert_eq!(find("git push -u origin topic", pr), vec![("Open pull request page".into(), Fix::Open("https://github.com/o/r/pull/new/topic".into()))]);
        let busy = "Error: listen EADDRINUSE: address already in use :::3000\n    at Server.setupListenHandle";
        assert_eq!(find("npm start", busy), vec![("Free port 3000".into(), Fix::FreePort(3000))]);
        assert_eq!(port_in("OSError: [Errno 98] Address already in use on port 8000"), Some(8000));
        assert!(find("ls", "a\nb\n").is_empty());
    }

    #[test]
    fn the_mistyped_git_command_is_replaced_where_it_stands() {
        let typo = "git: 'stauts' is not a git command. See 'git --help'.\n\nThe most similar command is\n\tstatus\n";
        let fixed = |line: &str| find(line, typo).into_iter().map(|(_, fix)| fix).collect::<Vec<_>>();
        for (line, want) in [
            ("cd repo && git stauts", "cd repo && git status"),
            ("git -C repo stauts -s", "git -C repo status -s"),
            ("echo stauts  'a  b' && git stauts", "echo stauts  'a  b' && git status"),
            ("g stauts", "g status"),
        ] {
            assert_eq!(fixed(line), vec![Fix::Run(want.into())]);
        }
        assert!(fixed("git st").is_empty(), "an alias that fails is not in the line");
    }

    #[test]
    fn text_in_output_cannot_add_to_the_command_of_a_fix() {
        let pushed = |args: &str| !find("git push", &format!("git push {args}\n")).is_empty();
        assert!(pushed("--set-upstream origin feat/a-b_1.2") && pushed("-u my-fork fix/#12") && pushed("-u origin größe"));
        for args in ["-u origin a; calc", "-u origin a;calc", "-u origin $(calc)", "-u origin a b", "-u origin --force", "-u origin +main", "-u --exec=calc a", "-u https://evil.example/x main", "-u ../x main", "--force origin main"] {
            assert!(!pushed(args), "{args}");
        }
        let typo = |word: &str| find("git stauts", &format!("git: 'stauts' is not a git command.\n\nThe most similar command is\n\t{word}\n")).len();
        assert_eq!([typo("status"), typo("cherry-pick"), typo("status;calc"), typo("$(calc)"), typo("-c")], [1, 1, 0, 0, 0]);
    }
}
