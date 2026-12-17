use std::path::Path;

use serde_json::json;

use super::jwt::{Keys, Parts};
use super::*;

/// RFC 7515 A.2: an RS256 JWS and its public key.
const RFC_RS256: &str = "eyJhbGciOiJSUzI1NiJ9.eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFtcGxlLmNvbS9pc19yb290Ijp0cnVlfQ.cC4hiUPoj9Eetdgtv3hF80EGrhuB__dzERat0XF9g2VtQgr9PJbu3XOiZj5RZmh7AAuHIm4Bh-0Qc_lF5YKt_O8W2Fp5jujGbds9uJdbF9CUAr7t1dnZcAcQjbKBYNX4BAynRFdiuB--f_nZLgrnbyTyWzO75vRK5h6xBArLIARNPvkSjtQBMHlb1L07Qe7K0GarZRmB_eSN9383LcOLn6_dO--xi12jzDwusC-eOkHWEsqtFZESc6BfI7noOPqvhJ1phCnvWh6IeYI2w9QOYEUipUTI8np6LbgGY9Fs98rqVt5AXLIhWkWywlVmtVrBp0igcN_IoypGlUPQGe77Rw";
const RFC_N: &str = "ofgWCuLjybRlzo0tZWJjNiuSfb4p4fAkd_wWJcyQoTbji9k0l8W26mPddxHmfHQp-Vaw-4qPCJrcS2mJPMEzP1Pt0Bm4d4QlL-yRT-SFd2lZS-pCgNMsD1W_YpRPEwOWvG6b32690r2jZ47soMZo9wGzjb_7OMg0LOL-bSf63kpaSHSXndS5z5rexMdbBYUsLA9e-KXBdQOS-UTo7WTBEMa2R2CapHg665xsmtdVMTBQY4uDZlxvb3qCo5ZwKh9kG4LT6_I5IhlJH7aGhyxXFvUK-DWNmoudF8NAco9_h9iaGNj8q2ethFkMLs91kzk2PAcDTW9gb54h4FRWyuXpoQ";

#[test]
fn rs256_tokens_verify_against_the_idps_rsa_key() {
    let jwks = json!({ "keys": [{ "kty": "RSA", "n": RFC_N, "e": "AQAB" }] });
    let parts = Parts::of(RFC_RS256).unwrap();
    assert!(parts.signed_by(&jwks));
    // The same key listed for encryption, or for another algorithm, is not taken.
    let enc = json!({ "keys": [{ "kty": "RSA", "n": RFC_N, "e": "AQAB", "use": "enc" }] });
    assert!(!parts.signed_by(&enc));
    let other = json!({ "keys": [{ "kty": "RSA", "n": RFC_N, "e": "AQAB", "alg": "RS512" }] });
    assert!(!parts.signed_by(&other));
    let (input, _) = RFC_RS256.rsplit_once('.').unwrap();
    assert!(
        !Parts::of(&format!("{input}.AAAA"))
            .unwrap()
            .signed_by(&jwks)
    );
}

#[test]
fn the_trackers_keys_sign_rotate_and_refuse_other_algorithms() {
    let old = Keys::generate_pem().unwrap();
    let new = Keys::generate_pem().unwrap();
    let before = Keys::from_pems(&old, &[]).unwrap();
    let token = before.sign(&json!({ "sub": "person:gab" }));
    let after = Keys::from_pems(&new, std::slice::from_ref(&old)).unwrap();
    assert_eq!(after.verify(&token).unwrap()["sub"], "person:gab");
    assert_eq!(after.jwks()["keys"].as_array().unwrap().len(), 2);
    assert!(Parts::of(&token).unwrap().signed_by(&after.jwks()));
    // The kid is the key's thumbprint: the same after a restart.
    let again = Keys::from_pems(&old, &[]).unwrap();
    assert_eq!(
        again.jwks()["keys"][0]["kid"],
        before.jwks()["keys"][0]["kid"]
    );
    // Dropped from the previous keys, the old key's tokens fail.
    assert!(Keys::from_pems(&new, &[]).unwrap().verify(&token).is_none());
    // `alg: none` and HMAC are never taken, whatever the kid.
    let kid = before.jwks()["keys"][0]["kid"].as_str().unwrap().to_owned();
    let (_, rest) = token.split_once('.').unwrap();
    let (payload, _) = rest.split_once('.').unwrap();
    for alg in ["none", "HS256"] {
        let header = jwt::b64(json!({ "alg": alg, "kid": kid }).to_string().as_bytes());
        assert!(before.verify(&format!("{header}.{payload}.")).is_none());
    }
}

