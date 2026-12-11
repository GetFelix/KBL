//! The call-graph file check and the analysis behind `code_analysis_read`:
//! a forged or oversized file is refused whole, and the same file and links
//! always give the same record.

use serde_json::{Value, json};

use super::*;

const C1: &str = "1111111111111111111111111111111111111111";
const C2: &str = "2222222222222222222222222222222222222222";

fn node(symbol: &str, line: u32) -> Node {
    Node {
        symbol: symbol.into(),
        file: "src/lib.rs".into(),
        line,
    }
}

fn graph(symbols: &[&str], edges: &[(u32, u32)]) -> CallGraph {
    let nodes = symbols
        .iter()
        .enumerate()
        .map(|(i, s)| node(s, i as u32 + 1))
        .collect();
    CallGraph::new(C1.into(), nodes, edges.to_vec()).unwrap()
}

fn file(v: Value) -> Vec<u8> {
    serde_json::to_vec(&v).unwrap()
}

fn good() -> Value {
    json!({
        "format": FORMAT_NAME,
        "commit": C1,
        "nodes": [
            {"symbol": "a", "file": "src/a.rs", "line": 1},
            {"symbol": "b", "file": "src/b.rs", "line": 2}
        ],
        "edges": [[1, 0]]
    })
}

fn links(pairs: &[(&str, &str)]) -> CodeLinks {
    let mut links: Vec<CodeLink> = pairs
        .iter()
        .map(|(i, s)| CodeLink {
            item: ItemId::new(*i).unwrap(),
            symbol: (*s).into(),
        })
        .collect();
    links.sort();
    CodeLinks {
        feature: ItemId::new("f1").unwrap(),
        repo: "GetFelix/felix".into(),
        links_version: 7,
        links,
    }
}

/// Item pairs as text.
type Pairs = Vec<(String, String)>;

fn pairs(r: &WorkRecord) -> (Pairs, Pairs) {
    let WorkRecord::CodeAnalysisRead {
        edges, overlaps, ..
    } = r
    else {
        panic!("not an analysis: {r:?}")
    };
    (
        edges
            .iter()
            .map(|e| (e.item.to_string(), e.on.to_string()))
            .collect(),
        overlaps
            .iter()
            .map(|o| (o.a.to_string(), o.b.to_string()))
            .collect(),
    )
}

fn p(a: &str, b: &str) -> (String, String) {
    (a.into(), b.into())
}

#[test]
fn a_good_file_parses_and_writes_back_the_same_canonical_bytes() {
    let g = parse(&file(good()), Some(C1)).unwrap();
    assert_eq!(g.nodes.len(), 2);
    assert_eq!(g.find("b"), Some(1));
    assert_eq!(g.find("c"), None);
    let canon = g.to_json();
    assert_eq!(parse(&canon, None).unwrap().to_json(), canon);
    // Node order in the file does not change the canonical bytes.
    let shuffled = json!({
        "format": FORMAT_NAME,
        "commit": C1,
        "nodes": [
            {"symbol": "b", "file": "src/b.rs", "line": 2},
            {"symbol": "a", "file": "src/a.rs", "line": 1}
        ],
        "edges": [[0, 1]]
    });
    assert_eq!(parse(&file(shuffled), None).unwrap().to_json(), canon);
    assert_eq!(index_path(C1), format!("index/{C1}.json"));
}

