//! Feature spaces (format 30): the ruling set and its version, the supersede
//! chain, proposals, `expected_version`, and the light.

use super::*;
use crate::work::{FORMAT_V29, FORMAT_V30, MAX_RULINGS, MAX_THREAD_ENTRIES, ThreadKind};

const COMMIT: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";
const COMMIT_2: &str = "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4";

fn feature(item: &str) -> WorkRecord {
    WorkRecord::FeatureCreated {
        item: id(item),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items: 60,
        max_depth: 4,
    }
}

fn commit(n: u32, version: u64) -> WorkRecord {
    WorkRecord::RulingCommitted {
        item: id("f1"),
        n,
        title: format!("D{n}"),
        text: format!("ruling {n}"),
        supersedes: None,
        from_proposal: None,
        expected_version: version,
    }
}

fn supersede(n: u32, old: u32, version: u64) -> WorkRecord {
    WorkRecord::RulingCommitted {
        item: id("f1"),
        n,
        title: format!("D{n}"),
        text: format!("ruling {n} replaces {old}"),
        supersedes: Some(old),
        from_proposal: None,
        expected_version: version,
    }
}

fn propose(p: u32) -> WorkRecord {
    WorkRecord::RulingProposed {
        item: id("f1"),
        p,
        title: format!("P{p}"),
        text: format!("proposal {p}"),
    }
}

fn link() -> WorkRecord {
    WorkRecord::SpecLinked {
        item: id("f1"),
        repo: "GetFelix/felix".into(),
        path: "docs/design/retention.md".into(),
    }
}

fn publish(commit: &str, covers: Vec<u32>) -> WorkRecord {
    WorkRecord::SpecPublished {
        item: id("f1"),
        commit: commit.into(),
        covers,
        resplit: false,
    }
}

fn entry(n: u32, kind: ThreadKind, reply_to: Option<u32>) -> WorkRecord {
    WorkRecord::ThreadEntry {
        item: id("f1"),
        n,
        entry_kind: kind,
        text: format!("entry {n}"),
        reply_to,
    }
}

fn reason(r: &str) -> String {
    r.into()
}

/// A log at format 30 with feature `f1`, created at offset 1.
fn created() -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(feature("f1"));
    l
}

fn rejections(l: &Log) -> Vec<(u64, Reject)> {
    fold(&l.0)
        .rejections
        .iter()
        .map(|r| (r.offset, r.why))
        .collect()
}

fn f1(s: &State) -> &Feature {
    &s.features[&id("f1")]
}

fn current(s: &State) -> Vec<u32> {
    f1(s).current().map(|r| r.n).collect()
}

fn light(l: &Log) -> FeatureLight {
    fold(&l.0).feature_light(&id("f1")).unwrap()
}

#[test]
fn feature_records_need_format_30() {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V29 });
    l.person(feature("f1"));
    let s = fold(&l.0);
    assert_eq!(s.rejections[0].why, Reject::Format);
    assert!(s.features.is_empty() && s.items.is_empty());
    // An old state writes no `features` key.
    assert!(serde_json::to_value(&s).unwrap().get("features").is_none());
    assert_eq!(feature("f1").format(), FORMAT_V30);
    assert_eq!(commit(1, 0).format(), FORMAT_V30);
}

#[test]
fn only_a_person_writes_feature_records() {
    let mut l = created();
    l.agent("w1", feature("f2"));
    l.tracker(feature("f3"));
    l.agent("w1", commit(1, 1));
    l.tracker(propose(1));
    let s = fold(&l.0);
    assert!(
        s.rejections
            .iter()
            .all(|r| r.why == Reject::ActorNotAllowed)
    );
    assert_eq!(s.rejections.len(), 4);
    assert!(f1(&s).rulings.is_empty() && f1(&s).proposals.is_empty());
    assert_eq!(s.features.len(), 1);
}

