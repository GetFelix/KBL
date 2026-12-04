//! The member routes: `member add` and `member remove` for the decider grant.
//! A grant is one `role_granted` with role `decider` on `org.events`, and
//! ends with a `role_revoked` that names the role. A team admin or an org admin
//! may write either. A grant needs org format 4, which an org admin raises
//! with `format_raised`; the refusal says `format` until then.

use std::sync::Arc;

use axum::extract::Request;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use kbl_core::names::Key;
use kbl_core::org::{MAX_ROLE_REPOS, OrgRecord, Role};
use serde::Deserialize;

use super::sources::{Power, body, who, write};
use super::{App, refused};
use crate::felix::Broker;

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

/// Serves `POST /v1/teams/{team}/members` and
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
        (Method::DELETE, Some(path)) => match path.strip_suffix("/decider") {
            Some(person) if !person.contains('/') => revoke(&app, team, person, req).await,
            _ => StatusCode::NOT_FOUND.into_response(),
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

/// `POST /v1/teams/{team}/members` `{person, role: "decider", repos?}`.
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
    if b.role != "decider" {
        return refused(
            StatusCode::BAD_REQUEST,
            "only the decider grant is written here",
            "role_not_supported",
        );
    }
    let Ok(person) = Key::new(&b.person) else {
        return bad_person();
    };
    if b.repos.len() > MAX_ROLE_REPOS {
        return refused(StatusCode::BAD_REQUEST, "too many repos", "too_many");
    }
    let record = OrgRecord::RoleGranted {
        team: Some(who.team.clone()),
        person,
        role: Role::Decider,
        repos: b.repos,
    };
    write(&who, record).await
}

/// `DELETE /v1/teams/{team}/members/{person}/decider`.
async fn revoke<B: Broker>(app: &Arc<App<B>>, team: &str, person: &str, req: Request) -> Response {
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
        role: Some(Role::Decider),
    };
    write(&who, record).await
}
