//! Flake detection from history: a check that fails and then passes on the
//! same head commit is a flip, and a check that flipped twice and is not on
//! the flake list is a suspect (format 48).

use super::*;
use crate::work::{CheckResult, CheckRun, FORMAT_V47, FORMAT_V48};

const PR: &str = "GetFelix/felix#9";

fn failed(head: &str) -> WorkRecord {
    WorkRecord::CheckFailed {
        jobs: Vec::new(),
        item: id("r1"),
        pr: PR.into(),
        check: "lint".into(),
        url: "https://example.test/lint".into(),
        head: head.into(),
        log: "error: timed out".into(),
        fix: true,
        semantic_conflict: false,
    }
}

fn evidence(head: &str, lint: CheckResult) -> WorkRecord {
    WorkRecord::CheckEvidence {
        item: id("r1"),
        pr: PR.into(),
        head: head.into(),
        checks: vec![
            CheckRun {
                name: "build".into(),
                result: CheckResult::Passed,
                url: String::new(),
            },
            CheckRun {
                name: "lint".into(),
                result: lint,
                url: String::new(),
            },
        ],
    }
}

fn status(checks: PrChecks) -> WorkRecord {
    pr_status("r1", snapshot(PR, checks, PrReview::Unreviewed))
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
    l
}

/// `lint` fails on `head`, then passes on a re-run of the same commit.
fn flip(l: &mut Log, head: &str) -> u64 {
    l.tracker(status(PrChecks::Red));
    l.tracker(failed(head));
    let at = l.tracker(evidence(head, CheckResult::Passed));
    l.tracker(status(PrChecks::Green));
    at
}

fn fix_checks(s: &State) -> Vec<&Item> {
    s.items[&id("r1")]
        .children
        .iter()
        .map(|c| &s.items[c])
        .filter(|c| c.work == WorkKind::FixCheck)
        .collect()
}

#[test]
fn a_check_that_fails_then_passes_on_the_same_head_counts_a_flip() {
    let mut l = opened(FORMAT_V48);
    let at = flip(&mut l, "h1");
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.items[&id("r1")].check_failures[0].flipped);
    assert_eq!(s.check_flips.len(), 1);
    let f = &s.check_flips[0];
    assert_eq!((f.target.clone(), f.check.as_str()), (felix(), "lint"));
    assert_eq!(
        (f.flips, f.heads.clone(), f.last),
        (1, vec!["h1".into()], at)
    );
    // One flip is not a suspect yet.
    assert!(s.flake_suspects().is_empty());
    assert_eq!(s.suspect_flips(&felix(), "lint"), 0);
}

#[test]
fn a_pass_on_a_new_head_or_a_second_fail_is_no_flip() {
    let mut l = opened(FORMAT_V48);
    l.tracker(status(PrChecks::Red));
    l.tracker(failed("h1"));
    // The fix pushed a new head and lint passed there: a fix, not a flip.
    l.tracker(evidence("h2", CheckResult::Passed));
    // The same head failing again is no flip either.
    l.tracker(evidence("h1", CheckResult::Failed));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(!s.items[&id("r1")].check_failures[0].flipped);
    assert!(s.check_flips.is_empty());
}

#[test]
fn one_failure_flips_once() {
    let mut l = opened(FORMAT_V48);
    flip(&mut l, "h1");
    l.tracker(evidence("h1", CheckResult::Failed));
    l.tracker(evidence("h1", CheckResult::Passed));
    let s = fold(&l.0);
    assert_eq!(s.check_flips[0].flips, 1);
}

