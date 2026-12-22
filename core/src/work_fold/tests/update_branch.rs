//! A conflicting pull request that becomes `update_branch` work, and a check
//! failure tagged `semantic_conflict` (format 29).

use super::*;
use crate::work::{FORMAT_V23, FORMAT_V29, Mergeable};

const PR: &str = "GetFelix/felix#9";

fn status(checks: PrChecks, mergeable: Option<Mergeable>) -> WorkRecord {
    let mut s = snapshot(PR, checks, PrReview::Unreviewed);
    s.mergeable = mergeable;
    pr_status("r1", s)
}

fn conflicting() -> WorkRecord {
    status(PrChecks::Green, Some(Mergeable::Conflicting))
}

fn clean(checks: PrChecks) -> WorkRecord {
    status(checks, Some(Mergeable::Clean))
}

fn raised() -> Log {
    let mut l = with_pr();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V29 });
    l
}

fn updates(s: &State) -> Vec<&Item> {
    s.items[&id("r1")]
        .children
        .iter()
        .map(|c| &s.items[c])
        .filter(|c| c.work == WorkKind::UpdateBranch)
        .collect()
}

fn let_go(item: &ItemId) -> WorkRecord {
    WorkRecord::Released {
        item: item.clone(),
        attempt: 1,
        reason: Some("lapsed".into()),
        why: None,
        cost_micros: 0,
        usage: Vec::new(),
        floor_micros: 0,
    }
}

#[test]
fn mergeable_needs_format_29() {
    let mut l = with_pr();
    l.tracker(conflicting());
    assert_eq!(last_rejection(&l), Some(Reject::Format));
    assert!(updates(&fold(&l.0)).is_empty());
}

#[test]
fn a_conflicting_request_opens_one_claimable_update() {
    let mut l = raised();
    l.tracker(conflicting());
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let u = updates(&s);
    assert_eq!(u.len(), 1);
    assert_eq!(s.stage(&u[0].id), Some(Stage::Ready));
    assert_eq!(u[0].update_branch.as_ref().unwrap().pr, PR);
    assert!(u[0].context.contains_key(&key("branch_conflict")));
    assert_eq!(u[0].title, format!("Update branch: {PR}"));
}

#[test]
fn a_repeated_conflict_opens_no_second_update() {
    let mut l = raised();
    l.tracker(conflicting());
    l.tracker(status(PrChecks::Red, Some(Mergeable::Conflicting)));
    l.tracker(status(PrChecks::Pending, Some(Mergeable::Conflicting)));
    assert_eq!(updates(&fold(&l.0)).len(), 1);
}

#[test]
fn only_the_tracker_and_only_an_open_request_open_an_update() {
    let mut l = raised();
    let mut merged = snapshot(PR, PrChecks::Green, PrReview::Unreviewed);
    merged.phase = PrPhase::Merged;
    merged.mergeable = Some(Mergeable::Conflicting);
    l.tracker(pr_status("r1", merged));
    assert!(updates(&fold(&l.0)).is_empty());
}

#[test]
fn mergeable_and_green_closes_the_update_nobody_holds() {
    let mut l = raised();
    l.tracker(conflicting());
    // Mergeable but still building: not over yet.
    l.tracker(clean(PrChecks::Pending));
    assert_eq!(updates(&fold(&l.0))[0].closed, None);
    l.tracker(clean(PrChecks::Green));
    let s = fold(&l.0);
    assert_eq!(updates(&s)[0].closed, Some(Closure::Completed));
    // A later conflict opens a fresh one.
    l.tracker(conflicting());
    let s = fold(&l.0);
    assert_eq!(updates(&s).len(), 2);
    assert_eq!(updates(&s).iter().filter(|u| u.closed.is_none()).count(), 1);
}

#[test]
fn an_unknown_mergeable_closes_nothing() {
    let mut l = raised();
    l.tracker(conflicting());
    l.tracker(status(PrChecks::Green, None));
    assert_eq!(updates(&fold(&l.0))[0].closed, None);
}

