//! Auto-merge for the low lane: the gate a person turns it on through, the
//! roots it would merge, the tracker's record of a merge, and the kill
//! switch that turns it off and stops the line.

use super::*;
use crate::work::{FORMAT_V56, FORMAT_V57, Lane, LaneRule, MainState, Target};
use crate::work_fold::{LineCause, TripWhy};

fn felix() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

fn pr_of(n: u32) -> String {
    format!("GetFelix/felix#{n}")
}

fn head_of(n: u32) -> String {
    format!("{n:040x}")
}

pub(super) fn rules(docs: Lane) -> WorkRecord {
    WorkRecord::LanesSet {
        target: felix(),
        rules: vec![LaneRule {
            paths: vec!["docs/".into()],
            labels: vec![],
            elements: vec![],
            lane: docs,
        }],
        default: Some(Lane::High),
    }
}

fn status(n: u32, phase: PrPhase) -> WorkRecord {
    WorkRecord::PrStatus {
        item: id(&format!("r{n}")),
        status: PrSnapshot {
            pr: pr_of(n),
            phase,
            review: PrReview::Unreviewed,
            checks: PrChecks::Green,
            failing: None,
            mergeable: None,
            merged_as: None,
        },
    }
}

/// Root `r{n}` worked by w1, its request green with a merge verdict from w3
/// and changes under `path`: `merge_ready`, not merged.
pub(super) fn ready_root(l: &mut Log, n: u32, path: &str) {
    let (root, review) = (format!("r{n}"), format!("v{n}"));
    l.tracker(WorkRecord::Imported {
        item: id(&root),
        source: "github".into(),
        upstream_id: pr_of(n),
        title: format!("bug {n}"),
        labels: vec![],
        milestone: None,
        outside: false,
    });
    l.person(WorkRecord::Accepted {
        item: id(&root),
        tier: None,
        triage_skipped: None,
        admitted_by: None,
    });
    l.agent("w1", claimed(&root, 1));
    l.agent(
        "w1",
        WorkRecord::Progress {
            item: id(&root),
            attempt: 1,
            note: text("fixed"),
            branch: None,
            pr: Some(pr_of(n)),
        },
    );
    l.agent("w1", done(&root, 1, 0));
    l.tracker(status(n, PrPhase::Open));
    l.tracker(WorkRecord::CheckEvidence {
        item: id(&root),
        pr: pr_of(n),
        head: head_of(n),
        checks: vec![CheckRun {
            name: "test".into(),
            result: CheckResult::Passed,
            url: "https://github.com/GetFelix/felix/runs/1".into(),
        }],
    });
    l.tracker(WorkRecord::Proposed {
        item: id(&review),
        parent: Some(id(&root)),
        key: key(&review),
        work: WorkKind::Review,
        title: format!("review {review}"),
        review: Some(ReviewSpec {
            pass: ReviewPass::Final,
            tier: "deep".into(),
            pr: pr_of(n),
        }),
    });
    l.agent("w3", claimed(&review, 1));
    l.agent(
        "w3",
        WorkRecord::ReviewVerdict {
            item: id(&review),
            attempt: 1,
            verdict: MergeVerdict::Merge,
            why: "reads fine".into(),
            head: None,
        },
    );
    l.agent("w3", done(&review, 1, 0));
    l.tracker(WorkRecord::PrChanges {
        item: id(&root),
        pr: pr_of(n),
        head: head_of(n),
        paths: vec![path.into()],
        truncated: false,
        labels: vec![],
    });
}

pub(super) fn merge(l: &mut Log, n: u32) {
    l.tracker(status(n, PrPhase::Merged));
    l.tracker(WorkRecord::Closed {
        item: id(&format!("r{n}")),
        why: CloseWhy::Merged,
    });
}

/// Format 57, docs low, and `merges` low-lane roots merged with nothing
/// against them.
fn with_merges(merges: u32) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V57 });
    l.person(rules(Lane::Low));
    for n in 1..=merges {
        ready_root(&mut l, n, "docs/a.md");
        merge(&mut l, n);
    }
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    l
}

fn set(on: bool) -> WorkRecord {
    WorkRecord::AutoMergeSet {
        target: felix(),
        on,
    }
}

fn started(n: u32) -> WorkRecord {
    WorkRecord::AutoMergeStarted {
        item: id(&format!("r{n}")),
        pr: pr_of(n),
        head: head_of(n),
    }
}

/// The gate's count reached, auto-merge on, and root r100 ready in docs.
fn on_with_ready() -> Log {
    let mut l = with_merges(crate::work::LANE_GATE_MERGES as u32);
    l.person(set(true));
    ready_root(&mut l, 100, "docs/b.md");
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    l
}

#[test]
fn a_person_turns_it_on_only_through_an_open_gate() {
    let mut l = with_merges(crate::work::LANE_GATE_MERGES as u32 - 1);
    l.person(set(true));
    assert_eq!(last(&l), Some(Reject::GateClosed));
    ready_root(&mut l, 99, "docs/a.md");
    merge(&mut l, 99);
    l.agent("w1", set(true));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.person(set(true));
    let s = state(&l);
    assert!(s.rejections.len() == 2, "{:?}", s.rejections);
    let a = s.auto_merge(&felix()).unwrap();
    assert!(a.on);
    assert_eq!(a.rules, Some(s.lanes_for(&felix()).unwrap().version));
    l.person(set(true));
    assert_eq!(last(&l), Some(Reject::NoChange));
    l.person(set(false));
    assert!(!state(&l).auto_merge(&felix()).unwrap().on);
    // Before the raise it is refused.
    let mut old = Log::default();
    old.person(WorkRecord::FormatRaised { to: FORMAT_V56 });
    old.person(set(false));
    assert_eq!(last(&old), Some(Reject::Format));
}

