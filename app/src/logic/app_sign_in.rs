//! Sign-on from the desktop and phone apps through the system browser
//! (docs/design/native-sign-in.md): the PKCE verifier and state the app draws, the login address
//! it opens, the one request the desktop's loopback listener takes or the `kbl://signed-in` link a
//! phone is handed, the `kbl://open` link that gives a phone its board, and the tracker's answer
//! to a trade. Pure: the listener, the browser, the links and the keychain are in
//! `native_sign_in.rs` and `phone.rs`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::signin::{Signed, encode_component, parse_signed, sign_in_error};

/// The path the loopback listener answers, as the tracker allows it.
pub const CALLBACK_PATH: &str = "/kbl/callback";
/// The redirect a phone asks for: the app's own URL scheme, the one other redirect the tracker
/// allows.
pub const PHONE_REDIRECT: &str = "kbl://signed-in";
/// The start of a link that opens a board in the phone app; a view link's query follows it.
pub const OPEN_LINK: &str = "kbl://open";
/// The longest `kbl://open` link the app reads. A view link is a few hundred characters.
const OPEN_MAX: usize = 4096;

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
    read_answer(query, state)
}

/// Reads a link the phone app is handed: `kbl://signed-in?code=…&state=…`, or `?error=`. Any other
/// link, or another state, is not this sign-in's.
pub fn read_phone_callback(url: &str, state: &str) -> Callback {
    match link_query(url, PHONE_REDIRECT) {
        Some(query) => read_answer(query, state),
        None => Callback::NotOurs,
    }
}

/// The tracker's code or error, when the query carries this sign-on's state.
fn read_answer(query: &str, state: &str) -> Callback {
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

/// The query of `url` when it is `base`, optionally a slash, then `?` and the query; without its
/// fragment.
fn link_query<'a>(url: &'a str, base: &str) -> Option<&'a str> {
    let rest = url.strip_prefix(base)?;
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let query = rest.strip_prefix('?')?;
    Some(query.split('#').next().unwrap_or(query))
}

/// A board the phone app was asked to open, as the person is shown it before it opens.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenLink {
    /// The view link's query, as `KBL_LINK` carries it on desktop.
    pub query: String,
    /// The tracker's host, when the link names one.
    pub tracker: Option<String>,
    /// The gateway's host, when the link names one; else the default gateway.
    pub gateway: Option<String>,
    pub room: Option<String>,
}

/// Reads `kbl://open?gateway=…&room=…&token=…&tracker=…`. A link that names neither a tracker nor
/// a room opens nothing, and neither does one too long to be a view link.
pub fn read_open_link(url: &str) -> Option<OpenLink> {
    if url.len() > OPEN_MAX {
        return None;
    }
    let query = link_query(url, OPEN_LINK)?;
    let q = super::views::parse_query(query);
    let get = |k: &str| {
        q.iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty())
    };
    let tracker = get("tracker").and_then(|t| host_of(&t));
    let room = get("room");
    if tracker.is_none() && room.is_none() {
        return None;
    }
    Some(OpenLink {
        query: query.to_string(),
        tracker,
        gateway: get("gateway").and_then(|g| host_of(&g)),
        room,
    })
}

/// The host of `scheme://host[:port]/…`, without any user name: what a person can check.
fn host_of(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    (!host.is_empty()).then(|| host.to_string())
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
    fn a_phone_takes_only_its_own_signed_in_link() {
        let s = pkce().state;
        assert_eq!(
            read_phone_callback(&format!("kbl://signed-in?code=abc&state={s}"), &s),
            Callback::Code("abc".into())
        );
        assert_eq!(
            read_phone_callback(&format!("kbl://signed-in/?code=abc&state={s}#x"), &s),
            Callback::Code("abc".into())
        );
        assert_eq!(
            read_phone_callback(&format!("kbl://signed-in?error=domain&state={s}"), &s),
            Callback::Failed(sign_in_error("domain"))
        );
        // Another state, another link, a look-alike host, or no state: not this sign-in's.
        for url in [
            "kbl://signed-in?code=abc&state=other".to_string(),
            format!("kbl://open?code=abc&state={s}"),
            format!("kbl://signed-in.example?code=abc&state={s}"),
            format!("https://signed-in?code=abc&state={s}"),
            "kbl://signed-in?code=abc".to_string(),
        ] {
            assert_eq!(read_phone_callback(&url, &s), Callback::NotOurs, "{url}");
        }
    }

    #[test]
    fn an_open_link_names_the_board_it_opens() {
        let o = read_open_link(
            "kbl://open?gateway=wss%3A%2F%2Fgw.example%2Fv1&room=team&token=t&tracker=https%3A%2F%2Fana%40kbl.example%3A8443",
        )
        .unwrap();
        assert_eq!(o.tracker.as_deref(), Some("kbl.example:8443"));
        assert_eq!(o.gateway.as_deref(), Some("gw.example"));
        assert_eq!(o.room.as_deref(), Some("team"));
        assert!(o.query.starts_with("gateway=") && o.query.ends_with("8443"));
        let t = read_open_link("kbl://open/?tracker=https%3A%2F%2Fkbl.example").unwrap();
        assert_eq!((t.tracker.as_deref(), t.room), (Some("kbl.example"), None));
        // Nothing to open, another link, or far too long.
        assert_eq!(read_open_link("kbl://open?theme=light"), None);
        assert_eq!(read_open_link("kbl://open"), None);
        assert_eq!(read_open_link("kbl://signed-in?room=team"), None);
        assert_eq!(
            read_open_link(&format!("kbl://open?room={}", "r".repeat(5000))),
            None
        );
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
