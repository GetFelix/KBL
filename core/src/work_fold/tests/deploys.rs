//! Deploy evidence on a merged root: deploys per environment, rollbacks, a
//! revert, and the checks that keep them to merged work (format 53).

use super::*;
use crate::work::{FORMAT_V53, MAX_DEPLOY_ENVS, MAX_ENV};

const PR: &str = "GetFelix/felix#9";
const A: &str = "1111111111111111111111111111111111111111";
const B: &str = "2222222222222222222222222222222222222222";

/// r1 worked by w1 on PR, merged and closed, at format 53.
fn merged() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V53 });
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
    let mut s = snapshot(PR, PrChecks::Green, PrReview::Approved);
    s.phase = PrPhase::Merged;
    l.tracker(pr_status("r1", s));
    l.tracker(WorkRecord::Closed {
        item: id("r1"),
        why: CloseWhy::Merged,
    });
    l
}

fn deployed(env: &str, sha: &str) -> WorkRecord {
    WorkRecord::Deployed {
        item: id("r1"),
        env: env.into(),
        sha: sha.into(),
    }
}

fn rolled_back(env: &str, sha: &str) -> WorkRecord {
    WorkRecord::RolledBack {
        item: id("r1"),
        env: env.into(),
        sha: sha.into(),
    }
}

fn whys(s: &State) -> Vec<Reject> {
    s.rejections.iter().map(|r| r.why).collect()
}

#[test]
fn environment_names_and_commits_are_checked() {
    let long = "e".repeat(MAX_ENV + 1);
    for (env, sha) in [
        ("", A),
        ("-prod", A),
        ("prod east", A),
        (long.as_str(), A),
        ("prod", "abc"),
        ("prod", "ABCDEF0123ABCDEF0123ABCDEF0123ABCDEF0123"),
    ] {
        let mut l = merged();
        l.tracker(deployed(env, sha));
        assert_eq!(whys(&fold(&l.0)), [Reject::BadDeploy], "{env} {sha}");
    }
    let mut l = merged();
    l.tracker(deployed("eu-west/prod_2.a", A));
    assert!(fold(&l.0).rejections.is_empty());
}

#[test]
fn a_rollback_needs_a_deploy_and_another_commit() {
    let mut l = merged();
    l.tracker(rolled_back("prod", B));
    l.tracker(deployed("prod", A));
    l.tracker(rolled_back("prod", A));
    l.tracker(rolled_back("prod", B));
    l.tracker(rolled_back("prod", B));
    let s = fold(&l.0);
    assert_eq!(
        whys(&s),
        [Reject::UnknownEntry, Reject::BadDeploy, Reject::NoChange]
    );
    let r1 = &s.items[&id("r1")];
    assert_eq!(r1.rollbacks, 1);
    assert_eq!(r1.deploys[0].rolled_back.as_ref().unwrap().sha, B);
}

#[test]
fn a_root_keeps_a_bounded_number_of_environments() {
    let mut l = merged();
    for n in 0..=MAX_DEPLOY_ENVS {
        l.tracker(deployed(&format!("env{n}"), A));
    }
    let s = fold(&l.0);
    assert_eq!(whys(&s), [Reject::LimitReached]);
    assert_eq!(s.items[&id("r1")].deploys.len(), MAX_DEPLOY_ENVS);
}

#[test]
fn a_request_does_not_revert_itself() {
    let mut l = merged();
    l.tracker(WorkRecord::Reverted {
        item: id("r1"),
        pr: PR.into(),
    });
    l.tracker(WorkRecord::Reverted {
        item: id("r1"),
        pr: String::new(),
    });
    let s = fold(&l.0);
    assert_eq!(whys(&s), [Reject::NoChange, Reject::MissingField]);
    assert!(s.items[&id("r1")].reverted.is_none());
}

#[test]
fn work_that_was_not_merged_takes_no_deploy() {
    let mut l = merged();
    l.tracker(imported_in_felix("r2"));
    l.person(WorkRecord::Closed {
        item: id("r2"),
        why: CloseWhy::Completed,
    });
    l.person(WorkRecord::Deployed {
        item: id("r2"),
        env: "prod".into(),
        sha: A.into(),
    });
    assert_eq!(whys(&fold(&l.0)), [Reject::NotMerged]);
}
