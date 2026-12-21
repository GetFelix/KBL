use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex as StdMutex, OnceLock};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
use rsa::pkcs1::{EncodeRsaPrivateKey, EncodeRsaPublicKey, LineEnding};
use rsa::{RsaPrivateKey, RsaPublicKey};

use super::*;
use crate::github::transport::{Reqwest, Token};
use crate::github::{Req, Transport};

const EXPIRES: &str = "2026-11-16T13:00:00Z";
const START: u64 = 1_794_834_000 - 3600; // one hour before EXPIRES

struct Keys {
    pem: String,
    public_der: Vec<u8>,
}

fn keys() -> &'static Keys {
    static KEYS: OnceLock<Keys> = OnceLock::new();
    KEYS.get_or_init(|| {
        let private = RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 2048).unwrap();
        Keys {
            pem: private.to_pkcs1_pem(LineEnding::LF).unwrap().to_string(),
            public_der: RsaPublicKey::from(&private)
                .to_pkcs1_der()
                .unwrap()
                .as_bytes()
                .to_vec(),
        }
    })
}

#[derive(Default)]
struct Fake {
    mints: AtomicUsize,
    pings: AtomicUsize,
    discoveries: AtomicUsize,
    jwts: StdMutex<Vec<String>>,
    pinged_with: StdMutex<Vec<String>>,
    /// Statuses the mint answers with, front first; 201 once empty.
    mint_script: StdMutex<Vec<u16>>,
    /// Bearer tokens `/ping` refuses.
    revoked: StdMutex<Vec<String>>,
    ping_always_401: std::sync::atomic::AtomicBool,
    /// The installation GitHub knows now; 0 means 77, and any id mints.
    current_installation: AtomicU64,
    /// What each mint asked for: its body, or null for none.
    minted_with: StdMutex<Vec<Value>>,
    /// Lookups of an installation by its id.
    installation_reads: AtomicUsize,
}

/// What the fake's installation granted the App: more than ingest uses.
fn granted() -> Value {
    json!({
        "contents": "write", "pull_requests": "write", "issues": "write", "metadata": "read",
        "checks": "write", "actions": "read", "workflows": "write", "statuses": "read",
    })
}

fn bearer(h: &HeaderMap) -> String {
    h["authorization"]
        .to_str()
        .unwrap()
        .trim_start_matches("Bearer ")
        .to_owned()
}

