use super::buffer::{self, Document, Sel, merge_sels};
use super::{Editors, grow, notice};
use crate::command::Command;
use std::path::Path;
use tree_sitter::{Language, Node, Parser, Tree};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Grammar {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Go,
    C,
    Cpp,
    Java,
    CSharp,
    Json,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Function,
    Class,
    Parameter,
    Comment,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Step {
    Parent,
    Child,
    Next,
    Prev,
}

const NO_TREE: &str = "Syntax commands work in Rust, Python, JavaScript, TypeScript, Go, C, C++, Java, C# and JSON files below the large file size.";

impl Grammar {
    pub fn of(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "rs" => Self::Rust,
            "py" | "pyi" | "pyw" => Self::Python,
            "js" | "mjs" | "cjs" | "jsx" => Self::JavaScript,
            "ts" | "mts" | "cts" => Self::TypeScript,
            "tsx" => Self::Tsx,
            "go" => Self::Go,
            "c" | "h" => Self::C,
            "cpp" | "cc" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "ipp" | "inl" => Self::Cpp,
            "java" => Self::Java,
            "cs" | "csx" => Self::CSharp,
            "json" | "jsonc" => Self::Json,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Python => "Python",
            Self::JavaScript => "JavaScript",
            Self::TypeScript => "TypeScript",
            Self::Tsx => "TSX",
            Self::Go => "Go",
            Self::C => "C",
            Self::Cpp => "C++",
            Self::Java => "Java",
            Self::CSharp => "C#",
            Self::Json => "JSON",
        }
    }

    fn language(self) -> Language {
        let language = match self {
            Self::Rust => tree_sitter_rust::LANGUAGE,
            Self::Python => tree_sitter_python::LANGUAGE,
            Self::JavaScript => tree_sitter_javascript::LANGUAGE,
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX,
            Self::Go => tree_sitter_go::LANGUAGE,
            Self::C => tree_sitter_c::LANGUAGE,
            Self::Cpp => tree_sitter_cpp::LANGUAGE,
            Self::Java => tree_sitter_java::LANGUAGE,
            Self::CSharp => tree_sitter_c_sharp::LANGUAGE,
            Self::Json => tree_sitter_json::LANGUAGE,
        };
        language.into()
    }

    pub(super) fn keywords(self) -> Vec<String> {
        let types: &[&str] = match self {
            Self::C | Self::Cpp => &["bool", "char", "double", "float", "int", "size_t", "void"],
            Self::Python => &["bool", "bytes", "dict", "float", "int", "list", "set", "str", "tuple"],
            Self::Go => &["bool", "byte", "error", "float32", "float64", "int", "int64", "string"],
            Self::CSharp => &["bool", "byte", "char", "decimal", "double", "float", "int", "long", "object", "string"],
            _ => &[],
        };
        let language = self.language();
        let anonymous = (0..language.node_kind_count() as u16).filter(|id| language.node_kind_is_visible(*id) && !language.node_kind_is_named(*id));
        let kinds = anonymous.filter_map(|id| language.node_kind_for_id(id)).filter(|k| k.len() >= 3 && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
        let mut words: Vec<String> = kinds.chain(types.iter().copied()).map(str::to_owned).collect();
        words.sort_unstable();
        words.dedup();
        words
    }

    fn parser(self) -> Option<Parser> {
        let mut parser = Parser::new();
        parser.set_language(&self.language()).ok()?;
        Some(parser)
    }

    pub fn parse(self, text: &str) -> Option<Tree> {
        self.parser()?.parse(text, None)
    }

    pub(super) fn contexts(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Rust => &[("", ""), ("fn zssr() { ", " }"), ("fn zssr() { ", "; }"), ("impl zssr { ", " }")],
            Self::JavaScript | Self::TypeScript | Self::Tsx => &[("", ""), ("class zssr { ", " }")],
            Self::Go => &[("", ""), ("func zssr() {\n", "\n}")],
            Self::C | Self::Cpp => &[("void zssr() {\n", "\n}"), ("void zssr() {\n", ";\n}"), ("", "")],
            Self::Java | Self::CSharp => &[("", ""), ("", ";"), ("class zssr { ", " }"), ("class zssr { void zssr() { ", " } }"), ("class zssr { void zssr() { ", "; } }")],
            Self::Python | Self::Json => &[("", "")],
        }
    }

    fn kinds(self, target: Target) -> &'static [&'static str] {
        use Grammar::*;
        match (target, self) {
            (Target::Function, Rust) => &["function_item", "function_signature_item", "closure_expression"],
            (Target::Function, Python) => &["function_definition", "lambda"],
            (Target::Function, JavaScript) => &["function_declaration", "function_expression", "arrow_function", "method_definition", "generator_function", "generator_function_declaration"],
            (Target::Function, TypeScript | Tsx) => &[
                "function_declaration", "function_expression", "arrow_function", "method_definition", "generator_function", "generator_function_declaration",
                "function_signature", "method_signature", "abstract_method_signature",
            ],
            (Target::Function, Go) => &["function_declaration", "method_declaration", "func_literal"],
            (Target::Function, C) => &["function_definition"],
            (Target::Function, Cpp) => &["function_definition", "lambda_expression"],
            (Target::Function, Java) => &["method_declaration", "constructor_declaration", "lambda_expression"],
            (Target::Function, CSharp) => &[
                "method_declaration", "constructor_declaration", "destructor_declaration", "operator_declaration", "local_function_statement", "lambda_expression",
                "anonymous_method_expression",
            ],
            (Target::Class, Rust) => &["struct_item", "enum_item", "union_item", "trait_item", "impl_item", "type_item"],
            (Target::Class, Python) => &["class_definition"],
            (Target::Class, JavaScript) => &["class_declaration", "class"],
            (Target::Class, TypeScript | Tsx) => &["class_declaration", "class", "abstract_class_declaration", "interface_declaration", "enum_declaration", "type_alias_declaration"],
            (Target::Class, Go) => &["type_spec", "type_alias"],
            (Target::Class, C) => &["struct_specifier", "union_specifier", "enum_specifier"],
            (Target::Class, Cpp) => &["class_specifier", "struct_specifier", "union_specifier", "enum_specifier"],
            (Target::Class, Java) => &["class_declaration", "interface_declaration", "enum_declaration", "record_declaration", "annotation_type_declaration"],
            (Target::Class, CSharp) => &["class_declaration", "struct_declaration", "interface_declaration", "enum_declaration", "record_declaration"],
            (Target::Parameter, Rust) => &["parameters", "arguments", "type_parameters", "type_arguments", "closure_parameters"],
            (Target::Parameter, Python) => &["parameters", "argument_list", "lambda_parameters"],
            (Target::Parameter, JavaScript) => &["formal_parameters", "arguments"],
            (Target::Parameter, TypeScript | Tsx) => &["formal_parameters", "arguments", "type_parameters", "type_arguments"],
            (Target::Parameter, Go) => &["parameter_list", "argument_list", "type_parameter_list", "type_arguments"],
            (Target::Parameter, C) => &["parameter_list", "argument_list"],
            (Target::Parameter, Cpp) => &["parameter_list", "argument_list", "template_parameter_list", "template_argument_list"],
            (Target::Parameter, Java) => &["formal_parameters", "argument_list", "type_parameters", "type_arguments"],
            (Target::Parameter, CSharp) => &["parameter_list", "argument_list", "type_parameter_list", "type_argument_list"],
            _ => &[],
        }
    }

    fn hit(self, n: Node, target: Target) -> bool {
        let kinds = self.kinds(target);
        match target {
            Target::Comment => is_comment(n) && !n.parent().is_some_and(is_comment),
            Target::Parameter => n.is_named() && !n.is_extra() && n.parent().is_some_and(|p| kinds.contains(&p.kind())),
            Target::Class if n.kind().ends_with("_specifier") => kinds.contains(&n.kind()) && n.child_by_field_name("body").is_some(),
            _ => kinds.contains(&n.kind()),
        }
    }
}

