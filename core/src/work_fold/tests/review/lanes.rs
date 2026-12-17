//! Risk lanes in shadow mode: a person's rules over paths and labels, ingest's
//! changes on the head, the lane the fold reads from them, and what a
//! lane-based merge would have done. Nothing here moves `merge_ready`.

use super::*;
use crate::work::{
    FORMAT_V38, Lane, LaneRule, MAX_CHANGED_PATHS, MAX_LANE_GLOB, MAX_LANE_RULES, Target,
};
use crate::work_fold::{LaneBy, glob_matches};

fn target() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

fn rule(paths: &[&str], labels: &[&str], lane: Lane) -> LaneRule {
    LaneRule {
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        labels: labels.iter().map(|l| (*l).to_owned()).collect(),
        lane,
    }
}

fn lanes(rules: Vec<LaneRule>, default: Option<Lane>) -> WorkRecord {
    WorkRecord::LanesSet {
        target: target(),
        rules,
        default,
    }
}

fn changes(head: &str, paths: &[&str], labels: &[&str]) -> WorkRecord {
    WorkRecord::PrChanges {
        item: id("r1"),
        pr: PR.into(),
        head: head.into(),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        truncated: false,
        labels: labels.iter().map(|l| (*l).to_owned()).collect(),
    }
}

/// Docs are low, the broker is high; anything else takes the default.
fn team_rules() -> WorkRecord {
    lanes(
        vec![
            rule(&["docs/", "**/*.md"], &[], Lane::Low),
            rule(&["src/broker/**"], &["risky"], Lane::High),
            rule(&["src/"], &[], Lane::Medium),
        ],
        Some(Lane::Medium),
    )
}

/// [`at_final`] on format 38 with the team's rules and a merge verdict on
/// `HEAD`, so the request is `merge_ready`.
fn ready() -> Log {
    let mut l = at_final();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V38 });
    l.person(team_rules());
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    assert!(
        state(&l).rejections.is_empty(),
        "{:?}",
        state(&l).rejections
    );
    assert!(state(&l).merge_ready(&id("r1")));
    l
}

fn lane(l: &Log) -> (Lane, LaneBy) {
    let v = state(l).lane(&id("r1")).expect("a root with a request");
    (v.lane, v.why.by)
}

#[test]
fn globs_read_paths_from_the_repo_root() {
    for (glob, path, hit) in [
        ("docs/", "docs/a/b.md", true),
        ("docs/", "docsx/a.md", false),
        ("**/*.md", "README.md", true),
        ("**/*.md", "a/b/c.md", true),
        ("*.md", "a/b.md", false),
        ("src/*.rs", "src/a.rs", true),
        ("src/*.rs", "src/a/b.rs", false),
        ("src/**/test?.rs", "src/x/y/test1.rs", true),
        ("src/**/test?.rs", "src/test12.rs", false),
        ("./", "anything/at/all", true),
        ("Cargo.toml", "Cargo.toml", true),
        ("Cargo.toml", "cargo.toml", false),
        ("a/**/**/b", "a/b", true),
    ] {
        assert_eq!(glob_matches(glob, path), hit, "{glob} on {path}");
    }
}

#[test]
fn the_lane_is_the_highest_any_path_reaches() {
    let mut l = ready();
    l.tracker(changes(HEAD, &["docs/guide.md", "README.md"], &[]));
    assert_eq!(lane(&l), (Lane::Low, LaneBy::Rule));
    // One path in the broker makes the whole request high, whatever else is
    // low; a low rule matching the same path does not lower it.
    l.tracker(changes(
        HEAD,
        &["docs/guide.md", "src/broker/notes.md"],
        &[],
    ));
    let v = state(&l).lane(&id("r1")).unwrap();
    assert_eq!((v.lane, v.why.rule), (Lane::High, Some(1)));
    assert_eq!(v.why.path.as_deref(), Some("src/broker/notes.md"));
    // Paths are read normalised.
    l.tracker(changes(HEAD, &["./docs//a.md", "src/x/../y.rs"], &[]));
    let v = state(&l).lane(&id("r1")).unwrap();
    assert_eq!(
        (v.lane, v.why.path.as_deref()),
        (Lane::Medium, Some("src/y.rs"))
    );
}

#[test]
fn a_path_no_rule_matches_takes_the_default_and_the_default_is_high() {
    let mut l = ready();
    l.tracker(changes(HEAD, &["docs/a.md", "build.rs"], &[]));
    assert_eq!(lane(&l), (Lane::Medium, LaneBy::Default));
    // Rules with no default round up.
    l.person(lanes(vec![rule(&["docs/"], &[], Lane::Low)], None));
    assert_eq!(lane(&l), (Lane::High, LaneBy::Default));
    // A repo with no rules at all is high.
    l.person(lanes(vec![], None));
    let s = state(&l);
    assert!(s.lanes.is_empty());
    assert_eq!(s.lane(&id("r1")).unwrap().lane, Lane::High);
    assert_eq!(s.lane(&id("r1")).unwrap().rules, None);
}

