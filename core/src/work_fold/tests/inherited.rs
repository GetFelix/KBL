//! A check that fails on a request while the default branch is red on the
//! same check opens no fix: the root waits on the `fix_main` (format 45).

use super::*;
use crate::work::{FORMAT_V28, FORMAT_V44, FORMAT_V45, MainState};

const PR: &str = "GetFelix/felix#9";

fn main_status(head: &str, state: MainState, check: &str) -> WorkRecord {
    let red = state == MainState::Red;
    WorkRecord::MainStatus {
        jobs: Vec::new(),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        head: head.into(),
        state,
        check: red.then(|| check.into()),
        url: red.then(|| "https://example.test/ci".into()),
        log: red.then(|| "error: broken on main".into()),
    }
}

fn failed(head: &str) -> WorkRecord {
    WorkRecord::CheckFailed {
        jobs: Vec::new(),
        item: id("r1"),
        pr: PR.into(),
        check: "lint".into(),
        url: "https://example.test/lint".into(),
        head: head.into(),
        log: "error: unused import".into(),
        fix: true,
        semantic_conflict: false,
    }
}

fn red() -> WorkRecord {
    pr_status("r1", snapshot(PR, PrChecks::Red, PrReview::Unreviewed))
}

/// A root in GetFelix/felix with an open request, at format `to`.
fn opened(to: u32) -> Log {
    let mut l = Log::default();
    l.tracker(imported_in_felix("r1"));
    l.person(WorkRecord::Accepted {
        item: id("r1"),
        tier: Some(1),
        triage_skipped: None,
        admitted_by: None,
    });
    l.agent("w1", claimed("r1", 1));
    l.agent(
        "w1",
        WorkRecord::Progress {
            item: id("r1"),
            attempt: 1,
            note: text("opened"),
            branch: None,
            pr: Some(PR.into()),
        },
    );
    l.agent("w1", done("r1", 1, 0));
    l.person(WorkRecord::FormatRaised { to });
    l.tracker(main_status("m1", MainState::Green, ""));
    l
}

fn children(s: &State, kind: WorkKind) -> Vec<&Item> {
    s.items[&id("r1")]
        .children
        .iter()
        .map(|c| &s.items[c])
        .filter(|c| c.work == kind)
        .collect()
}

fn fix_main(s: &State) -> ItemId {
    s.items
        .values()
        .find(|i| i.work == WorkKind::FixMain)
        .map(|i| i.id.clone())
        .expect("a fix_main")
}

#[test]
fn a_check_main_fails_too_opens_no_fix_and_the_root_waits_on_main() {
    let mut l = opened(FORMAT_V45);
    l.tracker(main_status("m2", MainState::Red, "lint"));
    l.tracker(red());
    l.tracker(failed("abc"));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(children(&s, WorkKind::FixCheck).is_empty());
    let f = &s.items[&id("r1")].check_failures[0];
    assert_eq!(f.inherited.as_ref(), Some(&fix_main(&s)));
    assert_eq!(f.fix, None);
    assert!(s.waits_on_main(&id("r1")));
    assert_eq!(s.needs_you(&id("r1")), None);
    // No try was used, so a failure after main is fixed still gets its fix.
    assert_eq!(s.fix_check_tries(&id("r1"), PR, "lint"), 0);
}

#[test]
fn a_different_check_red_on_main_is_still_the_requests_to_fix() {
    let mut l = opened(FORMAT_V45);
    l.tracker(main_status("m2", MainState::Red, "build"));
    l.tracker(red());
    l.tracker(failed("abc"));
    let s = fold(&l.0);
    assert_eq!(children(&s, WorkKind::FixCheck).len(), 1);
    assert_eq!(s.items[&id("r1")].check_failures[0].inherited, None);
    assert!(!s.waits_on_main(&id("r1")));
}

#[test]
fn before_format_45_a_check_main_fails_too_still_opens_a_fix() {
    let mut l = opened(FORMAT_V44.max(FORMAT_V28));
    l.tracker(main_status("m2", MainState::Red, "lint"));
    l.tracker(red());
    l.tracker(failed("abc"));
    let s = fold(&l.0);
    assert_eq!(children(&s, WorkKind::FixCheck).len(), 1);
    assert_eq!(s.items[&id("r1")].check_failures[0].inherited, None);
}

#[test]
fn main_going_green_opens_an_update_and_a_new_failure_then_is_the_requests() {
    let mut l = opened(FORMAT_V45);
    l.tracker(main_status("m2", MainState::Red, "lint"));
    l.tracker(red());
    l.tracker(failed("abc"));
    let green = l.tracker(main_status("m3", MainState::Green, ""));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let u = children(&s, WorkKind::UpdateBranch);
    assert_eq!(u.len(), 1);
    let b = u[0].update_branch.as_ref().unwrap();
    assert!(b.main_green);
    assert_eq!((b.pr.as_str(), b.offset), (PR, green));
    assert_eq!(u[0].context.get(&key("main_green")), Some(&green));
    assert_eq!(s.stage(&u[0].id), Some(Stage::Ready));
    // The update is the request's way out, so the root still waits on no one.
    assert!(s.waits_on_main(&id("r1")));
    assert_eq!(s.needs_you(&id("r1")), None);
    // The branch is merged in, and the check fails again on the new head:
    // main is green, so this one is the request's own.
    l.tracker(failed("def"));
    let s = fold(&l.0);
    assert_eq!(children(&s, WorkKind::FixCheck).len(), 1);
    assert_eq!(s.items[&id("r1")].check_failures[1].inherited, None);
}

#[test]
fn a_green_request_waits_on_nothing_and_green_main_opens_nothing_for_it() {
    let mut l = opened(FORMAT_V45);
    l.tracker(main_status("m2", MainState::Red, "lint"));
    l.tracker(red());
    l.tracker(failed("abc"));
    l.tracker(pr_status(
        "r1",
        snapshot(PR, PrChecks::Green, PrReview::Unreviewed),
    ));
    assert!(!fold(&l.0).waits_on_main(&id("r1")));
    l.tracker(main_status("m3", MainState::Green, ""));
    assert!(children(&fold(&l.0), WorkKind::UpdateBranch).is_empty());
}

#[test]
fn without_budget_for_the_update_the_root_goes_to_a_person() {
    let mut l = opened(FORMAT_V45);
    l.person(WorkRecord::BudgetSet {
        root: id("r1"),
        items_left: 0,
        max_depth: 3,
        cost_left_micros: 1_000_000,
        redos_per_item: 1,
        asks: None,
    });
    l.tracker(main_status("m2", MainState::Red, "lint"));
    l.tracker(red());
    l.tracker(failed("abc"));
    assert_eq!(fold(&l.0).needs_you(&id("r1")), None);
    l.tracker(main_status("m3", MainState::Green, ""));
    let s = fold(&l.0);
    assert!(children(&s, WorkKind::UpdateBranch).is_empty());
    assert_eq!(s.needs_you(&id("r1")), Some(NeedsYou::CheckFailed));
}
