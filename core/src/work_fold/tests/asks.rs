//! A tree puts a bounded number of questions to a person; past it an agent
//! decides and marks the choice assumed (format 46).

use super::*;
use crate::work::{FORMAT_V45, FORMAT_V46};

fn raised(to: u32) -> Log {
    let mut l = Log::default();
    l.person(WorkRecord::FormatRaised { to });
    accepted_root(&mut l, "r1");
    l
}

/// Claims r1, asks, and has a person answer, so the next claim can ask again.
fn ask_round(l: &mut Log) {
    l.agent("w1", claimed("r1", 1));
    let q = l.agent("w1", question_rec("r1"));
    if fold(&l.0).items[&id("r1")].open_question == Some(q) {
        l.person(answer_rec(q));
    }
}

fn assumed(item: &str, chosen: &str) -> WorkRecord {
    let WorkRecord::Decision {
        item: _,
        attempt,
        phase,
        so_far,
        options,
        why,
        commit,
        evidence,
        revert_check,
        ..
    } = decision(item, 1, vec![])
    else {
        unreachable!()
    };
    WorkRecord::Decision {
        item: id(item),
        attempt,
        phase,
        so_far,
        question: "keep the old flag?".into(),
        options,
        chosen: chosen.into(),
        why,
        commit,
        evidence,
        revert_check,
        assumed: true,
    }
}

fn budget(asks: Option<u32>) -> WorkRecord {
    WorkRecord::BudgetSet {
        root: id("r1"),
        items_left: 11,
        max_depth: 3,
        cost_left_micros: 10_000_000,
        redos_per_item: 3,
        asks,
    }
}

#[test]
fn a_tree_asks_five_times_and_the_sixth_is_refused() {
    let mut l = raised(FORMAT_V46);
    for _ in 0..5 {
        ask_round(&mut l);
    }
    assert!(fold(&l.0).rejections.is_empty());
    assert_eq!(fold(&l.0).budgets[&id("r1")].asks_left, Some(0));
    l.agent("w1", claimed("r1", 1));
    l.agent("w1", question_rec("r1"));
    let s = fold(&l.0);
    assert_eq!(s.rejections.last().map(|r| r.why), Some(Reject::AsksSpent));
    assert!(
        s.items[&id("r1")].hold.is_some(),
        "a refused ask keeps the claim"
    );
    assert_eq!(s.items[&id("r1")].open_question, None);
}

#[test]
fn before_46_asking_is_not_counted() {
    let mut l = raised(FORMAT_V45);
    for _ in 0..7 {
        ask_round(&mut l);
    }
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    assert_eq!(s.budgets[&id("r1")].asks_left, None);
}

#[test]
fn a_person_sets_the_asks_left_and_other_budget_edits_keep_them() {
    let mut l = raised(FORMAT_V46);
    l.person(budget(Some(1)));
    ask_round(&mut l);
    // A budget edit that leaves asks out keeps the count.
    l.person(budget(None));
    l.agent("w1", claimed("r1", 1));
    l.agent("w1", question_rec("r1"));
    assert_eq!(
        fold(&l.0).rejections.last().map(|r| r.why),
        Some(Reject::AsksSpent)
    );
    l.person(budget(Some(2)));
    l.agent("w1", question_rec("r1"));
    let s = fold(&l.0);
    assert!(s.items[&id("r1")].open_question.is_some());
    assert_eq!(s.budgets[&id("r1")].asks_left, Some(1));
}

#[test]
fn asks_and_assumed_decisions_need_format_46() {
    let mut l = raised(FORMAT_V45);
    l.person(budget(Some(3)));
    assert_eq!(
        fold(&l.0).rejections.last().map(|r| r.why),
        Some(Reject::Format)
    );
    l.agent("w1", claimed("r1", 1));
    l.agent("w1", assumed("r1", "keep it"));
    assert_eq!(
        fold(&l.0).rejections.last().map(|r| r.why),
        Some(Reject::Format)
    );
}

#[test]
fn assumed_decisions_are_listed_on_the_root_from_any_item_in_the_tree() {
    let mut l = raised(FORMAT_V46);
    l.agent("w1", claimed("r1", 1));
    l.agent("w1", proposed("c1", Some("r1"), "part", WorkKind::Split));
    l.agent("w1", decision("r1", 1, vec![]));
    let a = l.agent("w1", assumed("r1", "keep it"));
    l.agent("w2", claimed("c1", 1));
    let b = l.agent("w2", assumed("c1", "drop it"));
    let s = fold(&l.0);
    assert!(s.rejections.is_empty(), "{:?}", s.rejections);
    let r = &s.items[&id("r1")];
    assert_eq!(r.assumed_total, 2);
    let got: Vec<_> = r
        .assumptions
        .iter()
        .map(|x| (x.offset, x.item.as_str(), x.chosen.as_str()))
        .collect();
    assert_eq!(got, vec![(a, "r1", "keep it"), (b, "c1", "drop it")]);
    assert!(s.items[&id("c1")].assumptions.is_empty());
}

#[test]
fn the_root_lists_twenty_assumptions_and_counts_the_rest() {
    let mut l = raised(FORMAT_V46);
    l.agent("w1", claimed("r1", 1));
    for _ in 0..25 {
        l.agent("w1", assumed("r1", &"x".repeat(300)));
    }
    let s = fold(&l.0);
    assert!(s.rejections.is_empty());
    let r = &s.items[&id("r1")];
    assert_eq!((r.assumptions.len(), r.assumed_total), (20, 25));
    assert_eq!(
        r.assumptions[0].chosen.len(),
        200,
        "cut to the state's bound"
    );
    assert_eq!(
        r.paths[0].decisions.len(),
        25,
        "every one is still a decision"
    );
}
