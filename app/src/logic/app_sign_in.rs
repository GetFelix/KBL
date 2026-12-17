//! Sign-on from the desktop app through the system browser (docs/design/native-sign-in.md):
//! the PKCE verifier and state the app draws, the login address it opens, the one request its
//! loopback listener takes, and the tracker's answer to a trade. Pure: the listener, the browser
//! and the keychain are in `native_sign_in.rs`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::signin::{Signed, encode_component, parse_signed, sign_in_error};

/// The path the loopback listener answers, as the tracker allows it.
pub const CALLBACK_PATH: &str = "/kbl/callback";

/// One sign-on's secrets: the verifier never leaves the app; the challenge and state go to the
/// tracker and come back.
#[derive(Clone, Debug, PartialEq)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

impl Pkce {
    /// From 32 random bytes for the verifier (43 characters) and 24 for the state (32).
    pub fn from_bytes(verifier: &[u8; 32], state: &[u8; 24]) -> Self {
        let verifier = URL_SAFE_NO_PAD.encode(verifier);
        Pkce {
            challenge: Self::challenge_of(&verifier),
            verifier,
            state: URL_SAFE_NO_PAD.encode(state),
        }
    }

    /// RFC 7636's S256: the verifier's SHA-256, base64url without padding.
    pub fn challenge_of(verifier: &str) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
    }
}

/// The redirect the tracker sends the browser to: this machine, the listener's port.
pub fn loopback_redirect(port: u16) -> String {
    format!("http://127.0.0.1:{port}{CALLBACK_PATH}")
}

/// The address the system browser opens to start the sign-on.
pub fn login_address(base: &str, provider: &str, redirect: &str, p: &Pkce) -> String {
    format!(
        "{}/v1/auth/login/{}?app={}&challenge={}&state={}",
        base.trim_end_matches('/'),
        encode_component(provider),
        encode_component(redirect),
        p.challenge,
        p.state
    )
}

