//! The desktop and phone apps' side of sign-on (docs/design/native-sign-in.md): where the
//! browser comes back to (a loopback listener on desktop, the `kbl://signed-in` link on a phone),
//! the system browser, and the refresh token in the system's keychain. What it reads and writes is
//! in `logic/app_sign_in.rs`; what only phones do is in `phone.rs`.

use futures_channel::oneshot;
use futures_util::future::{Either, select};
#[cfg(feature = "desktop")]
use tokio::io::{AsyncReadExt, AsyncWriteExt};
#[cfg(feature = "desktop")]
use tokio::net::TcpListener;

use crate::logic::app_sign_in::Pkce;
#[cfg(feature = "desktop")]
use crate::logic::app_sign_in::{Callback, callback_page, loopback_redirect};

/// How long the app waits for the browser to come back: as long as a person may take at their
/// identity provider, and no longer than the tracker's login cookie lives.
const WAIT_MS: u64 = 10 * 60_000;
/// The most of one request the listener reads: a request line and its headers.
#[cfg(feature = "desktop")]
const HEAD_MAX: usize = 8 * 1024;
/// How often a phone looks for the link the browser hands back.
#[cfg(not(feature = "desktop"))]
const LINK_POLL_MS: u64 = 300;
/// The keychain's service name; the account is the tracker's address, so two trackers keep two
/// sessions.
const SERVICE: &str = "KBL sign-in";

/// A fresh verifier and state from the system's random source.
pub fn draw() -> Result<Pkce, String> {
    let mut v = [0u8; 32];
    let mut s = [0u8; 24];
    getrandom::fill(&mut v)
        .and_then(|()| getrandom::fill(&mut s))
        .map_err(|e| format!("no random numbers for the sign-in: {e}"))?;
    Ok(Pkce::from_bytes(&v, &s))
}

/// Where the browser comes back to, made ready before the browser opens.
pub struct Waiter {
    /// The redirect the tracker is asked for.
    pub redirect: String,
    #[cfg(feature = "desktop")]
    listener: TcpListener,
}

/// On desktop, a listener on this machine; on a phone, the app's own link, with any link left
/// from an earlier sign-in dropped first.
pub async fn begin() -> Result<Waiter, String> {
    #[cfg(feature = "desktop")]
    return listen()
        .await
        .map(|(listener, redirect)| Waiter { redirect, listener });
    #[cfg(not(feature = "desktop"))]
    {
        use crate::logic::app_sign_in::PHONE_REDIRECT;
        while crate::phone::take(PHONE_REDIRECT).is_some() {}
        Ok(Waiter {
            redirect: PHONE_REDIRECT.to_string(),
        })
    }
}

/// Waits for the tracker's code or error with this sign-on's state. `cancel` ends the wait early.
pub async fn wait(w: Waiter, state: String, cancel: oneshot::Receiver<()>) -> Waited {
    #[cfg(feature = "desktop")]
    return wait_loopback(w.listener, state, cancel).await;
    #[cfg(not(feature = "desktop"))]
    {
        let _ = w;
        wait_link(state, cancel).await
    }
}

/// A listener on this machine only, on a port the system picks, and the redirect that names it.
#[cfg(feature = "desktop")]
pub async fn listen() -> Result<(TcpListener, String), String> {
    let l = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| format!("cannot listen for the sign-in on this machine: {e}"))?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    Ok((l, loopback_redirect(port)))
}

/// Opens `url` in the person's own browser. On iOS this has to run on the main thread, where the
/// app's tasks run.
pub async fn open_browser(url: String) -> Result<(), String> {
    #[cfg(feature = "desktop")]
    return tokio::task::spawn_blocking(move || opener::open_browser(&url))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("cannot open your browser: {e}"));
    #[cfg(not(feature = "desktop"))]
    crate::phone::open_browser(&url)
}