#[test]
fn a_feature_is_a_root_with_its_own_budget_that_is_never_claimed() {
    let mut l = created();
    l.agent("w1", claimed("f1", 1));
    l.person(WorkRecord::Closed {
        item: id("f1"),
        why: CloseWhy::Dismissed,
    });
    l.person(proposed("f9", None, "k", WorkKind::Feature));
    l.person(proposed("f9", Some("f1"), "k", WorkKind::Feature));
    let s = fold(&l.0);
    assert_eq!(
        rejections(&l),
        [
            (2, Reject::NotReady),
            (3, Reject::FeatureItem),
            (4, Reject::FeatureItem),
            (5, Reject::FeatureItem)
        ]
    );
    let f = &s.items[&id("f1")];
    assert_eq!(f.work, WorkKind::Feature);
    assert!(f.accepted && f.parent.is_none() && f.root == id("f1"));
    assert_eq!(s.stage(&id("f1")), Some(Stage::Blocked));
    let b = &s.budgets[&id("f1")];
    assert_eq!((b.items_left, b.max_depth), (59, 4));
    assert_eq!(f1(&s).version, 1);
    // A second create with the same id, and an empty budget, are refused.
    let mut l = created();
    l.person(feature("f1"));
    let mut empty = feature("f2");
    if let WorkRecord::FeatureCreated { items, .. } = &mut empty {
        *items = 0;
    }
    l.person(empty);
    assert_eq!(
        rejections(&l),
        [(2, Reject::Duplicate), (3, Reject::MissingField)]
    );
}

#[test]
fn a_commit_needs_the_version_it_read_and_moves_it() {
    let mut l = created();
    let first = l.person(commit(1, 1));
    // A second decider read version 1 too.
    let raced = l.person(commit(2, 1));
    let s = fold(&l.0);
    assert_eq!(rejections(&l), [(raced, Reject::RulingsMoved)]);
    assert_eq!(f1(&s).version, first);
    assert_eq!(current(&s), [1]);
    // Reading the new version, the commit lands and moves it again.
    let second = l.person(commit(2, first));
    let s = fold(&l.0);
    assert_eq!(f1(&s).version, second);
    assert_eq!(current(&s), [1, 2]);
    // Numbers are the next one, never skipped or reused.
    l.person(commit(4, second));
    l.person(commit(2, second));
    assert_eq!(
        rejections(&l)[1..],
        [
            (second + 1, Reject::BadNumber),
            (second + 2, Reject::BadNumber)
        ]
    );
}

#[test]
fn a_supersede_chain_is_a_line_and_only_its_end_is_current() {
    let mut l = created();
    let v1 = l.person(commit(1, 1));
    let v2 = l.person(commit(2, v1));
    let v3 = l.person(supersede(3, 1, v2));
    // D1 is no longer current, so a second supersede of it is refused.
    let twice = l.person(supersede(4, 1, v3));
    let unknown = l.person(supersede(4, 9, v3));
    let v4 = l.person(supersede(4, 3, v3));
    let s = fold(&l.0);
    assert_eq!(
        rejections(&l),
        [(twice, Reject::NotCurrent), (unknown, Reject::NotCurrent)]
    );
    assert_eq!(current(&s), [2, 4]);
    let f = f1(&s);
    assert_eq!(f.ruling(1).unwrap().superseded_by, Some(3));
    assert_eq!(f.ruling(3).unwrap().superseded_by, Some(4));
    assert_eq!(f.ruling(4).unwrap().supersedes, Some(3));
    // Superseded text stays on the state, struck through by the page.
    assert_eq!(f.ruling(1).unwrap().text, "ruling 1");
    assert_eq!(f.version, v4);
}

#[test]
fn the_current_set_is_capped_and_a_supersede_still_fits() {
    let mut l = created();
    let mut v = 1;
    for n in 1..=MAX_RULINGS as u32 {
        v = l.person(commit(n, v));
    }
    let over = l.person(commit(MAX_RULINGS as u32 + 1, v));
    let replaced = l.person(supersede(MAX_RULINGS as u32 + 1, 1, v));
    let s = fold(&l.0);
    assert_eq!(rejections(&l), [(over, Reject::TooManyRulings)]);
    assert_eq!(f1(&s).current().count(), MAX_RULINGS);
    assert_eq!(f1(&s).version, replaced);
}

