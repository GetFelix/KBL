//! A feature's docs (format 31): links, rels, item links, hand edges, and the
//! edges the fold derives from them, in the design's order, with its skip and caps.

use super::*;
use crate::doc_read::{DocSummary, ReadCode};
use crate::work::{
    DocKind, DocRole, FORMAT_V30, FORMAT_V31, MAX_DERIVED_PER_ITEM, MAX_DISMISSALS, MAX_DOCS,
    MAX_ITEM_DOCS, MAX_RELS, RelKind,
};

fn feature() -> WorkRecord {
    WorkRecord::FeatureCreated {
        item: id("f1"),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items: 120,
        max_depth: 4,
    }
}

/// A feature f1 at format 31 with items t1, t2 and t3 under it.
fn base() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V31 });
    l.person(feature());
    for t in ["t1", "t2", "t3"] {
        l.person(proposed(t, Some("f1"), t, WorkKind::Test));
    }
    l
}

fn doc(a: u32, kind: DocKind, path: &str) -> WorkRecord {
    WorkRecord::DocLinked {
        item: id("f1"),
        a,
        doc_kind: kind,
        repo: "GetFelix/felix".into(),
        path: path.into(),
        title: path.into(),
    }
}

fn rel(l: u32, from: u32, to: u32, rel: RelKind) -> WorkRecord {
    WorkRecord::DocRelAdded {
        item: id("f1"),
        l,
        from,
        to,
        rel,
    }
}

fn links(item: &str, a: u32, role: DocRole) -> WorkRecord {
    WorkRecord::ItemDocLinked {
        item: id(item),
        a,
        role,
        section: None,
    }
}

fn edge(item: &str, on: &str) -> WorkRecord {
    WorkRecord::EdgeAdded {
        item: id(item),
        on: id(on),
        why: "t1 lands first".into(),
    }
}

fn dismiss(item: &str, on: &str) -> WorkRecord {
    WorkRecord::DependencyDismissed {
        item: id(item),
        on: id(on),
    }
}

/// t1 changes doc 1 and t2 reads it, so t2 waits for t1.
fn same_doc() -> Log {
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/orders.yaml"));
    l.person(links("t1", 1, DocRole::Changes));
    l.person(links("t2", 1, DocRole::Reads));
    l
}

/// Links a spec and publishes a commit of it, so the light leaves gray.
fn publish(l: &mut Log) {
    l.person(WorkRecord::SpecLinked {
        item: id("f1"),
        repo: "GetFelix/felix".into(),
        path: "docs/a.md".into(),
    });
    l.person(WorkRecord::SpecPublished {
        item: id("f1"),
        commit: "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3".into(),
        covers: vec![],
        resplit: false,
    });
}

fn rejections(l: &Log) -> Vec<(u64, Reject)> {
    fold(&l.0)
        .rejections
        .iter()
        .map(|r| (r.offset, r.why))
        .collect()
}

fn pairs(s: &State) -> Vec<(String, String)> {
    s.derived_edges
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn docs(s: &State) -> &DocSpace {
    &s.features[&id("f1")].docs
}

#[test]
fn doc_records_need_format_31_and_a_log_that_has_it() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(feature());
    l.person(doc(1, DocKind::Spec, "docs/a.md"));
    assert_eq!(rejections(&l), [(2, Reject::Format)]);
    assert_eq!(doc(1, DocKind::Spec, "docs/a.md").format(), FORMAT_V31);
    assert_eq!(edge("t1", "t2").format(), FORMAT_V31);
    assert_eq!(
        WorkRecord::AnalysisRequested { item: id("f1") }.format(),
        FORMAT_V31
    );
    // After the raise it folds.
    let mut l = base();
    l.person(doc(1, DocKind::Spec, "docs/a.md"));
    assert!(rejections(&l).is_empty());
    // A feature that links no doc writes no `docs` key, so an old state is unchanged.
    let s = fold(&base().0);
    let f = serde_json::to_value(&s.features[&id("f1")]).unwrap();
    assert!(f.get("docs").is_none());
    assert!(
        serde_json::to_value(&s)
            .unwrap()
            .get("derived_edges")
            .is_none()
    );
}

#[test]
fn only_a_person_writes_doc_records() {
    let mut l = base();
    l.agent("w1", doc(1, DocKind::Spec, "docs/a.md"));
    l.tracker(doc(1, DocKind::Spec, "docs/a.md"));
    l.agent("w1", WorkRecord::AnalysisRequested { item: id("f1") });
    l.agent("w1", edge("t2", "t1"));
    let s = fold(&l.0);
    assert!(
        s.rejections
            .iter()
            .all(|r| r.why == Reject::ActorNotAllowed)
    );
    assert_eq!(s.rejections.len(), 4);
    assert!(docs(&s).is_empty() && s.edges.is_empty());
}

#[test]
fn a_doc_path_is_plain_segments_and_numbers_are_never_reused() {
    let mut l = base();
    for bad in [
        "../secret",
        "/etc/passwd",
        "a//b",
        "./a",
        "a/./b",
        "a/..",
        "a\\b",
        "a\nb",
    ] {
        l.person(doc(1, DocKind::Spec, bad));
    }
    let n = l.0.len() as u64;
    assert_eq!(
        rejections(&l),
        (n - 8..n).map(|o| (o, Reject::BadPath)).collect::<Vec<_>>()
    );
    l.person(doc(1, DocKind::Spec, "docs/a.md"));
    // Same file twice, a skipped number and an empty field.
    l.person(doc(2, DocKind::Spec, "docs/a.md"));
    l.person(doc(3, DocKind::Spec, "docs/b.md"));
    l.person(doc(2, DocKind::Spec, ""));
    let s = fold(&l.0);
    let why: Vec<_> = rejections(&l)[8..].iter().map(|r| r.1).collect();
    assert_eq!(
        why,
        [Reject::Duplicate, Reject::BadNumber, Reject::MissingField]
    );
    assert_eq!(docs(&s).docs.len(), 1);
    // Unlinking frees no number.
    l.person(WorkRecord::DocUnlinked {
        item: id("f1"),
        a: 1,
    });
    l.person(doc(1, DocKind::Spec, "docs/a.md"));
    l.person(doc(2, DocKind::Spec, "docs/a.md"));
    let s = fold(&l.0);
    assert_eq!(docs(&s).docs.keys().copied().collect::<Vec<_>>(), [2]);
}

#[test]
fn a_feature_links_at_most_sixty_docs_and_three_hundred_rels() {
    let mut l = base();
    for a in 1..=MAX_DOCS as u32 {
        l.person(doc(a, DocKind::Spec, &format!("docs/{a}.md")));
    }
    let over = l.person(doc(MAX_DOCS as u32 + 1, DocKind::Spec, "docs/over.md"));
    assert_eq!(rejections(&l), [(over, Reject::LimitReached)]);
    // 60 docs make 3540 ordered pairs of two rel kinds; take 300 and one more.
    let mut l = base();
    for a in 1..=MAX_DOCS as u32 {
        l.person(doc(a, DocKind::Spec, &format!("docs/{a}.md")));
    }
    let mut n = 0;
    'outer: for from in 1..=MAX_DOCS as u32 {
        for to in 1..=MAX_DOCS as u32 {
            if from != to {
                n += 1;
                l.person(rel(n, from, to, RelKind::Uses));
                if n as usize == MAX_RELS {
                    break 'outer;
                }
            }
        }
    }
    assert!(rejections(&l).is_empty());
    let over = l.person(rel(MAX_RELS as u32 + 1, 1, 2, RelKind::Covers));
    assert_eq!(rejections(&l), [(over, Reject::LimitReached)]);
}

