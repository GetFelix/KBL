//! Risk lanes in shadow mode: a person's rules over paths and labels, ingest's
//! changes on the head, the lane the fold reads from them, and what a
//! lane-based merge would have done. Nothing here moves `merge_ready`.

use super::*;
use crate::work::{
    FORMAT_V38, Lane, LaneRule, MAX_CHANGED_PATHS, MAX_LANE_GLOB, MAX_LANE_RULES, Target,
};
use crate::work_fold::{
    Disagreement, DisagreementCount, LaneBy, LaneCount, LaneGate, glob_matches,
};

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
        elements: vec![],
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

fn merged_status() -> WorkRecord {
    WorkRecord::PrStatus {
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
    }
}

fn closed_merged() -> WorkRecord {
    WorkRecord::Closed {
        item: id("r1"),
        why: CloseWhy::Merged,
    }
}

/// [`ready`] at format 55 with docs changes, merged: low, and a lane-based
/// merge would have taken it.
fn merged_low() -> Log {
    let mut l = ready();
    l.person(WorkRecord::FormatRaised {
        to: crate::work::FORMAT_V55,
    });
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    l.tracker(merged_status());
    l.tracker(closed_merged());
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let o = s.items[&id("r1")].lane_at_merge.clone().unwrap();
    assert_eq!((o.lane, o.would_merge), (Lane::Low, true));
    l
}

fn signals(l: &Log) -> Disagreement {
    state(l)
        .disagreement(&id("r1"))
        .expect("merged with a lane")
}

fn low(s: &State) -> LaneCount {
    s.lane_stats(0, u64::MAX).lanes[Lane::Low as usize]
}

fn gate(s: &State) -> LaneGate {
    s.lane_gate(&target()).expect("the repo has rules")
}

#[test]
fn a_clean_low_merge_disagrees_with_nothing_and_counts_toward_the_gate() {
    let l = merged_low();
    let s = state(&l);
    assert_eq!(signals(&l), Disagreement::default());
    let c = low(&s);
    assert_eq!((c.merged, c.would_merge), (1, 1));
    assert_eq!(c.disagreed, DisagreementCount::default());
    assert_eq!(c.would_merge_disagreed, 0);
    let g = gate(&s);
    assert_eq!((g.shadow, g.disagreed, g.needed), (1, 0, 30));
    assert!(!g.open, "one merge is short of the gate");
    assert_eq!(s.lane_stats(0, u64::MAX).gates, [g]);
    assert!(s.lane_stats(0, u64::MAX).disagreed.is_empty());
    // A root that never merged has no disagreement to read.
    assert!(s.disagreement(&id("v2")).is_none());
}

#[test]
fn the_gate_opens_at_its_count_with_no_disagreement() {
    let l = merged_low();
    let s = state(&l);
    let rules = s.lanes_for(&target()).unwrap();
    let g = s.gate_with(rules, &s.sole_suspects(), 1);
    assert!(g.open);
    let g = s.gate_with(rules, &s.sole_suspects(), 2);
    assert!(!g.open);
    // One disagreement keeps it shut whatever the count.
    let mut l = merged_low();
    l.tracker(WorkRecord::Reverted {
        item: id("r1"),
        pr: "GetFelix/felix#12".into(),
    });
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let rules = s.lanes_for(&target()).unwrap();
    let g = s.gate_with(rules, &s.sole_suspects(), 1);
    assert_eq!((g.shadow, g.disagreed, g.open), (1, 1, false));
    assert_eq!(g.roots, [id("r1")]);
}

#[test]
fn a_review_fix_before_the_merge_is_a_disagreement() {
    let mut l = reviewed();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V38 });
    l.person(team_rules());
    l.agent("w2", claimed("v1", 1));
    l.agent("w2", finding("v1", FindingVerdict::Fix));
    l.agent("w2", done("v1", 1, 0));
    let fix = fix_of(&l, "v1").to_string();
    l.agent("w1", claimed(&fix, 1));
    l.agent("w1", done(&fix, 1, 0));
    l.agent("w3", claimed("v2", 1));
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    l.agent("w3", done("v2", 1, 0));
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    l.tracker(merged_status());
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(
        s.items[&id("r1")]
            .lane_at_merge
            .as_ref()
            .unwrap()
            .would_merge
    );
    assert_eq!(
        signals(&l),
        Disagreement {
            review_fix: true,
            ..Disagreement::default()
        }
    );
    let c = low(&s);
    assert_eq!((c.disagreed.roots, c.disagreed.review_fix), (1, 1));
    assert_eq!(c.would_merge_disagreed, 1);
    let g = gate(&s);
    assert_eq!((g.shadow, g.disagreed), (1, 1));
    assert_eq!(g.roots, [id("r1")]);
    let listed = s.lane_stats(0, u64::MAX).disagreed;
    assert_eq!(listed.len(), 1);
    assert_eq!((&listed[0].item, listed[0].lane), (&id("r1"), Lane::Low));
}