#[test]
fn a_held_update_outlives_mergeable_and_closes_when_its_agent_lets_go() {
    let mut l = raised();
    l.tracker(conflicting());
    let u = updates(&fold(&l.0))[0].id.clone();
    l.agent("w2", claimed(u.as_str(), 1));
    l.tracker(clean(PrChecks::Green));
    assert_eq!(fold(&l.0).items[&u].closed, None);
    l.tracker(let_go(&u));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.items[&u].closed, Some(Closure::Completed));
}

#[test]
fn a_held_update_let_go_while_still_conflicting_stays_open() {
    let mut l = raised();
    l.tracker(conflicting());
    let u = updates(&fold(&l.0))[0].id.clone();
    l.agent("w2", claimed(u.as_str(), 1));
    l.tracker(let_go(&u));
    let s = fold(&l.0);
    assert_eq!(s.items[&u].closed, None);
    assert_eq!(s.stage(&u), Some(Stage::Ready));
}

#[test]
fn a_merged_request_closes_its_update() {
    let mut l = raised();
    l.tracker(conflicting());
    let mut merged = snapshot(PR, PrChecks::Green, PrReview::Approved);
    merged.phase = PrPhase::Merged;
    l.tracker(pr_status("r1", merged));
    assert_eq!(updates(&fold(&l.0))[0].closed, Some(Closure::Completed));
}

#[test]
fn a_spent_budget_opens_no_update_and_the_status_stands() {
    let mut l = raised();
    l.person(WorkRecord::BudgetSet {
        root: id("r1"),
        items_left: 0,
        max_depth: 3,
        cost_left_micros: 1_000_000,
        redos_per_item: 1,
        asks: None,
    });
    l.tracker(conflicting());
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(updates(&s).is_empty());
    assert_eq!(
        s.items[&id("r1")].pr_status.as_ref().unwrap().mergeable,
        Some(Mergeable::Conflicting)
    );
}

#[test]
fn a_root_opens_at_most_16_updates() {
    let mut l = raised();
    l.person(WorkRecord::BudgetSet {
        root: id("r1"),
        items_left: 100,
        max_depth: 3,
        cost_left_micros: 1_000_000,
        redos_per_item: 1,
        asks: None,
    });
    for _ in 0..20 {
        l.tracker(conflicting());
        l.tracker(clean(PrChecks::Green));
    }
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(updates(&s).len(), 16);
}

fn failed(semantic_conflict: bool) -> WorkRecord {
    WorkRecord::CheckFailed {
        jobs: Vec::new(),
        item: id("r1"),
        pr: PR.into(),
        check: "lint".into(),
        url: "https://example.test/lint".into(),
        head: "abc".into(),
        log: "error: no method `old_name`".into(),
        fix: true,
        semantic_conflict,
    }
}

#[test]
fn a_semantic_conflict_needs_format_29_and_tags_the_fix() {
    let mut l = with_pr();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V23 });
    l.tracker(status(PrChecks::Red, None));
    l.tracker(failed(true));
    assert_eq!(last_rejection(&l), Some(Reject::Format));
    l.person(WorkRecord::FormatRaised { to: FORMAT_V29 });
    l.tracker(failed(true));
    let s = fold(&l.0);
    let r = &s.items[&id("r1")];
    assert!(r.check_failures[0].semantic_conflict);
    let fix = r.check_failures[0].fix.clone().unwrap();
    assert!(s.items[&fix].fix_check.as_ref().unwrap().semantic_conflict);
}

#[test]
fn a_fix_stays_open_while_its_green_request_conflicts() {
    let mut l = raised();
    l.tracker(status(PrChecks::Red, Some(Mergeable::Clean)));
    l.tracker(failed(true));
    let fix = s_fix(&l);
    l.tracker(conflicting());
    assert_eq!(fold(&l.0).items[&fix].closed, None);
    l.tracker(clean(PrChecks::Green));
    let s = fold(&l.0);
    assert_eq!(s.items[&fix].closed, Some(Closure::Completed));
    assert!(updates(&s).iter().all(|u| u.closed.is_some()));
}

fn s_fix(l: &Log) -> ItemId {
    fold(&l.0).items[&id("r1")].check_failures[0]
        .fix
        .clone()
        .unwrap()
}