#[test]
fn rels_name_two_linked_docs_once() {
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/a.yaml"));
    l.person(doc(2, DocKind::Model, "models/m.json"));
    l.person(rel(1, 1, 2, RelKind::Returns));
    l.person(rel(2, 1, 2, RelKind::Returns));
    l.person(rel(2, 1, 1, RelKind::Uses));
    l.person(rel(2, 1, 9, RelKind::Uses));
    l.person(WorkRecord::DocRelRemoved {
        item: id("f1"),
        l: 7,
    });
    let why: Vec<_> = rejections(&l).iter().map(|r| r.1).collect();
    assert_eq!(
        why,
        [
            Reject::Duplicate,
            Reject::NoChange,
            Reject::UnknownDoc,
            Reject::UnknownEntry
        ]
    );
    // Unlinking a doc takes its rels with it.
    l.person(WorkRecord::DocUnlinked {
        item: id("f1"),
        a: 2,
    });
    assert!(docs(&fold(&l.0)).rels.is_empty());
}

#[test]
fn an_item_links_docs_only_under_its_own_feature_and_within_the_caps() {
    let mut l = base();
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
    l.person(doc(1, DocKind::Spec, "docs/a.md"));
    l.person(links("u1", 1, DocRole::Reads));
    l.person(links("f1", 1, DocRole::Reads));
    l.person(links("zz", 1, DocRole::Reads));
    l.person(links("t1", 5, DocRole::Reads));
    l.person(links("t1", 1, DocRole::Reads));
    l.person(links("t1", 1, DocRole::Changes));
    let why: Vec<_> = rejections(&l).iter().map(|r| r.1).collect();
    assert_eq!(
        why,
        [
            // u1 is under f2, whose docs are not f1's.
            Reject::UnknownDoc,
            Reject::FeatureItem,
            Reject::UnknownItem,
            Reject::UnknownDoc,
            Reject::Duplicate
        ]
    );
    // An item links at most ten docs.
    let mut l = base();
    for a in 1..=MAX_ITEM_DOCS as u32 + 1 {
        l.person(doc(a, DocKind::Spec, &format!("docs/{a}.md")));
    }
    for a in 1..=MAX_ITEM_DOCS as u32 {
        l.person(links("t1", a, DocRole::Reads));
    }
    assert!(rejections(&l).is_empty());
    let over = l.person(links("t1", MAX_ITEM_DOCS as u32 + 1, DocRole::Reads));
    assert_eq!(rejections(&l), [(over, Reject::LimitReached)]);
    // A section is a short plain string.
    let mut l = base();
    l.person(doc(1, DocKind::Spec, "docs/a.md"));
    l.person(WorkRecord::ItemDocLinked {
        item: id("t1"),
        a: 1,
        role: DocRole::Reads,
        section: Some("x".repeat(129)),
    });
    assert_eq!(rejections(&l).len(), 1);
}

#[test]
fn an_item_that_reads_a_doc_waits_for_the_item_that_changes_it() {
    let l = same_doc();
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(pairs(&s), [("t2".into(), "t1".into())]);
    assert_eq!(s.stage(&id("t2")), Some(Stage::Blocked));
    assert_eq!(s.stage(&id("t1")), Some(Stage::Ready));
    assert_eq!(s.blockers(&id("t2")), [&id("t1")]);
    assert_eq!(s.holds_up()[&id("t1")], 1);
    // It holds exactly as `depends_on` does: done frees it.
    let mut l = l;
    l.person(WorkRecord::Closed {
        item: id("t1"),
        why: CloseWhy::Merged,
    });
    assert_eq!(fold(&l.0).stage(&id("t2")), Some(Stage::Ready));
}

#[test]
fn two_items_that_change_one_doc_get_an_overlap_and_no_edge() {
    let mut l = same_doc();
    l.person(links("t3", 1, DocRole::Changes));
    let s = fold(&l.0);
    // t3 changes what t1 changes: no edge between them, and t2 waits for both.
    assert_eq!(
        pairs(&s),
        [("t2".into(), "t1".into()), ("t2".into(), "t3".into())]
    );
    let o = &docs(&s).derived.overlaps;
    assert_eq!(o.len(), 1);
    assert_eq!((&o[0].a, &o[0].b, o[0].doc), (&id("t1"), &id("t3"), 1));
}

#[test]
fn one_hop_through_a_rel_orders_the_items_that_use_the_doc() {
    // t1 changes the model, t2 changes the api that returns it.
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/a.yaml"));
    l.person(doc(2, DocKind::Model, "models/m.json"));
    l.person(rel(1, 1, 2, RelKind::Returns));
    l.person(links("t1", 2, DocRole::Changes));
    l.person(links("t2", 1, DocRole::Changes));
    let s = fold(&l.0);
    assert_eq!(pairs(&s), [("t2".into(), "t1".into())]);
    let e = &docs(&s).derived.applied[0];
    assert_eq!(
        e.rule,
        Rule::OneHop {
            changes: 2,
            links: 1,
            rel: 1
        }
    );
    // `covers` runs the other way: the design comes first.
    let mut l = base();
    l.person(doc(1, DocKind::Design, "docs/design.md"));
    l.person(doc(2, DocKind::Component, "docs/component.md"));
    l.person(rel(1, 1, 2, RelKind::Covers));
    l.person(links("t1", 1, DocRole::Changes));
    l.person(links("t2", 2, DocRole::Changes));
    assert_eq!(pairs(&fold(&l.0)), [("t2".into(), "t1".into())]);
    // Only one hop: a doc two rels away gives nothing.
    let mut l = base();
    for (a, p) in [(1, "a.md"), (2, "b.md"), (3, "c.md")] {
        l.person(doc(a, DocKind::Spec, p));
    }
    l.person(rel(1, 1, 2, RelKind::Uses));
    l.person(rel(2, 2, 3, RelKind::Uses));
    l.person(links("t1", 3, DocRole::Changes));
    l.person(links("t2", 1, DocRole::Changes));
    assert!(fold(&l.0).derived_edges.is_empty());
}

#[test]
fn a_derived_edge_that_would_close_a_cycle_is_skipped_and_turns_the_light_red() {
    let mut l = same_doc();
    // t1 already waits for t2 by hand, so t2 waiting for t1 would loop.
    l.person(edge("t1", "t2"));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.derived_edges.is_empty());
    let sk = &docs(&s).derived.skipped;
    assert_eq!(sk.len(), 1);
    assert_eq!((&sk[0].waiter, &sk[0].prerequisite), (&id("t2"), &id("t1")));
    // Held work is never wedged: t1 still waits only for t2.
    assert_eq!(s.stage(&id("t2")), Some(Stage::Ready));
    publish(&mut l);
    for t in ["t1", "t2", "t3"] {
        l.person(WorkRecord::Closed {
            item: id(t),
            why: CloseWhy::Merged,
        });
    }
    let light = fold(&l.0).feature_light(&id("f1")).unwrap();
    // Every item is done, so the skip orders nothing and holds the light at amber or green.
    assert!(light.derived_skipped.is_empty());
    assert_ne!(light.light, Light::Red);
}

