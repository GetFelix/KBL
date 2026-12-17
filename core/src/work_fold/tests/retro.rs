//! The retro station (format 40): a repo's repeated failures open one retro,
//! whose holder proposes a change a person decides.

use super::*;
use crate::work::{
    FORMAT_V39, FORMAT_V40, MAX_RETRO_THRESHOLD, RETRO_THRESHOLD, RetroChange, Severity,
};

const A: &str = "GetFelix/kbl";
const B: &str = "GetFelix/felix";

fn target(repo: &str) -> Target {
    Target {
        source: "github".into(),
        repo: repo.into(),
    }
}

/// A root in `repo`, accepted.
fn root(l: &mut Log, item: &str, repo: &str) {
    l.tracker(WorkRecord::Imported {
        item: id(item),
        source: "github".into(),
        upstream_id: format!("{repo}#{item}"),
        title: format!("bug {item}"),
        labels: vec![],
        milestone: None,
        outside: false,
    });
    l.person(WorkRecord::Accepted {
        item: id(item),
        tier: Some(1),
        triage_skipped: None,
        admitted_by: None,
    });
}

fn released(item: &str, attempt: u32) -> WorkRecord {
    WorkRecord::Released {
        item: id(item),
        attempt,
        reason: Some("tests fail".into()),
        why: None,
        cost_micros: 0,
        usage: Vec::new(),
        floor_micros: 0,
    }
}

/// A root in `repo` whose first attempt an agent released as failed: one
/// signal. Answers the release's offset.
fn failed(l: &mut Log, item: &str, repo: &str) -> u64 {
    root(l, item, repo);
    l.agent("w1", claimed(item, 1));
    l.agent("w1", released(item, 1))
}

fn raised() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V40 });
    l
}

fn retros(s: &State) -> Vec<&Item> {
    s.items
        .values()
        .filter(|i| i.work == WorkKind::Retro)
        .collect()
}

fn open_retro(s: &State) -> ItemId {
    let open: Vec<_> = s.open_retros().collect();
    assert_eq!(open.len(), 1, "{:?}", s.retros);
    open[0].id.clone()
}

fn retro_set(repo: &str, threshold: Option<u32>, off: bool) -> WorkRecord {
    WorkRecord::RetroSet {
        target: target(repo),
        threshold,
        off,
    }
}

fn propose(item: &ItemId, change: RetroChange, signals: Vec<u64>) -> WorkRecord {
    WorkRecord::RetroProposed {
        item: item.clone(),
        attempt: 1,
        change,
        why: "every one of them skipped the lint".into(),
        signals,
    }
}

fn rules_text(text: &str) -> RetroChange {
    RetroChange::Rules { text: text.into() }
}

#[test]
fn a_repo_that_reaches_the_threshold_opens_one_ready_retro() {
    let mut l = raised();
    let mut at = Vec::new();
    for n in 1..=4 {
        at.push(failed(&mut l, &format!("r{n}"), A));
    }
    assert!(
        retros(&fold(&l.0)).is_empty(),
        "four signals are below five"
    );
    at.push(failed(&mut l, "r5", A));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let r = &s.items[&open_retro(&s)];
    assert_eq!(r.parent, None);
    assert_eq!(r.tier, Some(TIERS - 1));
    assert_eq!(r.target, Some(target(A)));
    assert_eq!(s.stage(&r.id), Some(Stage::Ready));
    assert!(s.budgets.contains_key(&r.id));
    let note = r.retro.as_ref().unwrap();
    assert_eq!((note.count, note.threshold), (5, RETRO_THRESHOLD));
    assert_eq!(
        note.signals.iter().map(|x| x.at).collect::<Vec<_>>(),
        at,
        "the signals by reference, oldest first"
    );
    assert!(
        note.signals
            .iter()
            .all(|x| x.kind == SignalKind::FailedAttempt && x.attempt == Some(1))
    );
    // One context entry per signal, pointing at its record.
    assert_eq!(r.context.len(), 5);
    assert_eq!(r.context[&key("signal_001")], at[0]);
    assert_eq!(r.context[&key("signal_005")], at[4]);
    // A sixth signal while it is open opens no other and is not kept.
    failed(&mut l, "r6", A);
    let s = fold(&l.0);
    assert_eq!(retros(&s).len(), 1);
    assert!(s.retro_scope(&target(A)).unwrap().signals.is_empty());
}

