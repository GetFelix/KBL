//! An attempt that waits on workflow runs (format 65).

use super::*;
use crate::work::{FORMAT_V63, FORMAT_V65, RunWanted};

fn run(n: u32) -> String {
    format!("https://github.com/GetFelix/felix/actions/runs/{n}")
}

fn done_on(item: &str, urls: &[String]) -> WorkRecord {
    WorkRecord::Done {
        item: id(item),
        attempt: 1,
        cost_micros: 0,
        usage: Vec::new(),
        floor_micros: 0,
        runs: urls
            .iter()
            .map(|url| RunWanted {
                url: url.clone(),
                wants: "no history violations".into(),
            })
            .collect(),
    }
}

fn ended(n: u32, conclusion: &str, fix: bool) -> WorkRecord {
    WorkRecord::RunEnded {
        item: id("r1"),
        url: run(n),
        conclusion: conclusion.into(),
        head: "abc".into(),
        failed: String::new(),
        fix,
    }
}

fn held(format: u32) -> Log {
    let mut l = Log::default();
    l.tracker(imported_in_felix("r1"));
    l.person(WorkRecord::Accepted {
        item: id("r1"),
        tier: Some(1),
        triage_skipped: None,
        admitted_by: None,
    });
    l.person(WorkRecord::FormatRaised { to: format });
    l.agent("w1", claimed("r1", 1));
    l
}

fn waiting() -> Log {
    let mut l = held(FORMAT_V65);
    l.agent("w1", done_on("r1", &[run(1), run(2)]));
    l
}

fn fixes(s: &State) -> Vec<&Item> {
    s.items[&id("r1")]
        .children
        .iter()
        .map(|c| &s.items[c])
        .filter(|c| c.fix_run.is_some())
        .collect()
}

#[test]
fn a_wait_needs_format_65() {
    let mut l = held(FORMAT_V63);
    l.agent("w1", done_on("r1", &[run(1)]));
    assert_eq!(last_rejection(&l), Some(Reject::Format));
}

#[test]
fn only_distinct_runs_of_the_items_repo_are_taken() {
    for bad in [
        vec!["https://github.com/other/repo/actions/runs/1".to_owned()],
        vec!["http://github.com/GetFelix/felix/actions/runs/1".to_owned()],
        vec!["https://github.com/GetFelix/felix/actions/runs/1/job/2".to_owned()],
        vec![run(1), run(1)],
    ] {
        let mut l = held(FORMAT_V65);
        l.agent("w1", done_on("r1", &bad));
        assert_eq!(last_rejection(&l), Some(Reject::BadRun), "{bad:?}");
    }
}

#[test]
fn the_item_is_blocked_until_every_run_succeeds_and_then_goes_to_review() {
    let mut l = waiting();
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.stage(&id("r1")), Some(Stage::Blocked));
    assert_eq!(s.waiting_runs(&id("r1")).count(), 2);

    l.tracker(ended(1, "success", true));
    assert_eq!(fold(&l.0).stage(&id("r1")), Some(Stage::Blocked));
    l.tracker(ended(2, "success", true));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.stage(&id("r1")), Some(Stage::InReview));
    assert!(s.items[&id("r1")].runs_passed());
}

#[test]
fn a_failed_run_with_fix_opens_work_and_the_item_waits_on_it() {
    let mut l = waiting();
    l.tracker(ended(1, "failure", true));
    l.tracker(ended(2, "success", true));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.stage(&id("r1")), Some(Stage::Blocked));
    assert_eq!(s.needs_you(&id("r1")), None);
    let f = fixes(&s);
    assert_eq!(f.len(), 1);
    assert_eq!(s.stage(&f[0].id), Some(Stage::Ready));
    assert_eq!(s.run_fix_depth(&f[0].id), 1);
}

#[test]
fn a_failed_run_without_fix_needs_a_person() {
    let mut l = waiting();
    l.tracker(ended(1, "failure", false));
    let s = fold(&l.0);
    assert_eq!(s.needs_you(&id("r1")), Some(NeedsYou::CheckFailed));
    assert!(fixes(&s).is_empty());
}

#[test]
fn a_run_ends_once_and_only_by_the_tracker() {
    let mut l = waiting();
    l.agent("w1", ended(1, "success", false));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.tracker(ended(3, "success", false));
    assert_eq!(last_rejection(&l), Some(Reject::BadRun));
    l.tracker(ended(1, "failure", false));
    l.tracker(ended(1, "success", false));
    assert_eq!(last_rejection(&l), Some(Reject::Duplicate));
}
