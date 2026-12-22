//! Fixes a person asks for, and failures compared by the jobs behind them
//! (format 64).

use super::*;
use crate::work::{FORMAT_V63, FORMAT_V64, FailedCheck, MainState};

const PR: &str = "GetFelix/felix#9";
/// A check that only sums up the other jobs of its run.
const GATE: &str = "CI ok";

fn names(jobs: &[&str]) -> Vec<String> {
    jobs.iter().map(|j| (*j).to_owned()).collect()
}

fn main_red(head: &str, check: &str, jobs: &[&str]) -> WorkRecord {
    WorkRecord::MainStatus {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        head: head.into(),
        state: MainState::Red,
        check: Some(check.into()),
        url: Some("https://example.test/main".into()),
        log: Some("error: broken on main".into()),
        jobs: names(jobs),
    }
}

fn main_green(head: &str) -> WorkRecord {
    WorkRecord::MainStatus {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        head: head.into(),
        state: MainState::Green,
        check: None,
        url: None,
        log: None,
        jobs: Vec::new(),
    }
}

fn failed(head: &str, check: &str, jobs: &[&str], fix: bool) -> WorkRecord {
    WorkRecord::CheckFailed {
        item: id("r1"),
        pr: PR.into(),
        check: check.into(),
        url: "https://example.test/job".into(),
        head: head.into(),
        log: "error: unused import".into(),
        fix,
        semantic_conflict: false,
        jobs: names(jobs),
    }
}

fn red(check: &str) -> WorkRecord {
    let mut s = snapshot(PR, PrChecks::Red, PrReview::Unreviewed);
    s.failing = Some(FailedCheck {
        name: check.into(),
        url: "https://example.test/job".into(),
    });
    pr_status("r1", s)
}

fn ask(note: Option<&str>) -> WorkRecord {
    WorkRecord::FixAsked {
        item: id("r1"),
        note: note.map(text),
    }
}

fn felix() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

fn ask_main(note: Option<&str>) -> WorkRecord {
    WorkRecord::MainFixAsked {
        target: felix(),
        note: note.map(text),
    }
}

/// A root in GetFelix/felix with an open request and a green default branch,
/// at format `to`.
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
    l.tracker(main_green("m1"));
    l
}

fn of_kind(s: &State, kind: WorkKind) -> Vec<&Item> {
    s.items.values().filter(|i| i.work == kind).collect()
}

fn open_of(s: &State, kind: WorkKind) -> Vec<&Item> {
    of_kind(s, kind)
        .into_iter()
        .filter(|i| i.closed.is_none())
        .collect()
}

#[test]
fn a_failure_is_inherited_only_when_main_fails_every_job_behind_it() {
    // (main's jobs, the request's jobs, whether main explains them)
    let cases: [(&[&str], &[&str], bool); 5] = [
        (&[GATE, "dev stack"], &[GATE, "dev stack"], true),
        (&[GATE, "dev stack"], &[GATE, "rust"], false),
        (&[GATE, "dev stack"], &[GATE, "dev stack", "rust"], false),
        (&[GATE, "dev stack", "rust"], &[GATE, "rust"], true),
        // With no jobs on one side, the checks are compared by name as before.
        (&[], &[GATE, "rust"], true),
    ];
    for (on_main, on_request, inherited) in cases {
        let mut l = opened(FORMAT_V64);
        l.tracker(main_red("m2", GATE, on_main));
        l.tracker(red(GATE));
        l.tracker(failed("abc", GATE, on_request, true));
        let s = fold(&l.0);
        assert!(s.rejections.is_empty(), "{:?}", s.rejections);
        assert_eq!(s.waits_on_main(&id("r1")), inherited, "{on_request:?}");
        assert_eq!(of_kind(&s, WorkKind::FixCheck).is_empty(), inherited);
    }
}

