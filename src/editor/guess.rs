enum Rule {
    Starts(&'static str),
    Has(&'static str),
    Ends(&'static str),
    Both(&'static str, &'static str),
}

use Rule::{Both, Ends, Has, Starts};

type Language = (&'static str, &'static [(u32, Rule)]);

const LANGUAGES: &[Language] = &[
    ("Python", &[
        (3, Both("def ", "):")), (3, Both("class ", ":")), (2, Both("from ", " import ")), (1, Starts("import ")), (2, Starts("elif ")),
        (2, Has("self.")), (3, Has("__name__")), (1, Has("print(")), (2, Both("for ", " in ")), (1, Ends(":")),
    ]),
    ("Rust", &[
        (3, Both("fn ", "{")), (3, Has("let mut ")), (3, Starts("impl ")), (3, Starts("use std::")), (3, Starts("use crate::")), (2, Starts("pub ")),
        (3, Has("println!(")), (3, Starts("#[")), (2, Has(" -> ")), (2, Both("match ", "{")), (2, Has("::new(")),
    ]),
    ("Go", &[
        (4, Starts("package ")), (3, Both("func ", "{")), (2, Has(" := ")), (3, Starts("import (")), (2, Has("fmt.")), (2, Has("err != nil")),
    ]),
    ("Java", &[
        (3, Has("public static void main")), (3, Has("System.out.")), (3, Starts("import java")), (2, Both("public class ", "{")),
        (2, Starts("private ")), (1, Starts("public ")), (2, Starts("package ")), (1, Starts("@Override")),
    ]),
    ("C#", &[
        (4, Starts("using System")), (3, Starts("namespace ")), (3, Has("Console.Write")), (2, Starts("public class ")),
        (2, Has("static void Main")), (1, Starts("public ")), (2, Has("{ get; set; }")),
    ]),
    ("C++", &[
        (2, Starts("#include <")), (3, Has("std::")), (3, Has("cout <<")), (3, Starts("using namespace ")), (3, Starts("template")),
        (1, Has("int main(")), (2, Has("nullptr")), (2, Ends("public:")), (2, Ends("private:")),
    ]),
    ("C", &[
        (2, Starts("#include <")), (2, Both("#include <", ".h>")), (2, Has("printf(")), (1, Has("int main(")), (2, Starts("#define ")),
        (2, Starts("typedef struct")), (2, Has("malloc(")), (1, Has("->")),
    ]),
    ("JavaScript", &[
        (2, Both("const ", " = ")), (2, Both("let ", " = ")), (2, Both("var ", " = ")), (2, Both("function ", "{")), (2, Has(" => ")),
        (3, Has("console.log(")), (2, Has("require(")), (2, Both("import ", " from ")), (2, Starts("export ")), (2, Has("document.")),
        (1, Has("===")), (2, Has("async ")),
    ]),
    ("PHP", &[(6, Starts("<?php")), (2, Both("$", " = ")), (2, Starts("echo ")), (2, Has("->")), (2, Both("function ", "("))]),
    ("Ruby", &[
        (3, Starts("end")), (2, Starts("def ")), (2, Starts("puts ")), (2, Starts("require '")), (3, Starts("attr_")), (2, Has(" do |")),
        (2, Both("class ", " < ")), (2, Starts("module ")),
    ]),
    ("Bourne Again Shell (bash)", &[
        (2, Starts("echo ")), (3, Starts("fi")), (3, Both("if [", "then")), (2, Has("$(")), (2, Starts("export ")), (3, Starts("esac")),
        (2, Starts("done")), (2, Has("${")), (2, Starts("sudo ")), (2, Starts("set -")),
    ]),
    ("SQL", &[
        (3, Starts("select ")), (3, Starts("insert into ")), (3, Starts("create table ")), (3, Starts("update ")), (3, Starts("delete from ")),
        (3, Starts("alter table ")), (2, Starts("from ")), (2, Starts("where ")), (2, Has(" join ")), (2, Starts("order by ")), (2, Starts("group by ")),
    ]),
    ("CSS", &[
        (2, Starts("@media ")), (2, Starts("@import ")), (2, Both(".", "{")), (2, Both("#", "{")), (2, Both("color:", ";")), (2, Both("margin", ";")),
        (2, Both("padding", ";")), (2, Both("display:", ";")), (2, Both("font-", ";")), (2, Both("background", ";")), (1, Has("px;")),
    ]),
    ("HTML", &[
        (6, Starts("<!doctype html")), (4, Starts("<html")), (2, Starts("<div")), (2, Starts("<head")), (2, Starts("<body")), (2, Starts("<p>")),
        (2, Starts("<script")), (2, Starts("<a href")), (2, Has("</div>")), (2, Starts("<span")), (2, Starts("<ul")), (2, Starts("<h1")),
    ]),
    ("XML", &[(8, Starts("<?xml")), (2, Has("xmlns"))]),
    ("YAML", &[(3, Starts("---")), (2, Starts("- name:")), (2, Starts("version:")), (2, Starts("- ")), (1, Ends(":"))]),
    ("Markdown", &[
        (2, Starts("# ")), (3, Starts("## ")), (3, Starts("### ")), (3, Starts("```")), (2, Starts("- [")), (2, Has("](http")), (1, Has("**")),
        (1, Starts("> ")), (1, Starts("* ")),
    ]),
];

fn hit(rule: &Rule, line: &str) -> bool {
    match rule {
        Starts(text) => line.starts_with(text),
        Has(text) => line.contains(text),
        Ends(text) => line.ends_with(text),
        Both(start, rest) => line.strip_prefix(start).is_some_and(|after| after.contains(rest)),
    }
}

// shortcut: keyword scoring on the first 200 lines, not a trained classifier; replace it if wrong guesses show up
pub fn language(text: &str) -> Option<&'static str> {
    let lines: Vec<String> = text.lines().take(200).map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect();
    let first = lines.first()?;
    if let Some(program) = first.strip_prefix("#!") {
        let found = [("python", "Python"), ("node", "JavaScript"), ("ruby", "Ruby"), ("php", "PHP"), ("sh", "Bourne Again Shell (bash)")];
        return found.iter().find(|(name, _)| program.contains(name)).map(|f| f.1);
    }
    let whole = text.trim();
    if whole.len() > 2 && (whole.starts_with('{') || whole.starts_with('[')) && serde_json::from_str::<serde_json::Value>(whole).is_ok() {
        return Some("JSON");
    }
    let mut scores: Vec<(u32, &'static str)> = LANGUAGES
        .iter()
        .map(|(name, rules)| {
            // SQL and HTML keywords come in either case; nothing else is lowered, so `Console.` and `System.` still tell apart
            let lower = matches!(*name, "SQL" | "HTML");
            let score = rules
                .iter()
                .map(|(weight, rule)| weight * lines.iter().filter(|l| if lower { hit(rule, &l.to_lowercase()) } else { hit(rule, l) }).take(3).count() as u32)
                .sum();
            (score, *name)
        })
        .collect();
    scores.sort_by_key(|score| std::cmp::Reverse(score.0));
    let (best, next) = (scores[0], scores[1]);
    (best.0 >= 6 && best.0 >= next.0 + 3).then_some(best.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guesses_common_languages_and_leaves_prose_alone() {
        let samples = [
            ("Python", "import os\n\ndef main(argv):\n    for name in argv:\n        print(name)\n\nif __name__ == '__main__':\n    main(os.sys.argv)\n"),
            ("Rust", "use std::fmt;\n\n#[derive(Debug)]\nstruct Point { x: i32 }\n\nfn main() {\n    let mut p = Point { x: 1 };\n    println!(\"{p:?}\");\n}\n"),
            ("Go", "package main\n\nimport (\n\t\"fmt\"\n)\n\nfunc main() {\n\tname := \"halo\"\n\tfmt.Println(name)\n}\n"),
            ("Java", "import java.util.List;\n\npublic class Main {\n    public static void main(String[] args) {\n        System.out.println(\"hi\");\n    }\n}\n"),
            ("C#", "using System;\n\nnamespace App\n{\n    public class Program\n    {\n        static void Main()\n        {\n            Console.WriteLine(\"hi\");\n        }\n    }\n}\n"),
            ("C++", "#include <iostream>\n#include <vector>\n\nint main() {\n    std::vector<int> v;\n    std::cout << v.size();\n    return 0;\n}\n"),
            ("C", "#include <stdio.h>\n#include <stdlib.h>\n\n#define SIZE 4\n\nint main(void) {\n    char *p = malloc(SIZE);\n    printf(\"%p\", p);\n    return 0;\n}\n"),
            ("JavaScript", "const fs = require('fs');\n\nfunction read(path) {\n  const text = fs.readFileSync(path);\n  console.log(text);\n}\n\nexport default read;\n"),
            ("PHP", "<?php\n$name = 'halo';\necho $name;\n"),
            ("Ruby", "require 'json'\n\nclass Dog < Animal\n  attr_reader :name\n\n  def bark\n    puts 'woof'\n  end\nend\n"),
            ("Bourne Again Shell (bash)", "set -e\nexport PATH=\"$HOME/bin:$PATH\"\nif [ -f build.sh ]; then\n  echo \"building $(pwd)\"\nfi\n"),
            ("Bourne Again Shell (bash)", "#!/usr/bin/env bash\nls\n"),
            ("Python", "#!/usr/bin/env python3\nx = 1\n"),
            ("SQL", "SELECT id, name\nFROM users\nWHERE active = 1\nORDER BY name;\n"),
            ("CSS", ".card {\n  display: flex;\n  padding: 8px;\n  color: #333;\n}\n\n#main {\n  margin: 0 auto;\n}\n"),
            ("HTML", "<!DOCTYPE html>\n<html>\n<head><title>x</title></head>\n<body>\n<div class=\"a\">hi</div>\n</body>\n</html>\n"),
            ("XML", "<?xml version=\"1.0\"?>\n<project xmlns=\"http://maven.apache.org/POM/4.0.0\">\n  <name>x</name>\n</project>\n"),
            ("JSON", "{\n  \"name\": \"halo\",\n  \"tags\": [1, 2]\n}\n"),
            ("YAML", "---\nversion: 2\nservices:\n  web:\n    image: nginx\n    ports:\n      - 80\n      - 443\n"),
            ("Markdown", "# Title\n\n## Install\n\n```sh\ncargo build\n```\n\n- [x] done\n"),
        ];
        for (name, text) in samples {
            assert_eq!(language(text), Some(name), "{text}");
            assert_eq!(super::super::highlight::Highlighter::named(name, &ropey::Rope::new()).language, name, "no grammar is called {name}");
        }
        for prose in ["", "hello there", "Dear team,\n\nThe meeting moved to Friday. Please bring: notes, laptops.\n\nThanks,\nJoe\n", "todo:\nbuy milk\ncall mom\n", "{ not json"] {
            assert_eq!(language(prose), None, "{prose}");
        }
    }
}
