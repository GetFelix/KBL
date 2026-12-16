//! Once every counted check on the head commit has a result, ingest records
//! them as `check_evidence`, before the status, once per request, head and
//! set of results.

use kbl_core::work::{CheckResult, FORMAT_V35};

use super::*;

fn run(name: &str, conclusion: Option<&str>) -> Value {
    json!({
        "name": name,
        "status": if conclusion.is_some() { "completed" } else { "in_progress" },
        "conclusion": conclusion,
        "html_url": format!("https://github.com/GetFelix/felix/actions/runs/1/job/{name}"),
    })
}

#[tokio::test]
async fn settled_checks_are_recorded_once_before_the_status() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker
        .person(WorkRecord::FormatRaised { to: FORMAT_V35 });

    // Still running: nothing to record yet.
    rig.pr(
        pull(|_| {}),
        vec![],
        vec![run("unit", Some("success")), run("docs", None)],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("check_evidence"), 0);

    rig.pr(
        pull(|_| {}),
        vec![],
        vec![run("unit", Some("success")), run("docs", Some("skipped"))],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("check_evidence"), 1);
    let kinds = rig.tracker.kinds();
    let at = |k| kinds.iter().rposition(|x| *x == k).unwrap();
    assert!(at("check_evidence") < at("pr_status"), "{kinds:?}");
    let s = rig.tracker.state();
    let e = s.current_evidence(&item).unwrap();
    assert_eq!(e.head, "abc123");
    let seen: Vec<_> = e
        .checks
        .iter()
        .map(|c| (c.name.as_str(), c.result))
        .collect();
    assert_eq!(
        seen,
        [("docs", CheckResult::NotRun), ("unit", CheckResult::Passed)]
    );

    // The same results on the next poll are not offered again.
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("check_evidence"), 1);
    // A push: new results on a new head are.
    rig.pr(
        pull(|v| v["head"]["sha"] = json!("def456")),
        vec![],
        vec![run("unit", Some("failure")), run("docs", Some("skipped"))],
    );
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("check_evidence"), 2);
    let s = rig.tracker.state();
    assert_eq!(s.current_evidence(&item).unwrap().head, "def456");
    assert!(!s.current_evidence(&item).unwrap().green());
}

#[tokio::test]
async fn a_log_below_format_35_still_gets_the_status() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.pr(pull(|_| {}), vec![], vec![run("unit", Some("success"))]);
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("check_evidence"), 0);
    let s = rig.tracker.state();
    assert_eq!(
        s.items[&item].pr_status.as_ref().map(|p| p.checks),
        Some(PrChecks::Green)
    );
}