#[test]
fn a_failure_that_waits_on_main_is_read_again_when_more_jobs_fail() {
    let mut l = opened(FORMAT_V64);
    l.tracker(main_red("m2", GATE, &[GATE, "dev stack"]));
    l.tracker(red(GATE));
    l.tracker(failed("abc", GATE, &[GATE, "dev stack"], true));
    assert!(fold(&l.0).waits_on_main(&id("r1")));
    l.tracker(failed("abc", GATE, &[GATE, "dev stack"], true));
    assert_eq!(last_rejection(&l), Some(Reject::Duplicate));

    l.tracker(failed("abc", GATE, &[GATE, "dev stack", "rust"], true));
    let s = fold(&l.0);
    assert!(!s.waits_on_main(&id("r1")));
    assert_eq!(open_of(&s, WorkKind::FixCheck).len(), 1);
    assert_eq!(s.items[&id("r1")].check_failures.len(), 1);
    // The request's own failure has its fix; a repeat adds nothing.
    l.tracker(failed("abc", GATE, &[GATE, "rust"], true));
    assert_eq!(last_rejection(&l), Some(Reject::Duplicate));
}

#[test]
fn main_that_stays_red_keeps_its_jobs_current_and_opens_a_fix_for_a_new_one() {
    let mut l = opened(FORMAT_V64);
    l.tracker(main_red("m2", "dev stack", &["dev stack"]));
    let first = open_of(&fold(&l.0), WorkKind::FixMain)[0].id.clone();
    l.tracker(main_red("m3", "dev stack", &["dev stack"]));
    assert_eq!(last_rejection(&l), Some(Reject::NoChange));

    // Another job fails while the fix is open: one fix, current jobs.
    l.tracker(main_red("m3", "dev stack", &["dev stack", "rust"]));
    let s = fold(&l.0);
    assert_eq!(s.mains[0].jobs, ["dev stack", "rust"]);
    assert_eq!(s.mains[0].head, "m3");
    assert_eq!(open_of(&s, WorkKind::FixMain).len(), 1);

    // Its agent finished with main still red: fewer failures open nothing,
    // and a new one opens the next fix, which carries its own log.
    l.agent("w2", claimed(first.as_str(), 1));
    l.agent("w2", done(first.as_str(), 1, 0));
    l.tracker(main_red("m4", "rust", &["rust"]));
    assert!(open_of(&fold(&l.0), WorkKind::FixMain).is_empty());
    let at = l.0.len() as u64;
    l.tracker(main_red("m5", "lint", &["lint", "rust"]));
    let s = fold(&l.0);
    let next = open_of(&s, WorkKind::FixMain);
    assert_eq!(next.len(), 1);
    let f = next[0].fix_main.as_ref().unwrap();
    assert_eq!((f.check.as_str(), f.head.as_str()), ("lint", "m5"));
    assert_eq!(l.0[at as usize].0, f.offset);
}

#[test]
fn a_person_gets_a_fix_when_the_automatic_path_opened_none() {
    let mut l = opened(FORMAT_V64);
    l.tracker(red("rust"));
    l.tracker(failed("abc", "rust", &["rust"], false));
    let s = fold(&l.0);
    assert!(s.may_ask_fix(&id("r1")));
    assert_eq!(s.needs_you(&id("r1")), Some(NeedsYou::CheckFailed));
    let budget = s.budgets[&id("r1")].items_left;

    l.person(ask(Some("the clock is mocked wrong")));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let fix = open_of(&s, WorkKind::FixCheck)[0];
    assert_eq!(s.stage(&fix.id), Some(Stage::Ready));
    assert_eq!(fix.fix_check.as_ref().unwrap().head, "abc");
    let (asked_at, failed_at) = (l.0[l.0.len() - 1].0, l.0[l.0.len() - 2].0);
    assert_eq!(fix.context[&key("asked")], asked_at);
    assert_eq!(fix.context[&key("check_log")], failed_at);
    assert_eq!(s.budgets[&id("r1")].items_left, budget - 1);
    assert_eq!(s.needs_you(&id("r1")), None);
    assert!(!s.may_ask_fix(&id("r1")));
    // It is no automatic try: the next push that fails still gets one.
    assert_eq!(s.fix_check_tries(&id("r1"), PR, "rust"), 0);

    // One fix at a time, by the root or by the fix itself.
    l.person(ask(None));
    assert_eq!(last_rejection(&l), Some(Reject::NoChange));
    l.person(WorkRecord::FixAsked {
        item: fix.id.clone(),
        note: None,
    });
    assert_eq!(last_rejection(&l), Some(Reject::NoChange));

    // Its agent finished and the check still fails: ask again.
    l.agent("w2", claimed(fix.id.as_str(), 1));
    l.agent("w2", done(fix.id.as_str(), 1, 0));
    l.person(ask(None));
    let s = fold(&l.0);
    assert_eq!(of_kind(&s, WorkKind::FixCheck).len(), 2);
    let again = open_of(&s, WorkKind::FixCheck)[0];
    assert!(!again.context.contains_key(&key("asked")));
}

