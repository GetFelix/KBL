//! Publishing a spec and splitting it, and the spec update a ruling opens
//! (docs/design/feature-spaces.md#publishing-a-spec-and-splitting).

use super::*;
use crate::work::{FORMAT_V30, MAX_COMMIT, MAX_PUBLISHED};

const COMMIT: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";

fn feature(items: u32) -> WorkRecord {
    WorkRecord::FeatureCreated {
        item: id("f1"),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items,
        max_depth: 4,
    }
}

fn link() -> WorkRecord {
    WorkRecord::SpecLinked {
        item: id("f1"),
        repo: "GetFelix/felix".into(),
        path: "docs/design/retention.md".into(),
    }
}

fn publish(commit: &str, covers: Vec<u32>, resplit: bool) -> WorkRecord {
    WorkRecord::SpecPublished {
        item: id("f1"),
        commit: commit.into(),
        covers,
        resplit,
    }
}

fn commit(n: u32, version: u64) -> WorkRecord {
    WorkRecord::RulingCommitted {
        edges: Vec::new(),
        item: id("f1"),
        n,
        title: format!("D{n}"),
        text: format!("ruling {n}"),
        supersedes: None,
        from_proposal: None,
        affects: vec![],
        expected_version: version,
    }
}

/// A linked feature with `items` slots in its tree.
fn linked(items: u32) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(feature(items));
    l.person(link());
    l
}

fn under(l: &Log, work: WorkKind) -> Vec<Item> {
    let s = fold(&l.0);
    let mut found: Vec<Item> = (s.items.values())
        .filter(|i| i.root == id("f1") && i.work == work)
        .cloned()
        .collect();
    found.sort_by_key(|i| i.id.clone());
    found
}

fn last(l: &Log) -> Option<Reject> {
    fold(&l.0).rejections.last().map(|r| r.why)
}

fn light(l: &Log) -> FeatureLight {
    fold(&l.0).feature_light(&id("f1")).unwrap()
}

#[test]
fn the_first_publish_opens_one_split_with_the_spec_in_its_context() {
    let mut l = linked(60);
    let at = l.person(publish(COMMIT, vec![], false));
    let splits = under(&l, WorkKind::Split);
    assert_eq!(splits.len(), 1);
    let s = &splits[0];
    assert_eq!(
        (s.parent.as_ref(), s.depth, s.accepted),
        (Some(&id("f1")), 1, true)
    );
    // The spec link and the publish are what the agent reads.
    assert_eq!(s.context.get(&key("spec")), Some(&2));
    assert_eq!(s.context.get(&key("published")), Some(&at));
    assert_eq!(fold(&l.0).published_split(&id("f1"), at), Some(&s.id));
    // It draws from the feature's budget, one slot of 60 less the feature itself.
    assert_eq!(fold(&l.0).budgets[&id("f1")].items_left, 58);
}

#[test]
fn a_later_commit_opens_no_split_unless_asked() {
    let mut l = linked(60);
    l.person(publish(COMMIT, vec![], false));
    let typo = l.person(publish(&"a".repeat(40), vec![], false));
    assert_eq!(under(&l, WorkKind::Split).len(), 1);
    assert_eq!(fold(&l.0).published_split(&id("f1"), typo), None);
    let again = l.person(publish(&"b".repeat(40), vec![], true));
    assert_eq!(under(&l, WorkKind::Split).len(), 2);
    assert!(fold(&l.0).published_split(&id("f1"), again).is_some());
    assert!(fold(&l.0).rejections.is_empty());
}

#[test]
fn a_new_spec_file_makes_its_first_commit_a_first_commit_again() {
    let mut l = linked(60);
    l.person(publish(COMMIT, vec![], false));
    l.person(WorkRecord::SpecLinked {
        item: id("f1"),
        repo: "GetFelix/felix".into(),
        path: "docs/design/retention-v2.md".into(),
    });
    l.person(publish(&"c".repeat(40), vec![], false));
    assert_eq!(under(&l, WorkKind::Split).len(), 2);
}

