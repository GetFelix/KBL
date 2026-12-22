use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::*;
use crate::testing::{Script, fixture, issue, ok, status};

const REPOS: &[&str] = &["GetFelix/felix"];

fn github(gh: &Script) -> Github<Script> {
    Github::new("https://api.github.com", gh.clone(), vec![])
}

fn repos() -> Vec<String> {
    REPOS.iter().map(|s| (*s).to_owned()).collect()
}

fn none() -> BTreeMap<String, Cursor> {
    BTreeMap::new()
}

/// The cursor of the one repo in `REPOS`.
fn cur(c: &Changes) -> &Cursor {
    &c.cursors["GetFelix/felix"]
}

fn at_repo(c: Cursor) -> BTreeMap<String, Cursor> {
    BTreeMap::from([("GetFelix/felix".to_owned(), c)])
}

fn with(mut res: Res, headers: &[(&str, &str)]) -> Res {
    for (k, v) in headers {
        res.headers.insert((*k).to_owned(), (*v).to_owned());
    }
    res
}

#[tokio::test]
async fn a_listing_maps_fields_and_leaves_out_pull_requests() {
    let gh = Script::default();
    let mut pr = issue(900, |_| {});
    pr["pull_request"] = json!({ "url": "x" });
    let mut closed = issue(813, |v| {
        v["state"] = json!("closed");
        v["state_reason"] = json!("not_planned");
        v["milestone"] = json!({ "title": "0.8" });
        v["assignees"] = json!([{ "login": "carol" }]);
    });
    closed["updated_at"] = json!("2026-11-10T12:00:00Z");
    gh.on(
        "GET",
        "/issues?",
        ok(json!([issue(812, |_| {}), pr, closed])),
    );
    let changes = github(&gh).changed(&repos(), &none()).await.unwrap();
    assert_eq!(changes.issues.len(), 2);
    let a = &changes.issues[0];
    assert_eq!(a.id.to_string(), "GetFelix/felix#812");
    assert_eq!(a.labels, ["agent-ok", "p1"]);
    assert_eq!(
        (a.kind.as_deref(), a.author.as_str()),
        (Some("Bug"), "alice")
    );
    let b = &changes.issues[1];
    assert_eq!(b.closed, Some(Closed::Dropped));
    assert_eq!(b.milestone.as_deref(), Some("0.8"));
    assert_eq!(b.assignees, ["carol"]);
    // The cursor sits at the newest update, and the first poll asks for open issues only.
    assert_eq!(
        cur(&changes).issues_since.as_deref(),
        Some("2026-11-10T12:00:00Z")
    );
    assert!(gh.sent()[0].url.contains("state=open"));
}

#[tokio::test]
async fn closed_reasons_map_to_done_or_dropped() {
    let read = |reason: Value| {
        let mut v = issue(1, |_| {});
        v["state"] = json!("closed");
        v["state_reason"] = reason;
        parse_issue("GetFelix/felix", &v).unwrap().closed
    };
    assert_eq!(read(json!("completed")), Some(Closed::Completed));
    assert_eq!(read(json!("not_planned")), Some(Closed::Dropped));
    assert_eq!(read(json!("duplicate")), Some(Closed::Dropped));
    // A reason this version does not know stops dependents instead of freeing them.
    assert_eq!(read(json!("something_new")), Some(Closed::Dropped));
    // No reason is an issue closed before GitHub kept one.
    assert_eq!(read(Value::Null), Some(Closed::Completed));
}

#[tokio::test]
async fn pages_are_followed_and_a_cut_listing_resumes_where_it_stopped() {
    let gh = Script::default();
    let next = "<https://api.github.com/repos/GetFelix/felix/issues?page=2>; rel=\"next\", <https://api.github.com/x?page=9>; rel=\"last\"";
    gh.on(
        "GET",
        "/issues?state",
        with(ok(json!([issue(1, |_| {})])), &[("link", next)]),
    );
    let mut second = issue(2, |_| {});
    second["updated_at"] = json!("2026-11-10T11:00:00Z");
    gh.on("GET", "page=2", ok(json!([second])));
    let changes = github(&gh).changed(&repos(), &none()).await.unwrap();
    assert_eq!(changes.issues.len(), 2);
    assert_eq!(
        cur(&changes).issues_since.as_deref(),
        Some("2026-11-10T11:00:00Z")
    );
    // A multi-page answer is never cached by its first page.
    assert!(cur(&changes).etags.is_empty());
}

#[tokio::test]
async fn a_truncated_listing_of_only_pull_requests_still_moves_the_cursor() {
    let gh = Script::default();
    let next = "<https://api.github.com/repos/GetFelix/felix/issues?page=2>; rel=\"next\"";
    let mut pr = issue(900, |_| {});
    pr["pull_request"] = json!({ "url": "x" });
    pr["updated_at"] = json!("2026-11-10T09:00:00Z");
    gh.on(
        "GET",
        "/issues?state",
        with(ok(json!([pr.clone()])), &[("link", next)]),
    );
    pr["updated_at"] = json!("2026-11-10T10:00:00Z");
    gh.on("GET", "page=2", with(ok(json!([pr])), &[("link", next)]));
    let before = Cursor {
        issues_since: Some("2026-11-01T00:00:00Z".into()),
        ..Cursor::default()
    };
    let changes = github(&gh)
        .changed(&repos(), &at_repo(before.clone()))
        .await
        .unwrap();
    assert!(changes.issues.is_empty());
    assert_eq!(
        cur(&changes).issues_since.as_deref(),
        Some("2026-11-10T10:00:00Z")
    );
}

#[tokio::test]
async fn a_missing_repo_or_a_malformed_item_does_not_stop_the_other_repos() {
    let gh = Script::default();
    gh.on("GET", "/repos/Gone/repo/issues?", status(404, &[]));
    let mut bad = issue(5, |_| {});
    bad.as_object_mut().unwrap().remove("number");
    gh.on(
        "GET",
        "/repos/GetFelix/felix/issues?",
        ok(json!([bad, issue(6, |_| {})])),
    );
    let repos = vec!["Gone/repo".to_owned(), "GetFelix/felix".to_owned()];
    let changes = github(&gh).changed(&repos, &none()).await.unwrap();
    assert_eq!(changes.issues.len(), 1);
    assert_eq!(changes.issues[0].id.number, 6);
    // The missing repo is reported and has no cursor; the other repo's moved.
    assert_eq!(changes.denied.get("Gone/repo"), Some(&404));
    assert!(!changes.cursors.contains_key("Gone/repo"));
    assert!(changes.cursors.contains_key("GetFelix/felix"));
}

#[tokio::test]
async fn an_unchanged_listing_is_asked_with_its_etag_and_costs_nothing() {
    let gh = Script::default();
    gh.on("GET", "/issues/comments?", ok(json!([])));
    gh.on(
        "GET",
        "/issues?",
        with(ok(json!([issue(812, |_| {})])), &[("etag", "\"v1\"")]),
    );
    let g = github(&gh);
    let first = g.changed(&repos(), &none()).await.unwrap();
    // Later polls name `since`, so they have their own validator.
    let second = g.changed(&repos(), &first.cursors).await.unwrap();
    gh.on(
        "GET",
        "/issues?",
        with(ok(json!([issue(812, |_| {})])), &[("etag", "\"v2\"")]),
    );
    let second = g.changed(&repos(), &second.cursors).await.unwrap();
    assert_eq!(cur(&second).etags.values().collect::<Vec<_>>(), ["\"v2\""]);
    gh.on("GET", "/issues?", status(304, &[]));
    let third = g.changed(&repos(), &second.cursors).await.unwrap();
    assert!(third.issues.is_empty());
    let last = gh
        .sent()
        .into_iter()
        .rfind(|r| r.url.contains("/issues?"))
        .unwrap();
    assert_eq!(last.if_none_match.as_deref(), Some("\"v2\""));
    // Nothing changed, so the cursor stays.
    assert_eq!(third.cursors, second.cursors);
}

#[tokio::test]
async fn a_spent_rate_limit_stops_calls_until_it_resets() {
    let gh = Script::default();
    let reset = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 120;
    gh.on(
        "GET",
        "/issues?",
        with(
            status(403, &[]),
            &[
                ("x-ratelimit-remaining", "0"),
                ("x-ratelimit-reset", &reset.to_string()),
            ],
        ),
    );
    let g = github(&gh);
    let err = g.changed(&repos(), &none()).await.unwrap_err();
    let SourceError::RateLimited { wait } = err else {
        panic!("{err}")
    };
    assert!((100..=121).contains(&wait.as_secs()));
    let sent = gh.sent().len();
    // The next call fails without spending a request.
    assert!(matches!(
        g.fetch(&IssueRef::new("GetFelix/felix", 1)).await,
        Err(SourceError::RateLimited { .. })
    ));
    assert_eq!(gh.sent().len(), sent);
}

