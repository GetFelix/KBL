//! Stopping a repo's line (format 56): who stops and restarts it, what it
//! holds back, and the stop a red default branch makes for a repo that
//! opted in.

use super::*;
use crate::work::{FORMAT_V55, FORMAT_V56, MAX_LINE_HISTORY, MAX_LINE_REASON, MainState};
use crate::work_fold::LineCause;

fn felix() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

fn stop(reason: &str, fix: Option<&str>) -> WorkRecord {
    WorkRecord::LineStopped {
        target: felix(),
        reason: reason.into(),
        fix: fix.map(id),
    }
}

fn restart(why: &str) -> WorkRecord {
    WorkRecord::LineRestarted {
        target: felix(),
        why: why.into(),
    }
}

fn main_status(head: &str, state: MainState) -> WorkRecord {
    let red = state == MainState::Red;
    WorkRecord::MainStatus {
        jobs: Vec::new(),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        head: head.into(),
        state,
        check: red.then(|| "ci".into()),
        url: red.then(|| "https://example.test/ci".into()),
        log: red.then(|| "error: broken".into()),
    }
}

/// Format 56 with two accepted, unclaimed fixes: r1 in GetFelix/felix and
/// r2 in GetFelix/kbl.
fn two_repos() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V56 });
    l.tracker(imported_in_felix("r1"));
    l.tracker(WorkRecord::Imported {
        item: id("r2"),
        source: "github".into(),
        upstream_id: "GetFelix/kbl#2".into(),
        title: "bug r2".into(),
        labels: vec![],
        milestone: None,
        outside: false,
    });
    for item in ["r1", "r2"] {
        l.person(WorkRecord::Accepted {
            item: id(item),
            tier: Some(1),
            triage_skipped: None,
            admitted_by: None,
        });
    }
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.stage(&id("r1")), Some(Stage::Ready));
    l
}

#[test]
fn a_person_stops_a_repos_line_and_its_new_fixes_wait() {
    let mut l = two_repos();
    l.person(stop("main is broken by a bad merge", None));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let held = s.line_holds(&id("r1")).expect("held");
    assert_eq!(held.cause, LineCause::Person);
    // Another repo carries on, and the held item stays Ready.
    assert!(s.line_holds(&id("r2")).is_none());
    assert_eq!(s.stage(&id("r1")), Some(Stage::Ready));
    assert_eq!(s.line_waiting(&felix()), 1);
    // A second stop changes nothing; a restart releases the item.
    l.person(stop("again", None));
    assert_eq!(last_rejection(&l), Some(Reject::NoChange));
    l.person(restart("reverted the bad merge"));
    let s = fold(&l.0);
    assert!(s.line_holds(&id("r1")).is_none());
    let line = s.line(&felix()).unwrap();
    assert!(line.stop.is_none());
    assert_eq!(line.history.len(), 1);
    assert_eq!(line.history[0].why, "reverted the bad merge");
    l.person(restart("again"));
    assert_eq!(last_rejection(&l), Some(Reject::NoChange));
}

#[test]
fn the_stops_fix_and_its_tree_are_never_held() {
    let mut l = two_repos();
    l.person(stop("main is red", Some("r1")));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.line_holds(&id("r1")).is_none());
    // A fix that is not open cannot be named.
    l.person(restart("done"));
    l.person(WorkRecord::Closed {
        item: id("r2"),
        why: CloseWhy::Dismissed,
    });
    l.person(stop("main is red", Some("r2")));
    assert_eq!(last_rejection(&l), Some(Reject::Closed));
    l.person(stop("main is red", Some("nope")));
    assert_eq!(last_rejection(&l), Some(Reject::UnknownItem));
}

#[test]
fn only_a_person_stops_restarts_or_sets_a_line_and_fields_are_bounded() {
    let mut l = two_repos();
    l.agent("w1", stop("let me through", None));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.tracker(stop("from ingest", None));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.agent(
        "w1",
        WorkRecord::LineSet {
            target: felix(),
            on_main_red: true,
        },
    );
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.person(stop("  ", None));
    assert_eq!(last_rejection(&l), Some(Reject::MissingField));
    l.person(stop(&"a".repeat(MAX_LINE_REASON + 1), None));
    assert_eq!(last_rejection(&l), Some(Reject::TooLong));
    l.person(WorkRecord::LineStopped {
        target: Target {
            source: String::new(),
            repo: "GetFelix/felix".into(),
        },
        reason: "x".into(),
        fix: None,
    });
    assert_eq!(last_rejection(&l), Some(Reject::MissingField));
    l.person(stop("x", None));
    l.agent("w1", restart("done"));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    // Before the raise every one of them is refused.
    let mut old = Log::default();
    old.person(WorkRecord::FormatRaised { to: FORMAT_V55 });
    old.person(stop("x", None));
    assert_eq!(last_rejection(&old), Some(Reject::Format));
}

#[test]
fn a_red_main_stops_an_opted_in_line_and_names_its_fix() {
    let mut l = two_repos();
    l.person(WorkRecord::LineSet {
        target: felix(),
        on_main_red: true,
    });
    l.person(WorkRecord::LineSet {
        target: felix(),
        on_main_red: true,
    });
    assert_eq!(last_rejection(&l), Some(Reject::NoChange));
    l.tracker(main_status("a1", MainState::Green));
    assert!(fold(&l.0).line(&felix()).unwrap().stop.is_none());
    let red = l.tracker(main_status("b2", MainState::Red));
    let s = fold(&l.0);
    assert!(
        s.rejections.iter().all(|r| r.offset != red),
        "{:?}",
        s.rejections
    );
    let stop = s.line(&felix()).unwrap().stop.clone().expect("stopped");
    assert_eq!((stop.cause, stop.at), (LineCause::MainRed, red));
    let fix = s.mains[0].fix.clone().unwrap();
    assert_eq!(stop.fix.as_ref(), Some(&fix));
    assert!(s.line_holds(&id("r1")).is_some());
    assert!(s.line_holds(&fix).is_none(), "the fix_main is never held");
    // Green does not restart it: a person says the cause is gone.
    l.tracker(main_status("c3", MainState::Green));
    assert!(fold(&l.0).line(&felix()).unwrap().stop.is_some());
}

#[test]
fn a_red_main_leaves_a_line_that_did_not_opt_in_running() {
    let mut l = two_repos();
    l.tracker(main_status("a1", MainState::Green));
    l.tracker(main_status("b2", MainState::Red));
    let s = fold(&l.0);
    assert!(s.line(&felix()).is_none());
    assert!(s.line_holds(&id("r1")).is_none());
}

#[test]
fn a_line_keeps_its_last_stops() {
    let mut l = two_repos();
    for n in 0..=MAX_LINE_HISTORY {
        l.person(stop(&format!("stop {n}"), None));
        l.person(restart(&format!("restart {n}")));
    }
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let h = &s.line(&felix()).unwrap().history;
    assert_eq!(h.len(), MAX_LINE_HISTORY);
    assert_eq!(h[0].why, "restart 1");
}
