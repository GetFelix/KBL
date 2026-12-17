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
        json!({"kind": "plan_approved", "item": F, "split": "s1"}),
        json!({"kind": "thread_entry", "item": F, "n": 1, "entry_kind": "question", "text": "q"}),
        json!({"kind": "thread_resolved", "item": F, "entry": 1}),
        json!({"kind": "ruling_committed", "item": F, "n": 1, "title": "D1", "text": "d", "expected_version": 0}),
        json!({"kind": "ruling_proposed", "item": F, "p": 1, "title": "P1", "text": "p"}),
        json!({"kind": "spec_fetched", "item": F, "commit": commit, "digest": "b-mXcCjMmOz5XV1OgkeNqCWs1zAHbofvCWyf4lneUlhRc"}),
        json!({"kind": "proposal_source_changed", "item": F, "p": 1, "change": {"state": "removed"}}),
        json!({"kind": "writeback_posted", "item": F, "ruling": 1, "url": "https://github.com/o/r/issues/1#issuecomment-1"}),
        json!({"kind": "writeback_failed", "item": F, "ruling": 1, "why": "x"}),
        json!({"kind": "writeback_retried", "item": F, "ruling": 1}),
        json!({"kind": "proposal_accepted", "item": F, "p": 1, "ruling": 2}),
        json!({"kind": "proposal_rejected", "item": F, "p": 1, "reason": "no"}),
        json!({"kind": "feature_closed", "item": F, "reason": "done"}),
        json!({"kind": "feature_reopened", "item": F, "reason": "again"}),
        json!({"kind": "doc_linked", "item": F, "a": 1, "doc_kind": "api", "repo": "o/r", "path": "api/a.yaml", "title": "A"}),
        json!({"kind": "doc_unlinked", "item": F, "a": 1}),
        json!({"kind": "doc_rel_added", "item": F, "l": 1, "from": 1, "to": 2, "rel": "uses"}),
        json!({"kind": "doc_rel_removed", "item": F, "l": 1}),
        json!({"kind": "item_doc_linked", "item": "t1", "a": 1, "role": "reads"}),
        json!({"kind": "item_doc_unlinked", "item": "t1", "a": 1}),
        json!({"kind": "edge_added", "item": "t1", "on": "t2", "why": "x"}),
        json!({"kind": "edge_removed", "item": "t1", "on": "t2"}),
        json!({"kind": "dependency_dismissed", "item": "t1", "on": "t2"}),
        json!({"kind": "dependency_restored", "item": "t1", "on": "t2"}),
        json!({"kind": "analysis_requested", "item": F}),
        json!({"kind": "analysis_proposed", "item": F, "q": 1, "link": {"what": "edge", "item": "t1", "on": "t2"}, "reason": "x", "source": {"kind": "agent", "agent": "w1", "item": "a1", "attempt": 1}}),
        json!({"kind": "analysis_accepted", "item": F, "q": 1}),
        json!({"kind": "analysis_rejected", "item": F, "q": 1, "reason": "no"}),
        json!({"kind": "proposed", "item": "a2", "parent": F, "key": "a", "work": "analysis", "title": "t"}),
        json!({"kind": "proposed", "item": "f2", "parent": null, "key": "k", "work": "feature", "title": "t"}),
    ]
}

pub(super) async fn post(app: &Router, token: &str, record: &Value) -> (StatusCode, Value) {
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

#[tokio::test]
async fn an_org_admin_links_a_doc_once_the_log_is_at_format_31() {
    let o = org_app().await;
    let doc = json!({"kind": "doc_linked", "item": F, "a": 1, "doc_kind": "api", "repo": "o/r", "path": "api/a.yaml", "title": "A"});
    let make = &feature_records()[0];
    let raise30 = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V30});
    assert_eq!(post(&o.app, "tok-ops", &raise30).await.0, StatusCode::OK);
    assert_eq!(post(&o.app, "tok-ops", make).await.0, StatusCode::OK);
    // Until the raise to 31 the tracker refuses it for the format and writes nothing.
    let (status, body) = post(&o.app, "tok-ops", &doc).await;
    assert_ne!(status, StatusCode::OK, "{body}");
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V31});
    assert_eq!(post(&o.app, "tok-ops", &raise).await.0, StatusCode::OK);
    let (status, body) = post(&o.app, "tok-ops", &doc).await;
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