#[tokio::test]
async fn retry_after_is_honoured() {
    let gh = Script::default();
    gh.on(
        "GET",
        "/issues/1",
        with(status(429, &[]), &[("retry-after", "30")]),
    );
    let err = github(&gh)
        .fetch(&IssueRef::new("GetFelix/felix", 1))
        .await
        .unwrap_err();
    assert!(matches!(err, SourceError::RateLimited { wait } if wait.as_secs() == 30));
}

#[tokio::test]
async fn fetch_follows_a_transfer_and_reads_a_missing_issue_as_gone() {
    let gh = Script::default();
    gh.on(
        "GET",
        "/issues/812",
        status(
            301,
            &[(
                "location",
                "https://api.github.com/repos/GetFelix/felix2/issues/5",
            )],
        ),
    );
    gh.on("GET", "/issues/813", status(404, &[]));
    let mut pr = issue(814, |_| {});
    pr["pull_request"] = json!({});
    gh.on("GET", "/issues/814", ok(pr));
    let g = github(&gh);
    let r = |n| IssueRef::new("GetFelix/felix", n);
    assert_eq!(
        g.fetch(&r(812)).await.unwrap(),
        Fetched::Moved(IssueRef::new("GetFelix/felix2", 5))
    );
    assert_eq!(g.fetch(&r(813)).await.unwrap(), Fetched::Gone);
    assert_eq!(g.fetch(&r(814)).await.unwrap(), Fetched::Gone);
}

#[tokio::test]
async fn a_pull_request_that_is_merged_or_closed_is_left_alone() {
    let gh = Script::default();
    let mut pull = fixture("pull");
    pull["state"] = json!("closed");
    gh.on("GET", "/pulls/2210", ok(pull));
    github(&gh)
        .write_back(&WriteBack::DraftPullRequest {
            mark: "<!-- kbl:t -->".into(),
            pr: IssueRef::new("GetFelix/felix", 2210),
            note: "x".into(),
        })
        .await
        .unwrap();
    assert!(gh.writes().is_empty());
}

#[test]
fn link_headers_and_redirect_paths_parse() {
    assert_eq!(
        next_link("<https://a/b?page=3>; rel=\"next\", <https://a/b?page=9>; rel=\"last\""),
        Some("https://a/b?page=3".into())
    );
    assert_eq!(next_link("<https://a/b?page=1>; rel=\"prev\""), None);
    assert_eq!(
        issue_path("https://api.github.com/repos/o/r/issues/7"),
        Some(IssueRef::new("o/r", 7))
    );
    assert_eq!(issue_path("https://api.github.com/repos/o/r/pulls/7"), None);
}

#[tokio::test]
async fn a_repo_that_answers_404_stalls_only_itself() {
    let gh = Script::default();
    gh.on(
        "GET",
        "/repos/A/a/issues?",
        ok(json!([
            issue(1, |i| i["updated_at"] = json!("2026-11-10T12:00:00Z"))
        ])),
    );
    gh.on("GET", "/repos/B/b/issues?", status(404, &[]));
    gh.on("GET", "/issues/comments?", ok(json!([])));
    let repos = vec!["A/a".to_owned(), "B/b".to_owned()];
    let before = Cursor {
        issues_since: Some("2026-11-01T00:00:00Z".into()),
        ..Cursor::default()
    };
    let both = BTreeMap::from([
        ("A/a".to_owned(), before.clone()),
        ("B/b".to_owned(), before.clone()),
    ]);
    let g = github(&gh);
    let first = g.changed(&repos, &both).await.unwrap();
    assert_eq!(first.issues.len(), 1);
    // A moved on; B answered 404, so it is reported and its cursor is not returned to move.
    assert_eq!(
        first.cursors["A/a"].issues_since.as_deref(),
        Some("2026-11-10T12:00:00Z")
    );
    assert_eq!(first.denied, BTreeMap::from([("B/b".to_owned(), 404)]));
    assert!(!first.cursors.contains_key("B/b"));

    // Once B is readable it resumes from its own old cursor, not from A's.
    gh.on(
        "GET",
        "/repos/B/b/issues?",
        ok(json!([
            issue(2, |i| i["updated_at"] = json!("2026-11-05T00:00:00Z"))
        ])),
    );
    let mut saved = both;
    saved.extend(first.cursors);
    let second = g.changed(&repos, &saved).await.unwrap();
    assert!(second.issues.iter().any(|i| i.id.repo == "B/b"));
    assert!(second.denied.is_empty());
    assert_eq!(
        second.cursors["B/b"].issues_since.as_deref(),
        Some("2026-11-05T00:00:00Z")
    );
    let b_url = gh
        .sent()
        .into_iter()
        .rfind(|r| r.url.contains("/repos/B/b/issues?"))
        .unwrap()
        .url;
    assert!(b_url.contains("since=2026-11-01T00:00:00Z"), "{b_url}");
}

#[tokio::test]
async fn a_pull_request_by_someone_else_is_left_alone() {
    let gh = Script::default();
    let mut pull = fixture("pull");
    pull["user"]["login"] = json!("mallory");
    gh.on("GET", "/pulls/2210", ok(pull));
    let g = Github::new(
        "https://api.github.com",
        gh.clone(),
        vec!["KBL[bot]".into()],
    );
    g.write_back(&WriteBack::DraftPullRequest {
        mark: "<!-- kbl:t -->".into(),
        pr: IssueRef::new("GetFelix/felix", 2210),
        note: "x".into(),
    })
    .await
    .unwrap();
    assert!(gh.writes().is_empty());
}

fn runs(list: &[(&str, &str)]) -> Value {
    let list: Vec<Value> = list
        .iter()
        .map(|(n, c)| json!({ "name": n, "conclusion": c, "html_url": format!("u/{n}") }))
        .collect();
    json!({ "total_count": list.len(), "check_runs": list })
}

fn nostatus() -> Value {
    json!({ "statuses": [] })
}

/// The state and the failing check alone, which most tests read.
fn check_state(
    runs: Option<&Value>,
    statuses: Option<&Value>,
    own: &[String],
    required: Option<&Vec<String>>,
) -> (PrChecks, Option<FailedCheck>) {
    let read = super::check_state(runs, statuses, own, required);
    (read.checks, read.failing)
}

fn req(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_owned()).collect()
}

#[test]
fn a_required_check_with_no_result_yet_is_pending_not_green() {
    let r = req(&["unit", "lint"]);
    let (checks, failing) = check_state(
        Some(&runs(&[("unit", "success")])),
        Some(&nostatus()),
        &[],
        Some(&r),
    );
    assert_eq!((checks, failing), (PrChecks::Pending, None));
    let (checks, _) = check_state(
        Some(&runs(&[("unit", "success"), ("lint", "success")])),
        Some(&nostatus()),
        &[],
        Some(&r),
    );
    assert_eq!(checks, PrChecks::Green);
}

#[test]
fn an_empty_required_list_means_unknown_and_every_check_counts() {
    let none: Vec<String> = vec![];
    let (checks, failing) = check_state(
        Some(&runs(&[("nightly", "failure")])),
        Some(&nostatus()),
        &[],
        Some(&none),
    );
    assert_eq!(checks, PrChecks::Red);
    assert_eq!(failing.unwrap().name, "nightly");
    let (checks, _) = check_state(
        Some(&runs(&[("unit", "success")])),
        Some(&nostatus()),
        &[],
        Some(&none),
    );
    assert_eq!(checks, PrChecks::Green);
}

#[test]
fn a_required_context_can_be_a_commit_status() {
    let r = req(&["unit", "ci/legacy"]);
    let statuses = |state: &str| json!({ "statuses": [{ "context": "ci/legacy", "state": state, "target_url": "u/legacy" }] });
    let ok = runs(&[("unit", "success")]);
    let (checks, _) = check_state(Some(&ok), Some(&statuses("success")), &[], Some(&r));
    assert_eq!(checks, PrChecks::Green);
    let (checks, failing) = check_state(Some(&ok), Some(&statuses("failure")), &[], Some(&r));
    assert_eq!(checks, PrChecks::Red);
    assert_eq!(failing.unwrap().url, "u/legacy");
    let (checks, _) = check_state(Some(&ok), Some(&statuses("pending")), &[], Some(&r));
    assert_eq!(checks, PrChecks::Pending);
    // Without a status for it, the required context is still outstanding.
    let (checks, _) = check_state(Some(&ok), Some(&nostatus()), &[], Some(&r));
    assert_eq!(checks, PrChecks::Pending);
}

