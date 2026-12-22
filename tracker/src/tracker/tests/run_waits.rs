//! A completion that waits on workflow runs, and ingest's word on them.

use kbl_core::work::{FORMAT_V65, RunWanted};
use kbl_core::work_fold::Stage;

use super::*;

const RUN: &str = "https://github.com/GetFelix/felix/actions/runs/7";

fn ended(fix: bool) -> WorkRecord {
    WorkRecord::RunEnded {
        item: item("a1"),
        url: RUN.into(),
        conclusion: "failure".into(),
        head: "abc".into(),
        failed: "sweep: failure".into(),
        fix,
    }
}

#[tokio::test]
async fn a_failed_run_ingest_reports_becomes_work_the_tracker_decides_on() {
    let fake = Fake::default();
    let t = start(&fake).await;
    seed_in_felix(&t, "a1").await;
    t.person_record(key("gab"), WorkRecord::FormatRaised { to: FORMAT_V65 })
        .await
        .unwrap();
    claim(&t, "w1").await;
    let runs = vec![RunWanted {
        url: RUN.into(),
        wants: String::new(),
    }];
    t.complete_on_runs(&agent("w1"), &item("a1"), None, Vec::new(), runs)
        .await
        .unwrap();
    let listed = t.ingest_roots(None, None).await.unwrap();
    assert_eq!(
        listed["roots"][0]["waiting_runs"][0]["url"], RUN,
        "{listed}"
    );

    let ingest = key("ingest-gh");
    let e = t.ingest_record(ingest.clone(), ended(true)).await;
    assert!(matches!(e, Err(Error::Refused { why }) if why == "not_allowed"));
    t.ingest_record(ingest, ended(false)).await.unwrap();

    let fix = {
        let core = t.0.core.lock().await;
        assert_eq!(core.state.stage(&item("a1")), Some(Stage::Blocked));
        core.state.items[&item("a1")].runs[0].fix.clone().unwrap()
    };
    let got = claim(&t, "w2").await;
    assert_eq!(got["item"]["id"], fix.as_str(), "{got}");
    assert_eq!(got["item"]["fix_run"], RUN, "{got}");
    let ctx = t.context_read(&agent("w2"), &fix).await.unwrap();
    assert!(ctx.to_string().contains("sweep: failure"), "{ctx}");
}
