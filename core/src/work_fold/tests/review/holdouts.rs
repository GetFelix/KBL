//! Holdout acceptance scenarios: a person's, run by a verify item an author
//! cannot claim, on the head CI passed on, before `merge_ready`.

use super::*;
use crate::work::{FORMAT_V37, Holdout, MAX_HOLDOUT_TEXT, MAX_HOLDOUTS, ScenarioResult};

fn scenarios(names: &[&str]) -> WorkRecord {
    WorkRecord::ScenariosSet {
        item: id("r1"),
        scenarios: names
            .iter()
            .map(|n| Holdout {
                name: (*n).to_owned(),
                text: format!("secret steps for {n}"),
            })
            .collect(),
    }
}

fn result(item: &ItemId, head: &str, scenario: &str, r: ScenarioResult) -> WorkRecord {
    WorkRecord::ScenarioResult {
        item: item.clone(),
        attempt: 1,
        head: head.into(),
        scenario: scenario.into(),
        result: r,
        note: String::new(),
        url: String::new(),
    }
}

/// [`at_final`] on format 37 with scenarios `a` and `b` on the root and a
/// merge verdict on `HEAD`; the verify item they opened, unclaimed.
fn verifying() -> (Log, ItemId) {
    let mut l = at_final();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V37 });
    l.person(scenarios(&["a", "b"]));
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let v = s
        .open_verify(&id("r1"))
        .expect("a verify item opened")
        .id
        .clone();
    (l, v)
}

#[test]
fn a_verify_item_opens_on_green_evidence_and_merge_waits_for_every_pass() {
    let (mut l, v) = verifying();
    let s = state(&l);
    let it = &s.items[&v];
    assert_eq!(it.work, WorkKind::Review);
    let spec = it.review.as_ref().unwrap();
    assert_eq!(
        (spec.pass, spec.tier.as_str()),
        (ReviewPass::Verify, "deep")
    );
    assert_eq!(it.verify.as_ref().unwrap().head, HEAD);
    // The verdict alone no longer makes the request ready.
    assert!(!s.merge_ready(&id("r1")));
    // The author cannot claim it.
    l.agent("w1", claimed(v.as_str(), 1));
    assert_eq!(last(&l), Some(Reject::SelfReview));
    l.agent("w4", claimed(v.as_str(), 1));
    // A result on another head, or for a scenario it does not run, is refused.
    l.agent("w4", result(&v, "e9", "a", ScenarioResult::Passed));
    assert_eq!(last(&l), Some(Reject::StaleHead));
    l.agent("w4", result(&v, HEAD, "c", ScenarioResult::Passed));
    assert_eq!(last(&l), Some(Reject::BadScenario));
    // Only the holder records.
    l.agent("w5", result(&v, HEAD, "a", ScenarioResult::Passed));
    assert!(last(&l).is_some());
    let before = state(&l).rejections.len();
    l.agent("w4", result(&v, HEAD, "a", ScenarioResult::Passed));
    assert_eq!(state(&l).rejections.len(), before);
    // It cannot finish until every scenario has a result.
    l.agent("w4", done(v.as_str(), 1, 0));
    assert_eq!(last(&l), Some(Reject::MissingField));
    l.agent("w4", result(&v, HEAD, "b", ScenarioResult::Unknown));
    assert!(!state(&l).merge_ready(&id("r1")), "unknown is not a pass");
    l.agent("w4", result(&v, HEAD, "b", ScenarioResult::Passed));
    assert_eq!(last(&l), Some(Reject::Duplicate));
    l.agent("w4", done(v.as_str(), 1, 0));
    let s = state(&l);
    assert_eq!(s.rejections.len(), before + 2);
    assert_eq!(s.items[&v].closed, Some(Closure::Completed));
    // Findings are not a verifier's: their text would reach the author.
    let (mut l, v) = verifying();
    l.agent("w4", claimed(v.as_str(), 1));
    l.agent("w4", finding(v.as_str(), FindingVerdict::Fix));
    assert_eq!(last(&l), Some(Reject::NotReview));
    l.agent("w4", result(&v, HEAD, "a", ScenarioResult::Passed));
    l.agent("w4", result(&v, HEAD, "b", ScenarioResult::Passed));
    assert!(state(&l).merge_ready(&id("r1")));
}