#[test]
fn labels_raise_the_lane_and_never_lower_it() {
    let mut l = ready();
    l.tracker(changes(HEAD, &["docs/a.md"], &["Risky"]));
    let v = state(&l).lane(&id("r1")).unwrap();
    assert_eq!(
        (v.lane, v.why.label.as_deref()),
        (Lane::High, Some("Risky"))
    );
    // A low label does not lower a medium path.
    l.person(lanes(
        vec![
            rule(&["src/"], &[], Lane::Medium),
            rule(&[], &["trivial"], Lane::Low),
        ],
        None,
    ));
    l.tracker(changes(HEAD, &["src/a.rs"], &["trivial"]));
    assert_eq!(lane(&l), (Lane::Medium, LaneBy::Rule));
}

#[test]
fn ci_configuration_is_always_high() {
    let mut l = ready();
    l.person(lanes(vec![rule(&["./"], &[], Lane::Low)], Some(Lane::Low)));
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    assert_eq!(lane(&l), (Lane::Low, LaneBy::Rule));
    for path in [".github/workflows/ci.yml", ".gitlab-ci.yml", "Jenkinsfile"] {
        l.tracker(changes(HEAD, &["docs/a.md", path], &[]));
        assert_eq!(lane(&l), (Lane::High, LaneBy::BuiltIn), "{path}");
    }
}

#[test]
fn a_truncated_list_or_no_changes_for_the_head_is_high() {
    let mut l = ready();
    // Nothing recorded yet.
    assert_eq!(lane(&l), (Lane::High, LaneBy::NoChanges));
    let mut cut = changes(HEAD, &["docs/a.md"], &[]);
    if let WorkRecord::PrChanges { truncated, .. } = &mut cut {
        *truncated = true;
    }
    l.tracker(cut);
    assert_eq!(lane(&l), (Lane::High, LaneBy::Truncated));
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    assert_eq!(lane(&l), (Lane::Low, LaneBy::Rule));
    // A push: CI settles on a head the changes were not read on.
    l.tracker(evidence("e2", CheckResult::Passed));
    let v = state(&l).lane(&id("r1")).unwrap();
    assert_eq!((v.lane, v.why.by), (Lane::High, LaneBy::NoChanges));
    assert_eq!(v.head.as_deref(), Some("e2"));
    l.tracker(changes("e2", &["docs/b.md"], &[]));
    assert_eq!(lane(&l), (Lane::Low, LaneBy::Rule));
}

#[test]
fn would_merge_only_when_low_and_merge_ready() {
    let mut l = ready();
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    let s = state(&l);
    assert!(s.lane(&id("r1")).unwrap().would_merge);
    // Medium and merge_ready: a person merges.
    l.tracker(changes(HEAD, &["src/a.rs"], &[]));
    assert!(!state(&l).lane(&id("r1")).unwrap().would_merge);
    // Low without merge_ready: no verdict yet.
    let mut l = at_final();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V38 });
    l.person(team_rules());
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    let s = state(&l);
    let v = s.lane(&id("r1")).unwrap();
    assert_eq!(v.lane, Lane::Low);
    assert!(!s.merge_ready(&id("r1")) && !v.would_merge);
}

#[test]
fn lanes_change_nothing_about_merge_ready() {
    let mut l = ready();
    l.tracker(changes(HEAD, &[".github/workflows/ci.yml"], &["risky"]));
    let s = state(&l);
    assert_eq!(s.lane(&id("r1")).unwrap().lane, Lane::High);
    assert!(s.merge_ready(&id("r1")), "the lane is shadow only");
    // Only roots with a request have a lane.
    assert!(s.lane(&id("v2")).is_none());
}

#[test]
fn a_merge_keeps_the_lane_it_merged_in() {
    let mut l = ready();
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    let merged = l.tracker(WorkRecord::PrStatus {
        item: id("r1"),
        status: PrSnapshot {
            pr: PR.into(),
            phase: PrPhase::Merged,
            review: PrReview::Approved,
            checks: PrChecks::Green,
            failing: None,
            mergeable: None,
            merged_as: None,
        },
    });
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let o = s.items[&id("r1")].lane_at_merge.clone().expect("kept");
    assert_eq!((o.lane, o.would_merge, o.at), (Lane::Low, true, merged));
    assert_eq!(o.head.as_deref(), Some(HEAD));
    let stats = s.lane_stats(0, u64::MAX);
    let low = stats.lanes[Lane::Low as usize];
    assert_eq!((low.lane, low.merged, low.would_merge), (Lane::Low, 1, 1));
    assert_eq!(stats.lanes[Lane::High as usize].merged, 0);
    // Outside the window it is not counted.
    assert_eq!(s.lane_stats(0, merged * 10).lanes[0].merged, 0);

    // Below format 38 a merge keeps nothing, so older logs fold as they did.
    let mut l = at_final();
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    l.tracker(WorkRecord::PrStatus {
        item: id("r1"),
        status: PrSnapshot {
            pr: PR.into(),
            phase: PrPhase::Merged,
            review: PrReview::Approved,
            checks: PrChecks::Green,
            failing: None,
            mergeable: None,
            merged_as: None,
        },
    });
    assert!(state(&l).items[&id("r1")].lane_at_merge.is_none());
}

