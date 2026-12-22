//! A check that failed and then passed on the same commit twice is a flake
//! suspect: the flake list lists it, and the next fix for it is told to
//! re-run the check before changing code (format 48).

use kbl_core::work::{
    CheckResult, CheckRun, FailedCheck, PrChecks, PrPhase, PrReview, PrSnapshot, WorkKind,
};

use super::*;

const PR: &str = "GetFelix/felix#9";

fn status(checks: PrChecks) -> WorkRecord {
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
            mergeable: None,
            merged_as: None,
        },
    }
}

fn failed(head: &str) -> WorkRecord {
    WorkRecord::CheckFailed {
        jobs: Vec::new(),
        item: item("a1"),
        pr: PR.into(),
        check: "test".into(),
        url: "https://github.com/GetFelix/felix/actions/runs/1/job/2".into(),
        head: head.into(),
        log: "error: timed out waiting for the clock".into(),
        fix: false,
        semantic_conflict: false,
    }
}

fn passed(head: &str) -> WorkRecord {
    WorkRecord::CheckEvidence {
        item: item("a1"),
        pr: PR.into(),
        head: head.into(),
        checks: vec![CheckRun {
            name: "test".into(),
            result: CheckResult::Passed,
            url: String::new(),
        }],
    }
}

#[tokio::test]
async fn a_check_that_flipped_twice_is_listed_and_its_next_fix_reruns_first() {
    let fake = Fake::default();
    let t = start(&fake).await;
    fixed(&t, Some(PR)).await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: 48 })
        .await
        .unwrap();
    let ingest = key("ingest-gh");
    for head in ["h1", "h2"] {
        for r in [
            status(PrChecks::Red),
            failed(head),
            passed(head),
            status(PrChecks::Green),
        ] {
            t.ingest_record(ingest.clone(), r).await.unwrap();
        }
    }
    let listed = t.flakes().await;
    assert_eq!(listed["suspects"][0]["check"], "test", "{listed}");
    assert_eq!(listed["suspects"][0]["repo"], "GetFelix/felix", "{listed}");
    assert_eq!(listed["suspects"][0]["flips"], 2, "{listed}");
    // The flipped failures used no try, so the third failure still gets a fix.
    t.ingest_record(ingest.clone(), status(PrChecks::Red))
        .await
        .unwrap();
    t.ingest_record(ingest, failed("h3")).await.unwrap();
    let open: Vec<ItemId> = {
        let core = t.0.core.lock().await;
        core.state.items[&item("a1")]
            .children
            .iter()
            .filter(|c| {
                let i = &core.state.items[*c];
                i.work == WorkKind::FixCheck && i.closed.is_none()
            })
            .cloned()
            .collect()
    };
    assert_eq!(open.len(), 1);
    let got = claim(&t, "w2").await;
    assert_eq!(got["item"]["id"], open[0].as_str(), "{got}");
    assert_eq!(got["item"]["fix_check"]["flips"], 2, "{got}");
    let purpose = got["item"]["purpose"].as_str().unwrap();
    assert!(purpose.contains("Flake suspect"), "{purpose}");
}
