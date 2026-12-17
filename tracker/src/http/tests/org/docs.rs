//! The doc routes of a feature (docs/design/spec-editor.md#routes): who may link
//! a file, wire work to docs and edges, and read, and what the ingest token may
//! write about a file. Every refusal writes nothing.

use kbl_core::org::Role;

use super::features::post;
use super::*;

pub(super) const COMMIT: &str = "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3";
pub(super) const DIGEST: &str = "b-ZTG6QmFr2eA5jOJ5Fwp9dyEtYcHYvccC4CL3S_2RYLI";

/// The token file: `ops` is the org admin, and the rest get their roles from the org log.
const TOKENS: &str = r#"{"agents":{"tok-w1":"w1"},"people":{"tok-ops":"ops","tok-lee":"lee","tok-kim":"kim","tok-pat":"pat","tok-ann":"ann","tok-rae":"rae","tok-tri":"tri","tok-viw":"viw"},"ingest":{"tok-i1":"i1"},"emails":{"tri":"tri@example.com"}}"#;

pub(super) async fn app_at_31() -> (OrgApp, String, String, String) {
    app_at_31_with(None).await
}

/// `app_at_31`, saving docs as pull requests with `saves` when given.
pub(super) async fn app_at_31_with(
    saves: Option<Arc<crate::saves::Saves>>,
) -> (OrgApp, String, String, String) {
    let o = org_app_saving(TOKENS, Some(r#"{"people":{"tok-ops":"ops"}}"#), saves).await;
    docs_app_people(&o).await;
    let raise30 = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V30});
    post(&o.app, "tok-ops", &raise30).await;
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V31});
    let (status, body) = post(&o.app, "tok-ops", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, made) = call(
        &o.app,
        "/v1/work/features",
        Some("tok-ops"),
        json!({"title": "Retention windows", "repo": "o/r"}),
    )
    .await;
    let f = made["item"].as_str().unwrap().to_owned();
    // Two items under the feature, made as a person's proposals.
    let mut ids = Vec::new();
    for k in ["a", "b"] {
        let id = format!("{f}-{k}");
        let rec = json!({"kind": "proposed", "item": id, "parent": f, "key": k, "work": "test", "title": format!("item {k}")});
        let (status, body) = post(&o.app, "tok-ops", &rec).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        ids.push(id);
    }
    (o, f, ids[0].clone(), ids[1].clone())
}

/// The people of `docs_app`, added to an app that already has the tokens.
async fn docs_app_people(o: &OrgApp) {
    let org = &o.teams.org().unwrap().org;
    let ops = || Key::new("ops").unwrap();
    let grant = |who: &str, role: Role, repos: Vec<String>| OrgRecord::RoleGranted {
        team: Some(name("default")),
        person: Key::new(who).unwrap(),
        role,
        repos,
    };
    for who in ["lee", "kim", "pat", "ann", "rae", "tri", "viw"] {
        let added = OrgRecord::PersonAdded {
            person: Key::new(who).unwrap(),
            token_sha256: TokenHash::of(&format!("org-{who}")),
            subject: None,
        };
        org.append(ops(), added).await.unwrap();
    }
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
    for (who, role) in [
        ("lee", Role::Viewer),
        ("kim", Role::Viewer),
        ("pat", Role::Viewer),
        ("ann", Role::Viewer),
        ("rae", Role::Reviewer),
        ("tri", Role::Triager),
        ("viw", Role::Viewer),
    ] {
        org.append(ops(), grant(who, role, vec![])).await.unwrap();
    }
    org.append(
        ops(),
        grant("lee", Role::Decider, vec!["github:o/r".into()]),
    )
    .await
    .unwrap();
    org.append(
        ops(),
        grant("kim", Role::Decider, vec!["github:o/other".into()]),
    )
    .await
    .unwrap();
    org.append(ops(), grant("ann", Role::Decider, vec![]))
        .await
        .unwrap();
}

pub(super) fn link_body(f: &str, path: &str) -> Value {
    json!({"feature": f, "doc_kind": "api", "repo": "o/r", "path": path, "title": "Orders API"})
}

