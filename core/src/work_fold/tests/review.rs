//! Reviews as work: who may create and claim them, and what findings and a
//! verdict do.

use super::*;
use crate::work::{
    CheckResult, CheckRun, FindingVerdict, MAX_FINDING_FILE, MAX_FINDING_TITLE, MAX_SCENARIO,
    MAX_VERDICT_WHY, MergeVerdict, PrSnapshot, RevertCheck, ReviewPass, ReviewSpec, Severity,
    Vocabulary,
};

const PR: &str = "GetFelix/felix#9";
const HEAD: &str = "a1b2c3d";

/// CI's results on `head` of `PR`: a test check with `result` and a docs
/// check that was skipped.
fn evidence(head: &str, result: CheckResult) -> WorkRecord {
    WorkRecord::CheckEvidence {
        item: id("r1"),
        pr: PR.into(),
        head: head.into(),
        checks: vec![
            CheckRun {
                name: "test".into(),
                result,
                url: "https://github.com/GetFelix/felix/runs/1".into(),
            },
            CheckRun {
                name: "docs".into(),
                result: CheckResult::NotRun,
                url: String::new(),
            },
        ],
    }
}

fn spec(pass: ReviewPass, tier: &str) -> ReviewSpec {
    ReviewSpec {
        pass,
        tier: tier.into(),
        pr: PR.into(),
    }
}

fn review_rec(item: &str, pass: ReviewPass, tier: &str) -> WorkRecord {
    WorkRecord::Proposed {
        item: id(item),
        parent: Some(id("r1")),
        key: key(item),
        work: WorkKind::Review,
        title: format!("review {item}"),
        review: Some(spec(pass, tier)),
    }
}

/// A root that w1 fixed and opened `PR` for; the tracker then opened a
/// first-pass review `v1` and a final review `v2` that waits for it.
fn reviewed() -> Log {
    reviewed_with(true)
}

/// As [`reviewed`], with the log at format 35 and CI's evidence on `HEAD`,
/// or at the first format with no evidence.
fn reviewed_with(evidence_in: bool) -> Log {
    let mut l = Log::default();
    if evidence_in {
        l.person(WorkRecord::FormatRaised {
            to: crate::work::FORMAT_V35,
        });
    }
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
    if evidence_in {
        l.tracker(evidence(HEAD, CheckResult::Passed));
    }
    l.tracker(review_rec("v1", ReviewPass::First, "fast"));
    l.tracker(review_rec("v2", ReviewPass::Final, "deep"));
    l.tracker(WorkRecord::Linked {
        item: id("v2"),
        to: id("v1"),
    });
    l
}

fn finding(item: &str, verdict: FindingVerdict) -> WorkRecord {
    WorkRecord::Finding {
        item: id(item),
        attempt: 1,
        severity: Severity::High,
        file: "src/read.rs".into(),
        line: 88,
        title: "stale read".into(),
        scenario: "restart between fill and read".into(),
        verdict,
    }
}

fn verdict(item: &str, v: MergeVerdict) -> WorkRecord {
    WorkRecord::ReviewVerdict {
        item: id(item),
        attempt: 1,
        verdict: v,
        why: "reads fine".into(),
        head: None,
    }
}

fn last(l: &Log) -> Option<Reject> {
    last_rejection(l)
}

fn state(l: &Log) -> State {
    fold(&l.0)
}

#[test]
fn only_the_tracker_opens_reviews_and_only_for_the_reported_request() {
    let l = reviewed();
    assert_eq!(state(&l).rejections.len(), 0);
    assert_eq!(state(&l).stage(&id("v1")), Some(Stage::Ready));
    // A final review waits for the first.
    assert_eq!(state(&l).stage(&id("v2")), Some(Stage::Blocked));

    for (actor, who) in [(Actor::Agent, "w1"), (Actor::Person, "gabriel")] {
        let mut l = reviewed();
        l.push(who, actor, review_rec("v3", ReviewPass::First, "fast"));
        assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    }

    // A request the root does not report.
    let mut l = reviewed();
    let mut other = review_rec("v3", ReviewPass::First, "fast");
    if let WorkRecord::Proposed {
        review: Some(r), ..
    } = &mut other
    {
        r.pr = "GetFelix/felix#10".into();
    }
    l.tracker(other);
    assert_eq!(last(&l), Some(Reject::WrongPr));

    // A review kind and its spec go together, and the tier is a plain name.
    let mut l = reviewed();
    let mut plain = review_rec("v3", ReviewPass::First, "fast");
    if let WorkRecord::Proposed { review, .. } = &mut plain {
        *review = None;
    }
    l.tracker(plain);
    assert_eq!(last(&l), Some(Reject::MissingField));
    let mut l = reviewed();
    l.tracker(review_rec("v3", ReviewPass::First, "Deep Tier"));
    assert_eq!(last(&l), Some(Reject::MissingField));
}

