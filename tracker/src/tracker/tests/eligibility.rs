//! Why an agent gets no work (docs/design/kbl-builds-kbl.md, step 9): each
//! constraint narrows the ready set in turn, and the first to leave none is named.

use super::*;

fn filter(kinds: &[&str], tiers: &[u8]) -> Filter {
    Filter::parse(
        &kinds.iter().map(|k| k.to_string()).collect::<Vec<_>>(),
        tiers,
        None,
        &[],
    )
    .unwrap()
}

async fn ask(t: &Tracker<Fake>, who: &str, f: &Filter) -> Option<String> {
    claimed_id(
        &t.next_filtered(&agent(who), Duration::ZERO, &[], f)
            .await
            .unwrap(),
    )
}

fn row<'a>(v: &'a Value, who: &str) -> &'a Value {
    v["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["agent"] == who)
        .unwrap()
}

#[tokio::test]
async fn an_agent_that_never_asked_is_not_explained() {
    let fake = Fake::default();
    let t = at_15(&fake).await;
    seed(&t, "a1", 1).await;
    let v = t.eligibility().await.unwrap();
    assert_eq!(
        (v["ready"].as_u64(), v["agents"].as_array().unwrap().len()),
        (Some(1), 0)
    );
}

#[tokio::test]
async fn the_first_constraint_that_leaves_nothing_is_named_and_agrees_with_the_claim() {
    let fake = Fake::default();
    let t = at_15(&fake).await;
    seed(&t, "a1", 1).await;
    seed(&t, "a2", 1).await;
    // Only tier 0 work: nothing ready is at tier 0.
    let urgent = filter(&[], &[0]);
    assert_eq!(ask(&t, "w1", &urgent).await, None);
    // Only reviews: the ready items are fixes.
    let reviews = filter(&["review"], &[]);
    assert_eq!(ask(&t, "w2", &reviews).await, None);
    let v = t.eligibility().await.unwrap();
    let w1 = row(&v, "w1");
    assert_eq!(
        (w1["first_unmet"].as_str(), w1["eligible"].as_u64()),
        (Some("tiers"), Some(0))
    );
    let left: Vec<(&str, u64)> = w1["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["constraint"].as_str().unwrap(),
                s["left"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(&left[..2], &[("ready", 2), ("blocked", 2)]);
    assert!(
        left.contains(&("kinds", 2)) && left.contains(&("tiers", 0)),
        "{left:?}"
    );
    assert_eq!(row(&v, "w2")["first_unmet"], "kinds");
    // An agent whose filter matches is told how many it could take, and takes one.
    assert_eq!(
        ask(&t, "w3", &filter(&[], &[1])).await.as_deref(),
        Some("a1")
    );
    let v = t.eligibility().await.unwrap();
    assert_eq!(
        (
            row(&v, "w3")["eligible"].as_u64(),
            row(&v, "w3")["first_unmet"].is_null()
        ),
        (Some(1), true)
    );
}

#[tokio::test]
async fn nothing_ready_and_paused_claims_are_named_before_any_filter() {
    let fake = Fake::default();
    let t = at_15(&fake).await;
    assert_eq!(ask(&t, "w1", &Filter::default()).await, None);
    assert_eq!(
        row(&t.eligibility().await.unwrap(), "w1")["first_unmet"],
        "none_ready"
    );
    seed(&t, "a1", 1).await;
    t.pause_claims(Some("upgrading".into())).await.unwrap();
    let v = t.eligibility().await.unwrap();
    assert_eq!(v["paused"], "upgrading");
    assert_eq!(
        (
            row(&v, "w1")["first_unmet"].as_str(),
            row(&v, "w1")["eligible"].as_u64()
        ),
        (Some("claims_paused"), Some(0))
    );
}
