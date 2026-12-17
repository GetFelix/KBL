//! Plan approval (format 44): what a feature's `split` posts waits as a plan
//! until a person approves it.

use super::*;
use crate::work::{FORMAT_V43, FORMAT_V44};

const COMMIT: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";

fn record(json: serde_json::Value) -> WorkRecord {
    serde_json::from_value(json).unwrap()
}

/// Feature `f1` at `format`, its spec read and published: the publish opens a split.
fn published(format: u32) -> (Log, ItemId) {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: format });
    l.person(record(serde_json::json!({
        "kind": "feature_created", "item": "f1", "title": "Order retention", "owner": "ana",
        "source": "github", "repo": "GetFelix/felix", "items": 60, "max_depth": 4
    })));
    l.person(record(serde_json::json!({
        "kind": "spec_linked", "item": "f1", "repo": "GetFelix/felix", "path": "docs/orders.md"
    })));
    l.person(record(serde_json::json!({
        "kind": "doc_linked", "item": "f1", "a": 1, "doc_kind": "spec",
        "repo": "GetFelix/felix", "path": "docs/orders.md", "title": "Order retention spec"
    })));
    l.tracker(record(serde_json::json!({
        "kind": "doc_read", "item": "f1", "a": 1, "commit": COMMIT,
        "digest": "b-ZTG6QmFr2eA5jOJ5Fwp9dyEtYcHYvccC4CL3S_2RYLI", "bytes": 10,
        "summary": {"sections": ["retention"]}
    })));
    let at = l.person(record(serde_json::json!({
        "kind": "spec_published", "item": "f1", "commit": COMMIT
    })));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let split = s.published_split(&id("f1"), at).unwrap().clone();
    (l, split)
}

fn approve(split: &ItemId) -> WorkRecord {
    WorkRecord::PlanApproved {
        item: id("f1"),
        split: split.clone(),
    }
}

/// The split's agent posts `a` and `b`, `b` after `a`, and finishes.
fn planned(format: u32) -> (Log, ItemId) {
    let (mut l, split) = published(format);
    let s = split.as_str();
    l.agent("w1", claimed(s, 1));
    l.agent("w1", proposed("a", Some(s), "a", WorkKind::Test));
    l.agent("w1", proposed("b", Some(s), "b", WorkKind::Test));
    l.tracker(WorkRecord::Linked {
        item: id("b"),
        to: id("a"),
    });
    l.agent("w1", done(s, 1, 0));
    (l, split)
}

fn rejections(l: &Log) -> Vec<Reject> {
    fold(&l.0).rejections.iter().map(|r| r.why).collect()
}

#[test]
fn plan_approval_needs_format_44() {
    assert_eq!(approve(&id("s")).format(), FORMAT_V44);
    assert_eq!(approve(&id("s")).kind(), "plan_approved");
}

#[test]
fn a_split_opened_before_format_44_is_not_gated_and_its_children_run_at_once() {
    let (l, split) = published(FORMAT_V43);
    let s = fold(&l.0);
    assert!(!s.items[&split].gated);
    let mut l = l;
    l.agent("w1", claimed(split.as_str(), 1));
    l.agent(
        "w1",
        proposed("a", Some(split.as_str()), "a", WorkKind::Test),
    );
    assert_eq!(fold(&l.0).stage(&id("a")), Some(Stage::Ready));
}

#[test]
fn the_children_of_a_gated_split_wait_until_the_plan_is_approved() {
    let (mut l, split) = published(FORMAT_V44);
    assert!(fold(&l.0).items[&split].gated);
    l.agent("w1", claimed(split.as_str(), 1));
    l.agent(
        "w1",
        proposed("a", Some(split.as_str()), "a", WorkKind::Test),
    );
    let s = fold(&l.0);
    assert!(s.planned(&s.items[&id("a")]));
    assert_eq!(s.stage(&id("a")), Some(Stage::Blocked));
    // Nobody may claim planned work, not even another agent.
    l.agent("w2", claimed("a", 1));
    assert_eq!(rejections(&l), [Reject::NotReady]);
}