#[test]
fn a_failed_scenario_opens_a_fix_that_names_only_the_scenario() {
    let (mut l, v) = verifying();
    l.agent("w4", claimed(v.as_str(), 1));
    l.agent("w4", result(&v, HEAD, "a", ScenarioResult::Passed));
    let at = l.agent("w4", result(&v, HEAD, "b", ScenarioResult::Failed));
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let fix = &s.items[&derived_id("holdout-fix", &id("r1"), at)];
    assert_eq!(fix.work, WorkKind::Fix);
    assert_eq!(fix.parent.as_ref(), Some(&id("r1")));
    assert!(fix.title.contains("\"b\""), "{}", fix.title);
    assert!(!fix.title.contains("secret"), "{}", fix.title);
    assert!(fix.context.is_empty());
    assert!(!s.merge_ready(&id("r1")));
    // The open fix holds back a merge verdict, as a review's fix does.
    assert!(s.open_fixes(&id("r1")));
}

#[test]
fn a_push_after_the_results_opens_a_fresh_verify_item() {
    let (mut l, v) = verifying();
    l.agent("w4", claimed(v.as_str(), 1));
    l.agent("w4", result(&v, HEAD, "a", ScenarioResult::Passed));
    l.agent("w4", result(&v, HEAD, "b", ScenarioResult::Passed));
    l.agent("w4", done(v.as_str(), 1, 0));
    assert!(state(&l).merge_ready(&id("r1")));
    // CI settles green on a new head: the results are stale.
    l.tracker(evidence("e2", CheckResult::Passed));
    let s = state(&l);
    assert!(!s.merge_ready(&id("r1")));
    let fresh = s
        .open_verify(&id("r1"))
        .expect("a fresh verify item")
        .clone();
    assert_ne!(fresh.id, v);
    assert_eq!(fresh.verify.as_ref().unwrap().head, "e2");
    // The same head again opens nothing more.
    l.tracker(evidence("e2", CheckResult::Failed));
    l.tracker(evidence("e2", CheckResult::Passed));
    let s = state(&l);
    let open: Vec<_> = s.items[&id("r1")]
        .children
        .iter()
        .filter(|c| s.items[*c].verify.is_some() && s.items[*c].closed.is_none())
        .collect();
    assert_eq!(open.len(), 1, "{open:?}");
    // A red head cancels the open one and opens none.
    l.tracker(evidence("e3", CheckResult::Failed));
    let s = state(&l);
    assert!(s.open_verify(&id("r1")).is_none());
    // Results on the new head, after a fresh final review there, make it ready.
    l.tracker(evidence("e4", CheckResult::Passed));
    let s = state(&l);
    let v4 = s.open_verify(&id("r1")).unwrap().id.clone();
    let review = s.items[&id("r1")]
        .children
        .iter()
        .find(|c| {
            let i = &s.items[*c];
            i.review
                .as_ref()
                .is_some_and(|r| r.pass == ReviewPass::Final)
                && i.closed.is_none()
                && i.hold.is_none()
        })
        .unwrap()
        .clone();
    l.agent("w7", claimed(review.as_str(), 1));
    l.agent("w7", verdict_on(review.as_str(), "e4"));
    l.agent("w8", claimed(v4.as_str(), 1));
    l.agent("w8", result(&v4, "e4", "a", ScenarioResult::Passed));
    l.agent("w8", result(&v4, "e4", "b", ScenarioResult::Passed));
    assert!(
        state(&l).merge_ready(&id("r1")),
        "{:?}",
        state(&l).rejections
    );
}

