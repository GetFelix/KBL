//! Feature records: on `/v1/work/records` only from an org admin, and on the
//! feature routes from the role each one needs.

use kbl_core::org::Role;

use super::*;

const F: &str = "f1";

/// One record of every feature kind, and a `proposed` that would make a feature.
fn feature_records() -> Vec<Value> {
    let commit = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";
    vec![
        json!({"kind": "feature_created", "item": F, "title": "t", "owner": "ops", "source": "github", "repo": "o/r", "items": 60, "max_depth": 4}),
        json!({"kind": "feature_owner_set", "item": F, "owner": "lee"}),
        json!({"kind": "spec_linked", "item": F, "repo": "o/r", "path": "docs/spec.md"}),
        json!({"kind": "spec_published", "item": F, "commit": commit, "covers": [1]}),
        json!({"kind": "thread_entry", "item": F, "n": 1, "entry_kind": "question", "text": "q"}),
        json!({"kind": "thread_resolved", "item": F, "entry": 1}),
        json!({"kind": "ruling_committed", "item": F, "n": 1, "title": "D1", "text": "d", "expected_version": 0}),
        json!({"kind": "ruling_proposed", "item": F, "p": 1, "title": "P1", "text": "p"}),
        json!({"kind": "proposal_accepted", "item": F, "p": 1, "ruling": 2}),
        json!({"kind": "proposal_rejected", "item": F, "p": 1, "reason": "no"}),
        json!({"kind": "feature_closed", "item": F, "reason": "done"}),
        json!({"kind": "feature_reopened", "item": F, "reason": "again"}),
        json!({"kind": "proposed", "item": "f2", "parent": null, "key": "k", "work": "feature", "title": "t"}),
    ]
}

async fn post(app: &Router, token: &str, record: &Value) -> (StatusCode, Value) {
    call(
        app,
        "/v1/work/records",
        Some(token),
        json!({ "record": record }),
    )
    .await
}