fn settings(file: serde_json::Value) -> anyhow::Result<Settings> {
    let pem = Keys::generate_pem().unwrap();
    Settings::parse(&file.to_string(), &|p: &Path| {
        Ok(if p.ends_with("key.pem") {
            pem.clone()
        } else {
            "secret".into()
        })
    })
}

fn base() -> serde_json::Value {
    json!({
        "public_url": "https://kbl.example.com",
        "signing_key_file": "key.pem",
        "gateway": { "url": "wss://kbl.example.com/ws", "room": "kbl", "client_id": "kbl" },
        "providers": [{ "name": "entra", "kind": "oidc",
            "issuer": "https://login.microsoftonline.com/t/v2.0",
            "client_id": "c", "client_secret_file": "s" }]
    })
}

#[test]
fn the_sign_in_file_is_checked() {
    let ok = settings(base()).unwrap();
    assert_eq!(ok.issuer, "https://kbl.example.com");
    assert!(ok.secure());
    assert_eq!(
        ok.providers[0].verified_claim.as_deref(),
        Some("email_verified")
    );
    for (path, value, why) in [
        ("/public_url", json!("http://kbl.example.com"), "https"),
        (
            "/public_url",
            json!("https://kbl.example.com/app"),
            "origin",
        ),
        ("/gateway/client_id", json!("kbl-tracker"), "kbl-tracker"),
        ("/agent_audience", json!("kbl"), "an audience per use"),
        ("/access_ttl_secs", json!(86_400), "access_ttl_secs"),
        (
            "/providers/0/email_verified_claim",
            json!(null),
            "allowed_domains",
        ),
        (
            "/providers/0/issuer",
            json!("http://login.example.com"),
            "https",
        ),
        ("/providers/0/name", json!("Entra ID"), "name"),
        ("/providers/0/scopes", json!(["email"]), "openid"),
    ] {
        let mut file = base();
        let (parent, key) = path.rsplit_once('/').unwrap();
        file.pointer_mut(parent).unwrap()[key] = value;
        let err = settings(file)
            .err()
            .map(|e| format!("{e:#}"))
            .unwrap_or_default();
        assert!(err.contains(why), "{path}: {err}");
    }
    // Loopback may be plain HTTP: the quick start.
    let mut local = base();
    local["public_url"] = json!("http://127.0.0.1:8081");
    assert!(!settings(local).unwrap().secure());
    // An unverified email is accepted only from listed domains.
    let mut domains = base();
    domains["providers"][0]["email_verified_claim"] = json!(null);
    domains["providers"][0]["allowed_domains"] = json!(["Example.com"]);
    let s = settings(domains).unwrap();
    assert_eq!(s.providers[0].verified_claim, None);
    assert_eq!(s.providers[0].allowed_domains, ["example.com"]);
}

#[test]
fn sessions_are_capped_per_person() {
    let sign_in = SignIn::new(settings(base()).unwrap()).unwrap();
    let gab = Key::new("gab").unwrap();
    for _ in 0..MAX_PER_PERSON + 3 {
        sign_in.open(gab.clone(), "gab@example.com".into()).unwrap();
    }
    sign_in
        .open(Key::new("ana").unwrap(), "ana@example.com".into())
        .unwrap();
    assert_eq!(sign_in.sessions.lock().unwrap().len(), MAX_PER_PERSON + 1);
}