#[test]
fn signals_of_another_repo_do_not_count() {
    let mut l = raised();
    for n in 1..=4 {
        failed(&mut l, &format!("a{n}"), A);
        failed(&mut l, &format!("b{n}"), B);
    }
    let s = fold(&l.0);
    assert!(retros(&s).is_empty());
    assert_eq!(s.retro_scope(&target(A)).unwrap().signals.len(), 4);
    assert_eq!(s.retro_scope(&target(B)).unwrap().signals.len(), 4);
    failed(&mut l, "b5", B);
    let s = fold(&l.0);
    let r = &s.items[&open_retro(&s)];
    assert_eq!(r.target, Some(target(B)));
}

#[test]
fn an_older_log_collects_nothing_and_refuses_retro_records() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V39 });
    for n in 1..=6 {
        failed(&mut l, &format!("r{n}"), A);
    }
    l.person(retro_set(A, Some(2), false));
    let s = fold(&l.0);
    assert!(retros(&s).is_empty());
    assert!(s.retros.is_empty());
    assert_eq!(last_rejection(&l), Some(Reject::Format));
    // A retro is the fold's alone: no route proposes one.
    let mut l = raised();
    l.person(proposed("x1", None, "k", WorkKind::Retro));
    assert_eq!(last_rejection(&l), Some(Reject::FeatureItem));
}

#[test]
fn the_next_retro_waits_for_the_first_to_close_and_counts_only_what_came_after() {
    let mut l = raised();
    for n in 1..=5 {
        failed(&mut l, &format!("r{n}"), A);
    }
    let first = open_retro(&fold(&l.0));
    // Four more while it is open, then it closes with no proposal.
    for n in 6..=9 {
        failed(&mut l, &format!("r{n}"), A);
    }
    l.agent("w2", claimed(first.as_str(), 1));
    l.agent("w2", done(first.as_str(), 1, 0));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.items[&first].closed, Some(Closure::Completed));
    assert!(
        s.open_retros().next().is_none(),
        "the four came while it was open"
    );
    let scope = s.retro_scope(&target(A)).unwrap();
    assert_eq!(scope.last.as_ref(), Some(&first));
    assert!(scope.signals.is_empty());
    let mut after = Vec::new();
    for n in 10..=14 {
        after.push(failed(&mut l, &format!("r{n}"), A));
    }
    let s = fold(&l.0);
    let second = open_retro(&s);
    assert_ne!(second, first);
    let note = s.items[&second].retro.as_ref().unwrap();
    assert_eq!(note.signals.iter().map(|x| x.at).collect::<Vec<_>>(), after);
}

#[test]
fn a_retro_s_own_failures_are_no_signal() {
    let mut l = raised();
    l.person(retro_set(A, Some(1), false));
    failed(&mut l, "r1", A);
    let first = open_retro(&fold(&l.0));
    l.agent("w2", claimed(first.as_str(), 1));
    l.agent("w2", released(first.as_str(), 1));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert!(s.retro_scope(&target(A)).unwrap().signals.is_empty());
    assert_eq!(retros(&s).len(), 1);
}

#[test]
fn a_person_sets_the_threshold_or_turns_retros_off() {
    let mut l = raised();
    l.agent("w1", retro_set(A, Some(2), false));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.person(retro_set(A, Some(0), false));
    assert_eq!(last_rejection(&l), Some(Reject::BadRetro));
    l.person(retro_set(A, Some(MAX_RETRO_THRESHOLD + 1), false));
    assert_eq!(last_rejection(&l), Some(Reject::BadRetro));
    l.person(retro_set(A, Some(2), false));
    failed(&mut l, "r1", A);
    assert!(retros(&fold(&l.0)).is_empty());
    failed(&mut l, "r2", A);
    let s = fold(&l.0);
    assert_eq!(
        s.items[&open_retro(&s)].retro.as_ref().unwrap().threshold,
        2
    );

    // Off collects nothing at all.
    let mut l = raised();
    l.person(retro_set(A, None, true));
    for n in 1..=6 {
        failed(&mut l, &format!("r{n}"), A);
    }
    let s = fold(&l.0);
    assert!(retros(&s).is_empty());
    assert!(s.retro_scope(&target(A)).unwrap().signals.is_empty());

    // A lower threshold the signals already reach opens the retro at once.
    let mut l = raised();
    for n in 1..=3 {
        failed(&mut l, &format!("r{n}"), A);
    }
    assert!(retros(&fold(&l.0)).is_empty());
    l.person(retro_set(A, Some(3), false));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(retros(&s).len(), 1);
}

