use super::*;
use crate::architecture::parse;
use crate::callgraph::Node;

const ARCH: &str = r#"
format: kbl-architecture/1
name: KBL
elements:
  - kind: container
    id: core
    name: kbl-core
    path: core/
    elements:
      - kind: component
        id: work-fold
        name: Work fold
        path: core/src/work_fold.rs
        uses:
          - to: core/graph
        elements:
          - kind: model
            name: State
            elements:
              - kind: method
                name: work_map
      - kind: component
        id: graph
        name: Graph layout
        path: core/src/graph.rs
        elements:
          - kind: function
            name: layout
      - kind: component
        id: overlap
        name: Overlap check
        path: core/src/overlap.rs
        uses:
          - to: core/graph
  - kind: container
    id: wasm
    name: kbl-wasm
    path: wasm/
    uses:
      - to: core
"#;

fn arch() -> Architecture {
    let (a, problems) = parse(&[("kbl.yaml".to_owned(), ARCH.to_owned())]);
    assert_eq!(problems, vec![]);
    a
}

const CORE: &str = "rust-analyzer cargo kbl-core 0.5.0 ";

fn graph(nodes: &[(&str, &str)], edges: &[(u32, u32)]) -> CallGraph {
    let nodes = nodes
        .iter()
        .enumerate()
        .map(|(i, (symbol, file))| Node {
            symbol: format!("{CORE}{symbol}"),
            file: (*file).to_owned(),
            line: i as u32 + 1,
        })
        .collect();
    CallGraph::new("0".repeat(40), nodes, edges.to_vec()).unwrap()
}

#[test]
fn a_call_with_no_link_is_reported_where_the_two_parts_part_ways() {
    let g = graph(
        &[
            (
                "work_fold/work_map/impl#[State]work_map().",
                "core/src/work_fold/work_map.rs",
            ),
            ("graph/layout().", "core/src/graph.rs"),
            ("overlap/overlaps().", "core/src/overlap.rs"),
            ("work_fold/fold().", "core/src/work_fold.rs"),
            ("lib/apply().", "wasm/src/lib.rs"),
            ("graph/tests/uses_overlap().", "core/src/graph.rs"),
        ],
        &[
            // Declared: work-fold uses graph.
            (0, 1),
            // Not declared: work-fold calls overlap, twice over.
            (0, 2),
            (3, 2),
            // Inside one part.
            (0, 3),
            // Declared at the container level.
            (4, 3),
            // A test reaching across parts is not counted.
            (5, 2),
        ],
    );
    let c = arch().calls(&g);
    assert_eq!(c.calls, 6);
    assert_eq!(c.between, 4);
    assert_eq!(
        c.unlinked,
        vec![Unlinked {
            from: "core/work-fold".into(),
            to: "core/overlap".into(),
            calls: 2,
            examples: vec![
                (
                    "work_fold/work_map/impl#[State]work_map()".into(),
                    "overlap/overlaps()".into()
                ),
                ("work_fold/fold()".into(), "overlap/overlaps()".into()),
            ],
        }]
    );
    // overlap → graph is declared, and the graph has code at both ends,
    // but no call backs it.
    assert_eq!(
        c.unbacked,
        vec![Unbacked {
            from: "core/overlap".into(),
            to: "core/graph".into(),
        }]
    );
    assert!(!c.agree());
}

#[test]
fn a_symbol_goes_to_its_declared_element_and_a_module_directory_to_its_module() {
    let a = arch();
    let g = graph(
        &[
            (
                "work_fold/work_map/impl#[State]work_map().",
                "core/src/work_fold/work_map.rs",
            ),
            ("graph/layout().", "core/src/graph.rs"),
        ],
        &[(0, 1)],
    );
    let file = a
        .file_owner("core/src/work_fold/work_map.rs")
        .map(|e| e.id.clone());
    assert_eq!(file.as_deref(), Some("core/work-fold"));
    let sym = a
        .symbol_owner(
            a.file_owner("core/src/work_fold/work_map.rs"),
            "core/src/work_fold/work_map.rs",
            &g.nodes[0].symbol,
        )
        .map(|e| e.id.clone());
    assert_eq!(sym.as_deref(), Some("core/work-fold/State/work_map"));
    let c = a.calls(&g);
    assert!(c.unlinked.is_empty());
    assert!(c.agree());
}

#[test]
fn files_only_a_container_holds_are_listed_and_tests_are_not() {
    let g = graph(
        &[
            ("names/new().", "core/src/names.rs"),
            ("names/check().", "core/src/names.rs"),
            ("round_trip/every().", "core/tests/round_trip.rs"),
            ("x/y().", "docs/x.rs"),
            ("graph/layout().", "core/src/graph.rs"),
        ],
        &[],
    );
    let c = arch().calls(&g);
    assert_eq!(
        c.undescribed,
        vec![
            Undescribed {
                file: "core/src/names.rs".into(),
                held_by: Some("core".into()),
                symbols: 2,
            },
            Undescribed {
                file: "docs/x.rs".into(),
                held_by: None,
                symbols: 1,
            },
        ]
    );
    // No call reaches anything, so no `uses` is judged unbacked except where
    // both ends have code: graph has code, work-fold and overlap have none.
    assert!(c.unbacked.is_empty());
}
