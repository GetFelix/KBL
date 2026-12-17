//! Holdout scenarios through the tracker: a person sets them, green evidence
//! opens a verify item an author never gets, and only its holder reads the
//! text and records results.

use kbl_core::content::Content;
use kbl_core::work::{
    CheckResult, CheckRun, Holdout, PrChecks, PrPhase, PrReview, PrSnapshot, ScenarioResult,
};

use super::*;
use crate::tracker::NewResult;

const PR: &str = "GetFelix/felix#a1";
const SECRET: &str = "Restart the tracker mid-claim; the claim survives";

fn deep() -> Vec<String> {
    vec!["deep".to_owned()]
}

fn result(head: &str, scenario: &str, r: ScenarioResult) -> NewResult {
    NewResult {
        head: head.into(),
        scenario: scenario.into(),
        result: r,
        note: String::new(),
        url: String::new(),
    }
}

/// w1 fixes a1 and opens its request on a log at format 37, with one holdout
/// scenario on the root; CI settles green on `abc123` while w1 still holds a1.
async fn verifying() -> (Fake, Tracker<Fake>) {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: 37 })
        .await
        .unwrap();
    seed_in_felix(&t, "a1").await;
    claim(&t, "w1").await;
    t.progress(
        &agent("w1"),
        &item("a1"),
        Content::Text("fixed".into()),
        None,
        Some(PR.into()),
    )
    .await
    .unwrap();
    t.person_record(
        key("gab"),
        WorkRecord::ScenariosSet {
            item: item("a1"),
            scenarios: vec![Holdout {
                name: "restart".into(),
                text: SECRET.into(),
            }],
        },
    )
    .await
    .unwrap();
    t.ingest_record(
        key("ingest-gh"),
        WorkRecord::CheckEvidence {
            item: item("a1"),
            pr: PR.into(),
            head: "abc123".into(),
            checks: vec![CheckRun {
                name: "test".into(),
                result: CheckResult::Passed,
                url: String::new(),
            }],
        },
    )
    .await
    .unwrap();
    t.ingest_record(
        key("ingest-gh"),
        WorkRecord::PrStatus {
            item: item("a1"),
            status: PrSnapshot {
                pr: PR.into(),
                phase: PrPhase::Open,
                review: PrReview::Unreviewed,
                checks: PrChecks::Green,
                failing: None,
                mergeable: None,
                merged_as: None,
            },
        },
    )
    .await
    .unwrap();
    (fake, t)
}

async fn verify_id(t: &Tracker<Fake>) -> ItemId {
    let core = t.0.core.lock().await;
    core.state
        .open_verify(&item("a1"))
        .map(|i| i.id.clone())
        .expect("a verify item")
}

#[tokio::test]
async fn only_a_non_author_holding_the_verify_item_reads_and_records_scenarios() {
    let (fake, t) = verifying().await;
    let v = verify_id(&t).await;
    // The author, still holding the root, never gets it, and cannot read its
    // scenarios, nor its context through the parent it holds.
    let got = t
        .next_for(&agent("w1"), Duration::ZERO, &deep())
        .await
        .unwrap();
    assert_ne!(got["item"]["id"], v.as_str(), "{got}");
    assert!(matches!(
        t.scenarios_read(&agent("w1"), &v).await,
        Err(Error::NotHeld(_))
    ));
    assert!(matches!(
        t.context_read(&agent("w1"), &v).await,
        Err(Error::NotHeld(_))
    ));
    t.context_read(&agent("w1"), &item("a1")).await.unwrap();
    t.complete(&agent("w1"), &item("a1"), None, Vec::new())
        .await
        .unwrap();
    // A reviewer that never worked the tree claims it and reads the text.
    let got = t
        .next_for(&agent("w3"), Duration::ZERO, &deep())
        .await
        .unwrap();
    assert_eq!(got["item"]["id"], v.as_str(), "{got}");
    assert_eq!(got["item"]["review"]["pass"], "verify");
    assert_eq!(got["item"]["verify"]["head"], "abc123");
    assert!(
        got["item"]["purpose"]
            .as_str()
            .unwrap()
            .starts_with("Verify")
    );
    assert!(
        !got.to_string().contains(SECRET),
        "the claim carries no text"
    );
    let read = t.scenarios_read(&agent("w3"), &v).await.unwrap();
    assert_eq!(read["head"], "abc123");
    assert_eq!(read["scenarios"][0]["name"], "restart");
    assert_eq!(read["scenarios"][0]["text"], SECRET);
    t.context_read(&agent("w3"), &v).await.unwrap();
    // A result on another head is refused; on its own head it lands.
    assert!(
        t.scenario_result(
            &agent("w3"),
            &v,
            result("0ld999", "restart", ScenarioResult::Passed)
        )
        .await
        .is_err()
    );
    t.scenario_result(
        &agent("w3"),
        &v,
        result("abc123", "restart", ScenarioResult::Failed),
    )
    .await
    .unwrap();
    // The failure is fix work for the author that names the scenario only.
    let fix = {
        let core = t.0.core.lock().await;
        core.state
            .items
            .values()
            .find(|i| i.work == WorkKind::Fix && i.parent.as_ref() == Some(&item("a1")))
            .cloned()
            .expect("a fix")
    };
    assert!(fix.title.contains("restart") && !fix.title.contains(SECRET));
    let got = claim(&t, "w1").await;
    assert_eq!(got["item"]["id"], fix.id.as_str(), "{got}");
    assert!(!got.to_string().contains(SECRET), "{got}");
    let read = t.context_read(&agent("w1"), &fix.id).await.unwrap();
    assert!(!read.to_string().contains(SECRET), "{read}");
    t.complete(&agent("w3"), &v, None, Vec::new())
        .await
        .unwrap();
    assert!(fake.kinds().iter().any(|k| k == "scenario_result"));
}

#[tokio::test]
async fn results_and_scenarios_are_bounded_before_they_reach_the_log() {
    let (_fake, t) = verifying().await;
    let v = verify_id(&t).await;
    t.next_for(&agent("w3"), Duration::ZERO, &deep())
        .await
        .unwrap();
    let mut long = result("abc123", "restart", ScenarioResult::Passed);
    long.note = "n".repeat(kbl_core::work::MAX_HOLDOUT_NOTE + 1);
    assert!(matches!(
        t.scenario_result(&agent("w3"), &v, long).await,
        Err(Error::Invalid(_))
    ));
    let many = WorkRecord::ScenariosSet {
        item: item("a1"),
        scenarios: (0..=kbl_core::work::MAX_HOLDOUTS)
            .map(|i| Holdout {
                name: format!("s{i}"),
                text: "t".into(),
            })
            .collect(),
    };
    assert!(matches!(
        t.person_record(key("gab"), many).await,
        Err(Error::Invalid(_))
    ));
}
