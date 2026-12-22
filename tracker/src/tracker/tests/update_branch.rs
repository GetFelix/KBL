//! A conflicting pull request becomes one `update_branch` an agent claims on
//! the root's request, and a `semantic_conflict` shows on the fix it opens.

use kbl_core::work::{
    FORMAT_V29, FailedCheck, Mergeable, PrChecks, PrPhase, PrReview, PrSnapshot, WorkKind,
};

use super::*;

const PR: &str = "GetFelix/felix#9";

fn status(checks: PrChecks, mergeable: Mergeable) -> WorkRecord {
    WorkRecord::PrStatus {
        item: item("a1"),
        status: PrSnapshot {
            pr: PR.into(),
            phase: PrPhase::Open,
            review: PrReview::Unreviewed,
            checks,
            failing: (checks == PrChecks::Red).then(|| FailedCheck {
                name: "test".into(),
                url: "https://github.com/GetFelix/felix/actions/runs/1/job/2".into(),
            }),
            mergeable: Some(mergeable),
            merged_as: None,
        },
    }
}

async fn children(t: &Tracker<Fake>, work: WorkKind) -> Vec<ItemId> {
    let core = t.0.core.lock().await;
    core.state.items[&item("a1")]
        .children
        .iter()
        .filter(|c| core.state.items[*c].work == work)
        .cloned()
        .collect()
}

#[tokio::test]
async fn a_conflict_opens_one_update_an_agent_claims_on_the_roots_request() {
    let fake = Fake::default();
    let t = start(&fake).await;
    fixed(&t, Some(PR)).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V29 })
        .await
        .unwrap();
    let ingest = key("ingest-gh");
    t.ingest_record(
        ingest.clone(),
        status(PrChecks::Green, Mergeable::Conflicting),
    )
    .await
    .unwrap();
    t.ingest_record(
        ingest.clone(),
        status(PrChecks::Pending, Mergeable::Conflicting),
    )
    .await
    .unwrap();
    let updates = children(&t, WorkKind::UpdateBranch).await;
    assert_eq!(updates.len(), 1);
    let got = claim(&t, "w2").await;
    assert_eq!(got["item"]["id"], updates[0].as_str(), "{got}");
    assert_eq!(got["item"]["work"], "update_branch", "{got}");
    assert_eq!(got["item"]["pr"], PR, "{got}");
    assert_eq!(got["item"]["update_branch"]["pr"], PR, "{got}");
    assert_eq!(
        got["item"]["pr_branch"],
        kbl_core::work::pr_branch(&item("a1")),
        "{got}"
    );
    let purpose = got["item"]["purpose"].as_str().unwrap();
    assert!(purpose.contains("branch_conflict") && purpose.contains("hunk"));
    let ctx = t.context_read(&agent("w2"), &updates[0]).await.unwrap();
    assert!(ctx.to_string().contains("conflicts with its base"), "{ctx}");
    // Mergeable and green while the agent holds it: done when it reports.
    t.ingest_record(ingest, status(PrChecks::Green, Mergeable::Clean))
        .await
        .unwrap();
    t.complete(&agent("w2"), &updates[0], None, Vec::new())
        .await
        .unwrap();
    let core = t.0.core.lock().await;
    assert!(core.state.items[&updates[0]].closed.is_some());
}

#[tokio::test]
async fn a_semantic_conflict_shows_on_the_fix_an_agent_claims() {
    let fake = Fake::default();
    let t = start(&fake).await;
    fixed(&t, Some(PR)).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V29 })
        .await
        .unwrap();
    let ingest = key("ingest-gh");
    t.ingest_record(ingest.clone(), status(PrChecks::Red, Mergeable::Clean))
        .await
        .unwrap();
    t.ingest_record(
        ingest,
        WorkRecord::CheckFailed {
            jobs: Vec::new(),
            item: item("a1"),
            pr: PR.into(),
            check: "test".into(),
            url: "https://github.com/GetFelix/felix/actions/runs/1/job/2".into(),
            head: "abc".into(),
            log: "error[E0425]: cannot find function `parse_entry`".into(),
            fix: false,
            semantic_conflict: true,
        },
    )
    .await
    .unwrap();
    let fixes = children(&t, WorkKind::FixCheck).await;
    assert_eq!(fixes.len(), 1);
    let got = claim(&t, "w2").await;
    assert_eq!(got["item"]["fix_check"]["semantic_conflict"], true, "{got}");
    let purpose = got["item"]["purpose"].as_str().unwrap();
    assert!(purpose.contains("Semantic conflict"), "{purpose}");
    let ctx = t.context_read(&agent("w2"), &fixes[0]).await.unwrap();
    assert!(
        ctx.to_string()
            .contains("green before the default branch moved"),
        "{ctx}"
    );
}