pub(super) fn is_comment(n: Node) -> bool {
    n.kind().ends_with("comment")
}

pub(super) fn each<'t>(root: Node<'t>, mut f: impl FnMut(Node<'t>)) {
    let mut cursor = root.walk();
    loop {
        f(cursor.node());
        if cursor.goto_first_child() || cursor.goto_next_sibling() {
            continue;
        }
        loop {
            if !cursor.goto_parent() {
                return;
            }
            if cursor.goto_next_sibling() {
                break;
            }
        }
    }
}

#[derive(Default)]
pub struct Syntax(Option<(u64, Grammar, Tree)>);

impl Syntax {
    pub fn tree(&mut self, buf: &Document) -> Option<(Grammar, &Tree)> {
        let grammar = buf.path.as_deref().and_then(Grammar::of).filter(|_| !buf.large)?;
        if !self.0.as_ref().is_some_and(|(version, kind, _)| *version == buf.version && *kind == grammar) {
            let rope = &buf.rope;
            let mut read = |at: usize, _| match at < rope.len_bytes() {
                true => {
                    let (chunk, start, _, _) = rope.chunk_at_byte(at);
                    &chunk.as_bytes()[at - start..]
                }
                false => &[][..],
            };
            let tree = grammar.parser()?.parse_with_options(&mut read, None, None)?;
            self.0 = Some((buf.version, grammar, tree));
        }
        self.0.as_ref().map(|(_, grammar, tree)| (*grammar, tree))
    }

