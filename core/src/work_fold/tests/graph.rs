//! The dependency graph of a feature: its items, the links between them, and
//! which links still hold.

use super::*;

fn depends(item: &str, on: &str) -> WorkRecord {
    WorkRecord::Linked {
        item: id(item),
        to: id(on),
    }
}

/// A feature f1 with t1, t2 and t3 under it, t2 waiting on t1 and t3 on t2.
fn chain() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: 30 });
    l.person(WorkRecord::FeatureCreated {
        item: id("f1"),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items: 60,
        max_depth: 4,
    });
    for t in ["t1", "t2", "t3"] {
        l.person(proposed(t, Some("f1"), t, WorkKind::Test));
    }
    l.person(depends("t2", "t1"));
    l.person(depends("t3", "t2"));
    l
}

#[test]
fn the_graph_holds_the_items_under_the_feature_and_their_links() {
    let l = chain();
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let g = s.feature_graph(&id("f1")).unwrap();
    assert_eq!(g.nodes, [id("t1"), id("t2"), id("t3")]);
    let links: Vec<_> = g
        .edges
        .iter()
        .map(|e| (e.prerequisite.as_str(), e.dependent.as_str(), e.held))
        .collect();
    assert_eq!(links, [("t1", "t2", true), ("t2", "t3", true)]);
    assert!(s.feature_graph(&id("t1")).is_none());
}

#[test]
fn a_finished_prerequisite_no_longer_holds_its_link() {
    let mut l = chain();
    l.person(WorkRecord::Closed {
        item: id("t1"),
        why: CloseWhy::Merged,
    });
    let g = fold(&l.0).feature_graph(&id("f1")).unwrap();
    let held: Vec<_> = g.edges.iter().map(|e| e.held).collect();
    assert_eq!(held, [false, true]);
}

#[test]
fn a_link_out_of_the_feature_is_listed_apart() {
    let mut l = chain();
    l.person(WorkRecord::FeatureCreated {
        item: id("f2"),
        title: "Other".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items: 60,
        max_depth: 4,
    });
    l.person(proposed("u1", Some("f2"), "u1", WorkKind::Test));
    l.person(depends("t3", "u1"));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let g = s.feature_graph(&id("f1")).unwrap();
    assert_eq!(g.outside[&id("t3")], [id("u1")]);
    assert_eq!(g.edges.len(), 2);
}
