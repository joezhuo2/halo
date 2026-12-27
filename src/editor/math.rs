use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{Color32, FontId, Galley, Painter, Pos2, Rect, Shape, Stroke, Vec2, epaint::FontsView, pos2, vec2};

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Glyph { at: Vec2, text: String, size: f32, italic: bool, color: Option<Color32> },
    Rule(Rect, Option<Color32>),
    Path(Vec<Vec2>, f32, Option<Color32>),
    Dot(Vec2, f32, Option<Color32>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MathBox {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    pub items: Vec<Item>,
}

impl MathBox {
    fn put(&mut self, other: MathBox, dx: f32, dy: f32) {
        let d = vec2(dx, dy);
        self.items.extend(other.items.into_iter().map(|item| match item {
            Item::Glyph { at, text, size, italic, color } => Item::Glyph { at: at + d, text, size, italic, color },
            Item::Rule(r, c) => Item::Rule(r.translate(d), c),
            Item::Path(p, w, c) => Item::Path(p.into_iter().map(|p| p + d).collect(), w, c),
            Item::Dot(p, r, c) => Item::Dot(p + d, r, c),
        }));
        self.width = self.width.max(dx + other.width);
        self.ascent = self.ascent.max(other.ascent - dy);
        self.descent = self.descent.max(other.descent + dy);
    }

    fn tint(&mut self, c: Color32) {
        for item in &mut self.items {
            let (Item::Glyph { color: slot, .. } | Item::Rule(_, slot) | Item::Path(_, _, slot) | Item::Dot(_, _, slot)) = item;
            slot.get_or_insert(c);
        }
    }
}

pub trait Fonts {
    fn measure(&mut self, text: &str, size: f32, italic: bool) -> [f32; 3];
    fn has(&mut self, c: char) -> bool;
}

fn job(text: &str, size: f32, italic: bool, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::single_section(text.to_owned(), TextFormat { font_id: FontId::proportional(size), color, italics: italic, ..Default::default() });
    job.wrap.max_width = f32::INFINITY;
    job
}

fn baseline(galley: &Galley) -> Option<f32> {
    let row = galley.rows.first()?;
    Some(row.pos.y + row.row.glyphs.first()?.pos.y)
}

impl Fonts for FontsView<'_> {
    fn measure(&mut self, text: &str, size: f32, italic: bool) -> [f32; 3] {
        let galley = self.layout_job(job(text, size, italic, Color32::WHITE));
        let Some(base) = baseline(&galley) else { return [galley.size().x, 0.0, 0.0] };
        let (mut asc, mut desc) = (f32::MIN, f32::MIN);
        for row in &galley.rows {
            for g in row.row.glyphs.iter().filter(|g| g.uv_rect.size.y > 0.0) {
                let top = row.pos.y + g.pos.y + g.uv_rect.offset.y;
                (asc, desc) = (asc.max(base - top), desc.max(top + g.uv_rect.size.y - base));
            }
        }
        if asc == f32::MIN { [galley.size().x, 0.0, 0.0] } else { [galley.size().x, asc, desc] }
    }

    fn has(&mut self, c: char) -> bool {
        self.has_glyph(&FontId::proportional(crate::ui::LARGE), c)
    }
}