#[tokio::test]
async fn a_person_who_is_not_an_org_admin_writes_no_feature_record() {
    let o = org_app_with(
        r#"{"agents":{"tok-w1":"w1"},"people":{"tok-ops":"ops","tok-lee":"lee"}}"#,
        Some(r#"{"people":{"tok-ops":"ops"}}"#),
    )
    .await;
    let org = &o.teams.org().unwrap().org;
    let lee = Key::new("lee").unwrap();
    let added = OrgRecord::PersonAdded {
        person: lee.clone(),
        token_sha256: TokenHash::of("tok-lee-org"),
        subject: None,
    };
    org.append(Key::new("ops").unwrap(), added).await.unwrap();
    let viewer = OrgRecord::RoleGranted {
        team: Some(name("default")),
        person: lee,
        role: Role::Viewer,
        repos: Vec::new(),
    };
    org.append(Key::new("ops").unwrap(), viewer).await.unwrap();
    for record in feature_records() {
        let (status, body) = post(&o.app, "tok-lee", &record).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{record}: {body}");
        assert_eq!(why(&body), Some("org_admin_only"), "{record}");
    }
    // Without teams nobody is an org admin, so no person token writes them either.
    let plain = app().await;
    for record in feature_records() {
        let (status, body) = post(&plain, "tok-gab", &record).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{record}: {body}");
    }
    // Other records still pass for a team person.
    let (status, _) = call(&plain, "/v1/work/records", Some("tok-gab"), imported("a1")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn an_org_admin_writes_feature_records() {
    let o = org_app().await;
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V30});
    let (status, body) = post(&o.app, "tok-ops", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let records = feature_records();
    let (status, body) = post(&o.app, "tok-ops", &records[0]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let offset = body["offset"].as_u64().unwrap();
    let commit = json!({"kind": "ruling_committed", "item": F, "n": 1, "title": "D1", "text": "d", "expected_version": offset});
    let (status, body) = post(&o.app, "tok-ops", &commit).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// `ops` (org admin) raises the log to format 30 and creates a feature: its id.
async fn featured(app: &Router) -> String {
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V30});
    let (status, body) = post(app, "tok-ops", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        app,
        "/v1/work/features",
        Some("tok-ops"),
        json!({"title": "Retention windows", "repo": "o/r"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["item"].as_str().unwrap().to_owned()
}

async fn page(app: &Router, f: &str) -> Value {
    let (status, body) = call(
        app,
        "/v1/work/features/get",
        Some("tok-ops"),
        json!({ "feature": f }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test]
async fn an_org_admin_proposes_accepts_and_commits_through_the_routes() {
    let o = org_app().await;
    let f = featured(&o.app).await;
    let v = page(&o.app, &f).await["version"].as_u64().unwrap();
    let (status, body) = call(
        &o.app,
        "/v1/work/features/rulings/propose",
        Some("tok-ops"),
        json!({"feature": f, "title": "P1", "text": "windows per segment"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["proposal"], 1);
    let accept = json!({"feature": f, "proposal": 1, "expected_version": v, "text": "edited", "request_key": "acc-1"});
    let (status, first) = call(
        &o.app,
        "/v1/work/features/proposals/accept",
        Some("tok-ops"),
        accept.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    // A retry with the key writes nothing more.
    let (status, again) = call(
        &o.app,
        "/v1/work/features/proposals/accept",
        Some("tok-ops"),
        accept,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["replayed"], true);
    assert_eq!(again["offset"], first["offset"]);
    let p = page(&o.app, &f).await;
    assert_eq!(p["rulings"][0]["text"], "edited");
    assert_eq!(p["proposals"][0]["text"], "windows per segment");
    // The version the person read before the accept is stale now.
    let (status, body) = call(
        &o.app,
        "/v1/work/features/rulings/commit",
        Some("tok-ops"),
        json!({"feature": f, "title": "D2", "text": "t", "expected_version": v}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(why(&body), Some("rulings_moved"));
    assert_eq!(body["version"], p["version"]);
    assert_eq!(body["current"], json!([1]));
    // `affects` comes with stale work; until then it is refused, not dropped.
    let (status, _) = call(
        &o.app,
        "/v1/work/features/rulings/commit",
        Some("tok-ops"),
        json!({"feature": f, "title": "D2", "text": "t", "expected_version": p["version"], "affects": ["a1"]}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn only_an_org_admin_commits_and_an_agent_writes_nothing() {
    let o = org_app_with(
        r#"{"agents":{"tok-w1":"w1"},"people":{"tok-ops":"ops","tok-lee":"lee"}}"#,
        Some(r#"{"people":{"tok-ops":"ops"}}"#),
    )
    .await;
    let f = featured(&o.app).await;
    let v = page(&o.app, &f).await["version"].as_u64().unwrap();
    let commit = json!({"feature": f, "title": "D1", "text": "t", "expected_version": v});
    let thread = json!({"feature": f, "kind": "comment", "text": "hi"});
    // A person of the token file with no grant on the org log is a team admin.
    let (status, body) = call(
        &o.app,
        "/v1/work/features/rulings/commit",
        Some("tok-lee"),
        commit.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(why(&body), Some("decider_required"));
    let (status, body) = call(
        &o.app,
        "/v1/work/features/thread",
        Some("tok-lee"),
        thread.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Granted viewer on the org log, the same person may not write on the thread.
    let org = &o.teams.org().unwrap().org;
    let added = OrgRecord::PersonAdded {
        person: Key::new("lee").unwrap(),
        token_sha256: TokenHash::of("tok-lee-org"),
        subject: None,
    };
    org.append(Key::new("ops").unwrap(), added).await.unwrap();
    let viewer = OrgRecord::RoleGranted {
        team: Some(name("default")),
        person: Key::new("lee").unwrap(),
        role: Role::Viewer,
        repos: Vec::new(),
    };
    org.append(Key::new("ops").unwrap(), viewer).await.unwrap();
    let (status, body) = call(
        &o.app,
        "/v1/work/features/thread",
        Some("tok-lee"),
        thread.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(why(&body), Some("reviewer_required"));
    let propose = json!({"feature": f, "title": "P1", "text": "t"});
    for (path, body) in [
        ("/v1/work/features/rulings/commit", &commit),
        ("/v1/work/features/thread", &thread),
        ("/v1/work/features/rulings/propose", &propose),
    ] {
        let (status, body) = call(&o.app, path, Some("tok-w1"), body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
    }
    let (status, body) = call(
        &o.app,
        "/v1/work/features/rulings/commit",
        Some("tok-ops"),
        commit,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // An owner who is not in the team is refused.
    let (status, body) = call(
        &o.app,
        "/v1/work/features",
        Some("tok-ops"),
        json!({"title": "t", "repo": "o/r", "owner": "stranger"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(why(&body), Some("not_member"));
}

#[tokio::test]
async fn without_an_org_log_a_token_file_person_decides() {
    // `/v1/me` calls this person an org admin, and the feature routes agree.
    let plain = app().await;
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V30});
    let (status, body) = post(&plain, "tok-gab", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        &plain,
        "/v1/work/features",
        Some("tok-gab"),
        json!({"title": "t", "repo": "o/r"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let f = body["item"].as_str().unwrap().to_owned();
    let (_, page) = call(
        &plain,
        "/v1/work/features/get",
        Some("tok-gab"),
        json!({ "feature": f }),
    )
    .await;
    let commit =
        json!({"feature": f, "title": "D1", "text": "t", "expected_version": page["version"]});
    let (status, body) = call(
        &plain,
        "/v1/work/features/rulings/commit",
        Some("tok-gab"),
        commit,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn the_rulings_route_is_for_the_agent_holding_the_item() {
    let o = org_app().await;
    let f = featured(&o.app).await;
    let body = json!({"item": f, "ack": true});
    for token in [Some("tok-ops"), None] {
        let (status, answer) = call(&o.app, "/v1/work/rulings", token, body.clone()).await;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED),
            "{token:?}: {status} {answer}"
        );
    }
    // An agent that holds nothing reads nothing and writes nothing.
    let before = page(&o.app, &f).await;
    let (status, answer) = call(&o.app, "/v1/work/rulings", Some("tok-w1"), body).await;
    assert_ne!(status, StatusCode::OK, "{answer}");
    assert_eq!(page(&o.app, &f).await, before);
}