#[test]
fn a_skipped_edge_between_open_items_is_red_and_dismissing_it_clears_the_light() {
    let mut l = same_doc();
    l.person(edge("t1", "t2"));
    publish(&mut l);
    let light = fold(&l.0).feature_light(&id("f1")).unwrap();
    assert_eq!(light.light, Light::Red);
    assert_eq!(light.derived_skipped.len(), 1);
    // A person dismisses it, and the light is no longer red for it.
    l.person(dismiss("t2", "t1"));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let light = s.feature_light(&id("f1")).unwrap();
    assert!(light.derived_skipped.is_empty());
    assert_eq!(light.light, Light::Amber);
}

#[test]
fn an_item_waits_for_at_most_twenty_derived_edges_and_the_rest_are_omitted_and_red() {
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/a.yaml"));
    let n = MAX_DERIVED_PER_ITEM + 1;
    for i in 0..n {
        let c = format!("c{i:02}");
        l.person(proposed(&c, Some("f1"), &c, WorkKind::Test));
        l.person(links(&c, 1, DocRole::Changes));
    }
    l.person(links("t1", 1, DocRole::Reads));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.derived_edges.len(), MAX_DERIVED_PER_ITEM);
    let d = &docs(&s).derived;
    // In (waiter, prerequisite) order, so the last one is the one left out.
    assert_eq!(d.omitted.len(), 1);
    assert_eq!(d.omitted[0].prerequisite, id("c20"));
    publish(&mut l);
    let light = fold(&l.0).feature_light(&id("f1")).unwrap();
    assert_eq!(light.light, Light::Red);
    assert_eq!(light.derived_omitted.len(), 1);
}

#[test]
fn a_dismissed_edge_frees_the_item_and_stays_dismissed_until_restored() {
    let mut l = same_doc();
    l.person(dismiss("t2", "t1"));
    let s = fold(&l.0);
    assert!(s.derived_edges.is_empty());
    assert_eq!(s.stage(&id("t2")), Some(Stage::Ready));
    // The reason changes (t3 now changes the doc and t1 stops): still dismissed for t1.
    l.person(WorkRecord::ItemDocUnlinked {
        item: id("t1"),
        a: 1,
    });
    l.person(links("t1", 1, DocRole::Changes));
    assert!(fold(&l.0).derived_edges.is_empty());
    // Twice, an edge nothing derives, and a restore of nothing.
    l.person(dismiss("t2", "t1"));
    l.person(dismiss("t3", "t1"));
    l.person(WorkRecord::DependencyRestored {
        item: id("t3"),
        on: id("t1"),
    });
    let why: Vec<_> = rejections(&l).iter().map(|r| r.1).collect();
    assert_eq!(
        why,
        [Reject::NoChange, Reject::UnknownEntry, Reject::NoChange]
    );
    l.person(WorkRecord::DependencyRestored {
        item: id("t2"),
        on: id("t1"),
    });
    let s = fold(&l.0);
    assert_eq!(pairs(&s), [("t2".into(), "t1".into())]);
    assert_eq!(s.stage(&id("t2")), Some(Stage::Blocked));
}

#[test]
fn at_most_two_hundred_dismissals_are_live() {
    // Fifteen items change one doc and fifteen read it: 225 derived pairs.
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/a.yaml"));
    for i in 0..15 {
        for (p, role) in [("c", DocRole::Changes), ("r", DocRole::Reads)] {
            let n = format!("{p}{i:02}");
            l.person(proposed(&n, Some("f1"), &n, WorkKind::Test));
            l.person(links(&n, 1, role));
        }
    }
    let mut pairs = Vec::new();
    for r in 0..15 {
        for c in 0..15 {
            pairs.push((format!("r{r:02}"), format!("c{c:02}")));
        }
    }
    for (r, c) in &pairs[..MAX_DISMISSALS] {
        l.person(dismiss(r, c));
    }
    assert!(rejections(&l).is_empty(), "{:?}", rejections(&l));
    let (r, c) = &pairs[MAX_DISMISSALS];
    let over = l.person(dismiss(r, c));
    assert_eq!(rejections(&l), [(over, Reject::LimitReached)]);
    // Restoring one makes room.
    let (r0, c0) = &pairs[0];
    l.person(WorkRecord::DependencyRestored {
        item: id(r0),
        on: id(c0),
    });
    l.person(dismiss(r, c));
    assert_eq!(rejections(&l).len(), 1);
}

#[test]
fn a_hand_edge_holds_like_depends_on_and_a_cycle_is_refused_with_nothing_written() {
    let mut l = base();
    l.person(edge("t2", "t1"));
    l.person(edge("t3", "t2"));
    let looped = l.person(edge("t1", "t3"));
    l.person(edge("t2", "t1"));
    l.person(edge("t1", "t1"));
    l.person(edge("t1", "zz"));
    let s = fold(&l.0);
    let why: Vec<_> = rejections(&l).iter().map(|r| (r.0, r.1)).collect();
    assert_eq!(why[0], (looped, Reject::Cycle));
    assert_eq!(why[1].1, Reject::NoChange);
    assert_eq!(why[2].1, Reject::Cycle);
    assert_eq!(why[3].1, Reject::OutsideFeature);
    assert_eq!(s.stage(&id("t3")), Some(Stage::Blocked));
    assert_eq!(docs(&s).hand_edges.len(), 2);
    // The refused one is not in the edges or the notes, and a probe leaves no trace.
    assert!(!s.edges.contains(&(id("t1"), id("t3"))));
    let mut probe = s.clone();
    let rec = WorkLogged::new(1000, key("gabriel"), Actor::Person, edge("t1", "t3"));
    assert_eq!(probe.try_apply(99, &rec), Err(Reject::Cycle));
    assert_eq!(probe, s);
    // Removing one frees the item, and a second removal is refused.
    l.person(WorkRecord::EdgeRemoved {
        item: id("t3"),
        on: id("t2"),
    });
    l.person(WorkRecord::EdgeRemoved {
        item: id("t3"),
        on: id("t2"),
    });
    let s = fold(&l.0);
    assert_eq!(s.stage(&id("t3")), Some(Stage::Ready));
    assert_eq!(rejections(&l).last().unwrap().1, Reject::UnknownEntry);
    assert_eq!(docs(&s).hand_edges.len(), 1);
}

#[test]
fn a_hand_edge_moves_a_derived_edge_it_duplicates_or_contradicts() {
    let mut l = same_doc();
    // The same pair by hand: the derived one gives way.
    l.person(edge("t2", "t1"));
    let s = fold(&l.0);
    assert!(s.derived_edges.is_empty());
    assert!(s.edges.contains(&(id("t2"), id("t1"))));
    // Taking the hand edge away brings the derived one back.
    l.person(WorkRecord::EdgeRemoved {
        item: id("t2"),
        on: id("t1"),
    });
    assert_eq!(pairs(&fold(&l.0)), [("t2".into(), "t1".into())]);
    // A hand edge that closes a loop with a derived one is not refused: the derived one is skipped.
    l.person(edge("t1", "t2"));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.derived_edges.is_empty());
    assert_eq!(docs(&s).derived.skipped.len(), 1);
}