#[test]
fn the_same_commit_again_needs_a_new_cover_or_a_resplit() {
    let mut l = linked(60);
    l.person(commit(1, 1));
    l.person(publish(COMMIT, vec![], false));
    let same = l.person(publish(COMMIT, vec![], false));
    assert_eq!(last(&l), Some(Reject::NoChange));
    // Covering a ruling is a change, and so is asking for a split.
    l.person(publish(COMMIT, vec![1], false));
    let covered_again = l.person(publish(COMMIT, vec![1], false));
    l.person(publish(COMMIT, vec![1], true));
    let s = fold(&l.0);
    let why: Vec<_> = s.rejections.iter().map(|r| (r.offset, r.why)).collect();
    assert_eq!(
        why,
        [(same, Reject::NoChange), (covered_again, Reject::NoChange)]
    );
    assert_eq!(under(&l, WorkKind::Split).len(), 2);
}

#[test]
fn only_a_person_publishes_and_a_refused_publish_opens_nothing() {
    let mut l = linked(60);
    l.agent("w1", publish(COMMIT, vec![], true));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.tracker(publish(COMMIT, vec![], true));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.person(publish("7c1e9a4", vec![], true));
    assert_eq!(last(&l), Some(Reject::BadSpec));
    l.person(publish(&"d".repeat(MAX_COMMIT + 1), vec![], true));
    assert_eq!(last(&l), Some(Reject::BadSpec));
    l.person(publish(COMMIT, vec![9], true));
    assert_eq!(last(&l), Some(Reject::BadSpec));
    let s = fold(&l.0);
    assert!(s.features[&id("f1")].published.is_empty());
    assert!(under(&l, WorkKind::Split).is_empty());
    assert_eq!(s.budgets[&id("f1")].items_left, 59);
}

#[test]
fn a_publish_before_the_spec_is_linked_or_after_close_opens_nothing() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(feature(60));
    l.person(publish(COMMIT, vec![], false));
    assert_eq!(last(&l), Some(Reject::MissingField));
    l.person(link());
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: "r".into(),
    });
    l.person(publish(COMMIT, vec![], false));
    assert_eq!(last(&l), Some(Reject::FeatureClosed));
    assert!(under(&l, WorkKind::Split).is_empty());
}

#[test]
fn a_budget_that_cannot_pay_for_the_split_still_takes_the_publish() {
    // A tree of one: the feature itself.
    let mut l = linked(1);
    let at = l.person(publish(COMMIT, vec![], false));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty());
    assert!(s.published_split(&id("f1"), at).is_none());
    assert_eq!(s.features[&id("f1")].published.len(), 1);
    let lt = light(&l);
    assert_eq!((lt.light, lt.budget_spent), (Light::Red, true));
}

#[test]
fn a_split_closed_by_a_person_leaves_the_light_computable_and_a_resplit_opens_another() {
    let mut l = linked(60);
    l.person(publish(COMMIT, vec![], false));
    l.person(proposed("t1", Some("f1"), "t", WorkKind::Test));
    l.agent("w1", claimed("t1", 1));
    l.agent("w1", done("t1", 1, 0));
    let split = under(&l, WorkKind::Split)[0].id.clone();
    assert_eq!(light(&l).light, Light::Amber);
    l.person(WorkRecord::Closed {
        item: split,
        why: CloseWhy::Dismissed,
    });
    assert_eq!(light(&l).light, Light::Green);
    l.person(publish(&"e".repeat(40), vec![], true));
    assert_eq!(light(&l).light, Light::Amber);
    assert_eq!(under(&l, WorkKind::Split).len(), 2);
}

#[test]
fn a_ruling_with_a_linked_spec_opens_a_spec_update_that_reads_it() {
    let mut l = linked(60);
    let at = l.person(publish(COMMIT, vec![], false));
    let ruling = l.person(commit(1, 1));
    let updates = under(&l, WorkKind::SpecUpdate);
    assert_eq!(updates.len(), 1);
    let u = &updates[0];
    assert_eq!(
        (u.parent.as_ref(), u.depth, u.accepted),
        (Some(&id("f1")), 1, true)
    );
    assert_eq!(u.context.get(&key("ruling")), Some(&ruling));
    assert_eq!(u.context.get(&key("spec")), Some(&2));
    assert_eq!(u.context.get(&key("published")), Some(&at));
    assert!(u.title.contains("D1"));
    // A supersede is a ruling too.
    l.person(WorkRecord::RulingCommitted {
        edges: Vec::new(),
        item: id("f1"),
        n: 2,
        title: "D2".into(),
        text: "replaces 1".into(),
        supersedes: Some(1),
        from_proposal: None,
        affects: vec![],
        expected_version: ruling,
    });
    assert_eq!(under(&l, WorkKind::SpecUpdate).len(), 2);
}

