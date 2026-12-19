//! Auto-merge: ingest merges a root the tracker says is due, only when the
//! deployment allows it, only after the start is on the log, and only at the
//! head the tracker named.

use super::*;
use crate::github::Req;
use crate::tracker_api::RootAutoMerge;

const HEAD: &str = "abcdef0123456789abcdef0123456789abcdef01";

fn due(started: bool) -> RootAutoMerge {
    RootAutoMerge {
        pr: PR.into(),
        head: HEAD.into(),
        started,
    }
}

fn merges(rig: &Rig) -> Vec<Req> {
    rig.gh
        .sent()
        .into_iter()
        .filter(|r| r.method == "PUT" && r.url.ends_with("/pulls/2210/merge"))
        .collect()
}

#[tokio::test]
async fn nothing_merges_unless_the_deployment_allows_it() {
    let rig = rig_at(kbl_core::work::FORMAT_V57);
    let (ingest, item) = rig.with_pr().await;
    rig.tracker.force_auto_merge(&item, due(true));
    rig.gh
        .on("PUT", "/pulls/2210/merge", ok(json!({ "merged": true })));
    ingest.poll(false).await.unwrap();
    assert!(merges(&rig).is_empty());
}

#[tokio::test]
async fn a_recorded_start_is_merged_squashed_at_its_head() {
    let rig = rig_at(kbl_core::work::FORMAT_V57);
    let (mut ingest, item) = rig.with_pr().await;
    ingest.settings.merge_due = true;
    rig.tracker.force_auto_merge(&item, due(true));
    rig.gh
        .on("PUT", "/pulls/2210/merge", ok(json!({ "merged": true })));
    ingest.poll(false).await.unwrap();
    let sent = merges(&rig);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].body,
        Some(json!({ "sha": HEAD, "merge_method": "squash" }))
    );
}

#[tokio::test]
async fn a_start_the_tracker_refuses_merges_nothing() {
    let rig = rig_at(kbl_core::work::FORMAT_V57);
    let (mut ingest, item) = rig.with_pr().await;
    ingest.settings.merge_due = true;
    // Listed as due, but the fold knows it is not: no gate, no switch.
    rig.tracker.force_auto_merge(&item, due(false));
    rig.gh
        .on("PUT", "/pulls/2210/merge", ok(json!({ "merged": true })));
    ingest.poll(false).await.unwrap();
    assert!(merges(&rig).is_empty());
    assert!(rig.tracker.state().items[&item].auto_merge.is_none());
}

#[tokio::test]
async fn a_head_that_moved_or_a_request_github_will_not_merge_is_left_alone() {
    for status in [405, 409, 403] {
        let rig = rig_at(kbl_core::work::FORMAT_V57);
        let (mut ingest, item) = rig.with_pr().await;
        ingest.settings.merge_due = true;
        rig.tracker.force_auto_merge(&item, due(true));
        rig.gh.on(
            "PUT",
            "/pulls/2210/merge",
            Res {
                status,
                headers: Default::default(),
                body: json!({ "message": "no" }),
            },
        );
        // The poll goes on; the merge is asked again on the next one.
        ingest.poll(false).await.unwrap();
        ingest.poll(false).await.unwrap();
        assert_eq!(merges(&rig).len(), 2, "{status}");
    }
}