#[test]
fn an_accept_reserves_the_next_ruling_for_its_own_commit() {
    let mut l = created();
    l.person(propose(1));
    l.person(propose(2));
    let skipped = l.person(propose(4));
    l.person(WorkRecord::ProposalAccepted {
        item: id("f1"),
        p: 1,
        ruling: 1,
    });
    // Another ruling cannot take the reserved number, nor another accept.
    let other = l.person(commit(1, 1));
    let second = l.person(WorkRecord::ProposalAccepted {
        item: id("f1"),
        p: 2,
        ruling: 1,
    });
    let wrong = l.person(WorkRecord::RulingCommitted {
        item: id("f1"),
        n: 1,
        title: "P2".into(),
        text: "edited".into(),
        supersedes: None,
        from_proposal: Some(2),
        expected_version: 1,
    });
    let landed = l.person(WorkRecord::RulingCommitted {
        item: id("f1"),
        n: 1,
        title: "P1".into(),
        text: "edited by the decider".into(),
        supersedes: None,
        from_proposal: Some(1),
        expected_version: 1,
    });
    let again = l.person(WorkRecord::ProposalAccepted {
        item: id("f1"),
        p: 1,
        ruling: 2,
    });
    let reject_accepted = l.person(WorkRecord::ProposalRejected {
        item: id("f1"),
        p: 1,
        reason: reason("too late"),
    });
    let rejected = l.person(WorkRecord::ProposalRejected {
        item: id("f1"),
        p: 2,
        reason: reason("not for v1"),
    });
    let unknown = l.person(WorkRecord::ProposalRejected {
        item: id("f1"),
        p: 9,
        reason: reason("no such"),
    });
    let s = fold(&l.0);
    assert_eq!(
        rejections(&l),
        [
            (skipped, Reject::BadNumber),
            (other, Reject::BadNumber),
            (second, Reject::BadNumber),
            (wrong, Reject::ProposalClosed),
            (again, Reject::ProposalClosed),
            (reject_accepted, Reject::ProposalClosed),
            (unknown, Reject::UnknownEntry),
        ]
    );
    let f = f1(&s);
    assert_eq!(f.version, landed);
    let r1 = f.ruling(1).unwrap();
    assert_eq!(r1.from_proposal, Some(1));
    assert_eq!(r1.text, "edited by the decider");
    // The proposal keeps the text it was made with.
    assert_eq!(f.proposal(1).unwrap().text, "proposal 1");
    assert_eq!(
        f.proposal(1).unwrap().state,
        ProposalState::Accepted { ruling: 1 }
    );
    assert_eq!(f.proposal(2).unwrap().state, ProposalState::Rejected);
    assert_eq!(f.proposal(2).unwrap().decided_at, Some(rejected));
    assert_eq!(f.proposals.len(), 2);
}

#[test]
fn a_closed_feature_takes_nothing_until_it_is_reopened() {
    let mut l = created();
    l.person(WorkRecord::FeatureReopened {
        item: id("f1"),
        reason: reason("not closed"),
    });
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: reason("shipped"),
    });
    let refused = [
        l.person(commit(1, 1)),
        l.person(propose(1)),
        l.person(link()),
        l.person(entry(1, ThreadKind::Comment, None)),
        l.person(WorkRecord::FeatureClosed {
            item: id("f1"),
            reason: reason("again"),
        }),
    ];
    assert_eq!(light(&l).light, Light::Closed);
    assert_eq!(fold(&l.0).stage(&id("f1")), Some(Stage::Closed));
    l.person(WorkRecord::FeatureReopened {
        item: id("f1"),
        reason: reason("one more"),
    });
    // Nothing refused while closed was queued.
    let s = fold(&l.0);
    assert!(f1(&s).rulings.is_empty() && f1(&s).thread.is_empty());
    let mut want = vec![(2, Reject::NotClosed)];
    want.extend(refused.map(|o| (o, Reject::FeatureClosed)));
    assert_eq!(rejections(&l), want);
    l.person(commit(1, 1));
    assert_eq!(current(&fold(&l.0)), [1]);
    // Feature records on an item that is not a feature are refused.
    l.tracker(imported("r1"));
    l.person(WorkRecord::FeatureClosed {
        item: id("r1"),
        reason: reason("no"),
    });
    assert_eq!(last_rejection(&l), Some(Reject::NotAFeature));
}