#[test]
fn a_root_has_a_bounded_number_of_reviews() {
    let mut l = reviewed();
    for i in 0..MAX_REVIEWS_PER_ROOT - 2 {
        l.tracker(review_rec(&format!("x{i}"), ReviewPass::First, "fast"));
    }
    assert_eq!(state(&l).rejections.len(), 0);
    l.tracker(review_rec("over", ReviewPass::First, "fast"));
    assert_eq!(last(&l), Some(Reject::LimitReached));
}

#[test]
fn an_agent_never_reviews_the_pull_request_it_worked_on() {
    let mut l = reviewed();
    l.agent("w1", claimed("v1", 1));
    assert_eq!(last(&l), Some(Reject::SelfReview));
    assert_eq!(state(&l).stage(&id("v1")), Some(Stage::Ready));
    l.agent("w2", claimed("v1", 1));
    assert_eq!(state(&l).rejections.len(), 1);
    assert_eq!(state(&l).stage(&id("v1")), Some(Stage::Held));
}

#[test]
fn an_agent_that_fixed_a_finding_cannot_give_the_final_review() {
    let mut l = reviewed();
    l.agent("w2", claimed("v1", 1));
    l.agent("w2", finding("v1", FindingVerdict::Fix));
    l.agent("w2", done("v1", 1, 0));
    let fix = state(&l).items[&id("r1")].children.last().unwrap().clone();
    l.agent("w3", claimed(fix.as_str(), 1));
    l.agent("w3", done(fix.as_str(), 1, 0));
    assert_eq!(state(&l).rejections.len(), 0);
    l.agent("w3", claimed("v2", 1));
    assert_eq!(last(&l), Some(Reject::SelfReview));
    l.agent("w2", claimed("v2", 1));
    assert_eq!(state(&l).stage(&id("v2")), Some(Stage::Held));
}

#[test]
fn a_fix_finding_becomes_a_child_and_a_deferred_one_a_proposal() {
    let mut l = reviewed();
    l.agent("w2", claimed("v1", 1));
    let at_fix = l.agent("w2", finding("v1", FindingVerdict::Fix));
    let at_defer = l.agent("w2", finding("v1", FindingVerdict::Defer));
    l.agent("w2", finding("v1", FindingVerdict::Dismiss));
    let s = state(&l);
    assert_eq!(s.rejections.len(), 0);
    assert_eq!(s.items[&id("v1")].findings.len(), 3);

    let fix = s
        .items
        .values()
        .find(|i| i.finding == Some(at_fix))
        .expect("a fix child");
    assert_eq!(fix.parent, Some(id("r1")));
    assert_eq!(fix.work, WorkKind::Fix);
    assert!(fix.accepted);
    assert_eq!(s.stage(&fix.id), Some(Stage::Ready));
    // It draws on the root's budget like any child.
    assert_eq!(s.budgets[&id("r1")].items_left, DEFAULT_MAX_ITEMS - 2);

    let defer = s
        .items
        .values()
        .find(|i| i.finding == Some(at_defer))
        .expect("a proposal");
    assert_eq!(defer.parent, None);
    assert!(defer.proposed_by_agent);
    assert!(!defer.accepted);
    assert_eq!(s.stage(&defer.id), Some(Stage::Proposed));
    assert_eq!(
        defer.target.as_ref().map(|t| t.repo.as_str()),
        Some("GetFelix/felix")
    );
    // A person accepts it into the queue or rejects it.
    assert_eq!(s.items.len(), 5);
}

