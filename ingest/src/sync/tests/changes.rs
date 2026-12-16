//! Ingest records the paths a request's head changes and its labels as
//! `pr_changes`, for its risk lane: once per request, head and labels.

use kbl_core::work::{FORMAT_V38, Lane, MAX_CHANGED_PATHS};
use kbl_core::work_fold::LaneBy;

use super::*;

fn files(paths: &[&str]) -> Vec<Value> {
    paths.iter().map(|p| json!({ "filename": p })).collect()
}

fn reads(rig: &Rig) -> usize {
    rig.gh
        .sent()
        .iter()
        .filter(|r| r.url.contains("/pulls/2210/files"))
        .count()
}

#[tokio::test]
async fn a_heads_files_and_labels_are_recorded_once() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V38 });
    rig.gh.on_paged(
        "GET",
        "/pulls/2210/files",
        files(&["docs/guide.md", "src/lib.rs"]),
    );
    rig.pr(
        pull(|v| v["labels"] = json!([{ "name": "risky" }])),
        vec![],
        vec![run("unit", Some("success"))],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("pr_changes"), 1);
    let s = rig.tracker.state();
    let c = s.items[&item].changes.clone().unwrap();
    assert_eq!(c.head, "abc123");
    assert_eq!(c.paths, ["docs/guide.md", "src/lib.rs"]);
    assert_eq!(c.labels, ["risky"]);
    assert!(!c.truncated);
    // No rules for the repo: high, by the default.
    let v = s.lane(&item).unwrap();
    assert_eq!((v.lane, v.why.by), (Lane::High, LaneBy::Default));

    // The same head and labels again: nothing listed, nothing written.
    ingest.poll(false).await.unwrap();
    assert_eq!((rig.tracker.count("pr_changes"), reads(&rig)), (1, 1));
    // A label moves: listed again for the same head.
    rig.pr(pull(|_| {}), vec![], vec![run("unit", Some("success"))]);
    ingest.poll(false).await.unwrap();
    assert_eq!((rig.tracker.count("pr_changes"), reads(&rig)), (2, 2));
    assert!(
        rig.tracker.state().items[&item]
            .changes
            .as_ref()
            .unwrap()
            .labels
            .is_empty()
    );
    // A push: a new head is listed.
    rig.pr(
        pull(|v| v["head"]["sha"] = json!("def456")),
        vec![],
        vec![run("unit", Some("success"))],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("pr_changes"), 3);
    assert_eq!(
        rig.tracker.state().items[&item]
            .changes
            .as_ref()
            .unwrap()
            .head,
        "def456"
    );
}

#[tokio::test]
async fn a_request_past_the_bound_is_truncated_without_a_listing() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V38 });
    rig.pr(
        pull(|v| v["changed_files"] = json!(MAX_CHANGED_PATHS + 1)),
        vec![],
        vec![run("unit", Some("success"))],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(reads(&rig), 0);
    let s = rig.tracker.state();
    let c = s.items[&item].changes.clone().unwrap();
    assert!(c.truncated && c.paths.is_empty());
    let v = s.lane(&item).unwrap();
    assert_eq!((v.lane, v.why.by), (Lane::High, LaneBy::Truncated));
}

#[tokio::test]
async fn a_log_below_format_38_lists_files_once_a_poll_and_still_gets_the_status() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.gh
        .on_paged("GET", "/pulls/2210/files", files(&["docs/guide.md"]));
    rig.pr(pull(|_| {}), vec![], vec![run("unit", Some("success"))]);
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("pr_changes"), 0);
    assert!(reads(&rig) <= 1);
    let s = rig.tracker.state();
    assert_eq!(
        s.items[&item].pr_status.as_ref().map(|p| p.checks),
        Some(PrChecks::Green)
    );
}