#[test]
fn a_low_ready_root_is_due_and_the_tracker_records_its_merge() {
    let mut l = on_with_ready();
    let s = state(&l);
    assert_eq!(
        s.auto_merges_due(),
        [(id("r100"), pr_of(100), head_of(100))]
    );
    l.agent("w1", started(100));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.person(started(100));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    let mut wrong = started(100);
    if let WorkRecord::AutoMergeStarted { head, .. } = &mut wrong {
        *head = head_of(7);
    }
    l.tracker(wrong);
    assert_eq!(last(&l), Some(Reject::NotDueToMerge));
    l.tracker(started(100));
    l.tracker(started(100));
    assert_eq!(last(&l), Some(Reject::Duplicate));
    let s = state(&l);
    assert!(s.auto_merges_due().is_empty(), "started once");
    // Still ready, with its start recorded, so the merge can be asked again.
    assert_eq!(
        s.auto_merge_ready(&id("r100")),
        Some((pr_of(100), head_of(100), true))
    );
    merge(&mut l, 100);
    let s = state(&l);
    assert!(s.auto_merged(&id("r100")));
    // A person's merge is not an auto-merge.
    assert!(!s.auto_merged(&id("r1")));
}

#[test]
fn nothing_is_due_off_medium_stopped_or_under_new_rules() {
    // Off.
    let mut l = on_with_ready();
    l.person(set(false));
    assert!(state(&l).auto_merges_due().is_empty());
    // Medium.
    let mut l = on_with_ready();
    ready_root(&mut l, 101, "src/a.rs");
    let due = state(&l).auto_merges_due();
    assert_eq!(due.len(), 1, "{due:?}");
    l.tracker(started(101));
    assert_eq!(last(&l), Some(Reject::NotDueToMerge));
    // A stopped line.
    let mut l = on_with_ready();
    l.person(WorkRecord::LineStopped {
        target: felix(),
        reason: "main is broken".into(),
        fix: None,
    });
    assert!(state(&l).auto_merges_due().is_empty());
    l.tracker(started(100));
    assert_eq!(last(&l), Some(Reject::NotDueToMerge));
    // New rules, even the same lane for docs, wait for a person.
    let mut l = on_with_ready();
    l.person(WorkRecord::LanesSet {
        target: felix(),
        rules: vec![LaneRule {
            paths: vec!["docs/".into(), "*.md".into()],
            labels: vec![],
            elements: vec![],
            lane: Lane::Low,
        }],
        default: Some(Lane::High),
    });
    assert!(state(&l).auto_merges_due().is_empty());
}

fn auto_merged_100() -> Log {
    let mut l = on_with_ready();
    l.tracker(started(100));
    merge(&mut l, 100);
    assert!(state(&l).auto_merged(&id("r100")));
    l
}

#[test]
fn a_revert_of_an_auto_merge_turns_it_off_and_stops_the_line() {
    let mut l = auto_merged_100();
    let at = l.tracker(WorkRecord::Reverted {
        item: id("r100"),
        pr: pr_of(200),
    });
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let a = s.auto_merge(&felix()).unwrap();
    assert!(!a.on);
    let trip = a.tripped.clone().unwrap();
    assert_eq!(
        (trip.at, trip.item, trip.why),
        (at, id("r100"), TripWhy::Reverted)
    );
    let stop = s.line(&felix()).unwrap().stop.clone().unwrap();
    assert_eq!(stop.cause, LineCause::KillSwitch);
    assert!(stop.reason.contains("was reverted"), "{}", stop.reason);
    // Turning it on again is a person's choice, through the gate, which the
    // revert has shut.
    l.person(set(true));
    assert_eq!(last(&l), Some(Reject::GateClosed));
}

#[test]
fn a_revert_of_a_persons_merge_leaves_auto_merge_on() {
    let mut l = auto_merged_100();
    l.tracker(WorkRecord::Reverted {
        item: id("r1"),
        pr: pr_of(200),
    });
    let s = state(&l);
    assert!(s.auto_merge(&felix()).unwrap().on);
    assert!(s.line(&felix()).is_none_or(|l| l.stop.is_none()));
}

#[test]
fn a_rollback_or_a_red_main_from_an_auto_merge_trips_it() {
    let mut l = auto_merged_100();
    l.tracker(WorkRecord::Deployed {
        item: id("r100"),
        env: "prod".into(),
        sha: "1111111111111111111111111111111111111111".into(),
    });
    l.tracker(WorkRecord::RolledBack {
        item: id("r100"),
        env: "prod".into(),
        sha: "2222222222222222222222222222222222222222".into(),
    });
    let s = state(&l);
    assert_eq!(
        s.auto_merge(&felix())
            .unwrap()
            .tripped
            .as_ref()
            .map(|t| t.why),
        Some(TripWhy::RolledBack)
    );

    // Green, the auto-merge alone, then red.
    let mut l = on_with_ready();
    l.tracker(WorkRecord::MainStatus {
        jobs: Vec::new(),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        head: "a1".into(),
        state: MainState::Green,
        check: None,
        url: None,
        log: None,
    });
    l.tracker(started(100));
    merge(&mut l, 100);
    l.tracker(WorkRecord::MainStatus {
        jobs: Vec::new(),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        head: "b2".into(),
        state: MainState::Red,
        check: Some("ci".into()),
        url: Some("https://example.test/ci".into()),
        log: Some("error".into()),
    });
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(
        s.auto_merge(&felix())
            .unwrap()
            .tripped
            .as_ref()
            .map(|t| t.why),
        Some(TripWhy::BrokeMain)
    );
    assert_eq!(
        s.line(&felix()).unwrap().stop.as_ref().map(|s| s.cause),
        Some(LineCause::KillSwitch)
    );
}
