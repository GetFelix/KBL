//! Review checks through the tracker: a person sets a repo's checks, ingest's
//! changes open one check review per check they match, and the reviewer that
//! claims it reads the check and the paths that matched.

use kbl_core::content::Content;
use kbl_core::work::{PrChecks, PrPhase, PrReview, PrSnapshot, ReviewCheck, Target};

use super::*;

const PR: &str = "GetFelix/felix#a1";

fn deep() -> Vec<String> {
    vec!["deep".to_owned()]
}

/// w1 fixes a1 on a log at format 47 whose repo has a migrations check, opens
/// its request, and ingest records that it changes a migration.
async fn checking() -> (Fake, Tracker<Fake>) {
    let fake = Fake::default();
    let t = start(&fake).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: 47 })
        .await
        .unwrap();
    t.person_record(
        key("gab"),
        WorkRecord::ReviewChecksSet {
            target: Target {
                source: "github".into(),
                repo: "GetFelix/felix".into(),
            },
            checks: vec![ReviewCheck {
                name: "migrations".into(),
                paths: vec!["db/migrations/".into()],
                tier: None,
                text: "Each migration runs without a long lock and rolls back.".into(),
            }],
        },
    )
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
    t.ingest_record(
        key("ingest-gh"),
        WorkRecord::PrChanges {
            item: item("a1"),
            pr: PR.into(),
            head: "abc123".into(),
            paths: vec!["db/migrations/7_tenant.sql".into(), "src/read.rs".into()],
            truncated: false,
            labels: vec![],
        },
    )
    .await
    .unwrap();
    (fake, t)
}

#[tokio::test]
async fn a_reviewer_claims_the_check_a_change_matched_and_reads_it() {
    let (_fake, t) = checking().await;
    t.complete(&agent("w1"), &item("a1"), None, Vec::new())
        .await
        .unwrap();
    // The author never gets it.
    let got = t
        .next_for(&agent("w1"), Duration::ZERO, &deep())
        .await
        .unwrap();
    assert_eq!(got["claimed"], false, "{got}");
    // The final review waits on it, so it is the deep tier's one ready review.
    let got = t
        .next_for(&agent("w3"), Duration::ZERO, &deep())
        .await
        .unwrap();
    assert_eq!(got["item"]["review"]["pass"], "check", "{got}");
    assert_eq!(got["item"]["check"]["name"], "migrations");
    assert_eq!(
        got["item"]["check"]["paths"][0],
        "db/migrations/7_tenant.sql"
    );
    assert!(
        got["item"]["purpose"]
            .as_str()
            .unwrap()
            .starts_with("Review check")
    );
    let c = item(got["item"]["id"].as_str().unwrap());
    let ctx = t.context_read(&agent("w3"), &c).await.unwrap();
    assert!(
        ctx["check"]["text"]
            .as_str()
            .unwrap()
            .contains("rolls back")
    );
}
