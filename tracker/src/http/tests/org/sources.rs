//! The Sources routes: connections, connected sources and their rules,
//! templates, pause, resume and remove, and what the config route and the
//! record route make of them.

use super::*;

const T: &str = "/v1/teams/default";

async fn put(o: &OrgApp, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
    send(&o.app, Request::put(path), Some(token), body).await
}

/// [`connected`] at org format 3, with connection `gh` for group `g1`.
async fn sourced() -> OrgApp {
    let o = connected().await;
    let raise = json!({ "kind": "format_raised", "to": 3 });
    assert_eq!(org_record(&o, "tok-ops", raise).await.0, StatusCode::OK);
    let conn = json!({ "name": "gh", "vendor": "github", "group": "g1", "pool": "gh-app", "secret": "file:gh-token" });
    let (status, body) = call(&o.app, &format!("{T}/connections"), Some("tok-ops"), conn).await;
    assert_eq!(
        (status, body["changed"].as_bool()),
        (StatusCode::OK, Some(true))
    );
    o
}

fn bugs(source: &str) -> Value {
    json!({ "source": source, "rules": [{ "name": "bugs", "mode": "propose", "labels_all": ["bug"] }] })
}

async fn connect(o: &OrgApp, sources: Vec<Value>) -> (StatusCode, Value) {
    let body = json!({ "connection": "gh", "sources": sources });
    call(&o.app, &format!("{T}/sources"), Some("tok-ops"), body).await
}

async fn bulk(o: &OrgApp, verb: &str, sources: &[&str]) -> (StatusCode, Value) {
    let path = format!("{T}/sources/{verb}");
    call(
        &o.app,
        &path,
        Some("tok-ops"),
        json!({ "sources": sources }),
    )
    .await
}

#[tokio::test]
async fn a_source_is_connected_paused_then_resumed_paused_and_removed() {
    let o = sourced().await;
    let (status, body) = connect(&o, vec![bugs("github:o/a"), bugs("github:o/b")]).await;
    assert_eq!(
        (status, body["changed"].as_bool()),
        (StatusCode::OK, Some(true))
    );

    // Saved paused: the worker is given no source and no rules yet.
    let (_, cfg, _) = config(&o, "group=g1", None).await;
    assert_eq!(cfg["connection"]["sources"], json!([]));
    assert_eq!(
        cfg["connection"]["paused"],
        json!(["github:o/a", "github:o/b"])
    );
    assert_eq!(cfg["connection"]["secret"], "file:gh-token");
    assert_eq!(cfg["managed"], "tracker");
    assert_eq!(cfg["rules"], json!([]));

    assert_eq!(bulk(&o, "resume", &["github:o/a"]).await.0, StatusCode::OK);
    let (_, cfg, _) = config(&o, "group=g1", None).await;
    assert_eq!(cfg["connection"]["sources"], json!(["github:o/a"]));
    assert_eq!(cfg["rules"][0]["source"], "github:o/a");
    assert_eq!(cfg["rules"][0]["rules"][0]["name"], "bugs@o/a");
    assert_eq!(cfg["rules"][0]["rules"][0]["repo"], "o/a");

    // New rules reach the config route; the id may be percent-encoded.
    let rules = json!({ "rules": [{ "name": "p0", "mode": "admit", "labels_any": ["p0"] }] });
    let (status, _) = put(
        &o,
        &format!("{T}/sources/github%3Ao%2Fa/rules"),
        "tok-ops",
        rules,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, cfg, _) = config(&o, "group=g1", None).await;
    assert_eq!(cfg["rules"][0]["rules"][0]["name"], "p0@o/a");

    assert_eq!(bulk(&o, "pause", &["github:o/a"]).await.0, StatusCode::OK);
    let (_, cfg, _) = config(&o, "group=g1", None).await;
    assert_eq!(cfg["connection"]["sources"], json!([]));

    assert_eq!(bulk(&o, "remove", &["github:o/a"]).await.0, StatusCode::OK);
    let (_, list) = get_json(&o.app, &format!("{T}/sources"), Some("tok-ops")).await;
    let ids: Vec<&str> = list["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["source"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["github:o/b"]);
    let (status, body) = bulk(&o, "pause", &["github:o/a"]).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::NOT_FOUND, Some("unknown_source"))
    );
}

