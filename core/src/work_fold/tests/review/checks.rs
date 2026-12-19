//! Review checks: a person's named concerns scoped by path, one `check`
//! review per check a request's changes match, and the final review waiting
//! on each.

use super::*;
use crate::work::{
    FORMAT_V46, FORMAT_V47, MAX_CHECK_REVIEWS_PER_REQUEST, MAX_REVIEW_CHECK_TEXT,
    MAX_REVIEW_CHECKS, ReviewCheck, Target,
};

fn target() -> Target {
    Target {
        source: "github".into(),
        repo: "GetFelix/felix".into(),
    }
}

fn check(name: &str, paths: &[&str], tier: Option<&str>) -> ReviewCheck {
    ReviewCheck {
        name: name.into(),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        tier: tier.map(str::to_owned),
        text: format!("Read the {name} changes for what breaks on rollback."),
    }
}

fn set(checks: Vec<ReviewCheck>) -> WorkRecord {
    WorkRecord::ReviewChecksSet {
        target: target(),
        checks,
    }
}

fn changes(head: &str, paths: &[&str], truncated: bool) -> WorkRecord {
    WorkRecord::PrChanges {
        item: id("r1"),
        pr: PR.into(),
        head: head.into(),
        paths: paths.iter().map(|p| (*p).to_owned()).collect(),
        truncated,
        labels: vec![],
    }
}

/// The team's checks: migrations and the wire protocol.
fn team() -> WorkRecord {
    set(vec![
        check("migrations", &["db/migrations/"], None),
        check("wire", &["src/proto/**/*.rs", "proto/*.proto"], None),
    ])
}

/// [`reviewed`] on format 47 with the team's checks.
fn with_checks() -> Log {
    let mut l = reviewed();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V47 });
    l.person(team());
    assert_eq!(state(&l).rejections, vec![]);
    l
}

/// The open root's check reviews: name, tier and matched paths.
fn checks_of(l: &Log) -> Vec<(ItemId, String, String, Vec<String>)> {
    let s = state(l);
    s.items[&id("r1")]
        .children
        .iter()
        .filter_map(|c| {
            let it = &s.items[c];
            let b = it.check.as_ref()?;
            let spec = it.review.as_ref()?;
            assert_eq!(spec.pass, ReviewPass::Check);
            Some((
                c.clone(),
                b.name.clone(),
                spec.tier.clone(),
                b.paths.clone(),
            ))
        })
        .collect()
}

#[test]
fn only_a_person_sets_review_checks_and_the_fold_reads_them_strictly() {
    // Below 47 the record is refused.
    let mut l = reviewed();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V46 });
    l.person(team());
    assert_eq!(last(&l), Some(Reject::Format));

    let mut l = reviewed();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V47 });
    l.agent("w1", team());
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    l.tracker(team());
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));

    let bad = [
        check("", &["docs/"], None),
        check("docs", &[], None),
        check("docs", &["../outside"], None),
        check("docs", &["docs/"], Some("Deep Tier")),
        ReviewCheck {
            text: "  ".into(),
            ..check("docs", &["docs/"], None)
        },
    ];
    for c in bad {
        l.person(set(vec![c.clone()]));
        assert_eq!(last(&l), Some(Reject::BadReviewCheck), "{c:?}");
    }
    l.person(set(vec![
        check("docs", &["docs/"], None),
        check("docs", &["src/"], None),
    ]));
    assert_eq!(last(&l), Some(Reject::BadReviewCheck));
    let many = (0..=MAX_REVIEW_CHECKS)
        .map(|i| check(&format!("c{i}"), &["src/"], None))
        .collect();
    l.person(set(many));
    assert_eq!(last(&l), Some(Reject::LimitReached));
    l.person(set(vec![ReviewCheck {
        text: "x".repeat(MAX_REVIEW_CHECK_TEXT + 1),
        ..check("docs", &["docs/"], None)
    }]));
    assert_eq!(last(&l), Some(Reject::TooLong));
    // Removing checks a repo does not have changes nothing.
    l.person(set(vec![]));
    assert_eq!(last(&l), Some(Reject::NoChange));

    let before = state(&l).rejections.len();
    l.person(team());
    let s = state(&l);
    assert_eq!(s.rejections.len(), before);
    let c = s.review_checks_for(&target()).expect("set");
    assert_eq!(c.checks.len(), 2);
    // A later record replaces the earlier, and an empty one removes them.
    l.person(set(vec![check("docs", &["docs/"], None)]));
    assert_eq!(
        state(&l).review_checks_for(&target()).unwrap().checks.len(),
        1
    );
    l.person(set(vec![]));
    assert!(state(&l).review_checks_for(&target()).is_none());
    assert_eq!(state(&l).rejections.len(), before);
}