#[test]
fn a_spec_is_published_from_its_link_and_covers_known_rulings() {
    let mut l = created();
    let unlinked = l.person(publish(COMMIT, vec![]));
    l.person(link());
    let v1 = l.person(commit(1, 1));
    let short = l.person(publish("7c1e9a4", vec![]));
    let upper = l.person(publish(&COMMIT.to_uppercase(), vec![]));
    let unknown = l.person(publish(COMMIT, vec![2]));
    let repeat = l.person(publish(COMMIT, vec![1, 1]));
    l.person(publish(COMMIT, vec![1]));
    l.person(commit(2, v1));
    let s = fold(&l.0);
    assert_eq!(
        rejections(&l),
        [
            (unlinked, Reject::MissingField),
            (short, Reject::BadSpec),
            (upper, Reject::BadSpec),
            (unknown, Reject::BadSpec),
            (repeat, Reject::BadSpec)
        ]
    );
    let f = f1(&s);
    assert!(f.covered(1) && !f.covered(2));
    // A ruling records the newest published commit when it was committed.
    assert_eq!(f.ruling(1).unwrap().spec_commit, None);
    assert_eq!(f.ruling(2).unwrap().spec_commit.as_deref(), Some(COMMIT));
}

#[test]
fn thread_entries_are_numbered_and_resolved_once() {
    let mut l = created();
    l.person(entry(1, ThreadKind::Question, None));
    l.person(entry(2, ThreadKind::Comment, Some(1)));
    let skip = l.person(entry(4, ThreadKind::Comment, None));
    let ahead = l.person(entry(3, ThreadKind::Comment, Some(3)));
    let resolved = l.person(WorkRecord::ThreadResolved {
        item: id("f1"),
        entry: 1,
    });
    let twice = l.person(WorkRecord::ThreadResolved {
        item: id("f1"),
        entry: 1,
    });
    let missing = l.person(WorkRecord::ThreadResolved {
        item: id("f1"),
        entry: 7,
    });
    let s = fold(&l.0);
    assert_eq!(
        rejections(&l),
        [
            (skip, Reject::BadNumber),
            (ahead, Reject::UnknownEntry),
            (twice, Reject::NoChange),
            (missing, Reject::UnknownEntry)
        ]
    );
    let t = &f1(&s).thread;
    assert_eq!(t.len(), 2);
    assert_eq!(t[0].resolved, Some(resolved));
    assert_eq!(t[1].reply_to, Some(1));
}

#[test]
fn the_thread_is_capped() {
    let mut l = created();
    for n in 1..=MAX_THREAD_ENTRIES {
        l.person(entry(n, ThreadKind::Comment, None));
    }
    l.person(entry(MAX_THREAD_ENTRIES + 1, ThreadKind::Comment, None));
    assert_eq!(last_rejection(&l), Some(Reject::LimitReached));
    assert_eq!(f1(&fold(&l.0)).thread.len(), MAX_THREAD_ENTRIES as usize);
}

#[test]
fn the_light_goes_gray_red_amber_green_and_back() {
    let mut l = created();
    // Nothing published: gray, whatever else is open.
    l.person(entry(1, ThreadKind::Question, None));
    assert_eq!(light(&l).light, Light::Gray);
    l.person(link());
    l.person(publish(COMMIT, vec![]));
    // A question holds it red until resolved; a comment never does.
    let lt = light(&l);
    assert_eq!((lt.light, lt.open_questions.clone()), (Light::Red, vec![1]));
    l.person(WorkRecord::ThreadResolved {
        item: id("f1"),
        entry: 1,
    });
    l.person(entry(2, ThreadKind::Comment, None));
    // No work under the feature yet: amber.
    let lt = light(&l);
    assert_eq!((lt.light, lt.work_items), (Light::Amber, 0));
    // An uncovered ruling is red.
    let v = l.person(commit(1, 1));
    let lt = light(&l);
    assert_eq!((lt.light, lt.uncovered.clone()), (Light::Red, vec![1]));
    l.person(publish(COMMIT_2, vec![1]));
    // An open proposal is red.
    l.person(propose(1));
    assert_eq!(light(&l).open_proposals, [1]);
    assert_eq!(light(&l).light, Light::Red);
    l.person(WorkRecord::ProposalRejected {
        item: id("f1"),
        p: 1,
        reason: reason("no"),
    });
    // Work under the feature: the split and spec update the fold opened are
    // not work, a test item is.
    let lt = light(&l);
    assert_eq!((lt.light, lt.work_items, lt.items), (Light::Amber, 0, 2));
    l.person(proposed("t1", Some("f1"), "test", WorkKind::Test));
    l.agent("w1", claimed("t1", 1));
    l.agent("w1", done("t1", 1, 0));
    settle(&mut l);
    let lt = light(&l);
    assert_eq!(lt.light, Light::Green, "{lt:?}");
    assert!(lt.not_done.is_empty());
    // A new ruling that is not written into the spec turns it red again.
    // Publishing and proposals left the version where the last ruling put it.
    l.person(commit(2, v));
    assert_eq!(light(&l).uncovered, [2]);
    l.person(publish(COMMIT_2, vec![2]));
    settle(&mut l);
    assert_eq!(light(&l).light, Light::Green);
    // So does open work, and a person's dropped item counts as done.
    l.person(proposed("t2", Some("f1"), "t2", WorkKind::Test));
    assert_eq!(light(&l).light, Light::Amber);
    l.person(WorkRecord::Closed {
        item: id("t2"),
        why: CloseWhy::Dismissed,
    });
    assert_eq!(light(&l).light, Light::Green);
}

