//! Sign-in against a fake IdP: an OIDC provider and GitHub's OAuth2 endpoints,
//! served on a loopback port the tracker calls for real.

use std::collections::HashMap;
use std::sync::atomic::AtomicU64;

use axum::extract::RawForm;
use axum::response::Response as AxResponse;
use reqwest::Url;

use super::*;
use crate::auth::jwt::{Keys, Parts};
use crate::auth::{Settings, SignIn};

const SECRET: &str = "s3cret";
const TOKENS: &str = r#"{"agents":{"tok-w1":"w1"},"people":{"tok-gab":"gab","tok-ana":"ana"},
    "emails":{"gab":"Gab@Example.com","ana":["ana@example.com","ana@other.example"]}}"#;

/// What the fake IdP holds: one code per login, with the claims its ID
/// token will carry, or the emails GitHub answers.
struct Idp {
    issuer: String,
    keys: Keys,
    codes: StdMutex<HashMap<String, Grant>>,
    emails: StdMutex<Value>,
    /// Codes posted to the token endpoint, and how long it takes to answer.
    trades: AtomicU64,
    token_delay_ms: AtomicU64,
}

struct Grant {
    /// Signed with a key the IdP's JWKS does not have.
    forged: bool,
    /// Traded, but answered without an ID token.
    bare: bool,
    challenge: String,
    redirect_uri: String,
    claims: Value,
}