#[test]
fn a_change_a_check_covers_opens_one_review_and_the_final_waits_on_it() {
    let mut l = with_checks();
    l.tracker(changes(
        HEAD,
        &["db/migrations/0042_add_index.sql", "src/read.rs"],
        false,
    ));
    let opened = checks_of(&l);
    assert_eq!(opened.len(), 1, "{opened:?}");
    let (c, name, tier, paths) = &opened[0];
    assert_eq!(name, "migrations");
    // No tier of its own: the final review's.
    assert_eq!(tier, "deep");
    assert_eq!(paths, &vec!["db/migrations/0042_add_index.sql".to_owned()]);
    let s = state(&l);
    let brief = s.items[c].check.as_ref().unwrap();
    assert!(brief.text.contains("rollback"));
    assert_eq!(brief.matched, 1);
    assert_eq!(s.stage(c), Some(Stage::Ready));
    assert!(s.edges.contains(&(id("v2"), c.clone())));

    // The first pass is done; the final still waits on the check.
    let c = c.to_string();
    l.agent("w2", claimed("v1", 1));
    l.agent("w2", done("v1", 1, 0));
    assert_eq!(state(&l).stage(&id("v2")), Some(Stage::Blocked));
    // The request's author never takes it.
    l.agent("w1", claimed(&c, 1));
    assert_eq!(last(&l), Some(Reject::SelfReview));
    // A check review gives no verdict.
    l.agent("w4", claimed(&c, 1));
    l.agent("w4", verdict(&c, MergeVerdict::Merge));
    assert_eq!(last(&l), Some(Reject::NotReview));
    l.agent("w4", done(&c, 1, 0));
    assert_eq!(state(&l).stage(&id("v2")), Some(Stage::Ready));
    l.agent("w3", claimed("v2", 1));
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    l.agent("w3", done("v2", 1, 0));
    assert!(state(&l).merge_ready(&id("r1")));
}

#[test]
fn a_check_opens_once_per_request_and_a_new_head_adds_only_new_matches() {
    let mut l = with_checks();
    l.tracker(changes(HEAD, &["db/migrations/0042.sql"], false));
    l.tracker(changes(
        "b2c3d4e",
        &["db/migrations/0042.sql", "src/read.rs"],
        false,
    ));
    assert_eq!(checks_of(&l).len(), 1);
    l.tracker(changes(
        "c3d4e5f",
        &["db/migrations/0042.sql", "src/proto/v2/frame.rs"],
        false,
    ));
    let names: Vec<String> = checks_of(&l).into_iter().map(|c| c.1).collect();
    assert_eq!(names, vec!["migrations", "wire"]);
    // A path no check covers opens nothing.
    let mut l = with_checks();
    l.tracker(changes(HEAD, &["README.md", "src/read.rs"], false));
    assert!(checks_of(&l).is_empty());
}

#[test]
fn truncated_changes_open_every_check() {
    let mut l = with_checks();
    l.tracker(changes(HEAD, &["src/read.rs"], true));
    let opened = checks_of(&l);
    assert_eq!(opened.len(), 2);
    assert!(opened.iter().all(|c| c.3.is_empty()));
    let s = state(&l);
    assert!(s.items[&opened[0].0].check.as_ref().unwrap().truncated);
}

#[test]
fn a_check_may_name_its_own_tier_and_opens_before_the_final_review() {
    // Changes recorded before the tracker proposes the reviews.
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V47 });
    l.person(set(vec![
        check("migrations", &["db/migrations/"], Some("db")),
        check("wire", &["proto/*.proto"], None),
    ]));
    let pr2 = PR;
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
    l.agent("w1", claimed("r1", 1));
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
    l.tracker(changes(
        HEAD,
        &["db/migrations/1.sql", "proto/wire.proto"],
        false,
    ));
    assert_eq!(state(&l).rejections, vec![]);
    let opened = checks_of(&l);
    // The one with a tier opened; the other waits for a final review's tier.
    assert_eq!(opened.len(), 1);
    assert_eq!(
        (opened[0].1.as_str(), opened[0].2.as_str()),
        ("migrations", "db")
    );
    let mut fin = review_rec("v9", ReviewPass::Final, "deep");
    if let WorkRecord::Proposed {
        review: Some(r), ..
    } = &mut fin
    {
        r.pr = pr2.into();
    }
    l.tracker(fin);
    assert_eq!(state(&l).rejections, vec![]);
    let opened = checks_of(&l);
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[1].2, "deep");
    let s = state(&l);
    for (c, ..) in &opened {
        assert!(s.edges.contains(&(id("v9"), c.clone())), "{c}");
    }
}

