use super::*;
use crate::architecture::parse;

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
  - kind: container
    id: app
    name: kbl-app
    path: app/
"#;

fn arch() -> Architecture {
    let (a, problems) = parse(&[("kbl.yaml".to_owned(), ARCH.to_owned())]);
    assert_eq!(problems, vec![]);
    a
}

fn done(item: &str, paths: &[&str]) -> Done {
    Done {
        item: ItemId::new(item).unwrap(),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        truncated: false,
        code: Vec::new(),
        reverted: false,
        rolled_back: 0,
        rework: 0,
        fix_checks: 0,
        failed_attempts: 0,
        followed_up: false,
    }
}

fn heat<'a>(h: &'a Hotspots, element: &str) -> Option<&'a Heat> {
    h.elements
        .iter()
        .find(|e| e.element == element)
        .map(|e| &e.heat)
}

#[test]
fn a_reverted_root_counts_once_on_its_component_and_everything_above() {
    let mut d = done(
        "w1",
        &["core/src/graph.rs", "core/src/graph.rs", "app/src/main.rs"],
    );
    d.reverted = true;
    let h = arch().hotspots(&[d, done("w2", &["core/src/work_fold.rs"])], 0, 10);
    let graph = heat(&h, "core/graph").unwrap();
    assert_eq!((graph.merged, graph.reverted), (1, 1));
    assert_eq!(graph.examples["reverted"], [ItemId::new("w1").unwrap()]);
    // The container holds both roots; the system and the app hold the one
    // that touched both containers, once each.
    assert_eq!(heat(&h, "core").unwrap().merged, 2);
    assert_eq!(heat(&h, "core").unwrap().reverted, 1);
    assert_eq!(heat(&h, "").unwrap().merged, 2);
    assert_eq!(heat(&h, "app").unwrap().merged, 1);
    assert!(heat(&h, "core/work-fold").unwrap().examples.is_empty());
    // Ordered by element id.
    let ids: Vec<&str> = h.elements.iter().map(|e| e.element.as_str()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted);
}

#[test]
fn path_evidence_stops_at_a_component_and_a_code_link_goes_further() {
    let a = arch();
    let mut d = done("w1", &["core/src/work_fold.rs"]);
    d.code = vec!["State::work_map".into()];
    d.rework = 2;
    let h = a.hotspots(&[d], 0, 10);
    let method = heat(&h, "core/work-fold/State/work_map").unwrap();
    assert_eq!((method.merged, method.rework), (1, 2));
    // The component counts the root once though both put it there.
    assert_eq!(heat(&h, "core/work-fold").unwrap().merged, 1);
    // A path alone never lands on a declared element.
    let h = a.hotspots(&[done("w2", &["core/src/graph.rs"])], 0, 10);
    assert!(heat(&h, "core/graph/layout").is_none());
}

#[test]
fn a_cut_root_lands_on_the_system_and_a_vanished_path_counts_as_moved() {
    let mut cut = done("w1", &["core/src/graph.rs"]);
    cut.truncated = true;
    let h = arch().hotspots(
        &[cut, done("w2", &["gone/src/lib.rs"]), done("w3", &[])],
        0,
        10,
    );
    assert_eq!(heat(&h, "").unwrap().merged, 1);
    assert!(heat(&h, "core").is_none());
    assert_eq!((h.moved, h.unplaced), (1, 1));
    assert_eq!(h.min_sample, MIN_SAMPLE);
}

#[test]
fn examples_stop_at_the_cap() {
    let roots: Vec<Done> = (0..8)
        .map(|n| {
            let mut d = done(&format!("w{n}"), &["core/src/graph.rs"]);
            d.followed_up = true;
            d.failed_attempts = 1;
            d
        })
        .collect();
    let h = arch().hotspots(&roots, 0, 10);
    let g = heat(&h, "core/graph").unwrap();
    assert_eq!((g.merged, g.followups, g.failed_attempts), (8, 8, 8));
    assert_eq!(g.examples["followups"].len(), MAX_HOT_EXAMPLES);
}