#[test]
fn a_finding_is_bounded_and_belongs_to_the_holder_of_a_review() {
    let bad = |f: fn(&mut WorkRecord)| {
        let mut l = reviewed();
        l.agent("w2", claimed("v1", 1));
        let mut r = finding("v1", FindingVerdict::Dismiss);
        f(&mut r);
        l.agent("w2", r);
        last(&l)
    };
    assert_eq!(
        bad(|r| {
            let long = "f".repeat(MAX_FINDING_FILE + 1);
            if let WorkRecord::Finding { file, .. } = r {
                *file = long;
            }
        }),
        Some(Reject::TooLong)
    );
    assert_eq!(
        bad(|r| {
            let long = "t".repeat(MAX_FINDING_TITLE + 1);
            if let WorkRecord::Finding { title, .. } = r {
                *title = long;
            }
        }),
        Some(Reject::TooLong)
    );
    assert_eq!(
        bad(|r| {
            let long = "s".repeat(MAX_SCENARIO + 1);
            if let WorkRecord::Finding { scenario, .. } = r {
                *scenario = long;
            }
        }),
        Some(Reject::TooLong)
    );
    assert_eq!(
        bad(|r| {
            if let WorkRecord::Finding { file, .. } = r {
                file.clear();
            }
        }),
        Some(Reject::MissingField)
    );
    assert_eq!(
        bad(|r| {
            if let WorkRecord::Finding { line, .. } = r {
                *line = 0;
            }
        }),
        Some(Reject::MissingField)
    );

    // Not the holder, not an agent, and not a review.
    let mut l = reviewed();
    l.agent("w2", claimed("v1", 1));
    l.agent("w3", finding("v1", FindingVerdict::Dismiss));
    assert_eq!(last(&l), Some(Reject::NotHolder));
    l.person(finding("v1", FindingVerdict::Dismiss));
    assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    let mut l = reviewed();
    l.agent("w2", proposed("t9", Some("r1"), "x", WorkKind::Test));
    assert!(!state(&l).rejections.is_empty());
    let mut l = Log::default();
    accepted_root(&mut l, "r2");
    l.agent("w2", claimed("r2", 1));
    l.agent("w2", finding("r2", FindingVerdict::Dismiss));
    assert_eq!(last(&l), Some(Reject::NotReview));
}

#[test]
fn a_review_records_a_bounded_number_of_findings() {
    let mut l = reviewed();
    l.agent("w2", claimed("v1", 1));
    for _ in 0..MAX_FINDINGS {
        l.agent("w2", finding("v1", FindingVerdict::Dismiss));
    }
    assert_eq!(state(&l).rejections.len(), 0);
    l.agent("w2", finding("v1", FindingVerdict::Dismiss));
    assert_eq!(last(&l), Some(Reject::LimitReached));
    assert_eq!(
        state(&l).items[&id("v1")].findings.len(),
        MAX_FINDINGS as usize
    );
}

#[test]
fn fix_findings_stop_at_the_roots_budget() {
    let mut l = reviewed();
    l.person(WorkRecord::BudgetSet {
        root: id("r1"),
        items_left: 1,
        max_depth: 3,
        cost_left_micros: 1_000_000,
        redos_per_item: 3,
        asks: None,
    });
    l.agent("w2", claimed("v1", 1));
    l.agent("w2", finding("v1", FindingVerdict::Fix));
    assert_eq!(state(&l).rejections.len(), 0);
    l.agent("w2", finding("v1", FindingVerdict::Fix));
    assert_eq!(last(&l), Some(Reject::OverBudget));
    assert_eq!(state(&l).items[&id("v1")].findings.len(), 1);
}

#[test]
fn a_stale_review_cannot_speak_for_a_newer_request() {
    let mut l = reviewed();
    l.agent("w2", claimed("v1", 1));
    l.person(WorkRecord::Closed {
        item: id("r1"),
        why: CloseWhy::Dismissed,
    });
    l.agent("w2", finding("v1", FindingVerdict::Dismiss));
    // Closing the root cancelled the review, so nobody holds it any more.
    assert_eq!(last(&l), Some(Reject::NotHolder));
}

/// A final review claimed by w3, with the first pass done by w2.
fn at_final() -> Log {
    let mut l = reviewed();
    l.agent("w2", claimed("v1", 1));
    l.agent("w2", done("v1", 1, 0));
    l.agent("w3", claimed("v2", 1));
    l
}

#[test]
fn the_final_review_ends_with_a_verdict_a_person_acts_on() {
    let mut l = at_final();
    // It cannot finish without one.
    l.agent("w3", done("v2", 1, 0));
    assert_eq!(last(&l), Some(Reject::MissingField));
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    l.agent("w3", done("v2", 1, 0));
    let s = state(&l);
    assert_eq!(s.rejections.len(), 1);
    let v = s.items[&id("r1")].review_verdict.clone().unwrap();
    assert_eq!(v.verdict, MergeVerdict::Merge);
    assert_eq!(v.review, id("v2"));
    assert_eq!(v.pr, PR);
    // Merging is still a person's action: the item waits in review.
    assert!(s.merge_ready(&id("r1")));
    assert_eq!(s.stage(&id("r1")), Some(Stage::InReview));
}