pub(super) async fn page(app: &Router, f: &str) -> Value {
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
    // `affects` names built items; one that is not is refused, and unknown fields still are.
    let at = p["version"].clone();
    let body = json!({"feature": f, "title": "D2", "text": "t", "expected_version": at, "affects": ["a1"]});
    let (status, body) = call(
        &o.app,
        "/v1/work/features/rulings/commit",
        Some("tok-ops"),
        body,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(why(&body), Some("bad_affects"));
    let body =
        json!({"feature": f, "title": "D2", "text": "t", "expected_version": at, "stale": []});
    let (status, _) = call(
        &o.app,
        "/v1/work/features/rulings/commit",
        Some("tok-ops"),
        body,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn a_viewer_does_not_commit_and_an_agent_writes_nothing() {
    let o = org_app_with(
        r#"{"agents":{"tok-w1":"w1"},"people":{"tok-ops":"ops","tok-lee":"lee"}}"#,
        Some(r#"{"people":{"tok-ops":"ops"}}"#),
    )
    .await;
    let f = featured(&o.app).await;
    let v = page(&o.app, &f).await["version"].as_u64().unwrap();
    let commit = json!({"feature": f, "title": "D1", "text": "t", "expected_version": v});
    let thread = json!({"feature": f, "kind": "comment", "text": "hi"});
    // With an org log, a person of the token file with no role on it has none.
    let (status, body) = call(
        &o.app,
        "/v1/work/features/thread",
        Some("tok-lee"),
        thread.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(why(&body), Some("not_a_team_person"));
    // Granted viewer on the org log, the person may not write on the thread.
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

const DECIDING: [&str; 9] = [
    "/v1/work/features/spec/link",
    "/v1/work/features/spec/publish",
    "/v1/work/features/plan/approve",
    "/v1/work/features/thread/resolve",
    "/v1/work/features/rulings/commit",
    "/v1/work/features/rulings/supersede",
    "/v1/work/features/proposals/accept",
    "/v1/work/features/proposals/reject",
    "/v1/work/features/stale",
];

/// The body each deciding route takes for `f` at ruling-set version `v`.
fn deciding_body(path: &str, f: &str, v: u64) -> Value {
    match path {
        "/v1/work/features/spec/link" => json!({"feature": f, "repo": "o/r", "path": "docs/s.md"}),
        "/v1/work/features/spec/publish" => {
            json!({"feature": f, "commit": "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3"})
        }
        "/v1/work/features/plan/approve" => json!({"feature": f, "split": "s1"}),
        "/v1/work/features/thread/resolve" => json!({"feature": f, "entry": 1}),
        "/v1/work/features/rulings/commit" => {
            json!({"feature": f, "title": "D", "text": "t", "expected_version": v})
        }
        "/v1/work/features/rulings/supersede" => {
            json!({"feature": f, "supersedes": 1, "title": "D", "text": "t", "expected_version": v})
        }
        "/v1/work/features/proposals/accept" => {
            json!({"feature": f, "proposal": 1, "expected_version": v})
        }
        "/v1/work/features/stale" => json!({"feature": f, "items": ["x1"], "why": "w"}),
        _ => json!({"feature": f, "proposal": 1, "reason": "no"}),
    }
}

/// An org with `ops` as org admin, a reviewer `rae` and four viewers: `lee` decides on
/// `github:o/r`, `kim` only on `github:o/other`, `pat` has no grant, and
/// `ann` decides everywhere.
pub(super) async fn with_deciders() -> OrgApp {
    let o = org_app_with(
        r#"{"agents":{"tok-w1":"w1"},"people":{"tok-ops":"ops","tok-lee":"lee","tok-kim":"kim","tok-pat":"pat","tok-ann":"ann","tok-rae":"rae"},"ingest":{"tok-i1":"i1"}}"#,
        Some(r#"{"people":{"tok-ops":"ops"}}"#),
    )
    .await;
    let org = &o.teams.org().unwrap().org;
    let ops = || Key::new("ops").unwrap();
    // A reviewer with no decider grant, who may propose and nothing more.
    let rae = Key::new("rae").unwrap();
    let added = OrgRecord::PersonAdded {
        person: rae.clone(),
        token_sha256: TokenHash::of("org-rae"),
        subject: None,
    };
    org.append(ops(), added).await.unwrap();
    let reviewer = OrgRecord::RoleGranted {
        team: Some(name("default")),
        person: rae,
        role: Role::Reviewer,
        repos: Vec::new(),
    };
    org.append(ops(), reviewer).await.unwrap();
    org.append(ops(), OrgRecord::FormatRaised { to: 4 })
        .await
        .unwrap();
    for source in ["github:o/r", "github:o/other"] {
        let added = OrgRecord::SourceAdded {
            team: name("default"),
            source: source.into(),
        };
        org.append(ops(), added).await.unwrap();
    }
    let grants = [
        ("lee", vec!["github:o/r"]),
        ("kim", vec!["github:o/other"]),
        ("pat", vec![]),
        ("ann", vec![]),
    ];
    for (who, repos) in grants {
        let person = Key::new(who).unwrap();
        let added = OrgRecord::PersonAdded {
            person: person.clone(),
            token_sha256: TokenHash::of(&format!("org-{who}")),
            subject: None,
        };
        org.append(ops(), added).await.unwrap();
        let viewer = OrgRecord::RoleGranted {
            team: Some(name("default")),
            person: person.clone(),
            role: Role::Viewer,
            repos: Vec::new(),
        };
        org.append(ops(), viewer).await.unwrap();
        if who != "pat" {
            let decider = OrgRecord::RoleGranted {
                team: Some(name("default")),
                person,
                role: Role::Decider,
                repos: repos.into_iter().map(String::from).collect(),
            };
            org.append(ops(), decider).await.unwrap();
        }
    }
    o
}

#[tokio::test]
async fn every_deciding_route_refuses_a_caller_without_a_covering_grant() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    for path in DECIDING {
        let before = page(&o.app, &f).await;
        let v = before["version"].as_u64().unwrap();
        let body = deciding_body(path, &f, v);
        // No grant, a grant on another repo, an agent and no token at all.
        for token in [Some("tok-pat"), Some("tok-kim"), Some("tok-w1"), None] {
            let (status, answer) = call(&o.app, path, token, body.clone()).await;
            assert!(
                matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED),
                "{path} {token:?}: {status} {answer}"
            );
            if token == Some("tok-pat") || token == Some("tok-kim") {
                assert_eq!(why(&answer), Some("decider_required"), "{path} {token:?}");
            }
        }
        assert_eq!(page(&o.app, &f).await, before, "{path} wrote");
        // A decider on the repo and one on every repo get past the check.
        for token in ["tok-lee", "tok-ann"] {
            let (status, answer) = call(&o.app, path, Some(token), body.clone()).await;
            assert_ne!(status, StatusCode::FORBIDDEN, "{path} {token}: {answer}");
        }
    }
}

#[tokio::test]
async fn a_decider_on_the_repo_commits_and_a_revoked_one_does_not() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let v = page(&o.app, &f).await["version"].as_u64().unwrap();
    let commit = deciding_body("/v1/work/features/rulings/commit", &f, v);
    let path = "/v1/work/features/rulings/commit";
    let (status, body) = call(&o.app, path, Some("tok-kim"), commit.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(page(&o.app, &f).await["version"].as_u64().unwrap(), v);
    let (status, body) = call(&o.app, path, Some("tok-lee"), commit.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let now = page(&o.app, &f).await["version"].as_u64().unwrap();
    let revoke = OrgRecord::RoleRevoked {
        team: Some(name("default")),
        person: Key::new("lee").unwrap(),
        role: Some(Role::Decider),
    };
    let org = &o.teams.org().unwrap().org;
    org.append(Key::new("ops").unwrap(), revoke).await.unwrap();
    let again = deciding_body(path, &f, now);
    let (status, body) = call(&o.app, path, Some("tok-lee"), again).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(why(&body), Some("decider_required"));
}

#[tokio::test]
async fn the_owner_decides_on_their_own_feature_and_only_there() {
    let o = with_deciders().await;
    let theirs = featured(&o.app).await;
    let (status, body) = call(
        &o.app,
        "/v1/work/features",
        Some("tok-ops"),
        json!({"title": "Pat's", "repo": "o/r", "owner": "pat"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mine = body["item"].as_str().unwrap().to_owned();
    let path = "/v1/work/features/rulings/commit";
    for (f, want) in [(&mine, StatusCode::OK), (&theirs, StatusCode::FORBIDDEN)] {
        let v = page(&o.app, f).await["version"].as_u64().unwrap();
        let (status, body) = call(&o.app, path, Some("tok-pat"), deciding_body(path, f, v)).await;
        assert_eq!(status, want, "{body}");
    }
}

#[tokio::test]
async fn a_person_whose_role_was_revoked_is_refused_on_every_feature_route() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let org = &o.teams.org().unwrap().org;
    let revoke = OrgRecord::RoleRevoked {
        team: Some(name("default")),
        person: Key::new("lee").unwrap(),
        role: None,
    };
    org.append(Key::new("ops").unwrap(), revoke).await.unwrap();
    let before = page(&o.app, &f).await;
    let v = before["version"].as_u64().unwrap();
    let mut routes: Vec<(&str, Value)> = DECIDING
        .iter()
        .map(|p| (*p, deciding_body(p, &f, v)))
        .collect();
    routes.extend([
        (
            "/v1/work/features/owner",
            json!({"feature": f, "owner": "lee"}),
        ),
        (
            "/v1/work/features/close",
            json!({"feature": f, "reason": "r"}),
        ),
        (
            "/v1/work/features/reopen",
            json!({"feature": f, "reason": "r"}),
        ),
        (
            "/v1/work/features/thread",
            json!({"feature": f, "kind": "comment", "text": "t"}),
        ),
    ]);
    for (path, body) in routes {
        let (status, answer) = call(&o.app, path, Some("tok-lee"), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {answer}");
        assert_eq!(why(&answer), Some("not_a_team_person"), "{path}");
    }
    assert_eq!(page(&o.app, &f).await, before);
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

#[tokio::test]
async fn a_decider_publishes_the_spec_and_gets_the_split() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let link = "/v1/work/features/spec/link";
    let (status, body) = call(&o.app, link, Some("tok-lee"), deciding_body(link, &f, 0)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let path = "/v1/work/features/spec/publish";
    let publish = deciding_body(path, &f, 0);
    let (status, body) = call(&o.app, path, Some("tok-lee"), publish.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["split"].is_string(), "{body}");
    let page = page(&o.app, &f).await;
    assert_eq!(page["published"].as_array().unwrap().len(), 1);
    assert_eq!(page["published"][0]["by"], "lee");
    // Unknown fields are refused, and `covers` names only known rulings.
    let mut extra = publish.clone();
    extra["digest"] = json!("x");
    let (status, _) = call(&o.app, path, Some("tok-lee"), extra).await;
    assert!(status.is_client_error());
    let mut cover = deciding_body(path, &f, 0);
    cover["commit"] = json!("8d2f0b5c3e4a516273849506b7c8d9e0f1a2b3c4");
    cover["covers"] = json!([7]);
    let (status, _) = call(&o.app, path, Some("tok-lee"), cover).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn the_records_route_cannot_open_a_spec_update_or_publish_for_an_agent() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let before = page(&o.app, &f).await;
    let crafted = json!({"kind": "proposed", "item": "u1", "parent": f, "key": "u", "work": "spec_update", "title": "t"});
    let (status, body) = post(&o.app, "tok-ops", &crafted).await;
    assert_ne!(status, StatusCode::OK, "{body}");
    let publish = json!({"kind": "spec_published", "item": f, "commit": "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3"});
    for token in ["tok-w1", "tok-lee"] {
        let (status, body) = post(&o.app, token, &publish).await;
        assert_ne!(status, StatusCode::OK, "{token}: {body}");
    }
    assert_eq!(page(&o.app, &f).await, before);
}

#[tokio::test]
async fn an_affects_that_names_no_built_item_is_refused_and_writes_nothing() {
    let o = org_app().await;
    let f = featured(&o.app).await;
    let before = page(&o.app, &f).await;
    let v = before["version"].as_u64().unwrap();
    let path = "/v1/work/features/rulings/commit";
    let body =
        json!({"feature": f, "title": "D", "text": "t", "expected_version": v, "affects": [f]});
    let (status, answer) = call(&o.app, path, Some("tok-ops"), body).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(why(&answer), Some("bad_affects"));
    assert_eq!(page(&o.app, &f).await, before);
    // A person marking by hand gets the same answer for an item that is not built.
    let stale = json!({"feature": f, "items": ["nope"], "why": "w"});
    let (status, answer) = call(&o.app, "/v1/work/features/stale", Some("tok-ops"), stale).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(why(&answer), Some("bad_affects"));
}

#[tokio::test]
async fn the_budget_goes_up_for_the_owner_or_an_admin_and_never_past_the_ceiling() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let path = "/v1/work/features/budget";
    // Not the owner (ops) or an admin: a decider, a viewer and an agent.
    for token in ["tok-lee", "tok-pat", "tok-w1"] {
        let body = json!({"feature": f, "items": 80});
        let (status, answer) = call(&o.app, path, Some(token), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}: {answer}");
    }
    let go = |body: Value| call(&o.app, path, Some("tok-ops"), body);
    let (status, answer) = go(json!({"feature": f, "items": 80, "max_depth": 5})).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        (answer["items"].clone(), answer["max_depth"].clone()),
        (json!(80), json!(5))
    );
    for (body, want) in [
        (json!({"feature": f, "items": 201}), "over_ceiling"),
        (json!({"feature": f, "max_depth": 7}), "over_ceiling"),
        (json!({"feature": f, "items": 79}), "budget_not_raised"),
        (json!({"feature": f, "max_depth": 4}), "budget_not_raised"),
        (json!({"feature": f, "items": 80}), "no_change"),
    ] {
        let (status, answer) = go(body.clone()).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}: {answer}");
        assert_eq!(why(&answer), Some(want), "{body}");
    }
    let (status, _) = go(json!({"feature": f})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_generic_budget_route_leaves_a_features_budget_alone() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let body = json!({"root": f, "items_left": 0, "max_depth": 6, "cost_left_micros": 1, "redos_per_item": 1});
    // A viewer, a decider and an org admin: none may write a feature's budget this way.
    for token in ["tok-pat", "tok-lee", "tok-ops"] {
        let (status, answer) = call(&o.app, "/v1/work/budget", Some(token), body.clone()).await;
        assert_ne!(status, StatusCode::OK, "{token}: {answer}");
    }
    // The feature's own route still raises it.
    let (status, answer) = call(
        &o.app,
        "/v1/work/features/budget",
        Some("tok-ops"),
        json!({"feature": f, "items": 80}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

/// A feature with one ruling and item `t1` under it, and `tok-w1` holding `t1`.
async fn held_under(o: &OrgApp) -> String {
    let app = &o.app;
    let f = featured(app).await;
    let v = page(app, &f).await["version"].as_u64().unwrap();
    let commit = json!({"feature": f, "title": "D1", "text": "t", "expected_version": v});
    let (status, body) = call(
        app,
        "/v1/work/features/rulings/commit",
        Some("tok-ops"),
        commit,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let under = json!({"kind": "proposed", "item": "t1", "parent": f, "key": "t1", "work": "test", "title": "build"});
    let (status, body) = post(app, "tok-ops", &under).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let t = o.teams.get("default").unwrap().tracker().unwrap();
    t.hold_for_test(&AgentName::new("w1").unwrap(), &ItemId::new("t1").unwrap())
        .await;
    f
}

const AGENT_ROUTES: [(&str, &str); 2] = [
    (
        "/v1/work/rulings/propose",
        r#"{"item":"t1","title":"P","text":"x"}"#,
    ),
    ("/v1/work/rulings/finding", r#"{"item":"t1","text":"x"}"#),
];

#[tokio::test]
async fn the_agent_routes_take_only_the_holding_agent() {
    let o = org_app().await;
    let f = held_under(&o).await;
    let before = page(&o.app, &f).await;
    for (path, body) in AGENT_ROUTES {
        let body: Value = serde_json::from_str(body).unwrap();
        // No token, a person, even an org admin, and an ingest token write nothing.
        for (token, want) in [
            (None, StatusCode::UNAUTHORIZED),
            (Some("tok-ops"), StatusCode::FORBIDDEN),
            (Some("tok-i1"), StatusCode::FORBIDDEN),
        ] {
            let (status, got) = call(&o.app, path, token, body.clone()).await;
            assert_eq!(status, want, "{path} {token:?}: {got}");
        }
        // The body names no agent: an unknown field is refused.
        let mut forged = body.clone();
        forged["agent"] = json!("w9");
        let (status, got) = call(&o.app, path, Some("tok-w1"), forged).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}: {got}");
    }
    let after = page(&o.app, &f).await;
    assert_eq!(after["proposals"], before["proposals"]);
    assert_eq!(after["thread"], before["thread"]);
    // The holder may.
    let (path, body) = AGENT_ROUTES[0];
    let (status, got) = call(
        &o.app,
        path,
        Some("tok-w1"),
        serde_json::from_str(body).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let (path, body) = AGENT_ROUTES[1];
    let (status, got) = call(
        &o.app,
        path,
        Some("tok-w1"),
        serde_json::from_str(body).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let now = page(&o.app, &f).await;
    assert_eq!(now["proposals"][0]["source"]["agent"], "w1");
    assert_eq!(now["thread"][0]["kind"], "finding");
    assert_eq!(now["version"], before["version"]);
}

#[tokio::test]
async fn an_agent_token_decides_nothing_on_any_feature_route() {
    let o = org_app().await;
    let f = held_under(&o).await;
    let (path, body) = AGENT_ROUTES[0];
    let (status, got) = call(
        &o.app,
        path,
        Some("tok-w1"),
        serde_json::from_str(body).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let v = page(&o.app, &f).await["version"].as_u64().unwrap();
    let routes = [
        "/v1/work/features/spec/link",
        "/v1/work/features/spec/publish",
        "/v1/work/features/plan/approve",
        "/v1/work/features/thread/resolve",
        "/v1/work/features/rulings/commit",
        "/v1/work/features/rulings/supersede",
        "/v1/work/features/proposals/accept",
        "/v1/work/features/proposals/reject",
        "/v1/work/features/stale",
    ];
    for path in routes {
        let (status, got) = call(&o.app, path, Some("tok-w1"), deciding_body(path, &f, v)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {got}");
    }
    // A finding is not something a person's route takes either.
    let thread = json!({"feature": f, "kind": "finding", "text": "x"});
    let (status, got) = call(
        &o.app,
        "/v1/work/features/thread",
        Some("tok-ops"),
        thread.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{got}");
    assert_eq!(why(&got), Some("agents_write_findings"));
    let (status, _) = call(&o.app, "/v1/work/features/thread", Some("tok-w1"), thread).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // The generic route takes no agent record, and an org admin cannot dress one as an agent's.
    let forged = json!({"kind": "ruling_proposed", "item": f, "p": 2, "title": "P", "text": "x",
        "source": {"kind": "agent", "agent": "w1", "item": "t1", "attempt": 1}});
    for token in ["tok-w1", "tok-ops"] {
        let (status, got) = post(&o.app, token, &forged).await;
        assert_ne!(status, StatusCode::OK, "{token}: {got}");
    }
    let now = page(&o.app, &f).await;
    assert_eq!(now["current"], json!([1]));
    assert_eq!(now["proposals"].as_array().unwrap().len(), 1);
    assert_eq!(now["proposals"][0]["state"], "open");
}

#[tokio::test]
async fn only_a_decider_for_the_repo_accepts_or_rejects_an_agent_proposal() {
    let o = with_deciders().await;
    let f = held_under(&o).await;
    let (path, body) = AGENT_ROUTES[0];
    let (status, got) = call(
        &o.app,
        path,
        Some("tok-w1"),
        serde_json::from_str(body).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let v = page(&o.app, &f).await["version"].as_u64().unwrap();
    let (accept, reject) = (
        "/v1/work/features/proposals/accept",
        "/v1/work/features/proposals/reject",
    );
    // A decider narrowed to another repo, a token nobody knows, and no token.
    for token in [Some("tok-kim"), Some("tok-unknown"), None] {
        for path in [accept, reject] {
            let (status, got) = call(&o.app, path, token, deciding_body(path, &f, v)).await;
            assert!(
                status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED,
                "{path} {token:?}: {status} {got}"
            );
        }
    }
    assert_eq!(page(&o.app, &f).await["proposals"][0]["state"], "open");
    let (status, got) = call(
        &o.app,
        accept,
        Some("tok-lee"),
        deciding_body(accept, &f, v),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let now = page(&o.app, &f).await;
    assert_eq!(now["rulings"][1]["from_proposal"], 1);
    assert_eq!(now["rulings"][1]["by"], "lee");
}

pub(super) fn upstream_proposal(f: &str) -> Value {
    json!({
        "kind": "ruling_proposed", "item": f, "p": 1, "title": "P1", "text": "from upstream",
        "source": {
            "kind": "upstream", "source": "github", "repo": "o/r", "issue": "o/r#9",
            "comment": "7", "author": "lee",
            "url": "https://github.com/o/r/issues/9#issuecomment-7",
            "digest": "b-mXcCjMmOz5XV1OgkeNqCWs1zAHbofvCWyf4lneUlhRc", "marked_by": "ana"
        }
    })
}

#[tokio::test]
async fn the_records_route_cannot_write_what_only_ingest_writes() {
    let o = org_app().await;
    let f = featured(&o.app).await;
    let before = page(&o.app, &f).await;
    // Even an org admin's crafted record is refused by the fold: an upstream
    // source is ingest's, and so are the spec copy and the changed-source note.
    let records = [
        upstream_proposal(&f),
        json!({"kind": "spec_fetched", "item": f, "commit": "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3", "digest": "b-mXcCjMmOz5XV1OgkeNqCWs1zAHbofvCWyf4lneUlhRc"}),
        json!({"kind": "proposal_source_changed", "item": f, "p": 1, "change": {"state": "removed"}}),
        json!({"kind": "writeback_posted", "item": f, "ruling": 1, "url": "https://github.com/o/r/issues/1#issuecomment-1"}),
        json!({"kind": "writeback_failed", "item": f, "ruling": 1, "why": "forged"}),
    ];
    for record in records {
        let (status, body) = post(&o.app, "tok-ops", &record).await;
        assert_eq!(status, StatusCode::CONFLICT, "{record}: {body}");
        assert_eq!(why(&body), Some("actor_not_allowed"), "{record}");
    }
    assert_eq!(page(&o.app, &f).await["proposals"], before["proposals"]);
}

#[tokio::test]
async fn the_ingest_token_proposes_for_a_feature_and_rules_on_nothing() {
    let o = org_app().await;
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V30});
    post(&o.app, "tok-ops", &raise).await;
    let (_, made) = call(
        &o.app,
        "/v1/work/features",
        Some("tok-ops"),
        json!({"title": "Retention windows", "repo": "o/r", "upstream": "o/r#9"}),
    )
    .await;
    let f = made["item"].as_str().unwrap().to_owned();
    let (status, body) = call(
        &o.app,
        "/v1/ingest/records",
        Some("tok-i1"),
        json!({ "record": upstream_proposal(&f) }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let shown = page(&o.app, &f).await;
    assert_eq!(shown["proposals"][0]["source"]["kind"], "upstream");
    assert_eq!(shown["rulings"], json!([]));
    for record in [
        json!({"kind": "ruling_committed", "item": f, "n": 1, "title": "D", "text": "d", "expected_version": 0}),
        json!({"kind": "proposal_accepted", "item": f, "p": 1, "ruling": 1}),
        json!({"kind": "feature_closed", "item": f, "reason": "x"}),
    ] {
        let (status, body) = call(
            &o.app,
            "/v1/ingest/records",
            Some("tok-i1"),
            json!({ "record": record }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{record}: {body}");
        assert_eq!(why(&body), Some("not_allowed"), "{record}");
    }
    // And its listing is its own: a person's token gets none of it.
    let (status, _) = get_json(&o.app, "/v1/ingest/features", Some("tok-ops")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, listed) = get_json(&o.app, "/v1/ingest/features", Some("tok-i1")).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["features"][0]["proposals"][0]["comment"], "7");
    let spec = json!({"text": "spec"});
    let (status, _) = call(&o.app, "/v1/ingest/specs", Some("tok-ops"), spec.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // This test broker keeps no cache, so the ingest token gets past the
    // gate and no further; the store itself is covered in the tracker tests.
    let (status, _) = call(&o.app, "/v1/ingest/specs", Some("tok-i1"), spec).await;
    assert_ne!(status, StatusCode::FORBIDDEN);
}

const PROPOSE: &str = "/v1/work/features/rulings/propose";

fn propose_body(f: &str, n: usize) -> Value {
    json!({"feature": f, "title": format!("P{n}"), "text": "suggested"})
}

/// The MCP tool `feature_propose_ruling` posts to this route and nothing else.
#[tokio::test]
async fn a_reviewer_proposes_in_their_own_name_and_nothing_more() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let v = page(&o.app, &f).await["version"].clone();
    let (status, got) = call(&o.app, PROPOSE, Some("tok-rae"), propose_body(&f, 1)).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let now = page(&o.app, &f).await;
    let p = &now["proposals"][0];
    assert_eq!(
        (p["by"].as_str(), p["state"].as_str()),
        (Some("rae"), Some("open"))
    );
    assert!(p.get("source").is_none(), "{p}");
    assert_eq!(now["current"], json!([]));
    assert_eq!(now["version"], v);
    // The route takes no source, no decision and no `by`.
    let before = page(&o.app, &f).await;
    for extra in [
        json!({"source": {"kind": "agent", "agent": "w1", "item": "t1", "attempt": 1}}),
        json!({"from_proposal": 1}),
        json!({"affects": ["x1"]}),
        json!({"by": "ops"}),
        json!({"supersedes": 1}),
    ] {
        let mut body = propose_body(&f, 2);
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let (status, got) = call(&o.app, PROPOSE, Some("tok-rae"), body).await;
        assert!(status.is_client_error(), "{got}");
    }
    assert_eq!(page(&o.app, &f).await, before);
    // A token cannot dress a record as an agent's on the records route either.
    let forged = json!({"kind": "ruling_proposed", "item": f, "p": 2, "title": "P", "text": "x",
        "source": {"kind": "agent", "agent": "w1", "item": "t1", "attempt": 1}});
    let (status, got) = post(&o.app, "tok-ops", &forged).await;
    assert_ne!(status, StatusCode::OK, "{got}");
    assert_eq!(page(&o.app, &f).await, before);
}

#[tokio::test]
async fn propose_refuses_no_grant_a_narrowed_decider_an_agent_a_revoked_person_and_no_token() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let before = page(&o.app, &f).await;
    // Viewers hold no reviewer role; kim's decider grant is on another repo and adds no role.
    for token in ["tok-pat", "tok-kim", "tok-lee"] {
        let (status, got) = call(&o.app, PROPOSE, Some(token), propose_body(&f, 1)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}: {got}");
        assert_eq!(why(&got), Some("reviewer_required"), "{token}");
    }
    for (token, want) in [
        (Some("tok-w1"), StatusCode::FORBIDDEN),
        (Some("tok-unknown"), StatusCode::UNAUTHORIZED),
        (None, StatusCode::UNAUTHORIZED),
    ] {
        let (status, got) = call(&o.app, PROPOSE, token, propose_body(&f, 1)).await;
        assert!(
            status == want || status == StatusCode::FORBIDDEN,
            "{token:?}: {status} {got}"
        );
    }
    let revoke = OrgRecord::RoleRevoked {
        team: Some(name("default")),
        person: Key::new("rae").unwrap(),
        role: None,
    };
    let org = &o.teams.org().unwrap().org;
    org.append(Key::new("ops").unwrap(), revoke).await.unwrap();
    let (status, got) = call(&o.app, PROPOSE, Some("tok-rae"), propose_body(&f, 1)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{got}");
    assert_eq!(why(&got), Some("not_a_team_person"));
    assert_eq!(page(&o.app, &f).await, before);
}

/// A person's open proposals are capped, and a reject frees the room; one
/// person at the cap does not stop another.
#[tokio::test]
async fn a_person_cannot_fill_a_deciders_queue() {
    use kbl_core::work::MAX_OPEN_PER_PERSON;
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    for n in 1..=MAX_OPEN_PER_PERSON {
        let (status, got) = call(&o.app, PROPOSE, Some("tok-rae"), propose_body(&f, n)).await;
        assert_eq!(status, StatusCode::OK, "{n}: {got}");
    }
    let (status, got) = call(&o.app, PROPOSE, Some("tok-rae"), propose_body(&f, 99)).await;
    assert!(status.is_client_error(), "{got}");
    assert_eq!(why(&got), Some("limit_reached"));
    assert_eq!(
        page(&o.app, &f).await["open_proposals"]
            .as_array()
            .unwrap()
            .len(),
        MAX_OPEN_PER_PERSON
    );
    // The same limit holds on the records route, where an org admin writes as themselves.
    for n in 1..=MAX_OPEN_PER_PERSON {
        let p = MAX_OPEN_PER_PERSON + n;
        let rec = json!({"kind": "ruling_proposed", "item": f, "p": p, "title": "P", "text": "x"});
        let (status, got) = post(&o.app, "tok-ops", &rec).await;
        assert_eq!(status, StatusCode::OK, "{p}: {got}");
    }
    let p = 2 * MAX_OPEN_PER_PERSON + 1;
    let rec = json!({"kind": "ruling_proposed", "item": f, "p": p, "title": "P", "text": "x"});
    let (status, got) = post(&o.app, "tok-ops", &rec).await;
    assert!(status.is_client_error(), "{got}");
    // A reject frees one slot.
    let reject = json!({"feature": f, "proposal": 1, "reason": "no"});
    let (status, got) = call(
        &o.app,
        "/v1/work/features/proposals/reject",
        Some("tok-ann"),
        reject,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let (status, got) = call(&o.app, PROPOSE, Some("tok-rae"), propose_body(&f, 100)).await;
    assert_eq!(status, StatusCode::OK, "{got}");
}

/// `feature_status` reads this route; any person of the team may.
#[tokio::test]
async fn a_viewer_reads_the_page_and_an_agent_or_no_token_does_not() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let body = json!({"feature": f});
    let get = "/v1/work/features/get";
    let (status, got) = call(&o.app, get, Some("tok-pat"), body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    for token in [Some("tok-w1"), None] {
        let (status, got) = call(&o.app, get, token, body.clone()).await;
        assert!(status.is_client_error(), "{token:?}: {got}");
    }
}

/// The spec copy is read as the page is: any person of the team, no agent and no stranger.
#[tokio::test]
async fn a_viewer_asks_for_a_spec_copy_and_an_agent_or_no_token_does_not() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let body = json!({"feature": f, "commit": "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3"});
    let copy = "/v1/work/features/spec/copy";
    // Nothing is published, so the person gets the tracker's answer about the commit.
    let (status, got) = call(&o.app, copy, Some("tok-pat"), body.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{got}");
    assert_eq!(why(&got), Some("unknown_commit"));
    for token in [Some("tok-w1"), None] {
        let (status, got) = call(&o.app, copy, token, body.clone()).await;
        assert!(
            matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "{token:?}: {got}"
        );
    }
}

/// A doc's stored text is read as the docs list is: any person of the team, no
/// agent and no stranger; and only ingest's token stores one.
#[tokio::test]
async fn a_viewer_asks_for_a_docs_text_and_an_agent_or_no_token_does_not() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    let body = json!({"feature": f, "doc": 1});
    let text = "/v1/work/features/docs/text";
    // No doc 1 is linked, so the person gets the tracker's answer about the doc.
    let (status, got) = call(&o.app, text, Some("tok-pat"), body.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{got}");
    assert_eq!(why(&got), Some("not_a_doc"));
    for token in [Some("tok-w1"), None] {
        let (status, got) = call(&o.app, text, token, body.clone()).await;
        assert!(
            matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN),
            "{token:?}: {got}"
        );
    }
    let copy = json!({"text": "doc"});
    let (status, _) = call(&o.app, "/v1/ingest/docs", Some("tok-ops"), copy.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, got) = call(&o.app, "/v1/ingest/docs", Some("tok-i1"), copy).await;
    assert_eq!(status, StatusCode::CONFLICT, "{got}");
    assert_eq!(why(&got), Some("not_wanted"));
}

/// What the page's `viewer` block says for `token`.
async fn viewer(app: &Router, token: &str, f: &str) -> Value {
    let (status, body) = call(
        app,
        "/v1/work/features/get",
        Some(token),
        json!({ "feature": f }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["viewer"].clone()
}

#[tokio::test]
async fn the_page_says_what_the_caller_may_do_by_the_checks_the_routes_run() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    // An org admin and a decider whose grant covers the repo decide; a grant on another repo and a viewer do not.
    let ops = viewer(&o.app, "tok-ops", &f).await;
    assert_eq!(ops["person"], "ops");
    assert_eq!(ops["role"], "org_admin");
    for key in ["decide", "comment", "propose", "close", "retry"] {
        assert_eq!(ops[key], true, "ops {key}");
    }
    let lee = viewer(&o.app, "tok-lee", &f).await;
    assert_eq!(lee["decide"], true);
    assert_eq!(
        lee["close"], false,
        "a decider who does not own it cannot close"
    );
    assert_eq!(lee["retry"], false);
    for who in ["tok-kim", "tok-pat"] {
        let v = viewer(&o.app, who, &f).await;
        assert_eq!(v["decide"], false, "{who}");
        assert_eq!(v["propose"], false, "a viewer cannot propose: {who}");
        assert_eq!(v["comment"], false, "{who}");
    }
    // The route and the page agree on the same call.
    let body = deciding_body("/v1/work/features/thread/resolve", &f, 0);
    let (status, _) = call(
        &o.app,
        "/v1/work/features/thread/resolve",
        Some("tok-kim"),
        body,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn the_owner_of_a_feature_may_decide_close_and_retry_without_a_grant() {
    let o = with_deciders().await;
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V30});
    let (status, body) = post(&o.app, "tok-ops", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(
        &o.app,
        "/v1/work/features",
        Some("tok-ops"),
        json!({"title": "Owned", "repo": "o/r", "owner": "pat"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let f = body["item"].as_str().unwrap().to_owned();
    let pat = viewer(&o.app, "tok-pat", &f).await;
    assert_eq!(pat["owner"], true);
    for key in ["decide", "close", "retry"] {
        assert_eq!(pat[key], true, "{key}");
    }
    // Still a viewer: owning a feature does not let a person comment or propose.
    assert_eq!(pat["propose"], false);
}

#[tokio::test]
async fn a_create_retried_with_its_request_key_makes_one_feature() {
    let o = with_deciders().await;
    let first = featured(&o.app).await;
    let make = |key: &str, title: &str| json!({"title": title, "repo": "o/r", "request_key": key});
    let (status, a) = call(
        &o.app,
        "/v1/work/features",
        Some("tok-ops"),
        make("nf-1", "Same"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{a}");
    let (status, b) = call(
        &o.app,
        "/v1/work/features",
        Some("tok-ops"),
        make("nf-1", "Same"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{b}");
    assert_eq!(
        a["item"], b["item"],
        "a retry answers with the feature it made"
    );
    let (_, got) = mine(&o.app, "tok-ops").await;
    assert_eq!(
        got["features"].as_array().unwrap().len(),
        2,
        "{got} (the first feature and one more)"
    );
    assert!(
        got["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| *f == json!(first))
    );
}

async fn mine(app: &Router, token: &str) -> (StatusCode, Value) {
    call(app, "/v1/work/features/mine", Some(token), json!({})).await
}

#[tokio::test]
async fn mine_lists_the_features_the_caller_owns_or_may_decide_and_no_others() {
    let o = with_deciders().await;
    let f = featured(&o.app).await;
    // The org admin owns it; a decider on its repo and one on every repo may decide it.
    for token in ["tok-ops", "tok-lee", "tok-ann"] {
        let (status, got) = mine(&o.app, token).await;
        assert_eq!(status, StatusCode::OK, "{token}: {got}");
        assert_eq!(got["features"], json!([f]), "{token}");
        assert_eq!(got["truncated"], false);
    }
    // The answer also says whether the caller may create a feature: the org admin may, a viewer may not.
    let (_, got) = mine(&o.app, "tok-ops").await;
    assert_eq!(
        (got["role"].as_str(), got["create"].as_bool()),
        (Some("org_admin"), Some(true)),
        "{got}"
    );
    let (_, got) = mine(&o.app, "tok-pat").await;
    assert_eq!(
        (got["role"].as_str(), got["create"].as_bool()),
        (Some("viewer"), Some(false)),
        "{got}"
    );
    // A decider narrowed to another repo and a viewer with no grant are tied to nothing.
    for token in ["tok-kim", "tok-pat"] {
        let (status, got) = mine(&o.app, token).await;
        assert_eq!(status, StatusCode::OK, "{token}: {got}");
        assert_eq!(got["features"], json!([]), "{token}");
    }
    // An agent and no token are refused.
    for token in [Some("tok-w1"), None] {
        let (status, got) = call(&o.app, "/v1/work/features/mine", token, json!({})).await;
        assert!(status.is_client_error(), "{token:?}: {got}");
    }
}

#[tokio::test]
async fn mine_stops_at_its_cap_and_says_so() {
    let o = with_deciders().await;
    featured(&o.app).await;
    for i in 0..200 {
        let (status, body) = call(
            &o.app,
            "/v1/work/features",
            Some("tok-ops"),
            json!({"title": format!("Feature {i}"), "repo": "o/r"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, got) = mine(&o.app, "tok-ops").await;
    assert_eq!(status, StatusCode::OK, "{got}");
    assert_eq!(got["features"].as_array().unwrap().len(), 200);
    assert_eq!(got["truncated"], true);
}
