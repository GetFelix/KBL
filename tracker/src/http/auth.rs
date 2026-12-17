//! The sign-in routes: the login broker under `/v1/auth/` and the issuer's
//! discovery and JWKS under `/.well-known/`. All answer 404 when sign-in is
//! not configured. Docs: docs/design/sign-in.md.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::json;

use super::{App, bearer, denied, org_unavailable};
use crate::auth::{Back, Fail, Issued, SignIn};
use crate::config::Caller;
use crate::felix::Broker;

/// The started login, sealed, which also binds it to the browser.
const LOGIN_COOKIE: &str = "kbl_login";
/// The refresh token.
const REFRESH_COOKIE: &str = "kbl_refresh";
/// The header refresh and logout need: a cross-site form cannot set it, and
/// a cross-site script would need a CORS preflight the tracker never answers.
const AUTH_HEADER: &str = "x-kbl-auth";

fn not_configured() -> Response {
    denied((StatusCode::NOT_FOUND, "sign-in is not configured"))
}

/// No answer of these routes is kept by a cache or a proxy.
pub(super) fn no_store(mut res: Response) -> Response {
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

pub(super) async fn providers<B: Broker>(State(app): State<Arc<App<B>>>) -> Response {
    match app.teams.sign_in() {
        Some(s) => no_store(Json(s.providers()).into_response()),
        None => not_configured(),
    }
}

pub(super) async fn discovery<B: Broker>(State(app): State<Arc<App<B>>>) -> Response {
    match app.teams.sign_in() {
        Some(s) => Json(s.discovery()).into_response(),
        None => not_configured(),
    }
}

pub(super) async fn jwks<B: Broker>(State(app): State<Arc<App<B>>>) -> Response {
    match app.teams.sign_in() {
        Some(s) => {
            let mut res = Json(s.jwks()).into_response();
            res.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=300"),
            );
            res
        }
        None => not_configured(),
    }
}

#[derive(Deserialize)]
pub(super) struct LoginQuery {
    #[serde(rename = "return")]
    return_to: Option<String>,
    /// An app's login: where its code goes, its PKCE challenge, its state.
    app: Option<String>,
    challenge: Option<String>,
    state: Option<String>,
}

/// Starts a login: a 302 to the IdP, and the cookie that holds the login and
/// binds it to this browser. An app's login that is not of the allowed form
/// gets a 400 and goes nowhere, since its redirect is not trusted.
pub(super) async fn login<B: Broker>(
    State(app): State<Arc<App<B>>>,
    Path(provider): Path<String>,
    Query(q): Query<LoginQuery>,
) -> Response {
    let Some(s) = app.teams.sign_in() else {
        return not_configured();
    };
    let Ok(app_login) =
        crate::auth::app_login(q.app.as_deref(), q.challenge.as_deref(), q.state.as_deref())
    else {
        return denied((
            StatusCode::BAD_REQUEST,
            "an app's sign-in needs app, challenge and state, and an allowed redirect",
        ));
    };
    let return_to = q.return_to.as_deref().unwrap_or("/");
    let back = match &app_login {
        Some(a) => Back::App(a.clone()),
        None => Back::Page(crate::auth::safe_return(return_to)),
    };
    match s.start(&provider, return_to, app_login).await {
        Ok(started) => {
            let mut res = found(&started.location);
            add_cookie(
                &mut res,
                &cookie(
                    LOGIN_COOKIE,
                    &started.cookie,
                    "/v1/auth/callback",
                    crate::auth::PENDING_SECS,
                    "Lax",
                    s.settings.secure(),
                ),
            );
            res
        }
        Err(fail) => back_with(&back, fail),
    }
}

