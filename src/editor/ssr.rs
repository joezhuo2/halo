use super::buffer::Document;
use super::syntax::{Grammar, each, is_comment};
use tree_sitter::{Node, Tree};

struct Compiled {
    text: String,
    tree: Tree,
    range: (usize, usize),
}

pub struct Structural {
    source: String,
    compiled: Vec<(Grammar, Result<Compiled, String>)>,
}

#[derive(Debug)]
pub struct Found {
    pub range: (usize, usize),
    caps: Vec<(String, (usize, usize))>,
}

type Edits = Vec<(usize, usize, String)>;

fn metas(text: &str, mut hole: impl FnMut(&mut String, bool, &str)) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let many = after.starts_with("$$$");
        let body = &after[if many { 3 } else { 1 }..];
        let len = body.find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')).unwrap_or(body.len());
        let joined = body[len..].starts_with(|c: char| c.is_alphanumeric());
        if len == 0 || joined || body.starts_with(|c: char| c.is_ascii_digit()) {
            out.push('$');
            rest = &after[1..];
            continue;
        }
        hole(&mut out, many, &body[..len]);
        rest = &body[len..];
    }
    out + rest
}

fn hole(text: &str) -> Option<(bool, &str)> {
    let text = text.trim_end_matches(';').trim().trim_matches('"');
    let (many, name) = match text.strip_prefix("zssr")?.split_at_checked(2)? {
        ("1_", name) => (false, name),
        ("m_", name) => (true, name),
        _ => return None,
    };
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')).then_some((many, name))
}

fn kids(node: Node<'_>) -> Vec<Node<'_>> {
    node.children(&mut node.walk()).filter(|n| !n.is_extra() && !is_comment(*n)).collect()
}

fn compile(source: &str, grammar: Grammar) -> Result<Compiled, String> {
    let quote = if grammar == Grammar::Json { "\"" } else { "" };
    let code = metas(source.trim(), |out, many, name| out.push_str(&format!("{quote}zssr{}_{name}{quote}", if many { "m" } else { "1" })));
    for (before, after) in grammar.contexts() {
        let text = format!("{before}{code}{after}");
        if let Some(tree) = grammar.parse(&text).filter(|tree| !tree.root_node().has_error()) {
            return Ok(Compiled { range: (before.len(), before.len() + code.len()), text, tree });
        }
    }
    Err(format!("The pattern is not valid {} code.", grammar.name()))
}

impl Compiled {
    fn nodes(&self) -> Vec<Node<'_>> {
        let (start, end) = self.range;
        let Some(node) = self.tree.root_node().descendant_for_byte_range(start, end) else { return vec![] };
        match node.byte_range() == (start..end) && node.parent().is_some() {
            true => vec![node],
            false => kids(node).into_iter().filter(|n| n.start_byte() >= start && n.end_byte() <= end).collect(),
        }
    }
}

struct Matcher<'a> {
    pattern: &'a str,
    source: &'a str,
}

impl Matcher<'_> {
    fn hole(&self, node: Node) -> Option<(bool, &str)> {
        hole(&self.pattern[node.byte_range()])
    }

    fn bind(&self, name: &str, range: (usize, usize), caps: &mut Vec<(String, (usize, usize))>) -> bool {
        if name == "_" {
            return true;
        }
        match caps.iter().find(|cap| cap.0 == name) {
            Some(&(_, (a, b))) => self.source[a..b] == self.source[range.0..range.1],
            None => {
                caps.push((name.to_owned(), range));
                true
            }
        }
    }

    fn node(&self, p: Node, t: Node, caps: &mut Vec<(String, (usize, usize))>) -> bool {
        if let Some((false, name)) = self.hole(p) {
            return self.bind(name, (t.start_byte(), t.end_byte()), caps);
        }
        if p.child_count() == 0 && t.child_count() == 0 {
            return self.pattern[p.byte_range()] == self.source[t.byte_range()];
        }
        p.kind_id() == t.kind_id() && self.list(&kids(p), &kids(t), caps, false).is_some()
    }

    fn list(&self, ps: &[Node], ts: &[Node], caps: &mut Vec<(String, (usize, usize))>, open: bool) -> Option<usize> {
        let Some((p, ps)) = ps.split_first() else { return (open || ts.is_empty()).then_some(0) };
        let many = self.hole(*p).filter(|h| h.0).map(|h| h.1);
        let counts = match many {
            Some(_) => (0..=ts.len()).rev().collect(),
            None if ts.is_empty() => return None,
            None => vec![1],
        };
        let at = ts.first().map_or(0, |t| t.start_byte());
        for k in counts {
            let mut tried = caps.clone();
            let bound = match many {
                Some(name) => self.bind(name, (ts[..k].first().map_or(at, |t| t.start_byte()), ts[..k].last().map_or(at, |t| t.end_byte())), &mut tried),
                None => self.node(*p, ts[0], &mut tried),
            };
            if bound && let Some(used) = self.list(ps, &ts[k..], &mut tried, open) {
                *caps = tried;
                return Some(k + used);
            }
        }
        None
    }
}

