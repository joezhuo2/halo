use crate::theme::Theme;
use crate::ui;
use eframe::egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

const MAX_NODES: usize = 500;
const MAX_LINKS: usize = 1000;
const MAX_SPAN: usize = 20;

type Measure<'a> = &'a dyn Fn(&str, f32) -> Vec2;

#[derive(Debug, PartialEq)]
enum Fail {
    Syntax(usize, String),
    Unsupported(String),
    TooBig(usize),
    TooLinked(usize),
}

impl Fail {
    fn note(&self, line: usize) -> String {
        match self {
            Fail::Syntax(n, msg) => format!("Mermaid syntax error on line {}: {msg}", line + n + 2),
            Fail::Unsupported(kind) => format!("Mermaid: {kind} diagrams are not supported in the preview"),
            Fail::TooLinked(n) => format!("Mermaid: this diagram has {n} links, too many to draw in the preview"),
            Fail::TooBig(n) => format!("Mermaid: this diagram has {n} nodes, too many to draw in the preview"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ink {
    Text,
    Dim,
    Line,
    Node,
    Cluster,
    Note,
    Bg,
    Accent,
    Pie(usize),
    Rgb(Color32),
    None,
}

impl Ink {
    fn color(self, theme: &Theme) -> Color32 {
        match self {
            Ink::Text => theme.text,
            Ink::Dim => theme.text_dim,
            Ink::Line => ui::mix(theme.text_dim, theme.text, 0.35),
            Ink::Node => ui::mix(theme.bg, theme.accent, 0.16),
            Ink::Cluster => ui::mix(theme.bg, theme.panel, 0.7),
            Ink::Note => ui::mix(theme.bg, theme.warning, 0.2),
            Ink::Bg => theme.bg,
            Ink::Accent => theme.accent,
            Ink::Pie(n) => {
                let s = &theme.syntax;
                [theme.accent, s.string, s.keyword, s.number, s.function, s.type_name, s.constant, theme.warning, theme.added, theme.deleted, s.comment, theme.modified][n % 12]
            }
            Ink::Rgb(c) => c,
            Ink::None => Color32::TRANSPARENT,
        }
    }
}

#[derive(Clone, Debug)]
enum Item {
    Shape { fill: Vec<Vec<Pos2>>, outline: Vec<Pos2>, ink: Ink, stroke: Ink, width: f32 },
    Line { pts: Vec<Pos2>, ink: Ink, width: f32, dash: bool },
    Text { pos: Pos2, text: String, size: f32, ink: Ink, bold: bool, align: Align2, w: f32 },
}

#[derive(Clone, Debug)]
struct Scene {
    size: Vec2,
    items: Vec<Item>,
}

fn shape(outline: Vec<Pos2>, ink: Ink, stroke: Ink, width: f32) -> Item {
    Item::Shape { fill: vec![outline.clone()], outline, ink, stroke, width }
}

fn text_size(label: &str, size: f32, m: Measure) -> Vec2 {
    let lines: Vec<&str> = label.split('\n').collect();
    vec2(lines.iter().map(|l| m(l, size).x).fold(0.0, f32::max), lines.len() as f32 * size * 1.25)
}

fn text(items: &mut Vec<Item>, label: &str, c: Pos2, size: f32, ink: Ink, bold: bool, m: Measure) {
    let lines: Vec<&str> = label.split('\n').collect();
    let lh = size * 1.25;
    let top = c.y - lh * (lines.len() as f32 - 1.0) / 2.0;
    for (i, l) in lines.iter().enumerate() {
        items.push(Item::Text { pos: pos2(c.x, top + lh * i as f32), text: l.to_string(), size, ink, bold, align: Align2::CENTER_CENTER, w: m(l, size).x });
    }
}

fn left_text(items: &mut Vec<Item>, line: &str, at: Pos2, size: f32, ink: Ink, m: Measure) {
    items.push(Item::Text { pos: at, text: line.to_owned(), size, ink, bold: false, align: Align2::LEFT_CENTER, w: m(line, size).x });
}

fn ellipse(c: Pos2, rx: f32, ry: f32, n: usize) -> Vec<Pos2> {
    (0..n).map(|i| i as f32 / n as f32 * std::f32::consts::TAU).map(|a| pos2(c.x + rx * a.cos(), c.y + ry * a.sin())).collect()
}

fn rounded(r: Rect, rad: f32) -> Vec<Pos2> {
    let rad = rad.min(r.width() / 2.0).min(r.height() / 2.0);
    if rad < 0.5 {
        return vec![r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    }
    let corners = [(r.right() - rad, r.top() + rad, -90.0f32), (r.right() - rad, r.bottom() - rad, 0.0), (r.left() + rad, r.bottom() - rad, 90.0), (r.left() + rad, r.top() + rad, 180.0)];
    corners.iter().flat_map(|&(x, y, a)| (0..=6).map(move |k| (a + 15.0 * k as f32).to_radians()).map(move |t| pos2(x + rad * t.cos(), y + rad * t.sin()))).collect()
}

fn line_box(items: &mut Vec<Item>, label: &str, c: Pos2, size: f32, m: Measure) {
    let s = text_size(label, size, m) + vec2(8.0, 2.0);
    items.push(shape(rounded(Rect::from_center_size(c, s), 3.0), Ink::Bg, Ink::None, 0.0));
    text(items, label, c, size, Ink::Text, false, m);
}

fn source(text: &str) -> (Option<String>, Vec<(usize, &str)>) {
    let mut title = None;
    let mut all: Vec<(usize, &str)> = text.lines().enumerate().collect();
    if let Some(f) = all.iter().position(|(_, l)| !l.trim().is_empty())
        && all[f].1.trim() == "---"
        && let Some(end) = all[f + 1..].iter().position(|(_, l)| l.trim() == "---")
    {
        for (_, l) in &all[f + 1..f + 1 + end] {
            if let Some(t) = l.trim().strip_prefix("title:") {
                title = Some(unquote(t.trim()).to_owned());
            }
        }
        all.drain(..f + end + 2);
    }
    (title, all.into_iter().map(|(n, l)| (n, l.trim())).filter(|(_, l)| !l.is_empty() && !l.starts_with("%%")).collect())
}

fn unquote(s: &str) -> &str {
    s.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(s)
}

fn clean(label: &str) -> String {
    let label = unquote(label.trim());
    let label = label.strip_prefix('`').and_then(|s| s.strip_suffix('`')).unwrap_or(label);
    let (mut out, mut rest) = (String::new(), label);
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        match tail.find('>').filter(|_| tail.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/')) {
            Some(end) => {
                if tail[..end].trim().to_ascii_lowercase().starts_with("br") {
                    out.push('\n');
                }
                rest = &tail[end + 1..];
            }
            None => {
                out.push('<');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out.replace("\\n", "\n").replace("#quot;", "\"").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn render(text: &str, size: f32, m: Measure) -> Result<Scene, Fail> {
    let (mut title, lines) = source(text);
    let Some(&(first, head)) = lines.first() else { return Err(Fail::Syntax(0, "the diagram is empty".into())) };
    let kind = head.split_whitespace().next().unwrap_or_default();
    let body = &lines[1..];
    let items = match kind {
        "flowchart" | "graph" | "flowchart-elk" => {
            let g = flowchart(head, body)?;
            draw_graph(&g, &place(&g, size, m), size, m)
        }
        "sequenceDiagram" => {
            let s = sequence(body)?;
            title = title.or(s.title.clone());
            draw_sequence(&s, size, m).0
        }
        "pie" => {
            let p = pie(head, body)?;
            title = title.or(p.title.clone());
            draw_pie(&p, size, m)
        }
        "gantt" | "erDiagram" | "journey" | "gitGraph" | "mindmap" | "timeline" | "quadrantChart" | "requirementDiagram" | "sankey-beta" | "sankey" | "xychart-beta" | "xychart" | "block-beta" | "block" | "packet-beta" | "packet" | "kanban" | "architecture-beta" | "radar-beta" | "treemap-beta" | "zenuml" => {
            return Err(Fail::Unsupported(kind.trim_end_matches("-beta").to_owned()));
        }
        k if k.starts_with("C4") => return Err(Fail::Unsupported("C4".into())),
        _ => return Err(Fail::Syntax(first, format!("unknown diagram type \"{kind}\""))),
    };
    Ok(finish(items, title.as_deref(), size, m))
}

fn bounds(items: &[Item], size: f32) -> Rect {
    let mut r = Rect::NOTHING;
    for item in items {
        match item {
            Item::Shape { outline: pts, .. } | Item::Line { pts, .. } => pts.iter().for_each(|p| r.extend_with(*p)),
            Item::Text { pos, size: s, align, w, .. } => r = r.union(align.anchor_size(*pos, vec2(*w, s * 1.25))),
        }
    }
    if r.is_positive() { r } else { Rect::from_min_size(Pos2::ZERO, vec2(size, size)) }
}

fn shift(items: &mut [Item], by: Vec2) {
    for item in items {
        match item {
            Item::Shape { fill, outline, .. } => fill.iter_mut().flatten().chain(outline.iter_mut()).for_each(|p| *p += by),
            Item::Line { pts, .. } => pts.iter_mut().for_each(|p| *p += by),
            Item::Text { pos, .. } => *pos += by,
        }
    }
}

fn finish(mut items: Vec<Item>, title: Option<&str>, size: f32, m: Measure) -> Scene {
    let margin = 8.0;
    let r = bounds(&items, size);
    let head = title.filter(|t| !t.is_empty()).map(|t| (t, text_size(t, size * 1.15, m)));
    let top = head.map_or(0.0, |h| h.1.y + size * 0.8);
    let width = r.width().max(head.map_or(0.0, |h| h.1.x)) + 2.0 * margin;
    shift(&mut items, vec2((width - r.width()) / 2.0 - r.left(), margin + top - r.top()));
    if let Some((t, s)) = head {
        text(&mut items, t, pos2(width / 2.0, margin + s.y / 2.0), size * 1.15, Ink::Text, true, m);
    }
    Scene { size: vec2(width, r.height() + top + 2.0 * margin), items }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Dir {
    TB,
    BT,
    LR,
    RL,
}

fn dir(s: &str) -> Option<Dir> {
    Some(match s.to_ascii_uppercase().as_str() {
        "TB" | "TD" | "V" | "^" => Dir::TB,
        "BT" => Dir::BT,
        "LR" | ">" => Dir::LR,
        "RL" | "<" => Dir::RL,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Form {
    #[default]
    Rect,
    Round,
    Stadium,
    Circle,
    Diamond,
    Cylinder,
    Subroutine,
    Flag,
    Hexagon,
    Lean,
    LeanLeft,
    Trapezoid,
    TrapezoidAlt,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Tip {
    #[default]
    None,
    Arrow,
    Circle,
    Cross,
    Open,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Kind {
    #[default]
    Solid,
    Dotted,
    Thick,
    Hidden,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    fill: Option<Color32>,
    stroke: Option<Color32>,
    color: Option<Color32>,
    width: Option<f32>,
}

impl Look {
    fn over(self, o: Look) -> Look {
        Look { fill: o.fill.or(self.fill), stroke: o.stroke.or(self.stroke), color: o.color.or(self.color), width: o.width.or(self.width) }
    }
}

#[derive(Clone, Debug, Default)]
struct Node {
    id: String,
    label: String,
    form: Form,
    look: Look,
    classes: Vec<String>,
    cluster: Option<usize>,
    shaped: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Edge {
    from: usize,
    to: usize,
    label: String,
    kind: Kind,
    tips: [Tip; 2],
    len: usize,
    look: Look,
}

#[derive(Clone, Debug, Default)]
struct Cluster {
    id: String,
    title: String,
    parent: Option<usize>,
    look: Look,
}

#[derive(Clone, Debug)]
struct Graph {
    dir: Dir,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    clusters: Vec<Cluster>,
    links: usize,
}

impl Graph {
    fn new(dir: Dir) -> Graph {
        Graph { dir, nodes: vec![], edges: vec![], clusters: vec![], links: 0 }
    }

    fn node(&mut self, id: &str) -> usize {
        match self.nodes.iter().position(|n| n.id == id) {
            Some(i) => i,
            None => {
                self.nodes.push(Node { id: id.to_owned(), label: id.to_owned(), ..Default::default() });
                self.nodes.len() - 1
            }
        }
    }
}

fn color(s: &str) -> Option<Color32> {
    let s = s.trim().trim_end_matches(';').trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        let digits: Vec<u8> = hex.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect::<Option<_>>()?;
        return match digits.len() {
            3 | 4 => Some(Color32::from_rgb(digits[0] * 17, digits[1] * 17, digits[2] * 17)),
            6 | 8 => Some(Color32::from_rgb(digits[0] * 16 + digits[1], digits[2] * 16 + digits[3], digits[4] * 16 + digits[5])),
            _ => None,
        };
    }
    let named = [("black", 0x000000), ("white", 0xffffff), ("red", 0xff0000), ("green", 0x008000), ("blue", 0x0000ff), ("yellow", 0xffff00), ("orange", 0xffa500), ("purple", 0x800080), ("pink", 0xffc0cb), ("gray", 0x808080), ("grey", 0x808080), ("cyan", 0x00ffff), ("magenta", 0xff00ff), ("brown", 0xa52a2a), ("lightblue", 0xadd8e6), ("lightgreen", 0x90ee90), ("lightgray", 0xd3d3d3), ("lightgrey", 0xd3d3d3), ("darkgray", 0xa9a9a9), ("lime", 0x00ff00), ("navy", 0x000080), ("teal", 0x008080), ("gold", 0xffd700)];
    named.iter().find(|n| n.0 == s).map(|n| Color32::from_rgb((n.1 >> 16) as u8, (n.1 >> 8) as u8, n.1 as u8))
}

fn look(spec: &str) -> Look {
    let mut out = Look::default();
    for part in spec.split([',', ';']) {
        let Some((k, v)) = part.split_once(':') else { continue };
        match k.trim() {
            "fill" | "background" => out.fill = color(v),
            "stroke" => out.stroke = color(v),
            "color" => out.color = color(v),
            "stroke-width" => out.width = v.trim().trim_end_matches("px").parse().ok(),
            _ => {}
        }
    }
    out
}

struct Scan<'a> {
    s: &'a str,
    i: usize,
}

impl<'a> Scan<'a> {
    fn rest(&self) -> &'a str {
        &self.s[self.i..]
    }

    fn ws(&mut self) {
        self.i = self.s.len() - self.rest().trim_start().len();
    }

    fn eat(&mut self, p: &str) -> bool {
        let hit = self.rest().starts_with(p);
        if hit {
            self.i += p.len();
        }
        hit
    }
}

fn ident(r: &str) -> usize {
    let b = r.as_bytes();
    let mut end = 0;
    while end < b.len() {
        let c = b[end];
        let next = b.get(end + 1).is_some_and(|n| n.is_ascii_alphanumeric() || *n == b'_');
        if c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80 || (matches!(c, b'-' | b'.') && next && end > 0) {
            end += 1;
        } else {
            break;
        }
    }
    end
}

const SHAPES: [(&str, &str, Form); 14] = [
    ("(((", ")))", Form::Circle),
    ("((", "))", Form::Circle),
    ("([", "])", Form::Stadium),
    ("[(", ")]", Form::Cylinder),
    ("[[", "]]", Form::Subroutine),
    ("[/", "/]", Form::Lean),
    ("[/", "\\]", Form::Trapezoid),
    ("[\\", "\\]", Form::LeanLeft),
    ("[\\", "/]", Form::TrapezoidAlt),
    ("{{", "}}", Form::Hexagon),
    ("{", "}", Form::Diamond),
    ("(", ")", Form::Round),
    ("[", "]", Form::Rect),
    (">", "]", Form::Flag),
];

fn enclosed(r: &str, close: &str) -> Option<(String, usize)> {
    let t = r.trim_start();
    let lead = r.len() - t.len();
    if let Some(q) = t.strip_prefix('"') {
        let end = q.find('"')?;
        let after = &q[end + 1..];
        let pad = after.len() - after.trim_start().len();
        return after.trim_start().starts_with(close).then(|| (q[..end].to_owned(), lead + 1 + end + 1 + pad + close.len()));
    }
    let end = r.find(close)?;
    Some((r[..end].to_owned(), end + close.len()))
}

type NodeRef = (String, Option<(Form, String)>, Vec<String>);

fn node_ref(sc: &mut Scan) -> Result<NodeRef, String> {
    sc.ws();
    let len = ident(sc.rest());
    if len == 0 {
        return Err(match sc.rest().chars().next() {
            Some(c) => format!("expected a node id, found \"{c}\""),
            None => "expected a node id".into(),
        });
    }
    let id = sc.rest()[..len].to_owned();
    sc.i += len;
    let mut shaped = None;
    for (open, close, form) in &SHAPES {
        if let Some(after) = sc.rest().strip_prefix(open)
            && let Some((label, used)) = enclosed(after, close)
        {
            sc.i += open.len() + used;
            shaped = Some((*form, clean(&label)));
            break;
        }
    }
    if shaped.is_none() && sc.rest().starts_with(['[', '(', '{']) {
        return Err(format!("unclosed shape after \"{id}\""));
    }
    let mut classes = vec![];
    while sc.eat(":::") {
        let len = ident(sc.rest());
        classes.push(sc.rest()[..len].to_owned());
        sc.i += len;
    }
    Ok((id, shaped, classes))
}

struct Link {
    kind: Kind,
    tips: [Tip; 2],
    len: usize,
    label: String,
}

fn link(sc: &mut Scan, inner: bool) -> Result<Option<Link>, String> {
    sc.ws();
    let r = sc.rest();
    let b = r.as_bytes();
    let mut i = 0;
    let mut start = Tip::None;
    match (b.first(), b.get(1)) {
        (Some(b'<'), _) => (start, i) = (Tip::Arrow, 1),
        (Some(b'o'), Some(b'-' | b'=' | b'.')) => (start, i) = (Tip::Circle, 1),
        (Some(b'x'), Some(b'-' | b'=' | b'.')) => (start, i) = (Tip::Cross, 1),
        _ => {}
    }
    if r[i..].starts_with("~~~") {
        let len = r[i..].bytes().take_while(|c| *c == b'~').count();
        sc.i += i + len;
        let label = pipe(sc)?;
        return Ok(Some(Link { kind: Kind::Hidden, tips: [Tip::None; 2], len: (len - 2).max(1), label }));
    }
    let from = i;
    while matches!(b.get(i), Some(b'-' | b'=' | b'.')) {
        i += 1;
    }
    let body = &r[from..i];
    if body.len() < 2 {
        return if i == 0 && start == Tip::None { Ok(None) } else { Err(format!("unexpected \"{}\"", r.chars().take(12).collect::<String>())) };
    }
    let kind = if body.contains('.') { Kind::Dotted } else if body.contains('=') { Kind::Thick } else { Kind::Solid };
    let not_id = |at: usize| !b.get(at).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_');
    let end = match b.get(i) {
        Some(b'>') => Tip::Arrow,
        Some(b'o') if not_id(i + 1) => Tip::Circle,
        Some(b'x') if not_id(i + 1) => Tip::Cross,
        _ => Tip::None,
    };
    i += (end != Tip::None) as usize;
    if !inner && start == Tip::None && end == Tip::None && matches!(body, "--" | "==" | "-.") && b.get(i).is_some_and(u8::is_ascii_whitespace) {
        let t = &r[i..];
        let close = t.char_indices().skip(1).find(|&(at, _)| t[..at].ends_with(char::is_whitespace) && ["--", "==", ".-"].iter().any(|p| t[at..].starts_with(p)));
        let Some((at, _)) = close else { return Err("link text is not closed".into()) };
        sc.i += i + at;
        let label = clean(&t[..at]);
        let mut rest = link(sc, true)?.ok_or("link text is not closed")?;
        rest.label = label;
        return Ok(Some(rest));
    }
    let dots = body.matches('.').count();
    let len = if kind == Kind::Dotted { dots.max(1) } else if end == Tip::None { body.len().saturating_sub(2).max(1) } else { body.len().saturating_sub(1).max(1) };
    sc.i += i;
    let label = pipe(sc)?;
    Ok(Some(Link { kind, tips: [start, end], len, label }))
}

fn pipe(sc: &mut Scan) -> Result<String, String> {
    sc.ws();
    if !sc.eat("|") {
        return Ok(String::new());
    }
    let end = sc.rest().find('|').ok_or("link text is missing its closing \"|\"")?;
    let label = clean(&sc.rest()[..end]);
    sc.i += end + 1;
    Ok(label)
}

fn statement(g: &mut Graph, line: &str, cluster: Option<usize>) -> Result<(), String> {
    let mut sc = Scan { s: line, i: 0 };
    let (mut prev, mut pending): (Vec<usize>, Option<Link>) = (vec![], None);
    loop {
        let mut group = vec![];
        loop {
            let (id, shaped, classes) = node_ref(&mut sc)?;
            let v = g.node(&id);
            let node = &mut g.nodes[v];
            if let Some((form, label)) = shaped {
                (node.form, node.label, node.shaped) = (form, label, true);
            }
            node.classes.extend(classes);
            if node.cluster.is_none() {
                node.cluster = cluster;
            }
            group.push(v);
            sc.ws();
            if !sc.eat("&") {
                break;
            }
        }
        if let Some(l) = pending.take() {
            g.links += prev.len() * group.len();
            for &a in prev.iter().filter(|_| g.links <= MAX_LINKS) {
                for &b in &group {
                    g.edges.push(Edge { from: a, to: b, label: l.label.clone(), kind: l.kind, tips: l.tips, len: l.len.min(MAX_SPAN), look: Look::default() });
                }
            }
        }
        prev = group;
        sc.ws();
        if sc.rest().is_empty() {
            return Ok(());
        }
        match link(&mut sc, false)? {
            Some(l) => pending = Some(l),
            None => return Err(format!("unexpected \"{}\"", sc.rest().chars().take(12).collect::<String>())),
        }
    }
}

fn split_statements(line: &str) -> Vec<&str> {
    let (mut out, mut quote, mut from) = (vec![], false, 0);
    for (i, c) in line.char_indices() {
        match c {
            '"' => quote = !quote,
            ';' if !quote => {
                out.push(&line[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&line[from..]);
    out.into_iter().map(str::trim).filter(|s| !s.is_empty()).collect()
}

fn ids(list: &str) -> impl Iterator<Item = &str> {
    list.split(',').map(str::trim).filter(|s| !s.is_empty())
}

fn flowchart(head: &str, body: &[(usize, &str)]) -> Result<Graph, Fail> {
    let mut g = Graph::new(head.split_whitespace().nth(1).and_then(dir).unwrap_or(Dir::TB));
    let (mut stack, mut defs): (Vec<usize>, HashMap<String, Look>) = (vec![], HashMap::new());
    let mut styles: Vec<(String, Look)> = vec![];
    let mut links: Vec<(String, Look)> = vec![];
    let mut last = 0;
    for &(n, raw) in body {
        last = n;
        for line in split_statements(raw) {
            let err = |msg: String| Fail::Syntax(n, msg);
            let (word, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(w, r)| (w, r.trim()));
            match word {
                "subgraph" => {
                    let (id, title) = match rest.find('[') {
                        Some(at) => (rest[..at].trim().to_owned(), clean(rest[at + 1..].trim_end().trim_end_matches(']'))),
                        None => (unquote(rest).to_owned(), clean(rest)),
                    };
                    g.clusters.push(Cluster { id, title, parent: stack.last().copied(), look: Look::default() });
                    stack.push(g.clusters.len() - 1);
                }
                "end" => _ = stack.pop().ok_or_else(|| err("\"end\" without a subgraph".into()))?,
                "direction" => {
                    if stack.is_empty() {
                        g.dir = dir(rest).ok_or_else(|| err(format!("unknown direction \"{rest}\"")))?;
                    }
                }
                "classDef" => {
                    let (names, spec) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                    for name in ids(names) {
                        defs.insert(name.to_owned(), look(spec));
                    }
                }
                "class" => {
                    let (list, name) = rest.rsplit_once(char::is_whitespace).ok_or_else(|| err("class needs node ids and a class name".into()))?;
                    for id in ids(list) {
                        let v = g.node(id);
                        g.nodes[v].classes.push(name.trim().to_owned());
                    }
                }
                "style" => {
                    let (id, spec) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                    styles.push((id.to_owned(), look(spec)));
                }
                "linkStyle" => {
                    let (list, spec) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                    links.push((list.to_owned(), look(spec)));
                }
                "click" | "accTitle" | "accTitle:" | "accDescr" | "accDescr:" | "accDescr{" => {}
                _ => statement(&mut g, line, stack.last().copied()).map_err(err)?,
            }
        }
    }
    if !stack.is_empty() {
        return Err(Fail::Syntax(last, "subgraph is missing its \"end\"".into()));
    }
    for (c, cl) in g.clusters.clone().iter().enumerate() {
        let Some(v) = g.nodes.iter().position(|n| n.id == cl.id && !n.shaped && n.cluster != Some(c)) else { continue };
        let inside = |mut k: Option<usize>| {
            while let Some(i) = k {
                if i == c {
                    return true;
                }
                k = g.clusters[i].parent;
            }
            false
        };
        let Some(to) = (0..g.nodes.len()).find(|&u| u != v && inside(g.nodes[u].cluster)) else { continue };
        let to = to - (to > v) as usize;
        g.nodes.remove(v);
        for e in &mut g.edges {
            for end in [&mut e.from, &mut e.to] {
                *end = if *end == v { to } else { *end - (*end > v) as usize };
            }
        }
    }
    let base = defs.get("default").copied().unwrap_or_default();
    for node in &mut g.nodes {
        node.look = node.classes.iter().filter_map(|c| defs.get(c)).fold(base, |a, b| a.over(*b));
    }
    for (id, l) in styles {
        if let Some(node) = g.nodes.iter_mut().find(|n| n.id == id) {
            node.look = node.look.over(l);
        } else if let Some(cl) = g.clusters.iter_mut().find(|c| c.id == id) {
            cl.look = cl.look.over(l);
        }
    }
    for (list, l) in links {
        for (i, e) in g.edges.iter_mut().enumerate() {
            if list == "default" || ids(&list).any(|s| s.parse() == Ok(i)) {
                e.look = e.look.over(l);
            }
        }
    }
    if g.nodes.len() > MAX_NODES {
        return Err(Fail::TooBig(g.nodes.len()));
    }
    if g.links > MAX_LINKS {
        return Err(Fail::TooLinked(g.links));
    }
    Ok(g)
}

fn node_size(nd: &Node, size: f32, m: Measure) -> Vec2 {
    let t = text_size(&nd.label, size, m);
    let (w, h, pad) = (t.x.max(size), t.y, size * 0.9);
    let s = match nd.form {
        Form::Rect | Form::Round => vec2(w + 2.0 * pad, h + pad * 1.2),
        Form::Subroutine => vec2(w + 2.0 * pad + 16.0, h + pad * 1.2),
        Form::Stadium | Form::Hexagon => vec2(w + 2.0 * pad + h, h + pad * 1.2),
        Form::Circle => Vec2::splat(w.max(h) + 2.0 * pad),
        Form::Diamond => vec2(w + 2.0 * h + 16.0, h + w * 0.4 + 16.0),
        Form::Cylinder => vec2(w + 2.0 * pad, h + pad * 1.2 + 16.0),
        Form::Flag => vec2(w + 2.0 * pad + h * 0.5, h + pad * 1.2),
        Form::Lean | Form::LeanLeft | Form::Trapezoid | Form::TrapezoidAlt => vec2(w + 2.0 * pad + h * 0.8, h + pad * 1.2),
    };
    vec2(s.x.max(size * 3.0), s.y)
}

fn outline(form: Form, r: Rect) -> Vec<Pos2> {
    let (l, t, rt, b, c) = (r.left(), r.top(), r.right(), r.bottom(), r.center());
    let s = r.height() * 0.4;
    match form {
        Form::Rect | Form::Subroutine => rounded(r, 0.0),
        Form::Round => rounded(r, 6.0),
        Form::Stadium => rounded(r, r.height() / 2.0),
        Form::Circle => ellipse(c, r.width() / 2.0, r.height() / 2.0, 40),
        Form::Diamond => vec![pos2(c.x, t), pos2(rt, c.y), pos2(c.x, b), pos2(l, c.y)],
        Form::Hexagon => vec![pos2(l + s, t), pos2(rt - s, t), pos2(rt, c.y), pos2(rt - s, b), pos2(l + s, b), pos2(l, c.y)],
        Form::Lean => vec![pos2(l + s, t), pos2(rt, t), pos2(rt - s, b), pos2(l, b)],
        Form::LeanLeft => vec![pos2(l, t), pos2(rt - s, t), pos2(rt, b), pos2(l + s, b)],
        Form::Trapezoid => vec![pos2(l + s, t), pos2(rt - s, t), pos2(rt, b), pos2(l, b)],
        Form::TrapezoidAlt => vec![pos2(l, t), pos2(rt, t), pos2(rt - s, b), pos2(l + s, b)],
        Form::Flag => vec![pos2(l, t), pos2(rt, t), pos2(rt, b), pos2(l, b), pos2(l + s * 0.6, c.y)],
        Form::Cylinder => {
            let (rx, ry) = (r.width() / 2.0, 7.0f32.min(r.height() / 4.0));
            let arc = |cy: f32, from: f32, to: f32| (0..=12).map(move |k| from + (to - from) * k as f32 / 12.0).map(move |a: f32| pos2(c.x + rx * a.to_radians().cos(), cy + ry * a.to_radians().sin()));
            arc(t + ry, 180.0, 360.0).chain(arc(b - ry, 0.0, 180.0)).collect()
        }
    }
}

fn node_items(items: &mut Vec<Item>, form: Form, r: Rect, fill: Ink, stroke: Ink, width: f32) {
    let pts = outline(form, r);
    let pieces = match form {
        Form::Flag => vec![vec![pts[0], pts[1], pos2(pts[1].x, pts[4].y), pts[4]], vec![pts[4], pos2(pts[1].x, pts[4].y), pts[2], pts[3]]],
        _ => vec![pts.clone()],
    };
    items.push(Item::Shape { fill: pieces, outline: pts, ink: fill, stroke, width });
    match form {
        Form::Subroutine => {
            for x in [r.left() + 8.0, r.right() - 8.0] {
                items.push(Item::Line { pts: vec![pos2(x, r.top()), pos2(x, r.bottom())], ink: stroke, width, dash: false });
            }
        }
        Form::Cylinder => {
            let (rx, ry) = (r.width() / 2.0, 7.0f32.min(r.height() / 4.0));
            let pts = (0..=12).map(|k| (180.0 * k as f32 / 12.0f32).to_radians()).map(|a| pos2(r.center().x + rx * a.cos(), r.top() + ry + ry * a.sin())).collect();
            items.push(Item::Line { pts, ink: stroke, width, dash: false });
        }
        _ => {}
    }
}

fn clip(pts: &mut [Pos2], shape: &[Pos2], at_start: bool) {
    let n = pts.len();
    if n < 2 || shape.len() < 3 {
        return;
    }
    let (a, b) = if at_start { (pts[0], pts[1]) } else { (pts[n - 1], pts[n - 2]) };
    let mut best: Option<f32> = None;
    for i in 0..shape.len() {
        let (p, q) = (shape[i], shape[(i + 1) % shape.len()]);
        let (d, e) = (b - a, q - p);
        let den = d.x * e.y - d.y * e.x;
        if den.abs() < 1e-6 {
            continue;
        }
        let w = p - a;
        let (t, u) = ((w.x * e.y - w.y * e.x) / den, (w.x * d.y - w.y * d.x) / den);
        if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) && best.is_none_or(|bt| t > bt) {
            best = Some(t);
        }
    }
    if let Some(t) = best {
        pts[if at_start { 0 } else { n - 1 }] = a + (b - a) * t;
    }
}

fn project(desired: &[f32], seps: &[f32]) -> Vec<f32> {
    let mut offs = vec![0.0f32; desired.len()];
    for i in 1..desired.len() {
        offs[i] = offs[i - 1] + seps[i - 1];
    }
    let mut blocks: Vec<(f32, usize)> = vec![];
    for (d, o) in desired.iter().zip(&offs) {
        let mut cur = (d - o, 1usize);
        while let Some(&(mean, count)) = blocks.last()
            && mean > cur.0
        {
            blocks.pop();
            cur = ((mean * count as f32 + cur.0 * cur.1 as f32) / (count + cur.1) as f32, count + cur.1);
        }
        blocks.push(cur);
    }
    blocks.iter().flat_map(|&(mean, count)| std::iter::repeat_n(mean, count)).zip(&offs).map(|(y, o)| y + o).collect()
}

fn crossings(layers: &[Vec<usize>], down: &[Vec<usize>], pos: &[f32]) -> usize {
    layers
        .iter()
        .map(|l| {
            let mut es: Vec<(f32, f32)> = l.iter().flat_map(|&a| down[a].iter().map(move |&b| (pos[a], pos[b]))).collect();
            es.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
            inversions(&mut es.into_iter().map(|e| e.1).collect::<Vec<_>>())
        })
        .sum()
}

fn inversions(v: &mut [f32]) -> usize {
    if v.len() < 2 {
        return 0;
    }
    let (left, right) = v.split_at_mut(v.len() / 2);
    let within = inversions(left) + inversions(right);
    let mut at = 0;
    let across: usize = left
        .iter()
        .map(|a| {
            at += right[at..].iter().take_while(|b| *b < a).count();
            at
        })
        .sum();
    v.sort_by(f32::total_cmp);
    within + across
}

fn smooth(pts: &[Pos2]) -> Vec<Pos2> {
    if pts.len() < 3 {
        return pts.to_vec();
    }
    let n = pts.len();
    let mut out = vec![];
    for i in 0..n - 1 {
        let [p0, p1, p2, p3] = [pts[i.saturating_sub(1)], pts[i], pts[i + 1], pts[(i + 2).min(n - 1)]].map(|p| p.to_vec2());
        for k in 0..8 {
            let t = k as f32 / 8.0;
            let v = (p1 * 2.0 + (p2 - p0) * t + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * (t * t) + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * (t * t * t)) * 0.5;
            out.push(v.to_pos2());
        }
    }
    out.push(pts[n - 1]);
    out
}

fn self_loop(r: Rect, size: f32) -> Vec<Pos2> {
    let (x, cy, h, l) = (r.right(), r.center().y, r.height(), size * 1.6);
    let [p0, c1, c2, p3] = [pos2(x, cy - h / 4.0), pos2(x + 2.0 * l, cy - h), pos2(x + 2.0 * l, cy + h), pos2(x, cy + h / 4.0)].map(|p| p.to_vec2());
    (0..=16)
        .map(|k| k as f32 / 16.0)
        .map(|t| (p0 * (1.0 - t).powi(3) + c1 * (3.0 * (1.0 - t).powi(2) * t) + c2 * (3.0 * (1.0 - t) * t * t) + p3 * t.powi(3)).to_pos2())
        .collect()
}

struct Placement {
    rects: Vec<Rect>,
    paths: Vec<Vec<Pos2>>,
    labels: Vec<Option<Pos2>>,
    clusters: Vec<Rect>,
}

fn cmp_keys(a: &[(f32, usize)], b: &[(f32, usize)]) -> std::cmp::Ordering {
    a.iter().zip(b).map(|(x, y)| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1))).find(|o| o.is_ne()).unwrap_or(a.len().cmp(&b.len()))
}

fn place(g: &Graph, size: f32, m: Measure) -> Placement {
    let flip = matches!(g.dir, Dir::LR | Dir::RL);
    let across = |v: Vec2| if flip { vec2(v.y, v.x) } else { v };
    let n = g.nodes.len();
    let sizes: Vec<Vec2> = g.nodes.iter().map(|nd| node_size(nd, size, m)).collect();
    let labeled = g.edges.iter().any(|e| !e.label.is_empty() && e.from != e.to);
    let factor = if labeled { 2 } else { 1 };
    let edges: Vec<usize> = (0..g.edges.len()).filter(|&e| g.edges[e].from != g.edges[e].to).collect();
    let mut out: Vec<Vec<usize>> = vec![vec![]; n];
    for &e in &edges {
        out[g.edges[e].from].push(e);
    }
    let (mut rev, mut state) = (vec![false; g.edges.len()], vec![0u8; n]);
    for root in 0..n {
        if state[root] != 0 {
            continue;
        }
        let mut stack = vec![(root, 0usize)];
        state[root] = 1;
        while let Some(top) = stack.last_mut() {
            let (v, i) = *top;
            match out[v].get(i) {
                Some(&e) => {
                    top.1 += 1;
                    let t = g.edges[e].to;
                    match state[t] {
                        0 => {
                            state[t] = 1;
                            stack.push((t, 0));
                        }
                        1 => rev[e] = true,
                        _ => {}
                    }
                }
                None => {
                    state[v] = 2;
                    stack.pop();
                }
            }
        }
    }
    let ends = |e: usize| if rev[e] { (g.edges[e].to, g.edges[e].from) } else { (g.edges[e].from, g.edges[e].to) };
    let minlen = |e: usize| g.edges[e].len.max(1) * factor;
    let (mut indeg, mut succ) = (vec![0usize; n], vec![vec![]; n]);
    for &e in &edges {
        let (s, t) = ends(e);
        indeg[t] += 1;
        succ[s].push(e);
    }
    let mut order: Vec<usize> = (0..n).filter(|&v| indeg[v] == 0).collect();
    let mut i = 0;
    while i < order.len() {
        let v = order[i];
        i += 1;
        for &e in &succ[v] {
            let t = ends(e).1;
            indeg[t] -= 1;
            if indeg[t] == 0 {
                order.push(t);
            }
        }
    }
    let mut rank = vec![0usize; n];
    for &v in &order {
        for &e in &succ[v] {
            let t = ends(e).1;
            rank[t] = rank[t].max(rank[v] + minlen(e));
        }
    }
    let has_in: Vec<bool> = (0..n).map(|v| edges.iter().any(|&e| ends(e).1 == v)).collect();
    for &v in order.iter().rev() {
        if !has_in[v] && let Some(r) = succ[v].iter().map(|&e| rank[ends(e).1] - minlen(e)).min() {
            rank[v] = r;
        }
    }
    let chain = |mut c: Option<usize>| {
        let mut out = vec![];
        while let Some(i) = c {
            out.push(i);
            c = g.clusters[i].parent;
        }
        out.reverse();
        out
    };
    let mut vrank = rank.clone();
    let mut dims: Vec<Vec2> = sizes.iter().map(|s| across(*s)).collect();
    for e in g.edges.iter().filter(|e| e.from == e.to && !flip) {
        dims[e.from].x += size * 3.0;
    }
    let mut chains: Vec<Vec<usize>> = g.nodes.iter().map(|nd| chain(nd.cluster)).collect();
    let (mut vpaths, mut label_v): (Vec<Vec<usize>>, Vec<Option<usize>>) = (vec![vec![]; g.edges.len()], vec![None; g.edges.len()]);
    let lsize = |e: &Edge| text_size(&e.label, size * 0.9, m) + vec2(10.0, 6.0);
    for &e in &edges {
        let (s, t) = ends(e);
        let common: Vec<usize> = chains[s].iter().zip(&chains[t]).take_while(|(a, b)| a == b).map(|(a, _)| *a).collect();
        let mid = rank[s] + (rank[t] - rank[s]) / 2;
        let mut path = vec![s];
        for r in rank[s] + 1..rank[t] {
            let v = vrank.len();
            vrank.push(r);
            chains.push(common.clone());
            let label = r == mid && !g.edges[e].label.is_empty();
            dims.push(if label { across(lsize(&g.edges[e])) } else { vec2(2.0, 0.0) });
            if label {
                label_v[e] = Some(v);
            }
            path.push(v);
        }
        path.push(t);
        if rev[e] {
            path.reverse();
        }
        vpaths[e] = path;
    }
    let nv = vrank.len();
    let depth = vrank.iter().max().map_or(0, |r| r + 1);
    let (mut up, mut down) = (vec![vec![]; nv], vec![vec![]; nv]);
    for p in &vpaths {
        for w in p.windows(2) {
            let (a, b) = if vrank[w[0]] < vrank[w[1]] { (w[0], w[1]) } else { (w[1], w[0]) };
            down[a].push(b);
            up[b].push(a);
        }
    }
    let mut layers: Vec<Vec<usize>> = vec![vec![]; depth];
    let mut seen = vec![false; nv];
    let mut roots: Vec<usize> = (0..nv).collect();
    roots.sort_by_key(|&v| vrank[v]);
    for root in roots {
        let mut stack = vec![root];
        while let Some(v) = stack.pop() {
            if std::mem::replace(&mut seen[v], true) {
                continue;
            }
            layers[vrank[v]].push(v);
            stack.extend(down[v].iter().rev().filter(|w| !seen[**w]));
        }
    }
    let mut pos = vec![0.0f32; nv];
    let index = |layers: &[Vec<usize>], pos: &mut [f32]| layers.iter().for_each(|l| l.iter().enumerate().for_each(|(i, &v)| pos[v] = i as f32));
    index(&layers, &mut pos);
    let mut best = (crossings(&layers, &down, &pos), layers.clone());
    let mut bary = vec![0.0f32; nv];
    for it in 0..12 {
        if best.0 == 0 {
            break;
        }
        let downward = it % 2 == 0;
        let rs: Vec<usize> = if downward { (1..depth).collect() } else { (0..depth.saturating_sub(1)).rev().collect() };
        for r in rs {
            for &v in &layers[r] {
                let nb = if downward { &up[v] } else { &down[v] };
                bary[v] = if nb.is_empty() { pos[v] } else { nb.iter().map(|&w| pos[w]).sum::<f32>() / nb.len() as f32 };
            }
            let mut cbar: HashMap<usize, (f32, f32)> = HashMap::new();
            for &v in &layers[r] {
                for &c in &chains[v] {
                    let e = cbar.entry(c).or_default();
                    *e = (e.0 + bary[v], e.1 + 1.0);
                }
            }
            let key = |v: usize| -> Vec<(f32, usize)> { chains[v].iter().map(|c| (cbar[c].0 / cbar[c].1, *c)).chain([(bary[v], usize::MAX / 2 + v)]).collect() };
            let mut keyed: Vec<_> = layers[r].iter().map(|&v| (key(v), v)).collect();
            keyed.sort_by(|a, b| cmp_keys(&a.0, &b.0));
            layers[r] = keyed.into_iter().map(|k| k.1).collect();
            layers[r].iter().enumerate().for_each(|(i, &v)| pos[v] = i as f32);
        }
        let c = crossings(&layers, &down, &pos);
        if c < best.0 {
            best = (c, layers.clone());
        }
    }
    let layers = best.1;
    let gap = |a: usize, b: usize| {
        let base = match (a < n) as u8 + (b < n) as u8 {
            0 => size * 0.8,
            1 => size * 1.4,
            _ => size * 2.4,
        };
        let common = chains[a].iter().zip(&chains[b]).take_while(|(x, y)| x == y).count();
        base + (chains[a].len() + chains[b].len() - 2 * common) as f32 * size * 1.2
    };
    let mut x = vec![0.0f32; nv];
    for l in &layers {
        let mut at = 0.0;
        for (i, &v) in l.iter().enumerate() {
            if i > 0 {
                at += (dims[l[i - 1]].x + dims[v].x) / 2.0 + gap(l[i - 1], v);
            }
            x[v] = at;
        }
    }
    for it in 0..16 {
        let rs: Vec<usize> = if it % 2 == 0 { (0..depth).collect() } else { (0..depth).rev().collect() };
        for r in rs {
            let l = &layers[r];
            let desired: Vec<f32> = l
                .iter()
                .map(|&v| {
                    let nb: Vec<usize> = up[v].iter().chain(&down[v]).copied().collect();
                    if nb.is_empty() { x[v] } else { nb.iter().map(|&w| x[w]).sum::<f32>() / nb.len() as f32 }
                })
                .collect();
            let seps: Vec<f32> = l.windows(2).map(|w| (dims[w[0]].x + dims[w[1]].x) / 2.0 + gap(w[0], w[1])).collect();
            for (&v, nx) in l.iter().zip(project(&desired, &seps)) {
                x[v] = nx;
            }
        }
    }
    let ranksep = if labeled { size * 1.4 } else { size * 2.8 } + if g.clusters.is_empty() { 0.0 } else { size * 1.4 };
    let (mut ys, mut at) = (vec![0.0f32; depth], 0.0);
    for r in 0..depth {
        let d = layers[r].iter().map(|&v| dims[v].y).fold(0.0, f32::max);
        ys[r] = at + d / 2.0;
        at += d + ranksep;
    }
    let center = |v: usize| {
        let (b, d) = (x[v], ys[vrank[v]]);
        match g.dir {
            Dir::TB => pos2(b, d),
            Dir::BT => pos2(b, -d),
            Dir::LR => pos2(d, b),
            Dir::RL => pos2(-d, b),
        }
    };
    let rects: Vec<Rect> = (0..n).map(|v| Rect::from_center_size(center(v) - if flip { Vec2::ZERO } else { vec2((dims[v].x - sizes[v].x) / 2.0, 0.0) }, sizes[v])).collect();
    let mut labels = vec![None; g.edges.len()];
    let paths = (0..g.edges.len())
        .map(|e| {
            let ed = &g.edges[e];
            if ed.from == ed.to {
                let pts = self_loop(rects[ed.from], size);
                labels[e] = (!ed.label.is_empty()).then(|| pos2(rects[ed.from].right() + size * 2.4 + lsize(ed).x / 2.0, rects[ed.from].center().y));
                return pts;
            }
            let mut pts: Vec<Pos2> = vpaths[e].iter().map(|&v| if v < n { rects[v].center() } else { center(v) }).collect();
            clip(&mut pts, &outline(g.nodes[ed.from].form, rects[ed.from]), true);
            clip(&mut pts, &outline(g.nodes[ed.to].form, rects[ed.to]), false);
            labels[e] = label_v[e].map(center);
            pts
        })
        .collect();
    let mut clusters = vec![Rect::NOTHING; g.clusters.len()];
    for c in (0..g.clusters.len()).rev() {
        let mut r = Rect::NOTHING;
        for (v, nd) in g.nodes.iter().enumerate() {
            if nd.cluster == Some(c) {
                r = r.union(rects[v]);
            }
        }
        for (k, cl) in g.clusters.iter().enumerate() {
            if cl.parent == Some(c) && clusters[k].is_positive() {
                r = r.union(clusters[k]);
            }
        }
        if r.is_positive() {
            r = r.expand(size * 0.9);
            if !g.clusters[c].title.is_empty() {
                r.min.y -= text_size(&g.clusters[c].title, size * 0.9, m).y + 2.0;
            }
        }
        clusters[c] = r;
    }
    Placement { rects, paths, labels, clusters }
}

fn tip(items: &mut Vec<Item>, pts: &mut Vec<Pos2>, end: bool, tip: Tip, ink: Ink, len: f32) {
    let n = pts.len();
    if tip == Tip::None || n < 2 {
        return;
    }
    let (p, q) = if end { (pts[n - 1], pts[n - 2]) } else { (pts[0], pts[1]) };
    let Some(d) = Some(p - q).filter(|d| d.length() > 0.01).map(Vec2::normalized) else { return };
    let side = d.rot90();
    let back = match tip {
        Tip::Arrow => len,
        Tip::Circle => len * 0.7,
        _ => 0.0,
    };
    match tip {
        Tip::Arrow => items.push(shape(vec![p, p - d * len + side * len * 0.45, p - d * len - side * len * 0.45], ink, ink, 1.0)),
        Tip::Circle => items.push(shape(ellipse(p - d * len * 0.35, len * 0.35, len * 0.35, 16), Ink::Bg, ink, 1.3)),
        Tip::Cross => {
            let c = p - d * len * 0.4;
            for s in [d + side, d - side] {
                items.push(Item::Line { pts: vec![c - s * len * 0.3, c + s * len * 0.3], ink, width: 1.6, dash: false });
            }
        }
        Tip::Open => {
            for s in [side, -side] {
                items.push(Item::Line { pts: vec![p, p - d * len + s * len * 0.4], ink, width: 1.3, dash: false });
            }
        }
        Tip::None => {}
    }
    if back > 0.0 {
        if end {
            while pts.len() > 2 && (pts[pts.len() - 2] - p).length() < back {
                pts.remove(pts.len() - 2);
            }
            let last = pts.len() - 1;
            pts[last] = p - d * back.min((pts[last - 1] - p).length());
        } else {
            while pts.len() > 2 && (pts[1] - p).length() < back {
                pts.remove(1);
            }
            pts[0] = p - d * back.min((pts[1] - p).length());
        }
    }
}

fn draw_graph(g: &Graph, p: &Placement, size: f32, m: Measure) -> Vec<Item> {
    let mut items = vec![];
    for (c, cl) in g.clusters.iter().enumerate() {
        let r = p.clusters[c];
        if !r.is_positive() {
            continue;
        }
        items.push(shape(rounded(r, 4.0), cl.look.fill.map_or(Ink::Cluster, Ink::Rgb), cl.look.stroke.map_or(Ink::Dim, Ink::Rgb), cl.look.width.unwrap_or(1.0)));
        if !cl.title.is_empty() {
            let th = text_size(&cl.title, size * 0.9, m).y;
            text(&mut items, &cl.title, pos2(r.center().x, r.top() + th / 2.0 + 4.0), size * 0.9, cl.look.color.map_or(Ink::Text, Ink::Rgb), true, m);
        }
    }
    for (e, ed) in g.edges.iter().enumerate() {
        if ed.kind == Kind::Hidden {
            continue;
        }
        let ink = ed.look.stroke.map_or(Ink::Line, Ink::Rgb);
        let width = ed.look.width.unwrap_or(if ed.kind == Kind::Thick { 2.6 } else { 1.3 });
        let mut pts = smooth(&p.paths[e]);
        let mut tips = vec![];
        tip(&mut tips, &mut pts, false, ed.tips[0], ink, size * 0.65);
        tip(&mut tips, &mut pts, true, ed.tips[1], ink, size * 0.65);
        items.push(Item::Line { pts, ink, width, dash: ed.kind == Kind::Dotted });
        items.extend(tips);
    }
    for (v, nd) in g.nodes.iter().enumerate() {
        let r = p.rects[v];
        node_items(&mut items, nd.form, r, nd.look.fill.map_or(Ink::Node, Ink::Rgb), nd.look.stroke.map_or(Ink::Accent, Ink::Rgb), nd.look.width.unwrap_or(1.3));
        text(&mut items, &nd.label, r.center(), size, nd.look.color.map_or(Ink::Text, Ink::Rgb), false, m);
    }
    for (e, ed) in g.edges.iter().enumerate() {
        if let Some(c) = p.labels[e] {
            line_box(&mut items, &ed.label, c, size * 0.9, m);
        }
    }
    items
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Left,
    Right,
    Over,
}

#[derive(Clone, Debug, PartialEq)]
enum Ev {
    Msg { from: usize, to: usize, text: String, dash: bool, tips: [Tip; 2], act: [bool; 2] },
    Note { side: Side, a: usize, b: usize, text: String },
    Act(usize, bool),
    Open(String, String, Option<Color32>),
    Else(String),
    Close,
}

#[derive(Debug, Default)]
struct Seq {
    actors: Vec<(String, String, bool)>,
    evs: Vec<Ev>,
    number: bool,
    title: Option<String>,
}

impl Seq {
    fn actor(&mut self, id: &str) -> usize {
        let id = id.trim();
        match self.actors.iter().position(|a| a.0 == id) {
            Some(i) => i,
            None => {
                self.actors.push((id.to_owned(), clean(id), false));
                self.actors.len() - 1
            }
        }
    }
}

const ARROWS: [(&str, bool, [Tip; 2]); 10] = [
    ("<<-->>", true, [Tip::Arrow, Tip::Arrow]),
    ("<<->>", false, [Tip::Arrow, Tip::Arrow]),
    ("-->>", true, [Tip::None, Tip::Arrow]),
    ("->>", false, [Tip::None, Tip::Arrow]),
    ("--x", true, [Tip::None, Tip::Cross]),
    ("-x", false, [Tip::None, Tip::Cross]),
    ("--)", true, [Tip::None, Tip::Open]),
    ("-)", false, [Tip::None, Tip::Open]),
    ("-->", true, [Tip::None, Tip::None]),
    ("->", false, [Tip::None, Tip::None]),
];

fn rgb(spec: &str) -> Option<Color32> {
    let inner = spec.trim().split_once('(')?.1.trim_end_matches(')');
    let v: Vec<f32> = inner.split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
    let a = v.get(3).map_or(255, |a| (a * 255.0) as u8);
    (v.len() >= 3).then(|| Color32::from_rgba_unmultiplied(v[0] as u8, v[1] as u8, v[2] as u8, a))
}

fn sequence(body: &[(usize, &str)]) -> Result<Seq, Fail> {
    let mut s = Seq::default();
    let (mut blocks, mut last): (Vec<bool>, usize) = (vec![], 0);
    for &(n, line) in body {
        last = n;
        let err = |m: &str| Fail::Syntax(n, m.to_owned());
        let line = line.strip_prefix("create ").unwrap_or(line).trim();
        let (word, rest) = line.split_once(char::is_whitespace).map_or((line, ""), |(w, r)| (w, r.trim()));
        let lower = word.to_ascii_lowercase();
        match lower.as_str() {
            "participant" | "actor" => {
                let (id, label) = rest.split_once(" as ").map_or((rest, rest), |(i, l)| (i, l));
                let a = s.actor(id);
                (s.actors[a].1, s.actors[a].2) = (clean(label), lower == "actor");
            }
            "autonumber" => s.number = true,
            "title" | "title:" => s.title = Some(clean(rest.trim_start_matches(':'))),
            "activate" | "deactivate" => {
                let a = s.actor(rest);
                s.evs.push(Ev::Act(a, lower == "activate"));
            }
            "note" => {
                let (place, text) = rest.split_once(':').ok_or_else(|| err("a note needs \": text\""))?;
                let (side, who) = if let Some(w) = place.strip_prefix("left of") {
                    (Side::Left, w)
                } else if let Some(w) = place.strip_prefix("right of") {
                    (Side::Right, w)
                } else if let Some(w) = place.strip_prefix("over") {
                    (Side::Over, w)
                } else {
                    return Err(err("a note goes \"left of\", \"right of\" or \"over\" a participant"));
                };
                let (a, b) = who.split_once(',').unwrap_or((who, who));
                let (a, b) = (s.actor(a), s.actor(b));
                s.evs.push(Ev::Note { side, a: a.min(b), b: a.max(b), text: clean(text) });
            }
            "loop" | "alt" | "opt" | "par" | "critical" | "break" | "rect" => {
                blocks.push(true);
                let color = if lower == "rect" { rgb(rest) } else { None };
                s.evs.push(Ev::Open(lower.clone(), if lower == "rect" { String::new() } else { clean(rest) }, color));
            }
            "box" => blocks.push(false),
            "else" | "and" | "option" => {
                if blocks.last() != Some(&true) {
                    return Err(err(&format!("\"{word}\" outside a block")));
                }
                s.evs.push(Ev::Else(clean(rest)));
            }
            "end" => match blocks.pop() {
                Some(true) => s.evs.push(Ev::Close),
                Some(false) => {}
                None => return Err(err("\"end\" without a block")),
            },
            "destroy" | "link" | "links" | "properties" | "details" | "acctitle" | "accdescr" | "acctitle:" | "accdescr:" => {}
            _ => {
                let (head, text) = line.split_once(':').unwrap_or((line, ""));
                let hit = ARROWS.iter().filter_map(|a| head.find(a.0).map(|at| (at, a))).min_by_key(|h| h.0);
                let Some((at, &(arrow, dash, tips))) = hit else { return Err(err("expected a message like \"A->>B: text\"")) };
                let (from, mut to) = (head[..at].trim(), head[at + arrow.len()..].trim());
                let mut act = [false; 2];
                if let Some(t) = to.strip_prefix('+') {
                    (to, act[1]) = (t.trim(), true);
                } else if let Some(t) = to.strip_prefix('-') {
                    (to, act[0]) = (t.trim(), true);
                }
                if from.is_empty() || to.is_empty() {
                    return Err(err("a message needs a sender and a receiver"));
                }
                let (from, to) = (s.actor(from), s.actor(to));
                s.evs.push(Ev::Msg { from, to, text: clean(text), dash, tips, act });
            }
        }
    }
    if !blocks.is_empty() {
        return Err(Fail::Syntax(last, "block is missing its \"end\"".into()));
    }
    if s.actors.is_empty() {
        return Err(Fail::Syntax(last, "the diagram has no participants".into()));
    }
    if s.actors.len() > MAX_NODES || s.evs.len() > MAX_NODES * 4 {
        return Err(Fail::TooBig(s.actors.len().max(s.evs.len())));
    }
    Ok(s)
}

struct Frame {
    kind: String,
    label: String,
    top: f32,
    color: Option<Color32>,
    elses: Vec<(f32, String)>,
    cols: (usize, usize),
}

#[allow(clippy::type_complexity)]
fn draw_sequence(s: &Seq, size: f32, m: Measure) -> (Vec<Item>, Vec<f32>, Vec<(usize, Rect)>) {
    let (pad, small, n) = (size * 0.9, size * 0.9, s.actors.len());
    let heads: Vec<Vec2> = s.actors.iter().map(|a| text_size(&a.1, size, m) + vec2(2.0 * pad, pad * 1.2)).map(|v| vec2(v.x.max(size * 6.0), v.y)).collect();
    let head_h = heads.iter().map(|h| h.y).fold(0.0, f32::max) + if s.actors.iter().any(|a| a.2) { size * 2.2 } else { 0.0 };
    let mut need: Vec<(usize, usize, f32)> = vec![];
    for ev in &s.evs {
        match ev {
            Ev::Msg { from, to, text, .. } if from != to => need.push((*from.min(to), *from.max(to), text_size(text, small, m).x + size * 3.0)),
            Ev::Msg { from, text, .. } if from + 1 < n => need.push((*from, from + 1, text_size(text, small, m).x + size * 4.0)),
            Ev::Note { side: Side::Right, a, text, .. } if a + 1 < n => need.push((*a, a + 1, text_size(text, small, m).x + size * 3.0)),
            Ev::Note { side: Side::Left, a, text, .. } if *a > 0 => need.push((a - 1, *a, text_size(text, small, m).x + size * 3.0)),
            _ => {}
        }
    }
    need.sort_by_key(|c| (c.1, c.0));
    let mut x = vec![heads[0].x / 2.0; n];
    for i in 1..n {
        x[i] = x[i - 1] + (heads[i - 1].x + heads[i].x) / 2.0 + size * 2.5;
    }
    for (a, b, w) in need {
        let short = w - (x[b] - x[a]);
        if short > 0.0 {
            x[b..].iter_mut().for_each(|v| *v += short);
        }
    }
    let (mut back, mut mid, mut front) = (vec![], vec![], vec![]);
    let (mut y, mut msgs, mut acts) = (head_h + size * 1.2, vec![], vec![]);
    let mut active: Vec<Vec<f32>> = vec![vec![]; n];
    let mut frames: Vec<Frame> = vec![];
    let mut num = 0;
    let bar = size * 0.4;
    let edge = |active: &Vec<Vec<f32>>, a: usize, toward: f32| x[a] + if active[a].is_empty() { 0.0 } else { (active[a].len() as f32 - 1.0) * bar * 0.6 + bar * toward.signum() };
    let close_act = |active: &mut Vec<Vec<f32>>, acts: &mut Vec<(usize, Rect)>, a: usize, y: f32| {
        if let Some(top) = active[a].pop() {
            let off = active[a].len() as f32 * bar * 0.6;
            acts.push((a, Rect::from_min_max(pos2(x[a] + off - bar, top), pos2(x[a] + off + bar, y.max(top + size)))));
        }
    };
    for ev in &s.evs {
        let touched: Vec<usize> = match ev {
            Ev::Msg { from, to, .. } => vec![*from, *to],
            Ev::Note { a, b, .. } => vec![*a, *b],
            Ev::Act(a, _) => vec![*a],
            _ => vec![],
        };
        for f in &mut frames {
            for &t in &touched {
                f.cols = (f.cols.0.min(t), f.cols.1.max(t));
            }
        }
        match ev {
            Ev::Msg { from, to, text: msg, dash, tips, act } => {
                let th = if msg.is_empty() { 0.0 } else { text_size(msg, small, m).y };
                let ink = Ink::Line;
                if from == to {
                    y += th;
                    if act[1] {
                        active[*to].push(y);
                    }
                    let x0 = edge(&active, *from, 1.0);
                    let lw = size * 2.2;
                    if !msg.is_empty() {
                        for (i, l) in msg.split('\n').enumerate() {
                            left_text(&mut mid, l, pos2(x0 + size * 0.5, y - th + size * 0.62 + i as f32 * small * 1.25), small, Ink::Text, m);
                        }
                    }
                    let mut pts = vec![pos2(x0, y), pos2(x0 + lw, y), pos2(x0 + lw, y + size * 1.3), pos2(x0, y + size * 1.3)];
                    tip(&mut front, &mut pts, true, tips[1], ink, size * 0.65);
                    mid.push(Item::Line { pts, ink, width: 1.3, dash: *dash });
                    msgs.push(y);
                    if act[0] {
                        close_act(&mut active, &mut acts, *from, y + size * 1.3);
                    }
                    y += size * 2.6;
                } else {
                    y += th + size * 0.3;
                    if act[1] {
                        active[*to].push(y);
                    }
                    let dir = x[*to] - x[*from];
                    let (x0, x1) = (edge(&active, *from, dir), edge(&active, *to, -dir));
                    if !msg.is_empty() {
                        text(&mut mid, msg, pos2((x0 + x1) / 2.0, y - th / 2.0 - size * 0.25), small, Ink::Text, false, m);
                    }
                    let mut pts = vec![pos2(x0, y), pos2(x1, y)];
                    tip(&mut front, &mut pts, false, tips[0], ink, size * 0.65);
                    tip(&mut front, &mut pts, true, tips[1], ink, size * 0.65);
                    mid.push(Item::Line { pts, ink, width: 1.3, dash: *dash });
                    msgs.push(y);
                    if act[0] {
                        close_act(&mut active, &mut acts, *from, y);
                    }
                    y += size * 1.4;
                }
                if s.number {
                    num += 1;
                    let c = pos2(edge(&active, *from, x[*to] - x[*from] + 0.1), msgs[msgs.len() - 1]);
                    front.push(shape(ellipse(c, size * 0.6, size * 0.6, 20), Ink::Accent, Ink::None, 0.0));
                    text(&mut front, &num.to_string(), c, size * 0.75, Ink::Bg, true, m);
                }
            }
            Ev::Note { side, a, b, text: t } => {
                let ts = text_size(t, small, m) + vec2(2.0 * pad * 0.7, pad);
                let r = match side {
                    Side::Right => Rect::from_min_size(pos2(x[*a] + size * 0.8, y), ts),
                    Side::Left => Rect::from_min_size(pos2(x[*a] - size * 0.8 - ts.x, y), ts),
                    Side::Over => {
                        let w = ts.x.max(x[*b] - x[*a] + size * 3.0);
                        Rect::from_min_size(pos2((x[*a] + x[*b] - w) / 2.0, y), vec2(w, ts.y))
                    }
                };
                front.push(shape(rounded(r, 0.0), Ink::Note, Ink::Dim, 1.0));
                text(&mut front, t, r.center(), small, Ink::Text, false, m);
                y += ts.y + size * 0.8;
            }
            Ev::Act(a, true) => active[*a].push(y - size * 0.6),
            Ev::Act(a, false) => close_act(&mut active, &mut acts, *a, y - size * 0.6),
            Ev::Open(kind, label, color) => {
                frames.push(Frame { kind: kind.clone(), label: label.clone(), top: y, color: *color, elses: vec![], cols: (usize::MAX, 0) });
                y += if kind == "rect" { size * 0.6 } else { text_size("X", small, m).y + size * 1.2 };
            }
            Ev::Else(label) => {
                if let Some(f) = frames.last_mut() {
                    f.elses.push((y, label.clone()));
                }
                y += text_size("X", small, m).y + size * 1.0;
            }
            Ev::Close => {
                let Some(f) = frames.pop() else { continue };
                y += size * 0.3;
                let (lo, hi) = if f.cols.0 > f.cols.1 { (0, n - 1) } else { f.cols };
                if let Some(p) = frames.last_mut() {
                    p.cols = (p.cols.0.min(lo), p.cols.1.max(hi));
                }
                let margin = size * (2.6 - 0.35 * frames.len().min(5) as f32);
                let r = Rect::from_min_max(pos2(x[lo] - heads[lo].x.min(size * 8.0) / 2.0 - margin + size * 2.0, f.top), pos2(x[hi] + heads[hi].x.min(size * 8.0) / 2.0 + margin - size * 2.0, y));
                if f.kind == "rect" {
                    back.insert(0, shape(rounded(r, 0.0), f.color.map_or(Ink::Cluster, Ink::Rgb), Ink::None, 0.0));
                } else {
                    let mut outline = rounded(r, 0.0);
                    outline.push(outline[0]);
                    back.push(Item::Line { pts: outline, ink: Ink::Dim, width: 1.0, dash: false });
                    let kw = m(&f.kind, small).x + size;
                    let th = text_size("X", small, m).y + 4.0;
                    let tab = vec![r.left_top(), pos2(r.left() + kw + 6.0, r.top()), pos2(r.left() + kw + 6.0, r.top() + th - 5.0), pos2(r.left() + kw, r.top() + th), pos2(r.left(), r.top() + th)];
                    front.push(shape(tab, Ink::Cluster, Ink::Dim, 1.0));
                    front.push(Item::Text { pos: pos2(r.left() + size * 0.5, r.top() + th / 2.0), text: f.kind.clone(), size: small, ink: Ink::Text, bold: true, align: Align2::LEFT_CENTER, w: kw - size });
                    if !f.label.is_empty() {
                        text(&mut front, &format!("[{}]", f.label), pos2((r.left() + kw + r.right()) / 2.0, r.top() + th / 2.0), small, Ink::Text, true, m);
                    }
                    for (ey, label) in &f.elses {
                        back.push(Item::Line { pts: vec![pos2(r.left(), *ey), pos2(r.right(), *ey)], ink: Ink::Dim, width: 1.0, dash: true });
                        if !label.is_empty() {
                            text(&mut front, &format!("[{label}]"), pos2(r.center().x, ey + th / 2.0 + 2.0), small, Ink::Text, true, m);
                        }
                    }
                }
                y += size * 0.8;
            }
        }
    }
    for a in 0..n {
        while !active[a].is_empty() {
            close_act(&mut active, &mut acts, a, y);
        }
    }
    let mut items = back;
    for (a, actor) in s.actors.iter().enumerate() {
        items.push(Item::Line { pts: vec![pos2(x[a], head_h), pos2(x[a], y)], ink: Ink::Dim, width: 1.0, dash: true });
        for top in [0.0, y] {
            if actor.2 {
                let (c, r) = (pos2(x[a], top + size * 0.5), size * 0.45);
                items.push(shape(ellipse(c, r, r, 20), Ink::Node, Ink::Accent, 1.3));
                for seg in [[c + vec2(0.0, r), c + vec2(0.0, r + size * 0.9)], [c + vec2(-size * 0.6, r + size * 0.4), c + vec2(size * 0.6, r + size * 0.4)], [c + vec2(0.0, r + size * 0.9), c + vec2(-size * 0.5, r + size * 1.6)], [c + vec2(0.0, r + size * 0.9), c + vec2(size * 0.5, r + size * 1.6)]] {
                    items.push(Item::Line { pts: seg.to_vec(), ink: Ink::Accent, width: 1.3, dash: false });
                }
                text(&mut items, &actor.1, pos2(x[a], top + head_h - heads[a].y / 2.0), size, Ink::Text, false, m);
            } else {
                let r = Rect::from_center_size(pos2(x[a], top + head_h - heads[a].y / 2.0), heads[a]);
                items.push(shape(rounded(r, 3.0), Ink::Node, Ink::Accent, 1.3));
                text(&mut items, &actor.1, r.center(), size, Ink::Text, false, m);
            }
        }
    }
    for (_, r) in &acts {
        items.push(shape(rounded(*r, 0.0), Ink::Node, Ink::Accent, 1.0));
    }
    items.extend(mid);
    items.extend(front);
    (items, msgs, acts)
}

struct Pie {
    title: Option<String>,
    show: bool,
    slices: Vec<(String, f64)>,
}

fn pie(head: &str, body: &[(usize, &str)]) -> Result<Pie, Fail> {
    let mut p = Pie { title: None, show: false, slices: vec![] };
    let mut last = 0;
    for (n, line) in std::iter::once((0, head.strip_prefix("pie").unwrap_or_default().trim())).chain(body.iter().copied()) {
        last = n;
        let mut line = line;
        if let Some(rest) = line.strip_prefix("showData") {
            (p.show, line) = (true, rest.trim());
        }
        if line.is_empty() || line.starts_with("accTitle") || line.starts_with("accDescr") {
            continue;
        }
        if let Some(t) = line.strip_prefix("title") {
            p.title = Some(clean(t.trim()));
            continue;
        }
        let (label, value) = line.rsplit_once(':').ok_or_else(|| Fail::Syntax(n, "expected a slice like \"Label\" : 42".into()))?;
        let value: f64 = value.trim().parse().ok().filter(|v: &f64| v.is_finite() && *v >= 0.0).ok_or_else(|| Fail::Syntax(n, format!("\"{}\" is not a positive number", value.trim())))?;
        p.slices.push((clean(label), value));
    }
    if p.slices.iter().map(|s| s.1).sum::<f64>() <= 0.0 {
        return Err(Fail::Syntax(last, "the pie chart has no slices".into()));
    }
    if p.slices.len() > MAX_NODES {
        return Err(Fail::TooBig(p.slices.len()));
    }
    Ok(p)
}

fn pie_angles(values: &[f64]) -> Vec<(f32, f32)> {
    let total: f64 = values.iter().sum();
    let mut at = -std::f64::consts::FRAC_PI_2;
    values
        .iter()
        .map(|v| {
            let from = at;
            at += v / total * std::f64::consts::TAU;
            (from as f32, at as f32)
        })
        .collect()
}

fn number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
}

fn draw_pie(p: &Pie, size: f32, m: Measure) -> Vec<Item> {
    let r = size * 8.0;
    let c = pos2(r, r);
    let arc = |a0: f32, a1: f32| {
        let steps = ((a1 - a0) / 0.08).ceil().max(1.0) as usize;
        (0..=steps).map(move |k| a0 + (a1 - a0) * k as f32 / steps as f32).map(move |a| c + vec2(a.cos(), a.sin()) * r)
    };
    let mut items = vec![];
    let total: f64 = p.slices.iter().map(|s| s.1).sum();
    let angles = pie_angles(&p.slices.iter().map(|s| s.1).collect::<Vec<_>>());
    for (i, &(a0, a1)) in angles.iter().enumerate() {
        if a1 - a0 < 1e-4 {
            continue;
        }
        let chunks = ((a1 - a0) / std::f32::consts::FRAC_PI_2).ceil() as usize;
        let fill = (0..chunks).map(|k| (a0 + (a1 - a0) * k as f32 / chunks as f32, a0 + (a1 - a0) * (k + 1) as f32 / chunks as f32)).map(|(s, e)| std::iter::once(c).chain(arc(s, e)).collect()).collect();
        let outline = if chunks == 4 && a1 - a0 > std::f32::consts::TAU - 1e-3 { arc(a0, a1).collect() } else { std::iter::once(c).chain(arc(a0, a1)).collect() };
        items.push(Item::Shape { fill, outline, ink: Ink::Pie(i), stroke: Ink::Bg, width: 1.5 });
    }
    for (i, &(a0, a1)) in angles.iter().enumerate() {
        let frac = p.slices[i].1 / total;
        if frac >= 0.03 {
            let mid = (a0 + a1) / 2.0;
            text(&mut items, &format!("{:.0}%", frac * 100.0), c + vec2(mid.cos(), mid.sin()) * r * 0.66, size * 0.9, Ink::Bg, true, m);
        }
    }
    let (x, row) = (2.0 * r + size * 2.0, size * 1.6);
    let top = c.y - row * p.slices.len() as f32 / 2.0;
    for (i, (label, value)) in p.slices.iter().enumerate() {
        let y = top + row * (i as f32 + 0.5);
        items.push(shape(rounded(Rect::from_center_size(pos2(x + size * 0.45, y), Vec2::splat(size * 0.9)), 2.0), Ink::Pie(i), Ink::None, 0.0));
        let label = if p.show { format!("{label} [{}]", number(*value)) } else { label.replace('\n', " ") };
        left_text(&mut items, &label, pos2(x + size * 1.5, y), size, Ink::Text, m);
    }
    items
}

fn paint(p: &Painter, theme: &Theme, scene: &Scene, origin: Pos2, k: f32) {
    let at = |q: &Pos2| origin + q.to_vec2() * k;
    let line = |pts: Vec<Pos2>, stroke: Stroke, dash: bool| match dash {
        true => p.extend(Shape::dashed_line(&pts, stroke, 4.0 * k, 3.0 * k)),
        false => _ = p.add(Shape::line(pts, stroke)),
    };
    for item in &scene.items {
        match item {
            Item::Shape { fill, outline, ink, stroke, width } => {
                let c = ink.color(theme);
                if c.a() > 0 {
                    for piece in fill {
                        p.add(Shape::convex_polygon(piece.iter().map(at).collect(), c, Stroke::NONE));
                    }
                }
                if *stroke != Ink::None {
                    let mut pts: Vec<Pos2> = outline.iter().map(at).collect();
                    pts.extend(pts.first().copied());
                    line(pts, Stroke::new((width * k).max(0.6), stroke.color(theme)), false);
                }
            }
            Item::Line { pts, ink, width, dash } => line(pts.iter().map(at).collect(), Stroke::new((width * k).max(0.6), ink.color(theme)), *dash),
            Item::Text { pos, text, size, ink, align, .. } => _ = p.text(at(pos), *align, text, FontId::proportional(size * k), ink.color(theme)),
        }
    }
}

fn svg(scene: &Scene, theme: &Theme) -> String {
    let hex = |ink: &Ink| {
        let [r, g, b, a] = ink.color(theme).to_srgba_unmultiplied();
        if a == 0 { "none".to_owned() } else if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
    };
    let pts = |pts: &[Pos2]| pts.iter().map(|p| format!("{:.1},{:.1}", p.x, p.y)).collect::<Vec<_>>().join(" ");
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let (w, h) = (scene.size.x.ceil(), scene.size.y.ceil());
    let mut out = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\n<rect width=\"100%\" height=\"100%\" fill=\"{}\"/>\n", hex(&Ink::Bg));
    for item in &scene.items {
        out += &match item {
            Item::Shape { outline, ink, stroke, width, .. } => format!("<polygon points=\"{}\" fill=\"{}\" stroke=\"{}\" stroke-width=\"{width}\"/>\n", pts(outline), hex(ink), hex(stroke)),
            Item::Line { pts: p, ink, width, dash } => format!("<polyline points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"{width}\"{}/>\n", pts(p), hex(ink), if *dash { " stroke-dasharray=\"4 3\"" } else { "" }),
            Item::Text { pos, text, size, ink, bold, align, .. } => {
                let anchor = match align.x() {
                    eframe::egui::Align::Min => "start",
                    eframe::egui::Align::Center => "middle",
                    eframe::egui::Align::Max => "end",
                };
                format!("<text x=\"{:.1}\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"{size:.1}\" text-anchor=\"{anchor}\" dominant-baseline=\"central\" fill=\"{}\"{}>{}</text>\n", pos.x, pos.y, hex(ink), if *bold { " font-weight=\"bold\"" } else { "" }, esc(text))
            }
        };
    }
    out + "</svg>\n"
}

pub fn show(ui: &mut Ui, theme: &Theme, size: f32, text: &str, line: usize) -> Result<Response, String> {
    let key = ui.id().with(("mermaid", line));
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (text, size.to_bits()).hash(&mut h);
    let hash = h.finish();
    let cached = ui.data(|d| d.get_temp::<(u64, Arc<Result<Scene, String>>)>(key)).filter(|c| c.0 == hash).map(|c| c.1);
    let scene = cached.unwrap_or_else(|| {
        let painter = ui.painter().clone();
        let measure = |t: &str, s: f32| painter.layout_no_wrap(t.to_owned(), FontId::proportional(s), Color32::WHITE).size();
        let scene = Arc::new(render(text, size, &measure).map_err(|f| f.note(line)));
        ui.data_mut(|d| d.insert_temp(key, (hash, scene.clone())));
        scene
    });
    let scene = match &*scene {
        Ok(scene) => scene,
        Err(note) => return Err(note.clone()),
    };
    let width = ui.available_width().max(1.0);
    let k = (width / scene.size.x).min(1.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, scene.size.y * k), Sense::click());
    if ui.is_rect_visible(rect) {
        paint(ui.painter(), theme, scene, pos2(rect.center().x - scene.size.x * k / 2.0, rect.top()), k);
    }
    resp.context_menu(|ui| {
        if ui::menu_item(ui, "Copy Source").clicked() {
            ui.ctx().copy_text(text.trim_end().to_owned());
            ui.close();
        }
        if ui::menu_item(ui, "Copy as SVG").clicked() {
            ui.ctx().copy_text(svg(scene, theme));
            ui.close();
        }
        if ui::menu_item(ui, "Save as SVG...").clicked() {
            ui.close();
            if let Some(path) = rfd::FileDialog::new().add_filter("SVG", &["svg"]).set_file_name("diagram.svg").save_file() {
                let _ = std::fs::write(path, svg(scene, theme));
            }
        }
    });
    Ok(resp)
}

#[cfg(test)]
#[path = "mermaid_tests.rs"]
mod tests;
