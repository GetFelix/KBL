//! The work map: every open item, in lanes by feature and repo, with the
//! links between them.

use super::*;
use crate::overlap::Overlap;

fn depends(item: &str, on: &str) -> WorkRecord {
    WorkRecord::Linked {
        item: id(item),
        to: id(on),
    }
}

fn feature(l: &mut Log, f: &str, title: &str) {
    l.person(WorkRecord::FeatureCreated {
        item: id(f),
        title: title.into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items: 60,
        max_depth: 4,
    });
}

/// Feature f1 with t1 <- t2 <- t3, feature f2 with u1 waiting on t2, and
/// bug r1 in GetFelix/felix outside any feature.
fn world() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: 30 });
    feature(&mut l, "f1", "Retention windows");
    feature(&mut l, "f2", "Compaction");
    for t in ["t1", "t2", "t3"] {
        l.person(proposed(t, Some("f1"), t, WorkKind::Test));
    }
    l.person(proposed("u1", Some("f2"), "u1", WorkKind::Test));
    l.person(depends("t2", "t1"));
    l.person(depends("t3", "t2"));
    l.person(depends("u1", "t2"));
    l.tracker(imported_in_felix("r1"));
    l.person(accept("r1"));
    l
}

fn node<'a>(m: &'a WorkMap, n: &str) -> &'a MapNode {
    m.nodes.iter().find(|x| x.id.as_str() == n).unwrap()
}

#[test]
fn every_open_item_sits_in_its_features_lane_or_its_repos() {
    let s = fold(&world().0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let m = s.work_map(&[]);
    let lanes: Vec<_> = m
        .lanes
        .iter()
        .map(|l| (l.kind, l.label.as_str(), l.items))
        .collect();
    assert_eq!(
        lanes,
        [
            (LaneKind::Feature, "Retention windows", 3),
            (LaneKind::Feature, "Compaction", 1),
            (LaneKind::Repo, "GetFelix/felix", 1),
        ]
    );
    assert_eq!(m.lanes[0].feature, Some(id("f1")));
    // The features themselves are lanes, not nodes.
    assert!(m.nodes.iter().all(|n| !n.id.as_str().starts_with('f')));
    assert_eq!(node(&m, "u1").lane, 1);
    assert_eq!(node(&m, "r1").lane, 2);
    assert_eq!(m.omitted, 0);
}

#[test]
fn waits_order_the_columns_across_lanes() {
    let m = fold(&world().0).work_map(&[]);
    assert_eq!(node(&m, "t1").col, 0);
    assert_eq!(node(&m, "t2").col, 1);
    assert_eq!(node(&m, "t3").col, 2);
    // u1 is in another lane but waits on t2, so it sits after it.
    assert_eq!(node(&m, "u1").col, 2);
    assert_eq!(node(&m, "r1").col, 0);
    assert_eq!(m.columns, 3);
    let waits: Vec<_> = m
        .links
        .iter()
        .filter(|l| l.kind == LinkKind::Waits)
        .map(|l| (l.from.as_str(), l.to.as_str(), l.held))
        .collect();
    assert_eq!(
        waits,
        [("t1", "t2", true), ("t2", "t3", true), ("t2", "u1", true)]
    );
    assert_eq!(node(&m, "t1").holds, 3);
}

#[test]
fn each_node_sits_in_its_lanes_band_and_no_two_share_a_cell() {
    let mut l = world();
    for t in ["t4", "t5", "t6"] {
        l.person(proposed(t, Some("f1"), t, WorkKind::Test));
    }
    let m = fold(&l.0).work_map(&[]);
    let mut cells = BTreeSet::new();
    for n in &m.nodes {
        let lane = &m.lanes[n.lane as usize];
        assert!(
            n.row >= lane.top && n.row < lane.top + lane.rows,
            "{n:?} in {lane:?}"
        );
        assert!(cells.insert((n.col, n.row)), "two nodes at {n:?}");
    }
    // Four items start f1 (t1, t4, t5, t6), so its band is four rows deep.
    assert_eq!(m.lanes[0].rows, 4);
    assert_eq!(m.lanes[1].top, 4);
    assert_eq!(m.rows, 6);
}

#[test]
fn a_merged_item_leaves_the_map_and_frees_what_waited_on_it() {
    let mut l = world();
    l.person(merged("t1"));
    let m = fold(&l.0).work_map(&[]);
    assert!(m.nodes.iter().all(|n| n.id.as_str() != "t1"));
    assert_eq!(node(&m, "t2").col, 0);
}

#[test]
fn splits_relations_and_shared_files_are_drawn_too() {
    let mut l = world();
    l.person(proposed("t1a", Some("t1"), "t1a", WorkKind::Test));
    l.person(WorkRecord::Related {
        item: id("r1"),
        to: id("t3"),
    });
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let shared = Overlap {
        first: id("r1"),
        then: id("u1"),
        files: vec!["core/src/log.rs".into()],
    };
    let m = s.work_map(&[shared]);
    let other: Vec<_> = m
        .links
        .iter()
        .filter(|l| l.kind != LinkKind::Waits)
        .map(|l| (l.kind, l.from.as_str(), l.to.as_str(), l.files.clone()))
        .collect();
    assert_eq!(
        other,
        [
            (LinkKind::Split, "t1", "t1a", vec![]),
            (
                LinkKind::Shares,
                "r1",
                "u1",
                vec!["core/src/log.rs".to_string()]
            ),
            (LinkKind::Related, "r1", "t3", vec![]),
        ]
    );
    // A split sub-task stays in its feature's lane.
    assert_eq!(node(&m, "t1a").lane, 0);
    // And sits right of the item it was split from.
    assert!(node(&m, "t1a").col > node(&m, "t1").col);
}

#[test]
fn past_the_cap_unlinked_items_are_left_out_first() {
    let mut l = world();
    for n in 0..MAX_MAP_NODES {
        let item = format!("z{n:03}");
        l.tracker(imported_in_felix(&item));
        l.person(accept(&item));
    }
    let m = fold(&l.0).work_map(&[]);
    assert_eq!(m.nodes.len(), MAX_MAP_NODES);
    assert_eq!(m.omitted, 5);
    for linked in ["t1", "t2", "t3", "u1"] {
        assert!(m.nodes.iter().any(|n| n.id.as_str() == linked), "{linked}");
    }
}
