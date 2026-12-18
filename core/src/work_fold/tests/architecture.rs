//! The architecture station (format 54): ingest asks for a first draft or a
//! sweep, a person for a review, and the fold opens one pass a repo at a time.

use super::*;
use crate::work::{ArchitectureReason, FORMAT_V53, FORMAT_V54, MAX_ARCHITECTURE_EVERY_DAYS};

const A: &str = "GetFelix/kbl";
const B: &str = "GetFelix/felix";
const DAY: u64 = 86_400_000;

fn target(repo: &str) -> Target {
    Target {
        source: "github".into(),
        repo: repo.into(),
    }
}

fn head(c: char) -> Option<String> {
    Some(c.to_string().repeat(40))
}

fn asked(repo: &str, reason: ArchitectureReason, commit: Option<String>) -> WorkRecord {
    WorkRecord::ArchitectureRequested {
        target: target(repo),
        reason,
        commit,
    }
}

fn set(repo: &str, every_days: Option<u32>, off: bool) -> WorkRecord {
    WorkRecord::ArchitectureSet {
        target: target(repo),
        every_days,
        off,
    }
}

fn raised() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V54 });
    l
}

/// Moves the last record to `at_ms`.
fn at(l: &mut Log, at_ms: u64) {
    l.0.last_mut().unwrap().1.at_ms = at_ms;
}

/// What the fold said to the last record: none when it took it.
fn said(l: &Log) -> Option<Reject> {
    let last = l.0.last().unwrap().0;
    fold(&l.0)
        .rejections
        .last()
        .filter(|r| r.offset == last)
        .map(|r| r.why)
}

fn open(s: &State) -> Vec<&Item> {
    s.open_architecture().collect()
}

/// Claims and completes the one open pass.
fn finish(l: &mut Log) {
    let id = open(&fold(&l.0))[0].id.clone();
    l.agent("w1", claimed(id.as_str(), 1));
    l.agent("w1", done(id.as_str(), 1, 0));
}

#[test]
fn a_repo_with_no_files_gets_one_first_draft() {
    let mut l = raised();
    l.tracker(asked(A, ArchitectureReason::Missing, head('a')));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let pass = open(&s);
    assert_eq!(pass.len(), 1);
    let it = pass[0];
    assert_eq!(it.work, WorkKind::Architecture);
    assert!(it.accepted);
    assert_eq!(it.tier, Some(TIERS - 1));
    assert_eq!(it.target, Some(target(A)));
    assert_eq!(it.title, "Draft the architecture files for GetFelix/kbl");
    let note = it.architecture.as_ref().unwrap();
    assert_eq!(note.reason, ArchitectureReason::Missing);
    assert_eq!(note.commit, head('a'));
    assert!(s.budgets.contains_key(&it.id));
    // The same request while it is open, and again after it closes: one draft.
    l.tracker(asked(A, ArchitectureReason::Missing, head('b')));
    assert_eq!(said(&l), Some(Reject::Duplicate));
    finish(&mut l);
    l.tracker(asked(A, ArchitectureReason::Missing, head('c')));
    assert_eq!(said(&l), Some(Reject::Duplicate));
    let s = fold(&l.0);
    assert!(open(&s).is_empty());
    let scope = s.architecture_scope(&target(A)).unwrap();
    assert!(scope.drafted);
    assert!(scope.open.is_none());
    assert_eq!(
        scope.last.as_ref(),
        Some(
            &s.items
                .values()
                .find(|i| i.work == WorkKind::Architecture)
                .unwrap()
                .id
        )
    );
}

#[test]
fn the_first_sweep_ask_starts_the_clock_and_opens_nothing() {
    let mut l = raised();
    l.tracker(asked(A, ArchitectureReason::Sweep, head('a')));
    at(&mut l, DAY);
    assert_eq!(said(&l), None);
    let s = fold(&l.0);
    assert!(open(&s).is_empty(), "no pass opens on first sight");
    let scope = s.architecture_scope(&target(A)).unwrap();
    assert_eq!(scope.first_seen_ms, Some(DAY));
    assert_eq!(scope.last_opened_ms, None);
    assert_eq!(scope.next_sweep_ms(), Some(8 * DAY));
    // Every repo the raise finds waits its own interval.
    l.tracker(asked(B, ArchitectureReason::Sweep, head('a')));
    at(&mut l, 2 * DAY);
    assert_eq!(said(&l), None);
    assert!(open(&fold(&l.0)).is_empty());
    // Not due until an interval after it was first seen, and the head it
    // saw is not news.
    l.tracker(asked(A, ArchitectureReason::Sweep, head('b')));
    at(&mut l, 8 * DAY - 1);
    assert_eq!(said(&l), Some(Reject::NotDue));
    l.tracker(asked(A, ArchitectureReason::Sweep, head('a')));
    at(&mut l, 9 * DAY);
    assert_eq!(said(&l), Some(Reject::Duplicate));
    l.tracker(asked(A, ArchitectureReason::Sweep, head('b')));
    at(&mut l, 8 * DAY);
    assert_eq!(said(&l), None);
    assert_eq!(open(&fold(&l.0)).len(), 1);
}

#[test]
fn a_draft_and_a_review_are_not_held_back_by_the_clock() {
    let mut l = raised();
    l.tracker(asked(A, ArchitectureReason::Missing, head('a')));
    assert_eq!(said(&l), None);
    assert_eq!(open(&fold(&l.0)).len(), 1);
    l.person(asked(B, ArchitectureReason::Asked, None));
    assert_eq!(said(&l), None);
    assert_eq!(open(&fold(&l.0)).len(), 2);
}