async fn serve(fake: Arc<Fake>) -> String {
    async fn mint(
        State(f): State<Arc<Fake>>,
        axum::extract::Path(id): axum::extract::Path<u64>,
        h: HeaderMap,
        body: axum::body::Bytes,
    ) -> (StatusCode, axum::Json<Value>) {
        let n = f.mints.fetch_add(1, Ordering::SeqCst) + 1;
        f.minted_with
            .lock()
            .unwrap()
            .push(serde_json::from_slice(&body).unwrap_or(Value::Null));
        let current = f.current_installation.load(Ordering::SeqCst);
        if current != 0 && id != current {
            return (
                StatusCode::NOT_FOUND,
                axum::Json(json!({ "message": "Not Found" })),
            );
        }
        f.jwts.lock().unwrap().push(bearer(&h));
        let scripted = {
            let mut s = f.mint_script.lock().unwrap();
            (!s.is_empty()).then(|| s.remove(0))
        };
        match scripted {
            Some(code) if code != 201 => (
                StatusCode::from_u16(code).unwrap(),
                axum::Json(json!({
                    "message": format!("bad credentials, saw ghs_{}", "A".repeat(36))
                })),
            ),
            _ => (
                StatusCode::CREATED,
                axum::Json(json!({ "token": format!("ghs_faketoken{n}"), "expires_at": EXPIRES })),
            ),
        }
    }
    async fn discover(State(f): State<Arc<Fake>>) -> axum::Json<Value> {
        f.discoveries.fetch_add(1, Ordering::SeqCst);
        let current = f.current_installation.load(Ordering::SeqCst);
        axum::Json(
            json!({ "id": if current == 0 { 77 } else { current }, "permissions": granted() }),
        )
    }
    async fn installation(State(f): State<Arc<Fake>>) -> axum::Json<Value> {
        f.installation_reads.fetch_add(1, Ordering::SeqCst);
        axum::Json(json!({ "id": 9, "permissions": granted() }))
    }
    async fn ping(State(f): State<Arc<Fake>>, h: HeaderMap) -> (StatusCode, axum::Json<Value>) {
        f.pings.fetch_add(1, Ordering::SeqCst);
        let token = bearer(&h);
        let refused =
            f.ping_always_401.load(Ordering::SeqCst) || f.revoked.lock().unwrap().contains(&token);
        f.pinged_with.lock().unwrap().push(token);
        let code = if refused {
            StatusCode::UNAUTHORIZED
        } else {
            StatusCode::OK
        };
        (code, axum::Json(json!({ "ok": !refused })))
    }
    async fn whoami() -> axum::Json<Value> {
        axum::Json(json!({ "slug": "kbl-app", "id": 4242 }))
    }
    let app = Router::new()
        .route("/app", get(whoami))
        .route("/app/installations/{id}/access_tokens", post(mint))
        .route("/app/installations/{id}", get(installation))
        .route("/repos/{owner}/{repo}/installation", get(discover))
        .route("/orgs/{org}/installation", get(discover))
        .route("/ping", get(ping))
        .with_state(fake);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

struct Rig {
    fake: Arc<Fake>,
    api: String,
    now: Arc<AtomicU64>,
    logs: Arc<StdMutex<Vec<String>>>,
    dir: std::path::PathBuf,
}

impl Rig {
    async fn new(name: &str) -> Self {
        let fake = Arc::new(Fake::default());
        let dir = std::env::temp_dir().join(format!("kbl-app-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("key.pem"), &keys().pem).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.join("key.pem"), std::fs::Permissions::from_mode(0o600))
                .unwrap();
        }
        Self {
            api: serve(fake.clone()).await,
            fake,
            now: Arc::new(AtomicU64::new(START)),
            logs: Arc::default(),
            dir,
        }
    }

    fn auth(&self, installation: Installation) -> AppAuth {
        let now = self.now.clone();
        let logs = self.logs.clone();
        AppAuth::new(
            &AppConfig {
                id: "4242".into(),
                installation,
                private_key_file: self.dir.join("key.pem"),
            },
            &self.api,
            Arc::new(move || now.load(Ordering::SeqCst)),
            Arc::new(move |m| logs.lock().unwrap().push(m.to_owned())),
        )
        .unwrap()
    }

    fn at(&self, t: u64) {
        self.now.store(t, Ordering::SeqCst);
    }

    fn mints(&self) -> usize {
        self.fake.mints.load(Ordering::SeqCst)
    }
}

fn b64(s: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD.decode(s).unwrap()
}

#[test]
fn the_start_is_one_hour_before_the_expiry() {
    assert_eq!(
        super::super::parse_utc_ms(EXPIRES).unwrap() / 1000,
        START + 3600
    );
}

#[tokio::test]
async fn the_jwt_carries_the_claims_and_verifies_with_the_public_key() {
    let rig = Rig::new("jwt").await;
    rig.auth(Installation::Id(9)).token().await.unwrap();
    let jwt = rig.fake.jwts.lock().unwrap()[0].clone();
    let parts: Vec<&str> = jwt.split('.').collect();
    assert_eq!(parts.len(), 3);
    let head: Value = serde_json::from_slice(&b64(parts[0])).unwrap();
    assert_eq!(head, json!({ "alg": "RS256", "typ": "JWT" }));
    let claims: Value = serde_json::from_slice(&b64(parts[1])).unwrap();
    let (iat, exp) = (
        claims["iat"].as_u64().unwrap(),
        claims["exp"].as_u64().unwrap(),
    );
    assert_eq!(iat, START - 60, "issued 60s in the past for clock skew");
    assert!(exp > iat && exp - iat <= 540, "valid at most nine minutes");
    assert!(
        exp <= START + 600,
        "inside GitHub's ten minute limit from now"
    );
    assert_eq!(claims["iss"], "4242");
    UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, &keys().public_der)
        .verify(
            format!("{}.{}", parts[0], parts[1]).as_bytes(),
            &b64(parts[2]),
        )
        .expect("the signature verifies");
}

fn budget() -> Arc<crate::budget::Budget> {
    crate::budget::Budget::new(crate::budget::Vendor::Github, Some(1000), 1.0)
}

#[tokio::test]
async fn a_mint_and_an_installation_lookup_are_charged_to_the_budget() {
    let rig = Rig::new("budget").await;
    let b = budget();
    let by_id = rig.auth(Installation::Id(9)).with_budget(b.clone());
    by_id.token().await.unwrap();
    by_id.token().await.unwrap();
    // One read of the installation's grant and one mint; the second call
    // came from the cache and cost nothing.
    assert_eq!(b.snapshot().tokens, 998);
    let b = budget();
    let by_repo = rig
        .auth(Installation::Repo("o/r".into()))
        .with_budget(b.clone());
    by_repo.token().await.unwrap();
    assert_eq!(b.snapshot().tokens, 998);
}

#[tokio::test]
async fn a_token_asks_for_what_ingest_uses_and_no_more_than_the_grant() {
    let rig = Rig::new("narrow").await;
    let want = json!({ "permissions": {
        "actions": "read", "checks": "read", "contents": "read", "issues": "write",
        "metadata": "read", "pull_requests": "write", "statuses": "read",
    }});
    // Found from a repo: the lookup's answer carries the grant.
    rig.auth(Installation::Repo("o/r".into()))
        .token()
        .await
        .unwrap();
    // A fixed id: the grant is read once, then every mint reuses it.
    let by_id = rig.auth(Installation::Id(9));
    by_id.token().await.unwrap();
    rig.at(START + 3600 - 100);
    by_id.token().await.unwrap();
    assert_eq!(rig.fake.installation_reads.load(Ordering::SeqCst), 1);
    let asked = rig.fake.minted_with.lock().unwrap().clone();
    assert_eq!(asked, vec![want.clone(), want.clone(), want]);
    // Contents write and workflows, which the App holds for saving docs, never reach ingest.
    assert!(!format!("{asked:?}").contains("workflows"));
}

#[test]
fn a_grant_that_is_not_known_narrows_nothing() {
    assert_eq!(narrowed(&Value::Null), None);
    assert_eq!(narrowed(&json!({})), Some(json!({})));
    let all =
        narrowed(&json!({ "contents": "admin", "administration": "write", "members": "read" }));
    assert_eq!(
        all,
        Some(json!({ "contents": "read", "administration": "read", "members": "read" }))
    );
}

#[tokio::test]
async fn a_mint_waits_out_a_hold_on_the_budget() {
    let rig = Rig::new("held").await;
    let b = budget();
    rig.fake.mint_script.lock().unwrap().push(429);
    let auth = rig.auth(Installation::Id(9)).with_budget(b);
    let err = auth.token().await.unwrap_err();
    assert!(err.downcast_ref::<crate::budget::Limited>().is_some());
    assert_eq!(rig.mints(), 1);
    // The vendor said to wait, so no second mint goes out.
    let err = auth.token().await.unwrap_err();
    assert!(err.downcast_ref::<crate::budget::Limited>().is_some());
    assert_eq!(rig.mints(), 1);
}

#[tokio::test]
async fn a_token_is_minted_once_and_reused() {
    let rig = Rig::new("reuse").await;
    let auth = rig.auth(Installation::Id(9));
    let a = auth.token().await.unwrap();
    rig.at(START + 1800);
    let b = auth.token().await.unwrap();
    assert_eq!(a, b);
    assert_eq!(rig.mints(), 1);
}

#[tokio::test]
async fn a_token_is_replaced_five_minutes_before_it_expires() {
    let rig = Rig::new("refresh").await;
    let auth = rig.auth(Installation::Id(9));
    let a = auth.token().await.unwrap();
    rig.at(START + 3600 - 301);
    assert_eq!(auth.token().await.unwrap(), a, "301s left is still fine");
    rig.at(START + 3600 - 300);
    let b = auth.token().await.unwrap();
    assert_ne!(a, b);
    assert_eq!(rig.mints(), 2);
}

#[tokio::test]
async fn the_installation_is_found_from_a_repo_once() {
    let rig = Rig::new("discover").await;
    let auth = rig.auth(Installation::Repo("GetFelix/felix".into()));
    auth.token().await.unwrap();
    rig.at(START + 3600 - 100);
    auth.token().await.unwrap();
    assert_eq!(rig.mints(), 2);
    assert_eq!(rig.fake.discoveries.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_refused_request_refreshes_once_and_retries() {
    let rig = Rig::new("retry").await;
    let api = Reqwest::new(Token::App(Box::new(rig.auth(Installation::Id(9))))).unwrap();
    let url = format!("{}/ping", rig.api);
    assert_eq!(api.send(Req::get(url.clone())).await.unwrap().status, 200);
    rig.fake
        .revoked
        .lock()
        .unwrap()
        .push("ghs_faketoken1".into());
    let res = api.send(Req::get(url)).await.unwrap();
    assert_eq!(res.status, 200);
    assert_eq!(rig.mints(), 2);
    assert_eq!(
        *rig.fake.pinged_with.lock().unwrap(),
        ["ghs_faketoken1", "ghs_faketoken1", "ghs_faketoken2"]
    );
}

#[tokio::test]
async fn a_second_refusal_fails_clearly_after_one_refresh() {
    let rig = Rig::new("fail").await;
    rig.fake.ping_always_401.store(true, Ordering::SeqCst);
    let api = Reqwest::new(Token::App(Box::new(rig.auth(Installation::Id(9))))).unwrap();
    let err = format!(
        "{:#}",
        api.send(Req::get(format!("{}/ping", rig.api)))
            .await
            .unwrap_err()
    );
    assert!(
        err.contains("401") && err.contains("freshly minted") && err.contains("App 4242"),
        "{err}"
    );
    assert_eq!(rig.mints(), 2, "one refresh, not a loop");
    assert_eq!(rig.fake.pings.load(Ordering::SeqCst), 2);
    assert!(!err.contains("ghs_"), "{err}");
}

#[tokio::test]
async fn a_token_file_is_read_as_before_and_never_refreshed() {
    let rig = Rig::new("file").await;
    let file = rig.dir.join("token");
    std::fs::write(&file, "ghs_fromfile\n").unwrap();
    let api = Reqwest::new(Token::File(file.clone())).unwrap();
    let url = format!("{}/ping", rig.api);
    api.send(Req::get(url.clone())).await.unwrap();
    std::fs::write(&file, "ghs_rotated\n").unwrap();
    rig.fake.revoked.lock().unwrap().push("ghs_rotated".into());
    let res = api.send(Req::get(url)).await.unwrap();
    assert_eq!(res.status, 401, "a 401 is handed back, not retried");
    assert_eq!(
        *rig.fake.pinged_with.lock().unwrap(),
        ["ghs_fromfile", "ghs_rotated"]
    );
    assert_eq!(rig.mints(), 0);
}

#[tokio::test]
async fn no_secret_reaches_a_log_or_an_error() {
    let rig = Rig::new("secrets").await;
    let auth = rig.auth(Installation::Id(9));
    // A mint GitHub refuses, with a token-shaped string in its message.
    rig.fake.mint_script.lock().unwrap().push(401);
    let refused = format!("{:#}", auth.token().await.unwrap_err());
    assert!(refused.contains("401"), "{refused}");
    let token = auth.token().await.unwrap();
    let jwt = rig.fake.jwts.lock().unwrap()[0].clone();
    let body: String = keys()
        .pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect();

    let mut seen = vec![
        refused,
        format!("{auth:?}"),
        rig.logs.lock().unwrap().join("\n"),
    ];
    // A key that does not load.
    std::fs::write(
        rig.dir.join("bad.pem"),
        format!(
            "-----BEGIN RSA PRIVATE KEY-----\n{}\n-----END RSA PRIVATE KEY-----\n",
            &body[..200]
        ),
    )
    .unwrap();
    let bad = AppAuth::new(
        &AppConfig {
            id: "1".into(),
            installation: Installation::Id(1),
            private_key_file: rig.dir.join("bad.pem"),
        },
        &rig.api,
        system_clock(),
        stderr_log(),
    )
    .unwrap_err();
    seen.push(format!("{bad:#}"));
    assert!(
        rig.logs
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("minted"))
    );
    for text in &seen {
        for secret in [&token, &jwt, &body, &body[..40].to_owned(), &"A".repeat(36)] {
            assert!(!text.contains(secret.as_str()), "{text} leaks a secret");
        }
    }
}

#[tokio::test]
async fn a_reinstalled_app_is_found_again_once() {
    let rig = Rig::new("reinstall").await;
    rig.fake.current_installation.store(77, Ordering::SeqCst);
    let auth = rig.auth(Installation::Repo("GetFelix/felix".into()));
    auth.token().await.unwrap();
    // Uninstalled and installed again: the old id now answers 404.
    rig.fake.current_installation.store(88, Ordering::SeqCst);
    rig.at(START + 3600 - 100);
    auth.token().await.unwrap();
    assert_eq!(rig.fake.discoveries.load(Ordering::SeqCst), 2);
    assert_eq!(rig.mints(), 3, "the stale id, then the new one");
}

#[tokio::test]
async fn a_still_refused_installation_fails_after_one_lookup() {
    let rig = Rig::new("gone").await;
    // The lookup keeps returning 77 but 77 never mints.
    rig.fake.current_installation.store(77, Ordering::SeqCst);
    let auth = rig.auth(Installation::Repo("GetFelix/felix".into()));
    auth.token().await.unwrap();
    rig.fake.mint_script.lock().unwrap().extend([404, 404]);
    rig.at(START + 3600 - 100);
    let err = format!("{:#}", auth.token().await.unwrap_err());
    assert!(err.contains("404") && err.contains("App 4242"), "{err}");
    assert_eq!(rig.fake.discoveries.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_fixed_installation_id_is_not_looked_up() {
    let rig = Rig::new("fixed").await;
    rig.fake.mint_script.lock().unwrap().push(404);
    let auth = rig.auth(Installation::Id(9));
    assert!(auth.token().await.is_err());
    assert_eq!(rig.fake.discoveries.load(Ordering::SeqCst), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn a_key_file_others_can_read_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new("mode").await;
    let key = rig.dir.join("key.pem");
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
    let cfg = AppConfig {
        id: "1".into(),
        installation: Installation::Id(1),
        private_key_file: key.clone(),
    };
    let mk = || AppAuth::new(&cfg, &rig.api, system_clock(), Arc::new(|_| {}));
    let err = format!("{:#}", mk().unwrap_err());
    assert!(err.contains("mode 644") && err.contains("600"), "{err}");
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o400)).unwrap();
    assert!(mk().is_ok());
}

#[tokio::test]
async fn a_non_https_api_base_is_warned_about() {
    let rig = Rig::new("http").await;
    rig.auth(Installation::Id(9));
    assert!(
        rig.logs
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("not https")),
        "{:?}",
        rig.logs.lock().unwrap()
    );
}

#[tokio::test]
async fn a_clock_far_ahead_does_not_mint_on_every_call() {
    let rig = Rig::new("ahead").await;
    let auth = rig.auth(Installation::Id(9));
    // Past the expiry already, as a fast clock would read.
    rig.at(START + 7200);
    let a = auth.token().await.unwrap();
    rig.at(START + 7200 + 30);
    assert_eq!(auth.token().await.unwrap(), a);
    assert_eq!(rig.mints(), 1);
    rig.at(START + 7200 + 61);
    auth.token().await.unwrap();
    assert_eq!(rig.mints(), 2);
}

#[tokio::test]
async fn the_app_names_its_bot_login_from_its_slug() {
    let rig = Rig::new("login").await;
    let auth = rig.auth(Installation::Id(77));
    assert_eq!(auth.bot_login().await.unwrap(), "kbl-app[bot]");
    // It asks as the App, so no installation token is minted for it.
    assert_eq!(rig.mints(), 0);
}

#[test]
fn leased_repos_are_named_in_chunks_of_at_most_500() {
    let leased: Vec<String> = (0..501).map(|n| format!("o/r{n:04}")).collect();
    let first = chunk_of(leased.clone(), "O/R0000").unwrap();
    assert_eq!((first.len(), first[0].as_str()), (500, "r0000"));
    assert_eq!(chunk_of(leased.clone(), "o/r0500").unwrap(), ["r0500"]);
    assert_eq!(chunk_of(leased, "o/elsewhere"), None);
}

#[tokio::test]
async fn a_leased_repos_token_names_the_held_repos() {
    let rig = Rig::new("chunks").await;
    let auth = rig
        .auth(Installation::Id(9))
        .scoped_to(Arc::new(|| Some(vec!["o/a".into(), "o/b".into()])));
    let scoped = auth.token_for(Some("o/b")).await.unwrap();
    assert_eq!(auth.token_for(Some("O/A")).await.unwrap(), scoped);
    assert_ne!(auth.token_for(Some("x/y")).await.unwrap(), scoped);
    let minted = rig.fake.minted_with.lock().unwrap();
    assert_eq!(minted[0]["repositories"], json!(["a", "b"]));
    assert_eq!(minted[1].get("repositories"), None);
}
