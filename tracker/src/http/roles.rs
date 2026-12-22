//! The role each person route needs (docs/design.md, "Roles inside a team"),
//! checked in one place before the route runs, so a refused call writes
//! nothing. Agent and ingest tokens pass: their routes check the token's kind.
//!
//! A role narrowed to some repos counts in full only on a call that names work
//! in those repos. On any other call, one that acts on the whole team too, its
//! holder is a viewer.

use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::extract::{MatchedPath, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::Response;
use kbl_core::names::{ItemId, Key};
use kbl_core::org::{Role, TeamName};
use kbl_core::work::Target;
use serde_json::Value;

use super::{App, TeamPath, bearer, refused, reply};
use crate::config::Caller;
use crate::felix::Broker;
use crate::teams::{Team, Teams};
use crate::tracker::Error;

/// The largest body a narrowed role's call is read from to find what it names.
const MAX_BODY: usize = 2 * 1024 * 1024;

/// What a route asks of its caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Need {
    /// No person calls it; the route refuses one.
    NotForPeople,
    /// A person with this role or a higher one.
    AtLeast(Role),
}

/// What a person's call was let in with, for the handler.
#[derive(Clone, Debug)]
pub(super) struct Granted {
    pub(super) team: TeamName,
    pub(super) person: Key,
    /// The role on what this call names.
    pub(super) role: Role,
    /// The role the person holds in the team, wherever it is narrowed to.
    pub(super) member: Role,
}

/// The role `method` on the route `path` needs; none for a route that is not
/// listed, which [`check`] gives to org admins only. Routes a feature's owner
/// or decider may use are listed as viewer, and check that themselves.
pub(super) fn need(method: &Method, path: &str) -> Option<Need> {
    use Need::{AtLeast, NotForPeople};
    const VIEWER: Need = AtLeast(Role::Viewer);
    const REVIEWER: Need = AtLeast(Role::Reviewer);
    const TRIAGER: Need = AtLeast(Role::Triager);
    const ADMIN: Need = AtLeast(Role::Admin);
    if path.starts_with("/v1/ingest/") {
        return Some(NotForPeople);
    }
    let get = method == Method::GET;
    let rest = path.strip_prefix("/v1/work/")?;
    Some(match rest {
        "workers" if get => VIEWER,
        "flakes" if get => VIEWER,

        "next" | "peek" | "extend" | "complete" | "release" | "give_up" | "post" | "link"
        | "context" | "context/add" | "progress" | "decide" | "finding" | "verdict" | "select"
        | "scenarios/read" | "scenarios/result" | "triage" | "step" | "edit" | "ask" | "answer"
        | "pools/poll" | "pools/ack" | "workers" | "workers/finish" | "workers/alive"
        | "rules/read" | "retro/propose" | "rulings" | "rulings/propose" | "rulings/finding"
        | "docs" | "docs/propose" => NotForPeople,

        "eligibility"
        | "admission/preview"
        | "pools"
        | "incidents"
        | "lines"
        | "queue"
        | "items"
        | "agents"
        | "items/{item}"
        | "items/{item}/history"
        | "items/{item}/provenance"
        | "items/{item}/retro"
        | "metrics/time-to-human"
        | "metrics/summary-trust"
        | "metrics/lanes" => VIEWER,

        // The handler asks more: an org admin for a feature record and an
        // admin for any other.
        "records" => VIEWER,
        // The handler asks more of a root that is not a feature.
        "scenarios" => VIEWER,
        // One's own login; the handler asks an org admin for another's.
        "logins" | "logins/remove" | "logins/get" => VIEWER,
        "code/architecture" | "code/architecture/history" => VIEWER,
        "features/get"
        | "features/mine"
        | "features/spec/copy"
        | "features/docs/get"
        | "features/docs/text"
        | "features/code/symbols"
        | "features/code/slice" => VIEWER,
        // The feature's owner, a decider or an admin.
        "features/spec/link"
        | "features/spec/publish"
        | "features/plan/approve"
        | "features/thread/resolve"
        | "features/rulings/commit"
        | "features/rulings/supersede"
        | "features/proposals/accept"
        | "features/proposals/reject"
        | "features/stale"
        | "features/budget"
        | "features/close"
        | "features/reopen"
        | "features/docs/link"
        | "features/docs/unlink"
        | "features/analysis/request"
        | "features/rulings/writeback/retry" => VIEWER,

        "questions/answer"
        | "note"
        | "rate-summary"
        | "request-review"
        | "request-changes"
        | "features/thread"
        | "features/rulings/propose" => REVIEWER,

        "proposals/accept"
        | "proposals/edit"
        | "proposals/reject"
        | "proposals/undo-admission"
        | "admission/backfill"
        | "tier"
        | "close"
        | "unlink"
        | "relate"
        | "unrelate"
        | "classify"
        | "flag"
        | "unflag"
        | "retry"
        | "redo"
        | "fix-check"
        | "fix-main"
        | "snooze"
        | "park"
        | "unpark"
        | "unblock"
        | "block"
        | "lift-block"
        | "mark-merged"
        | "take"
        | "reassign"
        | "steer"
        | "contenders"
        | "features"
        | "features/docs/save"
        | "features/docs/rel"
        | "features/docs/rel/remove"
        | "features/docs/items"
        | "features/docs/items/remove"
        | "features/edges/add"
        | "features/edges/remove"
        | "features/edges/dismiss"
        | "features/edges/restore"
        | "features/code/link"
        | "features/code/unlink"
        | "features/analysis/accept"
        | "features/analysis/reject" => TRIAGER,

        "claims/pause"
        | "pools/request"
        | "workers/stop"
        | "budget"
        | "prices"
        | "rules"
        | "lanes"
        | "review-checks"
        | "verification"
        | "retro"
        | "retro/accept"
        | "retro/reject"
        | "auto-merge"
        | "structure"
        | "incidents/settings"
        | "line/stop"
        | "line/restart"
        | "line/settings"
        | "architecture"
        | "architecture/backfill"
        | "architecture/settings"
        | "lift-resource"
        | "flakes"
        | "flakes/clear"
        | "features/owner" => ADMIN,

        _ => return None,
    })
}