#[test]
fn changes_are_the_trackers_bounded_and_for_the_reported_request() {
    let mut l = ready();
    for (actor, who) in [(Actor::Agent, "w1"), (Actor::Person, "gabriel")] {
        let mut l = ready();
        l.push(who, actor, changes(HEAD, &["docs/a.md"], &[]));
        assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    }
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    // The same contents again, in another order, change nothing.
    l.tracker(changes(HEAD, &["./docs/a.md"], &[]));
    assert_eq!(last(&l), Some(Reject::Duplicate));
    let mut other = changes(HEAD, &["docs/a.md"], &[]);
    if let WorkRecord::PrChanges { pr, .. } = &mut other {
        *pr = "GetFelix/felix#10".into();
    }
    l.tracker(other);
    assert_eq!(last(&l), Some(Reject::WrongPr));
    let many: Vec<String> = (0..=MAX_CHANGED_PATHS).map(|i| format!("f{i}")).collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    l.tracker(changes(HEAD, &many, &[]));
    assert_eq!(last(&l), Some(Reject::LimitReached));
    l.tracker(changes(HEAD, &["../outside"], &[]));
    assert_eq!(last(&l), Some(Reject::MissingField));
    l.tracker(changes("", &["a"], &[]));
    assert_eq!(last(&l), Some(Reject::MissingField));
    let long = "a".repeat(crate::work::MAX_CHANGED_PATH + 1);
    l.tracker(changes(HEAD, &[long.as_str()], &[]));
    assert_eq!(last(&l), Some(Reject::TooLong));
    // Before the raise it is refused.
    let mut old = at_final();
    old.tracker(changes(HEAD, &["docs/a.md"], &[]));
    assert_eq!(last(&old), Some(Reject::Format));
}

#[test]
fn lane_rules_are_a_persons_and_bounded() {
    let mut l = ready();
    l.agent("w1", team_rules());
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.tracker(team_rules());
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    let too_many: Vec<LaneRule> = (0..=MAX_LANE_RULES)
        .map(|_| rule(&["a"], &[], Lane::Low))
        .collect();
    l.person(lanes(too_many, None));
    assert_eq!(last(&l), Some(Reject::LimitReached));
    let long = "a".repeat(MAX_LANE_GLOB + 1);
    l.person(lanes(vec![rule(&[long.as_str()], &[], Lane::Low)], None));
    assert_eq!(last(&l), Some(Reject::TooLong));
    // A rule must match something; a glob must name a path.
    l.person(lanes(vec![rule(&[], &[], Lane::Low)], None));
    assert_eq!(last(&l), Some(Reject::BadLane));
    l.person(lanes(vec![rule(&["../x"], &[], Lane::Low)], None));
    assert_eq!(last(&l), Some(Reject::BadLane));
    // A default needs rules; removing rules that are not there changes nothing.
    l.person(lanes(vec![], Some(Lane::Low)));
    assert_eq!(last(&l), Some(Reject::BadLane));
    l.person(lanes(vec![], None));
    l.person(lanes(vec![], None));
    assert_eq!(last(&l), Some(Reject::NoChange));
    // A later record replaces the earlier and is the version.
    let at = l.person(team_rules());
    let s = state(&l);
    assert_eq!(s.lanes.len(), 1);
    assert_eq!(s.lanes_for(&target()).unwrap().version, at);
    assert_eq!(s.items[&id("r1")].target.as_ref(), Some(&target()));
}

#[test]
fn replay_reads_the_same_lane() {
    let mut l = ready();
    l.tracker(changes(HEAD, &["src/broker/a.rs", "docs/a.md"], &["risky"]));
    let once = state(&l);
    let again = state(&l);
    assert_eq!(once.lane(&id("r1")), again.lane(&id("r1")));
    assert_eq!(once.lane_stats(0, u64::MAX), again.lane_stats(0, u64::MAX));
    // The state's wire form reads back the same lane.
    let wire = serde_json::to_string(&once).unwrap();
    let back: State = serde_json::from_str(&wire).unwrap();
    assert_eq!(back.lane(&id("r1")), once.lane(&id("r1")));
}