#[test]
fn a_ruling_before_the_spec_is_linked_opens_no_spec_update() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(feature(60));
    l.person(commit(1, 1));
    assert!(under(&l, WorkKind::SpecUpdate).is_empty());
    assert_eq!(fold(&l.0).features[&id("f1")].rulings.len(), 1);
}

#[test]
fn a_ruling_lands_even_when_the_budget_cannot_pay_for_its_spec_update() {
    let mut l = linked(1);
    l.person(commit(1, 1));
    assert!(fold(&l.0).rejections.is_empty());
    assert!(under(&l, WorkKind::SpecUpdate).is_empty());
    assert_eq!(fold(&l.0).features[&id("f1")].rulings.len(), 1);
    assert!(light(&l).budget_spent);
}

#[test]
fn a_refused_ruling_opens_no_spec_update() {
    let mut l = linked(60);
    l.person(commit(1, 99));
    assert_eq!(last(&l), Some(Reject::RulingsMoved));
    assert!(under(&l, WorkKind::SpecUpdate).is_empty());
    assert_eq!(fold(&l.0).budgets[&id("f1")].items_left, 59);
}

#[test]
fn a_spec_update_ends_with_its_agents_done_and_the_ruling_stays_uncovered_until_published() {
    let mut l = linked(60);
    l.person(publish(COMMIT, vec![], false));
    l.person(commit(1, 1));
    l.person(proposed("t1", Some("f1"), "t", WorkKind::Test));
    for item in under(&l, WorkKind::Split)
        .iter()
        .chain(&under(&l, WorkKind::SpecUpdate))
        .map(|i| i.id.to_string())
        .chain(["t1".to_owned()])
    {
        l.agent("w1", claimed(&item, 1));
        l.agent("w1", done(&item, 1, 0));
    }
    let update = &under(&l, WorkKind::SpecUpdate)[0];
    assert_eq!(update.closed, Some(Closure::Completed));
    // Done work does not write the ruling in: a person publishes the merge commit.
    let lt = light(&l);
    assert_eq!((lt.light, lt.uncovered.clone()), (Light::Red, vec![1]));
    l.person(publish(&"f".repeat(40), vec![1], false));
    assert_eq!(light(&l).light, Light::Green);
}

#[test]
fn the_tracker_made_items_are_not_the_features_work() {
    let mut l = linked(60);
    l.person(publish(COMMIT, vec![], false));
    l.person(commit(1, 1));
    l.person(publish(&"f".repeat(40), vec![1], false));
    let lt = light(&l);
    assert_eq!((lt.light, lt.items, lt.work_items), (Light::Amber, 2, 0));
}

#[test]
fn no_generic_record_opens_a_spec_update() {
    let mut l = linked(60);
    l.person(proposed("u1", Some("f1"), "u", WorkKind::SpecUpdate));
    assert_eq!(last(&l), Some(Reject::FeatureItem));
    l.tracker(proposed("u2", Some("f1"), "u", WorkKind::SpecUpdate));
    assert_eq!(last(&l), Some(Reject::FeatureItem));
    l.tracker(proposed("u3", None, "u", WorkKind::SpecUpdate));
    assert_eq!(last(&l), Some(Reject::FeatureItem));
    assert!(under(&l, WorkKind::SpecUpdate).is_empty());
    assert_eq!(
        proposed("u1", Some("f1"), "u", WorkKind::SpecUpdate).format(),
        FORMAT_V30
    );
}