#[test]
fn an_item_in_needs_you_or_a_spent_budget_holds_the_light_red() {
    let mut l = created();
    l.person(link());
    l.person(publish(COMMIT, vec![]));
    l.person(proposed("t1", Some("f1"), "test", WorkKind::Test));
    l.person(WorkRecord::Flagged {
        item: id("t1"),
        flagged: true,
    });
    // Flagged needs format 7, which the raise to 30 includes.
    let lt = light(&l);
    assert_eq!(
        (lt.light, lt.needs_you.clone()),
        (Light::Red, vec![id("t1")])
    );
    l.person(WorkRecord::Flagged {
        item: id("t1"),
        flagged: false,
    });
    assert_eq!(light(&l).light, Light::Amber);
    // An agent's post past the budget marks it spent.
    l.person(WorkRecord::BudgetSet {
        root: id("f1"),
        items_left: 0,
        max_depth: 4,
        cost_left_micros: 1_000_000,
        redos_per_item: 3,
    });
    l.agent("w1", claimed("t1", 1));
    l.agent("w1", proposed("t3", Some("t1"), "more", WorkKind::Test));
    assert_eq!(last_rejection(&l), Some(Reject::OverBudget));
    let lt = light(&l);
    assert_eq!((lt.light, lt.budget_spent), (Light::Red, true));
    assert_eq!(fold(&l.0).stage(&id("f1")), Some(Stage::NeedsYou));
}

#[test]
fn a_refused_feature_record_leaves_no_trace() {
    let mut l = created();
    let v = l.person(commit(1, 1));
    let mut s = fold(&l.0);
    let before = s.clone();
    let stale = WorkLogged::new(0, key("lee"), Actor::Person, commit(2, 1));
    assert_eq!(s.try_apply(v + 1, &stale), Err(Reject::RulingsMoved));
    assert_eq!(s, before);
    // The fold is a function of the log: the same records give the same state and light.
    let json = serde_json::to_string(&s).unwrap();
    let back: State = serde_json::from_str(&json).unwrap();
    assert_eq!(back.features, s.features);
    assert_eq!(
        fold(&l.0).feature_light(&id("f1")),
        s.feature_light(&id("f1"))
    );
}

/// Finishes the `split` and `spec_update` items the fold opened under `f1`.
fn settle(l: &mut Log) {
    let s = fold(&l.0);
    let mut open: Vec<String> = (s.items.values())
        .filter(|i| i.root == id("f1") && i.closed.is_none())
        .filter(|i| matches!(i.work, WorkKind::Split | WorkKind::SpecUpdate))
        .map(|i| i.id.to_string())
        .collect();
    open.sort();
    for item in open {
        l.agent("w1", claimed(&item, 1));
        l.agent("w1", done(&item, 1, 0));
    }
}

/// A published, covered feature with one finished test item: green.
fn green() -> (Log, u64) {
    let mut l = created();
    l.person(link());
    let v = l.person(commit(1, 1));
    l.person(publish(COMMIT, vec![1]));
    l.person(proposed("t1", Some("f1"), "test", WorkKind::Test));
    l.agent("w1", claimed("t1", 1));
    l.agent("w1", done("t1", 1, 0));
    settle(&mut l);
    assert_eq!(light(&l).light, Light::Green);
    (l, v)
}

