//! A red default branch that opens one `fix_main` item (format 28).

use super::*;
use crate::work::{FORMAT_V28, MainState};

const REPO: &str = "GetFelix/felix";

fn main_status(head: &str, state: MainState) -> WorkRecord {
    let red = state == MainState::Red;
    WorkRecord::MainStatus {
        jobs: Vec::new(),
        source: "github".into(),
        repo: REPO.into(),
        head: head.into(),
        state,
        check: red.then(|| "ci".into()),
        url: red.then(|| "https://example.test/ci".into()),
        log: red.then(|| "error: workflow does not parse".into()),
    }
}

fn merged(item: &str, pr: &str) -> WorkRecord {
    let mut s = snapshot(pr, PrChecks::Green, PrReview::Approved);
    s.phase = PrPhase::Merged;
    pr_status(item, s)
}

fn raised_green() -> Log {
    let mut l = with_pr();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V28 });
    l.tracker(main_status("a1", MainState::Green));
    l
}

fn fixes(s: &State) -> Vec<&Item> {
    s.items
        .values()
        .filter(|i| i.work == WorkKind::FixMain)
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
fn main_status_needs_format_28() {
    let mut l = with_pr();
    l.tracker(main_status("a1", MainState::Red));
    assert_eq!(last_rejection(&l), Some(Reject::Format));
}

#[test]
fn a_red_main_opens_one_ready_fix_with_the_merges_since_green_as_suspects() {
    let mut l = raised_green();
    l.tracker(merged("r1", "GetFelix/felix#9"));
    l.tracker(main_status("b2", MainState::Red));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let f = fixes(&s);
    assert_eq!(f.len(), 1);
    let fix = f[0];
    assert_eq!(fix.parent, None);
    assert_eq!(fix.root, fix.id);
    assert_eq!(fix.tier, Some(0));
    assert_eq!(s.stage(&fix.id), Some(Stage::Ready));
    assert!(fix.context.contains_key(&key("main_log")));
    assert_eq!(fix.target.as_ref().map(|t| t.repo.as_str()), Some(REPO));
    let failure = fix.fix_main.as_ref().unwrap();
    assert_eq!(failure.suspects, [id("r1")]);
    assert_eq!(failure.check, "ci");
    assert!(s.budgets.contains_key(&fix.id));
    let m = &s.mains[0];
    assert_eq!(m.state, MainState::Red);
    assert_eq!(m.fix.as_ref(), Some(&fix.id));
}

#[test]
fn a_repeat_red_is_refused_and_opens_nothing_more() {
    let mut l = raised_green();
    l.tracker(main_status("b2", MainState::Red));
    l.tracker(main_status("c3", MainState::Red));
    assert_eq!(last_rejection(&l), Some(Reject::NoChange));
    assert_eq!(fixes(&fold(&l.0)).len(), 1);
}

#[test]
fn green_closes_the_fix_nobody_holds_and_clears_the_suspects() {
    let mut l = raised_green();
    l.tracker(merged("r1", "GetFelix/felix#9"));
    l.tracker(main_status("b2", MainState::Red));
    l.tracker(main_status("c3", MainState::Green));
    let s = fold(&l.0);
    assert_eq!(fixes(&s)[0].closed, Some(Closure::Completed));
    assert!(s.mains[0].merged.is_empty());
    assert_eq!(s.mains[0].check, None);
}

#[test]
fn a_held_fix_outlives_green_and_closes_when_its_agent_lets_go() {
    let mut l = raised_green();
    l.tracker(main_status("b2", MainState::Red));
    let fix = fixes(&fold(&l.0))[0].id.clone();
    l.agent("w2", claimed(fix.as_str(), 1));
    l.tracker(main_status("c3", MainState::Green));
    assert_eq!(fold(&l.0).items[&fix].closed, None);
    // A red while it is still held finds it open and opens no other.
    l.tracker(main_status("d4", MainState::Red));
    assert_eq!(fixes(&fold(&l.0)).len(), 1);
    l.tracker(main_status("e5", MainState::Green));
    l.agent("w2", let_go(&fix));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.items[&fix].closed, Some(Closure::Completed));
}

#[test]
fn a_fix_let_go_while_main_is_red_stays_claimable() {
    let mut l = raised_green();
    l.tracker(main_status("b2", MainState::Red));
    let fix = fixes(&fold(&l.0))[0].id.clone();
    l.agent("w2", claimed(fix.as_str(), 1));
    l.agent("w2", let_go(&fix));
    let s = fold(&l.0);
    assert_eq!(s.items[&fix].closed, None);
    assert_eq!(s.stage(&fix), Some(Stage::Ready));
}

#[test]
fn red_after_the_fix_closed_opens_a_new_one() {
    let mut l = raised_green();
    l.tracker(main_status("b2", MainState::Red));
    l.tracker(main_status("c3", MainState::Green));
    l.tracker(main_status("d4", MainState::Red));
    let s = fold(&l.0);
    assert_eq!(fixes(&s).len(), 2);
    assert_eq!(fixes(&s).iter().filter(|f| f.closed.is_none()).count(), 1);
}

#[test]
fn a_merge_while_main_is_red_is_flagged() {
    let mut l = raised_green();
    l.tracker(main_status("b2", MainState::Red));
    l.tracker(merged("r1", "GetFelix/felix#9"));
    let s = fold(&l.0);
    let m = &s.mains[0];
    assert_eq!(m.merged.len(), 1);
    assert!(m.merged[0].while_red);
    // A merge before the repo's main was first reported is no suspect.
    let mut l = with_pr();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V28 });
    l.tracker(merged("r1", "GetFelix/felix#9"));
    l.tracker(main_status("b2", MainState::Red));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(fixes(&s)[0].fix_main.as_ref().unwrap().suspects.is_empty());
}

#[test]
fn only_the_tracker_writes_main_status_and_its_fields_are_bounded() {
    let mut l = raised_green();
    l.agent("w1", main_status("b2", MainState::Red));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.person(main_status("b2", MainState::Red));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    let mut red = main_status("b2", MainState::Red);
    if let WorkRecord::MainStatus { log, .. } = &mut red {
        *log = Some("x".repeat(crate::work::MAX_CHECK_LOG + 1));
    }
    l.tracker(red);
    assert_eq!(last_rejection(&l), Some(Reject::TooLong));
    let mut red = main_status("b2", MainState::Red);
    if let WorkRecord::MainStatus { check, .. } = &mut red {
        *check = None;
    }
    l.tracker(red);
    assert_eq!(last_rejection(&l), Some(Reject::MissingField));
    let mut green = main_status("b2", MainState::Green);
    if let WorkRecord::MainStatus { check, .. } = &mut green {
        *check = Some("ci".into());
    }
    l.tracker(green);
    assert_eq!(last_rejection(&l), Some(Reject::MissingField));
    assert!(fixes(&fold(&l.0)).is_empty());
}
