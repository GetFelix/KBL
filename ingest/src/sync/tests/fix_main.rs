//! A repo's default branch is recorded as `main_status` when it turns red or
//! green, and a red one opens a single `fix_main` item.

use kbl_core::work::{FORMAT_V28, MainState, WorkKind};

use super::*;

/// The default branch's head is `sha`, with these check runs on it.
pub(super) fn main_at(rig: &Rig, sha: &str, runs: Vec<Value>) {
    rig.gh.on(
        "GET",
        "/repos/GetFelix/felix$",
        ok(json!({ "default_branch": "main" })),
    );
    rig.gh.on(
        "GET",
        "/repos/GetFelix/felix/branches/main$",
        ok(json!({ "commit": { "sha": sha } })),
    );
    rig.gh
        .on("GET", "/branches/main/protection", status(404, &[]));
    rig.gh.on(
        "GET",
        &format!("/commits/{sha}/status?"),
        ok(json!({ "total_count": 0, "statuses": [] })),
    );
    rig.gh.on(
        "GET",
        &format!("/commits/{sha}/check-runs"),
        ok(json!({ "total_count": runs.len(), "check_runs": runs })),
    );
}

fn ci(conclusion: Option<&str>) -> Value {
    json!({
        "name": "ci",
        "status": if conclusion.is_some() { "completed" } else { "in_progress" },
        "conclusion": conclusion,
        "html_url": "https://github.com/GetFelix/felix/actions/runs/8/job/81",
        "output": { "title": "failed", "summary": "workflow does not parse", "text": null },
    })
}

fn mains(rig: &Rig) -> Vec<(String, MainState)> {
    rig.tracker
        .records()
        .into_iter()
        .filter_map(|r| match r {
            WorkRecord::MainStatus { head, state, .. } => Some((head, state)),
            _ => None,
        })
        .collect()
}

fn check_reads(rig: &Rig, sha: &str) -> usize {
    let path = format!("/commits/{sha}/check-runs");
    rig.gh
        .sent()
        .iter()
        .filter(|r| r.url.contains(&path))
        .count()
}

#[tokio::test]
async fn a_red_main_opens_one_fix_naming_the_merge_and_green_closes_it() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V28 });
    let mut log = status(200, &[("content-type", "text/plain")]);
    log.body = Value::String("error: ci.yml does not parse".into());
    rig.gh.on("GET", "/actions/jobs/81/logs", log);

    main_at(&rig, "m1", vec![ci(Some("success"))]);
    ingest.poll(false).await.unwrap();
    assert_eq!(mains(&rig), [("m1".to_owned(), MainState::Green)]);
    // A settled head is not read again.
    ingest.poll(false).await.unwrap();
    assert_eq!(check_reads(&rig, "m1"), 1);

    // The pull request merges and breaks main in the same poll.
    rig.pr(
        pull(|p| {
            p["state"] = json!("closed");
            p["merged"] = json!(true);
        }),
        vec![],
        vec![],
    );
    main_at(&rig, "m2", vec![ci(None)]);
    ingest.poll(false).await.unwrap();
    assert_eq!(mains(&rig).len(), 1, "pending writes nothing");
    main_at(&rig, "m2", vec![ci(Some("failure"))]);
    ingest.poll(false).await.unwrap();
    // A later red head is the same red.
    main_at(&rig, "m3", vec![ci(Some("failure"))]);
    ingest.poll(false).await.unwrap();
    assert_eq!(
        mains(&rig),
        [
            ("m1".to_owned(), MainState::Green),
            ("m2".to_owned(), MainState::Red)
        ]
    );
    let s = rig.tracker.state();
    let fixes: Vec<_> = s
        .items
        .values()
        .filter(|i| i.work == WorkKind::FixMain)
        .collect();
    assert_eq!(fixes.len(), 1);
    let failure = fixes[0].fix_main.as_ref().unwrap();
    assert_eq!(failure.suspects, std::slice::from_ref(&item));
    assert_eq!(failure.check, "ci");
    let logged = rig.tracker.records().into_iter().find_map(|r| match r {
        WorkRecord::MainStatus { log: Some(l), .. } => Some(l),
        _ => None,
    });
    assert_eq!(logged.as_deref(), Some("error: ci.yml does not parse"));
    let fix = fixes[0].id.clone();

    main_at(&rig, "m4", vec![ci(Some("success"))]);
    ingest.poll(false).await.unwrap();
    assert_eq!(mains(&rig).len(), 3);
    assert_eq!(
        rig.tracker.state().items[&fix].closed,
        Some(kbl_core::work_fold::Closure::Completed)
    );
}

#[tokio::test]
async fn a_red_before_the_format_raise_is_written_again_after_it() {
    let rig = rig();
    let ingest = rig.ingest(json!([admit_rule()]));
    rig.list(vec![]);
    main_at(&rig, "m1", vec![ci(Some("failure"))]);
    ingest.poll(false).await.unwrap();
    assert!(mains(&rig).is_empty());
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V28 });
    ingest.poll(false).await.unwrap();
    assert_eq!(mains(&rig), [("m1".to_owned(), MainState::Red)]);
}
