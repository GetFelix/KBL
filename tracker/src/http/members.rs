//! The member routes: `member add` and `member remove`. A role is one
//! `role_granted` on `org.events`, which names who wrote it, and ends with a
//! `role_revoked`. A team admin or an org admin may write either. `decider`
//! is a second grant beside the role; it needs org format 4, which an org
//! admin raises with `format_raised`, and the refusal says `format` until
//! then.
//!
//! A new person is added with `person_added` first, and their token is
//! answered once.

use std::sync::Arc;

use axum::Json;
use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use kbl_core::names::Key;
use kbl_core::org::{MAX_ROLE_REPOS, OrgLogged, OrgRecord, Role, TokenHash};
use kbl_core::org_fold::{Applied, OrgState};
use serde::Deserialize;
use serde_json::{Value, json};

use super::agents::mint;
use super::org::org_error;
use super::sources::{Power, Who, body, who, write};
use super::{App, refused};
use crate::felix::Broker;
use crate::org::OrgError;

/// A person, a role and up to [`MAX_ROLE_REPOS`] sources fit in far less.
const MAX_BODY: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AddBody {
    person: String,
    role: String,
    /// The sources the grant covers. Empty is every source of the team.
    #[serde(default)]
    repos: Vec<String>,
}

/// Serves `POST /v1/teams/{team}/members`,
/// `DELETE /v1/teams/{team}/members/{person}` and
/// `DELETE /v1/teams/{team}/members/{person}/decider`.
pub(super) async fn route<B: Broker>(
    app: Arc<App<B>>,
    team: &str,
    rest: &str,
    req: Request,
) -> Response {
    let method = req.method().clone();
    let tail = rest.strip_prefix("members").unwrap_or_default();
    match (method, tail.strip_prefix('/')) {
        (Method::POST, None) if tail.is_empty() => add(&app, team, req).await,
        (Method::DELETE, Some(path)) => match path.split_once('/') {
            None => revoke(&app, team, path, None, req).await,
            Some((person, "decider")) => revoke(&app, team, person, Some(Role::Decider), req).await,
            Some(_) => StatusCode::NOT_FOUND.into_response(),
        },
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

fn bad_person() -> Response {
    refused(
        StatusCode::BAD_REQUEST,
        "a person is 1 to 64 of [A-Za-z0-9_-]",
        "invalid_person",
    )
}

/// `POST /v1/teams/{team}/members` `{person, role, repos?}`.
async fn add<B: Broker>(app: &Arc<App<B>>, team: &str, req: Request) -> Response {
    // The caller is checked before the body is read.
    let who = match who(app, team, req.headers(), Power::TeamAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let b: AddBody = match body(req, MAX_BODY).await {
        Ok(b) => b,
        Err(res) => return *res,
    };
    let role = match b.role.as_str() {
        "viewer" => Role::Viewer,
        "reviewer" => Role::Reviewer,
        "triager" => Role::Triager,
        "admin" => Role::Admin,
        "decider" => Role::Decider,
        _ => {
            return refused(
                StatusCode::BAD_REQUEST,
                "a role is viewer, reviewer, triager, admin or decider",
                "role_not_supported",
            );
        }
    };
    let Ok(person) = Key::new(&b.person) else {
        return bad_person();
    };
    if b.repos.len() > MAX_ROLE_REPOS {
        return refused(StatusCode::BAD_REQUEST, "too many repos", "too_many");
    }
    let record = OrgRecord::RoleGranted {
        team: Some(who.team.clone()),
        person: person.clone(),
        role,
        repos: b.repos,
    };
    let mut state = who.org.state().await;
    // A decider is someone already in the team, and a person on the log has
    // their token.
    if role == Role::Decider || state.person(&person).is_some() {
        return write(&who, record).await;
    }
    add_person(app, &who, &mut state, person, record).await
}

/// Puts a person who is not on the org log there, then grants `record`. The
/// grant is checked first, so a refused one adds nobody.
async fn add_person<B: Broker>(
    app: &Arc<App<B>>,
    who: &Who<B>,
    state: &mut OrgState,
    person: Key,
    record: OrgRecord,
) -> Response {
    let token = match mint() {
        Ok(t) => t,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("no random token: {e}") })),
            )
                .into_response();
        }
    };
    let added = OrgRecord::PersonAdded {
        person: person.clone(),
        token_sha256: TokenHash::of(&token),
        subject: None,
    };
    let trial = OrgLogged::new(0, who.by.clone(), added.clone());
    let grant = OrgLogged::new(0, who.by.clone(), record.clone());
    if let Err(why) = state.apply(&trial).and_then(|_| state.check(&grant)) {
        return org_error(OrgError::Refused(why.why()));
    }
    if let Err(e) = who.org.append(who.by.clone(), added).await {
        return org_error(e);
    }
    // The token file's people sign in with its token: the one minted here is
    // dropped, so a team admin cannot get a second way to be them.
    let token = (!app.teams.in_token_file(&person)).then_some(token);
    match who.org.append(who.by.clone(), record).await {
        Ok((applied, offset)) => {
            let mut answer: Value = json!({
                "changed": applied == Applied::Changed,
                "offset": offset,
            });
            if let Some(token) = token {
                answer["token"] = json!(token);
            }
            Json(answer).into_response()
        }
        // The person is on the log and this token is theirs, so it is not lost
        // with the grant: running the add again grants the role.
        Err(e) => {
            let res = org_error(e);
            let status = res.status();
            (
                status,
                Json(json!({
                    "error": "the person was added but the role was not granted; run it again",
                    "token": token,
                })),
            )
                .into_response()
        }
    }
}

/// `DELETE /v1/teams/{team}/members/{person}`, and `.../decider`.
async fn revoke<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    person: &str,
    role: Option<Role>,
    req: Request,
) -> Response {
    let who = match who(app, team, req.headers(), Power::TeamAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let Ok(person) = Key::new(person) else {
        return bad_person();
    };
    let record = OrgRecord::RoleRevoked {
        team: Some(who.team.clone()),
        person,
        role,
    };
    write(&who, record).await
}
