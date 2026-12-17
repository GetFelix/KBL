//! An issue from an author with no write access to its repo is only
//! proposed: no rule admits it and no agent reads it before a person accepts
//! it (format 49).

use super::*;
use crate::work::{FORMAT_V48, FORMAT_V49};

fn outside(item: &str) -> WorkRecord {
    let mut r = imported(item);
    if let WorkRecord::Imported { outside, .. } = &mut r {
        *outside = true;
    }
    r
}

fn accepted(item: &str, admitted_by: Option<&str>) -> WorkRecord {
    WorkRecord::Accepted {
        item: id(item),
        tier: None,
        triage_skipped: None,
        admitted_by: admitted_by.map(str::to_owned),
    }
}

fn last_reject(l: &Log) -> Option<Reject> {
    fold(&l.0).rejections.last().map(|r| r.why)
}

fn raised(to: u32) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to });
    l
}

#[test]
fn the_mark_needs_the_forty_ninth_format() {
    let mut l = raised(FORMAT_V48);
    l.tracker(outside("r1"));
    assert_eq!(last_reject(&l), Some(Reject::Format));
    assert!(!fold(&l.0).items.contains_key(&id("r1")));

    let mut l = raised(FORMAT_V49);
    l.tracker(outside("r1"));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.items[&id("r1")].outside_author);
}

#[test]
fn an_unmarked_import_still_reads_at_any_format() {
    let mut l = raised(FORMAT_V48);
    l.tracker(imported("r1"));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(!s.items[&id("r1")].outside_author);
}

#[test]
fn only_a_person_accepts_an_outside_root() {
    let mut l = raised(FORMAT_V49);
    l.tracker(outside("r1"));
    // Ingest's admit is the tracker accepting for a rule.
    l.tracker(accepted("r1", None));
    assert_eq!(last_reject(&l), Some(Reject::OutsideAuthor));
    l.tracker(accepted("r1", Some("docs-only")));
    assert_eq!(last_reject(&l), Some(Reject::OutsideAuthor));
    assert!(!fold(&l.0).items[&id("r1")].accepted);

    l.person(accepted("r1", None));
    let s = fold(&l.0);
    assert_eq!(s.rejections.len(), 2, "{:?}", s.rejections);
    assert!(s.items[&id("r1")].accepted);
}

#[test]
fn no_agent_work_is_proposed_under_an_outside_root_before_a_person_accepts() {
    let mut l = raised(FORMAT_V49);
    l.tracker(outside("r1"));
    l.tracker(proposed("r1-t", Some("r1"), "triage", WorkKind::Triage));
    assert_eq!(last_reject(&l), Some(Reject::OutsideAuthor));
    l.tracker(proposed("r1-a", Some("r1"), "augment", WorkKind::Augment));
    assert_eq!(last_reject(&l), Some(Reject::OutsideAuthor));
    assert!(fold(&l.0).items[&id("r1")].children.is_empty());

    // A person who asks for triage gets it.
    l.person(proposed("r1-t", Some("r1"), "triage", WorkKind::Triage));
    let s = fold(&l.0);
    assert_eq!(s.rejections.len(), 2, "{:?}", s.rejections);
    assert_eq!(s.items[&id("r1")].children, vec![id("r1-t")]);
}

#[test]
fn once_a_person_accepts_it_work_runs_as_on_any_root() {
    let mut l = raised(FORMAT_V49);
    l.tracker(outside("r1"));
    l.person(accepted("r1", None));
    l.tracker(proposed("r1-t", Some("r1"), "triage", WorkKind::Triage));
    l.agent("w1", claimed("r1", 1));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.items[&id("r1")].children, vec![id("r1-t")]);
}

#[test]
fn the_triage_policy_never_accepts_an_outside_root() {
    let mut l = raised(FORMAT_V49);
    l.tracker(outside("r1"));
    l.person(proposed("t1", Some("r1"), "triage", WorkKind::Triage));
    l.agent("w2", claimed("t1", 1));
    l.agent(
        "w2",
        WorkRecord::Triaged {
            item: id("r1"),
            tier: 2,
            why: "a typo in the docs".into(),
            duplicate_of: None,
            unclear: None,
            depends_on: vec![],
            related: vec![],
            split: vec![],
            item_type: None,
            area: None,
            size: None,
            needs: None,
        },
    );
    l.agent("w2", done("t1", 1, 0));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.policy_blocker(&id("r1")), Err(Reject::NotAdmissible));
}
