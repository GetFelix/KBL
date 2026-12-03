//! A pull request's `mergeable` on `pr_status`, which opens and closes
//! `update_branch` work, and a red on a head that was green before the base
//! moved, reported as a `semantic_conflict` (format 29).

use kbl_core::work::{FORMAT_V23, FORMAT_V29, Mergeable};

use super::*;

fn open(mergeable: Value, merge: &str, runs: Vec<Value>) -> (Value, Vec<Value>) {
    let merge = merge.to_owned();
    let pull = pull(move |v| {
        v["mergeable"] = mergeable;
        v["merge_commit_sha"] = json!(merge);
    });
    (pull, runs)
}

fn serve(rig: &Rig, (pull, runs): (Value, Vec<Value>)) {
    rig.pr(pull, vec![], runs);
}

fn updates(rig: &Rig, item: &kbl_core::names::ItemId) -> Vec<kbl_core::work_fold::Item> {
    let s = rig.tracker.state();
    s.items[item]
        .children
        .iter()
        .map(|c| s.items[c].clone())
        .filter(|c| c.work == WorkKind::UpdateBranch)
        .collect()
}

fn semantic(rig: &Rig) -> Vec<bool> {
    rig.tracker
        .records()
        .into_iter()
        .filter_map(|r| match r {
            WorkRecord::CheckFailed {
                semantic_conflict, ..
            } => Some(semantic_conflict),
            _ => None,
        })
        .collect()
}

fn green() -> Vec<Value> {
    vec![run("unit", Some("success"))]
}

fn red() -> Vec<Value> {
    vec![run("unit", Some("failure"))]
}

#[tokio::test]
async fn a_conflicting_request_opens_one_update_that_mergeable_and_green_closes() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V29 });

    serve(&rig, open(json!(false), "m1", green()));
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    let status = s.items[&item].pr_status.clone().unwrap();
    assert_eq!(status.mergeable, Some(Mergeable::Conflicting));
    assert_eq!(updates(&rig, &item).len(), 1);
    let writes = rig.tracker.count("pr_status");

    // GitHub is computing again: the conflict stands and nothing is written.
    serve(&rig, open(Value::Null, "", green()));
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("pr_status"), writes);
    assert_eq!(updates(&rig, &item).len(), 1);

    // An agent merged main into the branch: mergeable and green ends it.
    serve(&rig, open(json!(true), "m2", green()));
    ingest.poll(false).await.unwrap();
    let u = updates(&rig, &item);
    assert_eq!(u.len(), 1);
    assert!(u[0].closed.is_some());
}

#[tokio::test]
async fn below_format_29_the_status_is_written_without_mergeable_once() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);

    serve(&rig, open(json!(false), "m1", green()));
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    let status = s.items[&item].pr_status.clone().unwrap();
    assert_eq!(status.checks, PrChecks::Green);
    assert_eq!(status.mergeable, None);
    assert!(updates(&rig, &item).is_empty());
    let writes = rig.tracker.count("pr_status");

    // The next poll knows nothing new to write.
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("pr_status"), writes);
}

#[tokio::test]
async fn a_red_on_a_head_green_before_main_moved_is_a_semantic_conflict() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V29 });

    serve(&rig, open(json!(true), "m1", green()));
    ingest.poll(false).await.unwrap();
    // Main moved: GitHub made a new test merge, and the re-run on it failed.
    serve(&rig, open(json!(true), "m2", red()));
    ingest.poll(false).await.unwrap();
    assert_eq!(semantic(&rig), [true]);
    let s = rig.tracker.state();
    assert!(s.items[&item].check_failures[0].semantic_conflict);
}

#[tokio::test]
async fn a_red_on_the_merge_that_was_green_is_no_semantic_conflict() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V29 });

    serve(&rig, open(json!(true), "m1", green()));
    ingest.poll(false).await.unwrap();
    serve(&rig, open(json!(true), "m1", red()));
    ingest.poll(false).await.unwrap();
    assert_eq!(semantic(&rig), [false]);
}

#[tokio::test]
async fn below_format_29_a_semantic_conflict_is_reported_untagged() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V23 });

    serve(&rig, open(json!(true), "m1", green()));
    ingest.poll(false).await.unwrap();
    serve(&rig, open(json!(true), "m2", red()));
    ingest.poll(false).await.unwrap();
    assert_eq!(semantic(&rig), [false]);
    assert_eq!(rig.tracker.state().items[&item].check_failures.len(), 1);
}
