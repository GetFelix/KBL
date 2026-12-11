use super::*;
use crate::doc_read::{DocSummary, ReadCode, summarize};
use crate::work::DocKind;

const FLOW: &str = "flowchart LR
  %% kbl A -> docs/orders.openapi.yaml#GET /orders
  %% kbl B -> models/order.json
  A[Place an order] -->|valid| B(Store it)
  B --> C{Paid?}
  C -- yes --> D([Ship])
  C -. no .-> A
";

fn ids(d: &Diagram) -> Vec<&str> {
    d.nodes.iter().map(|n| n.id.as_str()).collect()
}

fn edges(d: &Diagram) -> Vec<(&str, &str, &str)> {
    d.edges
        .iter()
        .map(|e| (e.from.as_str(), e.to.as_str(), e.label.as_str()))
        .collect()
}

#[test]
fn binding_lines_bind_a_step_to_a_doc_and_a_section() {
    let b = bindings(FLOW);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(
        b.nodes,
        [
            FlowNode {
                id: "A".into(),
                doc: "docs/orders.openapi.yaml".into(),
                section: Some("GET /orders".into()),
            },
            FlowNode {
                id: "B".into(),
                doc: "models/order.json".into(),
                section: None,
            },
        ]
    );
    // The summary is the bindings, and nothing of the diagram.
    let s = summarize(DocKind::Flow, "docs/order.mmd", FLOW.as_bytes()).unwrap();
    assert_eq!(s.nodes, b.nodes);
    assert!(s.fits(DocKind::Flow));
    assert!(!s.fits(DocKind::Spec));
    assert_eq!(
        summarize(DocKind::Flow, "a.mmd", b"").unwrap(),
        DocSummary::default()
    );
}

#[test]
fn malformed_binding_lines_bind_nothing_and_are_flagged() {
    let text = "graph TD
%% kbl
%% kbl A docs/a.md
%% kbl Two words -> docs/a.md
%% kbl A -> ../secret.md
%% kbl A -> /etc/passwd
%% kbl A -> docs/./a.md
%% kbl A -> #only-a-section
%% kbls A -> docs/a.md
%% kblA -> docs/a.md
%%{init: {}}%%
%% kbl A -> docs/a.md#
%% kbl A -> docs/b.md
";
    let b = bindings(text);
    // Only the line with an empty section binds; the repeat is flagged and the first counts.
    assert_eq!(
        b.nodes,
        [FlowNode {
            id: "A".into(),
            doc: "docs/a.md".into(),
            section: None,
        }]
    );
    let lines: Vec<usize> = b.problems.iter().map(|p| p.line).collect();
    assert_eq!(lines, [2, 3, 4, 5, 6, 7, 8, 13]);
    assert!(b.problems[6].message.contains("A binding reads"));
    assert!(b.problems[7].message.contains("bound twice"));
    // Over the caps.
    let long = format!(
        "%% kbl {} -> a.md\n%% kbl B -> a.md#{}\n%% kbl C -> {}\n%% kbl D -> a.md#a\tb\n",
        "x".repeat(129),
        "s".repeat(129),
        "p".repeat(257)
    );
    let b = bindings(&long);
    assert!(b.nodes.is_empty());
    assert_eq!(b.problems.len(), 4);
}

#[test]
fn past_two_hundred_bindings_the_rest_are_left_out() {
    let text: String = (0..=MAX_FLOW_NODES)
        .map(|i| format!("%% kbl n{i} -> docs/{i}.md\n"))
        .collect();
    let b = bindings(&text);
    assert_eq!(b.nodes.len(), MAX_FLOW_NODES);
    assert_eq!(b.problems.len(), 1);
    assert_eq!(b.problems[0].line, MAX_FLOW_NODES + 1);
    let s = summarize(DocKind::Flow, "a.mmd", text.as_bytes()).unwrap();
    assert!(s.fits(DocKind::Flow));
    // A summary that did not come from the function cannot pass the caps.
    let mut over = s.clone();
    over.nodes.push(FlowNode {
        id: "extra".into(),
        doc: "a.md".into(),
        section: None,
    });
    assert!(!over.fits(DocKind::Flow));
    let mut twice = s.clone();
    twice.nodes[1].id = twice.nodes[0].id.clone();
    assert!(!twice.fits(DocKind::Flow));
    let mut escape = s;
    escape.nodes[0].doc = "../x.md".into();
    assert!(!escape.fits(DocKind::Flow));
    assert_eq!(
        summarize(DocKind::Flow, "a.mmd", &vec![b'%'; MAX_DOC_BYTES + 1]),
        Err(ReadCode::TooLarge)
    );
    assert_eq!(
        summarize(DocKind::Flow, "a.mmd", b"a\0b"),
        Err(ReadCode::NotText)
    );
}