#[test]
fn an_accepted_proposal_whose_ruling_is_not_written_holds_the_light_red() {
    let (mut l, _) = green();
    l.person(propose(1));
    l.person(WorkRecord::ProposalAccepted {
        item: id("f1"),
        p: 1,
        ruling: 2,
    });
    let lt = light(&l);
    assert!(lt.open_proposals.is_empty() && lt.uncovered.is_empty());
    assert_eq!((lt.light, lt.reserved), (Light::Red, Some(1)));
}

#[test]
fn a_reservation_at_the_cap_clears_with_a_supersede() {
    let mut l = created();
    let mut v = 1;
    for n in 1..=MAX_RULINGS as u32 {
        v = l.person(commit(n, v));
    }
    l.person(propose(1));
    l.person(WorkRecord::ProposalAccepted {
        item: id("f1"),
        p: 1,
        ruling: MAX_RULINGS as u32 + 1,
    });
    let from = |supersedes| WorkRecord::RulingCommitted {
        item: id("f1"),
        n: MAX_RULINGS as u32 + 1,
        title: "P1".into(),
        text: "proposal 1".into(),
        supersedes,
        from_proposal: Some(1),
        expected_version: v,
    };
    let full = l.person(from(None));
    assert_eq!(last_rejection(&l), Some(Reject::TooManyRulings));
    assert_eq!(f1(&fold(&l.0)).reserved(), Some(1));
    let landed = l.person(from(Some(1)));
    let s = fold(&l.0);
    assert_eq!(rejections(&l), [(full, Reject::TooManyRulings)]);
    assert_eq!(f1(&s).reserved(), None);
    assert_eq!(f1(&s).version, landed);
    assert_eq!(light(&l).reserved, None);
}

#[test]
fn work_made_moot_by_an_agents_done_is_not_a_persons_drop() {
    let (mut l, _) = green();
    // t2 is still in review, and its unstarted augment child is cancelled as moot.
    l.person(proposed("t2", Some("f1"), "fix", WorkKind::Fix));
    l.agent("w1", claimed("t2", 1));
    l.agent("w1", proposed("a1", Some("t2"), "more", WorkKind::Augment));
    l.agent("w1", done("t2", 1, 0));
    let s = fold(&l.0);
    assert_eq!(s.items[&id("a1")].closed, Some(Closure::Cancelled));
    let lt = light(&l);
    assert_eq!(lt.light, Light::Amber);
    assert_eq!(lt.not_done, [id("a1"), id("t2")]);
    // Once the work it was cancelled under is done, so is the moot item.
    l.person(WorkRecord::Closed {
        item: id("t2"),
        why: CloseWhy::Merged,
    });
    assert_eq!(light(&l).light, Light::Green);
}

#[test]
fn an_item_dropped_by_sync_is_not_done() {
    let (mut l, _) = green();
    l.person(proposed("t2", Some("f1"), "t2", WorkKind::Test));
    l.tracker(WorkRecord::Closed {
        item: id("t2"),
        why: CloseWhy::Dismissed,
    });
    let s = fold(&l.0);
    assert!(s.items[&id("t2")].closed_by_sync);
    let lt = light(&l);
    assert_eq!((lt.light, lt.not_done), (Light::Amber, vec![id("t2")]));
}

#[test]
fn a_new_spec_file_resets_what_is_published_and_covered() {
    let (mut l, _) = green();
    let same = l.person(link());
    l.person(WorkRecord::SpecLinked {
        item: id("f1"),
        repo: "GetFelix/felix".into(),
        path: "docs/design/retention-v2.md".into(),
    });
    assert_eq!(rejections(&l), [(same, Reject::NoChange)]);
    let s = fold(&l.0);
    assert!(f1(&s).published.is_empty() && !f1(&s).covered(1));
    assert_eq!(light(&l).light, Light::Gray);
    l.person(publish(COMMIT_2, vec![]));
    assert_eq!(light(&l).uncovered, [1]);
    l.person(publish(COMMIT_2, vec![1]));
    settle(&mut l);
    assert_eq!(light(&l).light, Light::Green);
}