#[test]
fn a_merge_recommendation_is_not_ready_without_green_checks_on_the_open_pr() {
    for (phase, checks, failing) in [
        (PrPhase::Open, PrChecks::NoChecks, None),
        (PrPhase::Open, PrChecks::Pending, None),
        (
            PrPhase::Open,
            PrChecks::Red,
            Some(crate::work::FailedCheck {
                name: "ci".into(),
                url: "https://example.test/checks/1".into(),
            }),
        ),
        (PrPhase::Closed, PrChecks::Green, None),
    ] {
        let mut l = at_final();
        l.agent("w3", claimed("v2", 1));
        l.agent("w3", verdict("v2", MergeVerdict::Merge));
        l.agent("w3", done("v2", 1, 0));
        l.tracker(WorkRecord::PrStatus {
            item: id("r1"),
            status: PrSnapshot {
                pr: PR.into(),
                phase,
                review: PrReview::Unreviewed,
                checks,
                failing,
                mergeable: None,
                merged_as: None,
            },
        });
        assert!(
            !state(&l).merge_ready(&id("r1")),
            "phase={phase:?}, checks={checks:?}"
        );
    }
}

/// The id of the fix the finding at `offset` of `review` makes.
fn fix_of(l: &Log, review: &str) -> ItemId {
    let s = state(l);
    let off = s.items[&id(review)].findings[0];
    derived_id("fix", &id(review), off)
}

#[test]
fn only_a_final_review_gives_a_verdict_and_an_open_fix_blocks_a_merge() {
    let mut l = reviewed();
    l.agent("w2", claimed("v1", 1));
    l.agent("w2", verdict("v1", MergeVerdict::Merge));
    assert_eq!(last(&l), Some(Reject::NotReview));
    l.agent("w2", done("v1", 1, 0));
    l.agent("w3", claimed("v2", 1));
    // The final reviewer finds a fix of its own: a merge waits for it.
    l.agent("w3", finding("v2", FindingVerdict::Fix));
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    assert_eq!(last(&l), Some(Reject::OpenChildren));
    l.agent("w3", verdict("v2", MergeVerdict::Block));
    let s = state(&l);
    assert_eq!(s.rejections.len(), 2);
    assert_eq!(
        s.items[&id("r1")].review_verdict.as_ref().unwrap().verdict,
        MergeVerdict::Block
    );
    assert!(!s.merge_ready(&id("r1")));
}

#[test]
fn the_final_review_waits_for_a_fix_the_first_pass_asked_for_and_then_can_merge() {
    let mut l = reviewed();
    l.agent("w2", claimed("v1", 1));
    l.agent("w2", finding("v1", FindingVerdict::Fix));
    l.agent("w2", done("v1", 1, 0));
    let fix = fix_of(&l, "v1").to_string();
    // The first pass is done, but the fix is open: nobody can take the final review.
    assert_eq!(state(&l).stage(&id("v2")), Some(Stage::Blocked));
    l.agent("w3", claimed("v2", 1));
    assert_eq!(last(&l), Some(Reject::NotReady));
    // The fix lands.
    let fix = fix.as_str();
    l.agent("w1", claimed(fix, 1));
    l.agent("w1", done(fix, 1, 0));
    assert_eq!(state(&l).stage(&id("v2")), Some(Stage::Ready));
    l.agent("w3", claimed("v2", 1));
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    l.agent("w3", done("v2", 1, 0));
    assert!(state(&l).merge_ready(&id("r1")));
}