#[test]
fn evidence_keeps_revert_checks_no_protection_rule_can_list() {
    use kbl_core::work::CheckResult;
    let r = req(&["unit"]);
    let settled = runs(&[
        ("unit", "success"),
        ("kbl-revert: reads_are_fresh", "success"),
        ("nightly", "failure"),
    ]);
    let got = check_evidence(Some(&settled), Some(&nostatus()), &[], Some(&r)).unwrap();
    let seen: Vec<_> = got.iter().map(|c| (c.name.as_str(), c.result)).collect();
    assert_eq!(
        seen,
        [
            ("kbl-revert: reads_are_fresh", CheckResult::Passed),
            ("unit", CheckResult::Passed),
        ]
    );
    // One still running holds the evidence back.
    let mut running = settled.clone();
    running["check_runs"][1]["conclusion"] = Value::Null;
    assert_eq!(
        check_evidence(Some(&running), Some(&nostatus()), &[], Some(&r)),
        None
    );
}

#[test]
fn evidence_is_each_counted_check_once_all_have_a_result() {
    use kbl_core::work::CheckResult;
    let r = req(&["unit", "lint", "docs"]);
    // One still running: no evidence yet.
    let running = runs(&[("unit", "success"), ("lint", "failure")]);
    assert_eq!(
        check_evidence(Some(&running), Some(&nostatus()), &[], Some(&r)),
        None
    );
    // All settled: sorted by name, a skipped check is not run, never a pass,
    // and a check outside the required list is left out.
    let settled = runs(&[
        ("unit", "success"),
        ("lint", "failure"),
        ("docs", "skipped"),
        ("nightly", "failure"),
    ]);
    let got = check_evidence(Some(&settled), Some(&nostatus()), &[], Some(&r)).unwrap();
    let seen: Vec<_> = got.iter().map(|c| (c.name.as_str(), c.result)).collect();
    assert_eq!(
        seen,
        [
            ("docs", CheckResult::NotRun),
            ("lint", CheckResult::Failed),
            ("unit", CheckResult::Passed),
        ]
    );
    assert_eq!(got[2].url, "u/unit");
    // Our own App's run says nothing about the code and is left out.
    let mut own = runs(&[("unit", "success")]);
    own["check_runs"][0]["app"] = json!({ "slug": "kbl" });
    assert_eq!(
        check_evidence(Some(&own), Some(&nostatus()), &["kbl[bot]".into()], None),
        None
    );
    // A listing longer than what was read cannot be the whole evidence.
    let mut cut = runs(&[("unit", "success")]);
    cut["total_count"] = json!(2);
    assert_eq!(
        check_evidence(Some(&cut), Some(&nostatus()), &[], None),
        None
    );
    // A commit status counts like a check run.
    let st = json!({ "statuses": [{ "context": "ci/legacy", "state": "success", "target_url": "u/legacy" }] });
    let got = check_evidence(Some(&runs(&[])), Some(&st), &[], None).unwrap();
    assert_eq!(
        (got[0].name.as_str(), got[0].result),
        ("ci/legacy", CheckResult::Passed)
    );
}

#[test]
fn github_times_parse_to_epoch_milliseconds() {
    assert_eq!(parse_utc_ms("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        parse_utc_ms("2027-01-15T08:00:00Z"),
        Some(1_800_000_000_000)
    );
    assert_eq!(
        parse_utc_ms("2024-02-29T12:30:01Z"),
        Some(1_709_209_801_000)
    );
    assert_eq!(parse_utc_ms("2027-13-15T08:00:00Z"), None);
    assert_eq!(parse_utc_ms("yesterday"), None);
}

#[test]
fn a_status_written_by_our_own_credential_is_ignored() {
    let ok = runs(&[("unit", "success")]);
    let forged = json!({ "statuses": [
        { "context": "ci/legacy", "state": "success", "target_url": "u", "creator": { "login": "KBL[bot]" } },
    ] });
    let own = ["kbl[bot]".to_owned()];
    // Required, and only satisfied by our own forged status: still outstanding.
    let r = req(&["unit", "ci/legacy"]);
    let (checks, _) = check_state(Some(&ok), Some(&forged), &own, Some(&r));
    assert_eq!(checks, PrChecks::Pending);
    // A forged green cannot hide nothing, and a real one by another login counts.
    let real = json!({ "statuses": [
        { "context": "ci/legacy", "state": "success", "target_url": "u", "creator": { "login": "ci-bot" } },
    ] });
    let (checks, _) = check_state(Some(&ok), Some(&real), &own, Some(&r));
    assert_eq!(checks, PrChecks::Green);
}

#[test]
fn a_failed_listing_is_unknown_and_never_green_or_no_checks() {
    let red = json!({ "statuses": [
        { "context": "ci/x", "state": "failure", "target_url": "u/x", "creator": { "login": "ci" } },
    ] });
    // Check runs unavailable: no statuses means pending, not "no checks".
    let (checks, _) = check_state(None, Some(&nostatus()), &[], None);
    assert_eq!(checks, PrChecks::Pending);
    // A red status is kept.
    let (checks, failing) = check_state(None, Some(&red), &[], None);
    assert_eq!(
        (checks, failing.map(|f| f.name)),
        (PrChecks::Red, Some("ci/x".into()))
    );
    // Statuses unavailable beside green runs is unknown too.
    let (checks, _) = check_state(Some(&runs(&[("unit", "success")])), None, &[], None);
    assert_eq!(checks, PrChecks::Pending);
    // Fewer statuses than GitHub counts.
    let short = json!({ "statuses": [], "incomplete": true });
    let (checks, _) = check_state(Some(&runs(&[("unit", "success")])), Some(&short), &[], None);
    assert_eq!(checks, PrChecks::Pending);
}

#[tokio::test]
async fn commit_statuses_are_paged_so_none_are_lost_past_a_hundred() {
    let gh = Script::default();
    let page = |from: usize, n: usize| -> Value {
        let list: Vec<Value> = (from..from + n)
            .map(|i| json!({ "context": format!("c{i}"), "state": "success", "creator": { "login": "ci" } }))
            .collect();
        json!({ "total_count": 130, "statuses": list })
    };
    gh.on("GET", "page=1", ok(page(0, 100)));
    gh.on("GET", "page=2", ok(page(100, 30)));
    let got = github(&gh)
        .commit_statuses("GetFelix/felix", "abc")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got["statuses"].as_array().unwrap().len(), 130);
    assert_eq!(got["incomplete"], false);
    // A page that comes back short leaves it marked incomplete.
    gh.on(
        "GET",
        "page=2",
        ok(json!({ "total_count": 130, "statuses": [] })),
    );
    let got = github(&gh)
        .commit_statuses("GetFelix/felix", "abc")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got["incomplete"], true);
    gh.on("GET", "page=1", status(500, &[]));
    assert!(
        github(&gh)
            .commit_statuses("GetFelix/felix", "abc")
            .await
            .is_err()
    );
}

#[test]
fn a_check_run_by_our_own_app_does_not_count() {
    let r = req(&["unit"]);
    let run = |app: &str| {
        json!({ "total_count": 1, "check_runs": [{
            "name": "unit", "conclusion": "success", "html_url": "u/unit", "app": { "slug": app }
        }] })
    };
    let own = req(&["KBL[bot]"]);
    // An agent with the App's token could post the required check as passed.
    let (checks, _) = check_state(Some(&run("kbl")), Some(&nostatus()), &own, Some(&r));
    assert_eq!(checks, PrChecks::Pending);
    let (checks, _) = check_state(
        Some(&run("github-actions")),
        Some(&nostatus()),
        &own,
        Some(&r),
    );
    assert_eq!(checks, PrChecks::Green);
}

#[tokio::test]
async fn releases_skip_drafts_prereleases_and_odd_tags_and_come_oldest_first() {
    let gh = Script::default();
    let rel = |tag: &str, at: &str, draft: bool, pre: bool| json!({ "tag_name": tag, "published_at": at, "draft": draft, "prerelease": pre });
    gh.on(
        "GET",
        "/repos/GetFelix/felix/releases?",
        ok(json!([
            rel("v2", "2027-01-15T12:00:00Z", false, false),
            rel("v3-draft", "2027-01-15T13:00:00Z", true, false),
            rel("v3-rc", "2027-01-15T13:00:00Z", false, true),
            rel("a b?x", "2027-01-15T11:00:00Z", false, false),
            rel("v1", "2027-01-15T10:00:00Z", false, false),
        ])),
    );
    let got = github(&gh).releases("GetFelix/felix", 0).await.unwrap();
    let tags: Vec<_> = got.list.iter().map(|r| r.tag.as_str()).collect();
    assert_eq!(tags, ["v1", "v2"]);
    assert!(got.whole && got.covers(0));
}