#[tokio::test]
async fn rules_are_checked_for_the_sources_vendor_and_the_reason_is_answered() {
    let o = sourced().await;
    let jira_only =
        json!({ "source": "github:o/a", "rules": [{ "name": "j", "mode": "admit", "jql": "x" }] });
    let (status, body) = connect(&o, vec![jira_only]).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::BAD_REQUEST, Some("bad_rules"))
    );
    let msg = body["error"].as_str().unwrap();
    assert!(
        msg.contains("github:o/a") && msg.contains("jql and components are for jira"),
        "{msg}"
    );

    // A template names no repo, and a change a source naming it would fail is refused.
    let path = format!("{T}/rule-templates/triage");
    let with_repo = json!({ "rules": [{ "name": "t", "mode": "propose", "repo": "o/x" }] });
    let (status, body) = put(&o, &path, "tok-ops", with_repo).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::BAD_REQUEST, Some("bad_rules"))
    );
    let good = json!({ "rules": [{ "name": "t", "mode": "propose", "labels_all": ["bug"] }] });
    assert_eq!(put(&o, &path, "tok-ops", good).await.0, StatusCode::OK);
    let named = json!({ "source": "github:o/a", "template": "triage", "overrides": { "cap": 5 } });
    assert_eq!(connect(&o, vec![named]).await.0, StatusCode::OK);
    let jql = json!({ "rules": [{ "name": "t", "mode": "propose", "jql": "x" }] });
    let (status, body) = put(&o, &path, "tok-ops", jql).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::BAD_REQUEST, Some("bad_rules"))
    );
    assert!(body["error"].as_str().unwrap().contains("github:o/a"));

    let (status, detail) =
        get_json(&o.app, &format!("{T}/sources/github:o/a"), Some("tok-ops")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["effective"][0]["cap"], 5);
    let (_, list) = get_json(&o.app, &format!("{T}/rule-templates"), Some("tok-ops")).await;
    assert_eq!(list["templates"][0]["name"], "triage");
}

#[tokio::test]
async fn lists_are_paged_and_only_people_of_the_team_call() {
    let o = sourced().await;
    let batch: Vec<Value> = ["github:o/a", "github:o/b", "github:o/c"]
        .iter()
        .map(|s| bugs(s))
        .collect();
    assert_eq!(connect(&o, batch).await.0, StatusCode::OK);
    let (_, page) = get_json(&o.app, &format!("{T}/sources?limit=2"), Some("tok-ops")).await;
    assert_eq!(page["sources"].as_array().unwrap().len(), 2);
    assert_eq!(page["next"], "github:o/b");
    let (_, page) = get_json(
        &o.app,
        &format!("{T}/sources?limit=2&after=github%3Ao%2Fb"),
        Some("tok-ops"),
    )
    .await;
    assert_eq!(page["sources"][0]["source"], "github:o/c");
    assert!(page["next"].is_null());
    let (_, conns) = get_json(&o.app, &format!("{T}/connections"), Some("tok-ops")).await;
    assert_eq!(conns["connections"][0]["secret"], "file:gh-token");
    assert_eq!(conns["connections"][0]["sources"], 3);

    for (token, status, w) in [
        (
            Some("tok-w1"),
            StatusCode::FORBIDDEN,
            Some("not_a_team_person"),
        ),
        (
            Some("tok-i1"),
            StatusCode::FORBIDDEN,
            Some("not_a_team_person"),
        ),
        (None, StatusCode::UNAUTHORIZED, None),
    ] {
        let (s, body) = get_json(&o.app, &format!("{T}/sources"), token).await;
        assert_eq!((s, why(&body)), (status, w));
    }
    let (s, body) = get_json(&o.app, "/v1/teams/nope/sources", Some("tok-ops")).await;
    assert_eq!(
        (s, why(&body)),
        (StatusCode::NOT_FOUND, Some("unknown_team"))
    );
}