#[test]
fn a_fix_from_the_final_review_makes_a_fresh_final_review_that_waits_for_it() {
    let mut l = at_final();
    l.agent("w3", finding("v2", FindingVerdict::Fix));
    l.agent("w3", finding("v2", FindingVerdict::Fix));
    l.agent("w3", verdict("v2", MergeVerdict::Block));
    l.agent("w3", done("v2", 1, 0));
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    // One fresh review for both fixes, blocked until they land.
    let finals: Vec<_> = s.items[&id("r1")]
        .children
        .iter()
        .filter(|c| {
            s.items[*c]
                .review
                .as_ref()
                .is_some_and(|r| r.pass == ReviewPass::Final)
                && s.items[*c].closed.is_none()
        })
        .cloned()
        .collect();
    assert_eq!(finals.len(), 1);
    let fresh = finals[0].to_string();
    assert_eq!(s.stage(&id(&fresh)), Some(Stage::Blocked));
    assert!(!s.merge_ready(&id("r1")));

    let offs = s.items[&id("v2")].findings.clone();
    for off in offs {
        let fix = derived_id("fix", &id("v2"), off).to_string();
        l.agent("w1", claimed(&fix, 1));
        l.agent("w1", done(&fix, 1, 0));
    }
    assert_eq!(state(&l).stage(&id(&fresh)), Some(Stage::Ready));
    l.agent("w4", claimed(&fresh, 1));
    l.agent("w4", verdict(&fresh, MergeVerdict::Merge));
    l.agent("w4", done(&fresh, 1, 0));
    let s = state(&l);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.merge_ready(&id("r1")));
    assert_eq!(
        s.items[&id("r1")].review_verdict.as_ref().unwrap().review,
        id(&fresh)
    );
}

#[test]
fn a_verdict_is_bounded_and_goes_stale_with_the_request() {
    let mut l = at_final();
    l.agent(
        "w3",
        WorkRecord::ReviewVerdict {
            item: id("v2"),
            attempt: 1,
            verdict: MergeVerdict::Merge,
            why: "x".repeat(MAX_VERDICT_WHY + 1),
            head: None,
        },
    );
    assert_eq!(last(&l), Some(Reject::TooLong));
    l.agent(
        "w3",
        WorkRecord::ReviewVerdict {
            item: id("v2"),
            attempt: 1,
            verdict: MergeVerdict::Merge,
            why: String::new(),
            head: None,
        },
    );
    assert_eq!(last(&l), Some(Reject::MissingField));

    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    assert!(state(&l).merge_ready(&id("r1")));
    // The root now reports another request: the verdict no longer applies.
    l.person(WorkRecord::AttemptClosed {
        item: id("r1"),
        attempt: 1,
    });
    let mut s = state(&l);
    s.items.get_mut(&id("r1")).unwrap().pr = Some("GetFelix/felix#10".into());
    assert!(!s.merge_ready(&id("r1")));
}

fn verdict_on(item: &str, head: &str) -> WorkRecord {
    WorkRecord::ReviewVerdict {
        item: id(item),
        attempt: 1,
        verdict: MergeVerdict::Merge,
        why: "reads fine".into(),
        head: Some(head.into()),
    }
}

#[test]
fn evidence_is_the_trackers_and_names_the_request_the_root_reports() {
    let mut l = reviewed();
    let s = state(&l);
    let e = s.current_evidence(&id("r1")).expect("evidence kept");
    assert_eq!((e.head.as_str(), e.checks.len()), (HEAD, 2));
    assert!(e.green());

    // Only the tracker writes it, on ingest's behalf.
    for (actor, who) in [(Actor::Agent, "w1"), (Actor::Person, "gabriel")] {
        let mut l = reviewed();
        l.push(who, actor, evidence("e9", CheckResult::Passed));
        assert_eq!(last(&l), Some(Reject::ActorNotAllowed));
    }
    // The same results on the same head again change nothing.
    l.tracker(evidence(HEAD, CheckResult::Passed));
    assert_eq!(last(&l), Some(Reject::Duplicate));
    // Another request than the root reports.
    let mut other = evidence("e9", CheckResult::Passed);
    if let WorkRecord::CheckEvidence { pr, .. } = &mut other {
        *pr = "GetFelix/felix#10".into();
    }
    l.tracker(other);
    assert_eq!(last(&l), Some(Reject::WrongPr));
    // Bounded: no checks, an empty name, too many, too long.
    let mut none = evidence("e9", CheckResult::Passed);
    if let WorkRecord::CheckEvidence { checks, .. } = &mut none {
        checks.clear();
    }
    l.tracker(none);
    assert_eq!(last(&l), Some(Reject::MissingField));
    let mut many = evidence("e9", CheckResult::Passed);
    if let WorkRecord::CheckEvidence { checks, .. } = &mut many {
        let one = checks[0].clone();
        checks.extend(std::iter::repeat_n(one, MAX_EVIDENCE_CHECKS));
    }
    l.tracker(many);
    assert_eq!(last(&l), Some(Reject::LimitReached));
    let mut long = evidence("e9", CheckResult::Passed);
    if let WorkRecord::CheckEvidence { head, .. } = &mut long {
        *head = "a".repeat(MAX_HEAD + 1);
    }
    l.tracker(long);
    assert_eq!(last(&l), Some(Reject::TooLong));
    // A re-run's new results on the same head replace the old.
    let before = state(&l).rejections.len();
    l.tracker(evidence(HEAD, CheckResult::Failed));
    assert_eq!(state(&l).rejections.len(), before);
    assert!(!state(&l).current_evidence(&id("r1")).unwrap().green());
}

