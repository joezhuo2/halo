import re
import sys


EXTRA = """
alloc args async await backend backtrace bool boolean bytecode cache checkbox cli codebase config configs const crate
cursor dataset datasets debugger deserialize dropdown enum enums env filesystem frontend gif git github gitignore glob
gpu hostname html http https hyperlink inline io json lexer lexers linter linting localhost lookup lookups macro macros
metadata middleware mutex namespace namespaces natively nil noop npm oauth online param params parser parsers plugin
plugins popup popups postgres prefetch preprocessor proc readme refactor refactoring regex repo repos runtime rustc
serde serialize sql ssh stdin stdout struct structs stderr subcommand syscall tcp timestamp timestamps todo toml tokenizer
tooltip tooltips udp uint unicode unix url urls utf util utils uuid validator vec webview wasm whitespace workspace
yaml
""".split()


def read_rules(aff_path):
    rules = {}
    cross = {}
    for line in open(aff_path, encoding="utf-8"):
        parts = line.split()
        if len(parts) >= 4 and parts[0] in ("PFX", "SFX"):
            kind, flag = parts[0], parts[1]
            if parts[2] in ("Y", "N") and parts[3].isdigit():
                cross[(kind, flag)] = parts[2] == "Y"
                continue
            strip = "" if parts[2] == "0" else parts[2]
            add = parts[3].split("/")[0]
            add = "" if add == "0" else add
            cond = parts[4] if len(parts) > 4 else "."
            pattern = "^" + cond if kind == "PFX" else cond + "$"
            rules.setdefault((kind, flag), []).append((strip, add, re.compile(pattern)))
    return rules, cross


def apply(kind, rule, word):
    strip, add, pattern = rule
    if not pattern.search(word):
        return None
    if kind == "PFX":
        if strip and not word.startswith(strip):
            return None
        return add + word[len(strip):]
    if strip and not word.endswith(strip):
        return None
    return word[: len(word) - len(strip)] + add


def expand(stem, flags, rules, cross):
    forms = {stem}
    prefixed = []
    suffixed = []
    for flag in flags:
        for kind in ("PFX", "SFX"):
            for rule in rules.get((kind, flag), []):
                made = apply(kind, rule, stem)
                if made is None:
                    continue
                forms.add(made)
                if cross.get((kind, flag)):
                    (prefixed if kind == "PFX" else suffixed).append((made, rule))
    for _, prefix in prefixed:
        for _, suffix in suffixed:
            first = apply("PFX", prefix, stem)
            both = apply("SFX", suffix, first) if first else None
            if both:
                forms.add(both)
    return forms


def main(dic_path, aff_path, out_path):
    rules, cross = read_rules(aff_path)
    words = set()
    lines = open(dic_path, encoding="utf-8").read().splitlines()[1:]
    for line in lines:
        entry = line.split()[0] if line.strip() else ""
        if not entry:
            continue
        stem, _, flags = entry.partition("/")
        if "c" in flags:
            continue
        for form in expand(stem, flags, rules, cross):
            form = form.replace("’", "'")
            if form and all(c.isalpha() or c == "'" for c in form) and any(c.isalpha() for c in form):
                words.add(form.lower())
    words.update(EXTRA)
    with open(out_path, "w", encoding="utf-8", newline="\n") as out:
        out.write("\n".join(sorted(words)) + "\n")
    print(len(words), "words")


if __name__ == "__main__":
    main(*sys.argv[1:4])
