//! Code links, ingest's reads of the call graph and the edges derived from
//! them (format 31, docs/design/spec-editor.md#call-graph): code edges follow
//! the doc edge rules, and a forged or stale analysis holds nothing.

use super::*;
use crate::callgraph::{self, CallGraph, CodeLinks, IndexCode, Node};
use crate::work::{
    CodeEdge, CodeOverlap, DocKind, DocRole, FORMAT_V30, FORMAT_V31, MAX_DERIVED_PER_ITEM,
    MAX_FEATURE_ITEM_CODE, MAX_ITEM_CODE,
};

const REPO: &str = "GetFelix/felix";
const C1: &str = "1111111111111111111111111111111111111111";
const C2: &str = "2222222222222222222222222222222222222222";

fn digest(s: &str) -> String {
    crate::artifact::ArtifactId::of(s.as_bytes())
        .as_str()
        .to_owned()
}

fn feature() -> WorkRecord {
    WorkRecord::FeatureCreated {
        item: id("f1"),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: REPO.into(),
        upstream: None,
        items: 200,
        max_depth: 4,
    }
}

/// Feature f1 at format 31 with t1, t2 and t3 under it.
fn base() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V31 });
    l.person(feature());
    for t in ["t1", "t2", "t3"] {
        l.person(proposed(t, Some("f1"), t, WorkKind::Test));
    }
    l
}

fn link(item: &str, symbol: &str) -> WorkRecord {
    WorkRecord::ItemCodeLinked {
        item: id(item),
        repo: REPO.into(),
        symbol: symbol.into(),
    }
}

fn unlink(item: &str, symbol: &str) -> WorkRecord {
    WorkRecord::ItemCodeUnlinked {
        item: id(item),
        repo: REPO.into(),
        symbol: symbol.into(),
    }
}

fn index(commit: &str, d: &str) -> WorkRecord {
    WorkRecord::CodeIndexRead {
        repo: REPO.into(),
        commit: commit.into(),
        digest: Some(d.into()),
        symbols: 3,
        edges: 2,
        error: None,
    }
}

fn index_error(commit: &str, code: IndexCode) -> WorkRecord {
    WorkRecord::CodeIndexRead {
        repo: REPO.into(),
        commit: commit.into(),
        digest: None,
        symbols: 0,
        edges: 0,
        error: Some(code),
    }
}

fn analysis(
    ix: &str,
    version: u32,
    edges: &[(&str, &str)],
    overlaps: &[(&str, &str)],
) -> WorkRecord {
    WorkRecord::CodeAnalysisRead {
        item: id("f1"),
        repo: REPO.into(),
        index: ix.into(),
        links_version: version,
        edges: edges
            .iter()
            .map(|(i, o)| CodeEdge {
                item: id(i),
                on: id(o),
            })
            .collect(),
        overlaps: overlaps
            .iter()
            .map(|(a, b)| CodeOverlap { a: id(a), b: id(b) })
            .collect(),
        slice: digest("slice"),
    }
}

fn rejections(l: &Log) -> Vec<Reject> {
    fold(&l.0).rejections.iter().map(|r| r.why).collect()
}

fn derived(s: &State) -> &Derived {
    &s.features[&id("f1")].docs.derived
}

/// t1 links `a`, t2 links `b`, the index is read and an analysis says t2
/// waits for t1 (b calls a).
fn calling() -> (Log, String) {
    let mut l = base();
    l.person(link("t1", "a"));
    l.person(link("t2", "b"));
    let ix = digest("index one");
    l.tracker(index(C1, &ix));
    l.tracker(analysis(&ix, 2, &[("t2", "t1")], &[]));
    (l, ix)
}

#[test]
fn the_code_records_need_format_31_and_their_writers() {
    for r in [
        link("t1", "a"),
        unlink("t1", "a"),
        index(C1, &digest("x")),
        analysis(&digest("x"), 1, &[], &[]),
    ] {
        assert_eq!(r.format(), FORMAT_V31, "{}", r.kind());
    }
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(feature());
    l.person(proposed("t1", Some("f1"), "t1", WorkKind::Test));
    l.person(link("t1", "a"));
    assert_eq!(rejections(&l), [Reject::Format]);
    // A person links, ingest reads: neither writes the other's records.
    let mut l = base();
    l.tracker(link("t1", "a"));
    l.agent("w1", link("t1", "a"));
    l.person(link("t1", "a"));
    l.person(index(C1, &digest("x")));
    l.agent("w1", index(C1, &digest("x")));
    l.person(analysis(&digest("x"), 1, &[], &[]));
    assert_eq!(rejections(&l), [Reject::ActorNotAllowed; 5]);
}