#[test]
fn a_skipped_check_is_not_a_pass() {
    let mut l = at_final();
    let mut skipped = evidence("e2", CheckResult::NotRun);
    if let WorkRecord::CheckEvidence { checks, .. } = &mut skipped {
        checks.truncate(1);
    }
    l.tracker(skipped);
    l.agent("w3", verdict_on("v2", "e2"));
    let s = state(&l);
    assert!(!s.current_evidence(&id("r1")).unwrap().green());
    assert!(!s.merge_ready(&id("r1")), "nothing ran, so nothing passed");
}

#[test]
fn a_verdict_is_on_the_head_ci_settled_on() {
    // Without a head named, the verdict takes the evidence's.
    let mut l = at_final();
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    let s = state(&l);
    let v = s.items[&id("r1")].review_verdict.clone().unwrap();
    assert_eq!(v.head.as_deref(), Some(HEAD));
    assert!(s.merge_ready(&id("r1")));
    assert!(!s.verdict_behind_head(&id("r1")));

    // A reviewer that read an older head than CI settled on is refused.
    let mut l = at_final();
    l.tracker(evidence("e2", CheckResult::Passed));
    l.agent("w3", verdict_on("v2", HEAD));
    assert_eq!(last(&l), Some(Reject::StaleHead));
    l.agent("w3", verdict_on("v2", "e2"));
    assert_eq!(state(&l).rejections.len(), 1);
    assert!(state(&l).merge_ready(&id("r1")));

    // A head named before CI settled waits for that head's evidence.
    let mut l = reviewed_with(false);
    l.person(WorkRecord::FormatRaised {
        to: crate::work::FORMAT_V35,
    });
    l.agent("w2", claimed("v1", 1));
    l.agent("w2", done("v1", 1, 0));
    l.agent("w3", claimed("v2", 1));
    l.agent("w3", verdict_on("v2", "e3"));
    assert_eq!(state(&l).rejections.len(), 0);
    assert!(!state(&l).merge_ready(&id("r1")), "no evidence yet");
    l.tracker(evidence("e3", CheckResult::Passed));
    assert!(state(&l).merge_ready(&id("r1")));
}

#[test]
fn a_push_after_the_verdict_takes_merge_ready_away() {
    let mut l = at_final();
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    assert!(state(&l).merge_ready(&id("r1")));
    // The author pushed again and CI settled green on the new head.
    l.tracker(evidence("e2", CheckResult::Passed));
    let s = state(&l);
    assert!(!s.merge_ready(&id("r1")), "the review read {HEAD}, not e2");
    assert!(s.verdict_behind_head(&id("r1")));
    // The new head gets a fresh final review of the same tier, one however
    // often CI settles on it again.
    let fresh = |s: &State| -> Vec<ItemId> {
        s.items[&id("r1")]
            .children
            .iter()
            .filter(|c| {
                let i = &s.items[*c];
                i.review
                    .as_ref()
                    .is_some_and(|r| r.pass == ReviewPass::Final)
                    && i.closed.is_none()
                    && i.hold.is_none()
            })
            .cloned()
            .collect()
    };
    let opened = fresh(&s);
    assert_eq!(opened.len(), 1);
    assert_eq!(s.items[&opened[0]].review.as_ref().unwrap().tier, "deep");
    l.tracker(evidence("e3", CheckResult::Passed));
    assert_eq!(fresh(&state(&l)), opened);
    // Its verdict on the new head makes the request ready again.
    l.agent("w4", claimed(opened[0].as_str(), 1));
    l.agent("w4", verdict_on(opened[0].as_str(), "e3"));
    assert!(
        state(&l).merge_ready(&id("r1")),
        "{:?}",
        state(&l).rejections
    );
    // A verdict given before format 35 names no head and never counts.
    let mut s = state(&l);
    s.items
        .get_mut(&id("r1"))
        .unwrap()
        .review_verdict
        .as_mut()
        .unwrap()
        .head = None;
    assert!(!s.merge_ready(&id("r1")));
    // Red evidence on the reviewed head is not ready either.
    let mut l = at_final();
    l.agent("w3", verdict("v2", MergeVerdict::Merge));
    l.tracker(evidence(HEAD, CheckResult::Failed));
    assert!(!state(&l).merge_ready(&id("r1")));
}

