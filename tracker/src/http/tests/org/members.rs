//! `/v1/teams/{team}/members`: who may write a role or the decider grant, what
//! the log refuses, and what each role lets a person call.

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
    let other = json!({"person": "lee", "role": "org_admin"});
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

fn member(person: &str, role: &str, repos: &[&str]) -> Value {
    json!({"person": person, "role": role, "repos": repos})
}

/// Adds `person` with `role` through the route and returns their new token.
async fn add(o: &OrgApp, person: &str, role: &str, repos: &[&str]) -> String {
    let body = member(person, role, repos);
    let (status, body) = call(&o.app, MEMBERS, Some("tok-adm"), body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["token"].as_str().expect("a new token").to_owned()
}

/// Puts one item on `o/r` and one on `o/other`.
async fn items(o: &OrgApp) {
    for (id, repo) in [("a1", "o/r"), ("b1", "o/other")] {
        // An import's repo is its source and the issue's `owner/repo#n`.
        let mut record = imported(id);
        record["record"]["source"] = json!("github");
        record["record"]["upstream_id"] = json!(format!("{repo}#1"));
        let (status, body) = call(&o.app, "/v1/work/records", Some("tok-ops"), record).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
}

#[tokio::test]
async fn each_route_needs_its_role_and_a_refused_call_writes_nothing() {
    let o = team().await;
    items(&o).await;
    let viewer = add(&o, "vic", "viewer", &[]).await;
    let reviewer = add(&o, "ray", "reviewer", &[]).await;
    let triager = add(&o, "tess", "triager", &[]).await;
    let before = o.broker("default").published().len();
    let note = json!({"item": "a1", "input": "review_comment", "text": {"text": "hi"}});
    let tier = json!({"item": "a1", "tier": 1});
    let pause = json!({"paused": true});
    for (token, path, body, want) in [
        (&viewer, "/v1/work/note", &note, "reviewer_required"),
        (&reviewer, "/v1/work/tier", &tier, "triager_required"),
        (&triager, "/v1/work/claims/pause", &pause, "admin_required"),
    ] {
        let (status, reply) = call(&o.app, path, Some(token), body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {reply}");
        assert_eq!(why(&reply), Some(want), "{path}");
    }
    assert_eq!(o.broker("default").published().len(), before);
    let (status, _) = get_json(&o.app, "/v1/work/items", Some(&viewer)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, reply) = call(&o.app, "/v1/work/note", Some(&reviewer), note).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let (status, reply) = call(&o.app, "/v1/work/tier", Some(&triager), tier).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
}

#[tokio::test]
async fn a_role_narrowed_to_a_repo_is_a_viewers_outside_it() {
    let o = team().await;
    items(&o).await;
    let token = add(&o, "nia", "triager", &["github:o/r"]).await;
    let tier = |item: &str| json!({"item": item, "tier": 1});
    let (status, reply) = call(&o.app, "/v1/work/tier", Some(&token), tier("a1")).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let both = json!({"item": "a1", "to": "b1"});
    let flake = json!({"flake": "f"});
    for (path, body) in [
        ("/v1/work/tier", tier("b1")),
        ("/v1/work/tier", tier("nope")),
        ("/v1/work/relate", both),
        ("/v1/work/flakes/clear", flake),
    ] {
        let (status, reply) = call(&o.app, path, Some(&token), body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path} {body}: {reply}");
    }
    let (_, me) = get_json(&o.app, "/v1/me", Some(&token)).await;
    assert_eq!(me["org_admin"], false);
    assert_eq!(me["teams"][0]["role"], "triager");
    assert_eq!(me["teams"][0]["repos"], json!(["github:o/r"]));
}

#[tokio::test]
async fn the_log_says_who_granted_a_role_and_a_removed_member_is_out() {
    let o = team().await;
    let token = add(&o, "vic", "viewer", &[]).await;
    let vic = Key::new("vic").unwrap();
    let state = o.teams.org().unwrap().org.state().await;
    let held = state.member(&name("default"), &vic).unwrap();
    assert_eq!(held.role, Role::Viewer);
    assert_eq!(held.granted_by, Key::new("adm").unwrap());
    // A second grant changes the role and keeps the token.
    let raised = member("vic", "reviewer", &[]);
    let (status, reply) = call(&o.app, MEMBERS, Some("tok-adm"), raised).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["token"], Value::Null);
    let path = format!("{MEMBERS}/vic");
    let gone = Request::delete(path.as_str());
    let (status, reply) = send(&o.app, gone, Some("tok-adm"), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    let (status, _) = get_json(&o.app, "/v1/work/items", Some(&token)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // A token-file person with no role on the log is refused too.
    let (status, reply) = get_json(&o.app, "/v1/work/items", Some("tok-out")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{reply}");
    assert_eq!(why(&reply), Some("not_a_team_person"));
}

#[tokio::test]
async fn a_refused_grant_adds_nobody() {
    let o = team().await;
    let before = o.org.published().len();
    for (body, want) in [
        (member("new", "viewer", &["github:x/y"]), "unknown_source"),
        (member("new", "admin", &["github:o/r"]), "role_scope"),
    ] {
        let (status, reply) = call(&o.app, MEMBERS, Some("tok-adm"), body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{reply}");
        assert_eq!(why(&reply), Some(want));
    }
    assert_eq!(o.org.published().len(), before);
}