    pub fn forget_stale(&mut self, version: u64) {
        if self.0.as_ref().is_some_and(|kept| kept.0 != version) {
            self.0 = None;
        }
    }

    #[cfg(test)]
    pub fn parsed(&self) -> bool {
        self.0.is_some()
    }
}

fn bytes(buf: &Document, s: Sel) -> (usize, usize) {
    (buf.rope.char_to_byte(s.start()), buf.rope.char_to_byte(s.end()))
}

fn chars(buf: &Document, (a, b): (usize, usize)) -> (usize, usize) {
    (buf.rope.byte_to_char(a), buf.rope.byte_to_char(b))
}

fn covering<'t>(root: Node<'t>, (s, e): (usize, usize)) -> Node<'t> {
    let at = |a: usize, b: usize| root.named_descendant_for_byte_range(a, b);
    let found = at(s, e).unwrap_or(root);
    match s.checked_sub(1).filter(|_| s == e).and_then(|b| at(b, b)) {
        Some(left) if left.byte_range().len() < found.byte_range().len() => left,
        _ => found,
    }
}

pub fn select(tree: &Tree, buf: &Document, s: Sel, step: Step) -> Option<Sel> {
    let range = bytes(buf, s);
    let exact = |n: Node| (n.start_byte(), n.end_byte()) == range;
    let mut node = covering(tree.root_node(), range);
    let found = match step {
        Step::Parent => {
            while exact(node) {
                node = node.parent()?;
            }
            node
        }
        Step::Child => node.named_child(0).filter(|_| exact(node))?,
        Step::Next | Step::Prev => loop {
            let sibling = if step == Step::Next { node.next_named_sibling() } else { node.prev_named_sibling() };
            if let Some(sibling) = sibling {
                break sibling;
            }
            node = node.parent()?;
        },
    };
    let (a, b) = chars(buf, (found.start_byte(), found.end_byte()));
    Some(Sel::new(a, b))
}

pub fn find(tree: &Tree, grammar: Grammar, buf: &Document, head: usize, target: Target, forward: bool) -> Option<usize> {
    let at = buf.rope.char_to_byte(head);
    let mut best: Option<usize> = None;
    each(tree.root_node(), |n| {
        let start = n.start_byte();
        let better = match forward {
            true => start > at && best.is_none_or(|b| start < b),
            false => start < at && best.is_none_or(|b| start > b),
        };
        if better && grammar.hit(n, target) {
            best = Some(start);
        }
    });
    best.map(|b| buf.rope.byte_to_char(b))
}