#[test]
fn the_agent_finishes_its_split_and_the_plan_waits_on_a_person() {
    let (l, split) = planned(FORMAT_V44);
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let it = &s.items[&split];
    assert!(it.closed.is_none(), "the split stays open for its plan");
    assert!(it.hold.is_none());
    assert_eq!(s.needs_you(&split), Some(NeedsYou::PlanWaiting));
    assert_eq!(s.stage(&split), Some(Stage::NeedsYou));
    assert_eq!(s.feature_light(&id("f1")).unwrap().light, Light::Red);
    assert_eq!(s.stage(&id("a")), Some(Stage::Blocked));
    assert_eq!(s.stage(&id("b")), Some(Stage::Blocked));
    // The page shows the plan: its items in order, what each waits on, and the budget.
    let plans = s.plans(&id("f1"));
    assert_eq!(plans.len(), 1);
    let p = &plans[0];
    assert!(p.waiting);
    assert_eq!(p.split, split);
    let items: Vec<_> = p
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.after.clone()))
        .collect();
    assert_eq!(items, [("a", vec![]), ("b", vec![id("a")])]);
    // 60 slots: the feature, the split, the analysis and the two planned items.
    assert_eq!(p.budget.as_ref().unwrap().items_left, 55);
}

#[test]
fn approving_the_plan_ends_the_split_and_its_children_run_in_order() {
    let (mut l, split) = planned(FORMAT_V44);
    l.person(approve(&split));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.items[&split].closed, Some(Closure::Completed));
    assert_eq!(s.needs_you(&split), None);
    assert!(s.plans(&id("f1")).is_empty());
    assert_eq!(s.stage(&id("a")), Some(Stage::Ready));
    // The order the plan gave still holds: b waits on a.
    assert_eq!(s.stage(&id("b")), Some(Stage::Blocked));
    l.agent("w2", claimed("a", 1));
    assert!(rejections(&l).is_empty());
    // A second approval says nothing new.
    l.person(approve(&split));
    assert_eq!(rejections(&l), [Reject::Closed]);
}

#[test]
fn closing_the_split_rejects_the_plan_and_cancels_its_children() {
    let (mut l, split) = planned(FORMAT_V44);
    l.person(WorkRecord::Closed {
        item: split.clone(),
        why: Default::default(),
    });
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.items[&id("a")].closed, Some(Closure::Cancelled));
    assert_eq!(s.items[&id("b")].closed, Some(Closure::Cancelled));
    l.person(approve(&split));
    assert_eq!(rejections(&l), [Reject::Closed]);
}

#[test]
fn only_a_person_approves_a_finished_plan_of_a_gated_split_of_the_feature() {
    let (mut l, split) = published(FORMAT_V44);
    // The agent has not finished: there is no plan to approve yet.
    l.agent("w1", claimed(split.as_str(), 1));
    l.agent(
        "w1",
        proposed("a", Some(split.as_str()), "a", WorkKind::Test),
    );
    l.person(approve(&split));
    assert_eq!(rejections(&l), [Reject::NotReady]);
    l.agent("w1", done(split.as_str(), 1, 0));
    l.agent("w1", approve(&split));
    l.tracker(approve(&split));
    // Not a split.
    l.person(WorkRecord::PlanApproved {
        item: id("f1"),
        split: id("a"),
    });
    assert_eq!(
        rejections(&l),
        [
            Reject::NotReady,
            Reject::ActorNotAllowed,
            Reject::ActorNotAllowed,
            Reject::NoPlan
        ]
    );
    l.person(approve(&split));
    assert_eq!(rejections(&l).len(), 4);
}

#[test]
fn a_split_that_posts_nothing_completes_as_before() {
    let (mut l, split) = published(FORMAT_V44);
    l.agent("w1", claimed(split.as_str(), 1));
    l.agent("w1", done(split.as_str(), 1, 0));
    let s = fold(&l.0);
    assert_eq!(s.items[&split].closed, Some(Closure::Completed));
    assert_eq!(s.needs_you(&split), None);
}