#[test]
fn a_depends_on_link_changes_what_is_derived() {
    let mut l = same_doc();
    // t1 depends on t2 through `linked`: the derived t2 -> t1 would loop.
    l.person(WorkRecord::Linked {
        item: id("t1"),
        to: id("t2"),
    });
    assert!(fold(&l.0).derived_edges.is_empty());
    l.person(WorkRecord::Unlinked {
        item: id("t1"),
        to: id("t2"),
    });
    assert_eq!(pairs(&fold(&l.0)), [("t2".into(), "t1".into())]);
}

#[test]
fn a_dropped_prerequisite_sends_the_waiting_item_to_needs_you_as_depends_on_does() {
    let mut l = same_doc();
    l.person(WorkRecord::Closed {
        item: id("t1"),
        why: CloseWhy::Dismissed,
    });
    let s = fold(&l.0);
    assert_eq!(s.needs_you(&id("t2")), Some(NeedsYou::DependencyDropped));
    // The recorded wait followed the close, as it does for a hard link.
    assert!(s.items[&id("t2")].waiting_since.is_some());
    // A derived edge to a prerequisite already dropped starts the wait when it appears.
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/orders.yaml"));
    l.person(links("t1", 1, DocRole::Changes));
    l.person(WorkRecord::Closed {
        item: id("t1"),
        why: CloseWhy::Dismissed,
    });
    assert!(fold(&l.0).items[&id("t2")].waiting_since.is_none());
    l.person(links("t2", 1, DocRole::Reads));
    let s = fold(&l.0);
    assert_eq!(s.needs_you(&id("t2")), Some(NeedsYou::DependencyDropped));
    assert!(s.items[&id("t2")].waiting_since.is_some());
    // Dismissing it ends the wait.
    l.person(dismiss("t2", "t1"));
    assert!(fold(&l.0).items[&id("t2")].waiting_since.is_none());
}

#[test]
fn derived_edges_wait_without_a_record_of_their_own_so_the_wait_is_kept_in_step() {
    let mut l = same_doc();
    l.person(WorkRecord::Closed {
        item: id("t1"),
        why: CloseWhy::Merged,
    });
    let s = fold(&l.0);
    // Finishing the prerequisite refreshed the waiter's recorded wait, as it does for a hard link.
    assert_eq!(s.stage(&id("t2")), Some(Stage::Ready));
    assert!(s.items[&id("t2")].waiting_since.is_none());
}

#[test]
fn a_closed_feature_refuses_doc_records_and_a_reopen_keeps_them() {
    let mut l = same_doc();
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "done".into(),
    });
    l.person(doc(2, DocKind::Spec, "docs/b.md"));
    l.person(edge("t3", "t1"));
    l.person(dismiss("t2", "t1"));
    l.person(WorkRecord::AnalysisRequested { item: id("f1") });
    let why: Vec<_> = rejections(&l).iter().map(|r| r.1).collect();
    assert_eq!(why, [Reject::FeatureClosed; 4]);
    assert_eq!(pairs(&fold(&l.0)), [("t2".into(), "t1".into())]);
}

#[test]
fn an_analysis_request_is_recorded_on_an_open_feature_only_for_a_feature() {
    let mut l = base();
    l.person(WorkRecord::AnalysisRequested { item: id("f1") });
    l.person(WorkRecord::AnalysisRequested { item: id("t1") });
    let s = fold(&l.0);
    assert_eq!(docs(&s).analysis_requests, 1);
    assert_eq!(docs(&s).last_analysis_request, Some(2 + 3));
    assert_eq!(rejections(&l), [(6, Reject::NotAFeature)]);
}

#[test]
fn a_doc_whose_newest_read_failed_turns_the_light_red_until_a_good_read_follows() {
    let mut l = same_doc();
    publish(&mut l);
    let mut s = fold(&l.0);
    assert_eq!(s.feature_light(&id("f1")).unwrap().light, Light::Amber);
    // The light reads what a `doc_read` leaves; `doc_read` itself is tested below.
    let d = s
        .features
        .get_mut(&id("f1"))
        .unwrap()
        .docs
        .docs
        .get_mut(&1)
        .unwrap();
    d.read_ok_at = Some(10);
    d.read_error = Some(crate::work_fold::DocReadError {
        code: "bad_syntax".into(),
        at: 20,
        commit: None,
    });
    let light = s.feature_light(&id("f1")).unwrap();
    assert_eq!(light.light, Light::Red);
    assert_eq!(light.doc_errors[0].code, "bad_syntax");
    // An error older than the last good read says nothing.
    let d = s
        .features
        .get_mut(&id("f1"))
        .unwrap()
        .docs
        .docs
        .get_mut(&1)
        .unwrap();
    d.read_ok_at = Some(30);
    assert_eq!(s.feature_light(&id("f1")).unwrap().light, Light::Amber);
}

#[test]
fn a_replay_derives_the_same_edges_in_the_same_order_however_it_is_cut() {
    let mut l = same_doc();
    l.person(links("t3", 1, DocRole::Reads));
    l.person(edge("t3", "t2"));
    l.person(dismiss("t3", "t1"));
    let whole = fold(&l.0);
    let again = fold(&l.0);
    assert_eq!(whole, again);
    assert_eq!(
        serde_json::to_string(&whole).unwrap(),
        serde_json::to_string(&again).unwrap()
    );
    // One record at a time through `apply` and through a probe's `try_apply` agree.
    let mut a = State::default();
    let mut b = State::default();
    for (o, r) in &l.0 {
        a.apply(*o, r);
        let _ = b.try_apply(*o, r);
    }
    assert_eq!(a.derived_edges, whole.derived_edges);
    assert_eq!(b.derived_edges, whole.derived_edges);
    // A stored state read back is the state: the derived edges are in it.
    let json = serde_json::to_string(&whole).unwrap();
    let back: State = serde_json::from_str(&json).unwrap();
    assert_eq!(back.derived_edges, whole.derived_edges);
    assert_eq!(docs(&back), docs(&whole));
}

#[test]
fn the_graph_draws_derived_edges_with_their_reason_and_lists_what_it_left_out() {
    let mut l = same_doc();
    l.person(links("t3", 1, DocRole::Changes));
    l.person(edge("t3", "t1"));
    let s = fold(&l.0);
    let g = s.feature_graph(&id("f1")).unwrap();
    let kinds: Vec<_> = g
        .edges
        .iter()
        .map(|e| {
            (
                e.prerequisite.as_str().to_owned(),
                e.dependent.as_str().to_owned(),
                match &e.kind {
                    EdgeKind::Hard { added } => format!("hard {}", added.is_some()),
                    EdgeKind::Derived { reason } => format!("derived {reason}"),
                },
                e.held,
            )
        })
        .collect();
    assert_eq!(kinds[0].2, "hard true");
    assert_eq!(
        kinds[1].2,
        "derived t1 changes api/orders.yaml, which t2 reads"
    );
    assert!(kinds.iter().all(|k| k.3));
    assert_eq!(g.overlaps.len(), 1);
}