/// A person's role in a team and the repos it is narrowed to (empty is all of
/// them), or none. An org admin by token is one everywhere. With an org log a
/// token-file person with no role there has none, so a revoked person stays
/// revoked. Without one, every person of the team's token file is an org admin.
pub(super) fn member_role<B: Broker>(
    teams: &Teams<B>,
    team: &Team<B>,
    token: &str,
    person: &Key,
) -> Option<(Role, Vec<String>)> {
    if teams.org_admin(token).is_some() {
        return Some((Role::OrgAdmin, Vec::new()));
    }
    match teams.org() {
        Some(o) => o.org.member(team.name(), person),
        None => team
            .has_file_person(person)
            .then(|| (Role::OrgAdmin, Vec::new())),
    }
}

/// Lets a person's call through when their role covers the route, and leaves
/// [`Granted`] for the handler. A call it cannot place (no token, no team, a
/// team not serving) goes on to be refused as that by the route itself.
pub(super) async fn check<B: Broker>(
    State(app): State<Arc<App<B>>>,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(token) = bearer(req.headers()).map(str::to_owned) else {
        return next.run(req).await;
    };
    let Ok(mut found) = app.teams.who(&token) else {
        return next.run(req).await;
    };
    let (team, caller) = match req.extensions().get::<TeamPath>() {
        Some(TeamPath(named)) => {
            match found.into_iter().find(|(t, _)| t.name().as_str() == named) {
                Some(one) => one,
                None => return next.run(req).await,
            }
        }
        None if found.len() == 1 => found.remove(0),
        None => return next.run(req).await,
    };
    let Caller::Person(person) = caller else {
        return next.run(req).await;
    };
    let Some(tracker) = team.tracker() else {
        return next.run(req).await;
    };
    let need = req
        .extensions()
        .get::<MatchedPath>()
        .and_then(|p| need(req.method(), p.as_str()));
    let need = match need {
        Some(Need::NotForPeople) => return next.run(req).await,
        Some(Need::AtLeast(role)) => role,
        None => Role::OrgAdmin,
    };
    let Some((member, repos)) = member_role(&app.teams, &team, &token, &person) else {
        return refused(
            StatusCode::FORBIDDEN,
            "this call is for a person of the team",
            "not_a_team_person",
        );
    };
    let mut role = member;
    if !repos.is_empty() {
        let (parts, body) = req.into_parts();
        let Ok(bytes) = to_bytes(body, MAX_BODY).await else {
            return refused(
                StatusCode::PAYLOAD_TOO_LARGE,
                "the body is too large",
                "too_big",
            );
        };
        let (items, mut targets) = named(&serde_json::from_slice(&bytes).unwrap_or_default());
        match tracker.targets_of(&items).await {
            Ok(of_items) => {
                // An item with no target is in no repo the role names.
                let unplaced = of_items.iter().any(Option::is_none);
                targets.extend(of_items.into_iter().flatten());
                if unplaced || targets.is_empty() || !targets.iter().all(|t| covers(&repos, t)) {
                    role = Role::Viewer;
                }
            }
            Err(e) => return reply(Err(e)),
        }
        req = Request::from_parts(parts, Body::from(bytes));
    }
    if role < need {
        return reply(Err(Error::Forbidden {
            why: why(need).into(),
        }));
    }
    req.extensions_mut().insert(Granted {
        team: team.name().clone(),
        person,
        role,
        member,
    });
    next.run(req).await
}

