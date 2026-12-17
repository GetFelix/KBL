//! Best of N: a fix root tried by contenders, each on its own branch, and a
//! select review that picks the one the root goes on from (format 51).

use super::*;
use crate::work::{FORMAT_V50, FORMAT_V51, ReviewPass};

fn last_reject(l: &Log) -> Option<Reject> {
    fold(&l.0).rejections.last().map(|r| r.why)
}

fn set(n: u8) -> WorkRecord {
    WorkRecord::ContendersSet {
        item: id("r1"),
        n,
        tier: "opus".into(),
    }
}

/// r1, an accepted fix root nobody has started, at format `to`.
fn ready(to: u32) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to });
    l.tracker(imported_in_felix("r1"));
    l.person(WorkRecord::Accepted {
        item: id("r1"),
        tier: Some(1),
        triage_skipped: None,
        admitted_by: None,
    });
    l
}

fn branch(item: &ItemId, attempt: u32, name: &str) -> WorkRecord {
    WorkRecord::Progress {
        item: item.clone(),
        attempt,
        note: text("pushed"),
        branch: Some(name.into()),
        pr: None,
    }
}

fn claim(item: &ItemId) -> WorkRecord {
    claimed(item.as_str(), 1)
}

fn finish(item: &ItemId) -> WorkRecord {
    done(item.as_str(), 1, 0)
}

/// r1 tried twice; c1 and c2 are the contenders and the select review.
fn tried() -> (Log, Vec<ItemId>, ItemId) {
    let mut l = ready(FORMAT_V51);
    l.person(set(2));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let cs: Vec<ItemId> = s.contenders_of(&id("r1")).into_iter().cloned().collect();
    let select = s.items[&id("r1")]
        .children
        .iter()
        .find(|c| {
            s.items[*c]
                .review
                .as_ref()
                .is_some_and(|r| r.pass == ReviewPass::Select)
        })
        .cloned()
        .unwrap();
    (l, cs, select)
}

#[test]
fn contenders_need_the_fifty_first_format() {
    let mut l = ready(FORMAT_V50);
    l.person(set(2));
    assert_eq!(last_reject(&l), Some(Reject::Format));
    assert!(fold(&l.0).items[&id("r1")].children.is_empty());
}

#[test]
fn a_person_sets_contenders_and_the_root_waits_for_the_pick() {
    let (l, cs, select) = tried();
    let s = fold(&l.0);
    assert_eq!(cs.len(), 2);
    for (k, c) in cs.iter().enumerate() {
        let it = &s.items[c];
        assert_eq!(it.work, WorkKind::Fix);
        assert_eq!(it.contender, Some(u8::try_from(k + 1).unwrap()));
        assert_eq!(it.parent, Some(id("r1")));
        assert_eq!(s.stage(c), Some(Stage::Ready));
    }
    // The review waits for the contenders, the root for the review.
    assert_eq!(s.stage(&select), Some(Stage::Blocked));
    assert_eq!(s.stage(&id("r1")), Some(Stage::Blocked));
    let spec = s.items[&select].review.clone().unwrap();
    assert_eq!((spec.tier.as_str(), spec.pr.as_str()), ("opus", ""));
    // Two contenders and the review come out of the tree's budget.
    let before = fold(&ready(FORMAT_V51).0).budgets[&id("r1")].items_left;
    assert_eq!(s.budgets[&id("r1")].items_left, before - 3);
}

#[test]
fn only_a_person_sets_contenders_on_a_fix_root_nobody_started() {
    let mut l = ready(FORMAT_V51);
    l.agent("w1", set(2));
    assert_eq!(last_reject(&l), Some(Reject::ActorNotAllowed));
    for n in [1, 5] {
        l.person(set(n));
        assert_eq!(last_reject(&l), Some(Reject::MissingField));
    }
    l.person(WorkRecord::ContendersSet {
        item: id("r1"),
        n: 2,
        tier: "Not A Tier".into(),
    });
    assert_eq!(last_reject(&l), Some(Reject::MissingField));
    // Started: an agent has claimed it.
    l.agent("w1", claimed("r1", 1));
    l.person(set(2));
    assert_eq!(last_reject(&l), Some(Reject::NotReady));
    // Set once.
    let (mut l, _, _) = tried();
    l.person(set(3));
    assert_eq!(last_reject(&l), Some(Reject::Duplicate));
}