#[test]
fn a_forged_file_is_refused_with_the_code_that_says_why() {
    let with = |f: &dyn Fn(&mut Value)| {
        let mut v = good();
        f(&mut v);
        match parse(&file(v.clone()), Some(C1)) {
            Ok(_) => panic!("accepted {v}"),
            Err(code) => code,
        }
    };
    assert_eq!(parse(b"\xff\xfe", None).unwrap_err(), IndexCode::NotText);
    assert_eq!(parse(b"{", None).unwrap_err(), IndexCode::BadSyntax);
    assert_eq!(parse(b"[]", None).unwrap_err(), IndexCode::BadSyntax);
    assert_eq!(
        with(&|v| v["extra"] = json!(1)),
        IndexCode::BadSyntax,
        "an unknown field"
    );
    assert_eq!(
        with(&|v| v["nodes"][0]["extra"] = json!(1)),
        IndexCode::BadSyntax
    );
    assert_eq!(
        with(&|v| v["edges"][0] = json!([-1, 0])),
        IndexCode::BadSyntax
    );
    assert_eq!(
        with(&|v| v["format"] = json!("kbl-callgraph/2")),
        IndexCode::BadFormat
    );
    assert_eq!(with(&|v| v["commit"] = json!("main")), IndexCode::BadFormat);
    assert_eq!(
        with(&|v| v["commit"] = json!("A".repeat(40))),
        IndexCode::BadFormat
    );
    assert_eq!(with(&|v| v["commit"] = json!(C2)), IndexCode::WrongCommit);
    assert_eq!(
        with(&|v| v["nodes"][0]["symbol"] = json!("")),
        IndexCode::BadNode
    );
    assert_eq!(
        with(&|v| v["nodes"][0]["symbol"] = json!("a\nb")),
        IndexCode::BadNode
    );
    assert_eq!(
        with(&|v| v["nodes"][0]["symbol"] = json!("s".repeat(MAX_SYMBOL + 1))),
        IndexCode::SymbolTooLong
    );
    for path in [
        "",
        "/etc/passwd",
        "../x.rs",
        "src//a.rs",
        "src\\a.rs",
        "./a.rs",
    ] {
        assert_eq!(
            with(&|v| v["nodes"][0]["file"] = json!(path)),
            IndexCode::BadNode,
            "{path:?}"
        );
    }
    assert_eq!(
        with(&|v| v["nodes"][0]["line"] = json!(0)),
        IndexCode::BadNode
    );
    assert_eq!(
        with(&|v| v["nodes"][1]["symbol"] = json!("a")),
        IndexCode::DuplicateNode
    );
    assert_eq!(
        with(&|v| v["edges"][0] = json!([1, 2])),
        IndexCode::DanglingEdge
    );
    assert_eq!(
        with(&|v| v["edges"] = json!([[1, 0], [1, 0]])),
        IndexCode::DuplicateEdge
    );
}

#[test]
fn an_oversized_file_is_refused_before_it_is_read_and_counts_are_capped() {
    let big = vec![b' '; MAX_INDEX_BYTES + 1];
    assert_eq!(parse(&big, None).unwrap_err(), IndexCode::TooLarge);
    // A file at the byte limit is read: here as bad syntax, not too large.
    let at = vec![b' '; MAX_INDEX_BYTES];
    assert_eq!(parse(&at, None).unwrap_err(), IndexCode::BadSyntax);
    // Counts over the caps, built directly so the test stays small.
    let nodes = (0..=MAX_NODES).map(|i| node(&format!("n{i}"), 1)).collect();
    assert_eq!(
        CallGraph::new(C1.into(), nodes, vec![]).unwrap_err(),
        IndexCode::TooManyNodes
    );
    let edges = vec![(0, 0); MAX_EDGES + 1];
    assert_eq!(
        CallGraph::new(C1.into(), vec![node("a", 1)], edges).unwrap_err(),
        IndexCode::TooManyEdges
    );
    // Every code has a name the record and the page use.
    let json = serde_json::to_value(IndexCode::DanglingEdge).unwrap();
    assert_eq!(json, IndexCode::DanglingEdge.as_str());
}

#[test]
fn search_is_by_prefix_in_symbol_order_and_bounded() {
    let mut symbols: Vec<String> = (0..80)
        .map(|i| format!("felix::orders::f{i:02}()."))
        .collect();
    symbols.push("felix::users::get().".into());
    symbols.push("felix::orders".into());
    let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
    let g = graph(&refs, &[]);
    let hits = g.search("felix::orders::", 1000);
    assert_eq!(hits.len(), MAX_SEARCH);
    assert_eq!(hits[0].symbol, "felix::orders::f00().");
    assert!(hits.windows(2).all(|w| w[0].symbol < w[1].symbol));
    assert_eq!(g.search("felix::users", 10).len(), 1);
    assert_eq!(g.search("felix::orders::f7", 3).len(), 3);
    assert!(g.search("zzz", 10).is_empty());
    // A person's short name finds a SCIP symbol, in symbol order with the
    // whole-symbol matches.
    let g = graph(
        &[
            "rust-analyzer cargo felix 0.4.0 orders/retain().",
            "rust-analyzer cargo felix 0.4.0 orders/purge().",
            "rust-analyzer cargo gate 1.0.0 orders/route().",
            "rust-analyzer cargo felix 0.4.0 users/get().",
        ],
        &[],
    );
    let names = |q: &str| -> Vec<&str> {
        g.search(q, 10)
            .iter()
            .map(|n| symbol_label(&n.symbol))
            .collect()
    };
    assert_eq!(
        names("orders/"),
        ["orders/purge()", "orders/retain()", "orders/route()"]
    );
    assert_eq!(names("orders/re"), ["orders/retain()"]);
    assert_eq!(names("rust-analyzer cargo gate"), ["orders/route()"]);
    assert_eq!(names("users/get()"), ["users/get()"]);
    assert_eq!(g.search("orders/", 2).len(), 2);
}