#[derive(Deserialize)]
pub(super) struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// Where the IdP sends the browser back. Every answer is a 302 to the
/// dashboard, with the refresh cookie on success or a fixed error code; or,
/// for an app's login, to the app's redirect with a one-time code or the
/// error code, and its state.
pub(super) async fn callback<B: Broker>(
    State(app): State<Arc<App<B>>>,
    Path(provider): Path<String>,
    Query(q): Query<CallbackQuery>,
    headers: HeaderMap,
) -> Response {
    let Some(s) = app.teams.sign_in() else {
        return not_configured();
    };
    let login = read_cookie(&headers, LOGIN_COOKIE);
    let secure = s.settings.secure();
    let mut res = match (q.code, q.state, q.error) {
        (_, Some(state), Some(_)) => {
            back_with(&s.cancel(&provider, &state, login), Fail::Cancelled)
        }
        (Some(code), Some(state), None) => match s.finish(&provider, &code, &state, login).await {
            Ok((email, back)) => match (app.teams.person_by_email(&email), &back) {
                (Some(person), Back::Page(path)) => match s.open(person, email) {
                    Ok(refresh) => {
                        let mut res = found(path);
                        add_cookie(&mut res, &refresh_cookie(s, &refresh));
                        res
                    }
                    Err(fail) => back_with(&back, fail),
                },
                (Some(person), Back::App(a)) => match s.grant(person, email, &a.challenge) {
                    Ok(code) => found(&format!("{}?code={code}&state={}", a.redirect, a.state)),
                    Err(fail) => back_with(&back, fail),
                },
                (None, _) => back_with(&back, Fail::UnknownPerson),
            },
            Err((fail, back)) => back_with(&back, fail),
        },
        _ => back_with(&Back::Page("/".into()), Fail::State),
    };
    add_cookie(
        &mut res,
        &cookie(LOGIN_COOKIE, "", "/v1/auth/callback", 0, "Lax", secure),
    );
    res
}

/// Whether a refresh or logout comes from the dashboard's own page.
fn same_site(s: &SignIn, headers: &HeaderMap) -> bool {
    let marked = headers.contains_key(AUTH_HEADER);
    let origin_ok = headers
        .get(header::ORIGIN)
        .is_none_or(|o| o.to_str().is_ok_and(|o| o == s.settings.public_url));
    marked && origin_ok
}

/// Trades the refresh cookie for new tokens and a new cookie.
pub(super) async fn refresh<B: Broker>(
    State(app): State<Arc<App<B>>>,
    headers: HeaderMap,
) -> Response {
    let Some(s) = app.teams.sign_in() else {
        return not_configured();
    };
    if !same_site(s, &headers) {
        return denied((
            StatusCode::FORBIDDEN,
            "refresh is for the dashboard's own page",
        ));
    }
    let issued = read_cookie(&headers, REFRESH_COOKIE)
        .and_then(|c| s.refresh(c, |person, email| app.teams.still_has(person, email)));
    let Some(issued) = issued else {
        let mut res = (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "not signed in", "why": "signed_out" })),
        )
            .into_response();
        add_cookie(&mut res, &refresh_cookie(s, ""));
        return no_store(res);
    };
    let mut res = Json(tokens(s, &issued)).into_response();
    add_cookie(&mut res, &refresh_cookie(s, &issued.refresh));
    no_store(res)
}

/// A refresh's answer, without the refresh token.
fn tokens(s: &SignIn, issued: &Issued) -> serde_json::Value {
    json!({
        "person": issued.person,
        "email": issued.email,
        "access_token": issued.access_token,
        "id_token": issued.id_token,
        "expires_in": issued.expires_in,
        "gateway": s.settings.gateway.as_ref().map(|g| json!({ "url": g.url, "room": g.room })),
    })
}

/// A refresh's answer with the refresh token in the body, for an app.
fn app_tokens(s: &SignIn, issued: &Issued) -> Response {
    let mut body = tokens(s, issued);
    body["refresh_token"] = json!(issued.refresh);
    no_store(Json(body).into_response())
}

fn not_signed_in(why: &str) -> Response {
    no_store(super::refused(
        StatusCode::UNAUTHORIZED,
        "not signed in",
        why,
    ))
}

#[derive(Deserialize)]
pub(super) struct AppTokenBody {
    code: String,
    verifier: String,
}

/// An app trades its login's one-time code and PKCE verifier for its first
/// tokens and refresh token. Takes no cookie: what it needs is in the body.
pub(super) async fn app_token<B: Broker>(
    State(app): State<Arc<App<B>>>,
    Json(b): Json<AppTokenBody>,
) -> Response {
    let Some(s) = app.teams.sign_in() else {
        return not_configured();
    };
    match s.trade(&b.code, &b.verifier, |person, email| {
        app.teams.still_has(person, email)
    }) {
        Some(issued) => app_tokens(s, &issued),
        None => not_signed_in("code"),
    }
}

#[derive(Deserialize)]
pub(super) struct AppRefreshBody {
    refresh_token: String,
}