#[test]
fn a_code_link_is_bounded_and_each_change_moves_the_links_version() {
    let mut l = base();
    l.person(link("t1", "felix::orders::retain()."));
    l.person(link("t1", "felix::orders::retain()."));
    l.person(link("f1", "a"));
    l.person(link("t1", ""));
    l.person(link("t1", &"x".repeat(crate::work::MAX_SYMBOL + 1)));
    l.person(link("t1", "a\u{0}b"));
    l.person(WorkRecord::ItemCodeLinked {
        item: id("t1"),
        repo: "Get Felix".into(),
        symbol: "a".into(),
    });
    l.person(unlink("t1", "nope"));
    assert_eq!(
        rejections(&l),
        [
            Reject::Duplicate,
            Reject::FeatureItem,
            Reject::MissingField,
            Reject::TooLong,
            Reject::BadPath,
            Reject::BadPath,
            Reject::UnknownEntry,
        ]
    );
    let s = fold(&l.0);
    let d = &s.features[&id("f1")].docs;
    assert_eq!(d.item_code[&id("t1")].len(), 1);
    assert_eq!(d.code_version, 1);
    l.person(unlink("t1", "felix::orders::retain()."));
    let s = fold(&l.0);
    let d = &s.features[&id("f1")].docs;
    assert!(d.item_code.is_empty());
    assert_eq!(d.code_version, 2);
    // Fifty symbols an item, and the next is refused.
    let mut l = base();
    for n in 0..=MAX_ITEM_CODE {
        l.person(link("t1", &format!("s{n}")));
    }
    assert_eq!(rejections(&l), [Reject::LimitReached]);
    const { assert!(MAX_FEATURE_ITEM_CODE >= MAX_ITEM_CODE) };
}

#[test]
fn an_index_read_needs_a_wanted_repo_keeps_the_last_good_one_and_counts_once() {
    let mut l = base();
    // Not the feature's repo, and nobody links code in it.
    let mut other = index(C1, &digest("one"));
    if let WorkRecord::CodeIndexRead { repo, .. } = &mut other {
        *repo = "GetFelix/other".into();
    }
    l.tracker(other);
    l.tracker(index(C1, &digest("one")));
    l.tracker(index(C1, &digest("one")));
    l.tracker(index("main", &digest("one")));
    l.tracker(WorkRecord::CodeIndexRead {
        repo: REPO.into(),
        commit: C1.into(),
        digest: Some("not a digest".into()),
        symbols: 1,
        edges: 1,
        error: None,
    });
    l.tracker(WorkRecord::CodeIndexRead {
        repo: REPO.into(),
        commit: C1.into(),
        digest: Some(digest("big")),
        symbols: callgraph::MAX_NODES as u64 + 1,
        edges: 0,
        error: None,
    });
    l.tracker(index_error(C2, IndexCode::DanglingEdge));
    l.tracker(index_error(C2, IndexCode::DanglingEdge));
    l.tracker(index_error(C1, IndexCode::DanglingEdge));
    assert_eq!(
        rejections(&l),
        [
            Reject::UnknownEntry,
            Reject::NoChange,
            Reject::BadSpec,
            Reject::BadSpec,
            Reject::TooLong,
            Reject::NoChange,
        ]
    );
    let s = fold(&l.0);
    let ix = &s.code_indexes[REPO];
    assert_eq!(ix.error.as_ref().unwrap().commit, C1);
    // A forged file read later leaves the good index in force and says why.
    assert_eq!(ix.digest(), Some(digest("one").as_str()));
    assert!(ix.failing());
    assert_eq!(ix.error.as_ref().unwrap().code, IndexCode::DanglingEdge);
    let json = serde_json::to_value(ix).unwrap();
    assert_eq!(json["error"]["code"], "dangling_edge");
    l.tracker(index(C2, &digest("two")));
    let s = fold(&l.0);
    assert!(!s.code_indexes[REPO].failing());
    // A repo with no index branch is said once, whatever commit the branch moves to.
    l.tracker(index_error(C1, IndexCode::NotFound));
    l.tracker(index_error(C2, IndexCode::NotFound));
    assert_eq!(rejections(&l).last(), Some(&Reject::NoChange));
}

#[test]
fn a_current_analysis_derives_code_edges_that_hold_work_as_doc_edges_do() {
    let (l, _) = calling();
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let d = derived(&s);
    assert_eq!(d.applied.len(), 1);
    assert_eq!(d.applied[0].rule, Rule::Calls);
    assert!(s.derived_edges.contains(&(id("t2"), id("t1"))));
    // t2 is held until t1 is done.
    assert_eq!(s.stage(&id("t2")), Some(Stage::Blocked));
    let g = s.feature_graph(&id("f1")).unwrap();
    let reason = g
        .edges
        .iter()
        .find_map(|e| match &e.kind {
            EdgeKind::Derived { reason } => Some(reason.clone()),
            EdgeKind::Hard { .. } => None,
        })
        .unwrap();
    assert!(reason.contains("call graph"), "{reason}");
    assert_eq!(s.code_current(&id("f1")).len(), 1);
}