#[test]
fn a_waiter_s_code_calls_the_prerequisite_s_in_one_or_two_calls() {
    // b -> a; c -> x -> a; d -> y -> z -> a (three calls: no edge).
    let g = graph(
        &["a", "b", "c", "d", "x", "y", "z"],
        &[(1, 0), (2, 4), (4, 0), (3, 5), (5, 6), (6, 0)],
    );
    let l = links(&[("ta", "a"), ("tb", "b"), ("tc", "c"), ("td", "d")]);
    let out = analyse(&g, "ix", &l);
    let (edges, overlaps) = pairs(&out.record);
    assert_eq!(edges, [p("tb", "ta"), p("tc", "ta")]);
    assert!(overlaps.is_empty());
    let paths: Vec<_> = out.slice.paths.iter().map(|c| c.path.join(">")).collect();
    assert_eq!(paths, ["b>a", "c>x>a"]);
    // The record names the slice by the digest of its bytes.
    let WorkRecord::CodeAnalysisRead {
        slice,
        links_version,
        ..
    } = &out.record
    else {
        unreachable!()
    };
    assert_eq!(*slice, ArtifactId::of(&out.slice_bytes).as_str());
    assert_eq!(*links_version, 7);
    assert_eq!(parse_slice(&out.slice_bytes).unwrap(), out.slice);
}

#[test]
fn the_shortest_path_wins_and_ties_go_to_symbol_order() {
    // b calls a directly and through x; c reaches a through y and through x.
    let g = graph(
        &["a", "b", "c", "x", "y"],
        &[(1, 0), (1, 3), (3, 0), (2, 4), (4, 0), (2, 3)],
    );
    let out = analyse(&g, "ix", &links(&[("ta", "a"), ("tb", "b"), ("tc", "c")]));
    let paths: Vec<_> = out.slice.paths.iter().map(|c| c.path.join(">")).collect();
    assert_eq!(paths, ["b>a", "c>x>a"]);
}

#[test]
fn two_items_that_link_one_symbol_overlap_and_get_no_edge() {
    let g = graph(&["a", "b"], &[(1, 0)]);
    // t1 and t2 both link a; t2 also links b, which calls a.
    let out = analyse(
        &g,
        "ix",
        &links(&[("t1", "a"), ("t2", "a"), ("t2", "b"), ("t3", "gone")]),
    );
    let (edges, overlaps) = pairs(&out.record);
    assert!(edges.is_empty(), "{edges:?}");
    assert_eq!(overlaps, [p("t1", "t2")]);
    // A symbol the index does not define is listed, and gives nothing.
    assert_eq!(out.slice.not_in_index.len(), 1);
    assert_eq!(out.slice.not_in_index[0].symbol, "gone");
    // One item linking both ends gives no edge to itself.
    let out = analyse(&g, "ix", &links(&[("t1", "a"), ("t1", "b")]));
    assert_eq!(pairs(&out.record), (vec![], vec![]));
}

#[test]
fn recursion_and_cycles_in_the_graph_give_finite_answers() {
    // a calls itself; a and b call each other.
    let g = graph(&["a", "b"], &[(0, 0), (0, 1), (1, 0)]);
    let out = analyse(&g, "ix", &links(&[("ta", "a"), ("tb", "b")]));
    let (edges, _) = pairs(&out.record);
    // Both ways round: the fold skips the second as a cycle, as it does for docs.
    assert_eq!(edges, [p("ta", "tb"), p("tb", "ta")]);
}