/// The cookie refresh for an app: the refresh token in and out of the body.
pub(super) async fn app_refresh<B: Broker>(
    State(app): State<Arc<App<B>>>,
    Json(b): Json<AppRefreshBody>,
) -> Response {
    let Some(s) = app.teams.sign_in() else {
        return not_configured();
    };
    match s.refresh(&b.refresh_token, |person, email| {
        app.teams.still_has(person, email)
    }) {
        Some(issued) => app_tokens(s, &issued),
        None => not_signed_in("signed_out"),
    }
}

/// Ends the session of the refresh token in the body.
pub(super) async fn app_logout<B: Broker>(
    State(app): State<Arc<App<B>>>,
    Json(b): Json<AppRefreshBody>,
) -> Response {
    let Some(s) = app.teams.sign_in() else {
        return not_configured();
    };
    s.logout(&b.refresh_token);
    no_store(Json(json!({ "signed_out": true })).into_response())
}

/// Ends the session and clears the cookie.
pub(super) async fn logout<B: Broker>(
    State(app): State<Arc<App<B>>>,
    headers: HeaderMap,
) -> Response {
    let Some(s) = app.teams.sign_in() else {
        return not_configured();
    };
    if !same_site(s, &headers) {
        return denied((
            StatusCode::FORBIDDEN,
            "sign-out is for the dashboard's own page",
        ));
    }
    if let Some(c) = read_cookie(&headers, REFRESH_COOKIE) {
        s.logout(c);
    }
    let mut res = Json(json!({ "signed_out": true })).into_response();
    add_cookie(&mut res, &refresh_cookie(s, ""));
    no_store(res)
}

/// An ID token for the calling agent or worker, for `kbl-mcp` to trade at
/// the Felix control plane.
pub(super) async fn agent_token<B: Broker>(
    State(app): State<Arc<App<B>>>,
    headers: HeaderMap,
) -> Response {
    let Some(s) = app.teams.sign_in() else {
        return not_configured();
    };
    let found = match bearer(&headers).map(|t| app.teams.who(t)) {
        Some(Ok(found)) => found,
        Some(Err(_)) => return org_unavailable(),
        None => Vec::new(),
    };
    let Some((team, caller)) = found.first() else {
        return denied((StatusCode::UNAUTHORIZED, "unknown or missing token"));
    };
    let Caller::Agent(agent) = caller else {
        return denied((StatusCode::FORBIDDEN, "this call is for an agent's token"));
    };
    match s.agent_token(team.name().as_str(), agent.as_str()) {
        Some(token) => no_store(
            Json(json!({ "id_token": token, "expires_in": crate::auth::AGENT_TOKEN_SECS }))
                .into_response(),
        ),
        None => denied((StatusCode::NOT_FOUND, "agent ID tokens are not configured")),
    }
}

pub(super) fn found(location: &str) -> Response {
    let mut res = StatusCode::FOUND.into_response();
    if let Ok(v) = HeaderValue::from_str(location) {
        res.headers_mut().insert(header::LOCATION, v);
    }
    res.headers_mut()
        .insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    no_store(res)
}

/// A 302 to the dashboard path with `sign_in_error` set to the failure's
/// code, or to the app's redirect with `error` and its state.
fn back_with(back: &Back, fail: Fail) -> Response {
    let path = match back {
        Back::Page(path) => path.as_str(),
        Back::App(a) => {
            return found(&format!(
                "{}?error={}&state={}",
                a.redirect,
                fail.code(),
                a.state
            ));
        }
    };
    let (path, fragment) = match path.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (path, None),
    };
    let sep = if path.contains('?') { '&' } else { '?' };
    let mut to = format!("{path}{sep}sign_in_error={}", fail.code());
    if let Some(f) = fragment {
        to.push('#');
        to.push_str(f);
    }
    found(&to)
}

fn refresh_cookie(s: &SignIn, value: &str) -> String {
    let age = if value.is_empty() {
        0
    } else {
        s.settings.refresh_ttl
    };
    cookie(
        REFRESH_COOKIE,
        value,
        "/v1/auth",
        age,
        "Strict",
        s.settings.secure(),
    )
}

pub(super) fn cookie(
    name: &str,
    value: &str,
    path: &str,
    max_age: u64,
    same: &str,
    secure: bool,
) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{name}={value}; Path={path}; Max-Age={max_age}; HttpOnly; SameSite={same}{secure}")
}

pub(super) fn add_cookie(res: &mut Response, cookie: &str) {
    if let Ok(v) = HeaderValue::from_str(cookie) {
        res.headers_mut().append(header::SET_COOKIE, v);
    }
}

pub(super) fn read_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, v)| *k == name && !v.is_empty())
        .map(|(_, v)| v)
}