pub fn object(tree: &Tree, grammar: Grammar, buf: &Document, head: usize, target: Target, inner: bool) -> Option<(usize, usize)> {
    let at = buf.rope.char_to_byte(head);
    let mut best = None;
    each(tree.root_node(), |n| {
        if n.start_byte() <= at && at < n.end_byte() && grammar.hit(n, target) {
            best = Some(n);
        }
    });
    let node = best?;
    let (mut a, mut b) = (node.start_byte(), node.end_byte());
    match (target, inner) {
        (Target::Parameter, false) => {
            if let Some(comma) = node.next_sibling().filter(|n| n.kind() == ",") {
                b = node.next_named_sibling().map_or(comma.end_byte(), |n| n.start_byte());
            } else if let Some(comma) = node.prev_sibling().filter(|n| n.kind() == ",") {
                a = node.prev_named_sibling().map_or(comma.start_byte(), |n| n.end_byte());
            }
        }
        (Target::Function | Target::Class, true) => {
            if let Some(body) = node.child_by_field_name("body") {
                (a, b) = (body.start_byte(), body.end_byte());
                if b - a >= 2 && buf.rope.byte(a) == b'{' && buf.rope.byte(b - 1) == b'}' {
                    (a, b) = (a + 1, b - 1);
                }
                while a < b && buf.rope.byte(a).is_ascii_whitespace() {
                    a += 1;
                }
                while b > a && buf.rope.byte(b - 1).is_ascii_whitespace() {
                    b -= 1;
                }
            }
        }
        _ => {}
    }
    Some(chars(buf, (a, b)))
}

pub fn target_of(c: char) -> Option<Target> {
    match c {
        'f' => Some(Target::Function),
        'c' => Some(Target::Class),
        'a' => Some(Target::Parameter),
        _ => None,
    }
}

fn motion(cmd: &Command) -> Option<(Target, bool, bool)> {
    use Command::*;
    Some(match cmd {
        GoToNextFunction => (Target::Function, true, false),
        GoToPrevFunction => (Target::Function, false, false),
        GoToNextClass => (Target::Class, true, false),
        GoToPrevClass => (Target::Class, false, false),
        GoToNextParameter => (Target::Parameter, true, false),
        GoToPrevParameter => (Target::Parameter, false, false),
        GoToNextComment => (Target::Comment, true, false),
        GoToPrevComment => (Target::Comment, false, false),
        SelectToNextFunction => (Target::Function, true, true),
        SelectToPrevFunction => (Target::Function, false, true),
        SelectToNextClass => (Target::Class, true, true),
        SelectToPrevClass => (Target::Class, false, true),
        SelectToNextParameter => (Target::Parameter, true, true),
        SelectToPrevParameter => (Target::Parameter, false, true),
        SelectToNextComment => (Target::Comment, true, true),
        SelectToPrevComment => (Target::Comment, false, true),
        _ => return None,
    })
}