/// What one request to the listener is.
#[derive(Clone, Debug, PartialEq)]
pub enum Callback {
    /// The tracker's one-time code, with the state the app drew.
    Code(String),
    /// The sign-in failed or was cancelled, with the state the app drew: what to tell the person.
    Failed(&'static str),
    /// Anything else: another path, a method other than GET, or a state the app did not draw
    /// (a page trying to sign the app in as someone else). The listener refuses it and waits on.
    NotOurs,
}

/// Reads the request line of one request to the listener, `GET /kbl/callback?... HTTP/1.1`.
pub fn read_callback(head: &str, state: &str) -> Callback {
    let line = head.lines().next().unwrap_or_default();
    let mut parts = line.split(' ');
    let (Some("GET"), Some(target)) = (parts.next(), parts.next()) else {
        return Callback::NotOurs;
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path != CALLBACK_PATH {
        return Callback::NotOurs;
    }
    let q = super::views::parse_query(query);
    let get = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    if get("state") != Some(state) {
        return Callback::NotOurs;
    }
    match (get("code"), get("error")) {
        (Some(code), None) if !code.is_empty() => Callback::Code(code.to_string()),
        (None, Some(e)) => Callback::Failed(sign_in_error(e)),
        _ => Callback::NotOurs,
    }
}

/// The page the browser shows after the listener's one request.
pub fn callback_page(c: &Callback) -> (u16, String) {
    let (status, title, said) = match c {
        Callback::Code(_) => (
            200,
            "Signed in",
            "You are signed in to KBL. You can close this tab and go back to the app.",
        ),
        Callback::Failed(why) => (200, "Not signed in", *why),
        Callback::NotOurs => (
            404,
            "Not found",
            "This address is not part of a KBL sign-in.",
        ),
    };
    let body = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>{title}</title>\
         <body style=\"font:16px system-ui;margin:3em;color:#e6e8f2;background:#151729\">\
         <h1 style=\"font-size:1.4em\">{title}</h1><p>{said}</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status} {}\r\ncontent-type: text/html; charset=utf-8\r\n\
         content-security-policy: default-src 'none'; style-src 'unsafe-inline'\r\n\
         cache-control: no-store\r\nreferrer-policy: no-referrer\r\nconnection: close\r\n\
         content-length: {}\r\n\r\n{body}",
        if status == 200 { "OK" } else { "Not Found" },
        body.len()
    );
    (status, response)
}

/// The tracker's answer to `/v1/auth/app/token` or `/refresh`: the session and the next refresh
/// token, or None when it is not one.
pub fn parse_app_signed(body: &Value) -> Option<(Signed, String)> {
    let refresh = body
        .get("refresh_token")?
        .as_str()
        .filter(|t| !t.is_empty())?;
    Some((parse_signed(body)?, refresh.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pkce() -> Pkce {
        Pkce::from_bytes(&[7; 32], &[9; 24])
    }

    #[test]
    fn the_challenge_is_the_s256_of_the_verifier() {
        // The same verifier through Python's hashlib and base64.urlsafe_b64encode.
        let verifier = "dBjftJeZ4CVP-mJ92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
            "ngF5GsXcbwljx6u133FFr3Xht9xooA_DuaX_3QwODtc"
        );
        let p = pkce();
        assert_eq!(p.verifier.len(), 43);
        assert_eq!(p.challenge.len(), 43);
        assert_eq!(p.state.len(), 32);
        assert_eq!(
            p.challenge,
            URL_SAFE_NO_PAD.encode(Sha256::digest(p.verifier.as_bytes()))
        );
    }

    #[test]
    fn the_login_address_names_the_loopback_redirect() {
        let p = pkce();
        let a = login_address(
            "https://kbl.example/",
            "google",
            &loopback_redirect(5123),
            &p,
        );
        assert_eq!(
            a,
            format!(
                "https://kbl.example/v1/auth/login/google?app=http%3A%2F%2F127.0.0.1%3A5123%2Fkbl%2Fcallback&challenge={}&state={}",
                p.challenge, p.state
            )
        );
    }

    #[test]
    fn the_listener_takes_only_its_own_callback() {
        let s = pkce().state;
        let head = |t: &str| format!("GET {t} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert_eq!(
            read_callback(&head(&format!("/kbl/callback?code=abc&state={s}")), &s),
            Callback::Code("abc".into())
        );
        assert_eq!(
            read_callback(&head(&format!("/kbl/callback?error=domain&state={s}")), &s),
            Callback::Failed(sign_in_error("domain"))
        );
        // Someone else's state, another path, no state, or a POST: refused, and the wait goes on.
        assert_eq!(
            read_callback(&head("/kbl/callback?code=abc&state=other"), &s),
            Callback::NotOurs
        );
        assert_eq!(
            read_callback(&head(&format!("/favicon.ico?state={s}")), &s),
            Callback::NotOurs
        );
        assert_eq!(
            read_callback(&head("/kbl/callback?code=abc"), &s),
            Callback::NotOurs
        );
        assert_eq!(
            read_callback(
                &format!("POST /kbl/callback?code=abc&state={s} HTTP/1.1"),
                &s
            ),
            Callback::NotOurs
        );
        assert_eq!(read_callback("", &s), Callback::NotOurs);
    }

    #[test]
    fn the_browser_page_says_how_it_ended() {
        let (status, r) = callback_page(&Callback::Code("abc".into()));
        assert_eq!(status, 200);
        assert!(r.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(r.contains("close this tab"));
        assert!(!r.contains("abc"));
        assert!(r.contains("content-security-policy: default-src 'none'"));
        let (status, r) = callback_page(&Callback::NotOurs);
        assert_eq!(status, 404);
        let len: usize = r
            .lines()
            .find_map(|l| l.strip_prefix("content-length: "))
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(r.split_once("\r\n\r\n").unwrap().1.len(), len);
    }

    #[test]
    fn a_trade_answers_a_session_and_the_next_refresh_token() {
        let (s, r) = parse_app_signed(&json!({
            "person": "ana", "email": "ana@example.com", "access_token": "a",
            "expires_in": 900, "refresh_token": "r1"
        }))
        .unwrap();
        assert_eq!(s.person, "ana");
        assert_eq!(r, "r1");
        assert!(
            parse_app_signed(&json!({"person": "ana", "access_token": "a", "expires_in": 900}))
                .is_none()
        );
        assert!(
            parse_app_signed(&json!({"person": "ana", "access_token": "a", "expires_in": 900, "refresh_token": ""}))
                .is_none()
        );
    }
}