fn form(body: &[u8]) -> HashMap<String, String> {
    let text = std::str::from_utf8(body).unwrap();
    Url::parse(&format!("http://x/?{text}"))
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

/// The code's grant, once, if the form proves the PKCE verifier, the client
/// secret and the same redirect URI.
fn redeem(idp: &Idp, f: &HashMap<String, String>) -> Option<Grant> {
    let grant = idp.codes.lock().unwrap().remove(f.get("code")?)?;
    let challenge = crate::auth::jwt::b64(
        ring::digest::digest(&ring::digest::SHA256, f.get("code_verifier")?.as_bytes()).as_ref(),
    );
    (f.get("client_secret")? == SECRET
        && f.get("redirect_uri")? == &grant.redirect_uri
        && challenge == grant.challenge)
        .then_some(grant)
}

async fn serve_idp() -> Arc<Idp> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let idp = Arc::new(Idp {
        issuer: issuer.clone(),
        keys: Keys::from_pems(&Keys::generate_pem().unwrap(), &[]).unwrap(),
        codes: StdMutex::new(HashMap::new()),
        emails: StdMutex::new(json!([])),
        trades: AtomicU64::new(0),
        token_delay_ms: AtomicU64::new(0),
    });
    let (a, b, c, d) = (idp.clone(), idp.clone(), idp.clone(), idp.clone());
    let app = Router::new()
        .route(
            "/.well-known/openid-configuration",
            get(move || {
                let i = issuer.clone();
                async move {
                    Json(json!({
                        "issuer": i, "authorization_endpoint": format!("{i}/authorize"),
                        "token_endpoint": format!("{i}/token"), "jwks_uri": format!("{i}/jwks.json"),
                    }))
                }
            }),
        )
        .route(
            "/jwks.json",
            get(move || {
                let keys = a.keys.jwks();
                async move { Json(keys) }
            }),
        )
        .route(
            "/token",
            post(move |RawForm(body): RawForm| {
                let idp = b.clone();
                async move {
                    idp.trades.fetch_add(1, Ordering::SeqCst);
                    let delay = idp.token_delay_ms.load(Ordering::SeqCst);
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                    match redeem(&idp, &form(&body)) {
                        Some(g) if g.bare => Json(json!({ "access_token": "at" })).into_response(),
                        Some(g) => {
                            let token = if g.forged {
                                let other = Keys::from_pems(&Keys::generate_pem().unwrap(), &[]).unwrap();
                                other.sign(&g.claims)
                            } else {
                                idp.keys.sign(&g.claims)
                            };
                            Json(json!({ "id_token": token })).into_response()
                        }
                        None => (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_grant"})))
                            .into_response(),
                    }
                }
            }),
        )
        .route(
            "/login/oauth/access_token",
            post(move |RawForm(body): RawForm| {
                let idp = c.clone();
                async move {
                    match redeem(&idp, &form(&body)) {
                        Some(_) => Json(json!({ "access_token": "gho_fake" })),
                        None => Json(json!({ "error": "bad_verification_code" })),
                    }
                }
            }),
        )
        .route(
            "/user/emails",
            get(move |headers: HeaderMap| {
                let idp = d.clone();
                async move {
                    if bearer(&headers) != Some("gho_fake") {
                        return StatusCode::UNAUTHORIZED.into_response();
                    }
                    Json(idp.emails.lock().unwrap().clone()).into_response()
                }
            }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    idp
}

struct Rig {
    app: Router,
    idp: Arc<Idp>,
    sign_in: Arc<SignIn>,
    now: Arc<AtomicU64>,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

async fn rig() -> Rig {
    let idp = serve_idp().await;
    let settings = json!({
        "public_url": "https://kbl.test",
        "signing_key_file": "key.pem",
        "gateway": { "url": "wss://kbl.test/ws", "room": "kbl", "client_id": "kbl" },
        "agent_audience": "kbl-agents",
        "providers": [
            { "name": "fake", "label": "Fake", "kind": "oidc", "issuer": idp.issuer,
              "client_id": "kbl-client", "client_secret_file": "secret" },
            { "name": "gh", "kind": "github", "client_id": "gh-client", "client_secret_file": "secret",
              "web_url": idp.issuer, "api_url": idp.issuer }
        ]
    });
    let pem = Keys::generate_pem().unwrap();
    let settings = Settings::parse(&settings.to_string(), &|p| {
        Ok(match p.file_name().unwrap().to_str().unwrap() {
            "key.pem" => pem.clone(),
            _ => format!("{SECRET}\n"),
        })
    })
    .unwrap();
    let now = Arc::new(AtomicU64::new(unix_now()));
    let clock = now.clone();
    let sign_in = Arc::new(
        SignIn::with_clock(settings, Arc::new(move || clock.load(Ordering::SeqCst))).unwrap(),
    );
    let teams = Teams::new(vec![team("default", Quiet::default(), TOKENS, 64).await])
        .unwrap()
        .with_sign_in(sign_in.clone());
    Rig {
        app: router(Arc::new(teams)),
        idp,
        sign_in,
        now,
    }
}

async fn raw(app: &Router, req: axum::http::request::Builder) -> AxResponse {
    app.clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

fn location(res: &AxResponse) -> String {
    res.headers()
        .get(header::LOCATION)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned()
}

/// `name=value` of a cookie the answer sets, as a browser would send it back.
fn set_cookie(res: &AxResponse, name: &str) -> Option<String> {
    res.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .find(|v| v.starts_with(&format!("{name}=")))
        .map(|v| v.split(';').next().unwrap().to_owned())
}

/// A started login: what the IdP's authorize endpoint was sent, and the
/// binding cookie.
struct Login {
    query: HashMap<String, String>,
    authorize: String,
    binding: String,
}

async fn start(r: &Rig, provider: &str, back: &str) -> Login {
    let res = raw(
        &r.app,
        Request::get(format!("/v1/auth/login/{provider}?return={back}")),
    )
    .await;
    assert_eq!(res.status(), StatusCode::FOUND);
    let to = Url::parse(&location(&res)).unwrap();
    let cookie = res
        .headers()
        .get(header::SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax") && cookie.contains("Secure")
    );
    Login {
        query: to.query_pairs().into_owned().collect(),
        authorize: format!("{}{}", to.origin().ascii_serialization(), to.path()),
        binding: set_cookie(&res, "kbl_login").unwrap(),
    }
}

impl Login {
    fn q(&self, k: &str) -> &str {
        &self.query[k]
    }
}

/// The IdP signs the person in: a code whose ID token carries `claims` on
/// top of good ones.
fn approve(r: &Rig, login: &Login, code: &str, claims: Value) {
    let now = r.now.load(Ordering::SeqCst);
    let mut all = json!({
        "iss": r.idp.issuer, "aud": "kbl-client", "sub": "idp-gab", "iat": now, "exp": now + 300,
        "nonce": login.query.get("nonce"), "email": "gab@example.com", "email_verified": true,
    });
    for (k, v) in claims.as_object().unwrap() {
        if v.is_null() {
            all.as_object_mut().unwrap().remove(k);
        } else {
            all[k] = v.clone();
        }
    }
    r.idp.codes.lock().unwrap().insert(
        code.to_owned(),
        Grant {
            forged: false,
            bare: false,
            challenge: login.q("code_challenge").to_owned(),
            redirect_uri: login.q("redirect_uri").to_owned(),
            claims: all,
        },
    );
}

async fn callback(
    r: &Rig,
    provider: &str,
    code: &str,
    state: &str,
    cookie: Option<&str>,
) -> AxResponse {
    let mut req = Request::get(format!(
        "/v1/auth/callback/{provider}?code={code}&state={state}"
    ));
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
    }
    raw(&r.app, req).await
}

/// Signs in through `fake` with `claims`; the callback's answer.
async fn sign_in(r: &Rig, claims: Value) -> AxResponse {
    let login = start(r, "fake", "/items").await;
    approve(r, &login, "code-1", claims);
    callback(r, "fake", "code-1", login.q("state"), Some(&login.binding)).await
}

async fn refresh(r: &Rig, cookie: &str) -> (StatusCode, Value, Option<String>) {
    let res = raw(
        &r.app,
        Request::post("/v1/auth/refresh")
            .header(header::COOKIE, cookie)
            .header("x-kbl-auth", "1")
            .header(header::ORIGIN, "https://kbl.test"),
    )
    .await;
    let status = res.status();
    let cookie = set_cookie(&res, "kbl_refresh").filter(|c| c != "kbl_refresh=");
    let body = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&body).unwrap_or(Value::Null),
        cookie,
    )
}

/// Signed in as gab: the refresh cookie and the first tokens.
async fn signed_in(r: &Rig) -> (String, Value) {
    let res = sign_in(r, json!({})).await;
    assert_eq!(location(&res), "/items");
    let cookie = set_cookie(&res, "kbl_refresh").unwrap();
    let (status, body, next) = refresh(r, &cookie).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (next.unwrap(), body)
}

fn error_of(res: &AxResponse) -> String {
    let to = location(res);
    Url::parse(&format!("https://kbl.test{to}"))
        .unwrap()
        .query_pairs()
        .find(|(k, _)| k == "sign_in_error")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default()
}

#[tokio::test]
async fn a_good_login_gives_tokens_the_tracker_and_the_gateway_take() {
    let r = rig().await;
    let (status, providers) = get_json(&r.app, "/v1/auth/providers", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        providers["providers"][0],
        json!({"name": "fake", "label": "Fake"})
    );
    assert_eq!(
        providers["gateway"],
        json!({"url": "wss://kbl.test/ws", "room": "kbl"})
    );
    assert_eq!(providers["allow_token_paste"], false);

    let login = start(&r, "fake", "/items?x=1").await;
    assert_eq!(login.authorize, format!("{}/authorize", r.idp.issuer));
    assert_eq!(
        login.q("redirect_uri"),
        "https://kbl.test/v1/auth/callback/fake"
    );
    assert_eq!(login.q("code_challenge_method"), "S256");
    assert_eq!(login.q("scope"), "openid email profile");
    approve(&r, &login, "code-1", json!({ "email": "GAB@example.com" }));
    let res = callback(&r, "fake", "code-1", login.q("state"), Some(&login.binding)).await;
    assert_eq!(location(&res), "/items?x=1");
    let all: Vec<&str> = res
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .collect();
    let refresh_cookie = all.iter().find(|c| c.starts_with("kbl_refresh=")).unwrap();
    for part in ["HttpOnly", "SameSite=Strict", "Secure", "Path=/v1/auth;"] {
        assert!(
            refresh_cookie.contains(part),
            "{refresh_cookie} lacks {part}"
        );
    }
    assert!(
        all.iter().any(|c| c.starts_with("kbl_login=;")),
        "the binding cookie is cleared"
    );

    let (status, body, _) = refresh(&r, &set_cookie(&res, "kbl_refresh").unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["person"], "gab");
    assert_eq!(body["expires_in"], 900);
    let access = body["access_token"].as_str().unwrap();
    let (status, me) = get_json(&r.app, "/v1/me", Some(access)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["person"], "gab");

    // The gateway's ID token: the tracker's issuer and keys, the gateway's audience.
    let (_, jwks) = get_json(&r.app, "/.well-known/jwks.json", None).await;
    let (_, discovery) = get_json(&r.app, "/.well-known/openid-configuration", None).await;
    assert_eq!(discovery["issuer"], "https://kbl.test");
    assert_eq!(
        discovery["jwks_uri"],
        "https://kbl.test/.well-known/jwks.json"
    );
    let id = body["id_token"].as_str().unwrap();
    let parts = Parts::of(id).unwrap();
    assert!(parts.signed_by(&jwks));
    assert_eq!(parts.claims["aud"], "kbl");
    assert_eq!(parts.claims["sub"], "person:gab");
    assert_eq!(parts.claims["iss"], "https://kbl.test");
    // An audience per use: the gateway's token is no tracker credential.
    let (status, _) = get_json(&r.app, "/v1/me", Some(id)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_state_is_single_use_and_bound_to_the_browser() {
    let r = rig().await;
    let login = start(&r, "fake", "/").await;
    approve(&r, &login, "code-1", json!({}));
    // Another browser, or none, with the right state: a made-up cookie, a
    // tampered one, another login's, or no cookie at all.
    let other = start(&r, "fake", "/").await;
    let (name, sealed) = login.binding.split_once('=').unwrap();
    let mut tampered = sealed.as_bytes().to_vec();
    tampered[20] = if tampered[20] == b'A' { b'B' } else { b'A' };
    let tampered = format!("{name}={}", String::from_utf8(tampered).unwrap());
    for cookie in [
        Some("kbl_login=other"),
        Some(tampered.as_str()),
        Some(other.binding.as_str()),
        None,
    ] {
        let res = callback(&r, "fake", "code-1", login.q("state"), cookie).await;
        assert_eq!(error_of(&res), "state", "{cookie:?}");
        assert!(set_cookie(&res, "kbl_refresh").is_none(), "{cookie:?}");
    }
    let res = callback(&r, "fake", "code-1", "made-up", Some(&login.binding)).await;
    assert_eq!(error_of(&res), "state");
    // Every answer clears the browser's login cookie, so a failed try uses
    // it up there. Another browser's failed tries cannot spend this one.
    assert!(
        callback(&r, "fake", "code-1", "made-up", Some(&login.binding))
            .await
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .any(|c| c.to_str().unwrap().starts_with("kbl_login=;"))
    );
    let res = callback(&r, "fake", "code-1", login.q("state"), Some(&login.binding)).await;
    assert!(set_cookie(&res, "kbl_refresh").is_some());

    // A good login cannot be finished twice.
    let login = start(&r, "fake", "/").await;
    approve(&r, &login, "code-2", json!({}));
    let res = callback(&r, "fake", "code-2", login.q("state"), Some(&login.binding)).await;
    assert!(set_cookie(&res, "kbl_refresh").is_some());
    let res = callback(&r, "fake", "code-2", login.q("state"), Some(&login.binding)).await;
    assert_eq!(error_of(&res), "state");
    assert!(set_cookie(&res, "kbl_refresh").is_none());

    // A state for one provider does not finish another's login.
    let login = start(&r, "fake", "/").await;
    let res = callback(&r, "gh", "code-3", login.q("state"), Some(&login.binding)).await;
    assert_eq!(error_of(&res), "state");
}

#[tokio::test]
async fn a_login_older_than_ten_minutes_is_refused() {
    let r = rig().await;
    let login = start(&r, "fake", "/").await;
    r.now
        .fetch_add(crate::auth::PENDING_SECS + 1, Ordering::SeqCst);
    approve(&r, &login, "code-1", json!({}));
    let res = callback(&r, "fake", "code-1", login.q("state"), Some(&login.binding)).await;
    assert_eq!(error_of(&res), "state");
}

#[tokio::test]
async fn a_replayed_code_is_refused_by_the_idp() {
    let r = rig().await;
    let first = start(&r, "fake", "/").await;
    approve(&r, &first, "code-1", json!({}));
    let res = callback(&r, "fake", "code-1", first.q("state"), Some(&first.binding)).await;
    assert!(set_cookie(&res, "kbl_refresh").is_some());
    // The same code with a fresh login: the IdP took it already.
    let second = start(&r, "fake", "/").await;
    let res = callback(
        &r,
        "fake",
        "code-1",
        second.q("state"),
        Some(&second.binding),
    )
    .await;
    assert_eq!(error_of(&res), "idp");
}

#[tokio::test]
async fn id_tokens_failing_a_check_are_refused() {
    let r = rig().await;
    let now = r.now.load(Ordering::SeqCst);
    for (claims, why) in [
        (json!({ "nonce": "another" }), "token"),
        (json!({ "nonce": null }), "token"),
        (json!({ "aud": "someone-else" }), "token"),
        (json!({ "aud": ["kbl-client", "other"] }), "token"),
        (json!({ "iss": "https://evil.example" }), "token"),
        (json!({ "exp": now - 120 }), "token"),
        (json!({ "iat": null }), "token"),
        (json!({ "email_verified": false }), "unverified"),
        (json!({ "email_verified": null }), "unverified"),
        (json!({ "email": null }), "unverified"),
        (json!({ "email": "nobody@example.com" }), "unknown_person"),
    ] {
        let res = sign_in(&r, claims.clone()).await;
        assert_eq!(error_of(&res), why, "{claims}");
        assert!(set_cookie(&res, "kbl_refresh").is_none(), "{claims}");
        assert!(location(&res).starts_with("/items?"), "{claims}");
    }
    // `azp` naming this client makes a second audience fine.
    let res = sign_in(
        &r,
        json!({ "aud": ["kbl-client", "other"], "azp": "kbl-client" }),
    )
    .await;
    assert!(set_cookie(&res, "kbl_refresh").is_some());
}

#[tokio::test]
async fn an_id_token_signed_by_another_key_is_refused() {
    let r = rig().await;
    let login = start(&r, "fake", "/").await;
    approve(&r, &login, "code-1", json!({}));
    r.idp
        .codes
        .lock()
        .unwrap()
        .get_mut("code-1")
        .unwrap()
        .forged = true;
    let res = callback(&r, "fake", "code-1", login.q("state"), Some(&login.binding)).await;
    assert_eq!(error_of(&res), "token");
}

#[tokio::test]
async fn the_return_path_stays_on_the_dashboard() {
    let r = rig().await;
    for (asked, back) in [
        ("//evil.example/x", "/"),
        ("https://evil.example", "/"),
        ("/%5C%5Cevil.example", "/"),
        ("/%0D%0ASet-Cookie:x", "/"),
        ("/items", "/items"),
    ] {
        let login = start(&r, "fake", asked).await;
        approve(&r, &login, "code-1", json!({}));
        let res = callback(&r, "fake", "code-1", login.q("state"), Some(&login.binding)).await;
        assert_eq!(location(&res), back, "{asked}");
    }
    assert_eq!(crate::auth::safe_return("/\\evil"), "/");
    assert_eq!(crate::auth::safe_return("/a\nb"), "/");
}

#[tokio::test]
async fn refresh_rotates_and_a_reused_cookie_ends_the_session() {
    let r = rig().await;
    let (cookie, _) = signed_in(&r).await;
    let (status, body, next) = refresh(&r, &cookie).await;
    assert_eq!(status, StatusCode::OK);
    let next = next.unwrap();
    assert_ne!(next, cookie);
    // A second tab with the cookie just replaced: tokens, and the current
    // cookie again rather than one that would replace the first tab's.
    let (status, again, same) = refresh(&r, &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(same.as_deref(), Some(next.as_str()));
    assert_eq!(again["person"], body["person"]);
    // Six seconds on, past the five-second grace, the old cookie is a stolen
    // one: the session ends.
    r.now.fetch_add(6, Ordering::SeqCst);
    let (status, _, _) = refresh(&r, &cookie).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = refresh(&r, &next).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let access = body["access_token"].as_str().unwrap();
    let (status, _) = get_json(&r.app, "/v1/me", Some(access)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_retried_refresh_whose_answer_was_lost_keeps_the_session() {
    let r = rig().await;
    let (cookie, _) = signed_in(&r).await;
    // The refresh's answer, and the cookie in it, never reach the browser.
    let (status, _, lost) = refresh(&r, &cookie).await;
    assert_eq!(status, StatusCode::OK);
    // It retries with the cookie it still holds and gets the one it missed.
    r.now.fetch_add(4, Ordering::SeqCst);
    let (status, _, retried) = refresh(&r, &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(retried, lost);
    // The next refresh, near the access token's expiry, still works.
    r.now.fetch_add(14 * 60, Ordering::SeqCst);
    let (status, body, next) = refresh(&r, &retried.unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["person"], "gab");
    let (status, _, _) = refresh(&r, &next.unwrap()).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn login_starts_keep_nothing_on_the_tracker_and_are_never_refused() {
    let r = rig().await;
    let first = start(&r, "fake", "/items").await;
    // Far more than any table of waiting logins would hold, with no callback.
    for _ in 0..3000 {
        let res = raw(&r.app, Request::get("/v1/auth/login/fake?return=/")).await;
        assert_eq!(res.status(), StatusCode::FOUND);
        assert!(location(&res).starts_with(&r.idp.issuer));
    }
    assert_eq!(r.sign_in.held(), 0);
    // The first login, and a new one, still finish.
    approve(&r, &first, "code-1", json!({}));
    let res = callback(&r, "fake", "code-1", first.q("state"), Some(&first.binding)).await;
    assert_eq!(location(&res), "/items");
    let res = sign_in(&r, json!({})).await;
    assert!(set_cookie(&res, "kbl_refresh").is_some());
    // Only finished code exchanges are held, until their logins expire.
    assert_eq!(r.sign_in.held(), 2);
    r.now
        .fetch_add(crate::auth::PENDING_SECS + 1, Ordering::SeqCst);
    sign_in(&r, json!({})).await;
    assert_eq!(r.sign_in.held(), 1);
}

#[tokio::test]
async fn of_two_callbacks_at_once_with_one_login_only_one_reaches_the_idp() {
    let r = rig().await;
    let login = start(&r, "fake", "/").await;
    approve(&r, &login, "code-1", json!({}));
    r.idp.token_delay_ms.store(200, Ordering::SeqCst);
    let (a, b) = tokio::join!(
        callback(&r, "fake", "code-1", login.q("state"), Some(&login.binding)),
        callback(&r, "fake", "code-1", login.q("state"), Some(&login.binding)),
    );
    assert_eq!(r.idp.trades.load(Ordering::SeqCst), 1);
    let mut errors = [error_of(&a), error_of(&b)];
    errors.sort();
    assert_eq!(errors, ["".to_owned(), "state".to_owned()]);
    assert_eq!(
        [&a, &b]
            .iter()
            .filter(|res| set_cookie(res, "kbl_refresh").is_some())
            .count(),
        1
    );
}

#[tokio::test]
async fn a_state_stays_spent_when_sign_in_fails_after_the_trade() {
    let r = rig().await;
    // No ID token in the answer, and one signed by a key the IdP does not
    // publish: both fail after the IdP traded the code.
    for (spoil, why) in [("bare", "idp"), ("forged", "token")] {
        let login = start(&r, "fake", "/").await;
        approve(&r, &login, "code-1", json!({}));
        {
            let mut codes = r.idp.codes.lock().unwrap();
            let grant = codes.get_mut("code-1").unwrap();
            grant.bare = spoil == "bare";
            grant.forged = spoil == "forged";
        }
        let res = callback(&r, "fake", "code-1", login.q("state"), Some(&login.binding)).await;
        assert_eq!(error_of(&res), why, "{spoil}");
        // A good code for the same login is refused before it reaches the IdP.
        approve(&r, &login, "code-2", json!({}));
        let trades = r.idp.trades.load(Ordering::SeqCst);
        let res = callback(&r, "fake", "code-2", login.q("state"), Some(&login.binding)).await;
        assert_eq!(error_of(&res), "state", "{spoil}");
        assert_eq!(r.idp.trades.load(Ordering::SeqCst), trades, "{spoil}");
    }
}

#[tokio::test]
async fn a_code_the_idp_refuses_gives_the_state_back() {
    let r = rig().await;
    let login = start(&r, "fake", "/items").await;
    let res = callback(
        &r,
        "fake",
        "made-up",
        login.q("state"),
        Some(&login.binding),
    )
    .await;
    assert_eq!(error_of(&res), "idp");
    assert_eq!(r.sign_in.held(), 0);
    // A cancel claims nothing either.
    let res = raw(
        &r.app,
        Request::get(format!(
            "/v1/auth/callback/fake?state={}&error=access_denied",
            login.q("state")
        ))
        .header(header::COOKIE, &login.binding),
    )
    .await;
    assert_eq!(error_of(&res), "cancelled");
    assert_eq!(r.sign_in.held(), 0);
    approve(&r, &login, "code-1", json!({}));
    let res = callback(&r, "fake", "code-1", login.q("state"), Some(&login.binding)).await;
    assert_eq!(location(&res), "/items");
}

#[tokio::test]
async fn refresh_and_logout_need_the_dashboards_own_page() {
    let r = rig().await;
    let (cookie, _) = signed_in(&r).await;
    for (path, header, origin) in [
        ("/v1/auth/refresh", false, None),
        ("/v1/auth/refresh", true, Some("https://evil.example")),
        ("/v1/auth/logout", false, None),
        ("/v1/auth/logout", true, Some("https://evil.example")),
    ] {
        let mut req = Request::post(path).header(header::COOKIE, &cookie);
        if header {
            req = req.header("x-kbl-auth", "1");
        }
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o);
        }
        assert_eq!(
            raw(&r.app, req).await.status(),
            StatusCode::FORBIDDEN,
            "{path} {origin:?}"
        );
    }
    let (status, _, _) = refresh(&r, &cookie).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the refused calls did not end the session"
    );
}

#[tokio::test]
async fn logout_ends_the_session_and_its_access_tokens() {
    let r = rig().await;
    let (cookie, body) = signed_in(&r).await;
    let access = body["access_token"].as_str().unwrap().to_owned();
    let res = raw(
        &r.app,
        Request::post("/v1/auth/logout")
            .header(header::COOKIE, &cookie)
            .header("x-kbl-auth", "1"),
    )
    .await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(
        res.headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("kbl_refresh=; Path=/v1/auth; Max-Age=0")
    );
    let (status, _) = get_json(&r.app, "/v1/me", Some(&access)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _, _) = refresh(&r, &cookie).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_person_taken_out_of_the_token_file_is_signed_out() {
    let r = rig().await;
    let (cookie, body) = signed_in(&r).await;
    let access = body["access_token"].as_str().unwrap();
    // The same sessions behind a token file without gab, as after a reload.
    let without = r#"{"people":{"tok-ana":"ana"},"emails":{"ana":"ana@example.com"}}"#;
    let teams = Teams::new(vec![team("default", Quiet::default(), without, 64).await])
        .unwrap()
        .with_sign_in(r.sign_in.clone());
    let app = router(Arc::new(teams));
    let (status, _) = get_json(&app, "/v1/me", Some(access)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let res = raw(
        &app,
        Request::post("/v1/auth/refresh")
            .header(header::COOKIE, &cookie)
            .header("x-kbl-auth", "1"),
    )
    .await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    // The session is gone, not only refused there.
    let (status, _, _) = refresh(&r, &cookie).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_tampered_expired_or_foreign_jwt_is_no_person_token() {
    let r = rig().await;
    let (_, body) = signed_in(&r).await;
    let access = body["access_token"].as_str().unwrap();
    let (header, rest) = access.split_once('.').unwrap();
    let (payload, signature) = rest.split_once('.').unwrap();
    let mut claims: Value = serde_json::from_slice(
        &base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, payload)
            .unwrap(),
    )
    .unwrap();
    claims["sub"] = json!("person:ana");
    let forged = format!(
        "{header}.{}.{signature}",
        crate::auth::jwt::b64(claims.to_string().as_bytes())
    );
    let other = Keys::from_pems(&Keys::generate_pem().unwrap(), &[]).unwrap();
    let foreign = other.sign(&claims);
    let unsigned = format!("{header}.{payload}.");
    for token in [forged.as_str(), foreign.as_str(), unsigned.as_str()] {
        let (status, _) = get_json(&r.app, "/v1/me", Some(token)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{token}");
    }
    // Signed by the tracker for a session that does not exist.
    let mut made_up = claims.clone();
    made_up["sid"] = json!("no-such-session");
    let made_up = r.sign_in.sign_for_test(&made_up);
    let (status, _) = get_json(&r.app, "/v1/me", Some(&made_up)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // The real one, until it expires.
    let (status, _) = get_json(&r.app, "/v1/me", Some(access)).await;
    assert_eq!(status, StatusCode::OK);
    r.now.fetch_add(901, Ordering::SeqCst);
    let (status, _) = get_json(&r.app, "/v1/me", Some(access)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_access_token_acts_as_the_person_on_work_routes() {
    let r = rig().await;
    let (_, body) = signed_in(&r).await;
    let access = body["access_token"].as_str().unwrap();
    let (status, _) = get_json(&r.app, "/v1/work/items", Some(access)).await;
    assert_eq!(status, StatusCode::OK);
    // Person-only, as a person token is: no claiming work.
    let (status, _) = call(&r.app, "/v1/work/next", Some(access), json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn github_signs_in_with_the_primary_verified_email() {
    let r = rig().await;
    for (emails, outcome) in [
        (
            json!([{ "email": "x@elsewhere.example", "primary": false, "verified": true },
                   { "email": "ana@other.example", "primary": true, "verified": true }]),
            "",
        ),
        (
            json!([{ "email": "ana@example.com", "primary": true, "verified": false }]),
            "unverified",
        ),
        (
            json!([{ "email": "ana@example.com", "primary": false, "verified": true }]),
            "unverified",
        ),
    ] {
        *r.idp.emails.lock().unwrap() = emails;
        let login = start(&r, "gh", "/").await;
        assert_eq!(
            login.authorize,
            format!("{}/login/oauth/authorize", r.idp.issuer)
        );
        assert_eq!(login.q("scope"), "user:email");
        assert!(!login.query.contains_key("nonce"));
        approve(&r, &login, "gh-code", json!({}));
        let res = callback(&r, "gh", "gh-code", login.q("state"), Some(&login.binding)).await;
        assert_eq!(error_of(&res), outcome);
        if outcome.is_empty() {
            let (_, body, _) = refresh(&r, &set_cookie(&res, "kbl_refresh").unwrap()).await;
            assert_eq!(body["person"], "ana");
        }
    }
}

#[tokio::test]
async fn an_agent_gets_an_id_token_for_its_own_principal() {
    let r = rig().await;
    let (status, body) = call(&r.app, "/v1/auth/agent-token", Some("tok-w1"), Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    let parts = Parts::of(body["id_token"].as_str().unwrap()).unwrap();
    assert_eq!(parts.claims["sub"], "agent:default/w1");
    assert_eq!(parts.claims["aud"], "kbl-agents");
    assert_eq!(body["expires_in"], 300);
    let (status, _) = call(&r.app, "/v1/auth/agent-token", Some("tok-gab"), Value::Null).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(&r.app, "/v1/auth/agent-token", None, Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn without_a_sign_in_file_the_routes_are_not_there() {
    let app = app().await;
    for path in [
        "/v1/auth/providers",
        "/.well-known/jwks.json",
        "/v1/auth/login/fake",
    ] {
        let (status, _) = get_json(&app, path, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    for path in [
        "/v1/auth/app/token",
        "/v1/auth/app/refresh",
        "/v1/auth/app/logout",
    ] {
        let body = json!({ "code": "c", "verifier": "v", "refresh_token": "r" });
        let (status, _) = call(&app, path, None, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}

const LOOPBACK: &str = "http://127.0.0.1:53111/kbl/callback";
const VERIFIER: &str = "app-verifier-0123456789-0123456789-0123456789";
const APP_STATE: &str = "app-state-0123456789";

/// Starts an app's login with `redirect` and the challenge of `VERIFIER`.
async fn start_app(r: &Rig, redirect: &str) -> Login {
    let challenge = crate::auth::challenge_of(VERIFIER);
    let res = raw(
        &r.app,
        Request::get(format!(
            "/v1/auth/login/fake?app={redirect}&challenge={challenge}&state={APP_STATE}"
        )),
    )
    .await;
    assert_eq!(res.status(), StatusCode::FOUND);
    let to = Url::parse(&location(&res)).unwrap();
    Login {
        query: to.query_pairs().into_owned().collect(),
        authorize: format!("{}{}", to.origin().ascii_serialization(), to.path()),
        binding: set_cookie(&res, "kbl_login").unwrap(),
    }
}

/// An app's login through `fake` with `claims`: the callback's answer.
async fn app_sign_in(r: &Rig, redirect: &str, code: &str, claims: Value) -> AxResponse {
    let login = start_app(r, redirect).await;
    approve(r, &login, code, claims);
    callback(r, "fake", code, login.q("state"), Some(&login.binding)).await
}

/// The query of the redirect an app login ended at, after checking its base.
fn at_app(res: &AxResponse, redirect: &str) -> HashMap<String, String> {
    let to = location(res);
    let (base, query) = to.split_once('?').unwrap();
    assert_eq!(base, redirect);
    Url::parse(&format!("http://x/?{query}"))
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

async fn trade(r: &Rig, code: &str, verifier: &str) -> (StatusCode, Value) {
    call(
        &r.app,
        "/v1/auth/app/token",
        None,
        json!({ "code": code, "verifier": verifier }),
    )
    .await
}

#[tokio::test]
async fn an_app_login_ends_at_the_app_with_a_code_only_its_verifier_trades() {
    let r = rig().await;
    let res = app_sign_in(&r, LOOPBACK, "code-1", json!({})).await;
    let back = at_app(&res, LOOPBACK);
    assert_eq!(back["state"], APP_STATE);
    assert!(
        set_cookie(&res, "kbl_refresh").is_none(),
        "an app login sets no refresh cookie"
    );
    assert_eq!(set_cookie(&res, "kbl_login").as_deref(), Some("kbl_login="));
    assert_eq!(r.sign_in.codes_held(), 1);

    // A wrong verifier spends the code: the right one cannot follow it.
    let other = "another-verifier-0123456789-0123456789-0123";
    let (status, body) = trade(&r, &back["code"], other).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["why"], "code");
    let (status, _) = trade(&r, &back["code"], VERIFIER).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.sign_in.codes_held(), 0);

    let res = app_sign_in(&r, LOOPBACK, "code-2", json!({})).await;
    let back = at_app(&res, LOOPBACK);
    let (status, body) = trade(&r, &back["code"], VERIFIER).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["person"], "gab");
    assert_eq!(
        body["gateway"],
        json!({"url": "wss://kbl.test/ws", "room": "kbl"})
    );
    let access = body["access_token"].as_str().unwrap();
    let (status, me) = get_json(&r.app, "/v1/me", Some(access)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["person"], "gab");
    // Once only.
    let (status, _) = trade(&r, &back["code"], VERIFIER).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // The refresh token rotates in the body, with the cookie's rules.
    let first = body["refresh_token"].as_str().unwrap().to_owned();
    let (status, body) = call(
        &r.app,
        "/v1/auth/app/refresh",
        None,
        json!({ "refresh_token": first }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let next = body["refresh_token"].as_str().unwrap().to_owned();
    assert_ne!(next, first);
    r.now.fetch_add(6, Ordering::SeqCst);
    let (status, body) = call(
        &r.app,
        "/v1/auth/app/refresh",
        None,
        json!({ "refresh_token": first }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["why"], "signed_out");
    let (status, _) = call(
        &r.app,
        "/v1/auth/app/refresh",
        None,
        json!({ "refresh_token": next }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "reuse ended the session");
}

#[tokio::test]
async fn an_app_code_lasts_sixty_seconds() {
    let r = rig().await;
    let res = app_sign_in(&r, "kbl://signed-in", "code-1", json!({})).await;
    let back = at_app(&res, "kbl://signed-in");
    r.now.fetch_add(60, Ordering::SeqCst);
    let (status, _) = trade(&r, &back["code"], VERIFIER).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn app_logout_ends_the_session_of_the_token_in_the_body() {
    let r = rig().await;
    let res = app_sign_in(&r, LOOPBACK, "code-1", json!({})).await;
    let back = at_app(&res, LOOPBACK);
    let (_, body) = trade(&r, &back["code"], VERIFIER).await;
    let access = body["access_token"].as_str().unwrap().to_owned();
    let refresh = body["refresh_token"].as_str().unwrap().to_owned();
    // The cookie routes do not take it from a cookie for the app.
    let res = raw(
        &r.app,
        Request::post("/v1/auth/app/logout")
            .header(header::COOKIE, format!("kbl_refresh={refresh}")),
    )
    .await;
    assert!(res.status().is_client_error());
    let (status, _) = get_json(&r.app, "/v1/me", Some(&access)).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = call(
        &r.app,
        "/v1/auth/app/logout",
        None,
        json!({ "refresh_token": refresh }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["signed_out"], true);
    let (status, _) = get_json(&r.app, "/v1/me", Some(&access)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn an_app_login_with_a_bad_redirect_or_parts_missing_goes_nowhere() {
    let r = rig().await;
    let c = crate::auth::challenge_of(VERIFIER);
    for query in [
        format!("app=https://evil.example/kbl/callback&challenge={c}&state={APP_STATE}"),
        format!("app=http://localhost:5000/kbl/callback&challenge={c}&state={APP_STATE}"),
        format!("app=http://127.0.0.1:5000/kbl/callback/x&challenge={c}&state={APP_STATE}"),
        format!(
            "app=http://127.0.0.1:5000@evil.example/kbl/callback&challenge={c}&state={APP_STATE}"
        ),
        format!("app=http://127.0.0.1:99999/kbl/callback&challenge={c}&state={APP_STATE}"),
        format!("app=http://127.0.0.1:/kbl/callback&challenge={c}&state={APP_STATE}"),
        format!("app=kbl://signed-in.evil&challenge={c}&state={APP_STATE}"),
        format!("app=kbl://signed-in&challenge=short&state={APP_STATE}"),
        format!("app=kbl://signed-in&challenge={c}&state=short"),
        format!("app=kbl://signed-in&challenge={c}&state=has%20space%200123456789"),
        format!("app=kbl://signed-in&challenge={c}"),
        format!("challenge={c}&state={APP_STATE}"),
    ] {
        let res = raw(&r.app, Request::get(format!("/v1/auth/login/fake?{query}"))).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{query}");
        assert!(res.headers().get(header::LOCATION).is_none(), "{query}");
        assert!(set_cookie(&res, "kbl_login").is_none(), "{query}");
    }
}

#[tokio::test]
async fn an_app_login_that_fails_tells_the_app_and_grants_nothing() {
    let r = rig().await;
    let res = app_sign_in(
        &r,
        LOOPBACK,
        "code-1",
        json!({ "email": "stranger@example.com" }),
    )
    .await;
    let back = at_app(&res, LOOPBACK);
    assert_eq!(back["error"], "unknown_person");
    assert_eq!(back["state"], APP_STATE);
    assert!(!back.contains_key("code"));
    assert_eq!(r.sign_in.codes_held(), 0);

    let login = start_app(&r, "kbl://signed-in").await;
    let res = raw(
        &r.app,
        Request::get(format!(
            "/v1/auth/callback/fake?error=access_denied&state={}",
            login.q("state")
        ))
        .header(header::COOKIE, &login.binding),
    )
    .await;
    let back = at_app(&res, "kbl://signed-in");
    assert_eq!(back["error"], "cancelled");

    // An unknown provider is refused before the IdP, and still told to the app.
    let c = crate::auth::challenge_of(VERIFIER);
    let res = raw(
        &r.app,
        Request::get(format!(
            "/v1/auth/login/nope?app={LOOPBACK}&challenge={c}&state={APP_STATE}"
        )),
    )
    .await;
    assert_eq!(at_app(&res, LOOPBACK)["error"], "provider");
}

#[tokio::test]
async fn a_person_taken_out_of_the_token_file_before_the_trade_gets_no_tokens() {
    let r = rig().await;
    let res = app_sign_in(&r, LOOPBACK, "code-1", json!({})).await;
    let back = at_app(&res, LOOPBACK);
    let without = r#"{"people":{"tok-ana":"ana"},"emails":{"ana":"ana@example.com"}}"#;
    let teams = Teams::new(vec![team("default", Quiet::default(), without, 64).await])
        .unwrap()
        .with_sign_in(r.sign_in.clone());
    let app = router(Arc::new(teams));
    let (status, _) = call(
        &app,
        "/v1/auth/app/token",
        None,
        json!({ "code": back["code"], "verifier": VERIFIER }),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