#[test]
fn a_contender_pushes_a_branch_and_opens_no_request() {
    let (mut l, cs, _) = tried();
    l.agent("w1", claim(&cs[0]));
    l.agent(
        "w1",
        WorkRecord::Progress {
            item: cs[0].clone(),
            attempt: 1,
            note: text("opened"),
            branch: None,
            pr: Some("GetFelix/felix#9".into()),
        },
    );
    assert_eq!(last_reject(&l), Some(Reject::ContenderPr));
    // No branch, nothing to read.
    l.agent("w1", finish(&cs[0]));
    assert_eq!(last_reject(&l), Some(Reject::MissingField));
    l.agent("w1", branch(&cs[0], 1, "try-1"));
    l.agent("w1", finish(&cs[0]));
    let s = fold(&l.0);
    assert_eq!(s.items[&cs[0]].closed, Some(Closure::Completed));
}

#[test]
fn one_agent_works_one_contender() {
    let (mut l, cs, _) = tried();
    l.agent("w1", claim(&cs[0]));
    l.agent("w1", branch(&cs[0], 1, "try-1"));
    l.agent("w1", finish(&cs[0]));
    l.agent("w1", claim(&cs[1]));
    assert_eq!(last_reject(&l), Some(Reject::SameContender));
    let s = fold(&l.0);
    assert!(s.contender_kept_from(&cs[1], &key("w1")));
    assert!(!s.contender_kept_from(&cs[1], &key("w2")));
}

#[test]
fn the_select_review_picks_a_finished_contender_and_the_root_goes_on_from_it() {
    let (mut l, cs, select) = tried();
    for (k, (c, w)) in cs.iter().zip(["w1", "w2"]).enumerate() {
        l.agent(w, claim(c));
        l.agent(w, branch(c, 1, &format!("try-{}", k + 1)));
        l.agent(w, finish(c));
    }
    let s = fold(&l.0);
    assert_eq!(s.stage(&select), Some(Stage::Ready));
    // A contender's author never picks.
    l.agent("w1", claim(&select));
    assert_eq!(last_reject(&l), Some(Reject::SelfReview));
    l.agent("j1", claim(&select));
    // The review cannot end without its pick, and picks only a contender.
    l.agent("j1", finish(&select));
    assert_eq!(last_reject(&l), Some(Reject::MissingField));
    let pick = |winner: &ItemId| WorkRecord::Selected {
        item: select.clone(),
        attempt: 1,
        winner: winner.clone(),
        why: "smaller and its test covers the edge".into(),
    };
    l.agent("j1", pick(&id("r1")));
    assert_eq!(last_reject(&l), Some(Reject::NotAContender));
    let at = l.agent("j1", pick(&cs[1]));
    l.agent("j1", pick(&cs[0]));
    assert_eq!(last_reject(&l), Some(Reject::NotAContender));
    l.agent("j1", finish(&select));
    let s = fold(&l.0);
    let sel = s.items[&id("r1")].selection.clone().unwrap();
    assert_eq!(
        (sel.winner, sel.branch.as_str(), sel.review, sel.at),
        (cs[1].clone(), "try-2", select.clone(), at)
    );
    assert_eq!(s.items[&id("r1")].branch.as_deref(), Some("try-2"));
    assert_eq!(s.items[&select].closed, Some(Closure::Completed));
    // The root is free to claim, and opens the one request.
    assert_eq!(s.stage(&id("r1")), Some(Stage::Ready));
    let refused = s.rejections.len();
    l.agent("w3", claimed("r1", 1));
    l.agent(
        "w3",
        WorkRecord::Progress {
            item: id("r1"),
            attempt: 1,
            note: text("opened from try-2"),
            branch: None,
            pr: Some("GetFelix/felix#9".into()),
        },
    );
    let s = fold(&l.0);
    assert_eq!(s.rejections.len(), refused, "{:?}", s.rejections);
    assert_eq!(s.items[&id("r1")].pr.as_deref(), Some("GetFelix/felix#9"));
}

#[test]
fn the_review_waits_while_any_contender_is_open() {
    let (mut l, cs, select) = tried();
    l.agent("w1", claim(&cs[0]));
    l.agent("w1", branch(&cs[0], 1, "try-1"));
    l.agent("w1", finish(&cs[0]));
    assert_eq!(fold(&l.0).stage(&select), Some(Stage::Blocked));
    // A person drops the other: the review reads the one that finished.
    l.person(WorkRecord::Closed {
        item: cs[1].clone(),
        why: CloseWhy::Dismissed,
    });
    assert_eq!(fold(&l.0).stage(&select), Some(Stage::Ready));
}

#[test]
fn only_the_fold_opens_a_select_review() {
    let mut l = ready(FORMAT_V51);
    l.tracker(WorkRecord::Proposed {
        item: id("s1"),
        parent: Some(id("r1")),
        key: key("s"),
        work: WorkKind::Review,
        title: "pick".into(),
        review: Some(ReviewSpec {
            pass: ReviewPass::Select,
            tier: "opus".into(),
            pr: "GetFelix/felix#9".into(),
        }),
    });
    assert_eq!(last_reject(&l), Some(Reject::NotReview));
}
