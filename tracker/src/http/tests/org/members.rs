//! The decider grant over `/v1/teams/{team}/members`: who may write it, what
//! the log refuses, and that a grant it wrote opens the deciding routes.

use kbl_core::org::{Role, TokenHash};

use super::*;

const MEMBERS: &str = "/v1/teams/default/members";

/// `ops` is the org admin. `adm` is a team admin, `rev` a reviewer, `lee` a
/// viewer who may be granted, and `out` has no place in the team.
async fn team() -> OrgApp {
    let o = org_app_with(
        r#"{"agents":{"tok-w1":"w1"},"people":{"tok-ops":"ops","tok-adm":"adm","tok-rev":"rev","tok-lee":"lee","tok-out":"out"}}"#,
        Some(r#"{"people":{"tok-ops":"ops"}}"#),
    )
    .await;
    let org = &o.teams.org().unwrap().org;
    let ops = || Key::new("ops").unwrap();
    for (who, role) in [
        ("adm", Some(Role::Admin)),
        ("rev", Some(Role::Reviewer)),
        ("lee", Some(Role::Viewer)),
        ("out", None),
    ] {
        let person = Key::new(who).unwrap();
        let added = OrgRecord::PersonAdded {
            person: person.clone(),
            token_sha256: TokenHash::of(&format!("org-{who}")),
            subject: None,
        };
        org.append(ops(), added).await.unwrap();
        if let Some(role) = role {
            let granted = OrgRecord::RoleGranted {
                team: Some(name("default")),
                person,
                role,
                repos: Vec::new(),
            };
            org.append(ops(), granted).await.unwrap();
        }
    }
    let source = OrgRecord::SourceAdded {
        team: name("default"),
        source: "github:o/r".into(),
    };
    org.append(ops(), source).await.unwrap();
    o
}

async fn raise(o: &OrgApp) {
    let rec = json!({"record": {"kind": "format_raised", "to": 4}});
    let (status, body) = call(&o.app, "/v1/org/records", Some("tok-ops"), rec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

fn grant(person: &str, repos: &[&str]) -> Value {
    json!({"person": person, "role": "decider", "repos": repos})
}

async fn revoke(o: &OrgApp, token: &str, person: &str) -> (StatusCode, Value) {
    let path = format!("{MEMBERS}/{person}/decider");
    send(
        &o.app,
        Request::delete(path.as_str()),
        Some(token),
        Value::Null,
    )
    .await
}

#[tokio::test]
async fn a_grant_waits_for_the_org_format_and_the_log_checks_it() {
    let o = team().await;
    let (status, body) = call(&o.app, MEMBERS, Some("tok-ops"), grant("lee", &[])).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(why(&body), Some("format"));
    raise(&o).await;
    let cases = [
        ("out", vec![], "not_member"),
        ("nobody", vec![], "unknown_person"),
        ("lee", vec!["github:x/y"], "unknown_source"),
    ];
    for (person, repos, want) in cases {
        let (status, body) = call(&o.app, MEMBERS, Some("tok-ops"), grant(person, &repos)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{person}: {body}");
        assert_eq!(why(&body), Some(want), "{person}");
    }
    let (status, body) = call(&o.app, MEMBERS, Some("tok-ops"), grant("lee", &[])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["changed"], true);
    let (_, again) = call(&o.app, MEMBERS, Some("tok-ops"), grant("lee", &[])).await;
    assert_eq!(again["changed"], false);
    let other = json!({"person": "lee", "role": "reviewer"});
    let (status, body) = call(&o.app, MEMBERS, Some("tok-ops"), other).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(why(&body), Some("role_not_supported"));
}

#[tokio::test]
async fn only_a_team_admin_or_an_org_admin_grants_and_revokes() {
    let o = team().await;
    raise(&o).await;
    for token in ["tok-rev", "tok-lee", "tok-out", "tok-w1"] {
        let (status, body) = call(&o.app, MEMBERS, Some(token), grant("lee", &[])).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}: {body}");
        let (status, body) = revoke(&o, token, "lee").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}: {body}");
    }
    let (status, _) = call(&o.app, MEMBERS, None, grant("lee", &[])).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let lee = Key::new("lee").unwrap();
    let state = o.teams.org().unwrap().org.state().await;
    assert!(state.decider_in(&name("default"), &lee).is_none());
    let (status, body) = call(&o.app, MEMBERS, Some("tok-adm"), grant("lee", &[])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let state = o.teams.org().unwrap().org.state().await;
    let held = state.decider_in(&name("default"), &lee).unwrap();
    assert_eq!(held.granted_by, Key::new("adm").unwrap());
    let (status, body) = revoke(&o, "tok-adm", "lee").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["changed"], true);
}

#[tokio::test]
async fn a_granted_decider_commits_on_the_repo_and_a_revoked_one_stops() {
    let o = team().await;
    raise(&o).await;
    let work = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V30});
    let work = json!({ "record": work });
    let (status, body) = call(&o.app, "/v1/work/records", Some("tok-ops"), work).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, made) = call(
        &o.app,
        "/v1/work/features",
        Some("tok-ops"),
        json!({"title": "t", "repo": "o/r"}),
    )
    .await;
    let f = made["item"].as_str().unwrap().to_owned();
    let path = "/v1/work/features/rulings/commit";
    let commit = |v: u64| json!({"feature": f, "title": "D", "text": "t", "expected_version": v});
    let get = json!({"feature": f});
    let page = call(
        &o.app,
        "/v1/work/features/get",
        Some("tok-ops"),
        get.clone(),
    )
    .await;
    let v = page.1["version"].as_u64().unwrap();
    let (status, _) = call(&o.app, path, Some("tok-lee"), commit(v)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = call(
        &o.app,
        MEMBERS,
        Some("tok-adm"),
        grant("lee", &["github:o/r"]),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(&o.app, path, Some("tok-lee"), commit(v)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(revoke(&o, "tok-ops", "lee").await.0, StatusCode::OK);
    let page = call(&o.app, "/v1/work/features/get", Some("tok-ops"), get).await;
    let v = page.1["version"].as_u64().unwrap();
    let (status, body) = call(&o.app, path, Some("tok-lee"), commit(v)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
}