#[test]
fn past_the_cap_the_oldest_commit_leaves_but_what_it_covered_stays_covered() {
    let mut l = linked(60);
    l.person(commit(1, 1));
    l.person(publish(&format!("{:040x}", 1), vec![1], false));
    for i in 2..=(MAX_PUBLISHED as u64 + 5) {
        l.person(publish(&format!("{i:040x}"), vec![], false));
    }
    let s = fold(&l.0);
    assert!(s.rejections.is_empty());
    let f = &s.features[&id("f1")];
    assert_eq!(f.published.len(), MAX_PUBLISHED);
    assert!(f.covered(1));
    assert_eq!(
        f.published.last().unwrap().commit,
        format!("{:040x}", MAX_PUBLISHED + 5)
    );
}

#[test]
fn a_resplit_flag_is_not_written_when_unset() {
    let plain = serde_json::to_string(&publish(COMMIT, vec![], false)).unwrap();
    assert!(!plain.contains("resplit"), "{plain}");
    let asked = serde_json::to_string(&publish(COMMIT, vec![], true)).unwrap();
    assert!(asked.contains("\"resplit\":true"), "{asked}");
    let old: WorkRecord = serde_json::from_str(
        r#"{"kind":"spec_published","item":"f1","commit":"7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3"}"#,
    )
    .unwrap();
    assert_eq!(old, publish(COMMIT, vec![], false));
}

#[test]
fn a_caller_cannot_take_the_id_a_publish_will_derive() {
    let mut l = linked(60);
    let at = l.0.len() as u64;
    let squat = feature::feature_item_id(&id("f1"), WorkKind::Split, at);
    assert!(squat.as_str().starts_with(feature::DERIVED_ID_PREFIX));
    l.person(proposed(squat.as_str(), None, "x", WorkKind::Test));
    assert_eq!(last(&l), Some(Reject::FeatureItem));
    l.person(proposed(squat.as_str(), Some("f1"), "y", WorkKind::Split));
    assert_eq!(last(&l), Some(Reject::FeatureItem));
    assert_eq!(l.0.len() as u64, at + 2);
    // The publish lands at the offset the squatter aimed for and opens its split.
    l.0.pop();
    l.0.pop();
    let published = l.person(publish(COMMIT, vec![], false));
    assert_eq!(published, at);
    let s = fold(&l.0);
    assert_eq!(s.published_split(&id("f1"), at), Some(&squat));
    assert_eq!(under(&l, WorkKind::Split).len(), 1);
    assert_eq!(s.budgets[&id("f1")].items_left, 58);
    assert!(!s.items[&id("f1")].over_budget);
}

#[test]
fn a_taken_derived_id_opens_nothing_and_costs_nothing() {
    let l = linked(60);
    let mut s = fold(&l.0);
    let at = 99;
    let taken = feature::feature_item_id(&id("f1"), WorkKind::Split, at);
    s.items
        .insert(taken.clone(), State::blank(&taken, WorkKind::Test, "squat"));
    let before = s.budgets[&id("f1")].items_left;
    s.open_feature_item(&id("f1"), WorkKind::Split, "split", at, []);
    assert_eq!(s.budgets[&id("f1")].items_left, before);
    assert!(!s.items[&id("f1")].over_budget);
    // The answer does not name an item that is not the split.
    assert_eq!(s.published_split(&id("f1"), at), None);
}

#[test]
fn evicted_covers_stay_bounded_by_the_current_rulings() {
    let mut l = linked(60);
    l.person(commit(1, 1));
    l.person(publish(&format!("{:040x}", 1), vec![1], false));
    let v = fold(&l.0).features[&id("f1")].version;
    l.person(WorkRecord::RulingCommitted {
        edges: Vec::new(),
        item: id("f1"),
        n: 2,
        title: "D2".into(),
        text: "replaces 1".into(),
        supersedes: Some(1),
        from_proposal: None,
        affects: vec![],
        expected_version: v,
    });
    l.person(publish(&format!("{:040x}", 2), vec![1, 2], false));
    for i in 3..=(3 * MAX_PUBLISHED as u64) {
        l.person(publish(&format!("{i:040x}"), vec![2], false));
    }
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let f = &s.features[&id("f1")];
    assert_eq!(f.published.len(), MAX_PUBLISHED);
    // Ruling 1 is superseded, so only ruling 2 is still carried, once.
    assert_eq!(f.published[0].covers, vec![2]);
    assert!(f.covered(2));
    let total: usize = f.published.iter().map(|c| c.covers.len()).sum();
    assert_eq!(total, MAX_PUBLISHED);
}
