//! Feature spaces (format 30): the ruling set and its version, the supersede
//! chain, proposals, `expected_version`, and the light.

use super::*;
use crate::work::{
    FORMAT_V29, FORMAT_V30, MAX_AFFECTS, MAX_FEATURE_DEPTH, MAX_FEATURE_ITEMS, MAX_RULINGS,
    MAX_THREAD_ENTRIES, ThreadKind,
};

const COMMIT: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";
const COMMIT_2: &str = "8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4";

fn feature(item: &str) -> WorkRecord {
    feature_with(item, 60)
}

fn feature_with(item: &str, items: u32) -> WorkRecord {
    WorkRecord::FeatureCreated {
        item: id(item),
        title: "Retention windows".into(),
        owner: key("ana"),
        source: "github".into(),
        repo: "GetFelix/felix".into(),
        upstream: None,
        items,
        max_depth: 4,
    }
}

fn commit(n: u32, version: u64) -> WorkRecord {
    WorkRecord::RulingCommitted {
        edges: Vec::new(),
        item: id("f1"),
        n,
        title: format!("D{n}"),
        text: format!("ruling {n}"),
        supersedes: None,
        from_proposal: None,
        expected_version: version,
        affects: vec![],
    }
}

fn supersede(n: u32, old: u32, version: u64) -> WorkRecord {
    WorkRecord::RulingCommitted {
        edges: Vec::new(),
        item: id("f1"),
        n,
        title: format!("D{n}"),
        text: format!("ruling {n} replaces {old}"),
        supersedes: Some(old),
        from_proposal: None,
        expected_version: version,
        affects: vec![],
    }
}

fn propose(p: u32) -> WorkRecord {
    WorkRecord::RulingProposed {
        edges: Vec::new(),
        section: None,
        item: id("f1"),
        p,
        title: format!("P{p}"),
        text: format!("proposal {p}"),
        source: None,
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
        source: None,
    }
}

fn reason(r: &str) -> String {
    r.into()
}

/// A log at format 30 with feature `f1`, created at offset 1.
fn created() -> Log {
    created_with(60)
}

