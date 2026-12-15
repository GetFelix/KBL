//! A person pauses new claims before an upgrade (docs/design/kbl-builds-kbl.md, step 12).

use super::*;

#[tokio::test]
async fn paused_claims_hand_out_nothing_new_and_an_agent_keeps_what_it_holds() {
    let fake = Fake::default();
    let t = start(&fake).await;
    seed(&t, "a1", 1).await;
    seed(&t, "a2", 1).await;
    let held = claimed_id(&claim(&t, "w1").await).unwrap();
    let paused = t.pause_claims(Some("upgrading".into())).await.unwrap();
    assert_eq!(paused["held"], 1);
    assert_eq!(paused["held_items"], json!([held]));
    // Nothing new, by claim or by peek.
    let none = claim(&t, "w2").await;
    assert_eq!(none["claimed"], false);
    assert_eq!(none["paused"], "upgrading");
    let peek = t
        .peek(&agent("w2"), 10, &[], &Filter::default())
        .await
        .unwrap();
    assert_eq!(peek["next"], json!([]));
    // The holder still gets its own item back, and finishes it.
    let again = claim(&t, "w1").await;
    assert_eq!(claimed_id(&again).as_deref(), Some(held.as_str()));
    t.complete(&agent("w1"), &item(&held), None, Vec::new())
        .await
        .unwrap();
    assert_eq!(
        t.pause_claims(Some("upgrading".into())).await.unwrap()["held"],
        0,
        "drained"
    );
    // Taken again, the other item is handed out.
    t.pause_claims(None).await.unwrap();
    assert!(claimed_id(&claim(&t, "w2").await).is_some());
}

#[tokio::test]
async fn a_pause_reason_must_be_plain_text() {
    let fake = Fake::default();
    let t = start(&fake).await;
    for bad in ["", "   ", "line\nbreak", &"x".repeat(201)] {
        assert!(t.pause_claims(Some(bad.into())).await.is_err(), "{bad:?}");
    }
    assert!(
        t.claims_paused().is_none(),
        "a refused pause changes nothing"
    );
}
