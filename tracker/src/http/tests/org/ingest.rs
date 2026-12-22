//! `ingest add`: a token bound to one team, which reaches only that team's
//! sources.

use super::*;

/// `POST /v1/teams/{team}/ingest`: status and body.
async fn add(o: &OrgApp, team: &str, token: &str, worker: &str) -> (StatusCode, Value) {
    let path = format!("/v1/teams/{team}/ingest");
    call(&o.app, &path, Some(token), json!({ "name": worker })).await
}

async fn minted(o: &OrgApp, team: &str, worker: &str) -> String {
    let (status, body) = add(o, team, "tok-ops", worker).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["token"].as_str().unwrap().to_owned()
}

/// A GitHub issue of `repo`, as ingest imports it.
fn issue(item: &str, repo: &str) -> Value {
    json!({ "record": {
        "kind": "imported", "item": item, "source": "github",
        "upstream_id": format!("{repo}#1"), "title": "t",
    } })
}

async fn record(o: &OrgApp, token: &str, body: Value) -> (StatusCode, Value) {
    call(&o.app, "/v1/ingest/records", Some(token), body).await
}

fn root_items(body: &Value) -> Vec<String> {
    body["roots"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["item"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn only_an_admin_of_the_team_mints_a_token_and_a_name_is_used_once() {
    let o = connected().await;
    for token in ["tok-w1", "tok-i1"] {
        let (status, _) = add(&o, "other", token, "gh").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}");
    }
    let (status, _) = add(&o, "other", "tok-nobody", "gh").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = add(&o, "default", "tok-ops", "i1").await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("name_taken")),
        "the token file names i1"
    );
    let (status, body) = add(&o, "other", "tok-ops", "a/b").await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::BAD_REQUEST, Some("invalid"))
    );

    let token = minted(&o, "other", "gh").await;
    assert_eq!(token.len(), 64);
    let (status, body) = add(&o, "other", "tok-ops", "gh").await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("name_taken"))
    );
    // A minted token is a worker's: it mints nothing and claims nothing.
    let (status, _) = add(&o, "other", &token, "more").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(next_as(&o.app, &token).await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_team_token_reaches_only_the_sources_its_team_owns() {
    let o = connected().await;
    let one = minted(&o, "default", "gh-default").await;
    let two = minted(&o, "other", "gh-other").await;

    // Each team's token writes its own source and no other, an unowned one
    // included. The token file's worker still reaches an unowned source.
    let (status, body) = record(&o, &one, issue("a1", "o/one")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for repo in ["o/two", "o/nobody"] {
        let (status, body) = record(&o, &one, issue("a2", repo)).await;
        assert_eq!(
            (status, why(&body)),
            (StatusCode::CONFLICT, Some("source_closed")),
            "{repo}"
        );
    }
    let (status, body) = record(&o, "tok-i1", issue("a3", "o/nobody")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = record(&o, &two, issue("b1", "o/two")).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Nor a record about an item of a source the team does not own.
    let context = json!({ "record": {
        "kind": "context", "item": "a3", "entry": "e", "text": { "text": "x" },
    } });
    let (status, body) = record(&o, &one, context).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("source_closed"))
    );

    // Nor how a workflow run of such an item ended.
    let ended = json!({ "record": {
        "kind": "run_ended", "item": "a3", "conclusion": "success",
        "url": "https://github.com/o/nobody/actions/runs/7",
    } });
    let (status, body) = record(&o, &one, ended).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("source_closed"))
    );

    let (_, roots) = get_json(&o.app, "/v1/ingest/roots", Some(&one)).await;
    assert_eq!(root_items(&roots), ["a1"]);
    let (_, roots) = get_json(&o.app, "/v1/ingest/roots", Some(&two)).await;
    assert_eq!(root_items(&roots), ["b1"]);
    let (_, roots) = get_json(&o.app, "/v1/ingest/roots", Some("tok-i1")).await;
    assert_eq!(root_items(&roots).len(), 2);

    // Saved state is kept for a vendor the team owns a source of.
    for (token, vendor, expected) in [
        (one.as_str(), "github", StatusCode::OK),
        (one.as_str(), "jira", StatusCode::FORBIDDEN),
        ("tok-i1", "jira", StatusCode::OK),
    ] {
        let path = format!("/v1/ingest/state/{vendor}");
        let (status, body) = get_json(&o.app, &path, Some(token)).await;
        assert_eq!(status, expected, "{vendor}: {body}");
    }

    // A source's own state is only for a team that owns the source, whichever
    // call names it, even when the team owns another source of the vendor.
    for source in ["github:o%2Ftwo", "github:o%2Fnobody"] {
        let state = format!("/v1/ingest/state/{source}");
        let status_path = format!("/v1/ingest/status/{source}");
        let save = json!({ "state": {}, "version": null });
        let polled = json!({ "ok": true, "items": 0 });
        let delete = Request::delete(format!("{state}?version=1"));
        let (read, _) = get_json(&o.app, &state, Some(&one)).await;
        let (saved, _) = send(&o.app, Request::put(&state), Some(&one), save).await;
        let (put, _) = send(&o.app, Request::put(&status_path), Some(&one), polled).await;
        let (deleted, _) = send(&o.app, delete, Some(&one), Value::Null).await;
        assert_eq!(
            [read, saved, put, deleted],
            [StatusCode::FORBIDDEN; 4],
            "{source}"
        );
    }
    let own = "/v1/ingest/state/github:o%2Fone";
    let (status, body) = get_json(&o.app, own, Some(&one)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The token is its team's: the other team's path does not know it.
    let (status, body) = get_json(&o.app, "/v1/teams/other/ingest/roots", Some(&one)).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::NOT_FOUND, Some("unknown_team"))
    );
}

#[tokio::test]
async fn a_team_token_reads_only_its_teams_sealed_secrets() {
    let o = connected().await;
    let raise = json!({ "kind": "format_raised", "to": 3 });
    assert_eq!(org_record(&o, "tok-ops", raise).await.0, StatusCode::OK);
    let conn = json!({ "name": "gh", "vendor": "github", "group": "g1", "pool": "gh-app", "secret": "file:gh-token" });
    let (status, body) = call(
        &o.app,
        "/v1/teams/default/connections",
        Some("tok-ops"),
        conn,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let two = minted(&o, "other", "gh-other").await;
    // `default`'s connection is not one `other`'s worker can name.
    let (status, body) = get_json(&o.app, "/v1/ingest/secrets/gh", Some(&two)).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::NOT_FOUND, Some("unknown_connection"))
    );
    let (status, body) = get_json(&o.app, "/v1/ingest/config?group=g1", Some(&two)).await;
    assert_eq!(
        (status, body["connection"].is_null()),
        (StatusCode::OK, true),
        "{body}"
    );
}