#[test]
fn two_flips_make_a_suspect_and_its_next_fix_is_told_to_rerun_first() {
    let mut l = opened(FORMAT_V48);
    flip(&mut l, "h1");
    flip(&mut l, "h2");
    l.tracker(status(PrChecks::Red));
    l.tracker(failed("h3"));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let suspects = s.flake_suspects();
    assert_eq!(suspects.len(), 1);
    assert_eq!(suspects[0].flips, 2);
    assert_eq!(suspects[0].heads, vec!["h1".to_owned(), "h2".to_owned()]);
    assert_eq!(s.suspect_flips(&felix(), "lint"), 2);
    let fixes = fix_checks(&s);
    let last = fixes.last().unwrap().fix_check.as_ref().unwrap();
    assert_eq!((last.head.as_str(), last.flips), ("h3", 2));
    // The fixes opened before it was a suspect carry no warning.
    assert!(
        fixes[..fixes.len() - 1]
            .iter()
            .all(|f| f.fix_check.as_ref().unwrap().flips == 0)
    );
    assert_eq!(s.items[&id("r1")].check_failures[2].flips, 2);
}

#[test]
fn a_listed_flake_is_no_suspect_and_clearing_it_starts_its_flips_over() {
    let mut l = opened(FORMAT_V48);
    flip(&mut l, "h1");
    flip(&mut l, "h2");
    l.person(WorkRecord::FlakeSet {
        flake: key("lint-timeout"),
        check: "lint".into(),
        pattern: None,
        issue: "GetFelix/felix#1".into(),
    });
    let s = fold(&l.0);
    assert!(s.flake_suspects().is_empty());
    assert_eq!(s.suspect_flips(&felix(), "lint"), 0);
    assert_eq!(s.check_flips[0].flips, 2);
    l.person(WorkRecord::FlakeCleared {
        flake: key("lint-timeout"),
    });
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.check_flips.is_empty());
}

#[test]
fn only_the_last_heads_are_kept() {
    let mut l = opened(FORMAT_V48);
    for h in ["h1", "h2", "h3", "h4", "h5", "h6", "h7"] {
        flip(&mut l, h);
    }
    let s = fold(&l.0);
    let f = &s.check_flips[0];
    assert_eq!(f.flips, 7);
    assert_eq!(f.heads, vec!["h3", "h4", "h5", "h6", "h7"]);
}

#[test]
fn before_format_48_nothing_is_counted() {
    let mut l = opened(FORMAT_V47);
    flip(&mut l, "h1");
    flip(&mut l, "h2");
    l.tracker(status(PrChecks::Red));
    l.tracker(failed("h3"));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.check_flips.is_empty());
    assert!(
        s.items[&id("r1")]
            .check_failures
            .iter()
            .all(|f| !f.flipped && f.flips == 0)
    );
}

#[test]
fn past_the_cap_the_check_that_went_longest_without_a_flip_goes() {
    let mut s = State::default();
    for n in 0..crate::work::MAX_CHECK_FLIPS as u64 {
        s.count_flip(n, &felix(), format!("check-{n}"), "h1");
    }
    // check-0 flips again, so check-1 is now the oldest.
    s.count_flip(1000, &felix(), "check-0".into(), "h2");
    s.count_flip(1001, &felix(), "new".into(), "h1");
    assert_eq!(s.check_flips.len(), crate::work::MAX_CHECK_FLIPS);
    assert!(s.check_flips.iter().all(|f| f.check != "check-1"));
    assert_eq!(s.check_flips.last().unwrap().check, "new");
    let zero = s.check_flips.iter().find(|f| f.check == "check-0").unwrap();
    assert_eq!(zero.flips, 2);
}

#[test]
fn a_fix_whose_failure_flipped_uses_no_try() {
    let mut l = opened(FORMAT_V48);
    flip(&mut l, "h1");
    let s = fold(&l.0);
    assert_eq!(fix_checks(&s).len(), 1);
    assert_eq!(s.fix_check_tries(&id("r1"), PR, "lint"), 0);
    l.tracker(status(PrChecks::Red));
    l.tracker(failed("h2"));
    let s = fold(&l.0);
    assert_eq!(s.fix_check_tries(&id("r1"), PR, "lint"), 1);
    // Before 48 every fix is a try.
    let mut l = opened(FORMAT_V47);
    flip(&mut l, "h1");
    assert_eq!(fold(&l.0).fix_check_tries(&id("r1"), PR, "lint"), 1);
}
