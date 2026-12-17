//! A supervised worker is held to the fit row that launched it, triage's size
//! becomes the item's class, and a retry is told apart from a first try.

use kbl_core::work::WorkRecord;

use super::*;
use crate::tracker::selection::{FitHold, RowMatch};

async fn at_19(fake: &Fake) -> Tracker<Fake> {
    let t = start(fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: 19 })
        .await
        .unwrap();
    t
}

async fn import(t: &Tracker<Fake>, id: &str) {
    t.person_record(
        key("gab"),
        WorkRecord::Imported {
            item: item(id),
            source: "github".into(),
            upstream_id: format!("GetFelix/felix#{id}"),
            title: format!("fix {id}"),
            labels: vec![],
            milestone: None,
            outside: false,
        },
    )
    .await
    .unwrap();
}

async fn accept(t: &Tracker<Fake>, id: &str) {
    t.person_record(
        key("gab"),
        WorkRecord::Accepted {
            item: item(id),
            tier: Some(2),
            triage_skipped: None,
            admitted_by: None,
        },
    )
    .await
    .unwrap();
}

async fn sized(t: &Tracker<Fake>, id: &str, size: Option<&str>) {
    import(t, id).await;
    accept(t, id).await;
    if let Some(size) = size {
        t.person_record(
            key("gab"),
            WorkRecord::Edited {
                item: item(id),
                title: None,
                tier: None,
                labels: None,
                milestone: None,
                item_type: None,
                area: None,
                size: Some(size.into()),
                needs: None,
                depends_on: None,
                split: None,
                proposal: None,
            },
        )
        .await
        .unwrap();
    }
}

fn sizes(v: &[&str]) -> RowMatch {
    RowMatch {
        sizes: Some(v.iter().map(|s| (*s).to_owned()).collect()),
        ..RowMatch::default()
    }
}

fn held(row: Option<RowMatch>, not: Vec<RowMatch>) -> Filter {
    Filter::default().with_fit(Some(FitHold { row, not }))
}

async fn took(t: &Tracker<Fake>, who: &str, f: &Filter) -> Option<String> {
    let reply = t
        .next_filtered(&agent(who), Duration::ZERO, &[], f)
        .await
        .unwrap();
    claimed_id(&reply)
}

#[tokio::test]
async fn triage_records_a_size_that_stays_on_the_accepted_item() {
    let fake = Fake::default();
    let t = at_19(&fake).await;
    import(&t, "a1").await;
    t.ingest_record(
        key("ingest"),
        WorkRecord::Proposed {
            item: item("a1-t"),
            parent: Some(item("a1")),
            key: key("triage"),
            work: kbl_core::work::WorkKind::Triage,
            title: "Triage".into(),
            review: None,
        },
    )
    .await
    .unwrap();
    let only_triage = Filter::parse(&["triage".to_string()], &[], None, &[]).unwrap();
    assert_eq!(took(&t, "w1", &only_triage).await.as_deref(), Some("a1-t"));
    let answer = |size: &str| super::super::tools::TriageAnswer {
        tier: 1,
        why: "touches the fold and the tracker".into(),
        duplicate_of: None,
        unclear: None,
        depends_on: vec![],
        related: vec![],
        split: vec![],
        item_type: None,
        area: None,
        size: Some(size.into()),
        needs: None,
    };
    // A size outside the team's sizes is refused and leaves nothing behind.
    assert!(
        t.triage(&agent("w1"), &item("a1-t"), answer("XXL"))
            .await
            .is_err()
    );
    t.triage(&agent("w1"), &item("a1-t"), answer("L"))
        .await
        .unwrap();
    accept(&t, "a1").await;
    let core = t.0.core.lock().await;
    let size = core.state.items[&item("a1")].class.size.clone().unwrap();
    assert_eq!(size.value, "L");
    drop(core);
    let reply = t
        .peek(&agent("w2"), 10, &[], &Filter::default())
        .await
        .unwrap();
    assert_eq!(reply["next"][0]["size"], "L");
}

#[tokio::test]
async fn a_worker_held_to_a_row_cannot_take_an_item_another_row_claims() {
    let fake = Fake::default();
    let t = at_19(&fake).await;
    sized(&t, "big", Some("L")).await;
    sized(&t, "small", Some("S")).await;
    sized(&t, "plain", None).await;
    let small_row = held(Some(sizes(&["S", "M"])), vec![sizes(&["L"])]);
    assert_eq!(took(&t, "w1", &small_row).await.as_deref(), Some("small"));
    assert_eq!(
        took(&t, "w1b", &small_row).await,
        None,
        "L and unsized are not its"
    );
    // The row for L takes the L item and nothing else.
    let big_row = held(Some(sizes(&["L"])), vec![]);
    assert_eq!(took(&t, "w2", &big_row).await.as_deref(), Some("big"));
    assert_eq!(took(&t, "w2b", &big_row).await, None);
    // The default profile takes what no row does: the unsized item.
    let default = held(None, vec![sizes(&["L"]), sizes(&["S", "M"])]);
    assert_eq!(took(&t, "w3", &default).await.as_deref(), Some("plain"));
}

#[tokio::test]
async fn an_earlier_row_wins_where_two_rows_both_match() {
    let fake = Fake::default();
    let t = at_19(&fake).await;
    sized(&t, "a1", Some("L")).await;
    // A catch-all row after the L row must leave the L item to the L row.
    let catch_all = held(Some(RowMatch::default()), vec![sizes(&["L"])]);
    assert_eq!(took(&t, "w1", &catch_all).await, None);
    let l_row = held(Some(sizes(&["L"])), vec![]);
    assert_eq!(took(&t, "w2", &l_row).await.as_deref(), Some("a1"));
}

#[tokio::test]
async fn a_retry_peeks_as_the_second_try_and_a_row_for_attempts_two_takes_it() {
    let fake = Fake::default();
    let t = at_19(&fake).await;
    sized(&t, "a1", None).await;
    let attempts = |n: u32| RowMatch {
        attempts: Some(vec![n]),
        ..RowMatch::default()
    };
    let retry_row = held(Some(attempts(2)), vec![]);
    let first_row = held(Some(attempts(1)), vec![]);
    async fn next_try(t: &Tracker<Fake>) -> Value {
        let reply = t
            .peek(&agent("w9"), 10, &[], &Filter::default())
            .await
            .unwrap();
        reply["next"][0]["attempt"].clone()
    }
    assert_eq!(next_try(&t).await, 1);
    assert_eq!(
        took(&t, "w1", &retry_row).await,
        None,
        "a first try is not a retry"
    );
    assert_eq!(took(&t, "w1", &first_row).await.as_deref(), Some("a1"));
    t.person_record(
        key("gab"),
        WorkRecord::Released {
            item: item("a1"),
            attempt: 1,
            reason: None,
            why: None,
            cost_micros: 0,
            usage: Vec::new(),
            floor_micros: 0,
        },
    )
    .await
    .unwrap();
    assert_eq!(next_try(&t).await, 2);
    assert_eq!(took(&t, "w2", &first_row).await, None);
    assert_eq!(took(&t, "w2", &retry_row).await.as_deref(), Some("a1"));
}