#[tokio::test]
async fn a_tag_contains_a_commit_only_when_the_compare_is_ahead_or_identical() {
    let gh = Script::default();
    gh.on("GET", "/compare/aaa...v1", ok(json!({ "status": "ahead" })));
    gh.on(
        "GET",
        "/compare/aaa...v2",
        ok(json!({ "status": "identical" })),
    );
    gh.on(
        "GET",
        "/compare/aaa...v3",
        ok(json!({ "status": "behind" })),
    );
    let g = github(&gh);
    assert!(g.contains("GetFelix/felix", "v1", "aaa").await.unwrap());
    assert!(g.contains("GetFelix/felix", "v2", "aaa").await.unwrap());
    assert!(!g.contains("GetFelix/felix", "v3", "aaa").await.unwrap());
    assert!(!g.contains("GetFelix/felix", "v4", "aaa").await.unwrap());
    assert!(!g.contains("GetFelix/felix", "../x?y", "aaa").await.unwrap());
}

#[tokio::test]
async fn releases_page_back_to_the_merge_and_no_further_than_five_pages() {
    let rel = |n: u64| {
        let at = format!(
            "2027-01-{:02}T{:02}:{:02}:00Z",
            10 + n / 600,
            n / 60 % 10 + 10,
            n % 60
        );
        json!({ "tag_name": format!("v{n}"), "published_at": at, "draft": false, "prerelease": false })
    };
    let page = |from: u64| Value::Array((0..100).map(|i| rel(9_000 - from - i)).collect());
    let gh = Script::default();
    for n in 1..=6u64 {
        gh.on(
            "GET",
            &format!("/releases?per_page=100&page={n}"),
            ok(page((n - 1) * 100)),
        );
    }
    let g = github(&gh);
    let pages = |gh: &Script| {
        gh.sent()
            .iter()
            .filter(|r| r.url.contains("/releases?"))
            .count()
    };
    // Everything is newer than the merge: five pages, then it stops, and a
    // merge older than every page read is not covered.
    let all = g.releases("GetFelix/felix", 0).await.unwrap();
    assert_eq!(pages(&gh), 5);
    assert_eq!(all.list.len(), 500);
    assert!(
        all.list
            .windows(2)
            .all(|w| w[0].published_ms <= w[1].published_ms)
    );
    let oldest = all.list[0].published_ms;
    assert!(!all.whole);
    assert!(!all.covers(oldest) && !all.covers(0));
    assert!(all.covers(oldest + 1));
    // A release older than the merge on page 2: one more page, then it stops.
    let since = all.list[350].published_ms;
    let some = g.releases("GetFelix/felix", since).await.unwrap();
    assert_eq!(pages(&gh), 8);
    assert_eq!(some.list.len(), 150);
    assert!(some.list.iter().all(|r| r.published_ms >= since));
    assert!(some.covers(since));
    // First seen on the last page: the cap still holds.
    let since = all.list[50].published_ms;
    let last = g.releases("GetFelix/felix", since).await.unwrap();
    assert_eq!(pages(&gh), 13);
    assert_eq!(last.list.len(), 450);
    assert!(last.covers(since));
    // A short page is the end of the list.
    gh.on("GET", "/releases?per_page=100&page=2", ok(json!([rel(1)])));
    let short = g.releases("GetFelix/felix", 0).await.unwrap();
    assert_eq!(pages(&gh), 15);
    assert!(short.whole && short.covers(0));
}

#[tokio::test]
async fn a_draft_note_whose_post_may_have_landed_is_not_posted_again() {
    let gh = Script::default();
    let mut pull = fixture("pull");
    pull["draft"] = json!(true);
    gh.on("GET", "/pulls/2210", ok(pull));
    let g = Github::new(
        "https://api.github.com",
        gh.clone(),
        vec!["kbl[bot]".into()],
    );
    let draft = WriteBack::DraftPullRequest {
        mark: "<!-- kbl:GetFelix/felix#9:draft:GetFelix/felix#2210 -->".into(),
        pr: IssueRef::new("GetFelix/felix", 2210),
        note: "x".into(),
    };
    gh.on("GET", "/issues/2210/comments", ok(json!([])));
    gh.on("POST", "/issues/2210/comments", status(201, &[]));
    g.write_back(&draft).await.unwrap();
    let posted = gh.sent().into_iter().rfind(|r| r.method == "POST").unwrap();
    assert_eq!(
        posted.body.unwrap()["body"],
        "x\n\n<!-- kbl:GetFelix/felix#9:draft:GetFelix/felix#2210 -->"
    );
    // The first post was cut short but landed: the retry finds its mark.
    let landed = json!([{
        "id": 1,
        "issue_url": "https://api.github.com/repos/GetFelix/felix/issues/2210",
        "user": { "login": "kbl[bot]" },
        "body": "x\n\n<!-- kbl:GetFelix/felix#9:draft:GetFelix/felix#2210 -->",
    }]);
    gh.on("GET", "/issues/2210/comments", ok(landed));
    g.write_back(&draft).await.unwrap();
    assert_eq!(gh.writes().len(), 1, "{:?}", gh.writes());
}

#[test]
fn only_an_actions_job_link_of_the_repo_names_a_run_to_re_run() {
    let url = |p: &str| format!("https://github.com/GetFelix/felix/{p}");
    assert_eq!(
        actions_run("GetFelix/felix", &url("actions/runs/700/job/71")),
        Some(700)
    );
    assert_eq!(
        actions_run("getfelix/FELIX", &url("actions/runs/700/job/71?pr=2")),
        Some(700)
    );
    // A run page without a job, a status link, another repo's run, junk ids.
    assert_eq!(
        actions_run("GetFelix/felix", &url("actions/runs/700")),
        None
    );
    assert_eq!(
        actions_run("GetFelix/felix", "https://ci.example/build/7"),
        None
    );
    assert_eq!(
        actions_run(
            "GetFelix/felix",
            "https://github.com/Other/repo/actions/runs/700/job/71"
        ),
        None
    );
    assert_eq!(
        actions_run("GetFelix/felix", &url("actions/runs/7x/job/71")),
        None
    );
    assert_eq!(
        actions_run("GetFelix/felix", &url("actions/runs/700/job/")),
        None
    );
}

#[test]
fn the_failing_output_is_the_failed_checks_own_text() {
    let runs = json!({ "check_runs": [
        { "name": "unit", "conclusion": "success", "html_url": "u/unit",
          "output": { "title": "ok", "summary": "fine", "text": null } },
        { "name": "lint", "conclusion": "failure", "html_url": "u/lint",
          "output": { "title": "Lint failed", "summary": "timed out", "text": "line 4" } },
    ] });
    let f = FailedCheck {
        name: "lint".into(),
        url: "u/lint".into(),
    };
    let out = failing_output(Some(&runs), None, &f);
    assert!(out.contains("Lint failed") && out.contains("timed out") && out.contains("line 4"));
    assert!(!out.contains("fine"));

    let statuses = json!({ "statuses": [
        { "context": "lint", "target_url": "u/lint", "description": "queue timed out" },
    ] });
    assert_eq!(failing_output(None, Some(&statuses), &f), "queue timed out");
    assert_eq!(failing_output(None, None, &f), "");
}

fn thread_comment(id: u64, issue: u64, body: &str, rockets: u64) -> Value {
    let mut c = fixture("comment");
    c["id"] = json!(id);
    c["issue_url"] = json!(format!(
        "https://api.github.com/repos/GetFelix/felix/issues/{issue}"
    ));
    c["html_url"] = json!(format!(
        "https://github.com/GetFelix/felix/issues/{issue}#issuecomment-{id}"
    ));
    c["body"] = json!(body);
    c["reactions"] = json!({ "rocket": rockets, "+1": 3 });
    c
}

/// After the fixture comment's last edit.
const LATER: &str = "2026-11-10T12:00:00Z";

fn reactors(logins: &[&str]) -> Res {
    ok(Value::Array(
        logins
            .iter()
            .map(|l| json!({ "content": "rocket", "created_at": LATER, "user": { "login": l } }))
            .collect(),
    ))
}

