fn dollar_tag(text: &str, at: usize) -> Option<&str> {
    let rest = &text[at + 1..];
    let tag = &rest[..rest.find('$')?];
    let ok = tag.chars().enumerate().all(|(i, c)| c == '_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()));
    let after_word = text[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
    (ok && !after_word).then(|| &text[at..at + tag.len() + 2])
}

fn quoted_end(b: &[u8], i: usize) -> usize {
    let q = b[i];
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            x if x == q && b.get(j + 1) == Some(&q) => j += 2,
            x if x == q => return j + 1,
            _ => j += 1,
        }
    }
    b.len()
}

fn scan(text: &str, mut visit: impl FnMut(usize, char, bool)) {
    let b = text.as_bytes();
    let to = |from: usize, end: &str| text[from..].find(end).map_or(text.len(), |at| from + at + end.len());
    let mut i = 0;
    while i < text.len() {
        let c = text[i..].chars().next().unwrap();
        let end = match c {
            '-' if b.get(i + 1) == Some(&b'-') => to(i, "\n"),
            '/' if b.get(i + 1) == Some(&b'*') => to(i + 2, "*/"),
            '\'' | '"' | '`' => quoted_end(b, i),
            '$' => dollar_tag(text, i).map_or(i + 1, |tag| to(i + tag.len(), tag)),
            _ => i + c.len_utf8(),
        };
        match c {
            '-' | '/' if end > i + 1 => {}
            _ if end > i + c.len_utf8() || matches!(c, '\'' | '"' | '`') => text[i..end].char_indices().for_each(|(k, ch)| visit(i + k, ch, true)),
            _ => visit(i, c, false),
        }
        i = end;
    }
}

pub fn split(text: &str) -> Vec<(usize, usize)> {
    let mut out = vec![];
    let mut span: Option<(usize, usize)> = None;
    scan(text, |at, c, quoted| {
        if c == ';' && !quoted {
            out.extend(span.take());
        } else if quoted || !c.is_whitespace() {
            let end = at + c.len_utf8();
            span = Some(span.map_or((at, end), |(start, _)| (start, end)));
        }
    });
    out.extend(span);
    out
}

pub fn at(text: &str, caret: usize) -> Option<(usize, usize)> {
    let all = split(text);
    all.iter().rev().find(|s| s.0 <= caret).or(all.first()).copied()
}

pub fn words(text: &str) -> Vec<String> {
    let (mut out, mut word, mut last) = (vec![], String::new(), 0);
    scan(text, |at, c, quoted| {
        let letter = !quoted && (c.is_alphanumeric() || c == '_');
        if (at != last || !letter) && !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
        if letter {
            word.extend(c.to_uppercase());
        }
        last = at + c.len_utf8();
    });
    out.extend((!word.is_empty()).then_some(word));
    out
}

pub fn destructive(text: &str) -> bool {
    let words = words(text);
    match words.first().map(String::as_str) {
        Some("DROP" | "TRUNCATE") => true,
        Some("DELETE" | "UPDATE") => !words.iter().any(|w| w == "WHERE"),
        _ => false,
    }
}

pub fn is_query(text: &str) -> bool {
    let words = words(text);
    matches!(words.first().map(String::as_str), Some("SELECT" | "WITH" | "VALUES" | "SHOW" | "TABLE" | "EXPLAIN" | "PRAGMA" | "DESCRIBE" | "DESC"))
        || words.iter().any(|w| w == "RETURNING")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(text: &str) -> Vec<&str> {
        split(text).into_iter().map(|(a, b)| &text[a..b]).collect()
    }

    #[test]
    fn splits_outside_strings_comments_and_dollar_quotes() {
        assert_eq!(texts("select 1; select 2;\n\n"), ["select 1", "select 2"]);
        assert_eq!(texts("select 'a;b', \"x;y\", `z;w`; select 'it''s;'"), ["select 'a;b', \"x;y\", `z;w`", "select 'it''s;'"]);
        assert_eq!(texts("-- one; two\nselect 1; /* a; b */ select 2"), ["select 1", "select 2"]);
        let body = "create function f() returns int as $body$ begin; return 1; end $body$ language plpgsql";
        assert_eq!(texts(&format!("{body}; select $$a;b$$; select $1;")), [body, "select $$a;b$$", "select $1"]);
        assert_eq!(texts("select 'é;' ; select 'ü'"), ["select 'é;'", "select 'ü'"]);
        assert!(texts("-- only a comment\n;  ;").is_empty());
        assert_eq!(texts("select 'unterminated; still"), ["select 'unterminated; still"]);
        assert_eq!(texts("select a-b, 4/2; select 2"), ["select a-b, 4/2", "select 2"]);
    }

    #[test]
    fn finds_the_statement_at_the_caret() {
        let text = "select 1;\nselect 2;  \n\nselect\n  3";
        let pick = |caret| at(text, caret).map(|(a, b)| &text[a..b]);
        assert_eq!(pick(0), Some("select 1"));
        assert_eq!(pick(9), Some("select 1"));
        assert_eq!(pick(12), Some("select 2"));
        assert_eq!(pick(22), Some("select 2"));
        assert_eq!(pick(23), Some("select\n  3"));
        assert_eq!(pick(text.len()), Some("select\n  3"));
        assert_eq!(at("\n\nselect 1", 0), Some((2, 10)));
        assert_eq!(at("", 0), None);
    }

    #[test]
    fn detects_destructive_and_query_statements() {
        assert!(destructive("DROP TABLE t") && destructive("truncate t") && destructive("delete from t") && destructive("update t set a = 1"));
        assert!(!destructive("delete from t where id = 1") && !destructive("UPDATE t SET a='x' WHERE b") && !destructive("select * from drop_log"));
        assert!(destructive("update t set a = 'where'"));
        assert!(!destructive("-- drop table t\nselect 1"));
        assert!(is_query("select 1") && is_query("WITH x AS (select 1) select * from x") && is_query("insert into t values (1) returning id"));
        assert!(!is_query("insert into t values (1)") && !is_query("create table t (id int)"));
        assert_eq!(words("select a_b, \"Q\" from t1 -- x\n/* y */ where"), ["SELECT", "A_B", "FROM", "T1", "WHERE"]);
    }
}
