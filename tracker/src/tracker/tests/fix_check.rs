//! A failed check on an agent's pull request becomes `fix_check` work, up to
//! the team's `auto_fix_tries`.

use kbl_core::work::{FORMAT, FailedCheck, PrChecks, PrPhase, PrReview, PrSnapshot, WorkKind};
use kbl_core::work_fold::NeedsYou;

use super::*;

const PR: &str = "GetFelix/felix#9";

fn red() -> WorkRecord {
    WorkRecord::PrStatus {
        item: item("a1"),
        status: PrSnapshot {
            pr: PR.into(),
            phase: PrPhase::Open,
            review: PrReview::Unreviewed,
            checks: PrChecks::Red,
            failing: Some(FailedCheck {
                name: "lint".into(),
                url: "https://github.com/GetFelix/felix/actions/runs/1/job/2".into(),
            }),
            mergeable: None,
            merged_as: None,
        },
    }
}

fn failed(head: &str, fix: bool) -> WorkRecord {
    WorkRecord::CheckFailed {
        jobs: Vec::new(),
        item: item("a1"),
        pr: PR.into(),
        check: "lint".into(),
        url: "https://github.com/GetFelix/felix/actions/runs/1/job/2".into(),
        head: head.into(),
        log: "error: unused import `Foo`".into(),
        fix,
        semantic_conflict: false,
    }
}

async fn fix_checks(t: &Tracker<Fake>) -> Vec<ItemId> {
    let core = t.0.core.lock().await;
    core.state.items[&item("a1")]
        .children
        .iter()
        .filter(|c| core.state.items[*c].work == WorkKind::FixCheck)
        .cloned()
        .collect()
}

#[tokio::test]
async fn a_red_check_opens_one_fix_an_agent_claims_with_the_log() {
    let fake = Fake::default();
    let t = start(&fake).await;
    fixed(&t, Some(PR)).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: 23 })
        .await
        .unwrap();
    let ingest = key("ingest-gh");
    t.ingest_record(ingest.clone(), red()).await.unwrap();
    // Ingest may not decide that a failure is work.
    let e = t.ingest_record(ingest.clone(), failed("abc", true)).await;
    assert!(matches!(e, Err(Error::Refused { why }) if why == "not_allowed"));
    t.ingest_record(ingest.clone(), failed("abc", false))
        .await
        .unwrap();
    // A re-poll that reports it again opens nothing more.
    let again = t.ingest_record(ingest.clone(), failed("abc", false)).await;
    assert!(matches!(again, Err(Error::Refused { why }) if why == "duplicate"));
    let fixes = fix_checks(&t).await;
    assert_eq!(fixes.len(), 1);
    let got = claim(&t, "w2").await;
    assert_eq!(got["item"]["id"], fixes[0].as_str(), "{got}");
    assert_eq!(got["item"]["fix_check"]["head"], "abc", "{got}");
    assert_eq!(got["item"]["pr"], PR, "{got}");
    let ctx = t.context_read(&agent("w2"), &fixes[0]).await.unwrap();
    assert!(ctx.to_string().contains("unused import"), "{ctx}");
    // Its push fails the same check: the one try is spent, so a person reads it.
    t.complete(&agent("w2"), &fixes[0], None, Vec::new())
        .await
        .unwrap();
    t.ingest_record(ingest, failed("def", false)).await.unwrap();
    assert_eq!(fix_checks(&t).await.len(), 1);
    let core = t.0.core.lock().await;
    assert_eq!(
        core.state.needs_you(&item("a1")),
        Some(NeedsYou::CheckFailed)
    );
    assert_eq!(core.state.items[&item("a1")].check_failures.len(), 2);
}

fn note(text: &str) -> Option<Content> {
    Some(Content::Text(text.into()))
}

#[tokio::test]
async fn a_person_has_an_agent_fix_what_the_automatic_tries_left() {
    let fake = Fake::default();
    let t = start(&fake).await;
    fixed(&t, Some(PR)).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT })
        .await
        .unwrap();
    let ask = |n| t.person_fix(key("gab"), FixOf::Check(item("a1")), n);
    let e = ask(None).await;
    assert!(matches!(e, Err(Error::Refused { why }) if why == "not_failing"));
    let ingest = key("ingest-gh");
    t.ingest_record(ingest.clone(), red()).await.unwrap();
    t.ingest_record(ingest.clone(), failed("abc", false))
        .await
        .unwrap();
    let auto = claim(&t, "w2").await;
    let auto = ItemId::new(auto["item"]["id"].as_str().unwrap()).unwrap();
    // The automatic fix is open: it takes the note and nothing new opens.
    let got = ask(note("look at the lockfile")).await.unwrap();
    assert_eq!(got, json!({ "fix": auto, "opened": false }));
    let ctx = t.context_read(&agent("w2"), &auto).await.unwrap();
    assert!(ctx.to_string().contains("look at the lockfile"), "{ctx}");
    t.complete(&agent("w2"), &auto, None, Vec::new())
        .await
        .unwrap();
    t.ingest_record(ingest, failed("def", false)).await.unwrap();
    assert_eq!(fix_checks(&t).await.len(), 1);

    // The one try is spent. The person's fix is claimable, with note and log.
    let secret = format!("ghp_{}", "n".repeat(36));
    let got = ask(note(&format!("pin serde, not {secret}")))
        .await
        .unwrap();
    assert_eq!(got["opened"], true, "{got}");
    assert_eq!(fix_checks(&t).await.len(), 2);
    let held = claim(&t, "w3").await;
    assert_eq!(held["item"]["id"], got["fix"], "{held}");
    let purpose = held["item"]["purpose"].as_str().unwrap();
    assert!(purpose.contains("context asked"), "{purpose}");
    let fix = ItemId::new(got["fix"].as_str().unwrap()).unwrap();
    let ctx = t.context_read(&agent("w3"), &fix).await.unwrap();
    let ctx = ctx.to_string();
    assert!(ctx.contains("pin serde, not [redacted]"), "{ctx}");
    assert!(ctx.contains("unused import"), "{ctx}");
}

#[tokio::test]
async fn asking_hands_a_stopped_fix_out_again() {
    let fake = Fake::default();
    let t = start(&fake).await;
    fixed(&t, Some(PR)).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT })
        .await
        .unwrap();
    let ingest = key("ingest-gh");
    t.ingest_record(ingest.clone(), red()).await.unwrap();
    t.ingest_record(ingest, failed("abc", false)).await.unwrap();
    let fix = fix_checks(&t).await.remove(0);
    while !t.0.core.lock().await.state.fix_stopped(&fix) {
        let got = claim(&t, "w2").await;
        assert_eq!(got["item"]["id"], fix.as_str(), "{got}");
        t.give_up(&agent("w2"), &fix, None, "stuck".into(), Vec::new())
            .await
            .unwrap();
    }
    let got = t
        .person_fix(key("gab"), FixOf::Check(item("a1")), None)
        .await
        .unwrap();
    assert_eq!(got, json!({ "fix": fix, "opened": false }));
    let got = claim(&t, "w3").await;
    assert_eq!(got["item"]["id"], fix.as_str(), "{got}");
}
