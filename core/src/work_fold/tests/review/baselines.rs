//! Revert and rework baselines: per lane and per station, of the merges
//! whose days have passed, the share reverted and the share a later merge in
//! the repo changed again.

use super::auto_merge::{merge, ready_root, rules};
use super::*;
use crate::work::{FORMAT_V57, Lane};

const DAY: u64 = 86_400_000;

/// Moves every record from `at` on to `day` days in, keeping their order.
fn from_day(l: &mut Log, at: usize, day: u64) {
    for (o, r) in l.0.iter_mut().skip(at) {
        r.at_ms = day * DAY + *o * 10;
    }
}

#[test]
fn a_lane_counts_its_settled_merges_reverted_and_reworked_within_the_days() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V57 });
    l.person(rules(Lane::Low));
    // Each root is worked and merged on its day, in order.
    let on = |l: &mut Log, n: u32, path: &str, day: u64| {
        let at = l.0.len();
        ready_root(l, n, path);
        merge(l, n);
        from_day(l, at, day);
    };
    on(&mut l, 1, "docs/a.md", 1);
    on(&mut l, 3, "src/x.rs", 2);
    // Two days after r1, r2 changes the same file: r1 was reworked.
    on(&mut l, 2, "docs/a.md", 3);
    let at = l.0.len();
    l.tracker(WorkRecord::Reverted {
        item: id("r3"),
        pr: "GetFelix/felix#9".into(),
    });
    from_day(&mut l, at, 5);
    on(&mut l, 5, "docs/b.md", 10);
    // Twenty days later is past the 14.
    on(&mut l, 6, "docs/b.md", 30);
    // Too recent to say.
    on(&mut l, 4, "src/y.rs", 40);
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);

    let b = s.baselines(0, 45 * DAY, 14);
    let lane = |lane: Lane| {
        b.lanes
            .iter()
            .find(|c| c.lane == lane)
            .unwrap()
            .counts
            .clone()
    };
    let low = lane(Lane::Low);
    assert_eq!(
        (low.settled, low.reverted, low.reworked, low.pending),
        (4, 0, 1, 0)
    );
    let high = lane(Lane::High);
    assert_eq!(
        (high.settled, high.reverted, high.reworked, high.pending),
        (1, 1, 0, 1)
    );
    let fix = &b
        .stations
        .iter()
        .find(|c| c.work == WorkKind::Fix)
        .unwrap()
        .counts;
    assert_eq!(
        (fix.settled, fix.reverted, fix.reworked, fix.pending),
        (5, 1, 1, 1)
    );
    assert_eq!(b.reworked.len(), 1);
    let r = &b.reworked[0];
    assert_eq!((r.root.as_str(), r.by.as_str()), ("r1", "r2"));
    assert_eq!(r.paths, ["docs/a.md"]);
    assert!((2 * DAY..3 * DAY).contains(&r.after_ms), "{}", r.after_ms);

    // A shorter count reads r1's rework as past it, and the revert three
    // days after r3 as past two.
    let b = s.baselines(0, 45 * DAY, 1);
    assert_eq!(b.lanes.iter().map(|c| c.counts.reworked).sum::<u64>(), 0);
    assert_eq!(b.lanes.iter().map(|c| c.counts.reverted).sum::<u64>(), 0);
    // A window that holds only r6 and r4.
    let b = s.baselines(20 * DAY, 45 * DAY, 14);
    let settled: u64 = b.lanes.iter().map(|c| c.counts.settled).sum();
    let pending: u64 = b.lanes.iter().map(|c| c.counts.pending).sum();
    assert_eq!((settled, pending), (1, 1));
}

/// The merged roots the architecture's hotspots read: their paths, reverts
/// and follow-ups, with a follow-up meaning what the baselines call rework.
#[test]
fn the_roots_a_repo_merged_carry_their_paths_reverts_and_follow_ups() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V57 });
    l.person(rules(Lane::Low));
    let on = |l: &mut Log, n: u32, path: &str, day: u64| {
        let at = l.0.len();
        ready_root(l, n, path);
        merge(l, n);
        from_day(l, at, day);
    };
    on(&mut l, 1, "docs/a.md", 1);
    on(&mut l, 2, "docs/a.md", 3);
    on(&mut l, 3, "src/x.rs", 4);
    let at = l.0.len();
    l.tracker(WorkRecord::Reverted {
        item: id("r3"),
        pr: "GetFelix/felix#9".into(),
    });
    from_day(&mut l, at, 5);
    on(&mut l, 4, "src/x.rs", 30);
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);

    let follow = s.merges_with_followups("GetFelix/felix", 0, 45 * DAY, 14);
    assert_eq!(
        follow
            .iter()
            .map(|(r, by)| (r.as_str(), by.as_ref().map(ItemId::as_str)))
            .collect::<Vec<_>>(),
        [("r1", Some("r2")), ("r2", None), ("r3", None), ("r4", None)]
    );
    let (done, omitted) = s.architecture_done("GetFelix/felix", 0, 10 * DAY, |_| None);
    assert_eq!(omitted, 0);
    let by = |n: &str| done.iter().find(|d| d.item.as_str() == n).unwrap();
    assert_eq!(done.len(), 3);
    assert!(by("r1").followed_up);
    assert_eq!(by("r1").paths, ["docs/a.md"]);
    assert!(by("r3").reverted && !by("r3").followed_up);
    assert!(
        s.architecture_done("GetFelix/other", 0, 45 * DAY, |_| None)
            .0
            .is_empty()
    );
}