pub(super) async fn docs_of(app: &Router, f: &str) -> Value {
    let (status, body) = call(
        app,
        "/v1/work/features/docs/get",
        Some("tok-ops"),
        json!({ "feature": f }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test]
async fn only_an_owner_decider_or_admin_links_a_doc_and_an_agent_never_does() {
    let (o, f, _, _) = app_at_31().await;
    let link = "/v1/work/features/docs/link";
    let before = docs_of(&o.app, &f).await;
    // A triager, a reviewer, a viewer, a decider on another repo, an agent and no token.
    for token in [
        Some("tok-tri"),
        Some("tok-rae"),
        Some("tok-viw"),
        Some("tok-kim"),
        Some("tok-w1"),
        None,
    ] {
        let (status, body) = call(&o.app, link, token, link_body(&f, "api/a.yaml")).await;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED),
            "{token:?}: {status} {body}"
        );
    }
    assert_eq!(docs_of(&o.app, &f).await, before, "a refusal wrote");
    // A decider on the repo and one on every repo link.
    let (status, body) = call(&o.app, link, Some("tok-lee"), link_body(&f, "api/a.yaml")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["doc"], 1);
    let (status, body) = call(&o.app, link, Some("tok-ann"), link_body(&f, "api/b.yaml")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The same file twice, a path that climbs out, and a repo no work names are refused.
    for (body, why_) in [
        (link_body(&f, "api/a.yaml"), "duplicate"),
        (link_body(&f, "../secrets.yaml"), "bad_path"),
        (link_body(&f, "/etc/passwd"), "bad_path"),
        (
            json!({"feature": f, "doc_kind": "api", "repo": "evil/other", "path": "a.yaml", "title": "x"}),
            "unknown_repo",
        ),
    ] {
        let (status, answer) = call(&o.app, link, Some("tok-ann"), body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(why(&answer), Some(why_));
    }
    assert_eq!(
        docs_of(&o.app, &f).await["docs"].as_array().unwrap().len(),
        2
    );
    // Unknown fields and an oversized path are refused before the fold.
    let mut long = link_body(&f, &"a/".repeat(200));
    let (status, _) = call(&o.app, link, Some("tok-ann"), long.clone()).await;
    assert_ne!(status, StatusCode::OK);
    long["extra"] = json!(1);
    let (status, _) = call(&o.app, link, Some("tok-ann"), long).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // Unlinking is the same people's.
    let unlink = "/v1/work/features/docs/unlink";
    let (status, _) = call(
        &o.app,
        unlink,
        Some("tok-tri"),
        json!({"feature": f, "doc": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = call(
        &o.app,
        unlink,
        Some("tok-lee"),
        json!({"feature": f, "doc": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn a_triager_wires_docs_and_edges_and_a_reviewer_or_agent_cannot() {
    let (o, f, a, b) = app_at_31().await;
    for (path, who) in [("api/a.yaml", "tok-ann"), ("models/m.json", "tok-ann")] {
        let (status, body) = call(&o.app, "/v1/work/features/docs/link", Some(who), {
            let mut l = link_body(&f, path);
            if path.ends_with("json") {
                l["doc_kind"] = json!("model");
            }
            l
        })
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let routes: Vec<(&str, Value)> = vec![
        (
            "/v1/work/features/docs/rel",
            json!({"feature": f, "from": 1, "to": 2, "rel": "returns"}),
        ),
        (
            "/v1/work/features/docs/items",
            json!({"feature": f, "item": a, "doc": 1, "role": "changes"}),
        ),
        (
            "/v1/work/features/edges/add",
            json!({"feature": f, "item": b, "on": a, "why": "a lands first"}),
        ),
        ("/v1/work/features/analysis/request", json!({"feature": f})),
    ];
    let before = docs_of(&o.app, &f).await;
    for (path, body) in &routes {
        // Below triager, with a decider grant that is not a triager's, an agent, no token.
        for token in [
            Some("tok-rae"),
            Some("tok-viw"),
            Some("tok-kim"),
            Some("tok-w1"),
            None,
        ] {
            let (status, answer) = call(&o.app, path, token, body.clone()).await;
            let analysis = path.ends_with("analysis/request");
            let decider_ok = analysis && token == Some("tok-kim");
            assert!(
                decider_ok || matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED),
                "{path} {token:?}: {status} {answer}"
            );
        }
    }
    // Only kim's analysis ask, which a decider may make, can have landed.
    let after = docs_of(&o.app, &f).await;
    assert_eq!(after["rels"], before["rels"]);
    assert_eq!(after["edges"], before["edges"]);
    assert_eq!(after["item_links"], before["item_links"]);
    for (path, body) in &routes {
        let (status, answer) = call(&o.app, path, Some("tok-tri"), body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{path}: {answer}");
    }
    let shown = docs_of(&o.app, &f).await;
    assert_eq!(shown["rels"][0]["rel"], "returns");
    assert_eq!(shown["item_links"][0]["item"], json!(a));
    assert_eq!(shown["edges"][0]["by"], "tri");
    // An item of another feature, or the feature itself, is not under this one.
    let (_, other) = call(
        &o.app,
        "/v1/work/features",
        Some("tok-ops"),
        json!({"title": "Other", "repo": "o/r"}),
    )
    .await;
    let other = other["item"].as_str().unwrap();
    let foreign = format!("{other}-z");
    let rec = json!({"kind": "proposed", "item": foreign, "parent": other, "key": "z", "work": "test", "title": "z"});
    post(&o.app, "tok-ops", &rec).await;
    for body in [
        json!({"feature": f, "item": foreign, "doc": 1, "role": "reads"}),
        json!({"feature": f, "item": f, "doc": 1, "role": "reads"}),
    ] {
        let (status, answer) = call(
            &o.app,
            "/v1/work/features/docs/items",
            Some("tok-tri"),
            body,
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    }
    let (status, answer) = call(
        &o.app,
        "/v1/work/features/edges/add",
        Some("tok-tri"),
        json!({"feature": f, "item": a, "on": foreign}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(why(&answer), Some("outside_feature"));
    // A loop is refused and writes nothing; dismiss, restore and remove work.
    let (status, answer) = call(
        &o.app,
        "/v1/work/features/edges/add",
        Some("tok-tri"),
        json!({"feature": f, "item": a, "on": b}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(why(&answer), Some("cycle"));
    let (status, _) = call(
        &o.app,
        "/v1/work/features/edges/remove",
        Some("tok-tri"),
        json!({"feature": f, "item": b, "on": a}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn the_docs_page_is_read_by_people_of_the_team_and_only_them() {
    let (o, f, _, _) = app_at_31().await;
    let (status, _) = call(
        &o.app,
        "/v1/work/features/docs/link",
        Some("tok-ann"),
        link_body(&f, "api/a.yaml"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let get = "/v1/work/features/docs/get";
    for token in ["tok-ops", "tok-viw", "tok-rae", "tok-tri", "tok-lee"] {
        let (status, body) = call(&o.app, get, Some(token), json!({"feature": f})).await;
        assert_eq!(status, StatusCode::OK, "{token}: {body}");
        assert_eq!(body["docs"][0]["path"], "api/a.yaml");
    }
    // The viewer flags say what the caller may do, which the routes decide again.
    let (_, as_viewer) = call(&o.app, get, Some("tok-viw"), json!({"feature": f})).await;
    assert_eq!(as_viewer["viewer"]["link"], false);
    assert_eq!(as_viewer["viewer"]["wire"], false);
    let (_, as_triager) = call(&o.app, get, Some("tok-tri"), json!({"feature": f})).await;
    assert_eq!(
        (
            as_triager["viewer"]["link"].clone(),
            as_triager["viewer"]["wire"].clone()
        ),
        (json!(false), json!(true))
    );
    // An agent, no token, and a feature that is not one.
    for token in [Some("tok-w1"), None] {
        let (status, _) = call(&o.app, get, token, json!({"feature": f})).await;
        assert!(matches!(
            status,
            StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED
        ));
    }
    let (status, body) = call(&o.app, get, Some("tok-ops"), json!({"feature": "nope"})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    // Another team's tracker does not know this team's feature, and a person who
    // is not in it reads nothing there.
    let (status, _) = create(&o.app, Some("tok-ops"), "other").await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(
        &o.app,
        "/v1/teams/other/work/features/docs/get",
        Some("tok-lee"),
        json!({"feature": f}),
    )
    .await;
    // The team is not even named to someone outside it.
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(why(&body), Some("unknown_team"));
    let (status, body) = call(
        &o.app,
        "/v1/teams/other/work/features/docs/link",
        Some("tok-lee"),
        link_body(&f, "api/x.yaml"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (_, mine) = call(
        &o.app,
        "/v1/teams/default/work/features/docs/get",
        Some("tok-ops"),
        json!({"feature": f}),
    )
    .await;
    assert_eq!(mine["docs"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn the_generic_records_route_keeps_doc_records_to_an_org_admin() {
    let (o, f, _, _) = app_at_31().await;
    let doc = json!({"kind": "doc_linked", "item": f, "a": 1, "doc_kind": "api", "repo": "o/r", "path": "api/a.yaml", "title": "A"});
    // A triager has the rel routes and no more, so the generic route is refused to them too.
    for token in ["tok-tri", "tok-lee", "tok-ann"] {
        let (status, body) = post(&o.app, token, &doc).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}: {body}");
        assert_eq!(why(&body), Some("org_admin_only"));
    }
    // A read of a file is not a person's record even from an org admin.
    let read = json!({"kind": "doc_read", "item": f, "a": 1, "commit": COMMIT, "digest": DIGEST, "bytes": 3, "summary": {"ops": []}});
    let (status, body) = post(&o.app, "tok-ops", &read).await;
    assert_ne!(status, StatusCode::OK, "{body}");
    let (status, body) = post(&o.app, "tok-tri", &read).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(docs_of(&o.app, &f).await["docs"], json!([]));
}

#[tokio::test]
async fn the_ingest_token_writes_a_read_of_a_linked_file_and_nothing_else_about_docs() {
    let (o, f, a, _) = app_at_31().await;
    let (status, _) = call(
        &o.app,
        "/v1/work/features/docs/link",
        Some("tok-ann"),
        link_body(&f, "api/a.yaml"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ingest = "/v1/ingest/records";
    let read = |commit: &str, to: &str| {
        json!({"record": {"kind": "doc_read", "item": f, "a": 1, "commit": commit, "digest": DIGEST, "bytes": 3,
            "summary": {"ops": [{"key": "GET /orders", "returns": [to]}]}}})
    };
    // A branch name or a pull request ref is not a commit, and a person's token is not ingest's.
    let (status, body) = call(
        &o.app,
        ingest,
        Some("tok-i1"),
        read("refs/pull/9/head", "m.json"),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(why(&body), Some("bad_spec"));
    let (status, _) = call(&o.app, ingest, Some("tok-ops"), read(COMMIT, "m.json")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // A summary over a cap is refused before the fold.
    let big: Vec<String> = (0..9).map(|i| format!("m{i}.json")).collect();
    let (status, body) = call(&o.app, ingest, Some("tok-i1"), json!({"record": {"kind": "doc_read", "item": f, "a": 1, "commit": COMMIT, "digest": DIGEST, "bytes": 3, "summary": {"ops": [{"key": "GET /a", "returns": big}]}}})).await;
    assert_ne!(status, StatusCode::OK, "{body}");
    assert_eq!(docs_of(&o.app, &f).await["docs"][0]["read"], Value::Null);
    // A file that is not there yet: the page names the commit ingest looked at, which the
    // editor saves the new file on.
    let missing = json!({"record": {"kind": "doc_read", "item": f, "a": 1, "commit": COMMIT, "error": "not_found"}});
    let (status, body) = call(&o.app, ingest, Some("tok-i1"), missing).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let shown = docs_of(&o.app, &f).await;
    assert_eq!(shown["docs"][0]["error"]["code"], "not_found");
    assert_eq!(shown["docs"][0]["error"]["commit"], COMMIT);
    assert_eq!(shown["docs"][0]["failing"], true);
    let (status, body) = call(
        &o.app,
        ingest,
        Some("tok-i1"),
        read(COMMIT, "models/m.json"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let shown = docs_of(&o.app, &f).await;
    assert_eq!(shown["docs"][0]["read"]["commit"], COMMIT);
    assert_eq!(shown["docs"][0]["read"]["found"]["ops"], 1);
    assert_eq!(shown["unlinked_refs"][0]["path"], "models/m.json");
    // Ingest links, unlinks and wires nothing, and wrote none of these for an item.
    for record in [
        json!({"kind": "doc_linked", "item": f, "a": 2, "doc_kind": "api", "repo": "o/r", "path": "b.yaml", "title": "B"}),
        json!({"kind": "doc_unlinked", "item": f, "a": 1}),
        json!({"kind": "item_doc_linked", "item": a, "a": 1, "role": "reads"}),
        json!({"kind": "edge_added", "item": a, "on": f, "why": "x"}),
        json!({"kind": "analysis_requested", "item": f}),
    ] {
        let (status, body) =
            call(&o.app, ingest, Some("tok-i1"), json!({ "record": record })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{record}: {body}");
        assert_eq!(why(&body), Some("not_allowed"));
    }
    // Its listing carries the files to read, with where each was last read.
    let (status, listed) = get_json(&o.app, "/v1/ingest/features", Some("tok-i1")).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["features"][0]["docs"][0]["read_commit"], COMMIT);
    assert_eq!(listed["features"][0]["docs"][0]["path"], "api/a.yaml");
}

#[tokio::test]
async fn a_flow_doc_read_by_ingest_shows_each_bound_step_with_its_items_at_their_stage() {
    let (o, f, a, _) = app_at_31().await;
    let link = |kind: &str, path: &str| json!({"feature": f, "doc_kind": kind, "repo": "o/r", "path": path, "title": path});
    for (kind, path) in [("api", "api/a.yaml"), ("flow", "docs/order.mmd")] {
        let (status, body) = call(
            &o.app,
            "/v1/work/features/docs/link",
            Some("tok-ann"),
            link(kind, path),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let (status, body) = call(
        &o.app,
        "/v1/work/features/docs/items",
        Some("tok-tri"),
        json!({"feature": f, "item": a, "doc": 1, "role": "changes"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Ingest lists the flow doc to read, and writes its bindings.
    let (_, listed) = get_json(&o.app, "/v1/ingest/features", Some("tok-i1")).await;
    let paths: Vec<&str> = listed["features"][0]["docs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["path"].as_str())
        .collect();
    assert_eq!(paths, ["api/a.yaml", "docs/order.mmd"]);
    let read = json!({"record": {"kind": "doc_read", "item": f, "a": 2, "commit": COMMIT, "digest": DIGEST, "bytes": 3,
        "summary": {"nodes": [{"id": "A", "doc": "api/a.yaml", "section": "GET /a"}, {"id": "B", "doc": "docs/x.md"}]}}});
    let (status, body) = call(&o.app, "/v1/ingest/records", Some("tok-i1"), read).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Bindings on a doc that is not a flow do not fit, and are refused.
    let wrong = json!({"record": {"kind": "doc_read", "item": f, "a": 1, "commit": COMMIT, "digest": DIGEST, "bytes": 3,
        "summary": {"nodes": [{"id": "A", "doc": "api/a.yaml"}]}}});
    let (status, body) = call(&o.app, "/v1/ingest/records", Some("tok-i1"), wrong).await;
    assert_ne!(status, StatusCode::OK, "{body}");
    let shown = docs_of(&o.app, &f).await;
    assert_eq!(shown["docs"][1]["read"]["found"]["nodes"], 2);
    let flow = &shown["flows"][0];
    assert_eq!(
        (flow["a"].as_u64(), flow["commit"].as_str()),
        (Some(2), Some(COMMIT))
    );
    assert_eq!(flow["steps"][0]["a"], 1);
    assert_eq!(flow["steps"][0]["items"][0]["item"], a.as_str());
    assert_eq!(flow["steps"][0]["items"][0]["stage"], "ready");
    assert_eq!(flow["steps"][0]["status"], "not_started");
    // A file the feature does not link binds a step with no doc and no items.
    assert_eq!(flow["steps"][1]["a"], Value::Null);
    assert_eq!(flow["steps"][1]["status"], "no_items");
}

#[tokio::test]
async fn a_triager_decides_link_proposals_and_only_an_agent_reads_or_proposes_on_the_agent_routes()
{
    let (o, f, a, b) = app_at_31().await;
    let accept = "/v1/work/features/analysis/accept";
    let reject = "/v1/work/features/analysis/reject";
    let before = docs_of(&o.app, &f).await;
    assert_eq!(before["proposals"], json!([]));
    // Below triager, a decider grant that is not a triager's, an agent, no token.
    for (path, body) in [
        (accept, json!({"feature": f, "proposal": 1})),
        (reject, json!({"feature": f, "proposal": 1, "reason": "no"})),
    ] {
        for token in [
            Some("tok-rae"),
            Some("tok-viw"),
            Some("tok-kim"),
            Some("tok-w1"),
            None,
        ] {
            let (status, answer) = call(&o.app, path, token, body.clone()).await;
            assert!(
                matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED),
                "{path} {token:?}: {status} {answer}"
            );
        }
        // A triager reaches the fold, which has no such proposal.
        let (status, answer) = call(&o.app, path, Some("tok-tri"), body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(why(&answer), Some("unknown_entry"));
    }
    // An accept takes no reason, and unknown fields are refused before the fold.
    let (status, _) = call(
        &o.app,
        accept,
        Some("tok-tri"),
        json!({"feature": f, "proposal": 1, "reason": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = call(
        &o.app,
        reject,
        Some("tok-tri"),
        json!({"feature": f, "proposal": 1, "reason": "x", "extra": 1}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(docs_of(&o.app, &f).await, before, "a refusal wrote");
    // The agent routes are an agent's: a person's token is refused, and an agent
    // that holds nothing reads and proposes nothing.
    let read = json!({"item": a});
    let propose = json!({"item": a, "link": {"what": "edge", "item": b, "on": a}, "reason": "b reads what a changes", "docs": []});
    for (path, body) in [("/v1/work/docs", read), ("/v1/work/docs/propose", propose)] {
        let (status, answer) = call(&o.app, path, Some("tok-tri"), body.clone()).await;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED),
            "{path}: {status} {answer}"
        );
        let (status, answer) = call(&o.app, path, Some("tok-w1"), body).await;
        assert_ne!(status, StatusCode::OK, "{path}: {answer}");
    }
    // A link of a kind the record does not know is refused before the tracker.
    let (status, _) = call(
        &o.app,
        "/v1/work/docs/propose",
        Some("tok-w1"),
        json!({"item": a, "link": {"what": "anything"}, "reason": "x"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(docs_of(&o.app, &f).await, before);
    // The triager's page says they decide; a viewer's says they do not.
    let get = "/v1/work/features/docs/get";
    let (_, tri) = call(&o.app, get, Some("tok-tri"), json!({"feature": f})).await;
    let (_, viw) = call(&o.app, get, Some("tok-viw"), json!({"feature": f})).await;
    assert_eq!(
        (
            &tri["viewer"]["decide_links"],
            &viw["viewer"]["decide_links"]
        ),
        (&json!(true), &json!(false))
    );
}

#[tokio::test]
async fn a_spec_reads_proofs_only_once_the_log_takes_them_and_is_read_again_after_the_raise() {
    let (o, f, _, _) = app_at_31().await;
    let link = json!({"feature": f, "doc_kind": "spec", "repo": "o/r", "path": "docs/s.md", "title": "Spec"});
    let (status, body) = call(&o.app, "/v1/work/features/docs/link", Some("tok-ann"), link).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ingest = "/v1/ingest/records";
    let read = json!({"record": {"kind": "doc_read", "item": f, "a": 1, "commit": COMMIT, "digest": DIGEST, "bytes": 3,
        "summary": {"sections": ["a"], "proofs": [{"section": "a", "kind": "check", "name": "dev/check.mjs"}], "unproven": ["top"]}}});
    // Below format 43 the read lands without its proofs, at the log's format.
    let (status, body) = call(&o.app, ingest, Some("tok-i1"), read.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let shown = docs_of(&o.app, &f).await;
    assert_eq!(shown["docs"][0]["read"]["found"]["proofs"], json!([]));
    assert_eq!(shown["docs"][0]["read"]["found"]["unproven"], json!([]));
    assert_eq!(shown["docs"][0]["read"]["gated"], false);
    let listed = |o: &OrgApp| {
        let app = o.app.clone();
        async move {
            get_json(&app, "/v1/ingest/features", Some("tok-i1"))
                .await
                .1
        }
    };
    assert_eq!(
        listed(&o).await["features"][0]["docs"][0]["read_commit"],
        COMMIT
    );
    // After the raise the old read says nothing about proofs, so ingest reads the file again.
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V43});
    let (status, body) = post(&o.app, "tok-ops", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        listed(&o).await["features"][0]["docs"][0]["read_commit"],
        Value::Null
    );
    let (status, body) = call(&o.app, ingest, Some("tok-i1"), read).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let shown = docs_of(&o.app, &f).await;
    assert_eq!(
        shown["docs"][0]["read"]["found"]["proofs"][0]["name"],
        "dev/check.mjs"
    );
    assert_eq!(
        shown["docs"][0]["read"]["found"]["unproven"],
        json!(["top"])
    );
    assert_eq!(shown["docs"][0]["read"]["gated"], true);
    assert_eq!(
        listed(&o).await["features"][0]["docs"][0]["read_commit"],
        COMMIT
    );
}

#[tokio::test]
async fn a_spec_read_holds_its_shape_and_property_proofs_only_from_format_52() {
    let (o, f, _, _) = app_at_31().await;
    let link = json!({"feature": f, "doc_kind": "spec", "repo": "o/r", "path": "docs/s.md", "title": "Spec"});
    let (status, body) = call(&o.app, "/v1/work/features/docs/link", Some("tok-ann"), link).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V51});
    let (status, body) = post(&o.app, "tok-ops", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ingest = "/v1/ingest/records";
    let read = json!({"record": {"kind": "doc_read", "item": f, "a": 1, "commit": COMMIT, "digest": DIGEST, "bytes": 3,
        "summary": {"sections": ["a"], "proofs": [{"section": "a", "kind": "property", "name": "rows_round_trip"}], "unshaped": ["a"]}}});
    // Below format 52 the property test goes in as the check it also is, and
    // the unshaped sections are left out.
    let (status, body) = call(&o.app, ingest, Some("tok-i1"), read.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let found = &docs_of(&o.app, &f).await["docs"][0]["read"]["found"];
    assert_eq!(found["proofs"][0]["kind"], "check");
    assert_eq!(found["unshaped"], json!([]));
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V52});
    let (status, body) = post(&o.app, "tok-ops", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = call(&o.app, ingest, Some("tok-i1"), read).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let found = &docs_of(&o.app, &f).await["docs"][0]["read"]["found"];
    assert_eq!(found["proofs"][0]["kind"], "property");
    assert_eq!(found["unshaped"], json!(["a"]));
}

#[tokio::test]
async fn a_decider_approves_the_plan_a_split_posted_and_its_items_start() {
    let (o, f, _, _) = app_at_31().await;
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V44});
    let (status, body) = post(&o.app, "tok-ops", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ok = |(status, body): (StatusCode, Value)| assert_eq!(status, StatusCode::OK, "{body}");
    let link = json!({"feature": f, "doc_kind": "spec", "repo": "o/r", "path": "docs/s.md", "title": "Spec"});
    ok(call(&o.app, "/v1/work/features/docs/link", Some("tok-ann"), link).await);
    let spec = json!({"feature": f, "repo": "o/r", "path": "docs/s.md"});
    ok(call(&o.app, "/v1/work/features/spec/link", Some("tok-ann"), spec).await);
    let read = json!({"record": {"kind": "doc_read", "item": f, "a": 1, "commit": COMMIT, "digest": DIGEST, "bytes": 3,
        "summary": {"sections": ["a"]}}});
    ok(call(&o.app, "/v1/ingest/records", Some("tok-i1"), read).await);
    let publish = json!({"feature": f, "commit": COMMIT});
    let (status, body) = call(
        &o.app,
        "/v1/work/features/spec/publish",
        Some("tok-ann"),
        publish,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let split = body["split"].as_str().unwrap().to_owned();
    let approve = "/v1/work/features/plan/approve";
    let body = json!({"feature": f, "split": split});
    // Nothing is planned yet: the split's agent has not finished.
    let (status, answer) = call(&o.app, approve, Some("tok-ann"), body.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    let t = o.teams.get("default").unwrap().tracker().unwrap();
    t.hold_for_test(
        &AgentName::new("w1").unwrap(),
        &ItemId::new(split.clone()).unwrap(),
    )
    .await;
    for k in ["p1", "p2"] {
        let item = json!({"item": split, "key": k, "work": "test", "title": format!("build {k}")});
        ok(call(&o.app, "/v1/work/post", Some("tok-w1"), item).await);
    }
    let done = json!({"item": split, "cost_micros": 0});
    ok(call(&o.app, "/v1/work/complete", Some("tok-w1"), done).await);
    let page = super::features::page(&o.app, &f).await;
    let plans = page["plans"].as_array().unwrap();
    assert_eq!(plans.len(), 1, "{page}");
    assert_eq!(plans[0]["split"], split.as_str());
    assert_eq!(plans[0]["waiting"], true);
    assert_eq!(plans[0]["items"].as_array().unwrap().len(), 2);
    // A viewer with no grant and the agent may not start the work.
    for token in ["tok-pat", "tok-w1"] {
        let (status, answer) = call(&o.app, approve, Some(token), body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}: {answer}");
    }
    ok(call(&o.app, approve, Some("tok-ann"), body).await);
    let page = super::features::page(&o.app, &f).await;
    assert_eq!(page["plans"], json!([]), "{page}");
}