fn can(level: &str) -> Res {
    ok(json!({ "permission": level }))
}

const THREAD: &str = "/repos/GetFelix/felix/issues/9/comments?";

#[tokio::test]
async fn a_comment_counts_as_marked_only_when_someone_with_write_access_reacted() {
    let gh = Script::default();
    gh.on(
        "GET",
        THREAD,
        ok(json!([
            thread_comment(1, 9, "no reaction", 0),
            thread_comment(2, 9, "read-only reactor", 1),
            thread_comment(3, 9, "writer", 1),
            thread_comment(4, 9, "second reactor writes", 2),
        ])),
    );
    gh.on("GET", "/comments/2/reactions", reactors(&["rae"]));
    gh.on("GET", "/comments/3/reactions", reactors(&["ana"]));
    gh.on("GET", "/comments/4/reactions", reactors(&["rae", "bo"]));
    gh.on("GET", "/collaborators/rae/permission", can("read"));
    gh.on("GET", "/collaborators/ana/permission", can("admin"));
    gh.on("GET", "/collaborators/bo/permission", can("write"));
    let thread = github(&gh)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &BTreeSet::new(), 40)
        .await
        .unwrap();
    assert_eq!(thread.comments.len(), 4);
    let marked: Vec<_> = thread
        .marked
        .iter()
        .map(|(id, m)| (*id, m.by.as_str()))
        .collect();
    assert_eq!(marked, [(3, "ana"), (4, "bo")]);
    assert!(thread.marked[&3].url.ends_with("#issuecomment-3"));
    assert!(!thread.cut);
    // Only the marker reaction is read, and comments with none cost no request.
    assert!(
        gh.sent()
            .iter()
            .all(|r| !r.url.contains("/comments/1/reactions"))
    );
    assert!(
        gh.sent()
            .iter()
            .filter(|r| r.url.contains("/reactions"))
            .all(|r| r.url.contains("content=rocket"))
    );
}

#[tokio::test]
async fn an_unclear_permission_answer_is_not_write_access() {
    let gh = Script::default();
    gh.on(
        "GET",
        THREAD,
        ok(json!([
            thread_comment(3, 9, "x", 1),
            thread_comment(4, 9, "y", 1)
        ])),
    );
    gh.on("GET", "/comments/3/reactions", reactors(&["ana"]));
    gh.on("GET", "/comments/4/reactions", reactors(&["bo"]));
    // 404 for a login that is no collaborator, and a level that is not write.
    gh.on("GET", "/collaborators/ana/permission", status(404, &[]));
    gh.on("GET", "/collaborators/bo/permission", can("triage"));
    let thread = github(&gh)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &BTreeSet::new(), 40)
        .await
        .unwrap();
    assert!(thread.marked.is_empty());
}

#[tokio::test]
async fn the_work_one_thread_read_does_is_bounded() {
    let gh = Script::default();
    let comments: Vec<Value> = (1..=600).map(|i| thread_comment(i, 9, "x", 1)).collect();
    gh.on("GET", THREAD, ok(Value::Array(comments)));
    gh.on("GET", "/reactions", reactors(&["u0"]));
    gh.on("GET", "/permission", can("read"));
    let thread = github(&gh)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &BTreeSet::new(), 40)
        .await
        .unwrap();
    assert!(thread.marked.is_empty());
    let sent = gh.sent();
    let reads = sent.iter().filter(|r| r.url.contains("/reactions")).count();
    assert_eq!(reads, MAX_SCANNED);
    // One login, asked once, however many comments it rocketed.
    let checks = sent
        .iter()
        .filter(|r| r.url.contains("/permission"))
        .count();
    assert_eq!(checks, 1);
}

#[tokio::test]
async fn early_unconfirmed_rockets_do_not_use_up_the_candidates_of_a_later_writer() {
    let gh = Script::default();
    let mut comments: Vec<Value> = (1..=30).map(|i| thread_comment(i, 9, "x", 1)).collect();
    comments.push(thread_comment(31, 9, "the one", 1));
    gh.on("GET", THREAD, ok(Value::Array(comments)));
    gh.on("GET", "/reactions", reactors(&["rae"]));
    gh.on("GET", "/comments/31/reactions", reactors(&["ana"]));
    gh.on("GET", "/collaborators/rae/permission", can("read"));
    gh.on("GET", "/collaborators/ana/permission", can("write"));
    let thread = github(&gh)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &BTreeSet::new(), 40)
        .await
        .unwrap();
    assert_eq!(thread.marked.keys().copied().collect::<Vec<_>>(), [31]);
}

#[tokio::test]
async fn comments_already_proposed_cost_nothing_and_do_not_use_up_the_candidates() {
    let gh = Script::default();
    let mut comments: Vec<Value> = (1..=25).map(|i| thread_comment(i, 9, "x", 1)).collect();
    comments.push(thread_comment(26, 9, "new", 1));
    gh.on("GET", THREAD, ok(Value::Array(comments)));
    gh.on("GET", "/reactions", reactors(&["ana"]));
    gh.on("GET", "/collaborators/ana/permission", can("write"));
    let known: BTreeSet<u64> = (1..=25).collect();
    let thread = github(&gh)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &known, 40)
        .await
        .unwrap();
    assert_eq!(thread.marked.keys().copied().collect::<Vec<_>>(), [26]);
    let sent = gh.sent();
    let reads: Vec<_> = sent
        .iter()
        .filter(|r| r.url.contains("/reactions"))
        .collect();
    assert_eq!(reads.len(), 1);
    assert!(reads[0].url.contains("/comments/26/"));
}

#[tokio::test]
async fn candidates_stop_at_the_cap_once_confirmed() {
    let gh = Script::default();
    let comments: Vec<Value> = (1..=30).map(|i| thread_comment(i, 9, "x", 1)).collect();
    gh.on("GET", THREAD, ok(Value::Array(comments)));
    gh.on("GET", "/reactions", reactors(&["ana"]));
    gh.on("GET", "/collaborators/ana/permission", can("write"));
    let thread = github(&gh)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &BTreeSet::new(), 40)
        .await
        .unwrap();
    assert_eq!(thread.marked.len(), MAX_MARKED_READ);
}

#[tokio::test]
async fn a_rocket_older_than_the_comments_last_edit_does_not_mark_it() {
    let gh = Script::default();
    let mut edited = thread_comment(1, 9, "edited after the rocket", 1);
    edited["updated_at"] = json!("2026-11-10T13:00:00Z");
    gh.on("GET", THREAD, ok(json!([edited])));
    gh.on("GET", "/comments/1/reactions", reactors(&["ana"]));
    gh.on("GET", "/collaborators/ana/permission", can("write"));
    let thread = github(&gh)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &BTreeSet::new(), 40)
        .await
        .unwrap();
    assert!(thread.marked.is_empty());
    // The writer rockets the new version.
    gh.on(
        "GET",
        "/comments/1/reactions",
        ok(
            json!([{ "content": "rocket", "created_at": "2026-11-10T13:30:00Z",
            "user": { "login": "ana" } }]),
        ),
    );
    let thread = github(&gh)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &BTreeSet::new(), 40)
        .await
        .unwrap();
    assert!(thread.marked.contains_key(&1));
}

#[tokio::test]
async fn many_non_writer_rockets_before_a_writers_still_mark_the_comment() {
    let gh = Script::default();
    gh.on("GET", THREAD, ok(json!([thread_comment(1, 9, "x", 6)])));
    gh.on(
        "GET",
        "/comments/1/reactions",
        reactors(&["a", "b", "c", "d", "e", "ana"]),
    );
    for l in ["a", "b", "c", "d", "e"] {
        gh.on(
            "GET",
            &format!("/collaborators/{l}/permission"),
            can("read"),
        );
    }
    gh.on("GET", "/collaborators/ana/permission", can("write"));
    let thread = github(&gh)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &BTreeSet::new(), 40)
        .await
        .unwrap();
    assert_eq!(thread.marked[&1].by, "ana");
}

#[tokio::test]
async fn a_listing_that_filled_every_page_is_cut_and_a_denied_one_reads_as_empty() {
    let gh = Script::default();
    let all: Vec<Value> = (0..2500)
        .map(|i| thread_comment(i + 1, 9, "x", 0))
        .collect();
    gh.on_paged("GET", THREAD, all);
    let thread = github(&gh)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &BTreeSet::new(), 20)
        .await
        .unwrap();
    assert!(thread.cut && (1000..2500).contains(&thread.comments.len()));
    // The issue moved or the credential lost the repo.
    let gone = Script::default();
    gone.on("GET", THREAD, status(404, &[]));
    let thread = github(&gone)
        .proposal_thread(&IssueRef::new("GetFelix/felix", 9), &BTreeSet::new(), 40)
        .await
        .unwrap();
    assert!(thread.cut && thread.comments.is_empty());
}