#[test]
fn a_failed_holdout_is_a_disagreement_and_not_a_review_fix() {
    use crate::work::{Holdout, ScenarioResult};
    let mut l = at_final();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V38 });
    l.person(team_rules());
    l.person(WorkRecord::ScenariosSet {
        item: id("r1"),
        scenarios: vec![Holdout {
            name: "a".into(),
            text: "secret steps".into(),
        }],
    });
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    let v = state(&l).open_verify(&id("r1")).unwrap().id.clone();
    l.agent("w4", claimed(v.as_str(), 1));
    l.agent(
        "w4",
        WorkRecord::ScenarioResult {
            item: v.clone(),
            attempt: 1,
            head: HEAD.into(),
            scenario: "a".into(),
            result: ScenarioResult::Failed,
            note: String::new(),
            url: String::new(),
        },
    );
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    // A person merges in spite of it.
    l.tracker(merged_status());
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(
        signals(&l),
        Disagreement {
            holdout_failed: true,
            ..Disagreement::default()
        }
    );
    assert_eq!(low(&s).disagreed.holdout_failed, 1);
}

#[test]
fn reverts_and_rollbacks_count_in_the_lane_the_root_merged_in() {
    let mut l = merged_low();
    l.tracker(WorkRecord::Reverted {
        item: id("r1"),
        pr: "GetFelix/felix#12".into(),
    });
    l.tracker(WorkRecord::Deployed {
        item: id("r1"),
        env: "prod".into(),
        sha: "1111111111111111111111111111111111111111".into(),
    });
    l.tracker(WorkRecord::RolledBack {
        item: id("r1"),
        env: "prod".into(),
        sha: "2222222222222222222222222222222222222222".into(),
    });
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let d = signals(&l);
    assert!(d.reverted && d.rolled_back && !d.review_fix);
    let c = low(&s);
    assert_eq!(
        (
            c.disagreed.roots,
            c.disagreed.reverted,
            c.disagreed.rolled_back
        ),
        (1, 1, 1)
    );
    // The same on a medium root leaves the low lane alone.
    let mut l = ready();
    l.person(WorkRecord::FormatRaised {
        to: crate::work::FORMAT_V55,
    });
    l.tracker(changes(HEAD, &["src/a.rs"], &[]));
    l.tracker(merged_status());
    l.tracker(closed_merged());
    l.tracker(WorkRecord::Reverted {
        item: id("r1"),
        pr: "GetFelix/felix#12".into(),
    });
    let s = state(&l);
    assert_eq!(low(&s).disagreed.roots, 0);
    let medium = s.lane_stats(0, u64::MAX).lanes[Lane::Medium as usize];
    assert_eq!(
        (medium.disagreed.roots, medium.would_merge_disagreed),
        (1, 0)
    );
    assert_eq!(gate(&s).shadow, 0);
}

fn main_status(head: &str, state: crate::work::MainState) -> WorkRecord {
    let red = state == crate::work::MainState::Red;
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

#[test]
fn a_red_main_counts_against_its_only_suspect() {
    use crate::work::MainState;
    let mut l = ready();
    l.person(WorkRecord::FormatRaised {
        to: crate::work::FORMAT_V55,
    });
    l.tracker(main_status("a1", MainState::Green));
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    l.tracker(merged_status());
    l.tracker(main_status("b2", MainState::Red));
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(signals(&l).broke_main);
    assert_eq!(low(&s).disagreed.broke_main, 1);

    // With another merge since green, the red is not this root's alone.
    let mut l = ready();
    l.person(WorkRecord::FormatRaised {
        to: crate::work::FORMAT_V55,
    });
    l.tracker(main_status("a1", MainState::Green));
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    l.tracker(merged_status());
    l.tracker(imported_in_felix("r9"));
    l.person(WorkRecord::Accepted {
        item: id("r9"),
        tier: Some(1),
        triage_skipped: None,
        admitted_by: None,
    });
    l.agent("w9", claimed("r9", 1));
    l.agent(
        "w9",
        WorkRecord::Progress {
            item: id("r9"),
            attempt: 1,
            note: text("opened"),
            branch: None,
            pr: Some("GetFelix/felix#10".into()),
        },
    );
    l.agent("w9", done("r9", 1, 0));
    let mut snap = snapshot("GetFelix/felix#10", PrChecks::Green, PrReview::Approved);
    snap.phase = PrPhase::Merged;
    l.tracker(pr_status("r9", snap));
    l.tracker(main_status("b2", MainState::Red));
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let fix = s
        .items
        .values()
        .find(|i| i.work == WorkKind::FixMain)
        .unwrap();
    assert_eq!(fix.fix_main.as_ref().unwrap().suspects.len(), 2);
    assert!(!signals(&l).broke_main);
}

#[test]
fn requested_changes_are_kept_from_format_55() {
    let mut l = ready();
    l.person(WorkRecord::FormatRaised {
        to: crate::work::FORMAT_V55,
    });
    l.person(WorkRecord::ChangesRequested { item: id("r1") });
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.items[&id("r1")].changes_asked, 1);
    l.tracker(changes(HEAD, &["docs/a.md"], &[]));
    l.tracker(merged_status());
    assert!(signals(&l).changes_requested);
    assert_eq!(low(&state(&l)).disagreed.changes_requested, 1);
    // Before format 55 only the open ask was kept, so older logs fold as they did.
    let mut l = ready();
    l.person(WorkRecord::ChangesRequested { item: id("r1") });
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.items[&id("r1")].changes_asked, 0);
}

#[test]
fn new_lane_rules_start_the_gate_again() {
    let mut l = merged_low();
    assert_eq!(gate(&state(&l)).shadow, 1);
    l.person(lanes(vec![rule(&["docs/"], &[], Lane::Low)], None));
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(gate(&s).shadow, 0);
    // The window still counts the merge, under the rules it merged by.
    assert_eq!(low(&s).merged, 1);
}