/// How a wait for the browser ended.
#[derive(Debug, PartialEq)]
pub enum Waited {
    Code(String),
    Failed(&'static str),
    Cancelled,
    TimedOut,
}

/// `take` until `WAIT_MS` runs out or `cancel` fires.
async fn until_done(
    take: impl std::future::Future<Output = Waited>,
    cancel: oneshot::Receiver<()>,
) -> Waited {
    let timed = async {
        match tokio::time::timeout(std::time::Duration::from_millis(WAIT_MS), take).await {
            Ok(w) => w,
            Err(_) => Waited::TimedOut,
        }
    };
    match select(Box::pin(timed), cancel).await {
        Either::Left((w, _)) => w,
        Either::Right(_) => Waited::Cancelled,
    }
}

/// Waits for the one request that carries the tracker's code or error with this sign-on's state,
/// answering every other request with a 404 and waiting on.
#[cfg(feature = "desktop")]
pub async fn wait_loopback(l: TcpListener, state: String, cancel: oneshot::Receiver<()>) -> Waited {
    let take = async move {
        loop {
            let Ok((mut conn, _)) = l.accept().await else {
                continue;
            };
            let head = read_head(&mut conn).await;
            let c = crate::logic::app_sign_in::read_callback(&head, &state);
            let (_, page) = callback_page(&c);
            let _ = conn.write_all(page.as_bytes()).await;
            let _ = conn.shutdown().await;
            match c {
                Callback::Code(code) => return Waited::Code(code),
                Callback::Failed(why) => return Waited::Failed(why),
                Callback::NotOurs => {}
            }
        }
    };
    until_done(take, cancel).await
}

/// Waits for the `kbl://signed-in` link with this sign-on's state; a link with another state (an
/// old sign-in's, or a page trying to sign the app in as someone else) is dropped.
#[cfg(not(feature = "desktop"))]
async fn wait_link(state: String, cancel: oneshot::Receiver<()>) -> Waited {
    use crate::logic::app_sign_in::{Callback, PHONE_REDIRECT, read_phone_callback};
    let take = async move {
        loop {
            while let Some(url) = crate::phone::take(PHONE_REDIRECT) {
                match read_phone_callback(&url, &state) {
                    Callback::Code(code) => return Waited::Code(code),
                    Callback::Failed(why) => return Waited::Failed(why),
                    Callback::NotOurs => {}
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(LINK_POLL_MS)).await;
        }
    };
    until_done(take, cancel).await
}

/// The request line and headers, up to `HEAD_MAX` bytes, or what came within five seconds.
#[cfg(feature = "desktop")]
async fn read_head(conn: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let read = async {
        while buf.len() < HEAD_MAX && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            match conn.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
    };
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), read).await;
    String::from_utf8_lossy(&buf).into_owned()
}

/// The refresh token kept for `tracker`, if the keychain holds one.
pub async fn kept(tracker: String) -> Option<String> {
    tokio::task::spawn_blocking(move || {
        #[cfg(feature = "desktop")]
        return keyring::Entry::new(SERVICE, &tracker)
            .and_then(|e| e.get_password())
            .ok()
            .filter(|t| !t.is_empty());
        #[cfg(not(feature = "desktop"))]
        crate::phone::secret(SERVICE, &tracker)
    })
    .await
    .ok()
    .flatten()
}

/// Keeps `token` for `tracker`, replacing what was there. A keychain the app cannot reach (no
/// Secret Service on a Linux desktop, say) leaves the session in memory only, so the next start
/// asks again.
pub async fn keep(tracker: String, token: String) {
    let _ = tokio::task::spawn_blocking(move || {
        #[cfg(feature = "desktop")]
        if let Err(e) = keyring::Entry::new(SERVICE, &tracker).and_then(|e| e.set_password(&token))
        {
            dioxus::logger::tracing::warn!("the keychain did not keep the sign-in: {e}");
        }
        #[cfg(not(feature = "desktop"))]
        crate::phone::keep_secret(SERVICE, &tracker, &token);
    })
    .await;
}

/// Deletes the refresh token kept for `tracker`.
pub async fn forget(tracker: String) {
    let _ = tokio::task::spawn_blocking(move || {
        #[cfg(feature = "desktop")]
        let _ = keyring::Entry::new(SERVICE, &tracker).and_then(|e| e.delete_credential());
        #[cfg(not(feature = "desktop"))]
        crate::phone::forget_secret(SERVICE, &tracker);
    })
    .await;
}

#[cfg(all(test, feature = "desktop"))]
mod tests {
    use super::*;