#[test]
fn a_revert_check_is_evidence_on_a_decision() {
    let mut l = held_root();
    let with = |check: Option<RevertCheck>| WorkRecord::Decision {
        item: id("r1"),
        attempt: 1,
        phase: Phase::Verify,
        so_far: "fix in".into(),
        question: String::new(),
        options: vec![],
        chosen: String::new(),
        why: "test guards it".into(),
        commit: "abc".into(),
        evidence: vec![],
        revert_check: check,
        assumed: false,
    };
    let check = |failed, passed| {
        Some(RevertCheck {
            test: "reads_see_a_fresh_write".into(),
            failed_without_fix: failed,
            passed_with_fix: passed,
        })
    };
    let proven = l.agent("w1", with(check(true, true)));
    l.agent("w1", with(check(false, true)));
    l.agent("w1", with(None));
    assert_eq!(state(&l).rejections.len(), 0);
    let p = &state(&l).items[&id("r1")].paths[0];
    assert_eq!(p.decisions.len(), 3);
    // Only a test that failed without the fix and passed with it counts.
    assert_eq!(p.proven, vec![proven]);

    l.agent(
        "w1",
        with(Some(RevertCheck {
            test: "t".repeat(MAX_REVERT_TEST + 1),
            failed_without_fix: true,
            passed_with_fix: true,
        })),
    );
    assert_eq!(last(&l), Some(Reject::TooLong));
    l.agent(
        "w1",
        with(Some(RevertCheck {
            test: String::new(),
            failed_without_fix: true,
            passed_with_fix: true,
        })),
    );
    assert_eq!(last(&l), Some(Reject::MissingField));
}

#[test]
fn spend_sums_claim_costs_per_root_reviewer_tier_and_repo() {
    // Below format 8, so a report carries a cost with no usage.
    let mut l = reviewed_with(false);
    l.agent("w2", claimed("v1", 1));
    l.agent("w2", done("v1", 1, 100));
    l.agent("w3", claimed("v2", 1));
    l.agent(
        "w3",
        WorkRecord::Released {
            item: id("v2"),
            attempt: 1,
            reason: None,
            why: None,
            cost_micros: 300,
            usage: Vec::new(),
            floor_micros: 0,
        },
    );
    l.tracker(WorkRecord::Imported {
        item: id("r2"),
        source: "github".into(),
        upstream_id: "GetFelix/felix-gateway#3".into(),
        title: "gap".into(),
        labels: vec![],
        milestone: None,
        outside: false,
    });
    l.person(WorkRecord::Accepted {
        item: id("r2"),
        tier: None,
        triage_skipped: None,
        admitted_by: None,
    });
    l.agent("w1", claimed("r2", 1));
    l.agent("w1", done("r2", 1, 1_000));
    let s = state(&l);
    assert_eq!(s.rejections, vec![]);

    let spend = s.spend();
    assert_eq!(spend.total_micros, 1_400);
    assert_eq!(
        spend.by_root,
        BTreeMap::from([(id("r1"), 400), (id("r2"), 1_000)])
    );
    assert_eq!(
        spend.by_review_tier,
        BTreeMap::from([("fast".to_owned(), 100), ("deep".to_owned(), 300)])
    );
    // Reviews have no repo of their own; they count where their root lands.
    assert_eq!(
        spend.by_repo,
        BTreeMap::from([
            ("github:GetFelix/felix".to_owned(), 400),
            ("github:GetFelix/felix-gateway".to_owned(), 1_000),
        ])
    );
}