#[test]
fn new_scenarios_make_old_results_stale() {
    let (mut l, v) = verifying();
    l.agent("w4", claimed(v.as_str(), 1));
    l.agent("w4", result(&v, HEAD, "a", ScenarioResult::Passed));
    l.agent("w4", result(&v, HEAD, "b", ScenarioResult::Passed));
    assert!(state(&l).merge_ready(&id("r1")));
    l.person(scenarios(&["a", "b", "c"]));
    let s = state(&l);
    assert!(!s.merge_ready(&id("r1")));
    let again = s.open_verify(&id("r1")).unwrap();
    assert_ne!(again.id, v);
    // The old item was cancelled, so its holder can record nothing more.
    assert_eq!(s.items[&v].closed, Some(Closure::Cancelled));
    // Cleared scenarios hold nothing back, and cancel the open verify item.
    l.person(scenarios(&[]));
    let s = state(&l);
    assert!(s.merge_ready(&id("r1")));
    assert!(s.open_verify(&id("r1")).is_none());
    l.person(scenarios(&[]));
    assert_eq!(last(&l), Some(Reject::NoChange));
}

#[test]
fn the_verify_item_opens_with_a_final_review_that_comes_after_ci() {
    // Ingest writes the evidence before the status that opens the reviews,
    // so the final review whose tier the verify item takes comes after it.
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V37 });
    for (_, r) in reviewed_with(false).0.into_iter().take(6) {
        l.push(r.by.as_str(), r.actor, r.record);
    }
    l.person(scenarios(&["a"]));
    l.tracker(evidence(HEAD, CheckResult::Passed));
    assert!(state(&l).open_verify(&id("r1")).is_none());
    l.tracker(review_rec("v1", ReviewPass::First, "fast"));
    assert!(state(&l).open_verify(&id("r1")).is_none());
    l.tracker(review_rec("v2", ReviewPass::Final, "deep"));
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.open_verify(&id("r1")).is_some());
}

#[test]
fn scenarios_are_a_persons_bounded_and_wait_for_the_format() {
    let mut l = at_final();
    l.person(scenarios(&["a"]));
    assert_eq!(last(&l), Some(Reject::Format));
    assert!(state(&l).holdouts.is_empty());
    l.person(WorkRecord::FormatRaised { to: FORMAT_V37 });
    l.agent("w1", scenarios(&["a"]));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    let many: Vec<String> = (0..=MAX_HOLDOUTS).map(|i| format!("s{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    l.person(scenarios(&many));
    assert_eq!(last(&l), Some(Reject::LimitReached));
    l.person(scenarios(&["a", "a"]));
    assert_eq!(last(&l), Some(Reject::BadScenario));
    l.person(scenarios(&["two\nlines"]));
    assert_eq!(last(&l), Some(Reject::BadScenario));
    let mut long = scenarios(&["a"]);
    if let WorkRecord::ScenariosSet { scenarios, .. } = &mut long {
        scenarios[0].text = "x".repeat(MAX_HOLDOUT_TEXT + 1);
    }
    l.person(long);
    assert_eq!(last(&l), Some(Reject::TooLong));
    let mut empty = scenarios(&["a"]);
    if let WorkRecord::ScenariosSet { scenarios, .. } = &mut empty {
        scenarios[0].text = " ".into();
    }
    l.person(empty);
    assert_eq!(last(&l), Some(Reject::MissingField));
    let mut child = scenarios(&["a"]);
    if let WorkRecord::ScenariosSet { item, .. } = &mut child {
        *item = id("v1");
    }
    l.person(child);
    assert_eq!(last(&l), Some(Reject::NotARoot));
    // Only the fold opens a verify item.
    l.tracker(review_rec("v9", ReviewPass::Verify, "deep"));
    assert_eq!(last(&l), Some(Reject::NotReview));
    // The fold keeps the names, never the text.
    l.person(scenarios(&["a"]));
    let s = state(&l);
    assert_eq!(s.holdouts[&id("r1")].names, ["a"]);
    let json = serde_json::to_string(&s).unwrap();
    assert!(!json.contains("secret steps"));
}
