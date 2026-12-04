//! Feature records on `/v1/work/records`: only an org admin, until the feature
//! routes check owners and deciders.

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
