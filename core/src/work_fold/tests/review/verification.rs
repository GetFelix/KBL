//! Tracker-verified tests: a revert check is verified by CI on the head of the
//! root's request, a request that changes CI verifies nothing, and a person's
//! `verification_set` makes `merge_ready` wait in the lanes it lists.

use super::*;
use crate::work::{
    FORMAT_V66, Lane, LaneRule, MAX_CHECK_NAME, Phase, Target, VerifyMutation, VerifyRevert,
};

const TEST: &str = "reads_see_a_fresh_write";
const CHECK: &str = "kbl-revert: reads_see_a_fresh_write";

fn target() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

/// Everything is medium.
fn medium_rules() -> WorkRecord {
    WorkRecord::LanesSet {
        target: target(),
        rules: vec![LaneRule {
            paths: vec!["src/".into()],
            labels: vec![],
            elements: vec![],
            lane: Lane::Medium,
        }],
        default: Some(Lane::Medium),
    }
}

fn set(revert: Option<&[Lane]>, mutation: Option<(&str, &[Lane])>) -> WorkRecord {
    WorkRecord::VerificationSet {
        target: target(),
        revert: revert.map(|l| VerifyRevert { lanes: l.to_vec() }),
        mutation: mutation.map(|(check, l)| VerifyMutation {
            check: check.into(),
            lanes: l.to_vec(),
        }),
    }
}

fn claim(test: &str, proves: bool) -> WorkRecord {
    WorkRecord::Decision {
        item: id("r1"),
        attempt: 1,
        phase: Phase::Verify,
        so_far: "fix in, test added".into(),
        question: String::new(),
        options: vec![],
        chosen: String::new(),
        why: "the test fails without the fix".into(),
        commit: "abc123".into(),
        evidence: vec![],
        revert_check: Some(RevertCheck {
            test: test.into(),
            failed_without_fix: proves,
            passed_with_fix: true,
        }),
        assumed: false,
    }
}

fn checks(head: &str, named: &[(&str, CheckResult)]) -> WorkRecord {
    let mut checks = vec![CheckRun {
        name: "test".into(),
        result: CheckResult::Passed,
        url: String::new(),
    }];
    checks.extend(named.iter().map(|(name, result)| CheckRun {
        name: (*name).into(),
        result: *result,
        url: "https://github.com/GetFelix/felix/runs/2".into(),
    }));
    WorkRecord::CheckEvidence {
        item: id("r1"),
        pr: PR.into(),
        head: head.into(),
        checks,
    }
}

fn changes(head: &str, paths: &[&str]) -> WorkRecord {
    WorkRecord::PrChanges {
        item: id("r1"),
        pr: PR.into(),
        head: head.into(),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        truncated: false,
        labels: vec![],
    }
}

/// A medium-lane fix whose decisions claim the revert checks in `claims`, with
/// its changes read and a merge verdict on `HEAD`. CI has no revert check yet.
fn fix_with(claims: &[(&str, bool)]) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V66 });
    l.tracker(WorkRecord::Imported {
        item: id("r1"),
        source: "github".into(),
        upstream_id: PR.into(),
        title: "bug".into(),
        labels: vec![],
        milestone: None,
        outside: false,
    });
    l.person(WorkRecord::Accepted {
        item: id("r1"),
        tier: None,
        triage_skipped: None,
        admitted_by: None,
    });
    l.person(medium_rules());
    l.agent("w1", claimed("r1", 1));
    for (test, proves) in claims {
        l.agent("w1", claim(test, *proves));
    }
    l.agent(
        "w1",
        WorkRecord::Progress {
            item: id("r1"),
            attempt: 1,
            note: text("fixed"),
            branch: None,
            pr: Some(PR.into()),
        },
    );
    l.agent("w1", done("r1", 1, 0));
    l.tracker(WorkRecord::PrStatus {
        item: id("r1"),
        status: PrSnapshot {
            pr: PR.into(),
            phase: PrPhase::Open,
            review: PrReview::Unreviewed,
            checks: PrChecks::Green,
            failing: None,
            mergeable: None,
            merged_as: None,
        },
    });
    l.tracker(checks(HEAD, &[]));
    l.tracker(changes(HEAD, &["src/read.rs"]));
    l.tracker(review_rec("v2", ReviewPass::Final, "deep"));
    l.agent("w3", claimed("v2", 1));
    l.agent("w3", verdict_on("v2", HEAD));
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.merge_ready(&id("r1")));
    l
}