#[test]
fn a_fix_a_check_asks_for_holds_the_final_review() {
    let mut l = with_checks();
    l.tracker(changes(HEAD, &["db/migrations/0042.sql"], false));
    let c = checks_of(&l)[0].0.to_string();
    l.agent("w2", claimed("v1", 1));
    l.agent("w2", done("v1", 1, 0));
    l.agent("w4", claimed(&c, 1));
    l.agent("w4", finding(&c, FindingVerdict::Fix));
    l.agent("w4", done(&c, 1, 0));
    assert_eq!(state(&l).rejections, vec![]);
    let fix = fix_of(&l, &c);
    assert_eq!(state(&l).stage(&id("v2")), Some(Stage::Blocked));
    l.agent("w1", claimed(fix.as_str(), 1));
    l.agent("w1", done(fix.as_str(), 1, 0));
    assert_eq!(state(&l).stage(&id("v2")), Some(Stage::Ready));
}

#[test]
fn check_reviews_are_capped_per_request_and_leave_the_review_cap_alone() {
    let mut l = reviewed();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V47 });
    let all = (0..MAX_CHECK_REVIEWS_PER_REQUEST + 2)
        .map(|i| check(&format!("c{i}"), &["src/"], None))
        .collect();
    l.person(set(all));
    l.tracker(changes(HEAD, &["src/read.rs"], false));
    assert_eq!(checks_of(&l).len(), MAX_CHECK_REVIEWS_PER_REQUEST);
    // First and final reviews still have their own room.
    for i in 0..MAX_REVIEWS_PER_ROOT - 2 {
        l.tracker(review_rec(&format!("x{i}"), ReviewPass::First, "fast"));
    }
    assert_eq!(state(&l).rejections, vec![]);
}

#[test]
fn only_the_fold_opens_a_check_review() {
    let mut l = with_checks();
    l.tracker(review_rec("v3", ReviewPass::Check, "fast"));
    assert_eq!(last(&l), Some(Reject::NotReview));
    // Below 47 the record is refused by format first.
    let mut l = reviewed();
    l.tracker(review_rec("v3", ReviewPass::Check, "fast"));
    assert_eq!(last(&l), Some(Reject::Format));
}

#[test]
fn a_replay_lists_checks_added_and_the_fixes_a_dropped_check_raised() {
    use crate::replay::{checks_candidate, replay_checks};
    let mut l = with_checks();
    l.tracker(changes(
        HEAD,
        &["db/migrations/0042.sql", "docs/a.md"],
        false,
    ));
    let c = checks_of(&l)[0].0.to_string();
    l.agent("w4", claimed(&c, 1));
    l.agent("w4", finding(&c, FindingVerdict::Fix));
    l.agent("w4", done(&c, 1, 0));
    assert_eq!(state(&l).rejections, vec![]);
    let fix = fix_of(&l, &c);

    // The candidate drops migrations and adds docs.
    let candidate = checks_candidate(
        &target(),
        &[
            check("docs", &["docs/"], None),
            check("wire", &["src/proto/**/*.rs", "proto/*.proto"], None),
        ],
    )
    .unwrap();
    let r = replay_checks(&l.0, &target(), &candidate, 0, u64::MAX);
    assert_eq!(r.requests, 1);
    let names: Vec<&str> = r.checks.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["docs", "migrations"]);
    let docs = &r.checks[0];
    assert_eq!((docs.added_count, docs.dropped_count), (1, 0));
    assert_eq!(docs.added[0].pr, PR);
    let migrations = &r.checks[1];
    assert_eq!((migrations.added_count, migrations.dropped_count), (0, 1));
    assert_eq!(migrations.dropped_fixes, 1);
    assert_eq!(migrations.dropped[0].fixes, [fix]);

    // The checks in force replay to nothing.
    let same = state(&l)
        .review_checks_for(&target())
        .unwrap()
        .checks
        .clone();
    assert!(
        replay_checks(&l.0, &target(), &same, 0, u64::MAX)
            .checks
            .is_empty()
    );
    // A candidate the route would refuse is refused with its reason.
    assert_eq!(
        checks_candidate(&target(), &[check("docs", &[], None)]),
        Err(Reject::BadReviewCheck)
    );
    assert_eq!(
        checks_candidate(&target(), &[]),
        Err(Reject::BadReviewCheck)
    );
}