#[test]
fn a_sweep_opens_once_the_interval_ran_out_and_the_head_moved() {
    let mut l = raised();
    l.tracker(asked(A, ArchitectureReason::Sweep, head('a')));
    at(&mut l, DAY);
    assert_eq!(said(&l), None);
    l.tracker(asked(A, ArchitectureReason::Sweep, head('b')));
    at(&mut l, 8 * DAY);
    assert_eq!(said(&l), None);
    finish(&mut l);
    // Six days on: not due yet.
    l.tracker(asked(A, ArchitectureReason::Sweep, head('c')));
    at(&mut l, 15 * DAY - 1);
    assert_eq!(said(&l), Some(Reject::NotDue));
    // Seven days on, at the head the last one read: nothing moved.
    l.tracker(asked(A, ArchitectureReason::Sweep, head('b')));
    at(&mut l, 16 * DAY);
    assert_eq!(said(&l), Some(Reject::Duplicate));
    l.tracker(asked(A, ArchitectureReason::Sweep, head('c')));
    at(&mut l, 16 * DAY);
    assert_eq!(said(&l), None);
    let s = fold(&l.0);
    let pass = open(&s);
    assert_eq!(pass.len(), 1);
    assert_eq!(
        pass[0].title,
        "Bring the architecture files up to date on GetFelix/kbl"
    );
    assert_eq!(
        s.architecture_scope(&target(A)).unwrap().last_commit,
        head('c')
    );
    // A sweep needs the head it is for, and a head is a hash.
    l.tracker(asked(B, ArchitectureReason::Sweep, None));
    assert_eq!(said(&l), Some(Reject::MissingField));
    l.tracker(asked(B, ArchitectureReason::Sweep, Some("main".into())));
    assert_eq!(said(&l), Some(Reject::BadArchitecture));
    assert!(
        fold(&l.0).architecture_scope(&target(B)).is_none(),
        "a refusal leaves no scope"
    );
}

#[test]
fn a_person_sets_the_interval_and_turns_the_station_off_but_can_still_ask() {
    let mut l = raised();
    l.person(set(A, Some(2), false));
    l.tracker(asked(A, ArchitectureReason::Sweep, head('a')));
    at(&mut l, DAY);
    l.tracker(asked(A, ArchitectureReason::Sweep, head('b')));
    at(&mut l, 3 * DAY);
    assert_eq!(said(&l), None, "two days is the interval now");
    finish(&mut l);

    l.person(set(A, None, true));
    l.tracker(asked(A, ArchitectureReason::Sweep, head('c')));
    at(&mut l, 30 * DAY);
    assert_eq!(said(&l), Some(Reject::StationOff));
    l.tracker(asked(B, ArchitectureReason::Missing, head('c')));
    assert_eq!(said(&l), None, "off is per repo");
    l.person(asked(A, ArchitectureReason::Asked, None));
    assert_eq!(said(&l), None);
    let s = fold(&l.0);
    let mine = open(&s)
        .into_iter()
        .find(|i| i.target == Some(target(A)))
        .unwrap();
    assert_eq!(mine.title, "Review the architecture files of GetFelix/kbl");
    assert_eq!(
        mine.tier,
        Some(TIERS - 2),
        "a person's ask goes ahead of a sweep"
    );

    for bad in [Some(0), Some(MAX_ARCHITECTURE_EVERY_DAYS + 1)] {
        l.person(set(A, bad, false));
        assert_eq!(said(&l), Some(Reject::BadArchitecture));
    }
}

#[test]
fn only_ingest_finds_and_only_a_person_asks() {
    let mut l = raised();
    l.agent("w1", asked(A, ArchitectureReason::Missing, head('a')));
    assert_eq!(said(&l), Some(Reject::ActorNotAllowed));
    l.person(asked(A, ArchitectureReason::Sweep, head('a')));
    assert_eq!(said(&l), Some(Reject::ActorNotAllowed));
    l.tracker(asked(A, ArchitectureReason::Asked, None));
    assert_eq!(said(&l), Some(Reject::ActorNotAllowed));
    l.tracker(set(A, Some(3), false));
    assert_eq!(said(&l), Some(Reject::ActorNotAllowed));
    // No generic route opens one.
    l.person(proposed("x1", None, "k", WorkKind::Architecture));
    assert_eq!(said(&l), Some(Reject::FeatureItem));
}

#[test]
fn the_station_waits_for_format_54() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V53 });
    l.tracker(asked(A, ArchitectureReason::Missing, head('a')));
    assert_eq!(said(&l), Some(Reject::Format));
    l.person(set(A, Some(3), false));
    assert_eq!(said(&l), Some(Reject::Format));
}

#[test]
fn no_more_than_the_cap_are_open_at_once() {
    let mut l = raised();
    for n in 0..crate::work::MAX_OPEN_ARCHITECTURE {
        l.tracker(asked(
            &format!("o/r{n}"),
            ArchitectureReason::Missing,
            head('a'),
        ));
    }
    assert_eq!(said(&l), None);
    l.tracker(asked("o/last", ArchitectureReason::Missing, head('a')));
    assert_eq!(said(&l), Some(Reject::LimitReached));
}