#[test]
fn a_ruling_proposal_may_name_the_section_it_is_about() {
    let mut l = base();
    let with = |section: Option<&str>| WorkRecord::RulingProposed {
        edges: Vec::new(),
        item: id("f1"),
        p: 1,
        title: "T".into(),
        text: "x".into(),
        source: None,
        section: section.map(Into::into),
    };
    assert_eq!(with(None).format(), FORMAT_V30);
    assert_eq!(with(Some("retention")).format(), FORMAT_V31);
    l.person(with(Some("retention")));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(
        s.features[&id("f1")].proposals[0].section.as_deref(),
        Some("retention")
    );
    // Without a section the record is byte for byte what format 30 wrote.
    assert!(
        !serde_json::to_string(&with(None))
            .unwrap()
            .contains("section")
    );
    // Too long, and empty, are refused and write nothing.
    let mut l = base();
    l.person(with(Some(&"x".repeat(129))));
    l.person(with(Some("")));
    let s = fold(&l.0);
    assert_eq!(s.rejections.len(), 2);
    assert!(s.features[&id("f1")].proposals.is_empty());
}

#[test]
fn a_derived_edge_never_takes_a_claim_already_held() {
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/orders.yaml"));
    l.person(links("t1", 1, DocRole::Changes));
    l.agent("w1", claimed("t2", 1));
    assert!(rejections(&l).is_empty(), "{:?}", rejections(&l));
    // The link lands while w1 holds t2: t2 now waits for t1, but w1 keeps it.
    l.person(links("t2", 1, DocRole::Reads));
    let s = fold(&l.0);
    assert_eq!(pairs(&s), [("t2".into(), "t1".into())]);
    assert!(s.items[&id("t2")].hold.is_some());
    assert_ne!(s.stage(&id("t2")), Some(Stage::Blocked));
    // Nobody else is handed it, and t1 is still free to start.
    assert_eq!(s.stage(&id("t1")), Some(Stage::Ready));
}

fn feature_named(item: &str) -> WorkRecord {
    WorkRecord::FeatureCreated {
        item: id(item),
        title: item.into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items: 60,
        max_depth: 4,
    }
}

fn doc_of(feature: &str, path: &str) -> WorkRecord {
    WorkRecord::DocLinked {
        item: id(feature),
        a: 1,
        doc_kind: DocKind::Api,
        repo: "GetFelix/felix".into(),
        path: path.into(),
        title: path.into(),
    }
}

/// f1 holds x and y, f2 holds p and q. Hard links cross: x waits for p, q for y.
/// f1 would derive y waits for x, and f2 p waits for q: together a loop through both.
/// `f1_first` picks which feature's doc records come first in the log.
fn crossing(f1_first: bool) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V31 });
    l.person(feature());
    l.person(feature_named("f2"));
    for (n, f) in [("x", "f1"), ("y", "f1"), ("p", "f2"), ("q", "f2")] {
        l.person(proposed(n, Some(f), n, WorkKind::Test));
    }
    l.person(WorkRecord::Linked {
        item: id("x"),
        to: id("p"),
    });
    l.person(WorkRecord::Linked {
        item: id("q"),
        to: id("y"),
    });
    let one = |l: &mut Log, f: &str, doc_path: &str, changes: &str, reads: &str| {
        l.person(doc_of(f, doc_path));
        l.person(links(changes, 1, DocRole::Changes));
        l.person(links(reads, 1, DocRole::Reads));
    };
    if f1_first {
        one(&mut l, "f1", "a.yaml", "x", "y");
        one(&mut l, "f2", "b.yaml", "q", "p");
    } else {
        one(&mut l, "f2", "b.yaml", "q", "p");
        one(&mut l, "f1", "a.yaml", "x", "y");
    }
    l
}

#[test]
fn a_loop_through_two_features_hard_links_is_skipped_and_reported() {
    let mut l = crossing(true);
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    // f1 derives first and keeps y waiting for x; f2's p waiting for q would close the loop.
    assert_eq!(pairs(&s), [("y".into(), "x".into())]);
    let skipped = &s.features[&id("f2")].docs.derived.skipped;
    assert_eq!(skipped.len(), 1);
    assert_eq!(
        (&skipped[0].waiter, &skipped[0].prerequisite),
        (&id("p"), &id("q"))
    );
    // Not everything is wedged: q waits for y, y for x, x for p, and p for nobody.
    assert_eq!(s.stage(&id("p")), Some(Stage::Ready));
    // The light says so once the spec is published.
    for f in ["f1", "f2"] {
        l.person(WorkRecord::SpecLinked {
            item: id(f),
            repo: "GetFelix/felix".into(),
            path: "docs/a.md".into(),
        });
        l.person(WorkRecord::SpecPublished {
            item: id(f),
            commit: "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3".into(),
            covers: vec![],
            resplit: false,
        });
    }
    let light = fold(&l.0).feature_light(&id("f2")).unwrap();
    assert_eq!((light.light, light.derived_skipped.len()), (Light::Red, 1));
}

#[test]
fn the_cross_feature_result_does_not_depend_on_the_order_the_docs_were_linked() {
    let a = fold(&crossing(true).0);
    let b = fold(&crossing(false).0);
    assert_eq!(a.derived_edges, b.derived_edges);
    assert_eq!(
        docs_of(&a, "f2").derived.skipped,
        docs_of(&b, "f2").derived.skipped
    );
    // The same log folds to the same state twice, byte for byte.
    let again = fold(&crossing(true).0);
    assert_eq!(
        serde_json::to_string(&a).unwrap(),
        serde_json::to_string(&again).unwrap()
    );
}

fn docs_of<'a>(s: &'a State, f: &str) -> &'a DocSpace {
    &s.features[&id(f)].docs
}

#[test]
fn a_hand_edge_taken_off_by_unlinked_leaves_no_old_author_behind() {
    let mut l = base();
    l.person(edge("t2", "t1"));
    l.person(WorkRecord::Unlinked {
        item: id("t2"),
        to: id("t1"),
    });
    assert!(docs(&fold(&l.0)).hand_edges.is_empty());
    l.agent(
        "w9",
        WorkRecord::Unlinked {
            item: id("t2"),
            to: id("t1"),
        },
    );
    l.person(WorkRecord::Linked {
        item: id("t2"),
        to: id("t1"),
    });
    // A depends_on link is not a hand edge, so the graph shows no author for it.
    let s = fold(&l.0);
    assert!(docs(&s).hand_edges.is_empty());
    let g = s.feature_graph(&id("f1")).unwrap();
    assert!(matches!(g.edges[0].kind, EdgeKind::Hard { added: None }));
    // Added again by hand it is the new author's, and the list does not grow.
    let mut l = base();
    l.person(edge("t2", "t1"));
    l.person(WorkRecord::Unlinked {
        item: id("t2"),
        to: id("t1"),
    });
    l.person(edge("t2", "t1"));
    assert_eq!(docs(&fold(&l.0)).hand_edges.len(), 1);
}

const HEAD: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";

fn read(a: u32, summary: DocSummary) -> WorkRecord {
    WorkRecord::DocRead {
        item: id("f1"),
        a,
        commit: HEAD.into(),
        digest: Some(crate::artifact::ArtifactId::of(b"x").to_string()),
        bytes: 1,
        summary: Some(summary),
        error: None,
    }
}

fn read_failed(a: u32, code: ReadCode) -> WorkRecord {
    WorkRecord::DocRead {
        item: id("f1"),
        a,
        commit: HEAD.into(),
        digest: None,
        bytes: 0,
        summary: None,
        error: Some(code),
    }
}

fn returns(path: &str) -> DocSummary {
    DocSummary {
        ops: vec![crate::doc_read::ApiOp {
            key: "GET /orders".into(),
            accepts: vec![],
            returns: vec![format!("{path}#/$defs/Order")],
        }],
        ..DocSummary::default()
    }
}

