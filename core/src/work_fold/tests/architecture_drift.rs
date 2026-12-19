//! Architecture drift (format 62): the tracker's count of what the files
//! leave out, per part, at commits where it held the tree and the index.

use super::*;
use crate::architecture::{DriftCounts, DriftPart, MAX_DRIFT_PARTS};
use crate::work::{FORMAT_V61, FORMAT_V62};

fn felix() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

fn part(name: &str, unlinked: u32, undescribed: u32) -> DriftPart {
    DriftPart {
        part: name.into(),
        counts: DriftCounts {
            unlinked,
            unlinked_calls: u64::from(unlinked) * 3,
            undescribed,
            unbacked: 0,
        },
    }
}

fn drift(commit: char, parts: Vec<DriftPart>) -> WorkRecord {
    WorkRecord::ArchitectureDrift {
        target: felix(),
        commit: commit.to_string().repeat(40),
        tree: "t1".into(),
        index: "i1".into(),
        calls: 1000,
        between: 90,
        parts,
        other: None,
    }
}

fn raised() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V62 });
    l
}

#[test]
fn the_fold_keeps_the_last_record_and_a_trend_of_totals() {
    let mut l = raised();
    l.tracker(drift('a', vec![part("broker", 2, 1), part("client", 1, 0)]));
    l.tracker(drift('b', vec![part("broker", 1, 1)]));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let d = s.architecture_drift_of(&felix()).unwrap();
    assert_eq!((d.commit.as_str(), d.count), ("b".repeat(40).as_str(), 2));
    assert_eq!(
        (d.totals.unlinked, d.totals.undescribed, d.totals.gate()),
        (1, 1, 2)
    );
    let trend: Vec<u32> = d.points.iter().map(|p| p.totals.gate()).collect();
    assert_eq!(trend, [4, 2]);
}

#[test]
fn only_the_tracker_writes_it_once_per_commit_and_only_on_a_change() {
    let mut l = raised();
    l.agent("w1", drift('a', vec![part("broker", 2, 1)]));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.person(drift('a', vec![part("broker", 2, 1)]));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.tracker(drift('a', vec![part("broker", 2, 1)]));
    l.tracker(drift('a', vec![part("broker", 3, 1)]));
    assert_eq!(
        last_rejection(&l),
        Some(Reject::Duplicate),
        "the same commit"
    );
    l.tracker(drift('b', vec![part("broker", 2, 1)]));
    assert_eq!(
        last_rejection(&l),
        Some(Reject::Duplicate),
        "no count changed"
    );
    l.tracker(drift('B', vec![part("broker", 3, 1)]));
    assert_eq!(last_rejection(&l), Some(Reject::BadArchitecture));
    let s = fold(&l.0);
    assert_eq!(s.architecture_drift_of(&felix()).unwrap().count, 1);
    // Before the raise it is refused.
    let mut old = Log::default();
    old.person(WorkRecord::FormatRaised { to: FORMAT_V61 });
    old.tracker(drift('a', vec![part("broker", 2, 1)]));
    assert_eq!(last_rejection(&old), Some(Reject::Format));
}

#[test]
fn parts_are_sorted_unique_nonzero_and_capped() {
    let mut l = raised();
    l.tracker(drift('a', vec![part("client", 1, 0), part("broker", 1, 0)]));
    assert_eq!(
        last_rejection(&l),
        Some(Reject::BadArchitecture),
        "unsorted"
    );
    l.tracker(drift('a', vec![part("broker", 1, 0), part("broker", 2, 0)]));
    assert_eq!(last_rejection(&l), Some(Reject::BadArchitecture), "twice");
    l.tracker(drift('a', vec![part("broker", 0, 0)]));
    assert_eq!(
        last_rejection(&l),
        Some(Reject::BadArchitecture),
        "all zeros"
    );
    let many: Vec<DriftPart> = (0..=MAX_DRIFT_PARTS)
        .map(|i| part(&format!("p{i:02}"), 1, 0))
        .collect();
    l.tracker(drift('a', many.clone()));
    assert_eq!(last_rejection(&l), Some(Reject::TooLong));
    // `other` only once the cap is full.
    let mut with_other = drift('a', vec![part("broker", 1, 0)]);
    if let WorkRecord::ArchitectureDrift { other, .. } = &mut with_other {
        *other = Some(DriftCounts {
            unlinked: 1,
            ..DriftCounts::default()
        });
    }
    l.tracker(with_other);
    assert_eq!(last_rejection(&l), Some(Reject::BadArchitecture));
    let mut full = drift('a', many[..MAX_DRIFT_PARTS].to_vec());
    if let WorkRecord::ArchitectureDrift { other, .. } = &mut full {
        *other = Some(DriftCounts {
            unlinked: 7,
            ..DriftCounts::default()
        });
    }
    l.tracker(full);
    let s = fold(&l.0);
    let d = s.architecture_drift_of(&felix()).unwrap();
    assert_eq!(d.totals.unlinked, MAX_DRIFT_PARTS as u32 + 7);
}