const SHA: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";

fn raw(text: &str) -> Res {
    with(
        ok(json!(text)),
        &[(
            "content-type",
            "application/vnd.github.raw+json; charset=utf-8",
        )],
    )
}

#[tokio::test]
async fn a_file_is_read_raw_at_the_commit_with_a_byte_cap() {
    let gh = Script::default();
    gh.on("GET", "/contents/docs/design/spec%20one.md", raw("# Spec"));
    let got = github(&gh)
        .file_at("GetFelix/felix", "docs/design/spec one.md", SHA, 1000)
        .await
        .unwrap();
    assert_eq!(got.as_deref(), Some("# Spec"));
    let sent = gh.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].url,
        format!(
            "https://api.github.com/repos/GetFelix/felix/contents/docs/design/spec%20one.md?ref={SHA}"
        )
    );
    // The transport reads at most the cap, so a larger file never arrives whole.
    assert_eq!(sent[0].raw, Some(1000));
}

#[tokio::test]
async fn the_default_head_is_a_commit_id_and_nothing_a_branch_could_spoof() {
    let gh = Script::default();
    gh.on(
        "GET",
        "/repos/GetFelix/felix$",
        ok(json!({ "default_branch": "main" })),
    );
    gh.on(
        "GET",
        "/branches/main",
        ok(json!({ "commit": { "sha": SHA } })),
    );
    let got = github(&gh).default_head("GetFelix/felix").await.unwrap();
    assert_eq!(got.as_deref(), Some(SHA));
    // A body that names anything but a lowercase 40 digit id is no head, so no file is read at it.
    for bad in [
        "main",
        "refs/pull/1/head",
        "7C1E9A4B2D3F405162738495A6B7C8D9E0F1A2B3",
        "7c1e9a4",
    ] {
        let gh = Script::default();
        gh.on(
            "GET",
            "/repos/GetFelix/felix$",
            ok(json!({ "default_branch": "main" })),
        );
        gh.on(
            "GET",
            "/branches/main",
            ok(json!({ "commit": { "sha": bad } })),
        );
        assert_eq!(
            github(&gh).default_head("GetFelix/felix").await.unwrap(),
            None,
            "{bad}"
        );
    }
    // A default branch name that could change the path is not followed.
    let gh = Script::default();
    gh.on(
        "GET",
        "/repos/GetFelix/felix$",
        ok(json!({ "default_branch": "../x?y" })),
    );
    assert_eq!(
        github(&gh).default_head("GetFelix/felix").await.unwrap(),
        None
    );
    assert_eq!(gh.sent().len(), 1);
}

#[tokio::test]
async fn a_file_that_is_missing_big_or_not_a_file_is_no_copy() {
    let gh = Script::default();
    let g = github(&gh);
    let read = |path: &'static str| {
        let g = &g;
        async move { g.file_at("GetFelix/felix", path, SHA, 10).await.unwrap() }
    };
    gh.on("GET", "/contents/gone.md", status(404, &[]));
    assert_eq!(read("gone.md").await, None);
    // The transport answers 413 past the cap.
    gh.on("GET", "/contents/big.md", status(413, &[]));
    assert_eq!(read("big.md").await, None);
    // A directory listing is JSON, not raw text.
    gh.on(
        "GET",
        "/contents/docs",
        with(ok(json!("[]")), &[("content-type", "application/json")]),
    );
    assert_eq!(read("docs").await, None);
    // A body over the cap that a test transport let through is still refused.
    gh.on("GET", "/contents/long.md", raw("0123456789ab"));
    assert_eq!(read("long.md").await, None);
}

#[tokio::test]
async fn a_path_that_climbs_or_a_commit_that_is_not_hex_is_never_requested() {
    let gh = Script::default();
    gh.on("GET", "/contents/", raw("secret"));
    let g = github(&gh);
    for path in ["../x", "a/../x", "a//b", "./a", "", "a\\b", "a\nb", "/abs"] {
        let got = g.file_at("GetFelix/felix", path, SHA, 100).await.unwrap();
        assert_eq!(got, None, "{path:?}");
    }
    for commit in [
        "main",
        "7C1E9A4B2D3F405162738495A6B7C8D9E0F1A2B3",
        "7c1e9a4",
    ] {
        let got = g
            .file_at("GetFelix/felix", "a.md", commit, 100)
            .await
            .unwrap();
        assert_eq!(got, None, "{commit}");
    }
    for repo in ["GetFelix", "../felix", "a/b/c", "x/y?z=1"] {
        let got = g.file_at(repo, "a.md", SHA, 100).await.unwrap();
        assert_eq!(got, None, "{repo}");
    }
    assert!(gh.sent().is_empty());
}

#[test]
fn only_a_limit_is_waited_out_and_any_other_403_is_a_refusal() {
    let mut res = status(403, &[]);
    res.body = json!({ "message": "Resource not accessible by integration" });
    assert_eq!(rate_limit_wait(&res), None);
    for message in [
        "You have exceeded a secondary rate limit",
        "You have triggered an abuse detection mechanism",
    ] {
        res.body = json!({ "message": message });
        assert!(rate_limit_wait(&res).is_some(), "{message}");
    }
    let mut zero = status(403, &[("x-ratelimit-remaining", "0")]);
    zero.body = json!({ "message": "Forbidden" });
    assert_eq!(rate_limit_wait(&zero), Some(Duration::from_secs(60)));
    let mut ok = status(200, &[]);
    ok.body = json!({ "message": "rate limit" });
    assert_eq!(rate_limit_wait(&ok), None);
}

#[tokio::test]
async fn a_listing_denied_by_a_secondary_limit_is_a_wait_not_a_denial() {
    let gh = Script::default();
    let mut res = status(403, &[]);
    res.body = json!({ "message": "You have exceeded a secondary rate limit" });
    gh.on("GET", "/issues?", res);
    let err = github(&gh).changed(&repos(), &none()).await.unwrap_err();
    assert!(matches!(err, SourceError::RateLimited { .. }), "{err}");
    // A 403 with no such wording still only stalls its repo.
    let gh = Script::default();
    gh.on("GET", "/issues?", status(403, &[]));
    let c = github(&gh).changed(&repos(), &none()).await.unwrap();
    assert!(!c.denied.is_empty());
}

fn numbered(n: u64) -> Vec<Value> {
    (1..=n)
        .map(|i| {
            json!({
                "id": i,
                "issue_url": "https://api.github.com/repos/o/r/issues/9",
                "user": { "login": "u", "id": 1 },
                "body": "b",
                "created_at": "2027-01-15T08:00:00Z",
                "updated_at": "2027-01-15T08:00:00Z",
            })
        })
        .collect()
}

#[tokio::test]
async fn a_command_read_starts_at_the_page_holding_the_watermark_and_stops_at_its_bound() {
    let gh = Script::default();
    gh.on_paged("GET", "/repos/o/r/issues/9/comments?", numbered(3500));
    let g = github(&gh);
    let issue = IssueRef::new("o/r", 9);
    // Nothing after the last comment: no page past the probes is read.
    let t = g.command_thread(&issue, 3500, 10).await.unwrap();
    assert!(t.comments.is_empty() && !t.cut);
    // From the middle: ids above the watermark only, 10 pages at most.
    let before = gh.sent().len();
    let t = g.command_thread(&issue, 1234, 30).await.unwrap();
    let ids: Vec<u64> = t.comments.iter().map(|c| c.id).collect();
    assert_eq!(ids.first(), Some(&1235));
    assert!(t.cut && ids.len() > 500);
    let reads = gh.sent().len() - before;
    assert!(reads <= 32, "{reads}");
    // The tail of the thread is read whole.
    let t = g.command_thread(&issue, 3000, 30).await.unwrap();
    assert_eq!(t.comments.len(), 500);
    assert!(!t.cut);
}

