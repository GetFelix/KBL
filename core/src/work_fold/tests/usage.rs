//! Usage reported on a claim's extension (format 41): the rise over the
//! claim's last report is charged as it arrives, and the report that ends the
//! claim is charged only for the rest.

use super::*;
use crate::work::{OVER_BUDGET, PriceUnit, Usage};

fn tokens(model: &str, input: u64, output: u64) -> Usage {
    Usage::Tokens {
        model: model.into(),
        input,
        output,
        cache_read: 0,
        cache_write: 0,
    }
}

fn price(model: &str, unit: PriceUnit, price_micros: u64) -> WorkRecord {
    WorkRecord::PriceSet {
        model: model.into(),
        unit,
        price_micros,
        effective_from_ms: None,
        as_of: None,
    }
}

fn reported(item: &str, attempt: u32, usage: Vec<Usage>) -> WorkRecord {
    WorkRecord::UsageReported {
        item: id(item),
        attempt,
        usage,
    }
}

fn done_with(item: &str, usage: Vec<Usage>, floor_micros: u64) -> WorkRecord {
    WorkRecord::Done {
        item: id(item),
        attempt: 1,
        cost_micros: 0,
        usage,
        floor_micros,
        runs: Vec::new(),
    }
}

fn released(item: &str, reason: &str, usage: Vec<Usage>, floor_micros: u64) -> WorkRecord {
    WorkRecord::Released {
        item: id(item),
        attempt: 1,
        reason: Some(reason.into()),
        why: None,
        cost_micros: 0,
        usage,
        floor_micros,
    }
}

/// `held_root`, $1 a million input tokens and $10 a million output tokens
/// on a log raised to format 41. The root's budget is $1.
fn raised() -> Log {
    let mut l = held_root();
    l.person(WorkRecord::FormatRaised { to: 41 });
    l.person(price("m", PriceUnit::Input, 1_000_000));
    l.person(price("m", PriceUnit::Output, 10_000_000));
    l
}

fn rejected(s: &State) -> Vec<Reject> {
    s.rejections.iter().map(|r| r.why).collect()
}

fn left(s: &State) -> u64 {
    s.budgets[&id("r1")].cost_left_micros
}

#[test]
fn an_extension_charges_the_rise_and_a_repeat_charges_nothing() {
    let mut l = raised();
    l.tracker(reported("r1", 1, vec![tokens("m", 100_000, 0)]));
    let s = fold(&l.0);
    assert_eq!(rejected(&s), []);
    assert_eq!(s.items[&id("r1")].cost_micros, 100_000);
    assert_eq!(left(&s), 900_000);
    // The same counts again, and then a higher one: only the rise is charged.
    l.tracker(reported("r1", 1, vec![tokens("m", 100_000, 0)]));
    l.tracker(reported("r1", 1, vec![tokens("m", 150_000, 1_000)]));
    let s = fold(&l.0);
    assert_eq!(rejected(&s), []);
    assert_eq!(s.items[&id("r1")].cost_micros, 100_000 + 50_000 + 10_000);
    assert_eq!(left(&s), 840_000);
    let m = &s.spend().by_model["m"];
    assert_eq!(
        (m.input, m.output, m.cost_micros),
        (150_000, 1_000, 160_000)
    );
}

#[test]
fn a_lower_count_charges_nothing_and_the_higher_one_stands() {
    let mut l = raised();
    l.tracker(reported("r1", 1, vec![tokens("m", 100_000, 2_000)]));
    // Input lower, output higher: only the output rise counts.
    l.tracker(reported("r1", 1, vec![tokens("m", 10, 3_000)]));
    let s = fold(&l.0);
    assert_eq!(rejected(&s), []);
    assert_eq!(s.items[&id("r1")].cost_micros, 100_000 + 20_000 + 10_000);
    let r = s.items[&id("r1")].reported.clone().unwrap();
    assert_eq!(r.usage["m"][&PriceUnit::Input], 100_000);
    assert_eq!(r.usage["m"][&PriceUnit::Output], 3_000);
}