#[test]
fn an_analysis_for_older_links_or_another_index_is_refused_and_a_moved_one_holds_nothing() {
    let (mut l, ix) = calling();
    // For links before the last change, or an index the log does not hold.
    l.tracker(analysis(&ix, 1, &[("t2", "t1")], &[]));
    l.tracker(analysis(&digest("other"), 2, &[("t2", "t1")], &[]));
    l.tracker(analysis(&ix, 2, &[("t2", "t1")], &[]));
    assert_eq!(
        rejections(&l),
        [Reject::NotCurrent, Reject::NotCurrent, Reject::NoChange]
    );
    // A link change makes the stored analysis stale: its edge goes until ingest reads again.
    l.person(link("t3", "c"));
    let s = fold(&l.0);
    assert!(s.derived_edges.is_empty());
    assert!(s.code_current(&id("f1")).is_empty());
    assert_eq!(s.stage(&id("t2")), Some(Stage::Ready));
    l.tracker(analysis(&ix, 3, &[("t2", "t1")], &[]));
    assert!(fold(&l.0).derived_edges.contains(&(id("t2"), id("t1"))));
    // A new index does the same.
    l.tracker(index(C2, &digest("index two")));
    let s = fold(&l.0);
    assert!(s.derived_edges.is_empty());
}

#[test]
fn a_forged_analysis_cannot_name_items_outside_the_feature_or_without_code_links() {
    let (mut l, ix) = calling();
    l.person(proposed("f2", None, "f2", WorkKind::Test));
    l.tracker(analysis(&ix, 2, &[("t2", "f2")], &[]));
    l.tracker(analysis(&ix, 2, &[("t3", "t1")], &[]));
    l.tracker(analysis(&ix, 2, &[("t1", "t1")], &[]));
    l.tracker(analysis(&ix, 2, &[("t2", "t1"), ("t2", "t1")], &[]));
    l.tracker(analysis(&ix, 2, &[], &[("t2", "t1")]));
    let many: Vec<(&str, &str)> = vec![("t2", "t1"); callgraph::MAX_CODE_PAIRS + 1];
    l.tracker(analysis(&ix, 2, &many, &[]));
    let mut bad_slice = analysis(&ix, 2, &[], &[]);
    if let WorkRecord::CodeAnalysisRead { slice, .. } = &mut bad_slice {
        *slice = "slice".into();
    }
    l.tracker(bad_slice);
    assert_eq!(
        rejections(&l),
        [
            Reject::OutsideFeature,
            Reject::BadSpec,
            Reject::BadSpec,
            Reject::Duplicate,
            Reject::Duplicate,
            Reject::TooLong,
            Reject::BadSpec,
        ]
    );
}

#[test]
fn a_code_edge_that_would_close_a_cycle_is_skipped_and_can_be_dismissed() {
    let (mut l, _) = calling();
    l.person(WorkRecord::EdgeAdded {
        item: id("t1"),
        on: id("t2"),
        why: "t2 first".into(),
    });
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let d = derived(&s);
    assert!(d.applied.is_empty());
    assert_eq!(d.skipped.len(), 1);
    assert_eq!(d.skipped[0].rule, Rule::Calls);
    l.person(WorkRecord::DependencyDismissed {
        item: id("t2"),
        on: id("t1"),
    });
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(derived(&s).skipped.is_empty());
    // A dismissal holds through a new analysis that derives the same pair.
    l.person(link("t3", "c"));
    l.tracker(analysis(&digest("index one"), 3, &[("t2", "t1")], &[]));
    let s = fold(&l.0);
    assert!(derived(&s).applied.is_empty() && derived(&s).skipped.is_empty());
}

#[test]
fn a_doc_reason_wins_a_pair_and_code_edges_count_against_the_cap() {
    let (mut l, ix) = calling();
    l.person(WorkRecord::DocLinked {
        item: id("f1"),
        a: 1,
        doc_kind: DocKind::Api,
        repo: REPO.into(),
        path: "api/a.yaml".into(),
        title: "A".into(),
    });
    l.person(WorkRecord::ItemDocLinked {
        item: id("t1"),
        a: 1,
        role: DocRole::Changes,
        section: None,
    });
    l.person(WorkRecord::ItemDocLinked {
        item: id("t2"),
        a: 1,
        role: DocRole::Reads,
        section: None,
    });
    let s = fold(&l.0);
    let d = derived(&s);
    assert_eq!(d.applied.len(), 1);
    assert_eq!(d.applied[0].rule, Rule::SameDoc { doc: 1 });
    // Twenty-one items t2 calls: twenty edges apply and one is omitted.
    let mut l = base();
    l.person(link("t2", "b"));
    let mut edges = Vec::new();
    let names: Vec<String> = (0..=MAX_DERIVED_PER_ITEM)
        .map(|i| format!("c{i:02}"))
        .collect();
    for c in &names {
        l.person(proposed(c, Some("f1"), c, WorkKind::Test));
        l.person(link(c, &format!("sym{c}")));
    }
    for c in &names {
        edges.push(("t2", c.as_str()));
    }
    let _ = ix;
    let ix = digest("cap");
    l.tracker(index(C1, &ix));
    let version = (names.len() + 1) as u32;
    l.tracker(analysis(&ix, version, &edges, &[]));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(derived(&s).applied.len(), MAX_DERIVED_PER_ITEM);
    assert_eq!(derived(&s).omitted.len(), 1);
}

