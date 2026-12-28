use super::*;
use eframe::egui;

fn m(t: &str, s: f32) -> Vec2 {
    vec2(t.chars().count() as f32 * s * 0.55, s * 1.2)
}

fn graph(src: &str) -> Graph {
    let (_, lines) = source(src);
    flowchart(lines[0].1, &lines[1..]).unwrap()
}

fn id(g: &Graph, v: usize) -> &str {
    &g.nodes[v].id
}

fn pairs(g: &Graph) -> Vec<(&str, &str)> {
    g.edges.iter().map(|e| (id(g, e.from), id(g, e.to))).collect()
}

#[test]
fn parses_flowchart_shapes_labels_and_comments() {
    let g = graph("flowchart LR\n%% a comment\nA[Rect] --> B(Round)\nC([Stadium]) --- D{Diamond}\nE((Circle)); F[(Db)]\nG[[Sub]] --> H>Flag]\nI{{Hex}} --> J[/Lean/]\nK[\\Back\\] --> L[/Trap\\]\nM[\"Quoted [x] <br> two\"]:::hot\n");
    assert_eq!(g.dir, Dir::LR);
    let form = |name: &str| g.nodes.iter().find(|n| n.id == name).map(|n| (n.form, n.label.as_str())).unwrap();
    assert_eq!(form("A"), (Form::Rect, "Rect"));
    assert_eq!(form("B"), (Form::Round, "Round"));
    assert_eq!(form("C"), (Form::Stadium, "Stadium"));
    assert_eq!(form("D"), (Form::Diamond, "Diamond"));
    assert_eq!(form("E"), (Form::Circle, "Circle"));
    assert_eq!(form("F"), (Form::Cylinder, "Db"));
    assert_eq!(form("G"), (Form::Subroutine, "Sub"));
    assert_eq!(form("H"), (Form::Flag, "Flag"));
    assert_eq!(form("I"), (Form::Hexagon, "Hex"));
    assert_eq!(form("J"), (Form::Lean, "Lean"));
    assert_eq!(form("K"), (Form::LeanLeft, "Back"));
    assert_eq!(form("L"), (Form::Trapezoid, "Trap"));
    assert_eq!(form("M"), (Form::Rect, "Quoted [x] \n two"));
    assert_eq!(g.nodes.iter().find(|n| n.id == "M").unwrap().classes, ["hot"]);
    assert_eq!(g.edges.len(), 5);
}

#[test]
fn parses_links_labels_chains_and_fan_out() {
    let g = graph("graph TD\nA --> B --> C\nA & B --> D & E\nA -->|yes| F\nA -- no --> G\nA -. maybe .-> H\nA == big ==> I\nA --o J\nA --x K\nA <--> L\nA -.-> M\nA ==> N\nA --- O\nA ~~~ P\nA ---> Q\n");
    let e = |to: &str| g.edges.iter().find(|e| id(&g, e.to) == to).unwrap().clone();
    assert_eq!(pairs(&g)[..6], [("A", "B"), ("B", "C"), ("A", "D"), ("A", "E"), ("B", "D"), ("B", "E")]);
    assert_eq!((e("F").label.as_str(), e("F").kind), ("yes", Kind::Solid));
    assert_eq!((e("G").label.as_str(), e("G").tips), ("no", [Tip::None, Tip::Arrow]));
    assert_eq!((e("H").label.as_str(), e("H").kind), ("maybe", Kind::Dotted));
    assert_eq!((e("I").label.as_str(), e("I").kind), ("big", Kind::Thick));
    assert_eq!(e("J").tips, [Tip::None, Tip::Circle]);
    assert_eq!(e("K").tips, [Tip::None, Tip::Cross]);
    assert_eq!(e("L").tips, [Tip::Arrow, Tip::Arrow]);
    assert_eq!((e("M").kind, e("M").tips[1]), (Kind::Dotted, Tip::Arrow));
    assert_eq!(e("N").kind, Kind::Thick);
    assert_eq!(e("O").tips, [Tip::None, Tip::None]);
    assert_eq!(e("P").kind, Kind::Hidden);
    assert_eq!((e("B").len, e("Q").len), (1, 2));
}