#[tokio::test]
async fn file_managed_and_tracker_managed_rules_do_not_mix() {
    let o = sourced().await;
    // A worker with rules in ingest.json holds the team file-managed.
    let (status, _, _) = config(&o, "group=g1&managed=file", None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = connect(&o, vec![bugs("github:o/a")]).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("config_conflict"))
    );

    // And a team with connected sources refuses such a worker.
    let o = sourced().await;
    assert_eq!(
        connect(&o, vec![bugs("github:o/a")]).await.0,
        StatusCode::OK
    );
    let (status, body, _) = config(&o, "group=g1&managed=file", None).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("config_conflict"))
    );
}

#[tokio::test]
async fn ingest_records_for_a_removed_or_another_teams_source_are_refused() {
    let o = sourced().await;
    assert_eq!(
        connect(&o, vec![bugs("github:o/a")]).await.0,
        StatusCode::OK
    );
    let imported = |item: &str, upstream: &str| json!({ "record": { "kind": "imported", "item": item, "source": "github", "upstream_id": upstream, "title": "t" } });
    let (status, _) = call(
        &o.app,
        "/v1/ingest/records",
        Some("tok-i1"),
        imported("r1", "o/a#1"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // `github:o/two` is the other team's.
    let (status, body) = call(
        &o.app,
        "/v1/ingest/records",
        Some("tok-i1"),
        imported("r2", "O/Two#1"),
    )
    .await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("source_closed"))
    );

    assert_eq!(bulk(&o, "remove", &["github:o/a"]).await.0, StatusCode::OK);
    let (status, body) = call(
        &o.app,
        "/v1/ingest/records",
        Some("tok-i1"),
        imported("r3", "o/a#2"),
    )
    .await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("source_closed"))
    );
    let context = json!({ "record": { "kind": "context", "item": "r1", "entry": "issue", "text": { "text": "x" } } });
    let (status, body) = call(&o.app, "/v1/ingest/records", Some("tok-i1"), context).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("source_closed"))
    );
}

async fn ask_check(o: &OrgApp, source: &str, body: Value) -> (StatusCode, Value) {
    call(
        &o.app,
        &format!("{T}/sources/{source}/check"),
        Some("tok-ops"),
        body,
    )
    .await
}

#[tokio::test]
async fn a_check_is_handed_to_the_worker_and_its_report_read_back() {
    let o = sourced().await;
    assert_eq!(
        connect(&o, vec![bugs("github:o/a")]).await.0,
        StatusCode::OK
    );
    let (_, first, etag) = config(&o, "group=g1", None).await;
    assert_eq!(first["checks"], json!([]));

    // A worker's held poll returns as soon as a check is queued.
    let held = {
        let o = o.clone();
        let etag = etag.clone();
        tokio::spawn(async move { config(&o, "group=g1&wait=30", Some(&etag)).await })
    };
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let draft =
        json!({ "draft": { "rules": [{ "name": "p0", "mode": "admit", "labels_any": ["p0"] }] } });
    let (status, asked) = ask_check(&o, "github%3Ao%2Fa", draft.clone()).await;
    assert_eq!(
        (status, asked["state"].as_str()),
        (StatusCode::ACCEPTED, Some("pending"))
    );
    assert_eq!(asked["draft"], true);
    let id = asked["id"].as_str().unwrap().to_owned();
    let (status, cfg, _) = tokio::time::timeout(std::time::Duration::from_secs(5), held)
        .await
        .expect("the held poll returns early")
        .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cfg["checks"][0]["id"], id.as_str());
    // The draft is resolved for this source alone, as ingest reads rules.
    assert_eq!(cfg["checks"][0]["rules"][0]["name"], "p0@o/a");
    assert_eq!(cfg["checks"][0]["rules"][0]["repo"], "o/a");
    // A paused source's saved rules are not served for polling.
    assert_eq!(cfg["rules"], json!([]));

    // Asking again while it waits answers the same check.
    let (_, again) = ask_check(&o, "github:o/a", draft).await;
    assert_eq!(again["id"], id.as_str());

    let path = format!("{T}/sources/github%3Ao%2Fa/check/{id}");
    let (_, read) = get_json(&o.app, &path, Some("tok-ops")).await;
    assert_eq!(read["state"], "pending");

    let report = json!({ "report": { "ok": true, "findings": [], "rules": [] } });
    let put_report = |token: &'static str, body: Value| {
        let app = o.app.clone();
        let id = id.clone();
        async move {
            send(
                &app,
                Request::put(format!("{T}/ingest/checks/{id}")),
                Some(token),
                body,
            )
            .await
        }
    };
    // Only an ingest token writes a report.
    let (status, _) = put_report("tok-w1", report.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = put_report("tok-i1", report.clone()).await;
    assert_eq!(
        (status, body["stored"].as_bool()),
        (StatusCode::OK, Some(true))
    );
    let (_, body) = put_report("tok-i1", json!({ "report": { "ok": false } })).await;
    assert_eq!(body["stored"], false);

    let (_, read) = get_json(&o.app, &path, Some("tok-ops")).await;
    assert_eq!(read["state"], "done");
    assert_eq!(read["report"]["ok"], true);
    // Reported, it is no longer handed out.
    let (_, cfg, _) = config(&o, "group=g1", None).await;
    assert_eq!(cfg["checks"], json!([]));

    let (status, body) = get_json(
        &o.app,
        &format!("{T}/sources/github%3Ao%2Fa/check/nope"),
        Some("tok-ops"),
    )
    .await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::NOT_FOUND, Some("unknown_check"))
    );
}