    async fn ask(port: u16, target: &str) -> String {
        let mut c = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        c.write_all(format!("GET {target} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).await.unwrap();
        out
    }

    #[test]
    fn the_listener_answers_strangers_and_takes_its_own_code() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (l, redirect) = listen().await.unwrap();
            let port: u16 = redirect
                .trim_start_matches("http://127.0.0.1:")
                .trim_end_matches("/kbl/callback")
                .parse()
                .unwrap();
            let (_keep, cancel) = oneshot::channel();
            let waiting = tokio::spawn(wait_loopback(l, "s".repeat(32), cancel));
            let stranger = ask(port, "/kbl/callback?code=x&state=other").await;
            assert!(stranger.starts_with("HTTP/1.1 404"));
            let ours = ask(
                port,
                &format!("/kbl/callback?code=abc&state={}", "s".repeat(32)),
            )
            .await;
            assert!(ours.starts_with("HTTP/1.1 200"));
            assert_eq!(waiting.await.unwrap(), Waited::Code("abc".into()));
        });
    }

    #[test]
    fn a_cancel_ends_the_wait() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (l, _) = listen().await.unwrap();
            let (stop, cancel) = oneshot::channel();
            let waiting = tokio::spawn(wait_loopback(l, "s".repeat(32), cancel));
            stop.send(()).unwrap();
            assert_eq!(waiting.await.unwrap(), Waited::Cancelled);
        });
    }

    /// A stand-in tracker for one sign-on: the login redirects to the app's listener with a code,
    /// and the trade answers tokens only for the verifier whose S256 is the login's challenge.
    async fn fake_tracker() -> String {
        use crate::logic::views::parse_query;
        let l = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move {
            let mut challenge = String::new();
            loop {
                let (mut c, _) = l.accept().await.unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let (head, body) = loop {
                    let n = c.read(&mut chunk).await.unwrap();
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    if let Some((h, b)) = text.split_once("\r\n\r\n") {
                        let len = h
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length: ")
                                    .map(str::to_string)
                            })
                            .map_or(0, |n| n.trim().parse().unwrap());
                        if b.len() >= len {
                            break (h.to_string(), b.to_string());
                        }
                    }
                    if n == 0 {
                        break (text, String::new());
                    }
                };
                let target = head.split(' ').nth(1).unwrap_or_default().to_string();
                let (path, query) = target.split_once('?').unwrap_or((&target, ""));
                let answer = if path == "/v1/auth/login/dev" {
                    let q = parse_query(query);
                    let get = |k: &str| q.iter().find(|(n, _)| n == k).unwrap().1.clone();
                    challenge = get("challenge");
                    format!(
                        "HTTP/1.1 302 Found\r\nlocation: {}?code=one-time&state={}\r\ncontent-length: 0\r\n\r\n",
                        get("app"),
                        get("state")
                    )
                } else if path == "/v1/auth/app/token" {
                    let b: serde_json::Value = serde_json::from_str(&body).unwrap();
                    let v = b["verifier"].as_str().unwrap();
                    let ok = b["code"] == "one-time"
                        && crate::logic::app_sign_in::Pkce::challenge_of(v) == challenge;
                    let json = if ok {
                        r#"{"person":"ana","email":"ana@example.com","access_token":"a","expires_in":900,"refresh_token":"r1"}"#
                    } else {
                        r#"{"error":"not signed in","why":"code"}"#
                    };
                    format!(
                        "HTTP/1.1 {}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{json}",
                        if ok { "200 OK" } else { "401 Unauthorized" },
                        json.len()
                    )
                } else {
                    "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".to_string()
                };
                let _ = c.write_all(answer.as_bytes()).await;
                let _ = c.shutdown().await;
            }
        });
        base
    }

    #[test]
    fn a_whole_sign_on_ends_in_tokens_and_a_refresh_token() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let base = fake_tracker().await;
            let pkce = draw().unwrap();
            let (l, redirect) = listen().await.unwrap();
            let login = crate::logic::app_sign_in::login_address(&base, "dev", &redirect, &pkce);
            let (_keep, cancel) = oneshot::channel();
            let waiting = tokio::spawn(wait_loopback(l, pkce.state.clone(), cancel));
            // The browser: follows the tracker's redirect to the listener and reads its page.
            let page = reqwest::get(&login).await.unwrap().text().await.unwrap();
            assert!(page.contains("You are signed in to KBL"));
            let Waited::Code(code) = waiting.await.unwrap() else {
                panic!("no code")
            };
            let crate::tracker::app::Answer::Signed(s, refresh) =
                crate::tracker::app::token(&base, &code, &pkce.verifier).await
            else {
                panic!("not signed in")
            };
            assert_eq!((s.person.as_str(), refresh.as_str()), ("ana", "r1"));
            // Another verifier for the same code is refused.
            let other = draw().unwrap();
            assert!(matches!(
                crate::tracker::app::token(&base, &code, &other.verifier).await,
                crate::tracker::app::Answer::SignedOut
            ));
        });
    }

    #[test]
    fn verifiers_and_states_differ_each_time() {
        let (a, b) = (draw().unwrap(), draw().unwrap());
        assert_ne!(a.verifier, b.verifier);
        assert_ne!(a.state, b.state);
    }
}
