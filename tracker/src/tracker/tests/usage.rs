//! Usage on the claim's extension (format 41): the tracker logs a rise as
//! `usage_reported`, at most once a minute per claim, and once the root's
//! cost budget is spent it refuses the next extension and ends the claim.

use kbl_core::work::{FORMAT_V41, OVER_BUDGET, PriceUnit};
use kbl_core::work_fold::NeedsYou;

use super::*;

/// A tracker on format `to` with $1 a million input tokens of `m`, and a1
/// held by w1 under a root budget of $1.
async fn holding(fake: &Fake, to: u32) -> Tracker<Fake> {
    let t = start_with(fake, floor(500)).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to })
        .await
        .unwrap();
    t.person_record(
        key("gab"),
        WorkRecord::PriceSet {
            model: "m".into(),
            unit: PriceUnit::Input,
            price_micros: 1_000_000,
            effective_from_ms: None,
            as_of: None,
        },
    )
    .await
    .unwrap();
    seed(&t, "a1", 2).await;
    t.person_record(
        key("gab"),
        WorkRecord::BudgetSet {
            root: item("a1"),
            items_left: 10,
            max_depth: 3,
            cost_left_micros: 1_000_000,
            redos_per_item: 3,
            asks: None,
        },
    )
    .await
    .unwrap();
    claim(&t, "w1").await;
    t
}

fn kinds(fake: &Fake, kind: &str) -> usize {
    fake.log()
        .iter()
        .filter(|l| l.record.kind() == kind)
        .count()
}

async fn extend(t: &Tracker<Fake>, input: u64) -> Result<Value, Error> {
    t.extend_with(&agent("w1"), &item("a1"), Some(vec![tokens("m", input)]))
        .await
}

async fn cost(t: &Tracker<Fake>) -> (u64, u64) {
    let core = t.0.core.lock().await;
    (
        core.state.items[&item("a1")].cost_micros,
        core.state.budgets[&item("a1")].cost_left_micros,
    )
}

#[tokio::test]
async fn an_extension_logs_and_charges_a_rise_at_most_once_a_minute() {
    let fake = Fake::default();
    let t = holding(&fake, FORMAT_V41).await;
    extend(&t, 200_000).await.unwrap();
    assert_eq!(kinds(&fake, "usage_reported"), 1);
    assert_eq!(cost(&t).await, (200_000, 800_000));
    // The same counts, a lower one, and a rise within the minute log nothing.
    extend(&t, 200_000).await.unwrap();
    extend(&t, 100_000).await.unwrap();
    extend(&t, 300_000).await.unwrap();
    // An extension without usage still extends.
    t.extend(&agent("w1"), &item("a1")).await.unwrap();
    assert_eq!(kinds(&fake, "usage_reported"), 1);
    assert_eq!(cost(&t).await, (200_000, 800_000));
    // The completion pays the rest of the usage; its floor was covered.
    t.complete(&agent("w1"), &item("a1"), None, vec![tokens("m", 300_000)])
        .await
        .unwrap();
    assert_eq!(cost(&t).await, (300_000, 700_000));
}

#[tokio::test]
async fn once_the_budget_is_spent_the_extension_is_refused_and_the_claim_ends() {
    let fake = Fake::default();
    let t = holding(&fake, FORMAT_V41).await;
    let refused = extend(&t, 1_500_000).await.unwrap_err();
    assert!(
        matches!(&refused, Error::Refused { why } if why == OVER_BUDGET),
        "{refused:?}"
    );
    let log = fake.log();
    let end = log.last().unwrap();
    assert!(
        matches!(&end.record, WorkRecord::Released { reason: Some(r), .. } if r == OVER_BUDGET),
        "{:?}",
        end.record
    );
    assert_eq!(end.actor, Actor::Tracker);
    {
        let core = t.0.core.lock().await;
        let it = &core.state.items[&item("a1")];
        assert!(it.hold.is_none());
        assert_eq!(it.paths[0].tries, 0);
        assert_eq!(
            core.state.needs_you(&item("a1")),
            Some(NeedsYou::OverBudget)
        );
    }
    // Charged once: the rise at the report, and nothing more at the release.
    assert_eq!(cost(&t).await, (1_500_000, 0));
    // The claim is gone, and the item is not handed out again.
    assert!(matches!(extend(&t, 1_500_000).await, Err(Error::Lost(_))));
    assert_eq!(claim(&t, "w2").await["claimed"], false);
}

#[tokio::test]
async fn a_budget_spent_by_other_work_refuses_the_next_extension() {
    let fake = Fake::default();
    let t = holding(&fake, FORMAT_V41).await;
    t.person_record(
        key("gab"),
        WorkRecord::BudgetSet {
            root: item("a1"),
            items_left: 10,
            max_depth: 3,
            cost_left_micros: 0,
            redos_per_item: 3,
            asks: None,
        },
    )
    .await
    .unwrap();
    let refused = t.extend(&agent("w1"), &item("a1")).await.unwrap_err();
    assert!(matches!(&refused, Error::Refused { why } if why == OVER_BUDGET));
    assert_eq!(kinds(&fake, "usage_reported"), 0);
}

#[tokio::test]
async fn below_format_41_usage_on_an_extension_is_not_logged() {
    let fake = Fake::default();
    let t = holding(&fake, 40).await;
    extend(&t, 5_000_000).await.unwrap();
    extend(&t, 6_000_000).await.unwrap();
    assert_eq!(kinds(&fake, "usage_reported"), 0);
    assert_eq!(cost(&t).await, (0, 1_000_000));
    // The completion is charged everything, as before.
    t.complete(&agent("w1"), &item("a1"), None, vec![tokens("m", 300_000)])
        .await
        .unwrap();
    assert_eq!(cost(&t).await, (300_000, 700_000));
}

#[tokio::test]
async fn usage_the_fold_refuses_leaves_the_extension_standing() {
    let fake = Fake::default();
    let t = holding(&fake, FORMAT_V41).await;
    let reply = t
        .extend_with(
            &agent("w1"),
            &item("a1"),
            Some(vec![tokens("m", 1), tokens("m", 2)]),
        )
        .await
        .unwrap();
    assert_eq!(reply["usage_refused"], "bad_usage");
    assert_eq!(kinds(&fake, "usage_reported"), 0);
    let too_many: Vec<_> = (0..17).map(|i| tokens(&format!("m{i}"), 1)).collect();
    assert!(matches!(
        t.extend_with(&agent("w1"), &item("a1"), Some(too_many))
            .await,
        Err(Error::Invalid(_))
    ));
}