#[tokio::test]
async fn checks_are_bounded_and_checked_like_saved_rules() {
    let o = sourced().await;
    assert_eq!(
        connect(&o, vec![bugs("github:o/a")]).await.0,
        StatusCode::OK
    );

    // A draft the fold would refuse is refused with the same words.
    let jira = json!({ "draft": { "rules": [{ "name": "j", "mode": "admit", "jql": "x" }] } });
    let (status, body) = ask_check(&o, "github:o/a", jira).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::BAD_REQUEST, Some("bad_rules"))
    );
    assert!(body["error"].as_str().unwrap().contains("jql"), "{body}");
    let (status, body) = ask_check(&o, "github:o/z", Value::Null).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::NOT_FOUND, Some("unknown_source"))
    );

    // An empty body checks the saved rules.
    let (status, saved) = ask_check(&o, "github:o/a", Value::Null).await;
    assert_eq!(
        (status, saved["draft"].as_bool()),
        (StatusCode::ACCEPTED, Some(false))
    );

    for cap in 1..crate::http::sources::checks::MAX_PENDING {
        let draft = json!({ "draft": { "rules": [{ "name": "r", "mode": "propose", "labels_any": [format!("l{cap}")] }] } });
        assert_eq!(
            ask_check(&o, "github:o/a", draft).await.0,
            StatusCode::ACCEPTED
        );
    }
    let one_more = json!({ "draft": { "rules": [{ "name": "r", "mode": "propose", "labels_any": ["more"] }] } });
    let (status, body) = ask_check(&o, "github:o/a", one_more).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::TOO_MANY_REQUESTS, Some("too_many_checks"))
    );

    // A report over its cap is refused.
    let id = saved["id"].as_str().unwrap();
    let big =
        json!({ "report": { "pad": "x".repeat(crate::http::sources::checks::MAX_REPORT_BYTES) } });
    let (status, body) = send(
        &o.app,
        Request::put(format!("/v1/ingest/checks/{id}")),
        Some("tok-i1"),
        big,
    )
    .await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::PAYLOAD_TOO_LARGE, Some("too_big"))
    );

    // A check that waits past its time is dropped, which frees its slot.
    let skew = crate::http::sources::checks::PENDING_TTL_MS + 1;
    o.leases
        .skew_ms
        .store(skew, std::sync::atomic::Ordering::SeqCst);
    let path = format!("{T}/sources/github%3Ao%2Fa/check/{id}");
    let (status, _) = get_json(&o.app, &path, Some("tok-ops")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, cfg, _) = config(&o, "group=g1", None).await;
    assert_eq!(cfg["checks"], json!([]));
}