/// The refusal of a caller below `need`.
pub(super) fn why(need: Role) -> &'static str {
    match need {
        Role::Decider => "decider_required",
        Role::Viewer => "viewer_required",
        Role::Reviewer => "reviewer_required",
        Role::Triager => "triager_required",
        Role::Admin => "admin_required",
        Role::OrgAdmin => "org_admin_required",
    }
}

/// Matched as a pair: "github:Org" with repo "x" is not "github" with "Org:x".
fn covers(repos: &[String], target: &Target) -> bool {
    repos.iter().any(|r| {
        r.split_once(':')
            .is_some_and(|(source, repo)| source == target.source && repo == target.repo)
    })
}

/// The items and the repos a call's body names. A route that names work under
/// another key must add it here, or a narrowed role cannot be judged by it.
fn named(body: &Value) -> (Vec<ItemId>, Vec<Target>) {
    let mut items = Vec::new();
    let mut targets = Vec::new();
    let item = |v: &Value| v.as_str().and_then(|s| s.parse::<ItemId>().ok());
    for key in ["item", "to", "on", "root", "feature", "split"] {
        items.extend(item(&body[key]));
    }
    for key in ["items", "depends_on", "affects"] {
        items.extend(body[key].as_array().into_iter().flatten().filter_map(item));
    }
    let repo = |v: &Value| {
        Some(Target {
            source: v["source"].as_str().unwrap_or("github").to_owned(),
            repo: v["repo"].as_str()?.to_owned(),
        })
    };
    for v in [body, &body["project"], &body["moves_to"]] {
        targets.extend(repo(v));
    }
    (items, targets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_work_route_is_listed() {
        let source = include_str!("../http.rs");
        let routes = &source[source.find("fn work_routes").expect("work_routes")..];
        let routes = &routes[..routes.find("\n}\n").expect("its end")];
        let paths: Vec<&str> = routes
            .split('"')
            .filter(|s| s.starts_with("/v1/work/"))
            .collect();
        assert!(paths.len() > 100, "the routes were not found");
        for path in paths {
            for method in [Method::GET, Method::POST] {
                assert!(need(&method, path).is_some(), "{method} {path} has no role");
            }
        }
    }
}