pub fn paint(painter: &Painter, b: &MathBox, origin: Pos2, color: Color32) {
    for item in &b.items {
        match item {
            Item::Glyph { at, text, size, italic, color: c } => {
                let galley = painter.layout_job(job(text, *size, *italic, c.unwrap_or(color)));
                let base = baseline(&galley).unwrap_or(0.0);
                painter.galley(origin + *at - vec2(0.0, base), galley, color);
            }
            Item::Rule(r, c) => {
                painter.rect_filled(r.translate(origin.to_vec2()), 0.0, c.unwrap_or(color));
            }
            Item::Path(points, w, c) => {
                painter.add(Shape::line(points.iter().map(|p| origin + *p).collect(), Stroke::new(*w, c.unwrap_or(color))));
            }
            Item::Dot(p, r, c) => {
                painter.circle_filled(origin + *p, *r, c.unwrap_or(color));
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Class {
    Ord,
    Op,
    Bin,
    Rel,
    Open,
    Close,
    Punct,
    Inner,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Font {
    Normal,
    Rm,
    Bf,
    It,
    Bb,
    Cal,
    Frak,
    Sf,
    Tt,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Acc {
    Hat,
    Check,
    Tilde,
    Bar,
    Vec,
    Dot,
    Ddot,
    Under,
    OverBrace,
    UnderBrace,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Env {
    Matrix,
    Cases,
    Aligned,
    Gathered,
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Sym(Class, String, bool, Option<char>),
    Group(Vec<Node>),
    Scripts(Box<Node>, Option<Box<Node>>, Option<Box<Node>>),
    Frac(Box<Node>, Box<Node>, Option<u8>, bool),
    Sqrt(Option<Box<Node>>, Box<Node>),
    Op(String, bool, Option<bool>),
    Delim(char, Box<Node>, char),
    Big(char, f32, Class),
    Accent(Acc, Box<Node>),
    Space(f32),
    Grid(Vec<Vec<Node>>, Vec<char>, char, char, Env),
    Color(Color32, Box<Node>),
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Cmd(String),
    Ch(char),
}

fn lex(s: &str) -> Vec<Tok> {
    let (mut out, mut it) = (vec![], s.chars().peekable());
    while let Some(c) = it.next() {
        match c {
            '\\' => {
                let mut name = String::new();
                while let Some(&n) = it.peek().filter(|n| n.is_ascii_alphabetic()) {
                    name.push(n);
                    it.next();
                }
                if name.is_empty()
                    && let Some(n) = it.next()
                {
                    name.push(n);
                }
                out.push(Tok::Cmd(name));
            }
            '%' => {
                for n in it.by_ref() {
                    if n == '\n' {
                        break;
                    }
                }
            }
            c => out.push(Tok::Ch(c)),
        }
    }
    out
}

fn greek(name: &str) -> Option<&'static str> {
    Some(match name {
        "alpha" => "α", "beta" => "β", "gamma" => "γ", "delta" => "δ", "epsilon" => "ϵ", "varepsilon" => "ε", "zeta" => "ζ", "eta" => "η", "theta" => "θ", "vartheta" => "ϑ",
        "iota" => "ι", "kappa" => "κ", "lambda" => "λ", "mu" => "μ", "nu" => "ν", "xi" => "ξ", "omicron" => "ο", "pi" => "π", "varpi" => "ϖ", "rho" => "ρ", "varrho" => "ϱ",
        "sigma" => "σ", "varsigma" => "ς", "tau" => "τ", "upsilon" => "υ", "phi" => "ϕ", "varphi" => "φ", "chi" => "χ", "psi" => "ψ", "omega" => "ω",
        _ => return None,
    })
}

fn symbol(name: &str) -> Option<(Class, &'static str)> {
    use Class::*;
    Some(match name {
        "Gamma" => (Ord, "Γ"), "Delta" => (Ord, "Δ"), "Theta" => (Ord, "Θ"), "Lambda" => (Ord, "Λ"), "Xi" => (Ord, "Ξ"), "Pi" => (Ord, "Π"), "Sigma" => (Ord, "Σ"), "Upsilon" => (Ord, "Υ"), "Phi" => (Ord, "Φ"), "Psi" => (Ord, "Ψ"), "Omega" => (Ord, "Ω"),
        "infty" => (Ord, "∞"), "partial" => (Ord, "∂"), "nabla" => (Ord, "∇"), "forall" => (Ord, "∀"), "exists" => (Ord, "∃"), "nexists" => (Ord, "∄"), "emptyset" | "varnothing" => (Ord, "∅"),
        "neg" | "lnot" => (Ord, "¬"), "hbar" => (Ord, "ℏ"), "ell" => (Ord, "ℓ"), "Re" => (Ord, "ℜ"), "Im" => (Ord, "ℑ"), "aleph" => (Ord, "ℵ"), "wp" => (Ord, "℘"), "angle" => (Ord, "∠"), "triangle" => (Ord, "△"),
        "prime" => (Ord, "′"), "top" => (Ord, "⊤"), "bot" => (Ord, "⊥"), "dagger" => (Ord, "†"), "ddagger" => (Ord, "‡"), "ldots" | "dots" | "dotsc" | "dotso" => (Inner, "…"), "cdots" | "dotsb" | "dotsm" => (Inner, "⋯"),
        "vdots" => (Ord, "⋮"), "ddots" => (Inner, "⋱"), "imath" => (Ord, "ı"), "jmath" => (Ord, "ȷ"), "surd" => (Ord, "√"), "flat" => (Ord, "♭"), "sharp" => (Ord, "♯"), "natural" => (Ord, "♮"),
        "clubsuit" => (Ord, "♣"), "diamondsuit" => (Ord, "♢"), "heartsuit" => (Ord, "♡"), "spadesuit" => (Ord, "♠"), "checkmark" => (Ord, "✓"), "degree" => (Ord, "°"), "circ" => (Bin, "∘"),
        "#" => (Ord, "#"), "$" => (Ord, "$"), "%" => (Ord, "%"), "&" => (Ord, "&"), "_" => (Ord, "_"), "backslash" => (Ord, "\\"), "|" | "Vert" => (Ord, "‖"), "vert" => (Ord, "|"),
        "{" | "lbrace" => (Open, "{"), "}" | "rbrace" => (Close, "}"), "langle" => (Open, "⟨"), "rangle" => (Close, "⟩"), "lfloor" => (Open, "⌊"), "rfloor" => (Close, "⌋"), "lceil" => (Open, "⌈"), "rceil" => (Close, "⌉"),
        "lvert" => (Open, "|"), "rvert" => (Close, "|"), "lVert" => (Open, "‖"), "rVert" => (Close, "‖"),
        "pm" => (Bin, "±"), "mp" => (Bin, "∓"), "times" => (Bin, "×"), "div" => (Bin, "÷"), "cdot" => (Bin, "⋅"), "ast" => (Bin, "∗"), "star" => (Bin, "⋆"), "bullet" => (Bin, "∙"),
        "oplus" => (Bin, "⊕"), "ominus" => (Bin, "⊖"), "otimes" => (Bin, "⊗"), "odot" => (Bin, "⊙"), "oslash" => (Bin, "⊘"), "cup" => (Bin, "∪"), "cap" => (Bin, "∩"), "setminus" => (Bin, "∖"),
        "wedge" | "land" => (Bin, "∧"), "vee" | "lor" => (Bin, "∨"), "sqcup" => (Bin, "⊔"), "sqcap" => (Bin, "⊓"), "uplus" => (Bin, "⊎"), "wr" => (Bin, "≀"), "diamond" => (Bin, "⋄"), "bmod" => (Bin, "mod"),
        "leq" | "le" => (Rel, "≤"), "geq" | "ge" => (Rel, "≥"), "neq" | "ne" => (Rel, "≠"), "approx" => (Rel, "≈"), "equiv" => (Rel, "≡"), "sim" => (Rel, "∼"), "simeq" => (Rel, "≃"), "cong" => (Rel, "≅"),
        "propto" => (Rel, "∝"), "ll" => (Rel, "≪"), "gg" => (Rel, "≫"), "in" => (Rel, "∈"), "notin" => (Rel, "∉"), "ni" | "owns" => (Rel, "∋"), "subset" => (Rel, "⊂"), "supset" => (Rel, "⊃"),
        "subseteq" => (Rel, "⊆"), "supseteq" => (Rel, "⊇"), "subsetneq" => (Rel, "⊊"), "supsetneq" => (Rel, "⊋"), "to" | "rightarrow" => (Rel, "→"), "leftarrow" | "gets" => (Rel, "←"), "leftrightarrow" => (Rel, "↔"),
        "Rightarrow" => (Rel, "⇒"), "Leftarrow" => (Rel, "⇐"), "Leftrightarrow" => (Rel, "⇔"), "implies" | "Longrightarrow" => (Rel, "⟹"), "impliedby" | "Longleftarrow" => (Rel, "⟸"), "iff" | "Longleftrightarrow" => (Rel, "⟺"),
        "mapsto" => (Rel, "↦"), "longmapsto" => (Rel, "⟼"), "longrightarrow" => (Rel, "⟶"), "longleftarrow" => (Rel, "⟵"), "longleftrightarrow" => (Rel, "⟷"), "uparrow" => (Rel, "↑"), "downarrow" => (Rel, "↓"),
        "updownarrow" => (Rel, "↕"), "Uparrow" => (Rel, "⇑"), "Downarrow" => (Rel, "⇓"), "nearrow" => (Rel, "↗"), "searrow" => (Rel, "↘"), "swarrow" => (Rel, "↙"), "nwarrow" => (Rel, "↖"), "hookrightarrow" => (Rel, "↪"), "hookleftarrow" => (Rel, "↩"),
        "rightleftharpoons" => (Rel, "⇌"), "perp" => (Rel, "⊥"), "parallel" => (Rel, "∥"), "mid" => (Rel, "∣"), "nmid" => (Rel, "∤"), "vdash" => (Rel, "⊢"), "dashv" => (Rel, "⊣"), "models" => (Rel, "⊨"),
        "prec" => (Rel, "≺"), "succ" => (Rel, "≻"), "preceq" => (Rel, "⪯"), "succeq" => (Rel, "⪰"), "asymp" => (Rel, "≍"), "doteq" => (Rel, "≐"), "coloneqq" => (Rel, "≔"), "leqslant" => (Rel, "⩽"), "geqslant" => (Rel, "⩾"),
        "lt" => (Rel, "<"), "gt" => (Rel, ">"), "colon" => (Punct, ":"), "ldotp" => (Punct, "."), "cdotp" => (Punct, "⋅"),
        _ => return None,
    })
}

fn big_op(name: &str) -> Option<&'static str> {
    Some(match name {
        "sum" => "∑", "prod" => "∏", "coprod" => "∐", "int" => "∫", "iint" => "∬", "iiint" => "∭", "oint" => "∮", "bigcup" => "⋃", "bigcap" => "⋂",
        "bigoplus" => "⨁", "bigotimes" => "⨂", "bigodot" => "⨀", "bigvee" => "⋁", "bigwedge" => "⋀", "bigsqcup" => "⨆", "biguplus" => "⨄",
        _ => return None,
    })
}

const LIMIT_OPS: [&str; 12] = ["lim", "limsup", "liminf", "max", "min", "sup", "inf", "det", "gcd", "Pr", "argmax", "argmin"];
const FUNCTIONS: [&str; 24] = ["sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "coth", "log", "ln", "lg", "exp", "dim", "ker", "hom", "arg", "deg", "lcm", "sgn"];

fn delimiter(tok: &Tok) -> Option<char> {
    Some(match tok {
        Tok::Ch(c @ ('(' | ')' | '[' | ']' | '|' | '/' | '.' | '<' | '>')) => match c {
            '<' => '⟨',
            '>' => '⟩',
            c => *c,
        },
        Tok::Cmd(name) => match name.as_str() {
            "{" | "lbrace" => '{',
            "}" | "rbrace" => '}',
            "|" | "Vert" | "lVert" | "rVert" => '‖',
            "vert" | "lvert" | "rvert" => '|',
            "langle" => '⟨',
            "rangle" => '⟩',
            "lfloor" => '⌊',
            "rfloor" => '⌋',
            "lceil" => '⌈',
            "rceil" => '⌉',
            "backslash" => '\\',
            "uparrow" => '↑',
            "downarrow" => '↓',
            _ => return None,
        },
        _ => return None,
    })
}

fn styled(c: char, font: Font) -> char {
    let (upper, lower, digit, exceptions): (u32, u32, u32, &[(char, char)]) = match font {
        Font::Bf => (0x1D400, 0x1D41A, 0x1D7CE, &[]),
        Font::Bb => (0x1D538, 0x1D552, 0x1D7D8, &[('C', 'ℂ'), ('H', 'ℍ'), ('N', 'ℕ'), ('P', 'ℙ'), ('Q', 'ℚ'), ('R', 'ℝ'), ('Z', 'ℤ')]),
        Font::Cal => (0x1D49C, 0x1D4B6, 0, &[('B', 'ℬ'), ('E', 'ℰ'), ('F', 'ℱ'), ('H', 'ℋ'), ('I', 'ℐ'), ('L', 'ℒ'), ('M', 'ℳ'), ('R', 'ℛ'), ('e', 'ℯ'), ('g', 'ℊ'), ('o', 'ℴ')]),
        Font::Frak => (0x1D504, 0x1D51E, 0, &[('C', 'ℭ'), ('H', 'ℌ'), ('I', 'ℑ'), ('R', 'ℜ'), ('Z', 'ℨ')]),
        Font::Sf => (0x1D5A0, 0x1D5BA, 0x1D7E2, &[]),
        Font::Tt => (0x1D670, 0x1D68A, 0x1D7F6, &[]),
        _ => return c,
    };
    if let Some((_, e)) = exceptions.iter().find(|e| e.0 == c) {
        return *e;
    }
    let code = match c {
        'A'..='Z' => upper + (c as u32 - 'A' as u32),
        'a'..='z' => lower + (c as u32 - 'a' as u32),
        '0'..='9' if digit > 0 => digit + (c as u32 - '0' as u32),
        _ => return c,
    };
    char::from_u32(code).unwrap_or(c)
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
    font: Font,
    depth: usize,
}

type Res<T> = Result<T, String>;

impl Parser {
    fn skip_ws(&mut self) {
        while matches!(self.toks.get(self.at), Some(Tok::Ch(c)) if c.is_whitespace()) {
            self.at += 1;
        }
    }

    fn peek(&mut self) -> Option<Tok> {
        self.skip_ws();
        self.toks.get(self.at).cloned()
    }

    fn next(&mut self) -> Option<Tok> {
        let tok = self.peek();
        self.at += tok.is_some() as usize;
        tok
    }

    fn expect(&mut self, c: char) -> Res<()> {
        match self.next() {
            Some(Tok::Ch(x)) if x == c => Ok(()),
            _ => Err(format!("Missing {c}")),
        }
    }

    fn deeper(&mut self) -> Res<()> {
        self.depth += 1;
        if self.depth > 100 { Err("Formula is nested too deeply".into()) } else { Ok(()) }
    }

    fn list(&mut self, stop: &dyn Fn(&Tok) -> bool) -> Res<Vec<Node>> {
        self.deeper()?;
        let mut out: Vec<Node> = vec![];
        while let Some(tok) = self.peek() {
            if stop(&tok) {
                break;
            }
            match tok {
                Tok::Ch(c @ ('^' | '_' | '\'')) => {
                    self.at += 1;
                    let script = if c == '\'' {
                        let more = self.toks[self.at..].iter().take_while(|t| **t == Tok::Ch('\'')).count();
                        self.at += more;
                        Node::Sym(Class::Ord, "′".repeat(more + 1), false, None)
                    } else {
                        self.arg()?
                    };
                    let base = out.pop().unwrap_or(Node::Group(vec![]));
                    if scripts(&base) >= 4 {
                        return Err("Too many scripts on one symbol".into());
                    }
                    let (base, mut sup, mut sub) = match base {
                        Node::Scripts(b, sup, sub) if (c == '_' && sub.is_none()) || (c != '_' && sup.is_none()) => (b, sup, sub),
                        other => (Box::new(other), None, None),
                    };
                    match c {
                        '_' => sub = Some(Box::new(script)),
                        _ => sup = Some(Box::new(script)),
                    }
                    out.push(Node::Scripts(base, sup, sub));
                }
                Tok::Cmd(name) if name == "limits" || name == "nolimits" => {
                    self.at += 1;
                    if let Some(Node::Op(_, _, limits)) = out.last_mut() {
                        *limits = Some(name == "limits");
                    }
                }
                Tok::Cmd(name) if name == "color" => {
                    self.at += 1;
                    let color = self.raw_arg()?;
                    let rest = self.list(stop)?;
                    out.push(match super::markdown_html::color(&color) {
                        Some(c) => Node::Color(c, Box::new(Node::Group(rest))),
                        None => Node::Group(rest),
                    });
                }
                _ => {
                    let node = self.atom()?;
                    out.push(node);
                }
            }
        }
        self.depth -= 1;
        Ok(out)
    }

    fn group(&mut self) -> Res<Node> {
        let list = self.list(&|t| *t == Tok::Ch('}'))?;
        self.expect('}')?;
        Ok(Node::Group(list))
    }

    fn arg(&mut self) -> Res<Node> {
        match self.peek() {
            Some(Tok::Ch('{')) => {
                self.at += 1;
                self.group()
            }
            Some(_) => self.atom(),
            None => Err("Missing argument".into()),
        }
    }

    fn raw_arg(&mut self) -> Res<String> {
        match self.next() {
            Some(Tok::Ch('{')) => {
                let (mut depth, mut out) = (0, String::new());
                loop {
                    match self.toks.get(self.at).cloned() {
                        None => return Err("Missing }".into()),
                        Some(Tok::Ch('}')) if depth == 0 => {
                            self.at += 1;
                            return Ok(out);
                        }
                        Some(tok) => {
                            self.at += 1;
                            match tok {
                                Tok::Ch(c) => {
                                    depth += (c == '{') as i32 - (c == '}') as i32;
                                    out.push(c);
                                }
                                Tok::Cmd(name) if name.chars().all(|c| !c.is_ascii_alphabetic()) => out.push_str(if name == "\\" { "\n" } else if name == " " || name == "," { " " } else { &name }),
                                Tok::Cmd(name) => out.push_str(&format!("\\{name}")),
                            }
                        }
                    }
                }
            }
            Some(Tok::Ch(c)) => Ok(c.to_string()),
            Some(Tok::Cmd(name)) => Ok(name),
            None => Err("Missing argument".into()),
        }
    }

    fn with_font(&mut self, font: Font) -> Res<Node> {
        let old = std::mem::replace(&mut self.font, font);
        let node = self.arg();
        self.font = old;
        node
    }

    fn sym(&self, c: char) -> Node {
        let class = match c {
            '+' | '*' => Class::Bin,
            '=' | '<' | '>' | ':' => Class::Rel,
            '(' | '[' => Class::Open,
            ')' | ']' | '!' | '?' => Class::Close,
            ',' | ';' => Class::Punct,
            _ => Class::Ord,
        };
        let text = match c {
            '-' => return Node::Sym(Class::Bin, "−".into(), false, None),
            '*' => '∗',
            c => c,
        };
        let letter = c.is_alphabetic();
        let mapped = styled(text, self.font);
        let italic = letter && matches!(self.font, Font::Normal | Font::It);
        Node::Sym(class, mapped.to_string(), italic, (mapped != text).then_some(text))
    }

    fn text(&mut self, upright: bool) -> Res<Node> {
        let text = self.raw_arg()?;
        Ok(Node::Sym(Class::Ord, text, !upright, None))
    }

    fn env(&mut self) -> Res<Node> {
        let name = self.raw_arg()?;
        let (l, r, env) = match name.as_str() {
            "matrix" | "smallmatrix" | "array" | "subarray" => ('.', '.', Env::Matrix),
            "pmatrix" => ('(', ')', Env::Matrix),
            "bmatrix" => ('[', ']', Env::Matrix),
            "Bmatrix" => ('{', '}', Env::Matrix),
            "vmatrix" => ('|', '|', Env::Matrix),
            "Vmatrix" => ('‖', '‖', Env::Matrix),
            "cases" | "dcases" => ('{', '.', Env::Cases),
            "rcases" => ('.', '}', Env::Cases),
            "aligned" | "align" | "align*" | "split" | "eqnarray" | "eqnarray*" | "alignat" | "alignat*" | "alignedat" | "flalign" | "flalign*" => ('.', '.', Env::Aligned),
            "gathered" | "gather" | "gather*" | "equation" | "equation*" | "multline" | "multline*" | "displaymath" => ('.', '.', Env::Gathered),
            other => return Err(format!("Unknown environment {other}")),
        };
        let mut spec: Vec<char> = vec![];
        if name.starts_with("array") || name == "subarray" {
            spec = self.raw_arg()?.chars().filter(|c| matches!(c, 'l' | 'c' | 'r')).collect();
        } else if name.starts_with("alignat") || name == "alignedat" {
            self.raw_arg()?;
        }
        let rows = self.cells(env == Env::Aligned, Some(&name))?;
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let aligns = (0..columns)
            .map(|c| match env {
                Env::Matrix => spec.get(c).copied().unwrap_or('c'),
                Env::Cases => 'l',
                Env::Aligned => if c.is_multiple_of(2) { 'r' } else { 'l' },
                Env::Gathered => 'c',
            })
            .collect();
        Ok(Node::Grid(rows, aligns, l, r, env))
    }

    fn cells(&mut self, aligned: bool, end: Option<&str>) -> Res<Vec<Vec<Node>>> {
        let mut rows = vec![vec![]];
        loop {
            let stop = |t: &Tok| matches!(t, Tok::Ch('&')) || matches!(t, Tok::Cmd(n) if n == "\\" || n == "end" || n == "cr");
            let mut cell = self.list(&stop)?;
            let row = rows.last_mut().unwrap();
            if aligned && !row.len().is_multiple_of(2) {
                cell.insert(0, Node::Group(vec![]));
            }
            row.push(Node::Group(cell));
            match self.next() {
                Some(Tok::Ch('&')) => {}
                Some(Tok::Cmd(n)) if n == "\\" || n == "cr" => {
                    if self.peek() == Some(Tok::Ch('[')) {
                        while !matches!(self.next(), Some(Tok::Ch(']')) | None) {}
                    }
                    rows.push(vec![]);
                }
                Some(Tok::Cmd(n)) if n == "end" => {
                    let name = self.raw_arg()?;
                    return match end {
                        Some(want) if want == name => Ok(trim(rows)),
                        _ => Err(format!("\\end{{{name}}} has no matching \\begin")),
                    };
                }
                _ => {
                    return match end {
                        None => Ok(trim(rows)),
                        Some(want) => Err(format!("Missing \\end{{{want}}}")),
                    };
                }
            }
        }
    }

    fn atom(&mut self) -> Res<Node> {
        let Some(tok) = self.next() else { return Err("Missing argument".into()) };
        self.deeper()?;
        let node = match tok {
            Tok::Ch('{') => self.group(),
            Tok::Ch('}') => Err("Unbalanced }".into()),
            Tok::Ch('&') => Err("& outside an environment".into()),
            Tok::Ch('~') => Ok(Node::Space(0.33)),
            Tok::Ch(c) => Ok(self.sym(c)),
            Tok::Cmd(name) => self.command(&name),
        }?;
        self.depth -= 1;
        Ok(node)
    }

    fn command(&mut self, name: &str) -> Res<Node> {
        let ord = |text: &str| Node::Sym(Class::Ord, text.to_owned(), false, None);
        if let Some(g) = greek(name) {
            return Ok(Node::Sym(Class::Ord, g.into(), self.font != Font::Rm && self.font != Font::Bf, None));
        }
        if let Some((class, text)) = symbol(name) {
            return Ok(Node::Sym(class, text.into(), false, None));
        }
        if let Some(op) = big_op(name) {
            return Ok(Node::Op(op.into(), true, None));
        }
        if LIMIT_OPS.contains(&name) {
            let text = match name {
                "limsup" => "lim sup",
                "liminf" => "lim inf",
                "argmax" => "arg max",
                "argmin" => "arg min",
                n => n,
            };
            return Ok(Node::Op(text.into(), false, None));
        }
        if FUNCTIONS.contains(&name) {
            return Ok(Node::Op(name.into(), false, Some(false)));
        }
        Ok(match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" | "binom" | "dbinom" | "tbinom" => {
                let (num, den) = (self.arg()?, self.arg()?);
                let style = match name {
                    "dfrac" | "cfrac" | "dbinom" => Some(0),
                    "tfrac" | "tbinom" => Some(1),
                    _ => None,
                };
                let frac = Node::Frac(Box::new(num), Box::new(den), style, !name.ends_with("binom"));
                if name.ends_with("binom") { Node::Delim('(', Box::new(frac), ')') } else { frac }
            }
            "sqrt" => {
                let index = if self.peek() == Some(Tok::Ch('[')) {
                    self.at += 1;
                    let list = self.list(&|t| *t == Tok::Ch(']'))?;
                    self.expect(']')?;
                    Some(Box::new(Node::Group(list)))
                } else {
                    None
                };
                Node::Sqrt(index, Box::new(self.arg()?))
            }
            "left" => {
                let open = self.next().as_ref().and_then(delimiter).ok_or("Missing delimiter after \\left")?;
                let body = self.list(&|t| matches!(t, Tok::Cmd(n) if n == "right"))?;
                self.next().ok_or("Missing \\right")?;
                let close = self.next().as_ref().and_then(delimiter).ok_or("Missing delimiter after \\right")?;
                Node::Delim(open, Box::new(Node::Group(body)), close)
            }
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr" | "Bigr" | "biggr" | "Biggr" | "bigm" | "Bigm" => {
                let c = self.next().as_ref().and_then(delimiter).ok_or(format!("Missing delimiter after \\{name}"))?;
                let size = match name.trim_end_matches(['l', 'r', 'm']) {
                    "big" => 1.2,
                    "Big" => 1.8,
                    "bigg" => 2.4,
                    _ => 3.0,
                };
                let class = match name.chars().last() {
                    Some('l') => Class::Open,
                    Some('r') => Class::Close,
                    Some('m') => Class::Rel,
                    _ => Class::Ord,
                };
                Node::Big(c, size, class)
            }
            "hat" | "widehat" => Node::Accent(Acc::Hat, Box::new(self.arg()?)),
            "check" | "widecheck" => Node::Accent(Acc::Check, Box::new(self.arg()?)),
            "tilde" | "widetilde" => Node::Accent(Acc::Tilde, Box::new(self.arg()?)),
            "bar" | "overline" => Node::Accent(Acc::Bar, Box::new(self.arg()?)),
            "vec" | "overrightarrow" => Node::Accent(Acc::Vec, Box::new(self.arg()?)),
            "dot" => Node::Accent(Acc::Dot, Box::new(self.arg()?)),
            "ddot" => Node::Accent(Acc::Ddot, Box::new(self.arg()?)),
            "underline" => Node::Accent(Acc::Under, Box::new(self.arg()?)),
            "overbrace" => Node::Accent(Acc::OverBrace, Box::new(self.arg()?)),
            "underbrace" => Node::Accent(Acc::UnderBrace, Box::new(self.arg()?)),
            "mathbf" | "boldsymbol" | "bm" => self.with_font(Font::Bf)?,
            "mathrm" => self.with_font(Font::Rm)?,
            "mathit" => self.with_font(Font::It)?,
            "mathbb" => self.with_font(Font::Bb)?,
            "mathcal" | "mathscr" => self.with_font(Font::Cal)?,
            "mathfrak" => self.with_font(Font::Frak)?,
            "mathsf" => self.with_font(Font::Sf)?,
            "mathtt" => self.with_font(Font::Tt)?,
            "text" | "textrm" | "textnormal" | "mbox" | "hbox" | "textbf" | "textsf" | "texttt" | "textup" => self.text(true)?,
            "textit" | "emph" => self.text(false)?,
            "operatorname" => {
                let text = self.raw_arg()?;
                Node::Op(text, false, Some(false))
            }
            "textcolor" => {
                let color = self.raw_arg()?;
                let body = self.arg()?;
                match super::markdown_html::color(&color) {
                    Some(c) => Node::Color(c, Box::new(body)),
                    None => body,
                }
            }
            "begin" => self.env()?,
            "," | "thinspace" => Node::Space(3.0 / 18.0),
            ":" | ">" | "medspace" => Node::Space(4.0 / 18.0),
            ";" | "thickspace" => Node::Space(5.0 / 18.0),
            "!" | "negthinspace" => Node::Space(-3.0 / 18.0),
            " " => Node::Space(0.33),
            "enspace" => Node::Space(0.5),
            "quad" => Node::Space(1.0),
            "qquad" => Node::Space(2.0),
            "displaystyle" | "textstyle" | "scriptstyle" | "nonumber" | "notag" | "relax" => Node::Group(vec![]),
            "pmod" => {
                let arg = self.arg()?;
                Node::Group(vec![Node::Space(1.0), ord("("), Node::Op("mod".into(), false, Some(false)), Node::Space(6.0 / 18.0), arg, ord(")")])
            }
            "not" => {
                let next = self.atom()?;
                Node::Group(vec![next, Node::Space(-0.5), ord("/"), Node::Space(0.2)])
            }
            other => return Err(format!("Unknown command \\{other}")),
        })
    }
}

fn scripts(node: &Node) -> usize {
    if let Node::Scripts(base, ..) = node { 1 + scripts(base) } else { 0 }
}

fn trim(mut rows: Vec<Vec<Node>>) -> Vec<Vec<Node>> {
    if rows.len() > 1 && rows.last().is_some_and(|r| r.len() == 1 && matches!(&r[0], Node::Group(g) if g.is_empty())) {
        rows.pop();
    }
    rows
}

fn parse(tex: &str) -> Res<Node> {
    let mut p = Parser { toks: lex(tex), at: 0, font: Font::Normal, depth: 0 };
    let has_amp = p.toks.contains(&Tok::Ch('&'));
    let rows = p.cells(has_amp, None)?;
    if p.at < p.toks.len() {
        return Err("Unexpected input".into());
    }
    if rows.len() == 1 && rows[0].len() == 1 {
        return Ok(rows.into_iter().next().unwrap().into_iter().next().unwrap());
    }
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let env = if has_amp { Env::Aligned } else { Env::Gathered };
    let aligns = (0..columns).map(|c| if !has_amp { 'c' } else if c.is_multiple_of(2) { 'r' } else { 'l' }).collect();
    Ok(Node::Grid(rows, aligns, '.', '.', env))
}

fn class(node: &Node) -> Option<Class> {
    Some(match node {
        Node::Sym(c, ..) | Node::Big(_, _, c) => *c,
        Node::Scripts(base, ..) => class(base).unwrap_or(Class::Ord),
        Node::Op(..) => Class::Op,
        Node::Frac(..) | Node::Delim(..) => Class::Inner,
        Node::Space(_) => return None,
        _ => Class::Ord,
    })
}

fn spacing(l: Class, r: Class, script: bool) -> f32 {
    use Class::*;
    let (mu, always) = match (l, r) {
        (Ord | Op | Close | Inner, Op) | (Op, Ord) => (3.0, true),
        (Ord | Close | Inner, Bin) | (Bin, Ord | Op | Open | Inner) => (4.0, false),
        (Ord | Op | Close | Inner, Rel) | (Rel, Ord | Op | Open | Inner) => (5.0, false),
        (Ord | Op | Close, Inner) | (Inner, Ord | Open | Punct | Inner) | (Punct, Ord | Op | Rel | Open | Close | Punct | Inner) => (3.0, false),
        _ => (0.0, true),
    };
    if script && !always { 0.0 } else { mu / 18.0 }
}

struct Lay<'a> {
    fonts: &'a mut dyn Fonts,
    base: f32,
}

impl Lay<'_> {
    fn size(&self, st: u8) -> f32 {
        self.base * [1.0, 1.0, 0.7, 0.5][st.min(3) as usize]
    }

    fn glyph(&mut self, text: &str, size: f32, italic: bool) -> MathBox {
        let [w, asc, desc] = self.fonts.measure(text, size, italic);
        let w = w + if italic { size * 0.04 } else { 0.0 };
        MathBox { width: w, ascent: asc.max(0.0), descent: desc.max(0.0), items: vec![Item::Glyph { at: Vec2::ZERO, text: text.to_owned(), size, italic, color: None }] }
    }

    fn hlist(&mut self, nodes: &[Node], st: u8) -> MathBox {
        let mut out = MathBox::default();
        let (mut x, mut prev) = (0.0, None);
        let e = self.size(st);
        for (i, node) in nodes.iter().enumerate() {
            let mut c = class(node);
            let next = nodes[i + 1..].iter().find_map(class);
            if c == Some(Class::Bin) && (matches!(prev, None | Some(Class::Bin | Class::Op | Class::Rel | Class::Open | Class::Punct)) || matches!(next, None | Some(Class::Rel | Class::Close | Class::Punct))) {
                c = Some(Class::Ord);
            }
            if let (Some(p), Some(c)) = (prev, c) {
                x += spacing(p, c, st >= 2) * e;
            }
            let b = self.node(node, st);
            let w = b.width;
            out.put(b, x, 0.0);
            x += w;
            if c.is_some() {
                prev = c;
            }
        }
        out.width = x.max(0.0);
        out
    }

    fn node(&mut self, node: &Node, st: u8) -> MathBox {
        let e = self.size(st);
        let axis = 0.25 * e;
        let rule = (0.045 * e).max(0.8);
        let script = if st <= 1 { 2 } else { 3 };
        match node {
            Node::Sym(_, text, italic, plain) => {
                let text = match plain {
                    Some(p) if !text.chars().all(|c| self.fonts.has(c)) => p.to_string(),
                    _ => text.clone(),
                };
                self.glyph(&text, e, *italic)
            }
            Node::Group(nodes) => self.hlist(nodes, st),
            Node::Space(em) => MathBox { width: em * e, ..Default::default() },
            Node::Color(c, body) => {
                let mut b = self.node(body, st);
                b.tint(*c);
                b
            }
            Node::Scripts(base, sup, sub) => {
                let integral = matches!(&**base, Node::Op(t, true, _) if t.contains(['∫', '∬', '∭', '∮']));
                let limits = match &**base {
                    Node::Op(_, _, Some(l)) => *l,
                    Node::Op(..) => st == 0 && !integral,
                    Node::Accent(Acc::OverBrace | Acc::UnderBrace, _) => true,
                    _ => false,
                };
                let b = self.node(base, st);
                let sp = sup.as_ref().map(|s| self.node(s, script));
                let sb = sub.as_ref().map(|s| self.node(s, script));
                let mut out = MathBox::default();
                if limits {
                    let w = [Some(b.width), sp.as_ref().map(|s| s.width), sb.as_ref().map(|s| s.width)].into_iter().flatten().fold(0.0, f32::max);
                    let (asc, desc, bw) = (b.ascent, b.descent, b.width);
                    out.put(b, (w - bw) / 2.0, 0.0);
                    if let Some(s) = sp {
                        let y = -(asc + 0.15 * e + s.descent);
                        out.put(s.clone(), (w - s.width) / 2.0, y);
                    }
                    if let Some(s) = sb {
                        let y = desc + 0.15 * e + s.ascent;
                        out.put(s.clone(), (w - s.width) / 2.0, y);
                    }
                    out.width = w;
                    return out;
                }
                let single = matches!(&**base, Node::Sym(..));
                let (asc, desc, bw) = (b.ascent, b.descent, b.width);
                let mut u = if single { 0.0 } else { asc - 0.3 * e }.max(if st == 0 { 0.41 } else { 0.36 } * e);
                let mut v = if single { 0.0 } else { desc + 0.05 * e }.max(0.15 * e);
                if let Some(s) = &sp {
                    u = u.max(s.descent + 0.25 * e);
                }
                if let Some(s) = &sb {
                    v = v.max(s.ascent - 0.45 * e);
                }
                if let (Some(p), Some(q)) = (&sp, &sb) {
                    v = v.max(0.25 * e);
                    let gap = (u - p.descent) - (q.ascent - v);
                    if gap < 0.15 * e {
                        v += 0.15 * e - gap;
                    }
                }
                let shift = if integral { -0.15 * e } else { 0.0 };
                out.put(b, 0.0, 0.0);
                let mut w = bw;
                if let Some(s) = sp {
                    let sw = s.width;
                    out.put(s, bw + 0.03 * e, -u);
                    w = w.max(bw + 0.03 * e + sw);
                }
                if let Some(s) = sb {
                    let sw = s.width;
                    out.put(s, bw + shift.max(-bw / 2.0), v);
                    w = w.max(bw + shift + sw);
                }
                out.width = w + 0.05 * e;
                out
            }
            Node::Frac(num, den, style, line) => {
                let as_if = style.unwrap_or(st);
                let inner = match as_if {
                    0 => 1,
                    1 => 2,
                    _ => 3,
                };
                let n = self.node(num, inner);
                let d = self.node(den, inner);
                let gap = if as_if == 0 { 0.2 } else { 0.12 } * e;
                let pad = 0.12 * e;
                let w = n.width.max(d.width) + 2.0 * pad;
                let up = (axis + rule / 2.0 + gap + n.descent).max(if as_if == 0 { 0.68 } else { 0.39 } * e);
                let down = (rule / 2.0 + gap + d.ascent - axis).max(if as_if == 0 { 0.69 } else { 0.35 } * e);
                let mut out = MathBox::default();
                let (nw, dw) = (n.width, d.width);
                out.put(n, (w - nw) / 2.0, -up);
                out.put(d, (w - dw) / 2.0, down);
                if *line {
                    out.items.push(Item::Rule(Rect::from_min_max(pos2(pad / 2.0, -axis - rule / 2.0), pos2(w - pad / 2.0, -axis + rule / 2.0)), None));
                }
                out.width = w;
                out
            }
            Node::Sqrt(index, body) => {
                let b = self.node(body, st);
                let gap = if st == 0 { 0.2 } else { 0.12 } * e;
                let top = -(b.ascent + gap + rule);
                let bottom = b.descent + 0.1 * e;
                let h = bottom - top;
                let sw = (0.5 * e).max(0.15 * h).min(e);
                let mut out = MathBox::default();
                let mut dx = 0.0;
                if let Some(index) = index {
                    let ix = self.node(index, 3);
                    dx = (ix.width - sw * 0.45).max(0.0);
                    let y = bottom - h * 0.55 - ix.descent;
                    out.put(ix, 0.0, y);
                }
                let bw = b.width;
                out.put(b, dx + sw + 0.05 * e, 0.0);
                let t = top + rule / 2.0;
                out.items.push(Item::Path(vec![vec2(dx, bottom - h * 0.42), vec2(dx + sw * 0.22, bottom - h * 0.5), vec2(dx + sw * 0.5, bottom), vec2(dx + sw, t), vec2(dx + sw + bw + 0.15 * e, t)], rule, None));
                out.ascent = out.ascent.max(-top);
                out.descent = out.descent.max(bottom);
                out.width = dx + sw + bw + 0.2 * e;
                out
            }
            Node::Op(text, big, _) => {
                if !*big {
                    return self.glyph(text, e, false);
                }
                let integral = text.contains(['∫', '∬', '∭', '∮']);
                let scale = match (st == 0, integral) {
                    (true, true) => 2.0,
                    (true, false) => 1.5,
                    (false, true) => 1.3,
                    (false, false) => 1.1,
                };
                let g = self.glyph(text, e * scale, false);
                let dy = -axis - (g.descent - g.ascent) / 2.0;
                let mut out = MathBox::default();
                out.put(g, 0.0, dy);
                out
            }
            Node::Delim(l, body, r) => {
                let b = self.node(body, st);
                let half = (b.ascent - axis).max(b.descent + axis) + 0.05 * e;
                let left = self.delim(*l, half, st);
                let right = self.delim(*r, half, st);
                let mut out = MathBox::default();
                let (lw, bw) = (left.width, b.width);
                out.put(left, 0.0, 0.0);
                out.put(b, lw, 0.0);
                out.put(right, lw + bw, 0.0);
                out
            }
            Node::Big(c, size, _) => self.delim(*c, size * e / 2.0, st),
            Node::Accent(acc, body) => {
                let b = self.node(body, st);
                let (w, asc, desc) = (b.width, b.ascent, b.descent);
                let mut out = b;
                let cx = w / 2.0;
                let y0 = -(asc.max(0.45 * e) + 0.08 * e);
                let aw = (w * 0.9).max(0.35 * e);
                let stroke = (0.05 * e).max(0.8);
                let push = |out: &mut MathBox, item: Item, top: f32| {
                    out.items.push(item);
                    out.ascent = out.ascent.max(-top);
                };
                match acc {
                    Acc::Hat | Acc::Check => {
                        let ah = 0.15 * e * (1.0 + (aw / e).min(2.0) * 0.15);
                        let (a, b) = if *acc == Acc::Hat { (y0, y0 - ah) } else { (y0 - ah, y0) };
                        push(&mut out, Item::Path(vec![vec2(cx - aw / 2.0, a), vec2(cx, b), vec2(cx + aw / 2.0, a)], stroke, None), y0 - ah - stroke);
                    }
                    Acc::Tilde => {
                        let ah = 0.12 * e;
                        let points = (0..=12).map(|i| {
                            let t = i as f32 / 12.0;
                            vec2(cx - aw / 2.0 + aw * t, y0 - ah / 2.0 - (t * std::f32::consts::TAU).sin() * ah / 2.0)
                        });
                        push(&mut out, Item::Path(points.collect(), stroke, None), y0 - ah - stroke);
                    }
                    Acc::Bar => push(&mut out, Item::Rule(Rect::from_min_max(pos2(0.05 * e, y0 - rule), pos2((w - 0.05 * e).max(0.1 * e), y0)), None), y0 - rule),
                    Acc::Under => {
                        let y = desc + 0.1 * e;
                        out.items.push(Item::Rule(Rect::from_min_max(pos2(0.0, y), pos2(w, y + rule)), None));
                        out.descent = out.descent.max(y + rule);
                    }
                    Acc::Vec => {
                        let (a, b, y, hd) = (cx - aw / 2.0, cx + aw / 2.0, y0 - 0.08 * e, 0.1 * e);
                        out.items.push(Item::Path(vec![vec2(a, y), vec2(b, y)], stroke, None));
                        push(&mut out, Item::Path(vec![vec2(b - hd, y - hd * 0.8), vec2(b, y), vec2(b - hd, y + hd * 0.8)], stroke, None), y - hd);
                    }
                    Acc::Dot => push(&mut out, Item::Dot(vec2(cx, y0 - 0.06 * e), 0.055 * e, None), y0 - 0.12 * e),
                    Acc::Ddot => {
                        out.items.push(Item::Dot(vec2(cx - 0.12 * e, y0 - 0.06 * e), 0.055 * e, None));
                        push(&mut out, Item::Dot(vec2(cx + 0.12 * e, y0 - 0.06 * e), 0.055 * e, None), y0 - 0.12 * e);
                    }
                    Acc::OverBrace | Acc::UnderBrace => {
                        let h = 0.2 * e;
                        let (y, s) = if *acc == Acc::OverBrace { (-(asc + 0.1 * e), -1.0) } else { (desc + 0.1 * e, 1.0) };
                        let r = (0.1 * e).min(w / 4.0);
                        let points = vec![vec2(0.0, y), vec2(r, y + s * h * 0.6), vec2(cx - r, y + s * h * 0.6), vec2(cx, y + s * h), vec2(cx + r, y + s * h * 0.6), vec2(w - r, y + s * h * 0.6), vec2(w, y)];
                        out.items.push(Item::Path(points, stroke, None));
                        if s < 0.0 {
                            out.ascent = out.ascent.max(-(y - h) + stroke);
                        } else {
                            out.descent = out.descent.max(y + h + stroke);
                        }
                    }
                }
                out
            }
            Node::Grid(rows, aligns, l, r, env) => {
                let cell_st = match env {
                    Env::Aligned | Env::Gathered => st,
                    _ => st.max(1),
                };
                let e = self.size(cell_st);
                let boxes: Vec<Vec<MathBox>> = rows.iter().map(|row| row.iter().map(|c| self.node(c, cell_st)).collect()).collect();
                let columns = aligns.len();
                let mut widths = vec![0.0f32; columns];
                for row in &boxes {
                    for (c, b) in row.iter().enumerate() {
                        widths[c] = widths[c].max(b.width);
                    }
                }
                let gap = |c: usize| match env {
                    Env::Aligned if c.is_multiple_of(2) => 0.0,
                    Env::Aligned => 1.5 * e,
                    _ => e,
                };
                let row_gap = if *env == Env::Aligned || *env == Env::Gathered { 0.25 } else { 0.2 } * e;
                let metrics: Vec<(f32, f32)> = boxes.iter().map(|row| row.iter().fold((0.7 * e, 0.3 * e), |m, b| (m.0.max(b.ascent), m.1.max(b.descent)))).collect();
                let height = metrics.iter().map(|m| m.0 + m.1).sum::<f32>() + row_gap * metrics.len().saturating_sub(1) as f32;
                let mut grid = MathBox::default();
                let mut y = -axis - height / 2.0;
                for (row, (asc, desc)) in boxes.into_iter().zip(metrics) {
                    y += asc;
                    let mut x = 0.0;
                    for (c, b) in row.into_iter().enumerate() {
                        let dx = match aligns.get(c) {
                            Some('l') => 0.0,
                            Some('r') => widths[c] - b.width,
                            _ => (widths[c] - b.width) / 2.0,
                        };
                        grid.put(b, x + dx, y);
                        x += widths[c] + gap(c);
                    }
                    y += desc + row_gap;
                }
                grid.width = widths.iter().enumerate().map(|(c, w)| w + if c + 1 < columns { gap(c) } else { 0.0 }).sum();
                grid.ascent = grid.ascent.max(axis + height / 2.0);
                grid.descent = grid.descent.max(height / 2.0 - axis);
                if *l == '.' && *r == '.' {
                    return grid;
                }
                let half = height / 2.0 + 0.1 * e;
                let left = self.delim(*l, half, st);
                let right = self.delim(*r, half, st);
                let pad = 0.15 * e;
                let mut out = MathBox::default();
                let (lw, gw) = (left.width, grid.width);
                out.put(left, 0.0, 0.0);
                out.put(grid, lw + pad, 0.0);
                out.put(right, lw + gw + 2.0 * pad, 0.0);
                out
            }
        }
    }

    fn delim(&mut self, c: char, half: f32, st: u8) -> MathBox {
        let e = self.size(st);
        let axis = 0.25 * e;
        if c == '.' {
            return MathBox { width: 0.0, ascent: axis + half, descent: (half - axis).max(0.0), items: vec![] };
        }
        let text = c.to_string();
        if half * 2.0 <= 1.2 * e {
            return self.glyph(&text, e, false);
        }
        let (top, bottom) = (-axis - half, -axis + half);
        let h = bottom - top;
        let w = (0.3 * e + 0.04 * h).min(0.6 * e);
        let stroke = (0.06 * e).max(1.0);
        let mid = (top + bottom) / 2.0;
        let mirror = matches!(c, ')' | ']' | '}' | '⟩' | '⌋' | '⌉');
        let points: Vec<Vec2> = match c {
            '(' | ')' => (0..=16).map(|i| {
                let t = i as f32 / 16.0;
                vec2(w * 0.8 - w * 0.55 * (t * std::f32::consts::PI).sin(), top + t * h)
            }).collect(),
            '[' | ']' => vec![vec2(w * 0.75, top), vec2(w * 0.3, top), vec2(w * 0.3, bottom), vec2(w * 0.75, bottom)],
            '⌊' | '⌋' => vec![vec2(w * 0.3, top), vec2(w * 0.3, bottom), vec2(w * 0.75, bottom)],
            '⌈' | '⌉' => vec![vec2(w * 0.75, top), vec2(w * 0.3, top), vec2(w * 0.3, bottom)],
            '{' | '}' => vec![vec2(w * 0.8, top), vec2(w * 0.55, top + 0.06 * h), vec2(w * 0.5, mid - 0.08 * h), vec2(w * 0.2, mid), vec2(w * 0.5, mid + 0.08 * h), vec2(w * 0.55, bottom - 0.06 * h), vec2(w * 0.8, bottom)],
            '⟨' | '⟩' => vec![vec2(w * 0.75, top), vec2(w * 0.25, mid), vec2(w * 0.75, bottom)],
            '|' => vec![vec2(w / 2.0, top), vec2(w / 2.0, bottom)],
            '‖' => {
                let mut b = MathBox { width: w, ascent: -top, descent: bottom, items: vec![] };
                for x in [w * 0.35, w * 0.65] {
                    b.items.push(Item::Path(vec![vec2(x, top), vec2(x, bottom)], stroke, None));
                }
                return b;
            }
            _ => {
                let g = self.glyph(&text, h * 0.85, false);
                let dy = mid - (g.descent - g.ascent) / 2.0;
                let mut out = MathBox::default();
                out.put(g, 0.0, dy);
                return out;
            }
        };
        let points = if mirror { points.into_iter().map(|p| vec2(w - p.x, p.y)).collect() } else { points };
        MathBox { width: w, ascent: -top, descent: bottom, items: vec![Item::Path(points, stroke, None)] }
    }
}

pub fn layout(tex: &str, size: f32, display: bool, fonts: &mut dyn Fonts) -> Result<MathBox, String> {
    let node = parse(tex)?;
    let mut lay = Lay { fonts, base: size };
    Ok(lay.node(&node, if display { 0 } else { 1 }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ops::Add;

    struct Fake;

    impl Fonts for Fake {
        fn measure(&mut self, text: &str, size: f32, _: bool) -> [f32; 3] {
            [text.chars().count() as f32 * size * 0.5, size * 0.7, size * 0.2]
        }

        fn has(&mut self, c: char) -> bool {
            (c as u32) < 0x1D400
        }
    }

    fn lay(tex: &str, display: bool) -> MathBox {
        layout(tex, 20.0, display, &mut Fake).unwrap_or_else(|e| panic!("{tex}: {e}"))
    }

    fn glyphs(b: &MathBox) -> Vec<(String, f32, Vec2)> {
        b.items.iter().filter_map(|i| match i { Item::Glyph { text, size, at, .. } => Some((text.clone(), *size, *at)), _ => None }).collect()
    }

    #[test]
    fn maps_symbols_and_fonts_to_unicode() {
        let b = lay(r"\alpha + \beta \leq \infty \to \mathbb{R} \mathcal{L} \nabla", false);
        let text: String = glyphs(&b).into_iter().map(|g| g.0).collect();
        assert_eq!(text, "α+β≤∞→ℝℒ∇");
        let b = lay(r"\mathbf{x} - 1", false);
        assert_eq!(glyphs(&b)[0].0, "x");
        assert!(matches!(&b.items[0], Item::Glyph { italic: false, .. }));
        let b = lay(r"\sin x", false);
        assert!(matches!(&glyphs(&b)[..], [(s, ..), (x, ..)] if s == "sin" && x == "x"));
    }

    #[test]
    fn fractions_are_taller_than_their_parts_and_scripts_are_smaller() {
        let x = lay("x", false);
        let f = lay(r"\frac{a}{b}", false);
        assert!(f.ascent + f.descent > x.ascent + x.descent);
        assert!(f.items.iter().any(|i| matches!(i, Item::Rule(..))));
        let d = lay(r"\frac{a}{b}", true);
        assert!(d.ascent > f.ascent && glyphs(&d)[0].1 > glyphs(&f)[0].1);
        let s = lay("x^2_i", false);
        let g = glyphs(&s);
        assert!(g[1].1 < g[0].1 && g[2].1 < g[0].1);
        assert!(g[1].2.y < 0.0 && g[2].2.y > 0.0 && g[1].2.x > 0.0 && g[2].2.x > 0.0);
        let nested = lay("x^{y^z}", false);
        assert!(glyphs(&nested)[2].1 <= glyphs(&nested)[1].1);
    }

    #[test]
    fn lays_out_roots_operators_and_delimiters() {
        let r = lay(r"\sqrt[3]{x}", false);
        assert!(r.items.iter().any(|i| matches!(i, Item::Path(p, ..) if p.len() == 5)));
        assert!(glyphs(&r).iter().any(|g| g.0 == "3" && g.1 < 20.0));
        let sum = lay(r"\sum_{i=1}^{n} i", true);
        let g = glyphs(&sum);
        let n = g.iter().find(|g| g.0 == "n").unwrap();
        assert!(n.2.y < -10.0, "{g:?}");
        let inline = lay(r"\sum_{i=1}^{n} i", false);
        assert!(glyphs(&inline).iter().find(|g| g.0 == "n").unwrap().2.x > 10.0);
        let tall = lay(r"\left( \frac{a}{b} \right)", true);
        assert!(tall.items.iter().filter(|i| matches!(i, Item::Path(..))).count() == 2);
        let small = lay(r"\left( a \right)", false);
        assert!(glyphs(&small).iter().any(|g| g.0 == "("));
        lay(r"\hat{x} \bar{y} \vec{v} \tilde{n} \dot{a} \ddot{b} \overline{AB} \underline{c} \overbrace{a+b}^{2} \underbrace{c}_{d} \binom{n}{k}", true);
    }

    #[test]
    fn lays_out_matrices_cases_and_aligned() {
        let m = lay(r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}", true);
        let g = glyphs(&m);
        let at = |t: &str| g.iter().find(|g| g.0 == t).unwrap().2;
        assert!(at("2").x > at("1").x && at("3").y > at("1").y && (at("4").x - at("2").x).abs() < 0.01);
        assert_eq!(m.items.iter().filter(|i| matches!(i, Item::Path(..))).count(), 2);
        let a = lay(r"\begin{aligned} a &= b + c \\ d + e &= f \end{aligned}", true);
        let g = glyphs(&a);
        let eq: Vec<f32> = g.iter().filter(|g| g.0 == "=").map(|g| g.2.x).collect();
        assert!(eq.len() == 2 && (eq[0] - eq[1]).abs() < 0.01, "{g:?}");
        lay(r"f(x) = \begin{cases} 1 & x > 0 \\ 0 & \text{otherwise} \end{cases}", true);
        lay(r"\begin{array}{lcr} a & b & c \\ d & e & f \end{array}", true);
        lay(r"a \\ b", true);
        lay(r"\begin{bmatrix} a \end{bmatrix} \begin{vmatrix} a \end{vmatrix} \begin{matrix} a \end{matrix} \begin{equation} E = mc^2 \end{equation}", true);
    }

    #[test]
    fn ten_thousand_levels_give_an_error_and_not_a_crash() {
        let n = 10_000;
        let bad = ["\\hat", "\\sqrt", "\\not", "\\mathbf", "x^", "_a", "{", "\\left(", "\\frac1", "\\color{red}", "\\sqrt[", "\\begin{matrix}"].map(|part| part.repeat(n) + "x");
        let run = move || {
            let start = std::time::Instant::now();
            for tex in &bad {
                assert!(layout(tex, 14.0, true, &mut Fake).is_err(), "{}", &tex[..8]);
            }
            for (part, end) in [("{", "}"), ("\\left(", "\\right)"), ("\\sqrt{", "}"), ("x^{", "}"), ("\\frac{a}{", "}")] {
                assert!(layout(&format!("{}x{}", part.repeat(45), end.repeat(45)), 14.0, true, &mut Fake).is_ok(), "{part}");
            }
            assert!(layout(&"\\hat ".repeat(90).add("x"), 14.0, true, &mut Fake).is_ok());
            assert!(layout(&format!("x{}", "'".repeat(n)), 14.0, true, &mut Fake).is_ok());
            assert!(layout("x''^2_i + f'''", 14.0, true, &mut Fake).is_ok());
            assert!(start.elapsed() < std::time::Duration::from_secs(1), "{:?}", start.elapsed());
        };
        std::thread::Builder::new().stack_size(8 << 20).spawn(run).unwrap().join().unwrap();
    }

    #[test]
    fn unknown_commands_and_bad_input_give_errors() {
        assert_eq!(layout(r"a + \foo{b}", 14.0, false, &mut Fake), Err(r"Unknown command \foo".into()));
        assert!(layout(r"\frac{a}{b", 14.0, false, &mut Fake).is_err());
        assert!(layout(r"\begin{pmatrix} a", 14.0, false, &mut Fake).is_err());
        assert!(layout(r"a } b", 14.0, false, &mut Fake).is_err());
        assert!(layout(r"\left( a", 14.0, false, &mut Fake).is_err());
    }

    #[test]
    fn random_input_never_panics() {
        let parts = ["\\frac", "\\sqrt", "[", "]", "{", "}", "^", "_", "&", "\\\\", "\\left", "\\right", "(", ")", "x", "\\alpha", "\\begin{pmatrix}", "\\end{pmatrix}", "\\begin{aligned}", "\\end{aligned}", "\\sum", "\\limits", "\\hat", "\\text{a b}", "\\color{red}", " ", "1", "+", "=", "\\", "\\mathbb", "\\overbrace", "\\big", "|", "'", "\\not", "\\operatorname", "%", "é", "\\begin{array}"];
        let mut seed = 0x2545F491u32;
        for _ in 0..600 {
            let mut tex = String::new();
            for _ in 0..(seed % 14) {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                tex.push_str(parts[seed as usize % parts.len()]);
            }
            for display in [false, true] {
                if let Ok(b) = layout(&tex, 14.0, display, &mut Fake) {
                    assert!(b.width.is_finite() && b.ascent.is_finite() && b.descent.is_finite(), "{tex}");
                }
            }
        }
        let deep = "{".repeat(500) + &"}".repeat(500);
        assert!(layout(&deep, 14.0, false, &mut Fake).is_err());
    }
}
