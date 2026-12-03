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