#[test]
fn only_ingest_writes_a_doc_read_and_a_person_or_agent_is_refused() {
    let mut l = same_doc();
    let by_person = l.person(read(1, returns("models/m.json")));
    let by_agent = l.agent("bot", read(1, returns("models/m.json")));
    let at = l.tracker(read(1, returns("models/m.json")));
    assert_eq!(
        rejections(&l),
        [
            (by_person, Reject::ActorNotAllowed),
            (by_agent, Reject::ActorNotAllowed)
        ]
    );
    assert_eq!(docs(&fold(&l.0)).docs[&1].read_ok_at, Some(at));
}

#[test]
fn a_doc_read_names_a_linked_doc_at_a_commit_id_within_the_caps() {
    let mut l = same_doc();
    l.tracker(read(9, returns("m.json")));
    let mut branch = read(1, returns("m.json"));
    if let WorkRecord::DocRead { commit, .. } = &mut branch {
        *commit = "refs/pull/7/head".into();
    }
    l.tracker(branch);
    // Both a summary and an error, or neither, say nothing.
    let mut both = read(1, returns("m.json"));
    if let WorkRecord::DocRead { error, .. } = &mut both {
        *error = Some(ReadCode::BadSyntax);
    }
    l.tracker(both);
    let mut neither = read(1, returns("m.json"));
    if let WorkRecord::DocRead { summary, .. } = &mut neither {
        *summary = None;
    }
    l.tracker(neither);
    // A summary of a kind the doc is not, or past a cap, is refused.
    l.tracker(read(
        1,
        DocSummary {
            sections: vec!["a".into()],
            ..DocSummary::default()
        },
    ));
    let mut over = returns("m.json");
    over.ops[0].returns = (0..=crate::doc_read::MAX_OP_REFS)
        .map(|i| format!("m{i}.json"))
        .collect();
    l.tracker(read(1, over));
    let mut big = read(1, returns("m.json"));
    if let WorkRecord::DocRead { bytes, .. } = &mut big {
        *bytes = crate::doc_read::MAX_DOC_BYTES as u64 + 1;
    }
    l.tracker(big);
    assert_eq!(
        rejections(&l).into_iter().map(|r| r.1).collect::<Vec<_>>(),
        [
            Reject::UnknownDoc,
            Reject::BadSpec,
            Reject::MissingField,
            Reject::MissingField,
            Reject::TooLong,
            Reject::TooLong,
            Reject::TooLong
        ]
    );
    assert!(docs(&fold(&l.0)).docs[&1].read.is_none());
}

#[test]
fn a_newer_read_replaces_the_older_and_an_error_keeps_the_last_good_summary() {
    let mut l = same_doc();
    l.tracker(read(1, returns("models/a.json")));
    let second = l.tracker(read(1, returns("models/b.json")));
    let mut s = fold(&l.0);
    let d = &docs(&s).docs[&1];
    assert_eq!(
        d.read.as_ref().unwrap().summary.ops[0].returns,
        ["models/b.json#/$defs/Order"]
    );
    assert_eq!(d.read_ok_at, Some(second));
    // The same read again is no change.
    l.tracker(read(1, returns("models/b.json")));
    assert_eq!(rejections(&l), [(l.0.len() as u64 - 1, Reject::NoChange)]);
    // A failed read leaves the good summary in force, and the light red.
    publish(&mut l);
    let bad = l.tracker(read_failed(1, ReadCode::BadSyntax));
    s = fold(&l.0);
    let d = &docs(&s).docs[&1];
    assert!(d.read.is_some());
    assert_eq!(d.read_error.as_ref().unwrap().at, bad);
    assert_eq!(s.feature_light(&id("f1")).unwrap().light, Light::Red);
    // The same failure again changes nothing; a good read clears the light.
    l.tracker(read_failed(1, ReadCode::BadSyntax));
    l.tracker(read(1, returns("models/b.json")));
    s = fold(&l.0);
    assert_eq!(s.feature_light(&id("f1")).unwrap().light, Light::Amber);
}

#[test]
fn a_file_that_is_gone_takes_its_summary_and_the_rels_from_it_away() {
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/a.yaml"));
    l.person(doc(2, DocKind::Model, "models/m.json"));
    l.person(links("t1", 2, DocRole::Changes));
    l.person(links("t2", 1, DocRole::Changes));
    l.tracker(read(1, returns("models/m.json")));
    let s = fold(&l.0);
    assert_eq!(pairs(&s), [("t2".into(), "t1".into())]);
    l.tracker(read_failed(1, ReadCode::NotFound));
    let s = fold(&l.0);
    assert!(s.derived_edges.is_empty());
    assert!(docs(&s).docs[&1].read.is_none());
}

#[test]
fn rels_derive_from_summaries_and_order_work_like_a_rel_a_person_added() {
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/a.yaml"));
    l.person(doc(2, DocKind::Model, "models/m.json"));
    l.person(doc(3, DocKind::Model, "models/n.json"));
    l.person(links("t1", 2, DocRole::Changes));
    l.person(links("t2", 1, DocRole::Changes));
    assert!(fold(&l.0).derived_edges.is_empty());
    l.tracker(read(1, returns("models/m.json")));
    let s = fold(&l.0);
    assert_eq!(pairs(&s), [("t2".into(), "t1".into())]);
    assert_eq!(
        docs(&s).derived.applied[0].rule,
        Rule::OneHopRead {
            changes: 2,
            links: 1,
            rel: RelKind::Returns
        }
    );
    assert_eq!(
        docs(&s).derived_rels().into_iter().collect::<Vec<_>>(),
        [DerivedRel {
            from: 1,
            to: 2,
            rel: RelKind::Returns
        }]
    );
    // A model reference gives `references`, and a file no doc is is listed, not linked.
    let model = DocSummary {
        defs: vec!["N".into()],
        refs: vec![crate::doc_read::ModelRef {
            from: "/properties/m".into(),
            to: "models/unknown.json".into(),
        }],
        ..DocSummary::default()
    };
    l.tracker(read(3, model));
    let s = fold(&l.0);
    assert_eq!(
        docs(&s).unlinked_refs(),
        [UnlinkedRef {
            doc: 3,
            path: "models/unknown.json".into()
        }]
    );
    // Unlinking the target drops the rel and the edge with it.
    l.person(WorkRecord::DocUnlinked {
        item: id("f1"),
        a: 2,
    });
    assert!(fold(&l.0).derived_edges.is_empty());
}

#[test]
fn a_replay_of_reads_gives_the_same_state_however_it_is_cut() {
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/a.yaml"));
    l.person(doc(2, DocKind::Model, "models/m.json"));
    l.person(links("t1", 2, DocRole::Changes));
    l.person(links("t2", 1, DocRole::Changes));
    l.tracker(read(1, returns("models/m.json")));
    l.tracker(read_failed(2, ReadCode::TooDeep));
    let whole = fold(&l.0);
    let mut one_by_one = State::default();
    for (o, r) in &l.0 {
        one_by_one.apply(*o, r);
    }
    assert_eq!(whole, one_by_one);
    // A stored state read back keeps what the reads left.
    let back: State = serde_json::from_str(&serde_json::to_string(&whole).unwrap()).unwrap();
    assert_eq!(docs(&back), docs(&whole));
    assert!(docs(&back).docs[&1].read.is_some());
}