impl Structural {
    pub fn new(source: &str) -> Self {
        Self { source: source.to_owned(), compiled: vec![] }
    }

    pub fn find(&mut self, grammar: Grammar, text: &str) -> Result<Vec<Found>, String> {
        let at = match self.compiled.iter().position(|c| c.0 == grammar) {
            Some(at) => at,
            None => {
                self.compiled.push((grammar, compile(&self.source, grammar)));
                self.compiled.len() - 1
            }
        };
        let compiled = self.compiled[at].1.as_ref().map_err(String::clone)?;
        let pattern = compiled.nodes();
        let Some(tree) = grammar.parse(text).filter(|_| !pattern.is_empty()) else { return Ok(vec![]) };
        let matcher = Matcher { pattern: &compiled.text, source: text };
        let mut found = vec![];
        each(tree.root_node(), |node| {
            let siblings = kids(node);
            let mut i = 0;
            while i < siblings.len() {
                let mut caps = vec![];
                match matcher.list(&pattern, &siblings[i..], &mut caps, true) {
                    Some(used) if used > 0 => {
                        found.push(Found { range: (siblings[i].start_byte(), siblings[i + used - 1].end_byte()), caps });
                        i += used;
                    }
                    _ => i += 1,
                }
            }
        });
        found.sort_by_key(|f| (f.range.0, std::cmp::Reverse(f.range.1)));
        found.dedup_by_key(|f| f.range);
        Ok(found)
    }

    pub fn edits(&mut self, buf: &Document, with: &str) -> Edits {
        let Some(grammar) = buf.path.as_deref().and_then(Grammar::of) else { return vec![] };
        let text = buf.rope.to_string();
        let found = self.find(grammar, &text).unwrap_or_default();
        let at = |byte| buf.rope.byte_to_char(byte);
        rewrite(&text, &found, with).into_iter().map(|(a, b, with)| (at(a), at(b), with)).collect()
    }
}

pub fn rewrite(text: &str, found: &[Found], with: &str) -> Edits {
    edits(text, found, with, 0, (0, text.len()))
}

fn edits(text: &str, found: &[Found], with: &str, from: usize, (a, b): (usize, usize)) -> Edits {
    let (mut out, mut end) = (vec![], a);
    for (i, f) in found.iter().enumerate().skip(from) {
        let (start, stop) = f.range;
        if start >= b {
            break;
        }
        if start < end || stop > b {
            continue;
        }
        let replaced = metas(with, |o, many, name| match f.caps.iter().find(|cap| cap.0 == name) {
            Some(&(_, range)) => o.push_str(&apply(text, range, &edits(text, found, with, i + 1, range))),
            None => o.push_str(&format!("{}{name}", if many { "$$$" } else { "$" })),
        });
        out.push((start, stop, replaced));
        end = stop;
    }
    out
}