#[tokio::test]
async fn a_walk_vouches_for_appends_but_not_for_a_deletion_between_its_pages() {
    let issue = IssueRef::new("o/r", 9);
    let route = "/repos/o/r/issues/9/comments?";
    // Comments added while the pages are read leave every position alone.
    let gh = Script::default();
    gh.on_paged_then("GET", route, numbered(450), 2, numbered(470));
    let t = github(&gh).command_thread(&issue, 0, 10).await.unwrap();
    assert_eq!(t.through_cap, Some(450));
    assert!(!t.cut);
    // A deletion shifts the pages after it: a comment is in neither fetch.
    let gh = Script::default();
    let mut gone = numbered(450);
    gone.remove(4);
    gh.on_paged_then("GET", route, numbered(450), 2, gone);
    let t = github(&gh).command_thread(&issue, 0, 10).await.unwrap();
    // The first page was checked before the deletion, so that much counts.
    assert_eq!(t.through_cap, Some(100));
    assert!(t.cut);
    let ids: Vec<u64> = t.comments.iter().map(|c| c.id).collect();
    assert!(!ids.contains(&201), "the shifted comment is the one lost");
    // The listing the proposals are read from checks the same way.
    let gh = Script::default();
    let mut gone = numbered(450);
    gone.remove(4);
    gh.on_paged_then("GET", route, numbered(450), 2, gone);
    let t = github(&gh)
        .proposal_thread(&issue, &BTreeSet::new(), 40)
        .await
        .unwrap();
    assert_eq!((t.through_cap, t.cut), (Some(100), true));
    // One page is one answer: nothing to check.
    let gh = Script::default();
    gh.on_paged("GET", route, numbered(60));
    let t = github(&gh).command_thread(&issue, 0, 10).await.unwrap();
    assert_eq!((t.through_cap, t.cut, t.requests), (Some(60), false, 1));
}

#[tokio::test]
async fn a_thread_that_loses_every_comment_mid_walk_reads_as_empty_not_cut() {
    let gh = Script::default();
    gh.on_paged_then(
        "GET",
        "/repos/o/r/issues/9/comments?",
        numbered(150),
        1,
        vec![],
    );
    let t = github(&gh)
        .command_thread(&IssueRef::new("o/r", 9), 0, 30)
        .await
        .unwrap();
    assert!(t.comments.is_empty() && !t.cut);
}

#[tokio::test]
async fn a_pull_requests_files_are_listed_with_renames_up_to_the_bound() {
    let gh = Script::default();
    let files = |n: usize| -> Vec<Value> {
        (0..n)
            .map(|i| match i {
                0 => json!({ "filename": "src/new.rs", "previous_filename": ".github/workflows/ci.yml" }),
                _ => json!({ "filename": format!("docs/f{i}.md") }),
            })
            .collect()
    };
    gh.on_paged("GET", "/pulls/2210/files", files(250));
    let pr = IssueRef::new("GetFelix/felix", 2210);
    let got = github(&gh).pr_paths(&pr, 300).await.unwrap().unwrap();
    assert!(!got.truncated);
    // A rename counts by both names, so a moved workflow is still seen.
    assert_eq!(got.paths.len(), 251);
    assert!(got.paths.iter().any(|p| p == ".github/workflows/ci.yml"));
    let reads = gh
        .sent()
        .iter()
        .filter(|r| r.url.contains("/files"))
        .count();
    assert_eq!(reads, 3);
    // More than the bound: the list is cut and says so, after three pages.
    gh.on_paged("GET", "/pulls/2210/files", files(450));
    let got = github(&gh).pr_paths(&pr, 300).await.unwrap().unwrap();
    assert!(got.truncated);
    assert_eq!(got.paths.len(), 300);
    // A path longer than the record keeps truncates, never cuts it.
    let long = "a/".repeat(kbl_core::work::MAX_CHANGED_PATH);
    gh.on(
        "GET",
        "/pulls/2210/files",
        ok(json!([{ "filename": long }])),
    );
    let got = github(&gh).pr_paths(&pr, 300).await.unwrap().unwrap();
    assert!(got.truncated && got.paths.is_empty());
    // An unreadable listing is none, not an empty request.
    gh.on("GET", "/pulls/2210/files", status(403, &[]));
    assert_eq!(github(&gh).pr_paths(&pr, 300).await.unwrap(), None);
}

#[test]
fn labels_are_bounded_and_a_dropped_one_cuts_the_list() {
    let h = HeadLabels::of("abc", ["risky", "docs", "risky"], Some(3));
    assert_eq!(
        (h.labels, h.cut, h.files),
        (vec!["docs".to_owned(), "risky".to_owned()], false, Some(3))
    );
    let long = "x".repeat(kbl_core::work::MAX_LABEL_LEN + 1);
    let h = HeadLabels::of("abc", ["docs", long.as_str()], None);
    assert_eq!((h.labels.len(), h.cut), (1, true));
    let many: Vec<String> = (0..=kbl_core::work::MAX_LABELS)
        .map(|i| format!("l{i}"))
        .collect();
    let h = HeadLabels::of("abc", many.iter().map(String::as_str), None);
    assert_eq!((h.labels.len(), h.cut), (kbl_core::work::MAX_LABELS, true));
}

#[test]
fn a_revert_names_the_request_it_undoes_in_the_same_repo() {
    let r = |body: &str| {
        reverted_by("GetFelix/felix", body)
            .into_iter()
            .next()
            .map(|i| i.to_string())
    };
    assert_eq!(
        r("Reverts GetFelix/felix#2210\n\nBroke staging."),
        Some("GetFelix/felix#2210".to_owned())
    );
    assert_eq!(
        r("Reverts getfelix/FELIX#7"),
        Some("GetFelix/felix#7".to_owned())
    );
    assert_eq!(r("  Reverts #12."), Some("GetFelix/felix#12".to_owned()));
    assert_eq!(r("Reverts GetFelix/other#2210"), None);
    assert_eq!(r("This reverts commit c0ffee."), None);
    assert_eq!(r("Reverts #"), None);
}

#[test]
fn a_revert_line_is_the_whole_line() {
    let r = |body: &str| -> Vec<String> {
        reverted_by("GetFelix/felix", body)
            .iter()
            .map(|i| i.to_string())
            .collect()
    };
    assert!(r("Reverts #12 partially").is_empty());
    assert!(r("Reverts #12 (flaky)").is_empty());
    assert!(r("Reverts #12..").is_empty());
    assert!(r("Reverts #12abc").is_empty());
    assert!(r("Revert of Reverts #12").is_empty());
    assert_eq!(r("Reverts #12  \n"), ["GetFelix/felix#12"]);
}

#[test]
fn a_batch_revert_names_every_request_and_quoted_text_names_none() {
    let r = |body: &str| -> Vec<String> {
        reverted_by("GetFelix/felix", body)
            .iter()
            .map(|i| i.to_string())
            .collect()
    };
    assert_eq!(
        r("Reverts #3\nReverts GetFelix/felix#4.\nReverts #3\nReverts GetFelix/other#5"),
        ["GetFelix/felix#3", "GetFelix/felix#4"]
    );
    assert_eq!(
        r("Quoting the old one:\n```\nReverts #9\n```\nReverts #10\n~~~\nReverts #11\n~~~"),
        ["GetFelix/felix#10"]
    );
    // An unclosed fence quotes the rest.
    assert!(r("```\nReverts #9").is_empty());
}

#[tokio::test]
async fn each_environment_runs_its_newest_successful_deployment() {
    let gh = Script::default();
    let sha = |c: char| c.to_string().repeat(40);
    gh.on(
        "GET",
        "/deployments?per_page=100",
        ok(json!([
            { "id": 5, "environment": "production", "sha": sha('a') },
            { "id": 4, "environment": "staging", "sha": sha('b') },
            { "id": 3, "environment": "production", "sha": sha('c') },
            { "id": 2, "environment": "bad env!", "sha": sha('d') },
            { "id": 1, "environment": "preview", "sha": "not-a-sha" },
        ])),
    );
    gh.on(
        "GET",
        "/deployments/5/statuses",
        ok(json!([{ "state": "inactive" }])),
    );
    gh.on(
        "GET",
        "/deployments/4/statuses",
        ok(json!([{ "state": "success" }])),
    );
    gh.on(
        "GET",
        "/deployments/3/statuses",
        ok(json!([{ "state": "success" }])),
    );
    let read = github(&gh)
        .live_deploys("GetFelix/felix", 20, &DeployQuery::default())
        .await
        .unwrap();
    let (live, used) = (read.live, read.used);
    let got: Vec<_> = live
        .iter()
        .map(|d| (d.env.as_str(), d.sha.clone()))
        .collect();
    assert_eq!(got, [("production", sha('c')), ("staging", sha('b'))]);
    assert_eq!(used, 4);
    // A budget of two reads the listing and one status.
    let read = github(&gh)
        .live_deploys("GetFelix/felix", 2, &DeployQuery::default())
        .await
        .unwrap();
    assert!(read.live.is_empty());
    assert_eq!(read.used, 2);
}