const BASE: &str = "1111111111111111111111111111111111111111";
const PR: &str = "https://github.com/GetFelix/felix/pull/9";

fn save_of(request: u32, a: u32, mode: crate::work::SaveMode, base: &str) -> WorkRecord {
    WorkRecord::DocSaveRequested {
        item: id("f1"),
        request,
        a,
        base: base.into(),
        digest: crate::artifact::ArtifactId::of(b"text").to_string(),
        mode,
    }
}

fn saved(request: u32, head: &str) -> WorkRecord {
    WorkRecord::DocSaved {
        item: id("f1"),
        request,
        pr: PR.into(),
        head: head.into(),
    }
}

fn save_failed(request: u32, code: crate::work::SaveCode) -> WorkRecord {
    WorkRecord::DocSaveFailed {
        item: id("f1"),
        request,
        code,
        why: "the branch kbl/f1/orders exists".into(),
    }
}

#[test]
fn a_person_asks_to_save_and_only_the_tracker_ends_the_save() {
    use crate::work::{SaveCode, SaveMode};
    let mut l = same_doc();
    let by_agent = l.agent("bot", save_of(1, 1, SaveMode::NewPr, BASE));
    let by_tracker = l.tracker(save_of(1, 1, SaveMode::NewPr, BASE));
    let asked = l.person(save_of(1, 1, SaveMode::NewPr, BASE));
    // A person, an org admin through the records route, or an agent cannot end it.
    let ended_by_person = l.person(saved(1, HEAD));
    let ended_by_agent = l.agent("bot", save_failed(1, SaveCode::Refused));
    let pending = fold(&l.0);
    let save = docs(&pending).docs[&1].save.clone().unwrap();
    assert_eq!(
        (save.request, save.state, save.at, save.by.as_str()),
        (1, SaveState::Pending, asked, "gabriel")
    );
    let done = l.tracker(saved(1, HEAD));
    // At most one end.
    let again = l.tracker(save_failed(1, SaveCode::Expired));
    assert_eq!(
        rejections(&l),
        [
            (by_agent, Reject::ActorNotAllowed),
            (by_tracker, Reject::ActorNotAllowed),
            (ended_by_person, Reject::ActorNotAllowed),
            (ended_by_agent, Reject::ActorNotAllowed),
            (again, Reject::UnknownEntry),
        ]
    );
    let s = fold(&l.0);
    let d = &docs(&s).docs[&1];
    let save = d.save.as_ref().unwrap();
    assert_eq!(save.state, SaveState::Saved);
    assert_eq!((save.ended, save.pr.as_deref()), (Some(done), Some(PR)));
    let pr = d.pr.as_ref().unwrap();
    assert_eq!((pr.head.as_str(), pr.by.as_str()), (HEAD, "gabriel"));
    assert_eq!(docs(&s).saves_issued, 1);
}

#[test]
fn a_save_names_a_linked_doc_in_order_and_one_save_of_a_doc_runs_at_a_time() {
    use crate::work::{SaveCode, SaveMode};
    let mut l = same_doc();
    let unknown = l.person(save_of(1, 9, SaveMode::NewPr, BASE));
    let skipped = l.person(save_of(2, 1, SaveMode::NewPr, BASE));
    let branch = l.person(save_of(1, 1, SaveMode::NewPr, "refs/heads/main"));
    let mut no_digest = save_of(1, 1, SaveMode::NewPr, BASE);
    if let WorkRecord::DocSaveRequested { digest, .. } = &mut no_digest {
        *digest = "sha256 of the text".into();
    }
    let no_digest = l.person(no_digest);
    // An update needs a pull request the doc was saved to.
    let no_pr = l.person(save_of(1, 1, SaveMode::UpdatePr, BASE));
    l.person(save_of(1, 1, SaveMode::NewPr, BASE));
    let busy = l.person(save_of(2, 1, SaveMode::NewPr, BASE));
    // An end names a pending request, an https URL and a commit id.
    let unknown_end = l.tracker(saved(7, HEAD));
    let mut http = saved(1, HEAD);
    if let WorkRecord::DocSaved { pr, .. } = &mut http {
        *pr = "http://github.com/x/pull/1".into();
    }
    let http = l.tracker(http);
    let moved = l.tracker(saved(1, "main"));
    let mut long = save_failed(1, SaveCode::Refused);
    if let WorkRecord::DocSaveFailed { why, .. } = &mut long {
        *why = "x".repeat(crate::work::MAX_SAVE_WHY + 1);
    }
    let long = l.tracker(long);
    l.tracker(save_failed(1, SaveCode::Conflict));
    // Ended, the doc takes the next save, numbered on.
    l.person(save_of(2, 1, SaveMode::NewPr, BASE));
    assert_eq!(
        rejections(&l),
        [
            (unknown, Reject::UnknownDoc),
            (skipped, Reject::BadNumber),
            (branch, Reject::BadSpec),
            (no_digest, Reject::BadSpec),
            (no_pr, Reject::UnknownEntry),
            (busy, Reject::TooManyOpen),
            (unknown_end, Reject::UnknownEntry),
            (http, Reject::BadSpec),
            (moved, Reject::BadSpec),
            (long, Reject::TooLong),
        ]
    );
    let s = fold(&l.0);
    let save = docs(&s).docs[&1].save.as_ref().unwrap();
    assert_eq!((save.request, save.state), (2, SaveState::Pending));
    assert!(docs(&s).docs[&1].pr.is_none());
}

#[test]
fn an_update_follows_a_saved_pull_request_and_a_failure_keeps_it() {
    use crate::work::{SaveCode, SaveMode};
    let mut l = same_doc();
    l.person(save_of(1, 1, SaveMode::NewPr, BASE));
    l.tracker(saved(1, HEAD));
    l.person(save_of(2, 1, SaveMode::UpdatePr, HEAD));
    l.tracker(save_failed(2, SaveCode::Conflict));
    l.person(save_of(3, 1, SaveMode::UpdatePr, HEAD));
    assert!(rejections(&l).is_empty(), "{:?}", rejections(&l));
    let s = fold(&l.0);
    let d = &docs(&s).docs[&1];
    // The failed update leaves the pull request and its head as they were.
    assert_eq!(d.pr.as_ref().map(|p| p.request), Some(1));
    assert_eq!(d.save.as_ref().map(|s| s.mode), Some(SaveMode::UpdatePr));
    // Text never reaches the state: only the digest does.
    let json = serde_json::to_string(&s).unwrap();
    assert!(!json.contains("\"text\""));
}

#[test]
fn a_closed_feature_refuses_a_save_and_still_takes_its_end() {
    use crate::work::SaveMode;
    let mut l = same_doc();
    l.person(save_of(1, 1, SaveMode::NewPr, BASE));
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "done".into(),
    });
    let refused = l.person(save_of(2, 1, SaveMode::NewPr, BASE));
    l.tracker(saved(1, HEAD));
    assert_eq!(rejections(&l), [(refused, Reject::FeatureClosed)]);
    let s = fold(&l.0);
    assert_eq!(
        docs(&s).docs[&1].save.as_ref().map(|s| s.state),
        Some(SaveState::Saved)
    );
}

