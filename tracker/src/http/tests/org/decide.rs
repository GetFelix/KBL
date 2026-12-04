//! The login mapping and `/decide` through the routes: who may map a login,
//! and every way a command from an upstream comment can fail to commit.

use kbl_core::org::Role;
use kbl_core::work_fold::decide_digest;

use super::features::{page, post, upstream_proposal, with_deciders};
use super::*;

/// A feature on `o/r` with upstream issue `o/r#9` and one upstream proposal
/// (title `P1`, text `from upstream`), in a log raised to format 30.
async fn upstream_feature(o: &OrgApp) -> String {
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V30});
    let (status, body) = post(&o.app, "tok-ops", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, made) = call(
        &o.app,
        "/v1/work/features",
        Some("tok-ops"),
        json!({"title": "Retention windows", "repo": "o/r", "upstream": "o/r#9"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let f = made["item"].as_str().unwrap().to_owned();
    let (status, body) = call(
        &o.app,
        "/v1/ingest/records",
        Some("tok-i1"),
        json!({ "record": upstream_proposal(&f) }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    f
}

/// The account ids upstream: a login is only a name, an id is the account.
fn id_of(login: &str) -> u64 {
    match login.to_ascii_lowercase().as_str() {
        "leegh" => 4242,
        "patgh" => 4243,
        "kimgh" => 4244,
        "anngh" => 4245,
        _ => 1,
    }
}

/// A time that is after everything logged so far and not in the future.
fn later() -> u64 {
    now_ms() + 10_000
}

async fn prove(o: &OrgApp, login: &str, code: &str, comment: &str) -> (StatusCode, Value) {
    call(
        &o.app,
        "/v1/ingest/logins/prove",
        Some("tok-i1"),
        json!({"source": "github", "user_id": id_of(login), "login": login, "code": code, "comment": comment, "created_ms": later()}),
    )
    .await
}

/// `token`'s person maps `login`: the challenge and its proof from that login.
async fn map(o: &OrgApp, token: &str, login: &str) {
    let (status, got) = call(
        &o.app,
        "/v1/work/logins",
        Some(token),
        json!({"login": login}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{got}");
    let code = got["code"].as_str().unwrap().to_owned();
    let (status, done) = prove(o, &login.to_ascii_lowercase(), &code, "55").await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["outcome"], "mapped");
}

fn command(f: &str, comment: &str, login: &str, digest: &str) -> Value {
    json!({
        "feature": f, "comment": comment, "user_id": id_of(login), "login": login, "proposal": 1,
        "digest": digest, "created_ms": later(), "edited": false,
    })
}

fn digest() -> String {
    decide_digest("P1", "from upstream")[..16].to_owned()
}

async fn decide(o: &OrgApp, body: Value) -> Value {
    let (status, got) = call(&o.app, "/v1/ingest/decide", Some("tok-i1"), body).await;
    assert_eq!(status, StatusCode::OK, "{got}");
    got
}

async fn rulings(o: &OrgApp, f: &str) -> usize {
    page(&o.app, f).await["rulings"].as_array().unwrap().len()
}

#[tokio::test]
async fn a_person_maps_only_their_own_login_and_an_upstream_user_maps_none() {
    let o = with_deciders().await;
    upstream_feature(&o).await;
    // Another person's login: only an org admin may, and only for a member.
    let other = json!({"login": "kimgh", "user_id": 4244, "person": "kim"});
    let (status, body) = call(&o.app, "/v1/work/logins", Some("tok-lee"), other.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(why(&body), Some("org_admin_only"));
    let stranger = json!({"login": "kimgh", "user_id": 4244, "person": "nobody"});
    let (status, body) = call(&o.app, "/v1/work/logins", Some("tok-ops"), stranger).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    // The ingest token and an agent are not people.
    for token in ["tok-i1", "tok-w1"] {
        let (status, _) = call(
            &o.app,
            "/v1/work/logins",
            Some(token),
            json!({"login": "x"}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}");
    }
    // A mapping written as a record: an org admin's only, never a person's, and never ingest's.
    let record = json!({"kind": "login_mapped", "source": "github", "user_id": 9, "login": "mallory", "person": "lee"});
    let (status, body) = post(&o.app, "tok-lee", &record).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(why(&body), Some("org_admin_only"));
    let (status, body) = call(
        &o.app,
        "/v1/ingest/records",
        Some("tok-i1"),
        json!({"record": record}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(why(&body), Some("not_allowed"));
    let (_, listed) = call(&o.app, "/v1/work/logins/get", Some("tok-ops"), json!({})).await;
    assert_eq!(listed["logins"], json!([]));
}

#[tokio::test]
async fn a_login_is_mapped_only_by_the_code_its_owner_posts() {
    let o = with_deciders().await;
    upstream_feature(&o).await;
    // No challenge, so nothing to prove.
    let (status, body) = prove(&o, "leegh", "guess", "55").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(why(&body), Some("not_proven"));
    let (_, got) = call(
        &o.app,
        "/v1/work/logins",
        Some("tok-lee"),
        json!({"login": "LeeGH"}),
    )
    .await;
    let code = got["code"].as_str().unwrap();
    // The code posted by another login proves nothing for this one.
    let (status, body) = prove(&o, "mallory", code, "55").await;
    assert_eq!(why(&body), Some("not_proven"), "{status} {body}");
    let (status, body) = prove(&o, "leegh", "not-the-code", "55").await;
    assert_eq!(why(&body), Some("not_proven"), "{status} {body}");
    // A comment written before the challenge, or one that was edited, does not count.
    for (created, edited) in [(1_u64, false), (later(), true)] {
        let (status, body) = call(
            &o.app,
            "/v1/ingest/logins/prove",
            Some("tok-i1"),
            json!({"source": "github", "user_id": 4242, "login": "leegh", "code": code, "comment": "55", "created_ms": created, "edited": edited}),
        )
        .await;
        assert_eq!(why(&body), Some("not_proven"), "{status} {body}");
    }
    let (status, body) = prove(&o, "leegh", code, "55").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The code is spent.
    let (_, body) = prove(&o, "leegh", code, "56").await;
    assert_eq!(why(&body), Some("not_proven"));
    let (_, listed) = call(&o.app, "/v1/work/logins/get", Some("tok-lee"), json!({})).await;
    assert_eq!(listed["logins"][0]["person"], "lee");
    assert_eq!(listed["logins"][0]["login"], "leegh");
}

#[tokio::test]
async fn a_mapping_is_removed_by_its_person_or_an_org_admin_and_by_nobody_else() {
    let o = with_deciders().await;
    upstream_feature(&o).await;
    map(&o, "tok-lee", "leegh").await;
    let gone = json!({"login": "leegh"});
    let (status, body) = call(
        &o.app,
        "/v1/work/logins/remove",
        Some("tok-kim"),
        gone.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = call(
        &o.app,
        "/v1/work/logins/remove",
        Some("tok-i1"),
        gone.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = call(
        &o.app,
        "/v1/work/logins/remove",
        Some("tok-lee"),
        gone.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    map(&o, "tok-lee", "leegh").await;
    let (status, body) = call(&o.app, "/v1/work/logins/remove", Some("tok-ops"), gone).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn a_command_from_a_mapped_decider_commits_the_named_proposal() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    map(&o, "tok-lee", "LeeGH").await;
    let got = decide(&o, command(&f, "900", "LeeGH", &digest())).await;
    assert_eq!(got["outcome"], "committed", "{got}");
    assert_eq!(got["ruling"], 1);
    let p = page(&o.app, &f).await;
    assert_eq!(p["rulings"][0]["by"], "lee");
    assert_eq!(p["rulings"][0]["via"], "900");
    assert_eq!(p["rulings"][0]["text"], "from upstream");
    assert_eq!(p["proposals"][0]["state"]["accepted"]["ruling"], 1);
    assert_eq!(p["decides"][0]["outcome"]["result"], "committed");
}

#[tokio::test]
async fn the_same_comment_commits_once_across_a_resync_and_two_workers() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    map(&o, "tok-lee", "leegh").await;
    let body = command(&f, "900", "leegh", &digest());
    // Two relays at once, as a second worker or a retry would send.
    let (a, b) = tokio::join!(
        call(&o.app, "/v1/ingest/decide", Some("tok-i1"), body.clone()),
        call(&o.app, "/v1/ingest/decide", Some("tok-i1"), body.clone()),
    );
    let mut outcomes = [
        a.1["outcome"].as_str().unwrap(),
        b.1["outcome"].as_str().unwrap(),
    ];
    outcomes.sort_unstable();
    assert_eq!(outcomes, ["committed", "seen"]);
    assert_eq!(decide(&o, body).await["outcome"], "seen");
    assert_eq!(rulings(&o, &f).await, 1);
}

#[tokio::test]
async fn a_command_on_a_decided_proposal_is_noted_and_commits_nothing() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    map(&o, "tok-lee", "leegh").await;
    decide(&o, command(&f, "900", "leegh", &digest())).await;
    let got = decide(&o, command(&f, "901", "leegh", &digest())).await;
    assert_eq!(
        (got["outcome"].as_str(), got["why"].as_str()),
        (Some("refused"), Some("already_decided"))
    );
    assert_eq!(rulings(&o, &f).await, 1);
    let p = page(&o.app, &f).await;
    assert_eq!(p["decides"][1]["outcome"]["why"], "already_decided");
}

#[tokio::test]
async fn a_login_nobody_mapped_or_a_person_without_the_grant_commits_nothing() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    // Unmapped.
    let got = decide(&o, command(&f, "900", "mallory", &digest())).await;
    assert_eq!(got["why"], "unmapped", "{got}");
    // Mapped, in the team, no decider grant.
    map(&o, "tok-pat", "patgh").await;
    assert_eq!(
        decide(&o, command(&f, "901", "patgh", &digest())).await["why"],
        "not_decider"
    );
    // A grant for another repo only.
    map(&o, "tok-kim", "kimgh").await;
    assert_eq!(
        decide(&o, command(&f, "902", "kimgh", &digest())).await["why"],
        "not_decider"
    );
    assert_eq!(rulings(&o, &f).await, 0);
    // The refusals are on the feature, with who and why, and no comment text.
    let p = page(&o.app, &f).await;
    let notes = p["decides"].as_array().unwrap();
    assert_eq!(notes.len(), 3);
    assert_eq!(notes[1]["login"], "patgh");
    assert_eq!(notes[1]["outcome"]["person"], "pat");
}

#[tokio::test]
async fn revoking_the_grant_or_removing_the_person_stops_the_next_command() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    map(&o, "tok-lee", "leegh").await;
    map(&o, "tok-ann", "anngh").await;
    let org = &o.teams.org().unwrap().org;
    let ops = || Key::new("ops").unwrap();
    let revoke = |person: &str, role| OrgRecord::RoleRevoked {
        team: Some(name("default")),
        person: Key::new(person).unwrap(),
        role,
    };
    org.append(ops(), revoke("lee", Some(Role::Decider)))
        .await
        .unwrap();
    assert_eq!(
        decide(&o, command(&f, "900", "leegh", &digest())).await["why"],
        "not_decider"
    );
    org.append(ops(), revoke("ann", None)).await.unwrap();
    assert_eq!(
        decide(&o, command(&f, "901", "anngh", &digest())).await["why"],
        "not_decider"
    );
    assert_eq!(rulings(&o, &f).await, 0);
}

#[tokio::test]
async fn an_unmapped_login_stops_a_command_at_once() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    map(&o, "tok-lee", "leegh").await;
    let gone = json!({"login": "leegh"});
    call(&o.app, "/v1/work/logins/remove", Some("tok-lee"), gone).await;
    assert_eq!(
        decide(&o, command(&f, "900", "leegh", &digest())).await["why"],
        "unmapped"
    );
}

#[tokio::test]
async fn a_digest_a_time_or_an_edit_that_does_not_match_commits_nothing() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    map(&o, "tok-lee", "leegh").await;
    let other = decide_digest("P1", "something else")[..16].to_owned();
    assert_eq!(
        decide(&o, command(&f, "900", "leegh", &other)).await["why"],
        "digest_mismatch"
    );
    assert_eq!(
        decide(&o, command(&f, "901", "leegh", "abc")).await["why"],
        "digest_mismatch"
    );
    let mut edited = command(&f, "902", "leegh", &digest());
    edited["edited"] = json!(true);
    assert_eq!(decide(&o, edited).await["why"], "edited_command");
    let mut old = command(&f, "903", "leegh", &digest());
    old["created_ms"] = json!(now_ms() - 8 * 24 * 3600 * 1000);
    // Older than the mapping, so the mapping check names it first.
    assert_eq!(decide(&o, old).await["why"], "before_mapping");
    let mut early = command(&f, "904", "leegh", &digest());
    early["created_ms"] = json!(now_ms() - 3_000_000);
    assert_eq!(decide(&o, early).await["why"], "before_mapping");
    let mut ahead = command(&f, "905", "leegh", &digest());
    ahead["created_ms"] = json!(now_ms() + 3_600_000);
    assert_eq!(decide(&o, ahead).await["why"], "bad_command");
    let mut none = command(&f, "906", "leegh", &digest());
    none["proposal"] = json!(7);
    assert_eq!(decide(&o, none).await["why"], "unknown_proposal");
    assert_eq!(rulings(&o, &f).await, 0);
}

#[tokio::test]
async fn a_proposal_whose_source_comment_changed_cannot_be_decided_from_upstream() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    map(&o, "tok-lee", "leegh").await;
    let changed = json!({"record": {"kind": "proposal_source_changed", "item": f, "p": 1, "change": {"state": "removed"}}});
    let (status, body) = call(&o.app, "/v1/ingest/records", Some("tok-i1"), changed).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        decide(&o, command(&f, "900", "leegh", &digest())).await["why"],
        "source_changed"
    );
    assert_eq!(rulings(&o, &f).await, 0);
}

#[tokio::test]
async fn a_crafted_record_cannot_fake_a_decide() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    map(&o, "tok-lee", "leegh").await;
    let note = json!({
        "kind": "decide_handled", "item": f, "comment": "900", "user_id": 4242, "login": "leegh", "p": 1,
        "digest": digest(), "created_ms": later(),
        "outcome": {"result": "committed", "ruling": 1, "person": "lee"}
    });
    // A person's, an org admin's and ingest's: none writes a note.
    let (status, body) = post(&o.app, "tok-lee", &note).await;
    assert_eq!(why(&body), Some("org_admin_only"), "{status} {body}");
    let (status, body) = post(&o.app, "tok-ops", &note).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("actor_not_allowed")),
        "{body}"
    );
    let (status, body) = call(
        &o.app,
        "/v1/ingest/records",
        Some("tok-i1"),
        json!({"record": note}),
    )
    .await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("not_allowed")),
        "{body}"
    );
    assert_eq!(rulings(&o, &f).await, 0);
    // The decide route is ingest's alone.
    let (status, _) = call(
        &o.app,
        "/v1/ingest/decide",
        Some("tok-ops"),
        command(&f, "9", "leegh", &digest()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn without_an_org_log_a_command_commits_nothing() {
    let plain = app().await;
    let (status, body) = call(
        &plain,
        "/v1/ingest/decide",
        Some("tok-ing"),
        command("f1", "9", "leegh", &digest()),
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn a_vouch_names_the_numeric_id_and_a_login_alone_is_refused() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    let by_login = json!({"login": "leegh", "person": "lee"});
    let (status, body) = call(&o.app, "/v1/work/logins", Some("tok-ops"), by_login).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(why(&body), Some("user_id_required"));
    let zero = json!({"login": "leegh", "person": "lee", "user_id": 0});
    let (status, body) = call(&o.app, "/v1/work/logins", Some("tok-ops"), zero).await;
    assert_eq!(why(&body), Some("user_id_required"), "{status} {body}");
    let (_, listed) = call(&o.app, "/v1/work/logins/get", Some("tok-ops"), json!({})).await;
    assert_eq!(listed["logins"], json!([]));
    let by_id = json!({"login": "leegh", "person": "lee", "user_id": 4242});
    let (status, body) = call(&o.app, "/v1/work/logins", Some("tok-ops"), by_id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, listed) = call(&o.app, "/v1/work/logins/get", Some("tok-ops"), json!({})).await;
    assert_eq!(listed["logins"][0]["user_id"], 4242);
    // The same account commits whatever its login is now.
    let mut renamed = command(&f, "900", "leegh", &digest());
    renamed["login"] = json!("lee-renamed");
    assert_eq!(decide(&o, renamed).await["outcome"], "committed");
}

#[tokio::test]
async fn a_new_account_with_a_mapped_accounts_old_login_is_unmapped() {
    let o = with_deciders().await;
    let f = upstream_feature(&o).await;
    map(&o, "tok-lee", "leegh").await;
    // Lee renames; someone else registers `leegh` and posts /decide.
    let mut squatter = command(&f, "900", "leegh", &digest());
    squatter["user_id"] = json!(9999);
    let got = decide(&o, squatter).await;
    assert_eq!(got["why"], "unmapped", "{got}");
    assert_eq!(rulings(&o, &f).await, 0);
    // Removal by the login it shows still names the one mapping.
    let (status, body) = call(
        &o.app,
        "/v1/work/logins/remove",
        Some("tok-lee"),
        json!({"user_id": 4242}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}
