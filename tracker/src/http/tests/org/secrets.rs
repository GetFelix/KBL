//! Pasted secrets and worker keys: who registers a key, what a paste must be
//! sealed to, what the worker reads back, and how a worker that cannot poll
//! shows on the Sources page.

use kbl_core::org::{Role, TokenHash};
use kbl_core::sealed::{Envelope, PublicKey, SecretKey, reseal_proof, seal};

use super::*;

const T: &str = "/v1/teams/default";

/// `ops` is the org admin and `adm` a team admin of `default`, which has
/// connection `gh` for group `g1` over `github:o/r`, secret `file:gh-token`
/// (version 1), at org format `format`.
async fn setup(format: u32) -> OrgApp {
    let o = org_app_with(
        r#"{"people":{"tok-ops":"ops","tok-adm":"adm"},"ingest":{"tok-i1":"i1"}}"#,
        Some(r#"{"people":{"tok-ops":"ops"}}"#),
    )
    .await;
    let org = &o.teams.org().unwrap().org;
    let ops = || Key::new("ops").unwrap();
    let adm = Key::new("adm").unwrap();
    let records = [
        OrgRecord::PersonAdded {
            person: adm.clone(),
            token_sha256: TokenHash::of("org-adm"),
            subject: None,
        },
        OrgRecord::RoleGranted {
            team: Some(name("default")),
            person: adm,
            role: Role::Admin,
            repos: Vec::new(),
        },
        OrgRecord::SourceAdded {
            team: name("default"),
            source: "github:o/r".into(),
        },
    ];
    for r in records {
        org.append(ops(), r).await.unwrap();
    }
    for to in 2..=format {
        let raise = json!({ "kind": "format_raised", "to": to });
        assert_eq!(org_record(&o, "tok-ops", raise).await.0, StatusCode::OK);
    }
    let conn = json!({ "name": "gh", "vendor": "github", "group": "g1", "pool": "p", "secret": "file:gh-token" });
    let (status, body) = call(&o.app, &format!("{T}/connections"), Some("tok-ops"), conn).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    o
}

fn worker(seed: u8) -> SecretKey {
    SecretKey::from_bytes([seed; 32])
}

async fn add_key(o: &OrgApp, token: &str, key: &str) -> (StatusCode, Value) {
    call(
        &o.app,
        &format!("{T}/worker-keys/g1"),
        Some(token),
        json!({ "key": key }),
    )
    .await
}

fn sealed(to: &[&SecretKey], version: u64, secret: &[u8]) -> Envelope {
    let keys: Vec<_> = to.iter().map(|k| k.public()).collect();
    let mut n = 0u8;
    seal(
        "default",
        "gh",
        version,
        &keys,
        secret,
        &mut |buf: &mut [u8]| {
            for b in buf {
                n = n.wrapping_add(37);
                *b = n;
            }
        },
    )
    .unwrap()
}

async fn paste(o: &OrgApp, token: &str, body: Value) -> (StatusCode, Value) {
    send(
        &o.app,
        Request::put(format!("{T}/connections/gh/secret")),
        Some(token),
        body,
    )
    .await
}

async fn connection(o: &OrgApp) -> Value {
    let (_, list) = get_json(&o.app, &format!("{T}/connections"), Some("tok-ops")).await;
    list["connections"][0].clone()
}

#[tokio::test]
async fn an_org_admin_registers_a_worker_key_by_the_line_it_printed() {
    let o = setup(5).await;
    let key = worker(1).public();
    let (status, body) = add_key(&o, "tok-adm", &key.line()).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::FORBIDDEN, Some("org_admin_required"))
    );
    let (status, body) = add_key(&o, "tok-ops", "kbl-ingest-key kdeadbeef nope").await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::BAD_REQUEST, Some("bad_key"))
    );
    let (status, body) = add_key(&o, "tok-ops", &key.line()).await;
    assert_eq!(
        (status, body["changed"].as_bool()),
        (StatusCode::OK, Some(true))
    );
    // A team person reads the keys with the fingerprint the worker printed.
    let (_, keys) = get_json(&o.app, &format!("{T}/worker-keys/g1"), Some("tok-adm")).await;
    assert_eq!(keys["keys"][0]["id"], key.id().as_str());
    assert_eq!(keys["keys"][0]["fingerprint"], key.fingerprint().as_str());
    assert_eq!(connection(&o).await["keys"][0]["id"], key.id().as_str());
}