#[test]
fn parses_subgraphs_styles_and_skips_clicks() {
    let g = graph("flowchart TB\nclassDef hot fill:#f00,stroke:#0f0,color:white\nsubgraph one [First one]\n  direction LR\n  a1 --> a2\n  subgraph inner\n    b1\n  end\nend\nsubgraph \"Two\"\n  c1\nend\nout --> a1\nout --> one\nclass out hot\nstyle a1 fill:#00f\nlinkStyle 0 stroke:#ff0,stroke-width:3px\nclick a1 \"https://x\"\n");
    assert_eq!(g.dir, Dir::TB);
    assert_eq!(g.clusters.iter().map(|c| (c.id.as_str(), c.title.as_str(), c.parent)).collect::<Vec<_>>(), [("one", "First one", None), ("inner", "inner", Some(0)), ("Two", "Two", None)]);
    let node = |name: &str| g.nodes.iter().find(|n| n.id == name).unwrap();
    assert_eq!((node("a1").cluster, node("b1").cluster, node("c1").cluster, node("out").cluster), (Some(0), Some(1), Some(2), None));
    assert!(g.nodes.iter().all(|n| n.id != "one"));
    assert_eq!(pairs(&g)[2], ("out", "a1"));
    assert_eq!(node("out").look.fill, Some(Color32::from_rgb(255, 0, 0)));
    assert_eq!(node("out").look.color, Some(Color32::WHITE));
    assert_eq!(node("a1").look.fill, Some(Color32::from_rgb(0, 0, 255)));
    assert_eq!((g.edges[0].look.stroke, g.edges[0].look.width), (Some(Color32::from_rgb(255, 255, 0)), Some(3.0)));
}

#[test]
fn skips_front_matter_and_init_and_reports_errors_with_lines() {
    let (title, lines) = source("---\ntitle: Hello\n---\n%%{init: {'theme':'dark'}}%%\ngraph LR\nA-->B\n");
    assert_eq!((title.as_deref(), lines[0]), (Some("Hello"), (4, "graph LR")));
    assert!(render("---\ntitle: Hello\n---\ngraph LR\nA-->B\n", 14.0, &m).unwrap().items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "Hello")));
    assert_eq!(render("graph TD\nA --> B\nA --> [x\n", 14.0, &m).unwrap_err().note(10), "Mermaid syntax error on line 14: expected a node id, found \"[\"");
    assert!(matches!(render("graph TD\nsubgraph a\nA\n", 14.0, &m), Err(Fail::Syntax(2, _))));
    assert!(matches!(render("graph TD\nend\n", 14.0, &m), Err(Fail::Syntax(1, _))));
    assert!(matches!(render("graph TD\nA(open --> B\n", 14.0, &m), Err(Fail::Syntax(1, _))));
    assert!(matches!(render("", 14.0, &m), Err(Fail::Syntax(0, _))));
    assert!(matches!(render("nonsense\n", 14.0, &m), Err(Fail::Syntax(0, _))));
    assert_eq!(render("gantt\ntitle x\n", 14.0, &m).unwrap_err().note(0), "Mermaid: gantt diagrams are not supported in the preview");
    let big: String = (0..600).map(|i| format!("n{i} --> n{}\n", i + 1)).collect();
    assert_eq!(render(&format!("graph TD\n{big}"), 14.0, &m).unwrap_err(), Fail::TooBig(601));
}

fn check_layout(src: &str) -> (Graph, Placement) {
    let g = graph(src);
    let p = place(&g, 14.0, &m);
    for (i, a) in p.rects.iter().enumerate() {
        for b in &p.rects[i + 1..] {
            assert!(!a.shrink(0.5).intersects(b.shrink(0.5)), "{src}: {a:?} overlaps {b:?}");
        }
    }
    for (e, ed) in g.edges.iter().enumerate() {
        let path = &p.paths[e];
        assert!(path.len() >= 2, "{src}: edge {e}");
        assert!(p.rects[ed.from].expand(1.0).contains(path[0]), "{src}: edge {e} starts off its node");
        assert!(p.rects[ed.to].expand(1.0).contains(*path.last().unwrap()), "{src}: edge {e} ends off its node");
        assert!(path.iter().all(|q| q.x.is_finite() && q.y.is_finite()));
    }
    (g, p)
}