#[test]
fn findings_count_by_their_severity() {
    let sig = |kind, severity| RetroSignal {
        kind,
        item: id("r1"),
        attempt: None,
        at: 0,
        severity,
    };
    let f = |s| sig(SignalKind::Finding, Some(s));
    let scattered = [
        f(Severity::Low),
        f(Severity::Medium),
        f(Severity::High),
        f(Severity::Critical),
    ];
    assert_eq!(retro_count(&scattered), 1);
    let same = [f(Severity::High), f(Severity::High), f(Severity::Low)];
    assert_eq!(retro_count(&same), 2);
    let mixed = [
        f(Severity::High),
        f(Severity::High),
        sig(SignalKind::Rework, None),
        sig(SignalKind::InaccurateSummary, None),
    ];
    assert_eq!(retro_count(&mixed), 4);
}

#[test]
fn an_inaccurate_summary_and_a_closed_attempt_are_signals() {
    let mut l = raised();
    l.person(retro_set(A, Some(2), false));
    root(&mut l, "r1", A);
    l.agent("w1", claimed("r1", 1));
    l.agent("w1", done("r1", 1, 0));
    let mark = l.person(WorkRecord::SummaryRated {
        item: id("r1"),
        attempt: 1,
        accurate: false,
    });
    l.person(WorkRecord::SummaryRated {
        item: id("r1"),
        attempt: 1,
        accurate: true,
    });
    root(&mut l, "r2", A);
    l.agent("w1", claimed("r2", 1));
    let closed = l.person(WorkRecord::AttemptClosed {
        item: id("r2"),
        attempt: 1,
    });
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let note = s.items[&open_retro(&s)].retro.clone().unwrap();
    let kinds: Vec<_> = note.signals.iter().map(|x| (x.kind, x.at)).collect();
    assert_eq!(
        kinds,
        [
            (SignalKind::InaccurateSummary, mark),
            (SignalKind::FailedAttempt, closed)
        ]
    );
}

/// A repo with rules, a retro open for it at threshold 2, claimed by w2.
/// Answers the log, the retro and its signals' offsets.
fn claimed_retro() -> (Log, ItemId, Vec<u64>) {
    let mut l = raised();
    l.person(WorkRecord::RulesSet {
        target: target(A),
        root: None,
        text: Some("Run the tests.".into()),
        checks: Some(vec!["cargo test".into()]),
        vocabulary: None,
        ci: None,
    });
    l.person(retro_set(A, Some(2), false));
    let at = vec![failed(&mut l, "r1", A), failed(&mut l, "r2", A)];
    let r = open_retro(&fold(&l.0));
    l.agent("w2", claimed(r.as_str(), 1));
    (l, r, at)
}

#[test]
fn an_accepted_rules_proposal_is_the_rules_a_later_claim_carries() {
    let (mut l, r, at) = claimed_retro();
    let before = fold(&l.0).rules_for(&id("r1")).unwrap().version;
    l.agent(
        "w2",
        propose(
            &r,
            rules_text("Run the tests and cargo clippy."),
            at.clone(),
        ),
    );
    l.agent("w2", done(r.as_str(), 1, 0));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    // Done with a proposal waits for a person.
    assert_eq!(s.items[&r].closed, None);
    assert_eq!(s.stage(&r), Some(Stage::InReview));
    assert_eq!(s.rules_for(&id("r1")).unwrap().version, before);
    // Only a person decides.
    l.agent("w2", WorkRecord::RetroAccepted { item: r.clone() });
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    let accepted = l.person(WorkRecord::RetroAccepted { item: r.clone() });
    let s = fold(&l.0);
    assert_eq!(s.rejections.len(), 1);
    assert_eq!(s.items[&r].closed, Some(Closure::Completed));
    let rules = s.rules_for(&id("r1")).unwrap();
    assert_eq!(rules.version, accepted);
    assert_eq!(
        rules.text.as_deref(),
        Some("Run the tests and cargo clippy.")
    );
    assert_eq!(rules.checks, ["cargo test"], "the other keys stay");
    let p = s.items[&r]
        .retro
        .as_ref()
        .unwrap()
        .proposal
        .as_ref()
        .unwrap();
    assert!(p.decided.as_ref().unwrap().accepted);
    // A new root in the repo is claimed under the new version.
    root(&mut l, "r9", A);
    assert_eq!(fold(&l.0).rules_for(&id("r9")).unwrap().version, accepted);
    // A second decision is refused.
    l.person(WorkRecord::RetroRejected {
        item: r.clone(),
        reason: String::new(),
    });
    assert_eq!(last_rejection(&l), Some(Reject::ProposalClosed));
    // And the repo counts again from its close.
    assert!(fold(&l.0).retro_scope(&target(A)).unwrap().open.is_none());
}