#[test]
fn overlaps_warn_on_the_graph_for_open_items_and_block_nothing() {
    let mut l = base();
    l.person(link("t1", "a"));
    l.person(link("t2", "a"));
    let ix = digest("ix");
    l.tracker(index(C1, &ix));
    l.tracker(analysis(&ix, 2, &[], &[("t1", "t2")]));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.derived_edges.is_empty());
    let g = s.feature_graph(&id("f1")).unwrap();
    assert_eq!(g.overlaps, [(id("t1"), id("t2"), "a".to_string())]);
    l.person(WorkRecord::Closed {
        item: id("t2"),
        why: CloseWhy::Merged,
    });
    let g = fold(&l.0).feature_graph(&id("f1")).unwrap();
    assert!(g.overlaps.is_empty());
}

#[test]
fn ingest_s_analysis_of_a_graph_folds_to_the_edges_the_pure_function_names() {
    let node = |s: &str, line| Node {
        symbol: s.into(),
        file: "src/lib.rs".into(),
        line,
    };
    // b calls x, x calls a: t2 (b) waits for t1 (a) through x.
    let g = CallGraph::new(
        C1.into(),
        vec![node("a", 1), node("b", 5), node("x", 9)],
        vec![(1, 2), (2, 0)],
    )
    .unwrap();
    let ix = digest("graph");
    let mut l = base();
    l.person(link("t1", "a"));
    l.person(link("t2", "b"));
    l.tracker(index(C1, &ix));
    let s = fold(&l.0);
    let work = s.code_work(&id("f1"));
    assert_eq!(work.len(), 1);
    assert_eq!(work[0].index, Some((C1.to_string(), ix.clone())));
    assert!(!work[0].analysed);
    let links: &CodeLinks = &work[0].links;
    let out = callgraph::analyse(&g, &ix, links);
    l.tracker(out.record);
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.derived_edges.contains(&(id("t2"), id("t1"))));
    assert_eq!(out.slice.paths[0].path, ["b", "x", "a"]);
    assert!(s.code_work(&id("f1"))[0].analysed);
}

#[test]
fn the_largest_analysis_record_fits_the_log_s_record_limit() {
    // Open question 9: 100 edges and 100 overlaps of 64-byte item ids.
    let long = |n: usize| id(&format!("{}{n:03}", "i".repeat(61)));
    let rec = WorkRecord::CodeAnalysisRead {
        item: long(999),
        repo: "r".repeat(crate::work::MAX_DOC_FIELD),
        index: digest("i"),
        links_version: u32::MAX,
        edges: (0..callgraph::MAX_CODE_PAIRS)
            .map(|n| CodeEdge {
                item: long(n),
                on: long(n + 100),
            })
            .collect(),
        overlaps: (0..callgraph::MAX_CODE_PAIRS)
            .map(|n| CodeOverlap {
                a: long(n),
                b: long(n + 100),
            })
            .collect(),
        slice: digest("s"),
    };
    let logged = WorkLogged::new(u64::MAX, key("tracker"), Actor::Tracker, rec);
    let bytes = serde_json::to_vec(&logged).unwrap().len();
    assert!(bytes < 64 * 1024, "{bytes} bytes");
}

#[test]
fn a_replay_derives_the_same_code_edges_however_it_is_cut() {
    let (mut l, ix) = calling();
    l.person(link("t3", "c"));
    l.tracker(analysis(&ix, 3, &[("t2", "t1"), ("t3", "t2")], &[]));
    l.person(WorkRecord::DependencyDismissed {
        item: id("t3"),
        on: id("t2"),
    });
    let whole = fold(&l.0);
    for cut in 1..l.0.len() {
        let mut s = fold(&l.0[..cut]);
        for (o, r) in &l.0[cut..] {
            s.apply(*o, r);
        }
        assert_eq!(s.features, whole.features, "cut at {cut}");
        assert_eq!(s.derived_edges, whole.derived_edges, "cut at {cut}");
        assert_eq!(s.code_indexes, whole.code_indexes, "cut at {cut}");
    }
}