#[test]
fn layered_layout_keeps_nodes_apart_and_edges_on_their_nodes() {
    let src = "graph TD\nA[Start] --> B{Choice}\nB -->|yes| C[Do it]\nB -->|no| D[Skip]\nC --> E((End))\nD --> E\nA --> E\nA --> A\nsubgraph s [Group]\nC\nD\nend\n";
    let (g, p) = check_layout(src);
    for e in g.edges.iter().filter(|e| e.from != e.to) {
        assert!(p.rects[e.from].center().y < p.rects[e.to].center().y, "{} -> {}", id(&g, e.from), id(&g, e.to));
    }
    let s = p.clusters[0];
    assert!(s.contains_rect(p.rects[2]) && s.contains_rect(p.rects[3]) && !s.contains(p.rects[0].center()));
    assert!(p.labels.iter().filter(|l| l.is_some()).count() == 2);
    for d in ["LR", "RL", "BT"] {
        let (g, p) = check_layout(&src.replace("TD", d));
        let e = &g.edges[0];
        let (a, b) = (p.rects[e.from].center(), p.rects[e.to].center());
        assert!(match d {
            "LR" => a.x < b.x,
            "RL" => a.x > b.x,
            _ => a.y > b.y,
        });
    }
}

#[test]
fn cycles_and_dense_graphs_lay_out_without_hanging() {
    check_layout("graph LR\nA --> B --> C --> A\nC --> D --> B\nD --> D\n");
    let dense: String = (0..30).flat_map(|i| [format!("n{i} --> n{}\n", (i * 7 + 3) % 30), format!("n{i} --> n{}\n", (i * 11 + 5) % 30)]).collect();
    check_layout(&format!("graph TD\n{dense}"));
    let chain: String = (0..120).map(|i| format!("a{i} --> a{}\n", i + 1)).collect();
    check_layout(&format!("graph TD\n{chain}a120 --> a0\n"));
}

#[test]
fn crossing_reduction_untangles_a_simple_swap() {
    let g = graph("graph TD\nA --> D\nB --> C\nA --> X\nB --> Y\n");
    let p = place(&g, 14.0, &m);
    let x = |name: &str| p.rects[g.nodes.iter().position(|n| n.id == name).unwrap()].center().x;
    assert_eq!(x("A") < x("B"), x("D") < x("C"));
}

#[test]
fn projection_keeps_order_and_spacing() {
    let out = project(&[0.0, 0.0, 0.0], &[10.0, 10.0]);
    assert_eq!(out, [-10.0, 0.0, 10.0]);
    assert_eq!(project(&[0.0, 50.0], &[10.0]), [0.0, 50.0]);
    assert!(project(&[], &[]).is_empty());
}

const SEQ: &str = "sequenceDiagram\nautonumber\nparticipant A as Alice\nactor B as Bob\nA->>+B: Hello\nB-->>-A: Hi\nA-)C: async\nA-xB: lost\nA->A: self\nNote right of B: thinks\nNote over A,C: wide\nloop Every minute\n  A->B: ping\nend\nalt ok\n  B-->A: yes\nelse fail\n  B--xA: no\nend\nopt maybe\nA->>C: x\nend\npar one\nA->>B: a\nand two\nA->>C: b\nend\ncritical c\nA->>B: c\nend\nbreak d\nA->>B: d\nend\nrect rgb(200, 220, 255)\nA->>B: in rect\nend\nactivate C\nactivate C\nC->>A: nested\ndeactivate C\ndeactivate C\n";

const SAMPLES: &[&str] = &["graph LR\nA[Start] -->|go| B{Ok?}\nB -- yes --> C([Done])\nB -.-> D[(Store)]\nsubgraph S [Box]\nC & D\nend\nclassDef x fill:#f9f\nclass A x\n", SEQ, PIE];

const PIE: &str = "pie showData\n    title Pets adopted\n    \"Dogs\" : 386\n    \"Cats\" : 85.5\n    \"Rats\" : 15\n    \"None\" : 0\n";