impl Editors {
    pub(super) fn syntax_exec(&mut self, cmd: &Command) -> bool {
        use Command::*;
        let step = match cmd {
            ExpandSelection | SelectParentNode => Some(Step::Parent),
            ShrinkSelection | SelectFirstChildNode => Some(Step::Child),
            SelectNextSiblingNode => Some(Step::Next),
            SelectPrevSiblingNode => Some(Step::Prev),
            _ => None,
        };
        let jump = motion(cmd);
        if step.is_none() && jump.is_none() {
            return false;
        }
        let Some((g, t)) = self.active_tab() else { return false };
        let tab = &mut self.groups[g].tabs[t];
        let plain = tab.md.is_none() && tab.diff.is_none() && tab.merge.is_none();
        let Some(doc) = self.docs.get_mut(&tab.doc).filter(|d| plain && d.content.is_text()) else { return false };
        doc.buf.clamp(&mut tab.sels);
        let Some((grammar, tree)) = doc.syntax.tree(&doc.buf) else {
            if matches!(cmd, ExpandSelection | ShrinkSelection) {
                return false;
            }
            self.banner = notice(NO_TREE.into());
            return true;
        };
        let buf = &doc.buf;
        let mut moved = None;
        if let Some(step) = step {
            if *cmd == ShrinkSelection && let Some((before, _)) = tab.grown.pop_if(|(_, after)| buffer::same(after, &tab.sels)) {
                tab.sels = before;
            } else {
                let mut next: Vec<Sel> = tab.sels.iter().map(|s| select(tree, buf, *s, step).unwrap_or(*s)).collect();
                match step {
                    Step::Parent => grow(tab, next),
                    _ => {
                        merge_sels(&mut next);
                        tab.sels = next;
                    }
                }
            }
        } else if let Some((target, forward, extend)) = jump {
            let mut next: Vec<Sel> = tab.sels.iter().map(|s| match find(tree, grammar, buf, s.head, target, forward) {
                Some(to) if extend => Sel::new(s.anchor, to),
                Some(to) => Sel::caret(to),
                None => *s,
            }).collect();
            merge_sels(&mut next);
            moved = Some(next).filter(|next| !buffer::same(next, &tab.sels));
        }
        if let Some(next) = moved {
            self.remember();
            self.groups[g].tabs[t].sels = next;
        }
        let tab = &mut self.groups[g].tabs[t];
        tab.reveal = tab.sels.last().map(|s| s.head);
        self.want_focus = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use eframe::egui;
    use std::path::PathBuf;

    fn doc(name: &str, text: &str) -> Document {
        let mut buf = Document::from_text(text, name.into());
        buf.path = Some(PathBuf::from(name));
        buf
    }

    fn span(buf: &Document, s: Sel) -> String {
        buf.text_of(s.start(), s.end())
    }

    const SAMPLES: [(&str, &str, &str); 12] = [
        ("a.rs", "fn main() {\n    let total = add(1, 2);\n}\n", "total"),
        ("a.py", "def main():\n    total = add(1, 2)\n    return total\n", "total"),
        ("a.js", "function main() {\n  const total = add(1, 2);\n}\n", "total"),
        ("a.ts", "function main(): void {\n  const total: number = add(1, 2);\n}\n", "total"),
        ("a.tsx", "function App() {\n  return <div>{total}</div>;\n}\n", "total"),
        ("a.go", "package main\n\nfunc main() {\n\ttotal := add(1, 2)\n\t_ = total\n}\n", "total"),
        ("a.c", "int main(void) {\n    int total = add(1, 2);\n    return total;\n}\n", "total"),
        ("a.cpp", "int main() {\n    auto total = add(1, 2);\n    return total;\n}\n", "total"),
        ("a.java", "class A {\n    void main() {\n        int total = add(1, 2);\n    }\n}\n", "total"),
        ("a.cs", "class A {\n    void Main() {\n        var total = Add(1, 2);\n    }\n}\n", "total"),
        ("a.json", "{\n  \"a\": {\"total\": [1, 2]}\n}\n", "total"),
        ("a.jsx", "const App = () => <p>{total}</p>;\n", "total"),
    ];

    #[test]
    fn expands_from_an_identifier_to_the_whole_file_and_shrinks_back_in_every_grammar() {
        for (name, text, word) in SAMPLES {
            let buf = doc(name, text);
            let mut syntax = Syntax::default();
            let (_, tree) = syntax.tree(&buf).unwrap_or_else(|| panic!("{name} has no grammar"));
            assert!(!tree.root_node().has_error(), "{name}: {}", tree.root_node().to_sexp());
            let caret = Sel::caret(text.find(word).unwrap() + 1);
            let mut history = vec![caret];
            while let Some(wider) = select(tree, &buf, *history.last().unwrap(), Step::Parent) {
                let last = history.last().unwrap();
                assert!(wider.start() <= last.start() && wider.end() >= last.end() && wider.end() - wider.start() > last.end() - last.start(), "{name}");
                history.push(wider);
            }
            assert!(span(&buf, history[1]).contains(word) && span(&buf, history[1]).len() <= word.len() + 2, "{name}: {:?}", span(&buf, history[1]));
            let last = *history.last().unwrap();
            assert!(last.start() == 0 && text[last.end()..].trim().is_empty(), "{name}: ends at {last:?}");
            let mut tab_sels = vec![caret];
            let mut grown = vec![];
            for _ in 1..history.len() {
                let wider: Vec<Sel> = tab_sels.iter().map(|s| select(tree, &buf, *s, Step::Parent).unwrap()).collect();
                grown.push(std::mem::replace(&mut tab_sels, wider));
            }
            assert!(buffer::same(&tab_sels, &[last]));
            while let Some(before) = grown.pop() {
                tab_sels = before;
            }
            assert!(buffer::same(&tab_sels, &[caret]), "{name}");
        }
    }

    #[test]
    fn selects_siblings_parents_and_children() {
        let text = "fn f(a: i32, b: i32, c: i32) {}\n";
        let buf = doc("x.rs", text);
        let mut syntax = Syntax::default();
        let (_, tree) = syntax.tree(&buf).unwrap();
        let b = Sel::new(text.find("b:").unwrap(), text.find("b:").unwrap() + 6);
        assert_eq!(span(&buf, b), "b: i32");
        let next = select(tree, &buf, b, Step::Next).unwrap();
        assert_eq!(span(&buf, next), "c: i32");
        assert_eq!(span(&buf, select(tree, &buf, b, Step::Prev).unwrap()), "a: i32");
        assert_eq!(span(&buf, select(tree, &buf, next, Step::Next).unwrap()), "{}");
        let parent = select(tree, &buf, b, Step::Parent).unwrap();
        assert_eq!(span(&buf, parent), "(a: i32, b: i32, c: i32)");
        assert_eq!(span(&buf, select(tree, &buf, parent, Step::Child).unwrap()), "a: i32");
        assert_eq!(span(&buf, select(tree, &buf, b, Step::Child).unwrap()), "b");
        assert!(select(tree, &buf, Sel::caret(text.find("b:").unwrap()), Step::Child).is_none());
        let whole = Sel::new(0, text.len() - 1);
        assert!(select(tree, &buf, whole, Step::Parent).is_none_or(|s| s.start() == 0));
    }

    #[test]
    fn motions_find_functions_classes_parameters_and_comments() {
        let text = "// one\nstruct S;\nfn a(x: u8, y: u8) {}\n/* two */\nimpl S {\n    fn b() {}\n}\n";
        let buf = doc("m.rs", text);
        let mut syntax = Syntax::default();
        let (grammar, tree) = syntax.tree(&buf).unwrap();
        let at = |s: &str| text.find(s).unwrap();
        let go = |head: usize, target: Target, forward: bool| find(tree, grammar, &buf, head, target, forward);
        assert_eq!(go(0, Target::Function, true), Some(at("fn a")));
        assert_eq!(go(at("fn a"), Target::Function, true), Some(at("fn b")));
        assert_eq!(go(at("fn b"), Target::Function, true), None);
        assert_eq!(go(at("fn b"), Target::Function, false), Some(at("fn a")));
        assert_eq!(go(0, Target::Class, true), Some(at("struct")));
        assert_eq!(go(at("struct"), Target::Class, true), Some(at("impl")));
        assert_eq!(go(at("impl"), Target::Class, false), Some(at("struct")));
        assert_eq!(go(0, Target::Parameter, true), Some(at("x:")));
        assert_eq!(go(at("x:"), Target::Parameter, true), Some(at("y:")));
        assert_eq!(go(at("y:"), Target::Parameter, false), Some(at("x:")));
        assert_eq!(go(at("struct"), Target::Comment, true), Some(at("/*")));
        assert_eq!(go(at("/*"), Target::Comment, false), Some(0));
        assert_eq!(go(0, Target::Comment, false), None);

        let py = "class A:\n    def f(self, x):\n        # note\n        return g(x, 1)\n";
        let buf = doc("m.py", py);
        let mut syntax = Syntax::default();
        let (grammar, tree) = syntax.tree(&buf).unwrap();
        let at = |s: &str| py.find(s).unwrap();
        assert_eq!(find(tree, grammar, &buf, 0, Target::Function, true), Some(at("def")));
        assert_eq!(find(tree, grammar, &buf, at("def"), Target::Comment, true), Some(at("# note")));
        assert_eq!(find(tree, grammar, &buf, at("return"), Target::Parameter, true), Some(at("x, 1")));
        assert_eq!(find(tree, grammar, &buf, at("def"), Target::Class, false), Some(0));
    }

    #[test]
    fn text_objects_cover_functions_classes_and_arguments() {
        let text = "impl S {\n    fn f(a: u8, b: u8) {\n        g(a);\n    }\n}\n";
        let buf = doc("o.rs", text);
        let mut syntax = Syntax::default();
        let (grammar, tree) = syntax.tree(&buf).unwrap();
        let head = text.find("g(a)").unwrap();
        let get = |target, inner| object(tree, grammar, &buf, head, target, inner).map(|(a, b)| buf.text_of(a, b));
        assert_eq!(get(Target::Function, false).unwrap(), "fn f(a: u8, b: u8) {\n        g(a);\n    }");
        assert_eq!(get(Target::Function, true).unwrap(), "g(a);");
        assert_eq!(get(Target::Class, true).unwrap(), "fn f(a: u8, b: u8) {\n        g(a);\n    }");
        assert!(get(Target::Class, false).unwrap().starts_with("impl S {"));
        let first = text.find("a: u8").unwrap();
        let arg = |head, inner| object(tree, grammar, &buf, head, Target::Parameter, inner).map(|(a, b)| buf.text_of(a, b));
        assert_eq!(arg(first, true).unwrap(), "a: u8");
        assert_eq!(arg(first, false).unwrap(), "a: u8, ");
        assert_eq!(arg(text.find("b: u8").unwrap(), false).unwrap(), ", b: u8");
        assert_eq!(object(tree, grammar, &buf, 0, Target::Parameter, true), None);
    }

    #[test]
    fn no_tree_is_built_until_a_syntax_command_runs_and_shrink_returns_to_what_expand_left() {
        let dir = std::env::temp_dir().join(format!("halo-syntax-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lazy.rs");
        std::fs::write(&path, "fn main() {\n    let value = compute(1, 2);\n}\n").unwrap();
        let (ctx, settings) = (egui::Context::default(), Settings { lsp: false, ..Settings::default() });
        let mut editors = Editors::new();
        editors.open(&path);
        editors.finish_loads();
        let frame = |editors: &mut Editors| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 600.0))), focused: true, ..Default::default() };
            ctx.run_ui(input, |ui| editors.ui(ui, &crate::theme::Theme::dark(), &settings, &crate::git::Git::new(), &mut vec![])).textures_delta.clear();
        };
        for _ in 0..3 {
            frame(&mut editors);
        }
        let parsed = |e: &Editors| e.docs.values().next().unwrap().syntax.parsed();
        assert!(!parsed(&editors));
        let (g, t) = editors.active_tab().unwrap();
        editors.groups[g].tabs[t].sels = vec![Sel::caret(22), Sel::caret(36)];
        let spans = |e: &Editors| e.groups[g].tabs[t].sels.iter().map(|s| (s.start(), s.end())).collect::<Vec<_>>();
        editors.exec(&Command::ExpandSelection, &settings, &ctx);
        assert!(parsed(&editors));
        assert_eq!(spans(&editors), [(20, 25), (36, 37)]);
        editors.exec(&Command::ExpandSelection, &settings, &ctx);
        editors.exec(&Command::ExpandSelection, &settings, &ctx);
        assert_eq!(spans(&editors).len(), 1);
        for _ in 0..3 {
            editors.exec(&Command::ShrinkSelection, &settings, &ctx);
        }
        assert_eq!(spans(&editors), [(22, 22), (36, 36)]);
        editors.groups[g].tabs[t].sels = vec![Sel::caret(0)];
        editors.exec(&Command::GoToNextParameter, &settings, &ctx);
        assert_eq!(spans(&editors), [(36, 36)]);
        editors.exec(&Command::SelectToNextParameter, &settings, &ctx);
        assert_eq!(spans(&editors), [(36, 39)]);
        editors.exec(&Command::GoBack, &settings, &ctx);
        assert_eq!(spans(&editors), [(36, 36)]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