fn apply(text: &str, (a, b): (usize, usize), edits: &Edits) -> String {
    let (mut out, mut at) = (String::new(), a);
    for (start, stop, with) in edits {
        out.push_str(&text[at..*start]);
        out.push_str(with);
        at = *stop;
    }
    out + &text[at..b]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches(grammar: Grammar, pattern: &str, text: &str) -> Vec<String> {
        let found = Structural::new(pattern).find(grammar, text).unwrap();
        found.iter().map(|f| text[f.range.0..f.range.1].to_owned()).collect()
    }

    fn replace(grammar: Grammar, pattern: &str, with: &str, text: &str) -> String {
        let found = Structural::new(pattern).find(grammar, text).unwrap();
        apply(text, (0, text.len()), &rewrite(text, &found, with))
    }

    #[test]
    fn single_holes_match_one_node_and_ignore_whitespace_and_comments() {
        let text = "fn f() {\n    foo(1);\n    foo( a + b );\n    foo(1, 2);\n    foo(/* note */ x);\n    bar(1);\n}\n";
        assert_eq!(matches(Grammar::Rust, "foo($A)", text), ["foo(1)", "foo( a + b )", "foo(/* note */ x)"]);
        assert_eq!(matches(Grammar::Rust, "foo($_, $_)", text), ["foo(1, 2)"]);
        assert_eq!(matches(Grammar::Python, "print($X)", "print(1)\nprint(  2 )\nprint(1, 2)\n"), ["print(1)", "print(  2 )"]);
        assert_eq!(matches(Grammar::JavaScript, "a.b($A)", "a.b(1); a . b ( 2 ); a.c(3);"), ["a.b(1)", "a . b ( 2 )"]);
        assert_eq!(matches(Grammar::Json, "{\"name\": $V}", "[{\"name\": 1}, {\"name\": [2]}, {\"other\": 3}]"), ["{\"name\": 1}", "{\"name\": [2]}"]);
    }

    #[test]
    fn many_holes_match_zero_one_or_many_siblings() {
        let text = "fn f() { foo(); foo(1); foo(1, 2, 3); }";
        assert_eq!(matches(Grammar::Rust, "foo($$$ARGS)", text), ["foo()", "foo(1)", "foo(1, 2, 3)"]);
        assert_eq!(matches(Grammar::Rust, "foo($$$A, 3)", text), ["foo(1, 2, 3)"]);
        assert_eq!(replace(Grammar::Rust, "foo($$$ARGS)", "bar($$$ARGS, 0)", text), "fn f() { bar(, 0); bar(1, 0); bar(1, 2, 3, 0); }");
        let py = "def f(a):\n    x = 1\n    return x\n\ndef g():\n    pass\n";
        assert_eq!(matches(Grammar::Python, "def $F($$$P):\n    $$$BODY", py).len(), 2);
    }

    #[test]
    fn repeated_names_must_match_the_same_text() {
        let text = "fn f() { let a = x + x; let b = x + y; let c = (1 + 2) + (1+2); }";
        assert_eq!(matches(Grammar::Rust, "$A + $A", text), ["x + x"]);
        assert_eq!(matches(Grammar::Go, "$A == $A", "package p\nfunc f() { _ = a == a; _ = a == b }\n"), ["a == a"]);
    }

    #[test]
    fn nested_matches_are_found_and_replaced_inside_out() {
        let text = "fn f() { foo(foo(1)); }";
        assert_eq!(matches(Grammar::Rust, "foo($A)", text), ["foo(foo(1))", "foo(1)"]);
        assert_eq!(replace(Grammar::Rust, "foo($A)", "bar($A)", text), "fn f() { bar(bar(1)); }");
        assert_eq!(replace(Grammar::Rust, "$A.unwrap()", "$A?", "fn f() { a.b().unwrap().c.unwrap(); }"), "fn f() { a.b()?.c?; }");
    }

    #[test]
    fn replacement_uses_captures_and_keeps_unknown_names() {
        let text = "fn f() { assert!(a == b); x.max(y); }";
        assert_eq!(replace(Grammar::Rust, "$A.max($B)", "max($B, $A) $C", text), "fn f() { assert!(a == b); max(y, x) $C; }");
        assert_eq!(replace(Grammar::TypeScript, "let $X: $T = $V;", "const $X = $V as $T;", "let a: number = 1;\nlet b = 2;\n"), "const a = 1 as number;\nlet b = 2;\n");
        assert_eq!(replace(Grammar::Cpp, "std::move($A)", "$A", "void f() { g(std::move(v)); }"), "void f() { g(v); }");
        assert_eq!(replace(Grammar::Java, "System.out.println($A);", "log($A);", "class A { void f() { System.out.println(\"x\"); } }"), "class A { void f() { log(\"x\"); } }");
        assert_eq!(replace(Grammar::CSharp, "Console.WriteLine($A)", "Log($A)", "class A { void F() { Console.WriteLine(1); } }"), "class A { void F() { Log(1); } }");
        assert_eq!(replace(Grammar::C, "free($P);", "release(&$P);", "void f(void) { free(p); }"), "void f(void) { release(&p); }");
        assert_eq!(replace(Grammar::Tsx, "<b>{$X}</b>", "<i>{$X}</i>", "const a = <b>{x}</b>;"), "const a = <i>{x}</i>;");
    }

    #[test]
    fn replace_all_in_an_open_file_is_one_undo_step() {
        let dir = std::env::temp_dir().join(format!("halo-ssr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.rs");
        let text = "fn f() {\n    foo(1);\n    foo(g(2));\n}\n";
        std::fs::write(&path, text).unwrap();
        let mut editors = super::super::Editors::new();
        editors.open(&path);
        editors.finish_loads();
        let mut structural = Structural::new("foo($A)");
        assert_eq!(editors.replace_in(&path, |buf| structural.edits(buf, "bar($A)")), Ok(2));
        let doc = editors.docs.values_mut().next().unwrap();
        assert_eq!(doc.buf.rope.to_string(), "fn f() {\n    bar(1);\n    bar(g(2));\n}\n");
        doc.buf.undo(&mut vec![super::super::Sel::caret(0)]);
        assert_eq!(doc.buf.rope.to_string(), text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_pattern_that_does_not_parse_is_an_error() {
        let error = Structural::new("fn (").find(Grammar::Rust, "fn main() {}").unwrap_err();
        assert!(error.contains("Rust"), "{error}");
        assert!(Structural::new("def f(:").find(Grammar::Python, "x = 1").is_err());
        assert_eq!(metas("$$$A $B $_ $1 $low $$ $X1", |o, many, name| o.push_str(&format!("<{many}{name}>"))), "<trueA> <falseB> <false_> $1 $low $$ <falseX1>");
    }
}