fn claimed_at(item: &str, attempt: u32, rulings_version: Option<u64>) -> WorkRecord {
    WorkRecord::Claimed {
        item: id(item),
        attempt,
        deadline_ms: 90_000,
        direct: false,
        rulings_version,
    }
}

fn seen(item: &str, version: u64) -> WorkRecord {
    WorkRecord::RulingsSeen {
        item: id(item),
        version,
    }
}

fn built_on(l: &Log, item: &str) -> Option<u64> {
    fold(&l.0).items[&id(item)].rulings_built_on
}

/// Feature `f1` with one ruling (version 2) and a ready item `t1` under it.
fn built() -> Log {
    let mut l = created();
    l.person(commit(1, 1));
    l.person(proposed("t1", Some("f1"), "test", WorkKind::Test));
    l
}

#[test]
fn a_claim_under_a_feature_records_the_set_it_carried() {
    let mut l = built();
    let v = f1(&fold(&l.0)).version;
    l.agent("w1", claimed_at("t1", 1, Some(v)));
    assert_eq!(last_rejection(&l), None);
    assert_eq!(built_on(&l, "t1"), Some(v));
    assert_eq!(
        l.0.last().unwrap().1.record.format(),
        FORMAT_V30,
        "a claim that names a version needs format 30"
    );
}

#[test]
fn a_claim_cannot_name_a_set_the_feature_has_not_reached_or_has_none() {
    let mut l = built();
    let v = f1(&fold(&l.0)).version;
    l.agent("w1", claimed_at("t1", 1, Some(v + 1)));
    assert_eq!(last_rejection(&l), Some(Reject::BadNumber));
    assert_eq!(built_on(&l, "t1"), None);
    // An item under no feature has no set to name.
    l.person(proposed("r1", None, "free", WorkKind::Test));
    l.agent("w1", claimed_at("r1", 1, Some(1)));
    assert_eq!(last_rejection(&l), Some(Reject::NotAFeature));
    // A claim with no version is as before.
    let refused = rejections(&l).len();
    l.agent("w1", claimed_at("r1", 1, None));
    assert_eq!(rejections(&l).len(), refused);
    assert_eq!(built_on(&l, "r1"), None);
}

#[test]
fn rulings_seen_moves_the_built_on_version_up_and_never_down() {
    let mut l = built();
    let v = f1(&fold(&l.0)).version;
    l.agent("w1", claimed_at("t1", 1, Some(v)));
    l.person(supersede(2, 1, v));
    let now = f1(&fold(&l.0)).version;
    assert!(now > v);
    l.agent("w1", seen("t1", now));
    assert_eq!(last_rejection(&l), None);
    assert_eq!(built_on(&l, "t1"), Some(now));
    // Reading an older set cannot hide that it moved, and the future is not readable.
    l.agent("w1", seen("t1", v));
    assert_eq!(last_rejection(&l), Some(Reject::BadNumber));
    l.agent("w1", seen("t1", now + 1));
    assert_eq!(last_rejection(&l), Some(Reject::BadNumber));
    assert_eq!(built_on(&l, "t1"), Some(now));
}

#[test]
fn only_the_holder_writes_rulings_seen_and_only_under_a_feature() {
    let mut l = built();
    let v = f1(&fold(&l.0)).version;
    l.agent("w1", claimed_at("t1", 1, Some(v)));
    l.agent("w2", seen("t1", v));
    assert_eq!(last_rejection(&l), Some(Reject::NotHolder));
    l.person(seen("t1", v));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    l.tracker(seen("t1", v));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
    // The feature itself is not under a feature.
    l.agent("w1", seen("f1", v));
    assert!(matches!(
        last_rejection(&l),
        Some(Reject::NotHolder | Reject::NotAFeature)
    ));
    l.person(proposed("r1", None, "free", WorkKind::Test));
    l.agent("w1", claimed_at("r1", 1, None));
    l.agent("w1", seen("r1", 1));
    assert_eq!(last_rejection(&l), Some(Reject::NotAFeature));
    assert_eq!(built_on(&l, "t1"), Some(v));
}

#[test]
fn rulings_seen_needs_format_30() {
    let rec = seen("t1", 1);
    assert_eq!(rec.format(), FORMAT_V30);
    assert_eq!(rec.kind(), "rulings_seen");
}