#[test]
fn the_analysis_and_the_slice_are_capped_and_say_what_they_left_out() {
    // One hub item calls 150 items' symbols; 400 more functions hang off it.
    let mut symbols = vec!["hub".to_string()];
    symbols.extend((0..150).map(|i| format!("leaf{i:03}")));
    symbols.extend((0..400).map(|i| format!("more{i:03}")));
    let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
    let mut edges: Vec<(u32, u32)> = (1..=150).map(|i| (0, i)).collect();
    edges.extend((151..551).map(|i| (0, i)));
    let g = graph(&refs, &edges);
    let mut l: Vec<(String, String)> = vec![("hub-item".into(), "hub".into())];
    l.extend((0..150).map(|i| (format!("t{i:03}"), format!("leaf{i:03}"))));
    // Two hundred and one items that link one symbol each, not in the index.
    l.extend((0..201).map(|i| (format!("u{i:03}"), format!("nowhere{i:03}"))));
    // Fifteen items on one symbol: 105 overlap pairs.
    l.extend((0..15).map(|i| (format!("o{i:02}"), "more000".to_string())));
    let refs: Vec<(&str, &str)> = l.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let out = analyse(&g, "ix", &links(&refs));
    let (e, o) = pairs(&out.record);
    assert_eq!(e.len(), MAX_CODE_PAIRS);
    assert_eq!(o.len(), MAX_CODE_PAIRS);
    let s = &out.slice;
    assert_eq!(s.nodes.len(), MAX_SLICE_NODES);
    assert!(s.edges.len() <= MAX_SLICE_EDGES);
    // The hub item waits for 150 leaf items and the 15 items on more000.
    assert_eq!(s.left_out.pairs, 65);
    assert_eq!(s.left_out.overlaps, 5);
    assert_eq!(s.not_in_index.len(), MAX_NOT_IN_INDEX);
    assert_eq!(s.left_out.not_in_index, 1);
    assert!(s.left_out.nodes > 0);
    assert!(out.slice_bytes.len() <= MAX_SLICE_BYTES);
    assert!(parse_slice(&out.slice_bytes).is_some());
}

#[test]
fn the_same_file_and_links_give_the_same_record_and_slice() {
    let g = graph(&["a", "b", "c", "x"], &[(1, 3), (3, 0), (2, 0)]);
    let l = links(&[("ta", "a"), ("tb", "b"), ("tc", "c")]);
    let first = analyse(&g, "ix", &l);
    for _ in 0..3 {
        assert_eq!(analyse(&g, "ix", &l), first);
    }
    // code_edges is parse, then analyse on the file's own digest.
    let bytes = g.to_json();
    let via = code_edges(&bytes, &l).unwrap();
    let WorkRecord::CodeAnalysisRead { index, .. } = &via.record else {
        unreachable!()
    };
    assert_eq!(*index, ArtifactId::of(&bytes).as_str());
    assert_eq!(pairs(&via.record), pairs(&first.record));
    assert_eq!(
        code_edges(b"{}", &l).unwrap_err(),
        IndexCode::BadSyntax,
        "a forged file gives no record"
    );
}

#[test]
fn a_forged_slice_is_refused_when_read_back() {
    let g = graph(&["a", "b"], &[(1, 0)]);
    let out = analyse(&g, "ix", &links(&[("ta", "a"), ("tb", "b")]));
    let mut v: Value = serde_json::from_slice(&out.slice_bytes).unwrap();
    v["edges"] = json!([[0, 9]]);
    assert!(parse_slice(&file(v)).is_none());
    let mut v: Value = serde_json::from_slice(&out.slice_bytes).unwrap();
    v["format"] = json!("other");
    assert!(parse_slice(&file(v)).is_none());
    let mut v: Value = serde_json::from_slice(&out.slice_bytes).unwrap();
    v["script"] = json!("x");
    assert!(parse_slice(&file(v)).is_none());
    assert!(parse_slice(&vec![b' '; MAX_SLICE_BYTES + 1]).is_none());
}

#[test]
fn a_slice_is_placed_callee_first_with_short_labels() {
    let g = graph(
        &["p c felix 1 a().", "p c felix 1 b().", "p c felix 1 c()."],
        &[(2, 1), (1, 0)],
    );
    let out = analyse(
        &g,
        "ix",
        &links(&[("ta", "p c felix 1 a()."), ("tc", "p c felix 1 c().")]),
    );
    let slice = parse_slice(&out.slice_bytes).unwrap();
    let view = slice_view(&slice);
    let at = |label: &str| view.nodes.iter().find(|n| n.label == label).unwrap().col;
    // c calls b calls a: a is called most deeply and sits left.
    assert!(at("a()") < at("b()") && at("b()") < at("c()"));
    assert_eq!(view.edges, slice.edges);
    assert_eq!(view.paths, slice.paths);
    assert_eq!(view.columns, 3);
    assert_eq!(symbol_label("x"), "x");
    assert_eq!(
        symbol_label("rust-analyzer cargo felix 0.4.0 orders/retain()."),
        "orders/retain()"
    );
    assert_eq!(symbol_label("a ."), "a .");
}