#[test]
fn a_flowchart_reads_as_nodes_labels_and_edges() {
    let d = diagram(FLOW);
    assert_eq!(d.kind, Kind::Flowchart);
    assert_eq!(d.keyword, "flowchart");
    assert_eq!(d.direction.as_deref(), Some("LR"));
    assert_eq!(ids(&d), ["A", "B", "C", "D"]);
    let labels: Vec<&str> = d.nodes.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(labels, ["Place an order", "Store it", "Paid?", "Ship"]);
    assert_eq!(
        edges(&d),
        [
            ("A", "B", "valid"),
            ("B", "C", ""),
            ("C", "D", "yes"),
            ("C", "A", "no")
        ]
    );
    assert!(d.unsupported.is_empty());
    assert!(d.unread.is_empty(), "{:?}", d.unread);
    let r = read(FLOW);
    assert!(r.problems.is_empty(), "{:?}", r.problems);
    assert_eq!(r.bindings.len(), 2);
}

#[test]
fn shapes_groups_chains_and_subgraphs_read() {
    let text = r#"graph TD;A-->B
  subgraph one [The first part]
    direction LR
    C[["Sub routine"]] & D[(Store)] --> E((Circle)) --- F>Flag]
    G{{Hex}} ==> H[/Para/] -.-> I[\Alt\] ~~~ J(((Double)))
    K@{ shape: rect, label: "New syntax" } --o L --x M <--> N
    O:::hot --> P[`**Markdown**`]:::cold
    P e1@--> Q
  end
  one --> R
  classDef hot fill:#f00
  style A fill:#0f0
  linkStyle 0 stroke:#00f
  S-- text with re-read --> T
"#;
    let d = diagram(text);
    assert!(d.unread.is_empty(), "{:?}", d.unread);
    assert!(d.unsupported.is_empty(), "{:?}", d.unsupported);
    let label = |id: &str| {
        d.nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.label.as_str())
    };
    assert_eq!(label("C"), Some("Sub routine"));
    assert_eq!(label("D"), Some("Store"));
    assert_eq!(label("F"), Some("Flag"));
    assert_eq!(label("H"), Some("Para"));
    assert_eq!(label("I"), Some("Alt"));
    assert_eq!(label("J"), Some("Double"));
    assert_eq!(label("K"), Some("New syntax"));
    assert_eq!(label("P"), Some("**Markdown**"));
    assert_eq!(label("L"), Some("L"));
    // A subgraph's id is a group, not a node, though an edge names it.
    assert_eq!(label("one"), None);
    let e = edges(&d);
    assert!(e.contains(&("C", "E", "")) && e.contains(&("D", "E", "")));
    assert!(e.contains(&("E", "F", "")));
    assert!(e.contains(&("I", "J", "")));
    assert!(
        e.contains(&("K", "L", "")) && e.contains(&("L", "M", "")) && e.contains(&("M", "N", ""))
    );
    assert!(e.contains(&("one", "R", "")));
    assert!(e.contains(&("S", "T", "text with re-read")));
    assert!(e.contains(&("A", "B", "")));
    // `e1@-->` names the edge, and e1 is no node.
    assert!(e.contains(&("P", "Q", "")));
    assert_eq!(label("e1"), None);
}