fn proof(l: &Log, test: &str) -> (Option<bool>, bool) {
    let p = state(l).revert_proof(&id("r1"), test);
    (p.verified, p.ci_changed)
}

fn gaps(l: &Log) -> Vec<String> {
    state(l).verification_gaps(&id("r1"))
}

fn ready(l: &Log) -> bool {
    state(l).merge_ready(&id("r1"))
}

#[test]
fn a_listed_lane_is_not_ready_until_ci_verifies_the_claim() {
    let mut l = fix_with(&[(TEST, true)]);
    l.person(set(Some(&[Lane::Medium]), None));
    assert_eq!(proof(&l, TEST), (None, false));
    assert!(!ready(&l));
    assert_eq!(gaps(&l), [format!("Revert check missing from CI: {TEST}")]);

    l.tracker(checks(HEAD, &[(CHECK, CheckResult::Passed)]));
    assert_eq!(proof(&l, TEST), (Some(true), false));
    assert_eq!(gaps(&l), Vec::<String>::new());
    assert!(ready(&l));
}

#[test]
fn another_lane_or_no_setting_changes_nothing() {
    let mut l = fix_with(&[(TEST, true)]);
    l.person(set(Some(&[Lane::High]), None));
    assert!(ready(&l));
    l.person(set(Some(&[Lane::Medium]), None));
    assert!(!ready(&l));
    l.person(set(None, None));
    assert!(state(&l).verifications.is_empty());
    assert!(ready(&l));
}

#[test]
fn a_failed_check_is_not_verified() {
    let mut l = fix_with(&[(TEST, true)]);
    l.person(set(Some(&[Lane::Medium]), None));
    l.tracker(checks(HEAD, &[(CHECK, CheckResult::Failed)]));
    assert_eq!(proof(&l, TEST), (Some(false), false));
    assert_eq!(gaps(&l), [format!("Revert check failed in CI: {TEST}")]);
    assert!(!ready(&l));
}

#[test]
fn a_fix_needs_one_verified_check() {
    let mut l = fix_with(&[]);
    l.person(set(Some(&[Lane::Medium]), None));
    assert_eq!(gaps(&l), ["No revert check is verified by CI"]);
    assert!(!ready(&l));

    // A claim that did not prove the fix needs no check of its own.
    let mut l = fix_with(&[(TEST, true), ("other", false)]);
    l.person(set(Some(&[Lane::Medium]), None));
    l.tracker(checks(HEAD, &[(CHECK, CheckResult::Passed)]));
    assert!(ready(&l), "{:?}", gaps(&l));
}

#[test]
fn every_proven_claim_must_be_verified() {
    let mut l = fix_with(&[(TEST, true), ("other", true)]);
    l.person(set(Some(&[Lane::Medium]), None));
    l.tracker(checks(HEAD, &[(CHECK, CheckResult::Passed)]));
    assert_eq!(gaps(&l), ["Revert check missing from CI: other"]);
}

#[test]
fn a_later_decision_withdraws_a_claim() {
    // The test was renamed or dropped: the agent says it proves nothing now.
    let mut l = fix_with(&[(TEST, true), ("gone", true), ("gone", false)]);
    l.person(set(Some(&[Lane::Medium]), None));
    l.tracker(checks(HEAD, &[(CHECK, CheckResult::Passed)]));
    assert!(ready(&l), "{:?}", gaps(&l));
}