#[test]
fn a_person_gets_a_fix_of_a_failure_that_waits_on_main() {
    let mut l = opened(FORMAT_V64);
    l.tracker(main_red("m2", "rust", &["rust"]));
    l.tracker(red("rust"));
    l.tracker(failed("abc", "rust", &["rust"], true));
    assert!(fold(&l.0).waits_on_main(&id("r1")));
    l.person(ask(None));
    assert_eq!(open_of(&fold(&l.0), WorkKind::FixCheck).len(), 1);
}

#[test]
fn a_red_check_with_no_recorded_failure_still_gets_a_fix() {
    let mut l = opened(FORMAT_V64);
    l.tracker(red("rust"));
    l.person(ask(None));
    let s = fold(&l.0);
    let fix = open_of(&s, WorkKind::FixCheck)[0];
    let f = fix.fix_check.as_ref().unwrap();
    assert_eq!((f.pr.as_str(), f.check.as_str()), (PR, "rust"));
    assert_eq!(f.url, "https://example.test/job");
    assert!(!fix.context.contains_key(&key("check_log")));
}

#[test]
fn an_ask_is_refused_when_it_may_not_or_cannot_be_met() {
    let mut l = opened(FORMAT_V63);
    l.tracker(red("rust"));
    l.person(ask(None));
    assert_eq!(last_rejection(&l), Some(Reject::Format));
    l.person(WorkRecord::FormatRaised { to: FORMAT_V64 });
    l.agent("w2", ask(None));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.tracker(ask(None));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.agent("w2", ask_main(None));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    // Main is green, and a repo ingest never reported is not known to be red.
    l.person(ask_main(None));
    assert_eq!(last_rejection(&l), Some(Reject::NotFailing));

    let mut spent = Log(l.0.clone());
    spent.person(WorkRecord::BudgetSet {
        root: id("r1"),
        items_left: 0,
        max_depth: 3,
        cost_left_micros: 1,
        redos_per_item: 3,
        asks: None,
    });
    spent.person(ask(None));
    assert_eq!(last_rejection(&spent), Some(Reject::OverBudget));

    l.tracker(pr_status(
        "r1",
        snapshot(PR, PrChecks::Green, PrReview::Unreviewed),
    ));
    l.person(ask(None));
    assert_eq!(last_rejection(&l), Some(Reject::NotFailing));
    l.person(WorkRecord::Closed {
        item: id("r1"),
        why: CloseWhy::Dismissed,
    });
    l.person(ask(None));
    assert_eq!(last_rejection(&l), Some(Reject::Closed));
}

#[test]
fn a_person_gets_a_new_fix_of_a_main_that_stayed_red() {
    let mut l = opened(FORMAT_V64);
    l.tracker(main_red("m2", "rust", &["rust"]));
    l.tracker(red("rust"));
    l.tracker(failed("abc", "rust", &["rust"], true));
    let s = fold(&l.0);
    let first = open_of(&s, WorkKind::FixMain)[0].id.clone();
    assert!(!s.may_ask_main_fix(&s.mains[0]));
    l.person(ask_main(None));
    assert_eq!(last_rejection(&l), Some(Reject::NoChange));

    l.agent("w2", claimed(first.as_str(), 1));
    l.agent("w2", done(first.as_str(), 1, 0));
    let s = fold(&l.0);
    assert!(s.may_ask_main_fix(&s.mains[0]));
    l.person(ask_main(Some("revert the toolchain bump")));
    let s = fold(&l.0);
    let fix = open_of(&s, WorkKind::FixMain)[0];
    assert_ne!(fix.id, first);
    assert_eq!(s.stage(&fix.id), Some(Stage::Ready));
    assert!(fix.context.contains_key(&key("asked")));
    assert!(fix.context.contains_key(&key("main_log")));
    // What waited on the first fix waits on this one, so green updates it.
    let waits = &s.items[&id("r1")].check_failures[0].inherited;
    assert_eq!(waits.as_ref(), Some(&fix.id));
    l.tracker(main_green("m3"));
    assert_eq!(open_of(&fold(&l.0), WorkKind::UpdateBranch).len(), 1);
}