#[test]
fn the_features_kbl_does_not_run_are_named() {
    let text = "---
title: Orders
config:
  theme: forest
---
%%{init: {\"securityLevel\": \"loose\"}}%%
flowchart TD
  A[<b>bold</b>] --> B
  B -->|<img src=x onerror=alert(1)>| C
  click A \"javascript:alert(1)\"
  click B call evil()
";
    let d = diagram(text);
    let found: Vec<(Feature, usize)> = d.unsupported.iter().map(|u| (u.feature, u.line)).collect();
    assert_eq!(
        found,
        [
            (Feature::Config, 3),
            (Feature::Init, 6),
            (Feature::Html, 8),
            (Feature::Click, 10)
        ]
    );
    // Labels stay the text the file holds.
    assert_eq!(d.nodes[0].label, "<b>bold</b>");
    assert_eq!(d.edges[1].label, "<img src=x onerror=alert(1)>");
    // An entity or a comparison is not a tag.
    assert!(
        diagram("graph TD\n A[a #lt; b] --> B[1 < 2]\n")
            .unsupported
            .is_empty()
    );
    for (text, feature) in [
        ("classDiagram\n  A <|-- B\n", Feature::DiagramType),
        (
            "sequenceDiagram\n  link A: Docs @ https://example.com\n",
            Feature::Link,
        ),
        ("sequenceDiagram\n  A->>B: hi<br/>there\n", Feature::Html),
    ] {
        let d = diagram(text);
        assert_eq!(d.unsupported[0].feature, feature, "{text}");
    }
    assert_eq!(diagram("classDiagram\n A <|-- B\n").kind, Kind::Other);
    assert_eq!(diagram("%% only a comment\n\n").kind, Kind::Empty);
}

#[test]
fn a_sequence_diagram_reads_as_participants_messages_and_notes() {
    let text = "sequenceDiagram
  participant D as Dashboard
  actor P
  participant T@{ \"type\": \"database\" }
  autonumber
  D->>+T: POST docs/save
  T-->>-D: authorize URL
  loop every poll
    P-)T: check
  end
  Note right of T: keeps the text in memory
  Note over D,T: no text on the log
  activate T
  T--xP: done
  create participant G
  T->>G: commit
";
    let d = diagram(text);
    assert_eq!(d.kind, Kind::Sequence);
    assert!(d.unread.is_empty(), "{:?}", d.unread);
    assert_eq!(ids(&d), ["D", "P", "T", "G"]);
    assert_eq!(d.nodes[0].label, "Dashboard");
    assert_eq!(
        edges(&d),
        [
            ("D", "T", "POST docs/save"),
            ("T", "D", "authorize URL"),
            ("P", "T", "check"),
            ("T", "P", "done"),
            ("T", "G", "commit")
        ]
    );
    assert_eq!(d.notes.len(), 2);
    assert_eq!(d.notes[1].over, ["D", "T"]);
    assert_eq!(d.notes[0].text, "keeps the text in memory");
}

#[test]
fn a_line_that_does_not_read_is_listed_and_the_rest_still_read() {
    let d = diagram("graph TD\n  A --> B\n  this is not mermaid\n  B --> C[unclosed\n  C --> D\n");
    assert_eq!(d.unread, [3, 4]);
    assert_eq!(ids(&d), ["A", "B", "C", "D"]);
    let d = diagram("sequenceDiagram\n  A->>B: hi\n  nonsense\n  Note sideways A: x\n");
    assert_eq!(d.unread, [3, 4]);
}

#[test]
fn a_binding_to_a_node_the_diagram_lacks_is_a_problem() {
    let r = read("graph TD\n%% kbl Z -> docs/a.md\n%% kbl A -> docs/a.md\nA --> B\n");
    assert_eq!(r.problems.len(), 1);
    assert_eq!(r.problems[0].line, 2);
    assert!(r.problems[0].message.contains("no node Z"));
    // A diagram KBL does not read whole says nothing about its nodes.
    let r = read("graph TD\n%% kbl Z -> docs/a.md\nclick A foo\n");
    assert!(r.problems.is_empty());
    // Sequence participants are steps too.
    assert!(
        read("sequenceDiagram\n%% kbl A -> a.md\nA->>B: x\n")
            .problems
            .is_empty()
    );
}

#[test]
fn the_reader_is_bounded() {
    let many: String = std::iter::once("graph TD\n".to_owned())
        .chain((0..=MAX_DIAGRAM_NODES).map(|i| format!("n{i} --> n{}\n", i + 1)))
        .collect();
    let d = diagram(&many);
    assert!(d.too_large);
    assert_eq!(d.nodes.len(), MAX_DIAGRAM_NODES);
    let edges: String = std::iter::once("graph TD\n".to_owned())
        .chain((0..=MAX_DIAGRAM_EDGES).map(|_| "A --> B\n".to_owned()))
        .collect();
    let d = diagram(&edges);
    assert!(d.too_large);
    assert_eq!(d.edges.len(), MAX_DIAGRAM_EDGES);
    let big = format!("graph TD\n{}", "A --> B\n".repeat(MAX_DOC_BYTES / 8 + 1));
    let d = diagram(&big);
    assert!(d.too_large && d.nodes.is_empty());
    assert!(read(&big).bindings.is_empty());
    let label = format!("graph TD\nA[{}]\n", "é".repeat(MAX_LABEL));
    let d = diagram(&label);
    assert!(d.nodes[0].label.len() <= MAX_LABEL);
    // Garbage of every kind reads to something bounded, never a panic.
    for t in [
        "graph",
        "graph TD\n-->",
        "graph TD\nA[",
        "graph TD\nA[\"x]",
        "graph TD\nA -- never closed",
        "graph TD\nA -->|never closed",
        "graph TD\nA@{ label: \"x",
        "graph TD\nA & & B",
        "sequenceDiagram\n->>",
        "sequenceDiagram\nNote over : x",
        "sequenceDiagram\ncreate thing",
        "---\nconfig:\n",
        "graph TD\né --> ü\n",
    ] {
        let d = diagram(t);
        assert!(d.nodes.len() <= MAX_DIAGRAM_NODES, "{t}");
    }
}