#[test]
fn completing_after_extensions_charges_only_the_rest() {
    let mut l = raised();
    l.tracker(reported("r1", 1, vec![tokens("m", 300_000, 0)]));
    // A floor of $0.10: the extensions already charged more, so it adds nothing.
    l.agent(
        "w1",
        done_with("r1", vec![tokens("m", 400_000, 0)], 100_000),
    );
    let s = fold(&l.0);
    assert_eq!(rejected(&s), []);
    assert_eq!(s.items[&id("r1")].cost_micros, 400_000);
    assert_eq!(left(&s), 600_000);
    assert_eq!(s.spend().by_model["m"].input, 400_000);
    assert_eq!(s.spend().total_micros, 400_000);
}

#[test]
fn the_floor_is_less_by_what_the_extensions_charged() {
    let mut l = raised();
    l.tracker(reported("r1", 1, vec![tokens("m", 30_000, 0)]));
    // Nothing more used: the report pays the rest of its floor.
    l.agent("w1", done_with("r1", vec![tokens("m", 30_000, 0)], 100_000));
    let s = fold(&l.0);
    assert_eq!(s.items[&id("r1")].cost_micros, 100_000);
    assert_eq!(left(&s), 900_000);
}

#[test]
fn only_the_tracker_reports_and_only_for_the_held_attempt() {
    let mut l = raised();
    l.agent("w1", reported("r1", 1, vec![tokens("m", 1, 0)]));
    l.person(reported("r1", 1, vec![tokens("m", 1, 0)]));
    l.tracker(reported("r1", 2, vec![tokens("m", 1, 0)]));
    l.tracker(reported(
        "r1",
        1,
        vec![tokens("m", 1, 0), tokens("m", 2, 0)],
    ));
    l.agent("w1", done_with("r1", vec![], 0));
    l.tracker(reported("r1", 1, vec![tokens("m", 1, 0)]));
    let s = fold(&l.0);
    assert_eq!(
        rejected(&s),
        [
            Reject::ActorNotAllowed,
            Reject::ActorNotAllowed,
            Reject::WrongAttempt,
            Reject::BadUsage,
            Reject::NotHeld,
        ]
    );
    assert_eq!(s.items[&id("r1")].cost_micros, 0);
}

#[test]
fn reports_wait_for_the_raise() {
    let mut l = held_root();
    l.person(WorkRecord::FormatRaised { to: 40 });
    l.tracker(reported("r1", 1, vec![tokens("m", 1, 0)]));
    let s = fold(&l.0);
    assert_eq!(rejected(&s), [Reject::Format]);
}

#[test]
fn a_new_claim_counts_from_zero() {
    let mut l = raised();
    l.tracker(reported("r1", 1, vec![tokens("m", 100_000, 0)]));
    l.tracker(released("r1", "lapsed", vec![], 0));
    l.agent("w1", claimed("r1", 1));
    assert!(fold(&l.0).items[&id("r1")].reported.is_none());
    l.tracker(reported("r1", 1, vec![tokens("m", 50_000, 0)]));
    let s = fold(&l.0);
    assert_eq!(rejected(&s), []);
    assert_eq!(s.items[&id("r1")].cost_micros, 150_000);
}

/// A late release after a lapse reports the claim's whole usage again; what
/// the extensions charged is not charged twice.
#[test]
fn a_late_report_after_a_lapse_is_not_charged_twice() {
    let mut l = raised();
    l.tracker(reported("r1", 1, vec![tokens("m", 200_000, 0)]));
    l.tracker(released("r1", "lapsed", vec![], 100_000));
    l.agent(
        "w1",
        WorkRecord::Released {
            item: id("r1"),
            attempt: 1,
            reason: Some("credit ran out".into()),
            why: Some(ReleaseWhy::WaitsOnOutside),
            cost_micros: 0,
            usage: vec![tokens("m", 250_000, 0)],
            floor_micros: 0,
        },
    );
    let s = fold(&l.0);
    assert_eq!(rejected(&s), []);
    // 200k by the extension, nothing more at the lapse (its floor was paid),
    // and the 50k rise at the late report.
    assert_eq!(s.items[&id("r1")].cost_micros, 250_000);
}