#[tokio::test]
async fn reverts_are_merged_requests_into_the_default_branch() {
    let gh = Script::default();
    let pr = |n: u64, merged: bool, base: &str, body: &str| {
        json!({
            "number": n, "body": body,
            "merged_at": if merged { json!("2027-01-16T10:00:00Z") } else { Value::Null },
            "base": { "ref": base, "repo": { "default_branch": "main" } }
        })
    };
    gh.on(
        "GET",
        "/pulls?state=closed",
        ok(json!([
            pr(9, true, "main", "Reverts GetFelix/felix#3"),
            pr(8, false, "main", "Reverts GetFelix/felix#4"),
            pr(7, true, "release", "Reverts GetFelix/felix#5"),
            pr(6, true, "main", "Fixes the build"),
            pr(
                10,
                true,
                "main",
                &format!("Revert \"Speed up\"\n\nThis reverts commit {}.", sha('a'))
            ),
            pr(
                11,
                true,
                "main",
                &format!("This reverts commit {}.", sha('b'))
            ),
        ])),
    );
    // A `git revert` names a commit: GitHub says which merged request brought it in.
    gh.on(
        "GET",
        &format!("/commits/{}/pulls", sha('a')),
        ok(json!([
            pr(1, false, "main", ""),
            pr(2, true, "main", "Speed up"),
        ])),
    );
    // A commit that came in by no request names none.
    gh.on(
        "GET",
        &format!("/commits/{}/pulls", sha('b')),
        ok(json!([])),
    );
    let got: Vec<_> = github(&gh)
        .reverts("GetFelix/felix")
        .await
        .unwrap()
        .into_iter()
        .map(|r| (r.pr, r.reverts.to_string()))
        .collect();
    assert_eq!(
        got,
        [
            ("GetFelix/felix#9".to_owned(), "GetFelix/felix#3".to_owned()),
            (
                "GetFelix/felix#10".to_owned(),
                "GetFelix/felix#2".to_owned()
            ),
        ]
    );
}

#[test]
fn a_git_revert_names_the_full_commit_and_quoted_text_names_none() {
    let full = "c0ffee".repeat(6) + "c0ff";
    assert_eq!(
        reverted_commits(&format!("This reverts commit {full}.")),
        [full.as_str()]
    );
    // A short hash or a quoted one is not a claim.
    assert!(reverted_commits("This reverts commit c0ffee.").is_empty());
    assert!(reverted_commits(&format!("```\nThis reverts commit {full}.\n```")).is_empty());
    // Twice is once.
    assert_eq!(
        reverted_commits(&format!(
            "This reverts commit {full}.\nThis reverts commit {full}."
        ))
        .len(),
        1
    );
}

fn sha(c: char) -> String {
    c.to_string().repeat(40)
}

async fn live(gh: &Script, budget: u32, query: &DeployQuery) -> LiveRead {
    github(gh)
        .live_deploys("GetFelix/felix", budget, query)
        .await
        .unwrap()
}

#[tokio::test]
async fn transient_environments_are_skipped_and_production_survives_the_cap() {
    let gh = Script::default();
    // Ten preview environments deployed after production.
    let mut list: Vec<Value> = (0..10)
        .map(|i| {
            json!({ "id": 100 - i, "environment": format!("pr-{i}"), "sha": sha('a'),
                    "transient_environment": true, "production_environment": false })
        })
        .collect();
    // Eight more that are not marked transient, newer than production.
    list.extend((0..8).map(|i| {
        json!({ "id": 50 - i, "environment": format!("qa-{i}"), "sha": sha('b'),
                "transient_environment": false, "production_environment": false })
    }));
    list.push(
        json!({ "id": 1, "environment": "production", "sha": sha('c'),
                      "transient_environment": false, "production_environment": true }),
    );
    gh.on("GET", "/deployments?per_page=100", ok(Value::Array(list)));
    gh.on("GET", "/statuses", ok(json!([{ "state": "success" }])));
    let read = live(&gh, 50, &DeployQuery::default()).await;
    let names: Vec<_> = read.live.iter().map(|d| d.env.as_str()).collect();
    assert_eq!(names.len(), kbl_core::work::MAX_DEPLOY_ENVS);
    assert_eq!(names[0], "production");
    assert!(names.iter().all(|n| !n.starts_with("pr-")), "{names:?}");
}

#[tokio::test]
async fn an_allowlist_watches_only_the_named_environments() {
    let gh = Script::default();
    gh.on(
        "GET",
        "/deployments?per_page=100",
        ok(json!([
            { "id": 3, "environment": "staging", "sha": sha('a') },
            { "id": 2, "environment": "production", "sha": sha('b') },
            { "id": 1, "environment": "sandbox", "sha": sha('c') },
        ])),
    );
    gh.on("GET", "/statuses", ok(json!([{ "state": "success" }])));
    let query = DeployQuery {
        only: vec!["production".to_owned()],
        ..DeployQuery::default()
    };
    let read = live(&gh, 50, &query).await;
    let names: Vec<_> = read.live.iter().map(|d| d.env.as_str()).collect();
    assert_eq!(names, ["production"]);
    assert_eq!(read.used, 2);
}

#[tokio::test]
async fn an_environment_whose_newest_deployment_is_unchanged_costs_no_status_reads() {
    let gh = Script::default();
    gh.on(
        "GET",
        "/deployments?per_page=100",
        ok(json!([
            { "id": 7, "environment": "production", "sha": sha('a') },
            { "id": 6, "environment": "staging", "sha": sha('b') },
        ])),
    );
    gh.on(
        "GET",
        "/deployments/7/statuses",
        ok(json!([{ "state": "success" }])),
    );
    gh.on(
        "GET",
        "/deployments/6/statuses",
        ok(json!([{ "state": "pending" }])),
    );
    let mut query = DeployQuery::default();
    query.known.insert("production".to_owned(), (7, sha('a')));
    query.known.insert("staging".to_owned(), (5, sha('z')));
    let read = live(&gh, 50, &query).await;
    // Production came from the cache: the listing and staging's one status
    // read are all it cost, and staging is not live yet.
    assert_eq!(read.live.len(), 1);
    assert_eq!(read.used, 2);
    let prod = read.live.iter().find(|d| d.env == "production").unwrap();
    assert_eq!(prod.sha, sha('a'));
}

#[tokio::test]
async fn a_pending_newest_deployment_is_not_cached_as_settled() {
    let gh = Script::default();
    gh.on(
        "GET",
        "/deployments?per_page=100",
        ok(json!([
            { "id": 7, "environment": "production", "sha": sha('a') },
            { "id": 6, "environment": "production", "sha": sha('b') },
        ])),
    );
    gh.on(
        "GET",
        "/deployments/7/statuses",
        ok(json!([{ "state": "in_progress" }])),
    );
    gh.on(
        "GET",
        "/deployments/6/statuses",
        ok(json!([{ "state": "success" }])),
    );
    let read = live(&gh, 50, &DeployQuery::default()).await;
    let d = &read.live[0];
    assert_eq!((d.sha.clone(), d.newest, d.settled), (sha('b'), 7, false));
}

#[tokio::test]
async fn a_failed_read_still_reports_the_requests_it_made() {
    let gh = Script::default();
    gh.on(
        "GET",
        "/deployments?per_page=100",
        ok(json!([{ "id": 7, "environment": "production", "sha": sha('a') }])),
    );
    gh.on("GET", "/deployments/7/statuses", status(500, &[]));
    let read = live(&gh, 50, &DeployQuery::default()).await;
    assert_eq!(read.used, 2);
    assert!(read.failed.is_some());
}

#[tokio::test]
async fn a_compare_github_cannot_answer_is_unknown_not_without() {
    let gh = Script::default();
    gh.on("GET", "/compare/aaa...bbb", status(404, &[]));
    let g = github(&gh);
    assert_eq!(
        g.compare("GetFelix/felix", "bbb", "aaa").await.unwrap(),
        Compared::Unknown
    );
    // A release lookup still reads that as not containing it.
    assert!(!g.contains("GetFelix/felix", "bbb", "aaa").await.unwrap());
    gh.on(
        "GET",
        "/compare/ccc...bbb",
        ok(json!({ "status": "diverged" })),
    );
    assert_eq!(
        g.compare("GetFelix/felix", "bbb", "ccc").await.unwrap(),
        Compared::Without
    );
}