#[test]
fn save_records_need_format_31() {
    use crate::work::SaveMode;
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(feature());
    let early = l.person(save_of(1, 1, SaveMode::NewPr, BASE));
    assert_eq!(rejections(&l), [(early, Reject::Format)]);
}

#[test]
fn the_preview_of_an_unsaved_api_edit_derives_what_the_fold_does_once_it_is_read() {
    use crate::api_form::{ApiEdit, LinkedDoc, edit, preview};
    use crate::doc_read::summarize;
    use crate::model_form::apply;

    const API: &str = "openapi: 3.1.0\ninfo:\n  title: Orders\n  version: '1'\npaths:\n  /orders:\n    get:\n      responses:\n        '200':\n          description: The orders\n          content:\n            application/json:\n              schema:\n                $ref: ../models/order.json\n";
    let mut l = base();
    l.person(doc(1, DocKind::Api, "api/orders.yaml"));
    l.person(doc(2, DocKind::Model, "models/order.json"));
    l.person(doc(3, DocKind::Model, "models/refund.json"));
    l.person(links("t1", 3, DocRole::Changes));
    l.person(links("t2", 1, DocRole::Changes));
    l.tracker(read(
        1,
        summarize(DocKind::Api, "api/orders.yaml", API.as_bytes()).unwrap(),
    ));
    // The person adds an operation that takes a refund and returns an unlinked file, and does not save.
    let mut text = API.to_owned();
    for e in [
        ApiEdit::AddOperation {
            path: "/refunds".into(),
            method: "post".into(),
        },
        ApiEdit::AddBody {
            at: "/paths/~1refunds/post".into(),
            media: "application/json".into(),
        },
        ApiEdit::Schema {
            pointer: "/paths/~1refunds/post/requestBody/content/application~1json/schema".into(),
            reference: Some("../models/refund.json".into()),
            kind: None,
        },
        ApiEdit::AddContent {
            at: "/paths/~1refunds/post/responses/200".into(),
            media: "application/json".into(),
        },
        ApiEdit::Schema {
            pointer: "/paths/~1refunds/post/responses/200/content/application~1json/schema".into(),
            reference: Some("../models/receipt.json".into()),
            kind: None,
        },
    ] {
        text = apply(&text, &edit("api/orders.yaml", &text, &e).unwrap());
    }
    let s = fold(&l.0);
    let linked: Vec<LinkedDoc> = docs(&s)
        .docs
        .iter()
        .map(|(a, d)| LinkedDoc {
            a: *a,
            repo: d.repo.clone(),
            path: d.path.clone(),
        })
        .collect();
    let shown = preview("api/orders.yaml", &text, 1, "GetFelix/felix", &linked).unwrap();
    // Before the merge the fold still derives from the published text.
    assert_eq!(docs(&s).derived_rels().len(), 1);
    // Merged and read by ingest, the fold derives exactly what the preview showed.
    l.tracker(read(
        1,
        summarize(DocKind::Api, "api/orders.yaml", text.as_bytes()).unwrap(),
    ));
    let s = fold(&l.0);
    let derived: Vec<DerivedRel> = docs(&s).derived_rels().into_iter().collect();
    assert_eq!(shown.rels, derived);
    assert_eq!(
        derived,
        [
            DerivedRel {
                from: 1,
                to: 2,
                rel: RelKind::Returns
            },
            DerivedRel {
                from: 1,
                to: 3,
                rel: RelKind::Accepts
            }
        ]
    );
    let unlinked: Vec<String> = docs(&s)
        .unlinked_refs()
        .into_iter()
        .map(|u| u.path)
        .collect();
    assert_eq!(shown.unlinked, unlinked);
    assert_eq!(unlinked, ["models/receipt.json"]);
    // The new rel orders work: t2 changes the api, which now accepts the refund model t1 changes.
    assert_eq!(pairs(&s), [("t2".into(), "t1".into())]);
}

fn pr_read(pr: &str, phase: crate::work::PrPhase, merged: Option<&str>) -> WorkRecord {
    WorkRecord::DocPrRead {
        item: id("f1"),
        a: 1,
        pr: pr.into(),
        phase,
        merged: merged.map(Into::into),
    }
}

#[test]
fn ingest_reads_the_pull_request_a_doc_was_last_saved_to_and_a_closed_one_takes_no_more_commits() {
    use crate::work::{FORMAT_V42, PrPhase, SaveMode};
    const MERGE: &str = "2222222222222222222222222222222222222222";
    let mut l = same_doc();
    l.person(save_of(1, 1, SaveMode::NewPr, BASE));
    l.tracker(saved(1, HEAD));
    // Below format 42 the read is refused.
    let early = l.tracker(pr_read(PR, PrPhase::Closed, None));
    l.person(WorkRecord::FormatRaised { to: FORMAT_V42 });
    // Only ingest writes it, about the doc's own pull request, with a merge
    // commit only for a merge.
    let by_person = l.person(pr_read(PR, PrPhase::Closed, None));
    let other = l.tracker(pr_read(
        "https://github.com/GetFelix/felix/pull/1",
        PrPhase::Closed,
        None,
    ));
    let bad_merge = l.tracker(pr_read(PR, PrPhase::Merged, Some("main")));
    let closed_merge = l.tracker(pr_read(PR, PrPhase::Closed, Some(MERGE)));
    let open = l.tracker(pr_read(PR, PrPhase::Open, None));
    let same = l.tracker(pr_read(PR, PrPhase::Open, None));
    let pr = docs(&fold(&l.0)).docs[&1].pr.clone().unwrap();
    assert_eq!((pr.phase, pr.phase_at), (Some(PrPhase::Open), Some(open)));
    assert!(pr.open());
    let closed = l.tracker(pr_read(PR, PrPhase::Closed, None));
    // A closed pull request takes no more commits: the next save opens a new one.
    let update = l.person(save_of(2, 1, SaveMode::UpdatePr, HEAD));
    assert_eq!(
        rejections(&l),
        [
            (early, Reject::Format),
            (by_person, Reject::ActorNotAllowed),
            (other, Reject::WrongPr),
            (bad_merge, Reject::BadSpec),
            (closed_merge, Reject::BadSpec),
            (same, Reject::NoChange),
            (update, Reject::UnknownEntry),
        ]
    );
    let pr = docs(&fold(&l.0)).docs[&1].pr.clone().unwrap();
    assert_eq!(
        (pr.phase, pr.phase_at),
        (Some(PrPhase::Closed), Some(closed))
    );
    assert!(!pr.open());
    // A new pull request starts with no phase; its merge names the commit.
    l.person(save_of(2, 1, SaveMode::NewPr, BASE));
    l.tracker(WorkRecord::DocSaved {
        item: id("f1"),
        request: 2,
        pr: "https://github.com/GetFelix/felix/pull/12".into(),
        head: HEAD.into(),
    });
    let pr = docs(&fold(&l.0)).docs[&1].pr.clone().unwrap();
    assert_eq!((pr.phase, pr.merged.as_deref()), (None, None));
    l.tracker(pr_read(
        "https://github.com/GetFelix/felix/pull/12",
        PrPhase::Merged,
        Some(MERGE),
    ));
    let pr = docs(&fold(&l.0)).docs[&1].pr.clone().unwrap();
    assert_eq!(
        (pr.phase, pr.merged.as_deref()),
        (Some(PrPhase::Merged), Some(MERGE))
    );
}