#[test]
fn parses_pie_charts_and_angles_make_a_full_turn() {
    let (_, lines) = source(PIE);
    let p = pie(lines[0].1, &lines[1..]).unwrap();
    assert!(p.show);
    assert_eq!(p.title.as_deref(), Some("Pets adopted"));
    assert_eq!(p.slices, [("Dogs".to_owned(), 386.0), ("Cats".into(), 85.5), ("Rats".into(), 15.0), ("None".into(), 0.0)]);
    let angles = pie_angles(&p.slices.iter().map(|s| s.1).collect::<Vec<_>>());
    let turn: f32 = angles.iter().map(|a| a.1 - a.0).sum();
    assert!((turn - std::f32::consts::TAU).abs() < 1e-4);
    assert!(angles.windows(2).all(|w| (w[0].1 - w[1].0).abs() < 1e-6));
    assert_eq!(angles[0].0, -std::f32::consts::FRAC_PI_2);
    let scene = render("pie title Key\n\"A\" : 1\n", 14.0, &m).unwrap();
    assert!(scene.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "Key")));
    assert!(scene.items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "100%")));
    assert!(render(PIE, 14.0, &m).unwrap().items.iter().any(|i| matches!(i, Item::Text { text, .. } if text == "Cats [85.5]")));
    for bad in ["pie\n", "pie\n\"a\" : -1\n", "pie\n\"a\" 4\n", "pie\n\"a\" : 0\n"] {
        assert!(matches!(render(bad, 14.0, &m), Err(Fail::Syntax(..))), "{bad}");
    }
}

#[test]
fn parses_sequence_messages_notes_and_blocks() {
    let (_, lines) = source(SEQ);
    let s = sequence(&lines[1..]).unwrap();
    assert!(s.number);
    assert_eq!(s.actors, [("A".to_owned(), "Alice".to_owned(), false), ("B".into(), "Bob".into(), true), ("C".into(), "C".into(), false)]);
    assert_eq!(s.evs[0], Ev::Msg { from: 0, to: 1, text: "Hello".into(), dash: false, tips: [Tip::None, Tip::Arrow], act: [false, true] });
    assert_eq!(s.evs[1], Ev::Msg { from: 1, to: 0, text: "Hi".into(), dash: true, tips: [Tip::None, Tip::Arrow], act: [true, false] });
    assert!(matches!(&s.evs[2], Ev::Msg { to: 2, tips: [Tip::None, Tip::Open], .. }));
    assert!(matches!(&s.evs[3], Ev::Msg { tips: [Tip::None, Tip::Cross], .. }));
    assert!(matches!(&s.evs[4], Ev::Msg { from: 0, to: 0, tips: [Tip::None, Tip::None], .. }));
    assert_eq!(s.evs[5], Ev::Note { side: Side::Right, a: 1, b: 1, text: "thinks".into() });
    assert_eq!(s.evs[6], Ev::Note { side: Side::Over, a: 0, b: 2, text: "wide".into() });
    assert_eq!(s.evs[7], Ev::Open("loop".into(), "Every minute".into(), None));
    assert_eq!(s.evs.iter().filter(|e| **e == Ev::Close).count(), 7);
    assert_eq!(s.evs.iter().filter(|e| matches!(e, Ev::Else(_))).count(), 2);
    assert!(s.evs.contains(&Ev::Open("rect".into(), String::new(), Some(Color32::from_rgb(200, 220, 255)))));
    for bad in ["sequenceDiagram\nloop x\nA->>B: y\n", "sequenceDiagram\nA B\n", "sequenceDiagram\nelse\n", "sequenceDiagram\nend\n", "sequenceDiagram\nNote A: x\n", "sequenceDiagram\n->>B: x\n"] {
        assert!(matches!(render(bad, 14.0, &m), Err(Fail::Syntax(..))), "{bad}");
    }
}

#[test]
fn sequence_rows_run_downward_and_activations_nest() {
    let (_, lines) = source(SEQ);
    let s = sequence(&lines[1..]).unwrap();
    let (_, ys, acts) = draw_sequence(&s, 14.0, &m);
    assert_eq!(ys.len(), s.evs.iter().filter(|e| matches!(e, Ev::Msg { .. })).count());
    assert!(ys.windows(2).all(|w| w[0] < w[1]), "{ys:?}");
    let bob: Vec<Rect> = acts.iter().filter(|a| a.0 == 1).map(|a| a.1).collect();
    assert_eq!(bob.len(), 1);
    assert!(bob[0].top() <= ys[0] && bob[0].bottom() >= ys[1] - 0.5);
    let c: Vec<Rect> = acts.iter().filter(|a| a.0 == 2).map(|a| a.1).collect();
    assert_eq!(c.len(), 2);
    let (inner, outer) = (c[0], c[1]);
    assert!(inner.left() > outer.left() && inner.top() >= outer.top() && inner.bottom() <= outer.bottom());
}

