//! Architecture history (format 58): the tracker's record of each change to
//! a repo's architecture files, chained by digest, with the roots merged
//! since the change before.

use super::*;
use crate::architecture::{Architecture, diff, parse};
use crate::work::{FORMAT_V57, FORMAT_V58};

fn felix() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

fn tree(parts: &[&str]) -> Architecture {
    let mut yaml = String::from("format: kbl-architecture/1\nname: Felix\nelements:\n");
    for p in parts {
        yaml.push_str(&format!(
            "  - kind: container\n    id: {p}\n    name: {p}\n    path: {p}/\n"
        ));
    }
    parse(&[("felix.yaml".into(), yaml)]).0
}

fn changed(
    commit: char,
    from: Option<&str>,
    to: Option<&str>,
    old: &Architecture,
    new: &Architecture,
) -> WorkRecord {
    WorkRecord::ArchitectureChanged {
        target: felix(),
        commit: commit.to_string().repeat(40),
        from_digest: from.map(str::to_owned),
        digest: to.map(str::to_owned),
        delta: diff(old, new),
    }
}

fn raised() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V58 });
    l
}

#[test]
fn the_first_record_is_the_baseline_and_each_next_starts_from_the_last() {
    let mut l = raised();
    let (a, b) = (tree(&["broker"]), tree(&["broker", "client"]));
    l.tracker(changed('a', None, Some("d1"), &Architecture::default(), &a));
    l.tracker(changed('b', Some("d1"), Some("d2"), &a, &b));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let h = s.architecture_history(&felix()).unwrap();
    assert_eq!((h.digest.as_deref(), h.count), (Some("d2"), 2));
    assert_eq!(h.changes[0].counts.added, 2, "the system and broker");
    assert_eq!(h.changes[1].counts.added, 1);
    assert!(h.changes[0].roots.is_empty());
}

#[test]
fn a_record_twice_or_out_of_order_is_refused() {
    let mut l = raised();
    let (a, b) = (tree(&["broker"]), tree(&["broker", "client"]));
    l.tracker(changed('a', None, Some("d1"), &Architecture::default(), &a));
    l.tracker(changed('a', None, Some("d1"), &Architecture::default(), &a));
    assert_eq!(last_rejection(&l), Some(Reject::Duplicate));
    l.tracker(changed('b', Some("d0"), Some("d2"), &a, &b));
    assert_eq!(last_rejection(&l), Some(Reject::StaleTree));
    l.tracker(changed('b', Some("d1"), Some("d1"), &a, &b));
    assert_eq!(last_rejection(&l), Some(Reject::Duplicate));
    l.tracker(changed('B', Some("d1"), Some("d2"), &a, &b));
    assert_eq!(last_rejection(&l), Some(Reject::BadArchitecture));
    l.agent("w1", changed('b', Some("d1"), Some("d2"), &a, &b));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.person(changed('b', Some("d1"), Some("d2"), &a, &b));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    // Files removed and then back.
    l.tracker(changed('c', Some("d1"), None, &a, &Architecture::default()));
    l.tracker(changed('d', None, Some("d3"), &Architecture::default(), &b));
    let s = fold(&l.0);
    assert_eq!(s.architecture_history(&felix()).unwrap().count, 3);
    // Before the raise it is refused.
    let mut old = Log::default();
    old.person(WorkRecord::FormatRaised { to: FORMAT_V57 });
    old.tracker(changed('a', None, Some("d1"), &Architecture::default(), &a));
    assert_eq!(last_rejection(&old), Some(Reject::Format));
}

#[test]
fn a_change_names_the_roots_merged_since_the_one_before() {
    let mut l = raised();
    let (a, b) = (tree(&["broker"]), tree(&["broker", "client"]));
    l.tracker(changed('a', None, Some("d1"), &Architecture::default(), &a));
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
            pr: Some("GetFelix/felix#9".into()),
        },
    );
    l.agent("w1", done("r1", 1, 0));
    let mut snap = snapshot("GetFelix/felix#9", PrChecks::Green, PrReview::Approved);
    snap.phase = PrPhase::Merged;
    l.tracker(pr_status("r1", snap));
    l.tracker(changed('b', Some("d1"), Some("d2"), &a, &b));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let h = s.architecture_history(&felix()).unwrap();
    assert_eq!(h.changes[1].roots, [id("r1")]);
    // A push with no merge since names none.
    l.tracker(changed('c', Some("d2"), Some("d3"), &b, &a));
    let s = fold(&l.0);
    assert!(
        s.architecture_history(&felix()).unwrap().changes[2]
            .roots
            .is_empty()
    );
}

#[test]
fn a_repo_keeps_its_last_changes() {
    let mut l = raised();
    let (a, b) = (tree(&["broker"]), tree(&["broker", "client"]));
    l.tracker(changed('a', None, Some("d0"), &Architecture::default(), &a));
    for n in 1..=crate::work_fold::MAX_ARCHITECTURE_CHANGES {
        let (old, new) = if n % 2 == 1 { (&a, &b) } else { (&b, &a) };
        let from = format!("d{}", n - 1);
        let to = format!("d{n}");
        l.tracker(changed('b', Some(&from), Some(&to), old, new));
    }
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let h = s.architecture_history(&felix()).unwrap();
    assert_eq!(h.changes.len(), crate::work_fold::MAX_ARCHITECTURE_CHANGES);
    assert_eq!(
        h.count as usize,
        crate::work_fold::MAX_ARCHITECTURE_CHANGES + 1
    );
}