#[test]
fn evidence_on_another_head_or_another_name_verifies_nothing() {
    let mut l = fix_with(&[(TEST, true)]);
    l.tracker(checks(
        HEAD,
        &[
            ("kbl-revert: reads_see_a_fresh_writ", CheckResult::Passed),
            ("kbl-revert: Reads_see_a_fresh_write", CheckResult::Passed),
        ],
    ));
    assert_eq!(proof(&l, TEST), (None, false));
    // A push: CI has the check on the new head, but its changes are unread.
    l.tracker(checks("ffff111", &[(CHECK, CheckResult::Passed)]));
    assert_eq!(proof(&l, TEST), (None, false));
    l.tracker(changes("ffff111", &["src/read.rs"]));
    assert_eq!(proof(&l, TEST), (Some(true), false));
    l.tracker(checks("eeee222", &[]));
    assert_eq!(proof(&l, TEST), (None, false));
}

#[test]
fn a_request_that_changes_ci_verifies_nothing() {
    let mut l = fix_with(&[(TEST, true)]);
    l.person(set(Some(&[Lane::Medium, Lane::High]), None));
    l.tracker(checks(HEAD, &[(CHECK, CheckResult::Passed)]));
    l.tracker(changes(HEAD, &["src/read.rs", ".github/workflows/ci.yml"]));
    assert_eq!(proof(&l, TEST), (None, true));
    assert_eq!(gaps(&l), ["Tests are not verified: the request changes CI"]);
    assert!(!ready(&l));
}

#[test]
fn a_cut_list_of_changes_verifies_nothing() {
    let mut l = fix_with(&[(TEST, true)]);
    l.tracker(checks(HEAD, &[(CHECK, CheckResult::Passed)]));
    l.tracker(WorkRecord::PrChanges {
        item: id("r1"),
        pr: PR.into(),
        head: HEAD.into(),
        paths: vec!["src/read.rs".into()],
        truncated: true,
        labels: vec![],
    });
    assert_eq!(proof(&l, TEST), (None, false));
}

#[test]
fn the_mutation_check_must_pass_in_its_lanes() {
    let mut l = fix_with(&[(TEST, true)]);
    l.person(set(None, Some(("kbl-mutation", &[Lane::Medium]))));
    assert_eq!(gaps(&l), ["Mutation check missing from CI: kbl-mutation"]);
    l.tracker(checks(HEAD, &[("kbl-mutation", CheckResult::NotRun)]));
    assert!(!ready(&l));
    l.tracker(checks(HEAD, &[("kbl-mutation", CheckResult::Failed)]));
    assert_eq!(gaps(&l), ["Mutation check failed: kbl-mutation"]);
    l.tracker(checks(HEAD, &[("kbl-mutation", CheckResult::Passed)]));
    assert!(ready(&l), "{:?}", gaps(&l));
}

#[test]
fn the_setting_is_a_persons_and_bounded() {
    let mut l = fix_with(&[]);
    let long = "c".repeat(MAX_CHECK_NAME + 1);
    l.agent("w1", set(Some(&[Lane::Medium]), None));
    l.person(set(None, None));
    l.person(set(Some(&[]), None));
    l.person(set(None, Some(("", &[Lane::High]))));
    l.person(set(None, Some((&long, &[Lane::High]))));
    let s = state(&l);
    let whys: Vec<Reject> = s.rejections.iter().map(|r| r.why).collect();
    assert_eq!(
        whys,
        [
            Reject::ActorNotAllowed,
            Reject::NoChange,
            Reject::MissingField,
            Reject::MissingField,
            Reject::TooLong,
        ]
    );
    assert!(s.verifications.is_empty());

    l.person(set(Some(&[Lane::High, Lane::Medium, Lane::High]), None));
    let s = state(&l);
    let kept = s.verification_for(&target()).unwrap();
    assert_eq!(
        kept.revert.as_ref().unwrap().lanes,
        [Lane::Medium, Lane::High]
    );
}