#[test]
fn malformed_input_never_panics() {
    let mut seed = 0x2545_f491u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as usize
    };
    let junk = ['[', ']', '(', ')', '{', '}', '-', '>', '|', '"', '\n', ' ', ':', ';', '&', '%', 'x', 'o', '.', '=', '<', '\u{e9}'];
    for sample in SAMPLES {
        for _ in 0..400 {
            let mut chars: Vec<char> = sample.chars().collect();
            for _ in 0..1 + next() % 4 {
                let at = next() % (chars.len() + 1);
                match next() % 3 {
                    0 if at < chars.len() => _ = chars.remove(at),
                    1 => chars.insert(at, junk[next() % junk.len()]),
                    _ if at < chars.len() => chars[at] = junk[next() % junk.len()],
                    _ => {}
                }
            }
            let text: String = chars.into_iter().collect();
            if let Ok(scene) = render(&text, 14.0, &m) {
                assert!(scene.size.x > 0.0 && scene.size.y > 0.0, "{text}");
            }
        }
    }
}

#[test]
fn paints_each_diagram_type_headless_and_exports_svg() {
    let ctx = egui::Context::default();
    let theme = Theme::dark();
    for sample in SAMPLES {
        let mut sizes = vec![];
        for width in [900.0, 200.0] {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 800.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| sizes.push(show(ui, &theme, 14.0, sample, 3).map(|r| r.rect.size())));
            out.textures_delta.clear();
            assert!(!out.shapes.is_empty());
        }
        let (wide, narrow) = (sizes[0].clone().unwrap(), sizes[1].clone().unwrap());
        assert!(wide.x > 0.0 && wide.y > 0.0 && narrow.y > 0.0 && narrow.y <= wide.y, "{sample}: {wide:?} {narrow:?}");
        let scene = render(sample, 14.0, &m).unwrap();
        let svg = svg(&scene, &theme);
        assert!(svg.starts_with("<svg") && svg.trim_end().ends_with("</svg>") && svg.contains("<text"));
    }
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))), ..Default::default() };
    let mut note = None;
    let _ = ctx.run_ui(input, |ui| note = show(ui, &theme, 14.0, "pie\n\"a\" : x\n", 0).err());
    assert!(note.is_some_and(|n| n.starts_with("Mermaid")));
}

#[test]
fn crossings_match_a_check_of_every_pair() {
    let mut seed = 7usize;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    for links in [0, 1, 2, 9, 60] {
        let mut down = vec![vec![]; 24];
        (0..links).for_each(|_| down[next(12)].push(12 + next(12)));
        let pos: Vec<f32> = (0..24).map(|v| ((v * 7) % 12) as f32).collect();
        let all: Vec<(f32, f32)> = (0..12).flat_map(|a| down[a].iter().map(|&b| (pos[a], pos[b])).collect::<Vec<_>>()).collect();
        let pairs = (0..all.len()).map(|i| all[i + 1..].iter().filter(|e| (all[i].0 - e.0) * (all[i].1 - e.1) < 0.0).count()).sum::<usize>();
        assert_eq!(crossings(&[(0..12).collect(), (12..24).collect()], &down, &pos), pairs);
    }
}

#[test]
fn too_many_links_give_a_note_and_long_links_are_shortened() {
    let list = |p: &str, n: usize| (0..n).map(|i| format!("{p}{i}")).collect::<Vec<_>>().join(" & ");
    let start = std::time::Instant::now();
    let source = format!("graph TD\n{} --> {}\n", list("a", 200), list("b", 200));
    let note = render(&source, 14.0, &m).err().unwrap().note(0);
    assert!(note.contains("40000 links"), "{note}");
    let chain: String = (0..499).map(|i| format!("n{i} --> n{}\n", i + 1)).chain((0..501).map(|i| format!("n{} {}> n{}\n", i % 250, "-".repeat(5000), 499 - i % 249))).collect();
    let took = start.elapsed();
    let drawn = render(&format!("graph TD\n{chain}"), 14.0, &m);
    println!("{took:?} {:?}", start.elapsed());
    assert!(drawn.is_ok());
    assert!(graph(&format!("graph TD\na {}> b\n", "-".repeat(1_000_000))).edges[0].len == MAX_SPAN);
}