#[test]
fn a_rules_text_proposal_goes_stale_when_a_person_changes_the_rules() {
    let (mut l, r, at) = claimed_retro();
    l.agent("w2", propose(&r, rules_text("Run clippy."), at));
    l.agent("w2", done(r.as_str(), 1, 0));
    l.person(WorkRecord::RulesSet {
        target: target(A),
        root: None,
        text: Some("Run the tests twice.".into()),
        checks: None,
        vocabulary: None,
        ci: None,
    });
    l.person(WorkRecord::RetroAccepted { item: r.clone() });
    assert_eq!(last_rejection(&l), Some(Reject::StaleProposal));
    l.person(WorkRecord::RetroRejected {
        item: r.clone(),
        reason: "already changed".into(),
    });
    let s = fold(&l.0);
    assert_eq!(s.items[&r].closed, Some(Closure::Completed));
    assert_eq!(
        s.rules_for(&id("r1")).unwrap().text.as_deref(),
        Some("Run the tests twice.")
    );
}

#[test]
fn an_accepted_check_is_added_with_its_ci_mapping() {
    let (mut l, r, at) = claimed_retro();
    l.agent(
        "w2",
        propose(
            &r,
            RetroChange::Check {
                command: "cargo clippy -- -D warnings".into(),
                ci: Some("clippy".into()),
            },
            vec![at[0]],
        ),
    );
    l.agent("w2", done(r.as_str(), 1, 0));
    let accepted = l.person(WorkRecord::RetroAccepted { item: r.clone() });
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let rules = s.rules_for(&id("r2")).unwrap();
    assert_eq!(rules.version, accepted);
    assert_eq!(rules.text.as_deref(), Some("Run the tests."));
    assert_eq!(rules.checks, ["cargo test", "cargo clippy -- -D warnings"]);
    assert_eq!(rules.ci["cargo clippy -- -D warnings"], "clippy");
}

#[test]
fn an_accepted_procedure_edit_is_recorded_and_changes_no_rules() {
    let (mut l, r, at) = claimed_retro();
    l.agent(
        "w2",
        propose(
            &r,
            RetroChange::Procedure {
                procedure: "kbl-fix".into(),
                text: "Add: run the linter before pushing.".into(),
            },
            at,
        ),
    );
    l.agent("w2", done(r.as_str(), 1, 0));
    let version = fold(&l.0).rules_for(&id("r1")).unwrap().version;
    l.person(WorkRecord::RetroAccepted { item: r.clone() });
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.rules_for(&id("r1")).unwrap().version, version);
    assert_eq!(s.items[&r].closed, Some(Closure::Completed));
    let p = s.items[&r]
        .retro
        .as_ref()
        .unwrap()
        .proposal
        .as_ref()
        .unwrap();
    assert!(p.decided.as_ref().unwrap().accepted);
}