#[test]
fn spend_of_a_root_without_a_repo_counts_in_totals_but_not_by_repo() {
    let mut l = Log::default();
    l.tracker(WorkRecord::Imported {
        item: id("r1"),
        source: "github".into(),
        upstream_id: "no-repo-id".into(),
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
    l.agent("w1", done("r1", 1, 500));
    let s = state(&l);
    assert_eq!(s.rejections.len(), 0);

    let spend = s.spend();
    assert_eq!(spend.total_micros, 500);
    assert_eq!(spend.by_root, BTreeMap::from([(id("r1"), 500)]));
    assert!(spend.by_repo.is_empty());
}

#[test]
fn a_review_is_not_assigned_to_an_agent_that_worked_its_tree() {
    let mut l = reviewed();
    let to = |a: &str| WorkRecord::Reassigned {
        item: id("v1"),
        to: Some(crate::work::Assignee::Agent(key(a))),
    };
    l.person(to("w1"));
    assert_eq!(last(&l), Some(Reject::SelfReview));
    l.person(to("w2"));
    assert_eq!(state(&l).rejections.len(), 1);
}

/// Repo rules with `checks`, each mapped to a CI check when `ci` names it.
fn rules(checks: &[&str], ci: &[(&str, &str)]) -> WorkRecord {
    WorkRecord::RulesSet {
        target: felix(),
        root: None,
        text: None,
        checks: Some(checks.iter().map(|c| (*c).to_owned()).collect()),
        vocabulary: None,
        ci: (!ci.is_empty()).then(|| {
            ci.iter()
                .map(|(c, n)| ((*c).to_owned(), (*n).to_owned()))
                .collect()
        }),
    }
}

#[test]
fn a_rules_check_mapped_to_ci_must_pass_in_ci_before_merge_ready() {
    let ready_with = |r: WorkRecord| {
        let mut l = at_final();
        l.person(WorkRecord::FormatRaised {
            to: crate::work::FORMAT_V36,
        });
        l.person(r);
        l.agent("w3", verdict("v2", MergeVerdict::Merge));
        let s = state(&l);
        assert!(s.rejections.is_empty(), "{:?}", s.rejections);
        (s.merge_ready(&id("r1")), s.rule_checks(&id("r1")))
    };
    // The test check passed in CI: ready.
    let (ready, checks) = ready_with(rules(
        &["cargo test", "task lint"],
        &[("cargo test", "test")],
    ));
    assert!(ready);
    assert_eq!(checks[0].result, Some(CheckResult::Passed));
    // A check with no mapping is the agent's own to run, and blocks nothing.
    assert_eq!((checks[1].ci.as_deref(), checks[1].result), (None, None));
    // CI skipped the docs check: a skip is not a pass, so it is not ready.
    let (ready, checks) = ready_with(rules(
        &["cargo test", "task docs"],
        &[("cargo test", "test"), ("task docs", "docs")],
    ));
    assert!(!ready);
    assert_eq!(checks[1].result, Some(CheckResult::NotRun));
    // A CI check that never reported has not passed either.
    let (ready, checks) = ready_with(rules(&["cargo test"], &[("cargo test", "e2e")]));
    assert!(!ready);
    assert_eq!(checks[0].result, Some(CheckResult::NotRun));
}

#[test]
fn a_ci_mapping_names_the_records_own_checks() {
    let mut l = reviewed();
    l.person(WorkRecord::FormatRaised {
        to: crate::work::FORMAT_V36,
    });
    // A command the record does not list, an empty name, or no checks at all.
    l.person(rules(&["cargo test"], &[("task lint", "lint")]));
    l.person(rules(&["cargo test"], &[("cargo test", "")]));
    let mut none = rules(&["cargo test"], &[("cargo test", "test")]);
    if let WorkRecord::RulesSet { checks, .. } = &mut none {
        *checks = None;
    }
    l.person(none);
    let s = state(&l);
    assert_eq!(s.rejections.len(), 3);
    assert!(s.rejections.iter().all(|r| r.why == Reject::BadCheck));

    // A vocabulary-only record keeps the scope's checks and their mapping.
    l.person(rules(&["cargo test"], &[("cargo test", "test")]));
    l.person(WorkRecord::RulesSet {
        target: felix(),
        root: None,
        text: None,
        checks: None,
        vocabulary: Some(Vocabulary {
            types: vec!["bug".into()],
            ..Default::default()
        }),
        ci: None,
    });
    let s = state(&l);
    assert_eq!(s.rejections.len(), 3, "{:?}", s.rejections);
    let r = s.rules_for(&id("r1")).unwrap();
    assert_eq!(r.ci.get("cargo test").map(String::as_str), Some("test"));

    // A root's own checks never borrow the repo's mapping.
    l.person(WorkRecord::RulesSet {
        target: felix(),
        root: Some(id("r1")),
        text: None,
        checks: Some(vec!["cargo test".into()]),
        vocabulary: None,
        ci: None,
    });
    assert!(state(&l).rules_for(&id("r1")).unwrap().ci.is_empty());
    // Below format 36 the mapping is refused.
    let mut l = reviewed();
    l.person(rules(&["cargo test"], &[("cargo test", "test")]));
    assert_eq!(last(&l), Some(Reject::Format));
}

mod auto_merge;
mod baselines;
mod checks;
mod holdouts;
mod lanes;
mod replay;
mod structure;
mod verification;