#[test]
fn an_ask_starts_the_count_again() {
    let mut l = raised();
    l.tracker(reported("r1", 1, vec![tokens("m", 100_000, 0)]));
    l.agent(
        "w1",
        WorkRecord::Question {
            item: id("r1"),
            attempt: 1,
            text: text("which cache?"),
            options: vec![],
            default: None,
            cost_micros: 0,
            usage: vec![tokens("m", 120_000, 0)],
            floor_micros: 0,
        },
    );
    let s = fold(&l.0);
    assert_eq!(rejected(&s), []);
    assert_eq!(s.items[&id("r1")].cost_micros, 120_000);
    assert!(s.items[&id("r1")].reported.is_none());
}

#[test]
fn usage_with_no_price_waits_and_a_price_draws_it_later() {
    let mut l = raised();
    l.tracker(reported("r1", 1, vec![tokens("new", 100_000, 0)]));
    let s = fold(&l.0);
    assert_eq!(s.items[&id("r1")].cost_micros, 0);
    assert!(s.unpriced_models().contains("new"));
    l.person(price("new", PriceUnit::Input, 2_000_000));
    let s = fold(&l.0);
    assert_eq!(s.items[&id("r1")].cost_micros, 200_000);
    assert_eq!(left(&s), 800_000);
}

#[test]
fn a_spent_budget_ends_the_claim_in_needs_you_with_the_try_given_back() {
    let mut l = raised();
    l.tracker(reported("r1", 1, vec![tokens("m", 1_200_000, 0)]));
    let s = fold(&l.0);
    assert_eq!(left(&s), 0);
    assert!(s.cost_spent(&id("r1")));
    l.tracker(released(
        "r1",
        OVER_BUDGET,
        vec![tokens("m", 1_300_000, 0)],
        100_000,
    ));
    let s = fold(&l.0);
    assert_eq!(rejected(&s), []);
    let it = &s.items[&id("r1")];
    assert!(it.hold.is_none());
    assert!(it.over_budget);
    assert_eq!(it.paths[0].tries, 0);
    assert_eq!(s.needs_you(&id("r1")), Some(NeedsYou::OverBudget));
    // The rest of the usage still counts.
    assert_eq!(it.cost_micros, 1_300_000);
    // A person raises the budget and the item can be claimed again.
    l.person(WorkRecord::BudgetSet {
        root: id("r1"),
        items_left: 500,
        max_depth: 3,
        cost_left_micros: 1_000_000,
        redos_per_item: 3,
        asks: None,
    });
    l.agent("w1", claimed("r1", 1));
    let s = fold(&l.0);
    assert_eq!(rejected(&s), []);
    assert_eq!(s.needs_you(&id("r1")), None);
    assert!(s.items[&id("r1")].hold.is_some());
}

/// Below format 41 the same release is a plain one: it uses a try and puts
/// nothing in Needs you.
#[test]
fn below_format_41_an_over_budget_release_is_an_ordinary_one() {
    let mut l = held_root();
    l.person(WorkRecord::FormatRaised { to: 40 });
    l.tracker(released("r1", OVER_BUDGET, vec![], 0));
    let s = fold(&l.0);
    assert_eq!(rejected(&s), []);
    let it = &s.items[&id("r1")];
    assert!(!it.over_budget);
    assert_eq!(it.paths[0].tries, 1);
}

/// A release over budget whose root a person refilled in the meantime does
/// not put the root in Needs you.
#[test]
fn an_over_budget_release_after_a_raise_flags_nothing() {
    let mut l = raised();
    l.tracker(released("r1", OVER_BUDGET, vec![], 0));
    let s = fold(&l.0);
    assert!(!s.items[&id("r1")].over_budget);
    assert_eq!(s.items[&id("r1")].paths[0].tries, 0);
}
