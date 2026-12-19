//! Structural changes (format 61): a request's architecture delta read on
//! its head makes it high, keeps it from a lane-based merge, and holds it
//! out of `merge_ready` until a person covers each link it adds.

use super::*;
use crate::architecture::{Edge, Structure};
use crate::work::{FORMAT_V61, Lane, LaneRule, Target};
use crate::work_fold::{LaneBy, NeedsYou};

const BASE: &str = "b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0";

fn edge(from: &str, to: &str) -> Edge {
    Edge {
        from: from.into(),
        to: to.into(),
    }
}

fn target() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

fn read(head: &str, s: Structure) -> WorkRecord {
    WorkRecord::PrArchitecture {
        item: id("r1"),
        pr: PR.into(),
        head: head.into(),
        base: BASE.into(),
        structure: s,
    }
}

fn changes(paths: &[&str]) -> WorkRecord {
    WorkRecord::PrChanges {
        item: id("r1"),
        pr: PR.into(),
        head: HEAD.into(),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        truncated: false,
        labels: vec![],
    }
}

fn approve(edges: Vec<Edge>) -> WorkRecord {
    WorkRecord::StructureApproved {
        item: id("r1"),
        edges,
        why: "the app may read the tracker's routes".into(),
    }
}

/// A merge-ready root at format 61 whose docs are low, with changes under
/// `docs/` and `architecture/` on `HEAD`.
fn ready() -> Log {
    let mut l = at_final();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V61 });
    l.person(WorkRecord::LanesSet {
        target: target(),
        rules: vec![LaneRule {
            paths: vec!["docs/".into(), "architecture/".into()],
            labels: vec![],
            elements: vec![],
            lane: Lane::Low,
        }],
        default: Some(Lane::High),
    });
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    l.tracker(changes(&["docs/a.md", "architecture/app.yaml"]));
    l
}

fn cross() -> Structure {
    Structure {
        edges_added: vec![edge("app/ui", "tracker/http")],
        elements: vec!["app/ui/draw".into()],
        ..Structure::default()
    }
}

#[test]
fn architecture_changed_but_unread_is_high_and_held() {
    let l = ready();
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let v = s.lane(&id("r1")).unwrap();
    assert_eq!(
        (v.lane, v.why.by, v.would_merge),
        (Lane::High, LaneBy::NoChanges, false)
    );
    assert!(!s.merge_ready(&id("r1")));
    assert_eq!(s.needs_you(&id("r1")), Some(NeedsYou::StructureRuling));
    assert!(s.structure_view(&id("r1")).unwrap().unknown);
}

#[test]
fn a_link_across_components_is_high_until_a_person_approves_it() {
    let mut l = ready();
    l.tracker(read(HEAD, cross()));
    let s = state(&l);
    let v = s.lane(&id("r1")).unwrap();
    assert_eq!((v.lane, v.why.by), (Lane::High, LaneBy::Structure));
    assert_eq!(v.why.element.as_deref(), Some("app/ui -> tracker/http"));
    assert!(!v.would_merge && !s.merge_ready(&id("r1")));
    assert_eq!(s.needs_you(&id("r1")), Some(NeedsYou::StructureRuling));
    // An agent approves nothing; a person does.
    l.agent("w3", approve(vec![edge("app/ui", "tracker/http")]));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.person(approve(vec![edge("app/ui", "tracker/http")]));
    let s = state(&l);
    assert!(s.merge_ready(&id("r1")));
    assert_eq!(s.needs_you(&id("r1")), None);
    // Still structural: never a lane-based merge, even covered.
    let v = s.lane(&id("r1")).unwrap();
    assert_eq!((v.lane, v.would_merge), (Lane::High, false));
    l.person(approve(vec![edge("app/ui", "tracker/http")]));
    assert_eq!(last_rejection(&l), Some(Reject::NoChange));
}

#[test]
fn a_read_on_another_head_counts_for_nothing() {
    let mut l = ready();
    l.tracker(read(
        "0123456789abcdef0123456789abcdef01234567",
        Structure::default(),
    ));
    let s = state(&l);
    assert!(s.structure_view(&id("r1")).unwrap().unknown);
    assert!(!s.merge_ready(&id("r1")));
    // On the head, a read that changes nothing structural lets it go.
    l.tracker(read(HEAD, Structure::default()));
    let s = state(&l);
    assert!(s.merge_ready(&id("r1")));
    assert_eq!(s.lane(&id("r1")).unwrap().lane, Lane::Low);
}

#[test]
fn a_removed_link_or_a_change_inside_one_component_is_not_held() {
    let mut l = ready();
    l.tracker(read(
        HEAD,
        Structure {
            edges_removed: vec![edge("app/ui", "tracker/http")],
            elements: vec!["app/ui/paint".into()],
            ..Structure::default()
        },
    ));
    let s = state(&l);
    assert!(s.merge_ready(&id("r1")));
    let v = s.lane(&id("r1")).unwrap();
    assert_eq!((v.lane, v.would_merge), (Lane::Low, true));
    assert_eq!(s.structure_view(&id("r1")).unwrap().edges_removed.len(), 1);
}

#[test]
fn an_element_a_rule_names_makes_the_request_high() {
    let mut l = ready();
    l.person(WorkRecord::LanesSet {
        target: target(),
        rules: vec![
            LaneRule {
                paths: vec!["docs/".into(), "architecture/".into()],
                labels: vec![],
                elements: vec![],
                lane: Lane::Low,
            },
            LaneRule {
                paths: vec![],
                labels: vec![],
                elements: vec!["core/work-fold/**".into()],
                lane: Lane::High,
            },
        ],
        default: Some(Lane::High),
    });
    l.tracker(read(
        HEAD,
        Structure {
            elements: vec!["core/work-fold/State/merge_ready".into()],
            ..Structure::default()
        },
    ));
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let v = s.lane(&id("r1")).unwrap();
    assert_eq!(
        (v.lane, v.why.by, v.why.rule),
        (Lane::High, LaneBy::Element, Some(1))
    );
    assert!(!v.would_merge);
    // Named, not structural: a person merges it as any high request.
    assert!(s.merge_ready(&id("r1")));
}

#[test]
fn records_are_checked_and_refused_below_the_format() {
    let mut l = ready();
    l.agent("w3", read(HEAD, cross()));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    let mut wrong = read(HEAD, cross());
    if let WorkRecord::PrArchitecture { pr, .. } = &mut wrong {
        *pr = "GetFelix/felix#999".into();
    }
    l.tracker(wrong);
    assert_eq!(last_rejection(&l), Some(Reject::WrongPr));
    l.tracker(read(HEAD, cross()));
    l.tracker(read(HEAD, cross()));
    assert_eq!(last_rejection(&l), Some(Reject::Duplicate));
    l.person(approve(vec![]));
    assert_eq!(last_rejection(&l), Some(Reject::MissingField));
    l.person(approve(vec![edge("app", "app")]));
    assert_eq!(last_rejection(&l), Some(Reject::BadArchitecture));
    // Below the format: refused, and lanes and readiness are as before.
    let mut old = at_final();
    old.agent("w3", verdict("v2", MergeVerdict::Merge));
    old.tracker(changes(&["architecture/app.yaml"]));
    old.tracker(read(HEAD, cross()));
    assert_eq!(last_rejection(&old), Some(Reject::Format));
    assert!(state(&old).structure_view(&id("r1")).is_none());
}