/// The same with a tree of `items`, root included.
fn created_with(items: u32) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to: FORMAT_V30 });
    l.person(feature_with("f1", items));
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
        edges: Vec::new(),
        item: id("f1"),
        n: 1,
        title: "P2".into(),
        text: "edited".into(),
        supersedes: None,
        from_proposal: Some(2),
        expected_version: 1,
        affects: vec![],
    });
    let landed = l.person(WorkRecord::RulingCommitted {
        edges: Vec::new(),
        item: id("f1"),
        n: 1,
        title: "P1".into(),
        text: "edited by the decider".into(),
        supersedes: None,
        from_proposal: Some(1),
        expected_version: 1,
        affects: vec![],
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
    // Room for the feature and the split its publish opens, and nothing more.
    let mut l = created_with(2);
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
    green_with(60)
}

fn green_with(items: u32) -> (Log, u64) {
    let mut l = created_with(items);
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
        edges: Vec::new(),
        item: id("f1"),
        n: MAX_RULINGS as u32 + 1,
        title: "P1".into(),
        text: "proposal 1".into(),
        supersedes,
        from_proposal: Some(1),
        expected_version: v,
        affects: vec![],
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
        procedure: None,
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

fn commit_affecting(n: u32, version: u64, affects: &[&str]) -> WorkRecord {
    let WorkRecord::RulingCommitted { .. } = commit(n, version) else {
        unreachable!()
    };
    WorkRecord::RulingCommitted {
        edges: Vec::new(),
        item: id("f1"),
        n,
        title: format!("D{n}"),
        text: format!("ruling {n}"),
        supersedes: None,
        from_proposal: None,
        expected_version: version,
        affects: affects.iter().map(|a| id(a)).collect(),
    }
}

fn mark(items: &[&str]) -> WorkRecord {
    WorkRecord::ItemMarkedStale {
        item: id("f1"),
        items: items.iter().map(|a| id(a)).collect(),
        why: "the retention unit changed".into(),
    }
}

fn rework_of(l: &Log, item: &str) -> ItemId {
    fold(&l.0).items[&id(item)]
        .stale
        .as_ref()
        .expect("the item is stale")
        .rework
        .clone()
}

/// The green feature of `green()` with a second ruling that names `t1`.
fn staled() -> Log {
    let (mut l, v) = green();
    l.person(commit_affecting(2, v, &["t1"]));
    l
}

#[test]
fn an_affected_item_turns_stale_and_gets_a_rework_beside_it() {
    let mut l = staled();
    assert_eq!(last_rejection(&l), None);
    let s = fold(&l.0);
    let rw = rework_of(&l, "t1");
    let item = &s.items[&rw];
    assert_eq!(item.work, WorkKind::Rework);
    assert_eq!(item.parent, s.items[&id("t1")].parent);
    assert_eq!(item.depth, s.items[&id("t1")].depth);
    assert_eq!(item.rework_of, Some(id("t1")));
    assert!(item.accepted && item.closed.is_none());
    // It reads the ruling that affected it, and what the item had done.
    assert!(item.context.contains_key(&key("ruling")));
    assert_eq!(s.stage(&rw), Some(Stage::Ready));
    // It draws from the feature's budget like any child.
    // The commit also opens a `spec_update` for the ruling, so two slots go.
    let before = fold(&l.0[..l.0.len() - 1]).budgets[&id("f1")].items_left;
    assert_eq!(s.budgets[&id("f1")].items_left, before - 2);
    let lt = light(&l);
    assert_eq!(
        (lt.light, lt.stale.clone(), lt.open_rework.clone()),
        (Light::Red, vec![id("t1")], vec![rw.clone()])
    );
    // The rework is the one the redo agent takes; done, the original is not stale.
    l.agent("w2", claimed(rw.as_str(), 1));
    l.agent("w2", done(rw.as_str(), 1, 0));
    let lt = light(&l);
    assert_eq!((lt.stale, lt.open_rework), (vec![], vec![]));
    // The new ruling is not covered by a published commit yet.
    assert_eq!(lt.uncovered, vec![2]);
    l.person(publish(COMMIT_2, vec![2]));
    settle(&mut l);
    assert_eq!(light(&l).light, Light::Green);
}

#[test]
fn an_empty_affects_leaves_built_work_alone() {
    let (mut l, v) = green();
    l.person(commit_affecting(2, v, &[]));
    let s = fold(&l.0);
    assert!(s.items.values().all(|i| i.stale.is_none()));
    let built = s
        .items
        .values()
        .filter(|i| {
            !matches!(
                i.work,
                WorkKind::Split | WorkKind::SpecUpdate | WorkKind::Rework
            )
        })
        .count();
    assert_eq!(built, 2);
    assert!(
        !serde_json::to_string(&commit(1, 1))
            .unwrap()
            .contains("affects"),
        "an empty list is not written, so old records keep their bytes"
    );
    // A record from before `affects` decodes with none.
    let old = r#"{"kind":"ruling_committed","item":"f1","n":1,"title":"t","text":"x","expected_version":1}"#;
    let WorkRecord::RulingCommitted { affects, .. } = serde_json::from_str(old).unwrap() else {
        panic!("not a ruling")
    };
    assert!(affects.is_empty());
}

#[test]
fn an_affects_that_names_a_wrong_item_writes_no_ruling() {
    let (mut l, v) = green();
    // An item that was never claimed, one in another tree, the feature, and an unknown id.
    l.person(proposed("t2", Some("f1"), "later", WorkKind::Test));
    l.person(imported("r9"));
    l.person(WorkRecord::Accepted {
        item: id("r9"),
        tier: None,
        triage_skipped: None,
        admitted_by: None,
    });
    for bad in [&["t2"][..], &["r9"], &["f1"], &["nope"], &["t1", "t1"]] {
        let at = l.person(commit_affecting(2, v, bad));
        assert_eq!(last_rejection(&l), Some(Reject::BadAffects), "{bad:?}");
        assert_eq!(fold(&l.0).rejections.last().unwrap().offset, at);
    }
    let s = fold(&l.0);
    assert_eq!(f1(&s).rulings.len(), 1);
    assert_eq!(f1(&s).version, v);
    assert!(s.items[&id("t1")].stale.is_none());
    // A good list still lands, so the version was not burnt.
    l.person(commit_affecting(2, v, &["t1"]));
    assert_eq!(f1(&fold(&l.0)).rulings.len(), 2);
}

#[test]
fn an_item_already_stale_cannot_be_named_again() {
    let mut l = staled();
    let v = f1(&fold(&l.0)).version;
    l.person(commit_affecting(3, v, &["t1"]));
    assert_eq!(last_rejection(&l), Some(Reject::BadAffects));
    l.person(mark(&["t1"]));
    assert_eq!(last_rejection(&l), Some(Reject::BadAffects));
    // The rework item itself is not built work to redo.
    let rw = rework_of(&l, "t1");
    l.person(mark(&[rw.as_str()]));
    assert_eq!(last_rejection(&l), Some(Reject::BadAffects));
    // Once a person closes the rework, the item can be named again.
    l.person(WorkRecord::Closed {
        item: rw,
        why: crate::work::CloseWhy::Dismissed,
    });
    assert_eq!(light(&l).stale, vec![]);
    let first = rework_of(&l, "t1");
    let at = l.person(commit_affecting(3, v, &["t1"]));
    assert!(
        rejections(&l).iter().all(|r| r.0 < at),
        "{:?}",
        rejections(&l)
    );
    assert_ne!(rework_of(&l, "t1"), first);
}

#[test]
fn affects_is_capped() {
    let (mut l, v) = green();
    let ids: Vec<String> = (0..=MAX_AFFECTS).map(|i| format!("x{i}")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    l.person(commit_affecting(2, v, &refs));
    assert_eq!(last_rejection(&l), Some(Reject::BadAffects));
}

#[test]
fn a_ruling_the_budget_cannot_rework_for_is_refused_whole() {
    // The feature, its split and a spec update use every slot.
    let (mut l, v) = green_with(3);
    l.person(commit_affecting(2, v, &["t1"]));
    assert_eq!(last_rejection(&l), Some(Reject::OverBudget));
    assert_eq!(f1(&fold(&l.0)).rulings.len(), 1);
}

#[test]
fn a_person_marks_items_stale_by_hand() {
    let (mut l, v) = green();
    l.person(mark(&["t1"]));
    assert_eq!(last_rejection(&l), None);
    let s = fold(&l.0);
    let st = s.items[&id("t1")].stale.as_ref().unwrap();
    assert_eq!((st.ruling, st.replaced), (None, None));
    assert!(
        s.items[&rework_of(&l, "t1")]
            .context
            .contains_key(&key("marked"))
    );
    // The ruling set did not move.
    assert_eq!(f1(&s).version, v);
    assert_eq!(light(&l).light, Light::Red);
    assert_eq!(mark(&["t1"]).format(), FORMAT_V30);
}

#[test]
fn marking_stale_is_a_persons_and_needs_a_list_and_a_reason() {
    let (mut l, _) = green();
    l.agent("w1", mark(&["t1"]));
    l.tracker(mark(&["t1"]));
    l.person(mark(&[]));
    l.person(WorkRecord::ItemMarkedStale {
        item: id("f1"),
        items: vec![id("t1")],
        why: String::new(),
    });
    assert_eq!(
        rejections(&l)[rejections(&l).len() - 4..]
            .iter()
            .map(|r| r.1)
            .collect::<Vec<_>>(),
        [
            Reject::ActorNotAllowed,
            Reject::ActorNotAllowed,
            Reject::BadAffects,
            Reject::MissingField
        ]
    );
    assert!(fold(&l.0).items[&id("t1")].stale.is_none());
    l.person(WorkRecord::FeatureClosed {
        item: id("f1"),
        reason: reason("shipped"),
    });
    l.person(mark(&["t1"]));
    assert_eq!(last_rejection(&l), Some(Reject::FeatureClosed));
}

#[test]
fn only_the_tracker_makes_a_rework_item() {
    let (mut l, _) = green();
    l.person(proposed("rw1", Some("f1"), "redo", WorkKind::Rework));
    assert_eq!(last_rejection(&l), Some(Reject::FeatureItem));
    l.agent("w1", proposed("rw2", Some("t1"), "redo", WorkKind::Rework));
    assert_eq!(last_rejection(&l), Some(Reject::FeatureItem));
    assert_eq!(
        proposed("rw1", Some("f1"), "redo", WorkKind::Rework).format(),
        FORMAT_V30
    );
}

#[test]
fn a_rework_item_does_not_count_as_the_features_work() {
    let (mut l, _) = green();
    l.person(mark(&["t1"]));
    let rw = rework_of(&l, "t1");
    l.agent("w2", claimed(rw.as_str(), 1));
    l.agent("w2", done(rw.as_str(), 1, 0));
    assert_eq!(light(&l).work_items, 1);
    assert_eq!(light(&l).light, Light::Green);
}

#[test]
fn an_item_whose_rework_was_dropped_upstream_stays_stale_until_named_again() {
    let mut l = staled();
    l.person(publish(COMMIT_2, vec![2]));
    let rw = rework_of(&l, "t1");
    // Closed with a reason that is not a person's drop or a finish: not done.
    l.person(WorkRecord::Closed {
        item: rw,
        why: crate::work::CloseWhy::Upstream,
    });
    let lt = light(&l);
    assert_eq!(
        (lt.light, lt.stale, lt.open_rework),
        (Light::Red, vec![id("t1")], vec![])
    );
    // No rework is open, so the item can be named for a new one.
    let v = f1(&fold(&l.0)).version;
    let at = l.person(commit_affecting(3, v, &["t1"]));
    assert!(rejections(&l).iter().all(|r| r.0 < at));
    assert_eq!(light(&l).open_rework.len(), 1);
}

#[test]
fn a_dropped_stale_item_stops_holding_the_light_red() {
    let (mut l, v) = green();
    l.person(commit_affecting(2, v, &[]));
    l.person(publish(COMMIT_2, vec![2]));
    settle(&mut l);
    l.person(proposed("t2", Some("f1"), "more", WorkKind::Test));
    l.agent("w2", claimed("t2", 1));
    l.person(mark(&["t2"]));
    let rw = rework_of(&l, "t2");
    assert_eq!(light(&l).light, Light::Red);
    // The rework closes with a reason the fold does not know, then the item is dropped.
    l.person(WorkRecord::Closed {
        item: rw,
        why: crate::work::CloseWhy::Upstream,
    });
    assert_eq!(light(&l).stale, vec![id("t2")], "still wanted, still stale");
    l.person(WorkRecord::Closed {
        item: id("t2"),
        why: crate::work::CloseWhy::Dismissed,
    });
    let lt = light(&l);
    assert_eq!(
        (lt.light, lt.stale, lt.open_rework),
        (Light::Green, vec![], vec![])
    );
}

#[test]
fn a_rework_for_a_dropped_item_is_not_work_to_wait_on() {
    let (mut l, _) = green();
    l.person(proposed("t2", Some("f1"), "more", WorkKind::Test));
    l.agent("w2", claimed("t2", 1));
    l.person(mark(&["t2"]));
    l.person(WorkRecord::Closed {
        item: id("t2"),
        why: crate::work::CloseWhy::Dismissed,
    });
    assert_eq!(light(&l).open_rework, vec![]);
}

#[test]
fn the_generic_budget_set_never_touches_a_feature() {
    let (mut l, _) = green();
    let set = |items_left, max_depth| WorkRecord::BudgetSet {
        root: id("f1"),
        items_left,
        max_depth,
        cost_left_micros: 1,
        redos_per_item: 1,
        asks: None,
    };
    let before = fold(&l.0).budgets[&id("f1")].clone();
    l.person(set(0, 4));
    l.person(set(9_000, 200));
    assert_eq!(
        rejections(&l).iter().map(|r| r.1).collect::<Vec<_>>(),
        [Reject::FeatureItem, Reject::FeatureItem]
    );
    assert_eq!(fold(&l.0).budgets[&id("f1")], before);
}

#[test]
fn a_feature_budget_only_goes_up_and_stops_at_the_ceiling() {
    let (mut l, _) = green();
    let raise = |items_left, max_depth| WorkRecord::FeatureBudgetRaised {
        item: id("f1"),
        items_left,
        max_depth,
    };
    let now = fold(&l.0).budgets[&id("f1")].clone();
    l.person(raise(now.items_left + 10, 5));
    assert_eq!(last_rejection(&l), None);
    let b = fold(&l.0).budgets[&id("f1")].clone();
    assert_eq!((b.items_left, b.max_depth), (now.items_left + 10, 5));
    let used = fold(&l.0).items.len() as u32;
    for bad in [
        raise(b.items_left - 1, 5),
        raise(b.items_left, 4),
        raise(MAX_FEATURE_ITEMS, 5),
        raise(b.items_left, MAX_FEATURE_DEPTH + 1),
    ] {
        l.person(bad);
        assert_eq!(last_rejection(&l), Some(Reject::BadBudget));
    }
    assert_eq!(fold(&l.0).budgets[&id("f1")], b);
    // Exactly at the ceiling is allowed.
    let n = fold(&l.0).rejections.len();
    l.person(raise(MAX_FEATURE_ITEMS - used, MAX_FEATURE_DEPTH));
    assert_eq!(fold(&l.0).rejections.len(), n);
    l.agent("w1", raise(1, 5));
    assert_eq!(last_rejection(&l), Some(Reject::ActorNotAllowed));
}

#[test]
fn an_oversized_affects_is_refused_before_it_is_walked() {
    let (mut l, v) = green();
    let ids: Vec<String> = (0..60_000).map(|i| format!("x{i}")).collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let start = std::time::Instant::now();
    l.person(commit_affecting(2, v, &refs));
    l.person(mark(&refs));
    assert_eq!(
        rejections(&l)
            .iter()
            .rev()
            .take(2)
            .map(|r| r.1)
            .collect::<Vec<_>>(),
        [Reject::BadAffects, Reject::BadAffects]
    );
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
}

#[test]
fn a_person_holds_a_feature_by_unfinished_work_only_and_one_pass_finds_it() {
    let (mut l, _) = green();
    let ana = || Some(crate::work::Assignee::Person(key("ana")));
    for n in 0..30 {
        l.person(feature(&format!("g{n}")));
        l.person(proposed(
            &format!("gt{n}"),
            Some(&format!("g{n}")),
            "x",
            WorkKind::Test,
        ));
    }
    // ana's item under f1 is finished; her item under g7 is not; w1's is no person's.
    l.person(proposed("t2", Some("f1"), "t2", WorkKind::Test));
    l.person(WorkRecord::Reassigned {
        item: id("t2"),
        to: ana(),
    });
    l.person(WorkRecord::Closed {
        item: id("t2"),
        why: CloseWhy::Merged,
    });
    l.person(WorkRecord::Reassigned {
        item: id("gt7"),
        to: ana(),
    });
    l.person(WorkRecord::Reassigned {
        item: id("gt9"),
        to: Some(crate::work::Assignee::Agent(key("w1"))),
    });
    let s = fold(&l.0);
    assert_eq!(s.features_held_by(&key("ana")), [id("g7")].into());
    assert_eq!(s.features_held_by(&key("lee")), Default::default());
    // It counts what the light counts.
    assert_eq!(s.feature_light(&id("g7")).unwrap().not_done, [id("gt7")]);
}

#[test]
fn the_bulk_lights_equal_each_features_light_across_many_features_and_items() {
    let (mut l, _) = green();
    for n in 0..40 {
        let g = format!("g{n}");
        l.person(feature(&g));
        for k in 0..(n % 5) {
            let work = if k % 2 == 0 {
                WorkKind::Test
            } else {
                WorkKind::Fix
            };
            l.person(proposed(
                &format!("g{n}t{k}"),
                Some(&g),
                &format!("k{n}{k}"),
                work,
            ));
        }
        if n % 3 == 0 {
            l.person(WorkRecord::SpecLinked {
                item: id(&g),
                repo: "GetFelix/felix".into(),
                path: "s.md".into(),
            });
            l.person(WorkRecord::SpecPublished {
                item: id(&g),
                commit: COMMIT.into(),
                covers: vec![],
                resplit: false,
            });
        }
        if n % 4 == 0 {
            l.person(WorkRecord::RulingProposed {
                edges: Vec::new(),
                section: None,
                item: id(&g),
                p: 1,
                title: "P".into(),
                text: "t".into(),
                source: None,
            });
        }
        if n % 7 == 0 {
            l.person(WorkRecord::FeatureClosed {
                item: id(&g),
                reason: "done".into(),
            });
        }
    }
    // Items under no feature are in no group.
    l.person(proposed("loose", None, "loose", WorkKind::Test));
    let s = fold(&l.0);
    assert!(s.features.len() > 40);
    let each: std::collections::BTreeMap<_, _> = s
        .features
        .keys()
        .map(|id| (id.clone(), s.feature_light(id).unwrap()))
        .collect();
    assert_eq!(s.feature_lights(), each);
    let lights: std::collections::BTreeSet<_> =
        each.values().map(|f| format!("{:?}", f.light)).collect();
    assert!(lights.len() >= 3, "{lights:?}");
}