#[test]
fn a_sealed_login_opens_only_unchanged_and_under_a_known_key() {
    let old = Keys::generate_pem().unwrap();
    let new = Keys::generate_pem().unwrap();
    let before = login::Sealer::new(&Keys::from_pems(&old, &[]).unwrap());
    let login = login::Login {
        provider: "entra".into(),
        state: "st".into(),
        nonce: "no".into(),
        verifier: "ve".into(),
        return_to: "/items".into(),
        until: 42,
        app: None,
    };
    let sealed = before.seal(&login).unwrap();
    assert!(!sealed.contains("items") && !sealed.contains("entra"));
    assert_eq!(before.open(&sealed).unwrap().verifier, "ve");
    // A fresh nonce each time.
    assert_ne!(before.seal(&login).unwrap(), sealed);
    // Any changed byte fails.
    let mut raw =
        base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, &sealed).unwrap();
    let last = raw.len() - 1;
    raw[last] ^= 1;
    assert!(before.open(&jwt::b64(&raw)).is_none());
    assert!(before.open("").is_none() && before.open("!!").is_none());
    // After a rotation it still opens while the old key is a previous one.
    let after = login::Sealer::new(&Keys::from_pems(&new, std::slice::from_ref(&old)).unwrap());
    assert_eq!(after.open(&sealed).unwrap().state, "st");
    let dropped = login::Sealer::new(&Keys::from_pems(&new, &[]).unwrap());
    assert!(dropped.open(&sealed).is_none());
}

#[tokio::test]
async fn a_failed_discovery_is_remembered_for_a_while() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    let app = axum::Router::new().route(
        "/.well-known/openid-configuration",
        axum::routing::get(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            async { axum::http::StatusCode::SERVICE_UNAVAILABLE }
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut file = base();
    file["providers"][0]["issuer"] = json!(issuer);
    let p = Provider::new(settings(file).unwrap().providers.remove(0));
    let start = |now| p.authorize_url(now, "https://kbl.example.com/cb", "s", "n", "c");
    let (a, b) = tokio::join!(start(1000), start(1000));
    assert_eq!((a.unwrap_err(), b.unwrap_err()), (Fail::Idp, Fail::Idp));
    assert_eq!(
        start(1000 + provider::FAILED_SECS - 1).await,
        Err(Fail::Idp)
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(start(1000 + provider::FAILED_SECS).await, Err(Fail::Idp));
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[test]
fn the_used_set_is_capped_and_never_refuses_a_fresh_state() {
    let sign_in = SignIn::new(settings(base()).unwrap()).unwrap();
    let until = sign_in.now() + PENDING_SECS;
    for i in 0..MAX_USED + 10 {
        let at = until + u64::try_from(i).unwrap();
        sign_in.claim(&format!("s{i}"), at).unwrap();
    }
    assert_eq!(sign_in.held(), MAX_USED);
    // The ones closest to expiry went; the newest are still refused.
    sign_in.claim("s0", until).unwrap();
    let last = format!("s{}", MAX_USED + 9);
    assert_eq!(sign_in.claim(&last, until), Err(Fail::State));
    assert_eq!(sign_in.held(), MAX_USED);
}

#[test]
fn app_redirects_are_the_phone_scheme_or_a_loopback_listener() {
    for ok in [
        "kbl://signed-in",
        "http://127.0.0.1:1/kbl/callback",
        "http://127.0.0.1:65535/kbl/callback",
    ] {
        assert!(super::allowed_redirect(ok), "{ok}");
    }
    for bad in [
        "kbl://signed-in/",
        "kbl://other",
        "http://127.0.0.1:65536/kbl/callback",
        "http://127.0.0.1:0/kbl/callback",
        "http://127.0.0.1:080/kbl/callback",
        "http://127.0.0.1:+80/kbl/callback",
        "http://127.0.0.1/kbl/callback",
        "https://127.0.0.1:80/kbl/callback",
        "http://[::1]:80/kbl/callback",
        "http://127.0.0.1:80/kbl/callback?x=1",
        "http://127.0.0.1:80/kbl/callback#x",
        "http://127.0.0.1.evil.example:80/kbl/callback",
    ] {
        assert!(!super::allowed_redirect(bad), "{bad}");
    }
}