#[test]
fn a_proposal_cites_the_retro_s_own_signals_once_and_only_its_holder_makes_one() {
    let (mut l, r, at) = claimed_retro();
    l.agent("w3", propose(&r, rules_text("x"), at.clone()));
    assert_eq!(last_rejection(&l), Some(Reject::NotHolder));
    l.agent("w2", propose(&r, rules_text("x"), vec![at[0], 999]));
    assert_eq!(last_rejection(&l), Some(Reject::BadRetro));
    l.agent("w2", propose(&r, rules_text("x"), vec![at[0], at[0]]));
    assert_eq!(last_rejection(&l), Some(Reject::BadRetro));
    l.agent("w2", propose(&r, rules_text("x"), Vec::new()));
    assert_eq!(last_rejection(&l), Some(Reject::MissingField));
    l.agent(
        "w2",
        propose(
            &r,
            RetroChange::Procedure {
                procedure: "fix".into(),
                text: "x".into(),
            },
            at.clone(),
        ),
    );
    assert_eq!(last_rejection(&l), Some(Reject::BadRetro));
    l.agent(
        "w2",
        propose(
            &r,
            RetroChange::Check {
                command: "cargo test".into(),
                ci: None,
            },
            at.clone(),
        ),
    );
    assert_eq!(
        last_rejection(&l),
        Some(Reject::Duplicate),
        "already a check"
    );
    // A person cannot decide before there is a proposal, nor while it is held.
    l.person(WorkRecord::RetroAccepted { item: r.clone() });
    assert_eq!(last_rejection(&l), Some(Reject::NotReady));
    let n = l.0.len();
    l.agent("w2", propose(&r, rules_text("Run clippy."), at.clone()));
    l.agent("w2", propose(&r, rules_text("Run fmt."), at));
    assert_eq!(last_rejection(&l), Some(Reject::Duplicate), "one per retro");
    assert_eq!(fold(&l.0[..=n]).rejections.len(), 7);
    // A retro with no proposal is let go and decided by nobody.
    let mut l = raised();
    l.person(retro_set(A, Some(1), false));
    failed(&mut l, "r1", A);
    let r = open_retro(&fold(&l.0));
    l.person(WorkRecord::RetroAccepted { item: r.clone() });
    assert_eq!(last_rejection(&l), Some(Reject::BadRetro));
}

#[test]
fn a_failed_rules_check_and_findings_of_one_severity_are_signals() {
    use crate::work::{CheckResult, CheckRun, FindingVerdict, ReviewPass, ReviewSpec};
    const PR: &str = "GetFelix/kbl#9";
    let mut l = raised();
    l.person(retro_set(A, Some(3), false));
    l.person(WorkRecord::RulesSet {
        target: target(A),
        root: None,
        text: None,
        checks: Some(vec!["cargo test".into()]),
        vocabulary: None,
        ci: Some([("cargo test".to_owned(), "test".to_owned())].into()),
    });
    root(&mut l, "r1", A);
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
    let evidence = |result| WorkRecord::CheckEvidence {
        item: id("r1"),
        pr: PR.into(),
        head: "a1".into(),
        checks: vec![
            CheckRun {
                name: "test".into(),
                result,
                url: String::new(),
            },
            CheckRun {
                name: "lint".into(),
                result: CheckResult::Failed,
                url: String::new(),
            },
        ],
    };
    // A check no rules check maps to is not a rules check.
    let mut other = evidence(CheckResult::Passed);
    if let WorkRecord::CheckEvidence { head, .. } = &mut other {
        *head = "a0".into();
    }
    l.tracker(other);
    let red = l.tracker(evidence(CheckResult::Failed));
    l.tracker(WorkRecord::Proposed {
        item: id("v1"),
        parent: Some(id("r1")),
        key: key("v1"),
        work: WorkKind::Review,
        title: "review".into(),
        review: Some(ReviewSpec {
            pass: ReviewPass::First,
            tier: "fast".into(),
            pr: PR.into(),
        }),
    });
    l.agent("w3", claimed("v1", 1));
    let finding = |severity, verdict| WorkRecord::Finding {
        item: id("v1"),
        attempt: 1,
        severity,
        file: "src/read.rs".into(),
        line: 8,
        title: "stale read".into(),
        scenario: "restart between fill and read".into(),
        verdict,
    };
    let f1 = l.agent("w3", finding(Severity::High, FindingVerdict::Fix));
    l.agent("w3", finding(Severity::High, FindingVerdict::Dismiss));
    l.agent("w3", finding(Severity::Low, FindingVerdict::Defer));
    assert!(
        retros(&fold(&l.0)).is_empty(),
        "one rules check and one finding of each severity"
    );
    let f2 = l.agent("w3", finding(Severity::High, FindingVerdict::Defer));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let note = s.items[&open_retro(&s)].retro.clone().unwrap();
    let got: Vec<_> = note.signals.iter().map(|x| (x.kind, x.at)).collect();
    assert_eq!(got[0], (SignalKind::FailedRulesCheck, red));
    assert_eq!(got[1], (SignalKind::Finding, f1));
    assert_eq!(got.last(), Some(&(SignalKind::Finding, f2)));
    assert_eq!(note.count, 3);
    assert!(
        note.signals[1..].iter().all(|x| x.item == id("r1")),
        "a finding is about the root the review read"
    );
}
