//! A repo whose only required check is a job that fails when any other job of
//! its run fails: the jobs that really failed are what is reported, and what
//! decides whether a request inherited its failure from the default branch.

use kbl_core::work::{FORMAT, MainState};

use super::fix_main::main_at;
use super::*;

/// A job of workflow run `run` that ran from `from` to `to`, in seconds.
fn job(name: &str, conclusion: &str, run: u64, n: u64, [from, to]: [u32; 2]) -> Value {
    json!({
        "name": name,
        "status": "completed",
        "conclusion": conclusion,
        "started_at": format!("2026-12-21T18:00:{from:02}Z"),
        "completed_at": format!("2026-12-21T18:00:{to:02}Z"),
        "html_url": format!("https://github.com/GetFelix/felix/actions/runs/{run}/job/{run}{n}"),
        "output": { "title": format!("{name} says"), "summary": "", "text": null },
    })
}

/// The jobs of a run in which `failed` failed, and with them `gate`, which
/// waits for the rest.
fn gated(run: u64, failed: &[&str]) -> Vec<Value> {
    let mut jobs: Vec<Value> = ["dev stack", "lint", "rust"]
        .iter()
        .zip(1..)
        .map(|(name, n)| {
            let c = if failed.contains(name) {
                "failure"
            } else {
                "success"
            };
            job(name, c, run, n, [1, 10 + n as u32])
        })
        .collect();
    let all = if failed.is_empty() {
        "success"
    } else {
        "failure"
    };
    jobs.push(job("CI ok", all, run, 9, [20, 21]));
    jobs
}

fn log_of(text: &str) -> Res {
    let mut log = status(200, &[("content-type", "text/plain")]);
    log.body = Value::String(text.into());
    log
}

#[tokio::test]
async fn a_requests_own_failure_is_not_mains_because_the_same_gate_failed() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker.person(WorkRecord::FormatRaised { to: FORMAT });
    main_at(&rig, "m1", gated(8, &["dev stack"]));
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.state().mains[0].state, MainState::Red);

    rig.gh
        .on("GET", "/actions/jobs/93/logs", log_of("error: rust"));
    rig.gh.on("GET", "/actions/jobs/99/logs", log_of("exit 1"));
    rig.pr(pull(|_| {}), vec![], gated(9, &["rust"]));
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    let f = &s.items[&item].check_failures[0];
    assert_eq!(f.inherited, None, "{f:?}");
    assert_eq!(f.check, "rust");
}

#[tokio::test]
async fn a_request_that_fails_only_what_main_fails_waits_on_it() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker.person(WorkRecord::FormatRaised { to: FORMAT });
    main_at(&rig, "m1", gated(8, &["dev stack"]));
    ingest.poll(false).await.unwrap();
    rig.pr(pull(|_| {}), vec![], gated(9, &["dev stack"]));
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    let main = s.mains[0].fix.as_ref();
    let f = &s.items[&item].check_failures[0];
    assert_eq!(f.inherited.as_ref(), main, "{f:?}");
    assert_eq!(f.jobs, ["CI ok", "dev stack"]);
}

#[tokio::test]
async fn a_rulesets_required_check_decides_red_and_the_real_job_is_reported() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker.person(WorkRecord::FormatRaised { to: FORMAT });
    rig.gh.on(
        "GET",
        "/rules/branches/main?",
        ok(json!([
            { "type": "deletion" },
            { "type": "required_status_checks", "parameters": {
                "required_status_checks": [{ "context": "CI ok", "integration_id": 15368 }] } },
        ])),
    );
    // A job outside the gate fails after it: the request is green.
    let mut runs = gated(9, &[]);
    runs.push(job("nightly", "failure", 9, 7, [30, 31]));
    rig.pr(pull(|_| {}), vec![], runs);
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    let it = &s.items[&item];
    assert_eq!(it.pr_status.as_ref().unwrap().checks, PrChecks::Green);
    // What passed is evidence, required or not; what failed unrequired is not.
    let checks = &it.evidence.as_ref().unwrap().checks;
    let seen: Vec<_> = checks.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(seen, ["CI ok", "dev stack", "lint", "rust"]);

    rig.gh
        .on("GET", "/actions/jobs/103/logs", log_of("error: rust"));
    rig.gh.on("GET", "/actions/jobs/109/logs", log_of("exit 1"));
    rig.pr(
        pull(|p| p["head"]["sha"] = json!("def456")),
        vec![],
        gated(10, &["rust"]),
    );
    ingest.poll(false).await.unwrap();
    let failed = rig.tracker.records().into_iter().find_map(|r| match r {
        WorkRecord::CheckFailed {
            check, log, jobs, ..
        } => Some((check, log, jobs)),
        _ => None,
    });
    let (check, log, jobs) = failed.unwrap();
    assert_eq!((check.as_str(), log.as_str()), ("rust", "error: rust"));
    assert_eq!(jobs, ["CI ok", "rust"]);
}

#[tokio::test]
async fn a_log_below_format_64_takes_the_failure_without_its_jobs() {
    let rig = rig();
    let (ingest, item) = rig.with_pr().await;
    rig.finish(&item);
    rig.tracker.person(WorkRecord::FormatRaised { to: 63 });
    main_at(&rig, "m1", gated(8, &["dev stack"]));
    rig.pr(pull(|_| {}), vec![], gated(9, &["rust"]));
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    assert_eq!(s.mains[0].check.as_deref(), Some("dev stack"));
    assert!(s.mains[0].jobs.is_empty());
    assert_eq!(s.items[&item].check_failures[0].check, "rust");
}

#[tokio::test]
async fn a_red_main_is_read_until_its_jobs_settle() {
    let rig = rig();
    let ingest = rig.ingest(json!([admit_rule()]));
    rig.list(vec![]);
    rig.tracker.person(WorkRecord::FormatRaised { to: FORMAT });
    let mut runs = gated(8, &["dev stack"]);
    runs[2]["status"] = json!("in_progress");
    runs[2]["conclusion"] = Value::Null;
    runs.truncate(3);
    main_at(&rig, "m1", runs);
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.state().mains[0].jobs, ["dev stack"]);
    main_at(&rig, "m1", gated(8, &["dev stack", "rust"]));
    ingest.poll(false).await.unwrap();
    let s = rig.tracker.state();
    assert_eq!(s.mains[0].jobs, ["CI ok", "dev stack", "rust"]);
    let writes = rig.tracker.count("main_status");
    ingest.poll(false).await.unwrap();
    assert_eq!(rig.tracker.count("main_status"), writes);
}