#[test]
fn the_trend_keeps_the_last_ninety() {
    let mut l = raised();
    for i in 0..100u32 {
        let commit = format!("{i:040x}");
        l.tracker(WorkRecord::ArchitectureDrift {
            target: felix(),
            commit,
            tree: "t".into(),
            index: "i".into(),
            calls: 10,
            between: 2,
            parts: vec![part("broker", i + 1, 0)],
            other: None,
        });
    }
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let d = s.architecture_drift_of(&felix()).unwrap();
    assert_eq!((d.count, d.points.len()), (100, MAX_DRIFT_POINTS));
    assert_eq!(d.points[0].totals.unlinked, 11);
}

// The station: a rise above the count at the last pass opens a pass.

const DAY: u64 = 86_400_000;

fn asked() -> WorkRecord {
    WorkRecord::ArchitectureRequested {
        target: felix(),
        reason: crate::work::ArchitectureReason::Asked,
        commit: None,
    }
}

fn at(l: &mut Log, at_ms: u64) {
    l.0.last_mut().unwrap().1.at_ms = at_ms;
}

fn passes(s: &State) -> Vec<&Item> {
    s.open_architecture().collect()
}

/// Claims and completes the one open pass.
fn finish(l: &mut Log) {
    let id = passes(&fold(&l.0))[0].id.clone();
    l.agent("w1", claimed(id.as_str(), 1));
    l.agent("w1", done(id.as_str(), 1, 0));
}

/// A log whose pass closed with `broker` at 2 links and 1 file (gate 3).
fn swept_at_three() -> Log {
    let mut l = raised();
    l.person(asked());
    l.tracker(drift('a', vec![part("broker", 2, 1)]));
    finish(&mut l);
    l
}

#[test]
fn a_rise_opens_a_drift_pass_naming_the_parts_that_rose() {
    let mut l = raised();
    // No pass has closed yet: nothing to measure a rise from.
    l.tracker(drift('a', vec![part("broker", 2, 1)]));
    l.tracker(drift('b', vec![part("broker", 9, 1)]));
    assert!(passes(&fold(&l.0)).is_empty());

    let mut l = swept_at_three();
    let s = fold(&l.0);
    let scope = s.architecture_scope(&felix()).unwrap();
    assert_eq!(scope.swept.as_ref().unwrap().gate, 3);
    // A fall opens nothing.
    l.tracker(drift('b', vec![part("broker", 1, 1)]));
    assert!(passes(&fold(&l.0)).is_empty());
    // Back to the swept count opens nothing either.
    l.tracker(drift('c', vec![part("broker", 2, 1)]));
    assert!(passes(&fold(&l.0)).is_empty());
    // A rise past it does, for the part that rose.
    l.tracker(drift('d', vec![part("broker", 2, 1), part("client", 1, 0)]));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let pass = passes(&s);
    assert_eq!(pass.len(), 1);
    let note = pass[0].architecture.as_ref().unwrap();
    assert_eq!(note.reason, crate::work::ArchitectureReason::Drift);
    assert_eq!(note.commit, Some("d".repeat(40)));
    assert_eq!(note.rose, ["client"]);
    assert_eq!(pass[0].tier, Some(TIERS - 1));
}

#[test]
fn drift_opens_at_most_one_pass_a_day() {
    let mut l = swept_at_three();
    l.tracker(drift('b', vec![part("broker", 3, 1)]));
    at(&mut l, 10 * DAY);
    finish(&mut l);
    // Closed at a gate of 4; a rise within the day waits.
    l.tracker(drift('c', vec![part("broker", 4, 1)]));
    at(&mut l, 10 * DAY + 1000);
    assert!(passes(&fold(&l.0)).is_empty());
    // A day on, the next rise opens one.
    l.tracker(drift('d', vec![part("broker", 5, 1)]));
    at(&mut l, 11 * DAY);
    assert_eq!(passes(&fold(&l.0)).len(), 1);
}

#[test]
fn the_station_off_or_full_opens_no_drift_pass() {
    let mut l = swept_at_three();
    l.person(WorkRecord::ArchitectureSet {
        target: felix(),
        every_days: None,
        off: true,
    });
    l.tracker(drift('b', vec![part("broker", 5, 1)]));
    assert!(passes(&fold(&l.0)).is_empty());

    let mut l = swept_at_three();
    for n in 0..crate::work::MAX_OPEN_ARCHITECTURE {
        l.tracker(WorkRecord::ArchitectureRequested {
            target: Target {
                source: "github".into(),
                repo: format!("o/r{n}"),
            },
            reason: crate::work::ArchitectureReason::Missing,
            commit: Some("a".repeat(40)),
        });
    }
    l.tracker(drift('b', vec![part("broker", 5, 1)]));
    let s = fold(&l.0);
    // The drift itself stands; the pass waits for the next rise.
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.architecture_drift_of(&felix()).unwrap().totals.gate(), 6);
    assert!(s.architecture_scope(&felix()).unwrap().open.is_none());
}

#[test]
fn no_record_may_ask_for_a_drift_pass() {
    let mut l = raised();
    for by in ["tracker", "person"] {
        let rec = WorkRecord::ArchitectureRequested {
            target: felix(),
            reason: crate::work::ArchitectureReason::Drift,
            commit: Some("a".repeat(40)),
        };
        if by == "tracker" {
            l.tracker(rec);
        } else {
            l.person(rec);
        }
        assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    }
}