#[tokio::test]
async fn a_paste_is_sealed_to_exactly_the_groups_keys_and_the_worker_reads_it_back() {
    let o = setup(3).await;
    let one = worker(1);
    let two = worker(2);
    let token = b"ghp_example_token";
    // Format 3 has no sealed secrets.
    let (status, body) = paste(
        &o,
        "tok-ops",
        json!({ "envelope": sealed(&[&one], 2, token) }),
    )
    .await;
    assert_eq!((status, why(&body)), (StatusCode::CONFLICT, Some("format")));
    for to in 4..=5 {
        let raise = json!({ "kind": "format_raised", "to": to });
        assert_eq!(org_record(&o, "tok-ops", raise).await.0, StatusCode::OK);
    }
    let (status, body) = paste(
        &o,
        "tok-ops",
        json!({ "envelope": sealed(&[&one], 2, token) }),
    )
    .await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("no_worker_keys"))
    );
    add_key(&o, "tok-ops", &one.public().line()).await;
    add_key(&o, "tok-ops", &two.public().line()).await;

    for (envelope, token_name, want) in [
        (sealed(&[&one], 2, token), "tok-ops", "recipients_changed"),
        (sealed(&[&one, &two], 3, token), "tok-ops", "stale_version"),
        (
            sealed(&[&one, &two], 2, token),
            "tok-adm",
            "org_admin_required",
        ),
    ] {
        let (_, body) = paste(&o, token_name, json!({ "envelope": envelope })).await;
        assert_eq!(why(&body), Some(want));
    }
    let mut moved = sealed(&[&one, &two], 2, token);
    moved.connection = "other".into();
    let (status, body) = paste(&o, "tok-ops", json!({ "envelope": moved })).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::BAD_REQUEST, Some("bad_envelope"))
    );

    let (status, body) = paste(
        &o,
        "tok-ops",
        json!({ "envelope": sealed(&[&one, &two], 2, token) }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let c = connection(&o).await;
    assert_eq!(
        (c["secret"].as_str(), c["secret_version"].as_u64()),
        (Some("sealed:gh"), Some(2))
    );
    assert_eq!(c["sealed_to"].as_array().unwrap().len(), 2);
    // The list, the log and the cache never hold the token itself.
    assert!(!c.to_string().contains("ghp_example_token"));
    let cached = o.broker("default").sealed_secrets.lock().unwrap().clone();
    assert!(!String::from_utf8_lossy(&cached["gh"].0).contains("ghp_example_token"));

    let (_, cfg, _) = config(&o, "group=g1", None).await;
    assert_eq!(cfg["connection"]["secret"], "sealed:gh");
    assert_eq!(cfg["connection"]["secret_version"], 2);
    let (status, got) = get_json(&o.app, "/v1/ingest/secrets/gh", Some("tok-i1")).await;
    assert_eq!(status, StatusCode::OK);
    let got: Envelope = serde_json::from_value(got).unwrap();
    assert_eq!(got.open(&two).unwrap(), token);
    // A person reads no secret, not even sealed.
    let (status, _) = get_json(&o.app, "/v1/ingest/secrets/gh", Some("tok-ops")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Pasting again rotates; the version before stays readable a while.
    let (status, _) = paste(
        &o,
        "tok-ops",
        json!({ "envelope": sealed(&[&one, &two], 3, b"ghp_next") }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let c = connection(&o).await;
    assert_eq!(c["secret_version"], 3);
    for (version, want) in [
        (2, StatusCode::OK),
        (3, StatusCode::OK),
        (4, StatusCode::NOT_FOUND),
    ] {
        let path = format!("/v1/ingest/secrets/gh?version={version}");
        assert_eq!(get_json(&o.app, &path, Some("tok-i1")).await.0, want);
    }
}

#[tokio::test]
async fn an_app_comes_with_its_private_key_and_goes_with_it() {
    let o = setup(5).await;
    let one = worker(1);
    add_key(&o, "tok-ops", &one.public().line()).await;
    let app = json!({ "id": "123", "installation_id": 456 });
    let (status, body) = paste(
        &o,
        "tok-ops",
        json!({ "envelope": sealed(&[&one], 2, b"-----BEGIN RSA PRIVATE KEY-----"), "app": app }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(connection(&o).await["app"]["installation_id"], 456);
    // Editing the connection keeps the pasted secret and its App.
    let keep = json!({ "name": "gh", "vendor": "github", "group": "g1", "pool": "q", "secret": "sealed:gh" });
    let (status, _) = call(&o.app, &format!("{T}/connections"), Some("tok-ops"), keep).await;
    assert_eq!(status, StatusCode::OK);
    let c = connection(&o).await;
    assert_eq!(
        (c["pool"].as_str(), c["app"]["id"].as_str()),
        (Some("q"), Some("123"))
    );
    // A team admin cannot replace it, nor point at a paste of their own.
    for secret in ["none", "sealed:other"] {
        let swap = json!({ "name": "gh", "vendor": "github", "group": "g1", "pool": "q", "secret": secret });
        let (status, _) = call(&o.app, &format!("{T}/connections"), Some("tok-adm"), swap).await;
        assert_ne!(status, StatusCode::OK, "{secret}");
    }
    // An org admin can, and the App goes with the key.
    let swap =
        json!({ "name": "gh", "vendor": "github", "group": "g1", "pool": "q", "secret": "none" });
    let (status, _) = call(&o.app, &format!("{T}/connections"), Some("tok-ops"), swap).await;
    assert_eq!(status, StatusCode::OK);
    assert!(connection(&o).await["app"].is_null());
}

#[tokio::test]
async fn the_last_key_a_secret_is_sealed_to_is_retired_only_by_force() {
    let o = setup(5).await;
    let one = worker(1);
    let two = worker(2);
    add_key(&o, "tok-ops", &one.public().line()).await;
    let (status, _) = paste(
        &o,
        "tok-ops",
        json!({ "envelope": sealed(&[&one], 2, b"t") }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let retire = |id: String, force: bool| {
        let app = o.app.clone();
        async move {
            let q = if force { "?force=true" } else { "" };
            send(
                &app,
                Request::delete(format!("{T}/worker-keys/g1/{id}{q}")),
                Some("tok-ops"),
                json!({}),
            )
            .await
        }
    };
    let (status, body) = retire(one.public().id(), false).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("last_key"))
    );
    // A second key does not help until the secret is sealed to it.
    add_key(&o, "tok-ops", &two.public().line()).await;
    assert_eq!(
        retire(one.public().id(), false).await.0,
        StatusCode::CONFLICT
    );
    let (status, _) = paste(
        &o,
        "tok-ops",
        json!({ "envelope": sealed(&[&one, &two], 3, b"t") }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(retire(one.public().id(), false).await.0, StatusCode::OK);
    assert_eq!(retire(two.public().id(), true).await.0, StatusCode::OK);
}

async fn beat(o: &OrgApp, instance: &str, problem: Option<&str>) -> (StatusCode, Value) {
    let body = json!({ "group": "g1", "instance": instance, "problem": problem });
    send(
        &o.app,
        Request::put("/v1/ingest/leases"),
        Some("tok-i1"),
        body,
    )
    .await
}

#[tokio::test]
async fn the_sources_page_says_when_no_worker_can_poll() {
    let o = setup(5).await;
    let connect = json!({ "connection": "gh", "sources": [{ "source": "github:o/r", "rules": [{ "name": "bugs", "mode": "propose", "labels_all": ["bug"] }] }] });
    assert_eq!(
        call(&o.app, &format!("{T}/sources"), Some("tok-ops"), connect)
            .await
            .0,
        StatusCode::OK
    );
    let resume = json!({ "sources": ["github:o/r"] });
    assert_eq!(
        call(
            &o.app,
            &format!("{T}/sources/resume"),
            Some("tok-ops"),
            resume
        )
        .await
        .0,
        StatusCode::OK
    );
    let workers = || {
        let app = o.app.clone();
        async move {
            let (_, list) = get_json(&app, &format!("{T}/sources"), Some("tok-ops")).await;
            list["workers"]["gh"].clone()
        }
    };
    assert_eq!(
        workers().await,
        json!({ "live": 0, "ready": 0, "problems": {} })
    );

    // A worker with no credential joins, says why, and is given nothing.
    let (status, body) = beat(&o, "a", Some("no_credential")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["leases"], json!([]));
    assert_eq!(
        workers().await,
        json!({ "live": 1, "ready": 0, "problems": { "no_credential": 1 } })
    );
    let (status, _) = beat(&o, "b", Some("Not A Word")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Once it can poll, the source is its.
    let (_, body) = beat(&o, "a", None).await;
    assert_eq!(body["leases"][0]["source"], "github:o/r");
    assert_eq!(
        workers().await,
        json!({ "live": 1, "ready": 1, "problems": {} })
    );
    let (_, detail) = get_json(
        &o.app,
        &format!("{T}/sources/github%3Ao%2Fr"),
        Some("tok-ops"),
    )
    .await;
    assert_eq!(detail["workers"]["ready"], 1);
}

async fn retire(o: &OrgApp, key: &SecretKey, force: bool) -> (StatusCode, Value) {
    let q = if force { "?force=true" } else { "" };
    send(
        &o.app,
        Request::delete(format!("{T}/worker-keys/g1/{}{q}", key.public().id())),
        Some("tok-ops"),
        json!({}),
    )
    .await
}

async fn asked_config(o: &OrgApp) -> Value {
    let (status, body) = get_json(&o.app, "/v1/ingest/config?group=g1", Some("tok-i1")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

async fn reseal(
    o: &OrgApp,
    by: &SecretKey,
    proof_of: &SecretKey,
    to: &Envelope,
) -> (StatusCode, Value) {
    let asked = asked_config(o).await;
    let challenge = asked["reseal"][0]["challenge"].as_str().unwrap();
    let challenge = PublicKey::from_base64(challenge).unwrap();
    let body = json!({
        "envelope": to,
        "key": by.public().id(),
        "proof": reseal_proof(proof_of, &challenge, to).unwrap(),
    });
    send(
        &o.app,
        Request::put("/v1/ingest/secrets/gh"),
        Some("tok-i1"),
        body,
    )
    .await
}

#[tokio::test]
async fn a_worker_holding_the_secret_seals_it_to_the_keys_the_group_now_has() {
    let o = setup(5).await;
    let [one, two] = [worker(1), worker(2)];
    add_key(&o, "tok-ops", &one.public().line()).await;
    let (status, _) = paste(
        &o,
        "tok-ops",
        json!({ "envelope": sealed(&[&one], 2, b"t") }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Sealed to the group's keys: nothing to do.
    assert!(asked_config(&o).await["reseal"].is_null());

    add_key(&o, "tok-ops", &two.public().line()).await;
    let asked = asked_config(&o).await;
    assert_eq!(asked["connection"]["sealed_to"], json!([one.public().id()]));
    assert_eq!(asked["reseal"][0]["connection"], "gh");
    assert_eq!(asked["reseal"][0]["version"], 2);
    assert_eq!(asked["reseal"][0]["keys"].as_array().unwrap().len(), 2);

    let both = sealed(&[&one, &two], 2, b"t");
    // The new key's holder cannot open the secret yet, and naming another
    // worker's key without holding it proves nothing.
    for (by, proof_of) in [(&two, &two), (&one, &two)] {
        let (status, body) = reseal(&o, by, proof_of, &both).await;
        assert_eq!(
            (status, why(&body)),
            (StatusCode::FORBIDDEN, Some("not_a_holder"))
        );
    }
    let (status, body) = reseal(&o, &one, &one, &sealed(&[&two], 2, b"t")).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("recipients_changed"))
    );
    let (status, body) = reseal(&o, &one, &one, &both).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(asked_config(&o).await["reseal"].is_null());
    let (_, got) = get_json(&o.app, "/v1/ingest/secrets/gh", Some("tok-i1")).await;
    assert_eq!(serde_json::from_value::<Envelope>(got).unwrap(), both);
    assert_eq!(connection(&o).await["secret_version"], 2);

    // Another key can open it now, so the first retires without force, and
    // the secret is to be sealed again without it.
    assert_eq!(retire(&o, &one, false).await.0, StatusCode::OK);
    assert_eq!(
        asked_config(&o).await["reseal"][0]["keys"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let (status, body) = reseal(&o, &two, &two, &sealed(&[&two], 2, b"t")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(connection(&o).await["rotate_at_vendor"], false);
}

#[tokio::test]
async fn a_forced_retirement_marks_what_the_key_could_read_until_it_is_pasted_again() {
    let o = setup(5).await;
    let [one, two] = [worker(1), worker(2)];
    add_key(&o, "tok-ops", &one.public().line()).await;
    add_key(&o, "tok-ops", &two.public().line()).await;
    let body = json!({ "envelope": sealed(&[&one, &two], 2, b"t"), "expires": "soon" });
    assert_eq!(paste(&o, "tok-ops", body).await.0, StatusCode::BAD_REQUEST);
    let body = json!({ "envelope": sealed(&[&one, &two], 2, b"t"), "expires": "2027-01-31" });
    assert_eq!(paste(&o, "tok-ops", body).await.0, StatusCode::OK);
    assert_eq!(connection(&o).await["expires"], "2027-01-31");
    let (_, keys) = get_json(&o.app, &format!("{T}/worker-keys/g1"), Some("tok-ops")).await;
    assert_eq!(keys["keys"][0]["opens"], json!(["gh"]));

    assert_eq!(retire(&o, &one, true).await.0, StatusCode::OK);
    assert_eq!(connection(&o).await["rotate_at_vendor"], true);
    // Sealing it again does not take back what the key already read.
    let (status, body) = reseal(&o, &two, &two, &sealed(&[&two], 2, b"t")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(connection(&o).await["rotate_at_vendor"], true);
    let body = json!({ "envelope": sealed(&[&two], 3, b"new") });
    assert_eq!(paste(&o, "tok-ops", body).await.0, StatusCode::OK);
    assert_eq!(connection(&o).await["rotate_at_vendor"], false);
}

#[tokio::test]
async fn the_sources_page_names_the_keys_a_worker_would_not_re_seal_to() {
    let o = setup(5).await;
    let fingerprint = worker(2).public().fingerprint();
    let beat = |unpinned: Value| {
        let app = o.app.clone();
        async move {
            let body = json!({ "group": "g1", "instance": "a", "unpinned": unpinned });
            send(
                &app,
                Request::put("/v1/ingest/leases"),
                Some("tok-i1"),
                body,
            )
            .await
        }
    };
    assert_eq!(beat(json!(["not one"])).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(beat(json!([fingerprint])).await.0, StatusCode::OK);
    assert_eq!(
        connection(&o).await["workers"]["unpinned"],
        json!([fingerprint])
    );
    assert_eq!(beat(json!([])).await.0, StatusCode::OK);
    assert!(connection(&o).await["workers"]["unpinned"].is_null());
}