#[tokio::test]
async fn a_check_goes_to_the_one_worker_holding_its_source() {
    let o = sourced().await;
    let both = vec![bugs("github:o/a"), bugs("github:o/b")];
    assert_eq!(connect(&o, both).await.0, StatusCode::OK);
    assert_eq!(
        bulk(&o, "resume", &["github:o/a", "github:o/b"]).await.0,
        StatusCode::OK
    );
    let mut holder = None;
    for _ in 0..3 {
        for instance in ["a", "b"] {
            let body = json!({ "group": "g1", "instance": instance, "held": [] });
            let (status, beat) = send(
                &o.app,
                Request::put("/v1/ingest/leases"),
                Some("tok-i1"),
                body,
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            if beat["leases"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l["source"] == "github:o/a")
            {
                holder = Some(instance);
            }
        }
    }
    let (status, _) = ask_check(&o, "github:o/a", Value::Null).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let mut got = Vec::new();
    for instance in ["a", "b"] {
        let (_, cfg, _) = config(&o, &format!("group=g1&instance={instance}"), None).await;
        if !cfg["checks"].as_array().unwrap().is_empty() {
            got.push(instance);
        }
    }
    assert_eq!(got.len(), 1, "exactly one worker runs it: {got:?}");
    if let Some(h) = holder {
        assert_eq!(got, [h]);
    }
}

#[tokio::test]
async fn a_leased_source_takes_writes_only_at_its_current_epoch() {
    let o = sourced().await;
    assert_eq!(
        connect(&o, vec![bugs("github:o/a")]).await.0,
        StatusCode::OK
    );
    let resume = bulk(&o, "resume", &["github:o/a"]).await;
    assert_eq!(resume.0, StatusCode::OK);
    let beat = json!({ "group": "g1", "instance": "a", "held": [] });
    let (status, beat) = send(
        &o.app,
        Request::put("/v1/ingest/leases"),
        Some("tok-i1"),
        beat,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{beat}");
    let epoch = beat["leases"][0]["epoch"].as_u64().unwrap();
    let claim = |instance: &str, epoch: u64| json!({ "instance": instance, "epochs": { "github:o/a": epoch } });
    let record = json!({ "kind": "imported", "item": "r1", "source": "github", "upstream_id": "o/a#1", "title": "t" });
    let state = json!({ "items": {} });
    let path = "/v1/ingest/state/github:o%2Fa";
    for lease in [Value::Null, claim("b", epoch), claim("a", epoch + 1)] {
        let body = json!({ "record": record, "lease": lease });
        let (status, body) = call(&o.app, "/v1/ingest/records", Some("tok-i1"), body).await;
        assert_eq!(
            (status, why(&body)),
            (StatusCode::CONFLICT, Some("stale_lease"))
        );
        let body = json!({ "state": state, "version": null, "lease": lease });
        let (status, body) = send(&o.app, Request::put(path), Some("tok-i1"), body).await;
        assert_eq!(
            (status, why(&body)),
            (StatusCode::CONFLICT, Some("stale_lease"))
        );
    }
    let body = json!({ "record": record, "lease": claim("a", epoch) });
    let (status, body) = call(&o.app, "/v1/ingest/records", Some("tok-i1"), body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body = json!({ "state": state, "version": null, "lease": claim("a", epoch) });
    let (status, body) = send(&o.app, Request::put(path), Some("tok-i1"), body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, read) = get_json(&o.app, path, Some("tok-i1")).await;
    assert_eq!((status, &read["state"]), (StatusCode::OK, &state));
    let body = json!({ "ok": true, "items": 0, "lease": claim("a", epoch) });
    let status_path = "/v1/ingest/status/github:o%2Fa";
    let (status, body) = send(&o.app, Request::put(status_path), Some("tok-i1"), body).await;
    assert_eq!(
        (status, body["near_cap"].as_bool()),
        (StatusCode::OK, Some(false))
    );
}
