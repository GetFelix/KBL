//! The REST API. Every call carries a bearer token that a team's token list
//! maps to an agent, a person or an ingest worker; the name on each record
//! comes from there, never from the body.
//!
//! The team a call acts in comes from the token. A path under
//! `/v1/teams/{team}/` names it too, and must name one of the token's teams.
//! Every handler gets its team and caller from [`Call`], so no handler can
//! reach a tracker the token was not given.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{
    DefaultBodyLimit, FromRequest, FromRequestParts, MatchedPath, Path, Query, Request, State,
};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use kbl_core::content::Content;
use kbl_core::names::{AgentName, ItemId, Key};
use kbl_core::org::{Role, TokenHash};
use kbl_core::work::{
    Actor, ArchitectureReason, Assignee, CloseWhy, DoneWhen, Evidence, FindingVerdict, HumanKind,
    MergeVerdict, Phase, PriceUnit, ProcedureRef, ReleaseWhy, RequestKey, RevertCheck, Severity,
    Target, Unclear, Usage, WorkKind, WorkRecord, WorkerEnvironment,
};
use kbl_core::work_fold::Stage;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::OwnedSemaphorePermit;
use tower::ServiceExt;
use tracing::Instrument as _;

use crate::config::Caller;
use crate::felix::Broker;
use crate::org::OrgUnavailable;
use crate::teams::{Team, Teams};
use crate::tracker::ExpectedPrice;
use crate::tracker::NewWorker;
use crate::tracker::selection::{Facets, Filter, FitHold};
use crate::tracker::{
    Decide, Error, FixOf, NewFinding, Post, Prereq, Reply, Tracker, TriageAnswer, Which,
};

mod agents;
mod auth;
mod exchange;
mod features;
pub(crate) mod ingest;
mod logins;
mod members;
mod org;
mod roles;
mod saves;
mod sources;

/// A call the token does not allow: status and why.
type Denied = (StatusCode, &'static str);

struct App<B> {
    teams: Arc<Teams<B>>,
    /// Config long polls held at once, across teams. Past it a poll answers
    /// at once instead of waiting, so held calls cannot pile up unbounded.
    polls: Arc<tokio::sync::Semaphore>,
    /// Held polls per team, so one team cannot take every held slot.
    team_polls: std::sync::Mutex<
        std::collections::HashMap<kbl_core::org::TeamName, Arc<tokio::sync::Semaphore>>,
    >,
    /// Live ingest workers per group and the source leases they hold.
    leases: Arc<ingest::leases::Groups>,
    /// Worker tokens waiting behind a hook's one-time code.
    codes: exchange::Codes,
    /// When each team last had a config call from a worker whose
    /// `ingest.json` has rules, which keeps its sources file-managed.
    file_managed:
        std::sync::Mutex<std::collections::HashMap<kbl_core::org::TeamName, std::time::Instant>>,
    /// The lower-case ids of the sources closed to each team and of those
    /// it owns, as of an org offset.
    closed: std::sync::Mutex<std::collections::HashMap<kbl_core::org::TeamName, ClosedAt>>,
    /// Bumped when a source check is queued here, to wake held config polls.
    checks_changed: tokio::sync::watch::Sender<u64>,
}

/// An org offset and, as of it, the source ids closed to a team and its own.
type ClosedAt = (
    u64,
    (
        Arc<std::collections::BTreeSet<String>>,
        Arc<std::collections::BTreeSet<String>>,
    ),
);

/// The team named by a `/v1/teams/{team}/` path, set by [`in_team`] only.
#[derive(Clone)]
struct TeamPath(String);

pub(crate) fn router<B: Broker>(teams: Arc<Teams<B>>) -> Router {
    router_with(teams, Default::default())
}

pub(crate) fn router_with<B: Broker>(
    teams: Arc<Teams<B>>,
    leases: Arc<ingest::leases::Groups>,
) -> Router {
    let app = Arc::new(App {
        teams,
        polls: Arc::new(tokio::sync::Semaphore::new(ingest::MAX_HELD_POLLS)),
        team_polls: Default::default(),
        leases,
        codes: Default::default(),
        file_managed: Default::default(),
        closed: Default::default(),
        checks_changed: tokio::sync::watch::Sender::new(0),
    });
    // `route_layer` sees the matched route template, so the metrics label is
    // `/v1/work/items/{item}`, never an item id. The team-scoped catch-all is added
    // after the layer: the inner router's routes are counted once, not twice.
    let work = work_routes::<B>()
        .route_layer(from_fn_with_state(app.clone(), roles::check::<B>))
        .route_layer(from_fn_with_state(app.clone(), observe::<B>))
        .with_state(app.clone());
    let scoped = work.clone();
    let for_agents = app.clone();
    Router::new()
        .route("/", get(index))
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/me", get(me::<B>))
        .route(
            "/v1/org/teams",
            get(org::list_teams::<B>).post(org::create_team::<B>),
        )
        .route("/v1/org/records", post(org::org_record::<B>))
        .route("/v1/work/workers/exchange", post(worker_exchange::<B>))
        .route("/v1/auth/providers", get(auth::providers::<B>))
        .route("/v1/auth/login/{provider}", get(auth::login::<B>))
        .route("/v1/auth/callback/{provider}", get(auth::callback::<B>))
        .route("/v1/auth/refresh", post(auth::refresh::<B>))
        .route("/v1/auth/logout", post(auth::logout::<B>))
        .route("/v1/auth/agent-token", post(auth::agent_token::<B>))
        .route("/v1/auth/app/token", post(auth::app_token::<B>))
        .route("/v1/auth/app/refresh", post(auth::app_refresh::<B>))
        .route("/v1/auth/app/logout", post(auth::app_logout::<B>))
        .route("/v1/docs/save/callback", get(saves::callback::<B>))
        .route("/v1/docs/save/start", get(saves::start::<B>))
        .route(
            "/.well-known/openid-configuration",
            get(auth::discovery::<B>),
        )
        .route("/.well-known/jwks.json", get(auth::jwks::<B>))
        .route_layer(from_fn_with_state(app.clone(), observe::<B>))
        .route(
            "/v1/teams/{team}/{*rest}",
            any(move |req: Request| in_team(scoped.clone(), for_agents.clone(), req)),
        )
        .with_state(app)
        .merge(work)
}

/// The unauthenticated landing answer: what this is and where its health check
/// is. It carries no configuration, token or state.
async fn index() -> Json<Value> {
    Json(json!({
        "service": "kbl-tracker",
        "version": env!("CARGO_PKG_VERSION"),
        "health": "/healthz",
    }))
}

/// Counts the call and times it, by route template, method and status.
async fn observe<B: Broker>(State(app): State<Arc<App<B>>>, req: Request, next: Next) -> Response {
    // The layer only runs on matched routes, so there is always a template.
    let Some(route) = req
        .extensions()
        .get::<MatchedPath>()
        .map(|m| m.as_str().to_owned())
    else {
        return next.run(req).await;
    };
    let method = req.method().clone();
    // Named by the template, with the same fixed method set as the metrics.
    let span = tracing::info_span!(
        "http.request",
        otel.name = format!("{} {route}", method_label(method.as_str())),
        http.route = %route,
        http.request.method = method_label(method.as_str()),
        http.response.status_code = tracing::field::Empty,
    );
    // The span starts when it is first entered, so the parent has to be set
    // before that, not once the handler has checked the token. A caller with
    // no matching token cannot pick the trace or its sampling flag: its span
    // stays a root under the tracker's own sampler.
    if knows_token(&app, req.headers()) {
        kbl_trace::adopt_parent(&span, req.headers());
    }
    let started = std::time::Instant::now();
    let res = next.run(req).instrument(span.clone()).await;
    span.record("http.response.status_code", res.status().as_u16());
    record_request(&route, method.as_str(), res.status(), started.elapsed());
    res
}

/// Whether the request's bearer token is one the tracker accepts, for any call.
fn knows_token<B: Broker>(app: &App<B>, headers: &HeaderMap) -> bool {
    let Some(token) = bearer(headers) else {
        return false;
    };
    app.teams.org_admin(token).is_some() || matches!(app.teams.who(token), Ok(f) if !f.is_empty())
}

/// The method label is one of a fixed set, so a client cannot mint labels.
fn method_label(method: &str) -> &'static str {
    match method {
        "GET" => "GET",
        "POST" => "POST",
        "PUT" => "PUT",
        "DELETE" => "DELETE",
        "PATCH" => "PATCH",
        _ => "other",
    }
}

fn record_request(route: &str, method: &str, status: StatusCode, took: Duration) {
    let method = method_label(method).to_owned();
    let (route, status) = (route.to_owned(), status.as_u16().to_string());
    metrics::counter!(
        "kbl_tracker_http_requests_total",
        "route" => route.clone(), "method" => method.clone(), "status" => status.clone()
    )
    .increment(1);
    metrics::histogram!(
        "kbl_tracker_http_request_seconds",
        "route" => route, "method" => method, "status" => status
    )
    .record(took.as_secs_f64());
}

/// The routes that act in one team. They are served at `/v1/...`, for the
/// token's only team, and at `/v1/teams/{team}/...`.
fn work_routes<B: Broker>() -> Router<Arc<App<B>>> {
    Router::new()
        .route("/v1/work/next", post(next::<B>))
        .route("/v1/work/peek", post(peek::<B>))
        .route("/v1/work/extend", post(extend::<B>))
        .route("/v1/work/complete", post(complete::<B>))
        .route("/v1/work/release", post(release::<B>))
        .route("/v1/work/give_up", post(give_up::<B>))
        .route("/v1/work/records", post(records::<B>))
        .route("/v1/work/claims/pause", post(pause_claims::<B>))
        .route("/v1/work/eligibility", get(eligibility::<B>))
        .route("/v1/work/admission/preview", post(admission_preview::<B>))
        .route("/v1/work/admission/backfill", post(admission_backfill::<B>))
        .route("/v1/work/pools", get(pools::<B>))
        .route("/v1/work/pools/request", post(pool_request::<B>))
        .route("/v1/work/pools/poll", post(pool_poll::<B>))
        .route("/v1/work/pools/ack", post(pool_ack::<B>))
        .merge(ingest::routes::<B>())
        .route("/v1/work/post", post(work_post::<B>))
        .route("/v1/work/link", post(link::<B>))
        .route("/v1/work/context", post(context_read::<B>))
        .route("/v1/work/context/add", post(context_add::<B>))
        .route("/v1/work/progress", post(progress::<B>))
        .route("/v1/work/decide", post(decide::<B>))
        .route("/v1/work/finding", post(finding::<B>))
        .route("/v1/work/verdict", post(review_verdict::<B>))
        .route("/v1/work/select", post(select::<B>))
        .route("/v1/work/scenarios", post(scenarios::<B>))
        .route("/v1/work/scenarios/read", post(scenarios_read::<B>))
        .route("/v1/work/scenarios/result", post(scenario_result::<B>))
        .route("/v1/work/triage", post(triage::<B>))
        .route("/v1/work/step", post(step::<B>))
        .route("/v1/work/edit", post(edit::<B>))
        .route("/v1/work/ask", post(ask::<B>))
        .route("/v1/work/answer", post(answer::<B>))
        .route("/v1/work/proposals/accept", post(accept::<B>))
        .route("/v1/work/proposals/edit", post(edit_proposal::<B>))
        .route("/v1/work/proposals/reject", post(reject::<B>))
        .route("/v1/work/features", post(features::create::<B>))
        .route("/v1/work/features/get", post(features::get::<B>))
        .route("/v1/work/features/mine", post(features::mine::<B>))
        .route("/v1/work/features/owner", post(features::owner::<B>))
        .route(
            "/v1/work/features/spec/link",
            post(features::link_spec::<B>),
        )
        .route(
            "/v1/work/features/spec/publish",
            post(features::publish::<B>),
        )
        .route(
            "/v1/work/features/plan/approve",
            post(features::approve_plan::<B>),
        )
        .route(
            "/v1/work/features/spec/copy",
            post(features::spec_copy::<B>),
        )
        .route("/v1/work/features/thread", post(features::thread::<B>))
        .route(
            "/v1/work/features/thread/resolve",
            post(features::resolve::<B>),
        )
        .route(
            "/v1/work/features/rulings/commit",
            post(features::commit::<B>),
        )
        .route(
            "/v1/work/features/rulings/supersede",
            post(features::supersede::<B>),
        )
        .route(
            "/v1/work/features/rulings/propose",
            post(features::propose::<B>),
        )
        .route(
            "/v1/work/features/proposals/accept",
            post(features::accept::<B>),
        )
        .route(
            "/v1/work/features/proposals/reject",
            post(features::reject::<B>),
        )
        .route("/v1/work/features/stale", post(features::stale::<B>))
        .route("/v1/work/features/budget", post(features::budget::<B>))
        .route("/v1/work/features/close", post(features::close::<B>))
        .route("/v1/work/features/reopen", post(features::reopen::<B>))
        .route("/v1/work/features/docs/get", post(features::docs_get::<B>))
        .route("/v1/work/features/docs/link", post(features::doc_link::<B>))
        .route("/v1/work/features/docs/save", post(saves::save::<B>))
        .route("/v1/work/features/docs/text", post(features::doc_text::<B>))
        .route(
            "/v1/work/features/docs/unlink",
            post(features::doc_unlink::<B>),
        )
        .route("/v1/work/features/docs/rel", post(features::doc_rel::<B>))
        .route(
            "/v1/work/features/docs/rel/remove",
            post(features::doc_rel_remove::<B>),
        )
        .route(
            "/v1/work/features/docs/items",
            post(features::item_doc::<B>),
        )
        .route(
            "/v1/work/features/docs/items/remove",
            post(features::item_doc_remove::<B>),
        )
        .route("/v1/work/features/edges/add", post(features::edge_add::<B>))
        .route(
            "/v1/work/features/edges/remove",
            post(features::edge_remove::<B>),
        )
        .route(
            "/v1/work/features/edges/dismiss",
            post(features::edge_dismiss::<B>),
        )
        .route(
            "/v1/work/features/edges/restore",
            post(features::edge_restore::<B>),
        )
        .route(
            "/v1/work/features/code/link",
            post(features::code_link::<B>),
        )
        .route(
            "/v1/work/features/code/unlink",
            post(features::code_unlink::<B>),
        )
        .route(
            "/v1/work/features/code/symbols",
            post(features::code_symbols::<B>),
        )
        .route(
            "/v1/work/features/code/slice",
            post(features::code_slice::<B>),
        )
        .route(
            "/v1/work/code/architecture",
            post(features::architecture::<B>),
        )
        .route(
            "/v1/work/code/architecture/history",
            post(features::architecture_history::<B>),
        )
        .route(
            "/v1/work/features/analysis/request",
            post(features::analysis_request::<B>),
        )
        .route(
            "/v1/work/features/analysis/accept",
            post(features::analysis_accept::<B>),
        )
        .route(
            "/v1/work/features/analysis/reject",
            post(features::analysis_reject::<B>),
        )
        .route(
            "/v1/work/features/rulings/writeback/retry",
            post(features::retry_writeback::<B>),
        )
        .route("/v1/work/logins", post(logins::map::<B>))
        .route("/v1/work/logins/remove", post(logins::remove::<B>))
        .route("/v1/work/logins/get", post(logins::list::<B>))
        .route(
            "/v1/work/proposals/undo-admission",
            post(undo_admission::<B>),
        )
        .route("/v1/work/questions/answer", post(person_answer::<B>))
        .route("/v1/work/note", post(note::<B>))
        .route("/v1/work/tier", post(tier::<B>))
        .route("/v1/work/close", post(close::<B>))
        .route("/v1/work/unlink", post(unlink::<B>))
        .route("/v1/work/relate", post(relate::<B>))
        .route("/v1/work/unrelate", post(unrelate::<B>))
        .route("/v1/work/budget", post(budget::<B>))
        .route(
            "/v1/work/workers",
            post(worker_start::<B>).get(worker_list::<B>),
        )
        .route("/v1/work/workers/stop", post(worker_stop::<B>))
        .route("/v1/work/workers/finish", post(worker_finish::<B>))
        .route("/v1/work/workers/alive", post(worker_alive::<B>))
        .route("/v1/work/prices", post(price::<B>))
        .route("/v1/work/rules", post(rules::<B>))
        .route("/v1/work/classify", post(classify::<B>))
        .route("/v1/work/rules/read", post(rules_read::<B>))
        .route("/v1/work/lanes", post(lanes::<B>))
        .route("/v1/work/review-checks", post(review_checks::<B>))
        .route("/v1/work/contenders", post(contenders::<B>))
        .route("/v1/work/retro", post(retro_set::<B>))
        .route("/v1/work/auto-merge", post(auto_merge_set::<B>))
        .route("/v1/work/verification", post(verification_set::<B>))
        .route("/v1/work/incidents", get(incidents::<B>))
        .route("/v1/work/structure", post(structure_approve::<B>))
        .route("/v1/work/incidents/settings", post(incident_settings::<B>))
        .route("/v1/work/line/stop", post(line_stop::<B>))
        .route("/v1/work/line/restart", post(line_restart::<B>))
        .route("/v1/work/line/settings", post(line_settings::<B>))
        .route("/v1/work/lines", get(lines::<B>))
        .route("/v1/work/architecture", post(architecture_ask::<B>))
        .route(
            "/v1/work/architecture/backfill",
            post(architecture_backfill::<B>).layer(DefaultBodyLimit::max(
                2 * crate::tracker::MAX_BACKFILL_BYTES + (256 << 10),
            )),
        )
        .route(
            "/v1/work/architecture/settings",
            post(architecture_set::<B>),
        )
        .route("/v1/work/retro/propose", post(retro_propose::<B>))
        .route("/v1/work/retro/accept", post(retro_accept::<B>))
        .route("/v1/work/retro/reject", post(retro_reject::<B>))
        .route("/v1/work/rulings", post(rulings::<B>))
        .route("/v1/work/rulings/propose", post(ruling_propose::<B>))
        .route("/v1/work/rulings/finding", post(ruling_finding::<B>))
        .route("/v1/work/docs", post(docs_read::<B>))
        .route("/v1/work/docs/propose", post(docs_propose::<B>))
        .route("/v1/work/flag", post(flag::<B>))
        .route("/v1/work/unflag", post(unflag::<B>))
        .route("/v1/work/retry", post(retry::<B>))
        .route("/v1/work/fix-check", post(fix_check::<B>))
        .route("/v1/work/fix-main", post(fix_main::<B>))
        .route("/v1/work/redo", post(redo::<B>))
        .route("/v1/work/snooze", post(snooze::<B>))
        .route("/v1/work/park", post(park::<B>))
        .route("/v1/work/unpark", post(unpark::<B>))
        .route("/v1/work/unblock", post(unblock::<B>))
        .route("/v1/work/block", post(block::<B>))
        .route("/v1/work/lift-block", post(lift_block::<B>))
        .route("/v1/work/lift-resource", post(lift_resource::<B>))
        .route("/v1/work/flakes", get(flakes::<B>).post(flake_set::<B>))
        .route("/v1/work/flakes/clear", post(flake_clear::<B>))
        .route("/v1/work/request-review", post(request_review::<B>))
        .route("/v1/work/request-changes", post(request_changes::<B>))
        .route("/v1/work/mark-merged", post(mark_merged::<B>))
        .route("/v1/work/rate-summary", post(rate_summary::<B>))
        .route("/v1/work/take", post(take::<B>))
        .route("/v1/work/reassign", post(reassign::<B>))
        .route("/v1/work/steer", post(steer::<B>))
        .route("/v1/work/queue", get(queue::<B>))
        .route("/v1/work/items", get(items::<B>))
        .route("/v1/work/agents", get(team_agents::<B>))
        .route("/v1/work/items/{item}", get(item::<B>))
        .route("/v1/work/items/{item}/history", get(history::<B>))
        .route("/v1/work/items/{item}/provenance", get(provenance::<B>))
        .route("/v1/work/items/{item}/retro", get(retro_read::<B>))
        .route("/v1/work/metrics/time-to-human", get(time_to_human::<B>))
        .route("/v1/work/metrics/summary-trust", get(summary_trust::<B>))
        .route("/v1/work/metrics/lanes", get(lane_metrics::<B>))
}

/// Serves `/v1/teams/{team}/<rest>` as `/v1/<rest>` in that team. Only the
/// work and ingest routes have a team form; the agent routes exist only here.
async fn in_team<B: Broker>(work: Router, app: Arc<App<B>>, req: Request) -> Response {
    // The raw path, so a percent-encoded segment reaches the inner route as sent.
    let path = req.uri().path().to_owned();
    let Some((team, rest)) = path
        .strip_prefix("/v1/teams/")
        .and_then(|p| p.split_once('/'))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if rest == "agents" || rest.starts_with("agents/") {
        let (team, rest) = (team.to_owned(), rest.to_owned());
        let method = req.method().clone();
        let started = std::time::Instant::now();
        let res = agents::route(app, &team, &rest, req).await;
        record_request(
            "/v1/teams/{team}/agents/{*rest}",
            method.as_str(),
            res.status(),
            started.elapsed(),
        );
        return res;
    }
    // `ingest/...` is the team form of the worker's own routes, below.
    if rest == "ingest" {
        let team = team.to_owned();
        let method = req.method().clone();
        let started = std::time::Instant::now();
        let res = agents::add_ingest(&app, &team, req).await;
        record_request(
            "/v1/teams/{team}/ingest",
            method.as_str(),
            res.status(),
            started.elapsed(),
        );
        return res;
    }
    if rest == "members" || rest.starts_with("members/") {
        let (team, rest) = (team.to_owned(), rest.to_owned());
        let method = req.method().clone();
        let started = std::time::Instant::now();
        let res = members::route(app, &team, &rest, req).await;
        record_request(
            "/v1/teams/{team}/members/{*rest}",
            method.as_str(),
            res.status(),
            started.elapsed(),
        );
        return res;
    }
    let head = rest.split('/').next().unwrap_or("");
    if matches!(
        head,
        "connections" | "sources" | "rule-templates" | "worker-keys"
    ) {
        let (team, rest) = (team.to_owned(), rest.to_owned());
        let method = req.method().clone();
        let started = std::time::Instant::now();
        let res = sources::route(app, &team, &rest, req).await;
        record_request(
            "/v1/teams/{team}/sources/{*rest}",
            method.as_str(),
            res.status(),
            started.elapsed(),
        );
        return res;
    }
    if !(rest.starts_with("work/") || rest.starts_with("ingest/")) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let target = match req.uri().query() {
        Some(q) => format!("/v1/{rest}?{q}"),
        None => format!("/v1/{rest}"),
    };
    let Ok(uri) = target.parse::<Uri>() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // A fresh request: the outer route's `team` and `rest` params sit in the
    // extensions, and axum adds the inner route's to them, so a `Path` there
    // would see three.
    let team = TeamPath(team.to_owned());
    let (parts, body) = req.into_parts();
    let mut req = Request::new(body);
    *req.method_mut() = parts.method;
    *req.uri_mut() = uri;
    *req.version_mut() = parts.version;
    *req.headers_mut() = parts.headers;
    req.extensions_mut().insert(team);
    match work.oneshot(req).await {
        Ok(res) => res,
        Err(never) => match never {},
    }
}

/// A JSON body, and the request key it carries, if any. The digest covers the
/// route and the rest of the body, so a key sent again with another body can be
/// told from a retry.
struct Keyed<T>(T, Option<RequestKey>);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for Keyed<T> {
    type Rejection = Response;

    async fn from_request(req: Request, state: &S) -> Result<Self, Response> {
        let route = req.uri().path().to_owned();
        let Json(mut body) = Json::<Value>::from_request(req, state)
            .await
            .map_err(IntoResponse::into_response)?;
        let key = match body.as_object_mut().and_then(|o| o.remove("request_key")) {
            None | Some(Value::Null) => None,
            Some(Value::String(k)) => Some(Key::new(k).map_err(|e| {
                reply(Err(Error::Invalid(format!(
                    "request_key: {e}; use letters, digits, - and _"
                ))))
            })?),
            Some(_) => {
                return Err(reply(Err(Error::Invalid(
                    "request_key must be a string".into(),
                ))));
            }
        };
        let req = key.map(|k| RequestKey::new(k, &route, &body));
        let typed = serde_json::from_value(body).map_err(|e| {
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("Failed to deserialize the JSON body into the target type: {e}"),
            )
                .into_response()
        })?;
        Ok(Self(typed, req))
    }
}

/// Who is calling and in which team, with the team's slot for the call. Taken
/// before the body is read, so an unknown token is refused first.
struct Call<B> {
    tracker: Tracker<B>,
    team: Arc<Team<B>>,
    teams: Arc<Teams<B>>,
    caller: Caller,
    /// A person's role on this call; none for an agent or ingest.
    granted: Option<roles::Granted>,
    /// The hash of the bearer token, which a worker's start binds it to.
    token: TokenHash,
    _slot: OwnedSemaphorePermit,
}

impl<B: Broker> FromRequestParts<Arc<App<B>>> for Call<B> {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App<B>>) -> Result<Self, Response> {
        let token = TokenHash::of(bearer(&parts.headers).unwrap_or_default());
        let mut found = match bearer(&parts.headers).map(|t| app.teams.who(t)) {
            Some(Ok(found)) => found,
            Some(Err(OrgUnavailable)) => return Err(org_unavailable()),
            None => Vec::new(),
        };
        if found.is_empty() {
            return Err(denied((
                StatusCode::UNAUTHORIZED,
                "unknown or missing token",
            )));
        }
        let (team, caller) = match parts.extensions.get::<TeamPath>() {
            // A team the token is not in answers as one that does not exist.
            Some(TeamPath(named)) => found
                .into_iter()
                .find(|(t, _)| t.name().as_str() == named)
                .ok_or_else(|| refused(StatusCode::NOT_FOUND, "no such team", "unknown_team"))?,
            None if found.len() > 1 => {
                return Err(refused(
                    StatusCode::BAD_REQUEST,
                    "this token is in more than one team; name the team in the path",
                    "team_required",
                ));
            }
            None => found.remove(0),
        };
        let Some(tracker) = team.tracker() else {
            let mut res = refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "the team is not serving; it is being started again",
                "team_unavailable",
            );
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
            return Err(res);
        };
        let Some(slot) = team.admit(parts.uri.path() == "/v1/work/next") else {
            let mut res = refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "the team has too many calls in flight",
                "team_busy",
            );
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            return Err(res);
        };
        // `roles::check` let this person in to this team, or nobody did: the
        // org may have changed between its look at the token and this one.
        let granted = parts.extensions.get::<roles::Granted>().cloned();
        if let Caller::Person(p) = &caller
            && !granted
                .as_ref()
                .is_some_and(|g| g.person == *p && g.team == *team.name())
        {
            return Err(refused(
                StatusCode::FORBIDDEN,
                "this call is for a person of the team",
                "not_a_team_person",
            ));
        }
        Ok(Self {
            tracker,
            team,
            teams: app.teams.clone(),
            caller,
            granted,
            token,
            _slot: slot,
        })
    }
}

impl<B> Call<B> {
    fn tracker(&self) -> &Tracker<B> {
        &self.tracker
    }

    fn agent(&self) -> Result<AgentName, Denied> {
        match &self.caller {
            Caller::Agent(a) => Ok(a.clone()),
            Caller::Person(_) | Caller::Ingest(_) => {
                Err((StatusCode::FORBIDDEN, "this call is for an agent's token"))
            }
        }
    }

    /// Runs a write under the caller's request key, if it sent one.
    async fn keyed(
        &self,
        req: Option<RequestKey>,
        write: impl Future<Output = Result<Value, Error>>,
    ) -> Result<Value, Error>
    where
        B: Broker,
    {
        let (actor, by) = match &self.caller {
            Caller::Agent(a) => (
                Actor::Agent,
                Key::new(a.as_str()).expect("an agent name is a key"),
            ),
            Caller::Person(p) => (Actor::Person, p.clone()),
            Caller::Ingest(_) => return write.await,
        };
        self.tracker.keyed(actor, &by, req, write).await
    }

    fn person(&self) -> Result<Key, Denied> {
        match &self.caller {
            Caller::Person(p) => Ok(p.clone()),
            Caller::Agent(_) | Caller::Ingest(_) => {
                Err((StatusCode::FORBIDDEN, "this call is for a person's token"))
            }
        }
    }
}

/// The person's teams and their role in each, with the repos a role is
/// narrowed to. A team where they hold no role is left out.
async fn me<B: Broker>(State(app): State<Arc<App<B>>>, headers: HeaderMap) -> Response {
    let token = bearer(&headers).unwrap_or_default();
    let found = match app.teams.who(token) {
        Ok(found) => found,
        Err(OrgUnavailable) => return org_unavailable(),
    };
    let Some((_, first)) = found.first() else {
        return denied((StatusCode::UNAUTHORIZED, "unknown or missing token"));
    };
    let Caller::Person(person) = first else {
        return denied((StatusCode::FORBIDDEN, "this call is for a person's token"));
    };
    let mut org_admin = app.teams.org_admin(token).is_some();
    let mut teams: Vec<Value> = Vec::new();
    for (t, _) in &found {
        let Some((role, repos)) = roles::member_role(&app.teams, t, token, person) else {
            continue;
        };
        org_admin |= role == Role::OrgAdmin;
        // An org admin is an admin of the team; `org_admin` says the rest.
        let role = role.min(Role::Admin);
        // Null while the team is not serving, like its other calls answer 503.
        let limit = t.tracker().map(|tr| tr.review_limit());
        let format = match t.tracker() {
            Some(tr) => Some(tr.log_format().await),
            None => None,
        };
        let mut team = json!({
            "team": t.name(), "role": role, "review_limit": limit, "log_format": format,
        });
        if !repos.is_empty() {
            team["repos"] = json!(repos);
        }
        teams.push(team);
    }
    Json(json!({
        "person": person, "org_admin": org_admin, "teams": teams,
        "current_format": kbl_core::work::FORMAT,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct NextBody {
    wait_seconds: Option<u64>,
    /// Reviewer tiers the agent takes reviews of.
    #[serde(default)]
    review_tiers: Vec<String>,
    #[serde(flatten)]
    filter: FilterBody,
}

/// What a caller narrows `work_next` and `work_peek` to.
#[derive(Deserialize, Default)]
struct FilterBody {
    /// Kinds of work to take, such as `triage` or `fix`.
    #[serde(default)]
    kinds: Vec<String>,
    /// Priority tiers to take, 0 the highest.
    #[serde(default)]
    tiers: Vec<u8>,
    /// Only work that lands in this repo, as `owner/name`.
    repo: Option<String>,
    /// Roots whose work is not taken.
    #[serde(default)]
    exclude_roots: Vec<ItemId>,
    /// What the caller can do now; work that needs more is not handed out.
    #[serde(default)]
    capabilities: Vec<String>,
    /// The fit row a supervised worker is held to.
    #[serde(default)]
    fit_hold: Option<FitHold>,
    /// The work procedure the client attaches to each kind, recorded on the claim.
    #[serde(default)]
    procedures: BTreeMap<String, ProcedureRef>,
    #[serde(flatten)]
    facets: Facets,
}

impl FilterBody {
    fn parse(&self) -> Result<Filter, Error> {
        Filter::parse(
            &self.kinds,
            &self.tiers,
            self.repo.as_deref(),
            &self.exclude_roots,
        )?
        .with_facets(self.facets.clone())?
        .with_capabilities(self.capabilities.clone())?
        .with_procedures(&self.procedures)
        .map(|f| f.with_fit(self.fit_hold.clone()))
    }
}

#[derive(Deserialize)]
struct PeekBody {
    /// How many items to list; default 10.
    limit: Option<usize>,
    #[serde(default)]
    review_tiers: Vec<String>,
    #[serde(flatten)]
    filter: FilterBody,
}

#[derive(Deserialize)]
struct ItemBody {
    item: ItemId,
}

#[derive(Deserialize)]
struct SnoozeBody {
    item: ItemId,
    until_ms: u64,
}

#[derive(Deserialize)]
struct BlockBody {
    item: ItemId,
    #[serde(default)]
    until_ms: Option<u64>,
    #[serde(default)]
    resource: Option<String>,
    reason: String,
}

#[derive(Deserialize)]
struct ReviewBody {
    item: ItemId,
    reviewer: String,
}

#[derive(Deserialize)]
struct ReassignBody {
    item: ItemId,
    to: Option<Assignee>,
}

#[derive(Deserialize)]
struct SteerBody {
    item: ItemId,
    attempt: u32,
    text: Content,
}

#[derive(Deserialize)]
struct RedoBody {
    item: ItemId,
    from_attempt: u32,
    at: u64,
    #[serde(default)]
    note: Option<u64>,
}

#[derive(Deserialize)]
struct RateBody {
    item: ItemId,
    attempt: u32,
    accurate: bool,
}

#[derive(Deserialize)]
struct UnblockBody {
    item: ItemId,
    to: ItemId,
}

#[derive(Deserialize)]
struct ExtendBody {
    item: ItemId,
    /// What each model used since the claim or its last ask, the whole so
    /// far. From format 41 the tracker charges the rise over the last report.
    #[serde(default)]
    usage: Option<Vec<Usage>>,
}

#[derive(Deserialize)]
struct CompleteBody {
    item: ItemId,
    /// The attempt the claim was on, from the claim's reply. With it a retry
    /// after the record landed answers `replayed: true`.
    attempt: Option<u32>,
    /// The offset of the claim's `claimed` record, from the claim's reply. It
    /// names the claim exactly, and wins over `attempt`.
    claim: Option<u64>,
    /// What each model used during the attempt; the tracker prices it.
    #[serde(default)]
    usage: Vec<Usage>,
    /// Replaced by `usage`: refused, so an agent built for it learns why.
    cost_micros: Option<u64>,
    /// Workflow runs the item waits on before it moves on.
    #[serde(default)]
    runs: Vec<kbl_core::work::RunWanted>,
}

#[derive(Deserialize)]
struct ReleaseBody {
    item: ItemId,
    /// The attempt the claim was on, from the claim's reply. With it a retry
    /// after the record landed answers `replayed: true`.
    attempt: Option<u32>,
    /// The offset of the claim's `claimed` record, from the claim's reply. It
    /// names the claim exactly, and wins over `attempt`.
    claim: Option<u64>,
    reason: Option<String>,
    /// `failed` (the default), `waits_on_person` or `waits_on_outside`.
    #[serde(default)]
    why: Option<ReleaseWhy>,
    /// What each model used during the attempt; the tracker prices it.
    #[serde(default)]
    usage: Vec<Usage>,
    /// Replaced by `usage`: refused, so an agent built for it learns why.
    cost_micros: Option<u64>,
}

#[derive(Deserialize)]
struct GiveUpBody {
    item: ItemId,
    /// The attempt the claim was on, from the claim's reply. With it a retry
    /// after the record landed answers `replayed: true`.
    attempt: Option<u32>,
    /// The offset of the claim's `claimed` record, from the claim's reply. It
    /// names the claim exactly, and wins over `attempt`.
    claim: Option<u64>,
    reason: String,
    /// What each model used during the attempt; the tracker prices it.
    #[serde(default)]
    usage: Vec<Usage>,
    /// Replaced by `usage`: refused, so an agent built for it learns why.
    cost_micros: Option<u64>,
}

fn claim_of(claim: Option<u64>, attempt: Option<u32>) -> Option<Which> {
    claim.map(Which::Claim).or(attempt.map(Which::Attempt))
}

/// The usage a claim end reports. A cost above 0 is refused rather than
/// dropped, so an agent still sending one is told what to send instead. An
/// older `kbl-mcp` always sends 0, which passes and is charged the floor.
fn usage_of(usage: Vec<Usage>, cost_micros: Option<u64>) -> Result<Vec<Usage>, Error> {
    match cost_micros {
        None | Some(0) => Ok(usage),
        Some(_) => Err(Error::Invalid(
            "cost_micros is no longer read: report `usage`, one entry per model, and the tracker prices it".into(),
        )),
    }
}

#[derive(Deserialize)]
struct PriceBody {
    model: String,
    unit: PriceUnit,
    price_micros: u64,
    effective_from_ms: Option<u64>,
    as_of: Option<String>,
    /// What the caller saw: the price this one replaces, or `{"none": true}`
    /// for no price in effect. Refused as `price_changed` when it is not what
    /// is in effect. Absent means no check.
    expected_price: Option<ExpectedPriceBody>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ExpectedPriceBody {
    Seen(SeenPrice),
    None(#[allow(dead_code)] NoPrice),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeenPrice {
    price_micros: u64,
    /// When that price took effect, in milliseconds.
    since_ms: u64,
}

/// `{"none": true}`. A named field, and only `true` is accepted, so no price
/// read wrongly or left out turns into "expect none".
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoPrice {
    #[serde(deserialize_with = "only_true")]
    #[allow(dead_code)]
    none: bool,
}

fn only_true<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    if bool::deserialize(d)? {
        Ok(true)
    } else {
        Err(serde::de::Error::custom("none must be true"))
    }
}

#[derive(Deserialize)]
struct RecordBody {
    record: WorkRecord,
}

#[derive(Deserialize)]
struct PostBody {
    /// The item the agent holds.
    item: ItemId,
    /// The attempt the claim was on, from the claim's reply. With it a retry
    /// after the record landed answers `replayed: true`.
    attempt: Option<u32>,
    /// The offset of the claim's `claimed` record, from the claim's reply. It
    /// names the claim exactly, and wins over `attempt`.
    claim: Option<u64>,
    key: Key,
    work: String,
    #[serde(default)]
    title: String,
    /// For `prerequisite`: where the new work belongs.
    target_source: Option<String>,
    target_repo: Option<String>,
    /// For `prerequisite`: why the held item cannot go on without it.
    why: Option<Content>,
    #[serde(default)]
    evidence: Vec<Evidence>,
    /// For `prerequisite`: an item that exists already, instead of a new one.
    existing: Option<ItemId>,
    /// For `prerequisite`: `merged` (default) or `released`.
    #[serde(default)]
    done_when: DoneWhen,
    /// What the attempt cost so far.
    /// What each model used during the attempt; the tracker prices it.
    #[serde(default)]
    usage: Vec<Usage>,
    /// Replaced by `usage`: refused, so an agent built for it learns why.
    cost_micros: Option<u64>,
}

#[derive(Deserialize)]
struct LinkBody {
    item: ItemId,
    to: ItemId,
}

#[derive(Deserialize)]
struct ContextAddBody {
    item: ItemId,
    entry: Key,
    text: Content,
}

#[derive(Deserialize)]
struct ProgressBody {
    item: ItemId,
    note: Content,
    branch: Option<String>,
    pr: Option<String>,
}

#[derive(Deserialize)]
struct DecideBody {
    item: ItemId,
    phase: Phase,
    so_far: String,
    #[serde(default)]
    question: String,
    #[serde(default)]
    options: Vec<String>,
    #[serde(default)]
    chosen: String,
    why: String,
    commit: String,
    #[serde(default)]
    evidence: Vec<Evidence>,
    #[serde(default)]
    revert_check: Option<RevertCheck>,
    #[serde(default)]
    assumed: bool,
}

#[derive(Deserialize)]
struct FindingBody {
    item: ItemId,
    severity: Severity,
    file: String,
    line: u32,
    title: String,
    scenario: String,
    verdict: FindingVerdict,
}

/// A fix root to try `n` times, and the reviewer tier that picks the best.
/// Format 51.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContendersBody {
    item: ItemId,
    n: u8,
    /// Left out, the final review's tier.
    #[serde(default)]
    tier: Option<String>,
}

/// The contender a select review picks, and why. Format 51.
#[derive(Deserialize)]
struct SelectBody {
    item: ItemId,
    winner: ItemId,
    why: String,
}

#[derive(Deserialize)]
struct VerdictBody {
    item: ItemId,
    verdict: MergeVerdict,
    why: String,
    /// The head commit the review read. Left out, the one CI last settled on.
    #[serde(default)]
    head: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenariosBody {
    /// A root, or a feature.
    item: ItemId,
    /// Each with a short `name` and its `text`. Empty clears them.
    scenarios: Vec<kbl_core::work::Holdout>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenarioResultBody {
    item: ItemId,
    /// The head commit the scenario ran on: the verify item's own.
    head: String,
    scenario: String,
    result: kbl_core::work::ScenarioResult,
    #[serde(default)]
    note: String,
    #[serde(default)]
    url: String,
}

#[derive(Deserialize)]
struct StepBody {
    item: ItemId,
    command: String,
    exit_code: i32,
    output: Content,
}

#[derive(Deserialize)]
struct EditBody {
    item: ItemId,
    file: String,
    hunk: Content,
    decision: u64,
}

#[derive(Deserialize)]
struct AnswerBody {
    item: ItemId,
    /// The offset of the question. A person's answer defaults to the open one.
    question: Option<u64>,
    /// Free text, kept as written. Empty when `chosen` names an option.
    #[serde(default = "no_text")]
    text: Content,
    /// One of the question's options.
    chosen: Option<String>,
    /// The work belongs in another repo. Only a person may say so.
    moves_to: Option<MovesTo>,
    #[serde(default)]
    evidence: Vec<Evidence>,
}

#[derive(Deserialize)]
struct MovesTo {
    source: String,
    repo: String,
    title: String,
}

fn no_text() -> Content {
    Content::Text(String::new())
}

#[derive(Deserialize)]
struct AcceptBody {
    item: ItemId,
    tier: Option<u8>,
}

#[derive(Deserialize)]
struct EditProposalBody {
    item: ItemId,
    title: Option<String>,
    tier: Option<u8>,
    /// Replaces triage's dependencies. Needs `proposal` and format 17.
    depends_on: Option<Vec<ItemId>>,
    /// Replaces triage's split titles. Needs `proposal` and format 17.
    split: Option<Vec<String>>,
    /// The offset of triage's answer the person read, as the item's `proposal.at`.
    proposal: Option<u64>,
}

#[derive(Deserialize)]
struct NoteBody {
    item: ItemId,
    /// The path it steers; none for the item as a whole.
    attempt: Option<u32>,
    #[serde(default = "a_note")]
    input: HumanKind,
    text: Content,
    /// The file a review comment is about. Format 63.
    #[serde(default)]
    file: Option<String>,
}

fn a_note() -> HumanKind {
    HumanKind::Note
}

#[derive(Deserialize)]
struct TierBody {
    item: ItemId,
    tier: u8,
}

#[derive(Deserialize)]
struct CloseBody {
    item: ItemId,
    #[serde(default = "dismissed")]
    why: CloseWhy,
}

fn dismissed() -> CloseWhy {
    CloseWhy::Dismissed
}

#[derive(Deserialize)]
struct BudgetBody {
    root: ItemId,
    items_left: u32,
    max_depth: u8,
    cost_left_micros: u64,
    redos_per_item: u8,
    #[serde(default)]
    asks: Option<u32>,
}

#[derive(Deserialize)]
struct RulesBody {
    source: String,
    repo: String,
    root: Option<ItemId>,
    text: Option<String>,
    checks: Option<Vec<String>>,
    /// The values triage may classify with, for this repo or root.
    #[serde(default)]
    vocabulary: Option<kbl_core::work::Vocabulary>,
    /// The CI check that runs each of `checks`, by command. The fold checks the names.
    #[serde(default)]
    ci: Option<std::collections::BTreeMap<String, String>>,
}

/// A repo's risk lane rules. An empty `rules` with no `default` removes them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LanesBody {
    source: String,
    repo: String,
    #[serde(default)]
    rules: Vec<kbl_core::work::LaneRule>,
    /// The lane of a path no rule matches; `high` when left out.
    #[serde(default)]
    default: Option<kbl_core::work::Lane>,
}

/// A repo's review checks. An empty `checks` removes them. Format 47.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewChecksBody {
    source: String,
    repo: String,
    #[serde(default)]
    checks: Vec<kbl_core::work::ReviewCheck>,
}

/// A repo's retro threshold, or its retros turned off. Format 40.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetroSetBody {
    source: String,
    repo: String,
    /// Signals before a retro opens; the default when left out.
    #[serde(default)]
    threshold: Option<u32>,
    #[serde(default)]
    off: bool,
    /// Review comments about one concern that open a retro on their own;
    /// the default when left out. Format 63.
    #[serde(default)]
    comments: Option<u32>,
}

/// A person turns auto-merge on or off for a repo. Format 57.
/// A person approves links between components a request adds. Format 61.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StructureBody {
    item: ItemId,
    edges: Vec<kbl_core::architecture::Edge>,
    why: String,
}

/// A person approves the links between components that a root's request
/// adds, so it may be merged once the rest is ready.
async fn structure_approve<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<StructureBody>,
) -> Response {
    let record = WorkRecord::StructureApproved {
        item: b.item,
        edges: b.edges,
        why: b.why,
    };
    as_person(&call, rk, record).await
}

/// A person sets a repo's suspect window for incidents. Format 60.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IncidentSettingsBody {
    source: String,
    repo: String,
    window_hours: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AutoMergeBody {
    source: String,
    repo: String,
    on: bool,
}

/// A person sets which lanes' requests in a repo need CI to confirm their
/// tests. Format 66.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerificationBody {
    source: String,
    repo: String,
    #[serde(default)]
    revert: Option<RevertBody>,
    #[serde(default)]
    mutation: Option<MutationBody>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RevertBody {
    /// Medium and high when left out.
    #[serde(default)]
    lanes: Option<Vec<kbl_core::work::Lane>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MutationBody {
    check: String,
    /// High when left out.
    #[serde(default)]
    lanes: Option<Vec<kbl_core::work::Lane>>,
}

/// A person asks for a fix of an item's failed check. Format 64.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixCheckBody {
    item: ItemId,
    #[serde(default)]
    note: Option<Content>,
}

/// A person asks for a fix of a repo's red default branch. Format 64.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixMainBody {
    source: String,
    repo: String,
    #[serde(default)]
    note: Option<Content>,
}

/// A person stops a repo's line. Format 56.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LineStopBody {
    source: String,
    repo: String,
    reason: String,
    /// The item that fixes the cause; it stays claimable.
    #[serde(default)]
    fix: Option<ItemId>,
}

/// A person restarts a repo's line. Format 56.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LineRestartBody {
    source: String,
    repo: String,
    why: String,
}

/// A person sets whether a red default branch stops a repo's line. Format 56.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LineSettingsBody {
    source: String,
    repo: String,
    on_main_red: bool,
}

/// A person asks for a review of a repo's architecture files. Format 54.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchitectureAskBody {
    source: String,
    repo: String,
}

/// A person sets how often a repo's architecture files are swept, or turns
/// the station off for it. Format 54.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchitectureSetBody {
    source: String,
    repo: String,
    /// Days between sweeps; the default when left out.
    #[serde(default)]
    every_days: Option<u32>,
    #[serde(default)]
    off: bool,
}

/// The one change the holder of a retro proposes. Format 40.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetroProposeBody {
    item: ItemId,
    change: kbl_core::work::RetroChange,
    why: String,
    signals: Vec<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetroRejectBody {
    item: ItemId,
    #[serde(default)]
    reason: String,
}

#[derive(Deserialize)]
struct ClassifyBody {
    item: ItemId,
    #[serde(default)]
    item_type: Option<String>,
    #[serde(default)]
    area: Option<String>,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    needs: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct ResourceBody {
    resource: String,
}

#[derive(Deserialize)]
struct FlakeBody {
    flake: Key,
    check: String,
    #[serde(default)]
    pattern: Option<String>,
    issue: String,
}

#[derive(Deserialize)]
struct FlakeClearBody {
    flake: Key,
}

async fn next<B: Broker>(call: Call<B>, Json(body): Json<NextBody>) -> Response {
    let agent = match call.agent() {
        Ok(a) => a,
        Err(d) => return denied(d),
    };
    let wait = body
        .wait_seconds
        .map_or(Duration::from_secs(10), Duration::from_secs);
    let filter = match body.filter.parse() {
        Ok(f) => f,
        Err(e) => return reply(Err(e)),
    };
    reply(
        call.tracker()
            .next_filtered(&agent, wait, &body.review_tiers, &filter)
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerStartBody {
    worker: String,
    #[serde(default)]
    vendor: Option<String>,
    #[serde(default)]
    profile: Option<String>,
    #[serde(default)]
    model: Option<String>,
    /// The project the worker may take work in, and only there.
    #[serde(default)]
    project: Option<Target>,
    /// Where the supervisor runs the worker, such as a container (format 39).
    #[serde(default)]
    environment: Option<WorkerEnvironment>,
    /// Answer a one-time code instead of the token, for a hook to pass on.
    #[serde(default)]
    exchange: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerExchangeBody {
    code: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerFinishBody {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerAliveBody {
    workers: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerStopBody {
    worker: Key,
}

/// A supervisor's agent token registers a worker and gets its token back once.
async fn worker_start<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Keyed(b, rk): Keyed<WorkerStartBody>,
) -> Response {
    let sup = match call.agent() {
        Ok(a) => a,
        Err(d) => return denied(d),
    };
    // No agent name has a `-`, so this name can never be an agent's.
    let worker = match AgentName::agent_or_worker(&b.worker) {
        Ok(w) if w.supervisor() == Some(sup.as_str()) => w,
        _ => {
            return reply(Err(Error::Invalid(format!(
                "a worker's name is `{sup}-` and a suffix of letters, digits and _"
            ))));
        }
    };
    let new = NewWorker {
        worker,
        vendor: b.vendor,
        profile: b.profile,
        model: b.model,
        project: b.project,
        environment: b.environment,
    };
    let token = call.token.clone();
    let started = call
        .keyed(rk, call.tracker().start_worker(&sup, &token, new))
        .await;
    if !b.exchange {
        return reply(started);
    }
    // The token stays here; the hook only ever sees the code.
    let mut started = match started {
        Ok(v) => v,
        Err(e) => return reply(Err(e)),
    };
    let token = match started.as_object_mut().and_then(|o| o.remove("token")) {
        Some(Value::String(t)) => t,
        _ => return reply(Ok(started)),
    };
    // A replay would put a second code on a token whose first code may be
    // out already, so it gets none.
    if started["replayed"] == json!(true) {
        return reply(Err(Error::Refused {
            why: "replayed_exchange".into(),
        }));
    }
    let worker = started["worker"].as_str().unwrap_or_default().to_owned();
    match app.codes.issue(&worker, token, std::time::Instant::now()) {
        Some(code) => {
            started["code"] = json!(code);
            started["code_ttl_s"] = json!(exchange::CODE_TTL.as_secs());
            reply(Ok(started))
        }
        None => reply(Err(Error::Unavailable(
            "too many worker codes are waiting; try again later".into(),
        ))),
    }
}

/// A hosted worker trades its one-time code for its token. The code is the
/// credential, so this route takes no bearer.
async fn worker_exchange<B: Broker>(
    State(app): State<Arc<App<B>>>,
    Json(b): Json<WorkerExchangeBody>,
) -> Response {
    match app.codes.redeem(&b.code, std::time::Instant::now()) {
        Some((worker, token)) => Json(json!({ "worker": worker, "token": token })).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no such code, or it was used or ran out" })),
        )
            .into_response(),
    }
}

/// A supervisor stops one of its workers; a person may stop any.
async fn worker_stop<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<WorkerStopBody>) -> Response {
    let (actor, by) = match &call.caller {
        Caller::Agent(a) => (
            Actor::Agent,
            Key::new(a.as_str()).expect("an agent name is a key"),
        ),
        Caller::Person(p) => (Actor::Person, p.clone()),
        Caller::Ingest(_) => {
            return denied((
                StatusCode::FORBIDDEN,
                "this call is for an agent or a person",
            ));
        }
    };
    reply(
        call.keyed(rk, call.tracker().stop_worker(actor, by, b.worker))
            .await,
    )
}

/// A worker, with its own token, reports it is done. A plain agent has no
/// worker to finish, and nobody finishes a worker for it.
async fn worker_finish<B: Broker>(
    call: Call<B>,
    Keyed(_, rk): Keyed<WorkerFinishBody>,
) -> Response {
    let worker = match call.agent() {
        Ok(a) if a.supervisor().is_some() => a,
        Ok(_) => return denied((StatusCode::FORBIDDEN, "this call is for a worker's token")),
        Err(d) => return denied(d),
    };
    reply(call.keyed(rk, call.tracker().finish_worker(&worker)).await)
}

/// A supervisor says which of its workers' processes are still running. A
/// worker has no workers to vouch for.
async fn worker_alive<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<WorkerAliveBody>) -> Response {
    let sup = match call.agent() {
        Ok(a) if a.supervisor().is_none() => a,
        Ok(_) => {
            return denied((
                StatusCode::FORBIDDEN,
                "this call is for a supervisor's token",
            ));
        }
        Err(d) => return denied(d),
    };
    reply(
        call.keyed(rk, call.tracker().workers_alive(&sup, b.workers))
            .await,
    )
}

/// An agent sees the workers it started; a person sees every worker.
async fn worker_list<B: Broker>(call: Call<B>) -> Response {
    let sup = match &call.caller {
        Caller::Agent(a) => Some(Key::new(a.as_str()).expect("an agent name is a key")),
        Caller::Person(_) => None,
        Caller::Ingest(_) => {
            return denied((
                StatusCode::FORBIDDEN,
                "this call is for an agent or a person",
            ));
        }
    };
    reply(Ok(call.tracker().workers(sup.as_ref()).await))
}

async fn peek<B: Broker>(call: Call<B>, Json(body): Json<PeekBody>) -> Response {
    let agent = match call.agent() {
        Ok(a) => a,
        Err(d) => return denied(d),
    };
    let filter = match body.filter.parse() {
        Ok(f) => f,
        Err(e) => return reply(Err(e)),
    };
    reply(
        call.tracker()
            .peek(
                &agent,
                body.limit.unwrap_or(10),
                &body.review_tiers,
                &filter,
            )
            .await,
    )
}

async fn extend<B: Broker>(call: Call<B>, Json(body): Json<ExtendBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(call.tracker().extend_with(&a, &body.item, body.usage).await),
        Err(d) => denied(d),
    }
}

async fn complete<B: Broker>(call: Call<B>, Json(body): Json<CompleteBody>) -> Response {
    let usage = match usage_of(body.usage, body.cost_micros) {
        Ok(u) => u,
        Err(e) => return reply(Err(e)),
    };
    match call.agent() {
        Ok(a) => reply(
            call.tracker()
                .complete_on_runs(
                    &a,
                    &body.item,
                    claim_of(body.claim, body.attempt),
                    usage,
                    body.runs,
                )
                .await,
        ),
        Err(d) => denied(d),
    }
}

async fn release<B: Broker>(call: Call<B>, Json(body): Json<ReleaseBody>) -> Response {
    let usage = match usage_of(body.usage, body.cost_micros) {
        Ok(u) => u,
        Err(e) => return reply(Err(e)),
    };
    match call.agent() {
        Ok(a) => reply(
            call.tracker()
                .release(
                    &a,
                    &body.item,
                    claim_of(body.claim, body.attempt),
                    body.reason,
                    body.why,
                    usage,
                )
                .await,
        ),
        Err(d) => denied(d),
    }
}

async fn give_up<B: Broker>(call: Call<B>, Json(body): Json<GiveUpBody>) -> Response {
    let usage = match usage_of(body.usage, body.cost_micros) {
        Ok(u) => u,
        Err(e) => return reply(Err(e)),
    };
    match call.agent() {
        Ok(a) => reply(
            call.tracker()
                .give_up(
                    &a,
                    &body.item,
                    claim_of(body.claim, body.attempt),
                    body.reason,
                    usage,
                )
                .await,
        ),
        Err(d) => denied(d),
    }
}

async fn records<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Keyed(body, rk): Keyed<RecordBody>,
) -> Response {
    // The fold cannot tell an owner or decider from any other person. The
    // feature routes check roles; here only an org admin writes feature records.
    let org_admin = bearer(&headers).is_some_and(|t| call.teams.org_admin(t).is_some());
    if feature_record(&body.record) && !org_admin {
        return refused(
            StatusCode::FORBIDDEN,
            "only an org admin writes feature records here",
            "org_admin_only",
        );
    }
    if call.granted.as_ref().is_some_and(|g| g.role < Role::Admin) {
        return reply(Err(Error::Forbidden {
            why: roles::why(Role::Admin).into(),
        }));
    }
    as_person(&call, rk, body.record).await
}

/// The records of a feature space, and a `proposed` that would make a feature.
fn feature_record(record: &WorkRecord) -> bool {
    matches!(
        record,
        WorkRecord::FeatureCreated { .. }
            | WorkRecord::FeatureOwnerSet { .. }
            | WorkRecord::SpecLinked { .. }
            | WorkRecord::SpecPublished { .. }
            | WorkRecord::PlanApproved { .. }
            | WorkRecord::ThreadEntry { .. }
            | WorkRecord::ThreadResolved { .. }
            | WorkRecord::RulingCommitted { .. }
            | WorkRecord::ItemMarkedStale { .. }
            | WorkRecord::FeatureBudgetRaised { .. }
            | WorkRecord::RulingProposed { .. }
            | WorkRecord::SpecFetched { .. }
            | WorkRecord::ProposalSourceChanged { .. }
            | WorkRecord::WritebackPosted { .. }
            | WorkRecord::WritebackFailed { .. }
            | WorkRecord::WritebackRetried { .. }
            | WorkRecord::ProposalAccepted { .. }
            | WorkRecord::ProposalRejected { .. }
            | WorkRecord::LoginChallenge { .. }
            | WorkRecord::LoginMapped { .. }
            | WorkRecord::LoginUnmapped { .. }
            | WorkRecord::DecideHandled { .. }
            | WorkRecord::CommandsRead { .. }
            | WorkRecord::FeatureClosed { .. }
            | WorkRecord::FeatureReopened { .. }
            | WorkRecord::DocLinked { .. }
            | WorkRecord::DocUnlinked { .. }
            | WorkRecord::DocRelAdded { .. }
            | WorkRecord::DocRelRemoved { .. }
            | WorkRecord::ItemDocLinked { .. }
            | WorkRecord::ItemDocUnlinked { .. }
            | WorkRecord::EdgeAdded { .. }
            | WorkRecord::EdgeRemoved { .. }
            | WorkRecord::DependencyDismissed { .. }
            | WorkRecord::DependencyRestored { .. }
            | WorkRecord::AnalysisRequested { .. }
            | WorkRecord::AnalysisProposed { .. }
            | WorkRecord::AnalysisAccepted { .. }
            | WorkRecord::AnalysisRejected { .. }
            | WorkRecord::DocRead { .. }
            | WorkRecord::ScenariosSet { .. }
            | WorkRecord::DocSaveRequested { .. }
            | WorkRecord::DocSaved { .. }
            | WorkRecord::DocSaveFailed { .. }
            | WorkRecord::DocPrRead { .. }
            | WorkRecord::Proposed {
                work: WorkKind::Feature | WorkKind::Rework | WorkKind::Analysis,
                ..
            }
    )
}

async fn work_post<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<PostBody>) -> Response {
    let a = match call.agent() {
        Ok(a) => a,
        Err(d) => return denied(d),
    };
    if b.work == "prerequisite" {
        // Its retry is replayed by the claim, and its reply says whether the claim goes on.
        if rk.is_some() {
            return reply(Err(Error::Invalid(
                "a prerequisite is retried by its claim; send no request_key".into(),
            )));
        }
        let usage = match usage_of(b.usage, b.cost_micros) {
            Ok(u) => u,
            Err(e) => return reply(Err(e)),
        };
        let which = match (b.existing, b.target_source, b.target_repo, b.why) {
            (Some(id), None, None, None) if b.title.is_empty() => Prereq::Existing(id),
            (None, Some(source), Some(repo), Some(why)) => Prereq::New {
                target: Target { source, repo },
                title: b.title,
                why,
                evidence: b.evidence,
            },
            _ => {
                return reply(Err(Error::Invalid(
                    "a prerequisite names either `existing`, or a target_source, target_repo, title and why".into(),
                )));
            }
        };
        return reply(
            call.tracker()
                .prerequisite(
                    &a,
                    &b.item,
                    claim_of(b.claim, b.attempt),
                    b.key,
                    which,
                    b.done_when,
                    usage,
                )
                .await,
        );
    }
    let kind = match Post::parse(&b.work) {
        Ok(k) => k,
        Err(e) => return reply(Err(e)),
    };
    reply(
        call.keyed(rk, call.tracker().post(&a, &b.item, b.key, kind, b.title))
            .await,
    )
}

async fn link<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<LinkBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(rk, call.tracker().link(&a, &b.item, &b.to))
                .await,
        ),
        Err(d) => denied(d),
    }
}

async fn context_read<B: Broker>(call: Call<B>, Json(b): Json<ItemBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(call.tracker().context_read(&a, &b.item).await),
        Err(d) => denied(d),
    }
}

async fn context_add<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ContextAddBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(rk, call.tracker().context_add(&a, &b.item, b.entry, b.text))
                .await,
        ),
        Err(d) => denied(d),
    }
}

async fn progress<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ProgressBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(
                rk,
                call.tracker().progress(&a, &b.item, b.note, b.branch, b.pr),
            )
            .await,
        ),
        Err(d) => denied(d),
    }
}

async fn decide<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<DecideBody>) -> Response {
    let a = match call.agent() {
        Ok(a) => a,
        Err(d) => return denied(d),
    };
    let d = Decide {
        phase: b.phase,
        so_far: b.so_far,
        question: b.question,
        options: b.options,
        chosen: b.chosen,
        why: b.why,
        commit: b.commit,
        evidence: b.evidence,
        revert_check: b.revert_check,
        assumed: b.assumed,
    };
    reply(call.keyed(rk, call.tracker().decide(&a, &b.item, d)).await)
}

async fn finding<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<FindingBody>) -> Response {
    let a = match call.agent() {
        Ok(a) => a,
        Err(d) => return denied(d),
    };
    let f = NewFinding {
        severity: b.severity,
        file: b.file,
        line: b.line,
        title: b.title,
        scenario: b.scenario,
        verdict: b.verdict,
    };
    reply(call.keyed(rk, call.tracker().finding(&a, &b.item, f)).await)
}

async fn review_verdict<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<VerdictBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(
                rk,
                call.tracker()
                    .review_verdict(&a, &b.item, b.verdict, b.why, b.head),
            )
            .await,
        ),
        Err(d) => denied(d),
    }
}

#[derive(Deserialize)]
struct TriageBody {
    item: ItemId,
    tier: u8,
    why: String,
    #[serde(default)]
    duplicate_of: Option<ItemId>,
    #[serde(default)]
    unclear: Option<Unclear>,
    #[serde(default)]
    depends_on: Vec<ItemId>,
    #[serde(default)]
    related: Vec<ItemId>,
    #[serde(default)]
    split: Vec<String>,
    #[serde(default)]
    item_type: Option<String>,
    #[serde(default)]
    area: Option<String>,
    #[serde(default)]
    size: Option<String>,
    #[serde(default)]
    needs: Option<Vec<String>>,
}

async fn triage<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<TriageBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(
                rk,
                call.tracker().triage(
                    &a,
                    &b.item,
                    TriageAnswer {
                        tier: b.tier,
                        why: b.why,
                        duplicate_of: b.duplicate_of,
                        unclear: b.unclear,
                        depends_on: b.depends_on,
                        related: b.related,
                        split: b.split,
                        item_type: b.item_type,
                        area: b.area,
                        size: b.size,
                        needs: b.needs,
                    },
                ),
            )
            .await,
        ),
        Err(d) => denied(d),
    }
}

async fn step<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<StepBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(
                rk,
                call.tracker()
                    .record_step(&a, &b.item, b.command, b.exit_code, b.output),
            )
            .await,
        ),
        Err(d) => denied(d),
    }
}

async fn edit<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<EditBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(
                rk,
                call.tracker().edit(&a, &b.item, b.file, b.hunk, b.decision),
            )
            .await,
        ),
        Err(d) => denied(d),
    }
}

#[derive(Deserialize)]
struct AskBody {
    item: ItemId,
    text: Content,
    #[serde(default)]
    options: Vec<String>,
    default: Option<String>,
    /// The claim's attempt and `claimed` offset, as for `release`: a stale
    /// session's question cannot end a newer claim.
    attempt: Option<u32>,
    claim: Option<u64>,
    /// What the attempt cost so far. Asking ends the hold, so this is the last chance to report it.
    /// What each model used during the attempt; the tracker prices it.
    #[serde(default)]
    usage: Vec<Usage>,
    /// Replaced by `usage`: refused, so an agent built for it learns why.
    cost_micros: Option<u64>,
}

async fn ask<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<AskBody>) -> Response {
    let usage = match usage_of(b.usage, b.cost_micros) {
        Ok(u) => u,
        Err(e) => return reply(Err(e)),
    };
    match call.agent() {
        Ok(a) => reply(
            call.keyed(
                rk,
                call.tracker().ask(
                    &a,
                    &b.item,
                    claim_of(b.claim, b.attempt),
                    b.text,
                    b.options,
                    b.default,
                    usage,
                ),
            )
            .await,
        ),
        Err(d) => denied(d),
    }
}

async fn answer<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<AnswerBody>) -> Response {
    let a = match call.agent() {
        Ok(a) => a,
        Err(d) => return denied(d),
    };
    if b.moves_to.is_some() {
        return denied((
            StatusCode::FORBIDDEN,
            "only a person can move work to another repo",
        ));
    }
    let Some(question) = b.question else {
        return denied((
            StatusCode::UNPROCESSABLE_ENTITY,
            "name the question's offset",
        ));
    };
    reply(
        call.keyed(
            rk,
            call.tracker()
                .answer(&a, &b.item, question, b.text, b.evidence, b.chosen),
        )
        .await,
    )
}

/// A person's action that is one record. Every record a person writes
/// passes here, so the assignee check holds for `/v1/work/records` too: the
/// fold does not read the org log, so it cannot tell who is in the team.
async fn as_person<B: Broker>(
    call: &Call<B>,
    rk: Option<RequestKey>,
    record: WorkRecord,
) -> Response {
    let p = match call.person() {
        Ok(p) => p,
        Err(d) => return denied(d),
    };
    let outsider = match &record {
        WorkRecord::Reassigned {
            to: Some(Assignee::Person(to)),
            ..
        } => (!call.teams.is_member(&call.team, to)).then_some("that person is not in this team"),
        // A revoked agent counts as outside: it can never claim the item.
        WorkRecord::Reassigned {
            to: Some(Assignee::Agent(to)),
            ..
        } => {
            (!call.teams.is_team_agent(&call.team, to)).then_some("that agent is not in this team")
        }
        _ => None,
    };
    if let Some(why) = outsider {
        return refused(StatusCode::CONFLICT, why, "not_member");
    }
    reply(
        call.keyed(rk, call.tracker().person_record(p, record))
            .await,
    )
}

async fn accept<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<AcceptBody>) -> Response {
    let record = WorkRecord::Accepted {
        item: b.item,
        tier: b.tier,
        triage_skipped: None,
        admitted_by: None,
    };
    as_person(&call, rk, record).await
}

async fn edit_proposal<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<EditProposalBody>,
) -> Response {
    let record = WorkRecord::Edited {
        item: b.item,
        title: b.title,
        tier: b.tier,
        labels: None,
        milestone: None,
        item_type: None,
        area: None,
        size: None,
        needs: None,
        depends_on: b.depends_on,
        split: b.split,
        proposal: b.proposal,
    };
    as_person(&call, rk, record).await
}

async fn undo_admission<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    as_person(&call, rk, WorkRecord::AdmissionUndone { item: b.item }).await
}

async fn reject<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    as_person(&call, rk, WorkRecord::Rejected { item: b.item }).await
}

async fn person_answer<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<AnswerBody>) -> Response {
    let how = Reply {
        chosen: b.chosen,
        moves_to: b.moves_to.map(|m| {
            (
                Target {
                    source: m.source,
                    repo: m.repo,
                },
                m.title,
            )
        }),
    };
    match call.person() {
        Ok(p) => reply(
            call.keyed(
                rk,
                call.tracker()
                    .person_answer(p, &b.item, b.question, b.text, b.evidence, how),
            )
            .await,
        ),
        Err(d) => denied(d),
    }
}

/// A person's note, review comment or priority change, as `human_input`. The
/// log records which person wrote it. People paste tokens too, so the text
/// is redacted like an agent's.
async fn note<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<NoteBody>) -> Response {
    let mut record = WorkRecord::HumanInput {
        file: b.file,
        item: b.item,
        attempt: b.attempt,
        input: b.input,
        text: b.text,
    };
    kbl_core::redact::redact_record(&mut record);
    as_person(&call, rk, record).await
}

async fn tier<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<TierBody>) -> Response {
    let record = WorkRecord::TierChanged {
        item: b.item,
        tier: b.tier,
    };
    as_person(&call, rk, record).await
}

async fn close<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<CloseBody>) -> Response {
    let record = WorkRecord::Closed {
        item: b.item,
        why: b.why,
    };
    as_person(&call, rk, record).await
}

async fn unlink<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<LinkBody>) -> Response {
    let record = WorkRecord::Unlinked {
        item: b.item,
        to: b.to,
    };
    as_person(&call, rk, record).await
}

async fn relate<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<LinkBody>) -> Response {
    let record = WorkRecord::Related {
        item: b.item,
        to: b.to,
    };
    as_person(&call, rk, record).await
}

async fn unrelate<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<LinkBody>) -> Response {
    let record = WorkRecord::Unrelated {
        item: b.item,
        to: b.to,
    };
    as_person(&call, rk, record).await
}

async fn budget<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<BudgetBody>) -> Response {
    let record = WorkRecord::BudgetSet {
        root: b.root,
        items_left: b.items_left,
        max_depth: b.max_depth,
        cost_left_micros: b.cost_left_micros,
        redos_per_item: b.redos_per_item,
        asks: b.asks,
    };
    as_person(&call, rk, record).await
}

async fn price<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<PriceBody>) -> Response {
    let record = WorkRecord::PriceSet {
        model: b.model,
        unit: b.unit,
        price_micros: b.price_micros,
        effective_from_ms: b.effective_from_ms,
        as_of: b.as_of,
    };
    let Some(e) = b.expected_price else {
        return as_person(&call, rk, record).await;
    };
    let expected = match e {
        ExpectedPriceBody::Seen(s) => ExpectedPrice::Seen {
            price_micros: s.price_micros,
            since_ms: s.since_ms,
        },
        ExpectedPriceBody::None(_) => ExpectedPrice::None,
    };
    match call.person() {
        Ok(p) => reply(
            call.keyed(rk, call.tracker().person_price(p, record, expected))
                .await,
        ),
        Err(d) => denied(d),
    }
}

async fn rules<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<RulesBody>) -> Response {
    let record = WorkRecord::RulesSet {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        root: b.root,
        text: b.text,
        checks: b.checks,
        vocabulary: b.vocabulary,
        ci: b.ci,
    };
    as_person(&call, rk, record).await
}

/// A person sets a repo's risk lane rules. Shadow only: the fold reads each
/// request's lane from them and nothing merges by it.
async fn lanes<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<LanesBody>) -> Response {
    let record = WorkRecord::LanesSet {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        rules: b.rules,
        default: b.default,
    };
    as_person(&call, rk, record).await
}

/// A person sets a repo's review checks: named concerns scoped by path, each
/// read by its own reviewer on the requests whose changes it covers.
async fn review_checks<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<ReviewChecksBody>,
) -> Response {
    if let Err(d) = call.person() {
        return denied(d);
    }
    // A tier no lane serves would leave its reviews unclaimable.
    if let Some(t) = b
        .checks
        .iter()
        .filter_map(|c| c.tier.as_deref())
        .find(|t| !call.tracker().is_review_tier(t))
    {
        return reply(Err(Error::Invalid(format!(
            "{t:?} is not a reviewer tier here"
        ))));
    }
    let record = WorkRecord::ReviewChecksSet {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        checks: b.checks,
    };
    as_person(&call, rk, record).await
}

/// A person has a fix root tried by `n` contenders, each on its own branch,
/// and a select review for a reviewer tier picks the one the root goes on from.
async fn contenders<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ContendersBody>) -> Response {
    if let Err(d) = call.person() {
        return denied(d);
    }
    // A tier no lane serves would leave the select review unclaimable.
    let tier = match b.tier.or_else(|| call.tracker().final_review_tier()) {
        Some(t) if call.tracker().is_review_tier(&t) => t,
        Some(t) => {
            return reply(Err(Error::Invalid(format!(
                "{t:?} is not a reviewer tier here"
            ))));
        }
        None => return reply(Err(Error::Invalid("no reviewer tier is set up".into()))),
    };
    let record = WorkRecord::ContendersSet {
        item: b.item,
        n: b.n,
        tier,
    };
    as_person(&call, rk, record).await
}

/// The holder of a select review picks the contender its root goes on from.
async fn select<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<SelectBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(rk, call.tracker().select(&a, &b.item, b.winner, b.why))
                .await,
        ),
        Err(d) => denied(d),
    }
}

/// A person sets a repo's retro threshold or turns its retros off.
async fn retro_set<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<RetroSetBody>) -> Response {
    let record = WorkRecord::RetroSet {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        threshold: b.threshold,
        off: b.off,
        comments: b.comments,
    };
    as_person(&call, rk, record).await
}

/// A person turns a lane-based merge on for a repo whose lane gate is open,
/// or off.
async fn auto_merge_set<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<AutoMergeBody>) -> Response {
    let record = WorkRecord::AutoMergeSet {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        on: b.on,
    };
    as_person(&call, rk, record).await
}

/// A person sets which lanes' requests need CI to confirm their revert checks
/// and mutation score, or removes the setting.
async fn verification_set<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<VerificationBody>,
) -> Response {
    use kbl_core::work::{Lane, VerifyMutation, VerifyRevert};
    let record = WorkRecord::VerificationSet {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        revert: b.revert.map(|r| VerifyRevert {
            lanes: r.lanes.unwrap_or_else(|| vec![Lane::Medium, Lane::High]),
        }),
        mutation: b.mutation.map(|m| VerifyMutation {
            check: m.check,
            lanes: m.lanes.unwrap_or_else(|| vec![Lane::High]),
        }),
    };
    as_person(&call, rk, record).await
}

/// A person sets how many hours before an incident a deploy to its
/// environment makes a merged root of the repo a suspect.
async fn incident_settings<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<IncidentSettingsBody>,
) -> Response {
    let record = WorkRecord::IncidentSettingsSet {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        window_hours: b.window_hours,
    };
    as_person(&call, rk, record).await
}

#[derive(Deserialize)]
struct IncidentQuery {
    days: Option<u64>,
    env: Option<String>,
    #[serde(default)]
    open: bool,
}

/// Incidents that started in the last `days` days, with their suspects and
/// what a person confirmed caused them.
async fn incidents<B: Broker>(call: Call<B>, Query(q): Query<IncidentQuery>) -> Response {
    let days = q
        .days
        .unwrap_or(30)
        .clamp(1, crate::tracker::reads::MAX_WINDOW_DAYS);
    match call.person() {
        Ok(_) => reply(
            call.tracker()
                .incidents(days, q.env.as_deref(), q.open)
                .await,
        ),
        Err(d) => denied(d),
    }
}

/// A person stops a repo's line: claims of work that would push to it wait
/// until a person restarts it.
async fn line_stop<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<LineStopBody>) -> Response {
    let record = WorkRecord::LineStopped {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        reason: b.reason,
        fix: b.fix,
    };
    as_person(&call, rk, record).await
}

/// A person restarts a repo's line.
async fn line_restart<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<LineRestartBody>) -> Response {
    let record = WorkRecord::LineRestarted {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        why: b.why,
    };
    as_person(&call, rk, record).await
}

/// A person sets whether a red default branch stops a repo's line.
async fn line_settings<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<LineSettingsBody>,
) -> Response {
    let record = WorkRecord::LineSet {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        on_main_red: b.on_main_red,
    };
    as_person(&call, rk, record).await
}

/// Each repo's line: stopped or running, why, how many items wait on it and
/// its last stops.
async fn lines<B: Broker>(call: Call<B>) -> Response {
    match call.person() {
        Ok(_) => reply(call.tracker().lines().await),
        Err(d) => denied(d),
    }
}

/// A person asks for a review of a repo's architecture files: the fold
/// opens an `architecture` item for it unless one is open.
async fn architecture_ask<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<ArchitectureAskBody>,
) -> Response {
    let record = WorkRecord::ArchitectureRequested {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        reason: ArchitectureReason::Asked,
        commit: None,
    };
    as_person(&call, rk, record).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BackfillFile {
    path: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BackfillCommitBody {
    commit: String,
    committed_ms: u64,
    files: Vec<BackfillFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchitectureBackfillBody {
    source: String,
    repo: String,
    commits: Vec<BackfillCommitBody>,
}

/// A person sends a repo's architecture files as they were at each commit of
/// its history, oldest first, to start its architecture history from them.
async fn architecture_backfill<B: Broker>(
    call: Call<B>,
    Json(b): Json<ArchitectureBackfillBody>,
) -> Response {
    let p = match call.person() {
        Ok(p) => p,
        Err(d) => return denied(d),
    };
    let target = Target {
        source: b.source,
        repo: b.repo,
    };
    let commits = b
        .commits
        .into_iter()
        .map(|c| crate::tracker::BackfillCommit {
            commit: c.commit,
            committed_ms: c.committed_ms,
            files: c.files.into_iter().map(|f| (f.path, f.text)).collect(),
        })
        .collect();
    reply(
        call.tracker()
            .architecture_backfill(p, &target, commits)
            .await,
    )
}

/// A person sets a repo's architecture sweep interval or turns its station off.
async fn architecture_set<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<ArchitectureSetBody>,
) -> Response {
    let record = WorkRecord::ArchitectureSet {
        target: Target {
            source: b.source,
            repo: b.repo,
        },
        every_days: b.every_days,
        off: b.off,
    };
    as_person(&call, rk, record).await
}

/// The holder of a retro proposes its one change. It writes
/// `retro_proposed` as the agent from the token; a person decides.
async fn retro_propose<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<RetroProposeBody>,
) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(
                rk,
                call.tracker()
                    .retro_propose(&a, &b.item, b.change, b.why, b.signals),
            )
            .await,
        ),
        Err(d) => denied(d),
    }
}

/// A person accepts a retro's proposal: a rules change becomes the repo's
/// rules, a procedure edit is theirs to make in the repo.
async fn retro_accept<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    as_person(&call, rk, WorkRecord::RetroAccepted { item: b.item }).await
}

/// A person turns a retro's proposal down.
async fn retro_reject<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<RetroRejectBody>) -> Response {
    let mut record = WorkRecord::RetroRejected {
        item: b.item,
        reason: b.reason,
    };
    kbl_core::redact::redact_record(&mut record);
    as_person(&call, rk, record).await
}

/// A person sets or overrides an item's type, area or size. An empty value clears it.
async fn classify<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ClassifyBody>) -> Response {
    if let Err(d) = call.person() {
        return denied(d);
    }
    // The filters read the root's class, so a value on a child would never match.
    // Checked here and not in the fold: the fold's verdict on a logged record must not change.
    if let Ok(found) = call.tracker().item(&b.item).await
        && !found["item"]["parent"].is_null()
    {
        return refused(
            StatusCode::CONFLICT,
            "only a root can be classified",
            "not_a_root",
        );
    }
    let record = WorkRecord::Edited {
        item: b.item,
        title: None,
        tier: None,
        labels: None,
        milestone: None,
        item_type: b.item_type,
        area: b.area,
        size: b.size,
        needs: b.needs,
        depends_on: None,
        proposal: None,
        split: None,
    };
    as_person(&call, rk, record).await
}

async fn rules_read<B: Broker>(call: Call<B>, Json(b): Json<ItemBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(call.tracker().rules_read(&a, &b.item).await),
        Err(d) => denied(d),
    }
}

/// A person sets the holdout scenarios of a root, or of a feature, where
/// the feature routes' decider check applies.
async fn scenarios<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ScenariosBody>) -> Response {
    if let Err(d) = call.person() {
        return denied(d);
    }
    if call.tracker().is_feature(&b.item).await {
        return features::scenarios(&call, rk, b.item, b.scenarios).await;
    }
    if call.granted.as_ref().is_none_or(|g| g.role < Role::Triager) {
        return reply(Err(Error::Forbidden {
            why: roles::why(Role::Triager).into(),
        }));
    }
    let record = WorkRecord::ScenariosSet {
        item: b.item,
        scenarios: b.scenarios,
    };
    as_person(&call, rk, record).await
}

/// The verify holder reads the holdout scenarios its item runs.
async fn scenarios_read<B: Broker>(call: Call<B>, Json(b): Json<ItemBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(call.tracker().scenarios_read(&a, &b.item).await),
        Err(d) => denied(d),
    }
}

/// The verify holder records one scenario's result.
async fn scenario_result<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<ScenarioResultBody>,
) -> Response {
    let a = match call.agent() {
        Ok(a) => a,
        Err(d) => return denied(d),
    };
    let r = crate::tracker::NewResult {
        head: b.head,
        scenario: b.scenario,
        result: b.result,
        note: b.note,
        url: b.url,
    };
    reply(
        call.keyed(rk, call.tracker().scenario_result(&a, &b.item, r))
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RulingsBody {
    item: ItemId,
    #[serde(default)]
    ack: bool,
}

/// An agent reads the ruling set above the item it holds. With `ack` it also
/// writes `rulings_seen`; the agent is the token's, never the body's.
async fn rulings<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<RulingsBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(rk, call.tracker().rulings_read(&a, &b.item, b.ack))
                .await,
        ),
        Err(d) => denied(d),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RulingProposeBody {
    item: ItemId,
    title: String,
    text: String,
    /// The heading slug of the spec section the proposal is about.
    section: Option<String>,
    /// Links between components the proposal would decide.
    #[serde(default)]
    edges: Vec<kbl_core::architecture::Edge>,
}

/// An agent proposes a ruling on the feature above the item it holds. It
/// writes `ruling_proposed` as the agent from the token; a decider decides.
async fn ruling_propose<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<RulingProposeBody>,
) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(
                rk,
                call.tracker()
                    .agent_propose(&a, &b.item, b.title, b.text, b.section, b.edges),
            )
            .await,
        ),
        Err(d) => denied(d),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RulingFindingBody {
    item: ItemId,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocsReadBody {
    item: ItemId,
}

/// The holder of an `analysis` item reads the feature's docs, links and
/// proposals. It writes nothing.
async fn docs_read<B: Broker>(call: Call<B>, Json(b): Json<DocsReadBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(call.tracker().agent_docs(&a, &b.item).await),
        Err(d) => denied(d),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocsProposeBody {
    item: ItemId,
    link: kbl_core::work::LinkProposal,
    reason: String,
    #[serde(default)]
    docs: Vec<u32>,
}

/// The holder of an `analysis` item proposes a link on the feature above it.
/// It writes `analysis_proposed` as the agent from the token; a person decides.
async fn docs_propose<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<DocsProposeBody>) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(
                rk,
                call.tracker()
                    .agent_propose_link(&a, &b.item, b.link, b.reason, b.docs),
            )
            .await,
        ),
        Err(d) => denied(d),
    }
}

/// An agent leaves a finding on the thread of the feature above its item.
async fn ruling_finding<B: Broker>(
    call: Call<B>,
    Keyed(b, rk): Keyed<RulingFindingBody>,
) -> Response {
    match call.agent() {
        Ok(a) => reply(
            call.keyed(rk, call.tracker().agent_finding(&a, &b.item, b.text))
                .await,
        ),
        Err(d) => denied(d),
    }
}

async fn flag<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    let record = WorkRecord::Flagged {
        item: b.item,
        flagged: true,
    };
    as_person(&call, rk, record).await
}

async fn unflag<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    let record = WorkRecord::Flagged {
        item: b.item,
        flagged: false,
    };
    as_person(&call, rk, record).await
}

async fn retry<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    as_person(&call, rk, WorkRecord::Retried { item: b.item }).await
}

/// A person asks for an agent to fix the check that fails on an item's
/// request. Answers with the fix, the open one when there is one.
async fn fix_check<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<FixCheckBody>) -> Response {
    ask_fix(&call, rk, FixOf::Check(b.item), b.note).await
}

/// The same for a repo's red default branch.
async fn fix_main<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<FixMainBody>) -> Response {
    let target = Target {
        source: b.source,
        repo: b.repo,
    };
    ask_fix(&call, rk, FixOf::Main(target), b.note).await
}

async fn ask_fix<B: Broker>(
    call: &Call<B>,
    rk: Option<RequestKey>,
    what: FixOf,
    note: Option<Content>,
) -> Response {
    match call.person() {
        Ok(p) => reply(
            call.keyed(rk, call.tracker().person_fix(p, what, note))
                .await,
        ),
        Err(d) => denied(d),
    }
}

/// A redo from a recorded decision. The fold checks the attempt, the decision,
/// the redo budget and that the item is open; the tracker adds the note check.
async fn redo<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<RedoBody>) -> Response {
    let record = WorkRecord::ForkedFrom {
        item: b.item,
        from_attempt: b.from_attempt,
        at: b.at,
        note: b.note,
    };
    as_person(&call, rk, record).await
}

async fn snooze<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<SnoozeBody>) -> Response {
    let record = WorkRecord::Snoozed {
        item: b.item,
        until_ms: b.until_ms,
    };
    as_person(&call, rk, record).await
}

async fn block<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<BlockBody>) -> Response {
    let record = WorkRecord::BlockSet {
        item: b.item,
        until_ms: b.until_ms,
        resource: b.resource,
        reason: b.reason,
    };
    as_person(&call, rk, record).await
}

async fn lift_block<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    as_person(&call, rk, WorkRecord::BlockCleared { item: b.item }).await
}

/// Lifts every block still holding on one resource, in one record.
async fn lift_resource<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ResourceBody>) -> Response {
    as_person(
        &call,
        rk,
        WorkRecord::ResourceLifted {
            resource: b.resource,
        },
    )
    .await
}

/// The team's flake list with each entry's hit count.
async fn flakes<B: Broker>(call: Call<B>) -> Response {
    match call.person() {
        Ok(_) => reply(Ok(call.tracker().flakes().await)),
        Err(d) => denied(d),
    }
}

/// Adds or replaces an entry on the flake list.
async fn flake_set<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<FlakeBody>) -> Response {
    let record = WorkRecord::FlakeSet {
        flake: b.flake,
        check: b.check,
        pattern: b.pattern.filter(|p| !p.is_empty()),
        issue: b.issue,
    };
    as_person(&call, rk, record).await
}

async fn flake_clear<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<FlakeClearBody>) -> Response {
    as_person(&call, rk, WorkRecord::FlakeCleared { flake: b.flake }).await
}

async fn park<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    let record = WorkRecord::Parked {
        item: b.item,
        parked: true,
    };
    as_person(&call, rk, record).await
}

async fn unpark<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    let record = WorkRecord::Parked {
        item: b.item,
        parked: false,
    };
    as_person(&call, rk, record).await
}

async fn unblock<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<UnblockBody>) -> Response {
    let record = WorkRecord::Unblocked {
        item: b.item,
        to: b.to,
    };
    as_person(&call, rk, record).await
}

async fn request_review<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ReviewBody>) -> Response {
    let record = WorkRecord::ReviewRequested {
        item: b.item,
        reviewer: b.reviewer,
    };
    as_person(&call, rk, record).await
}

async fn request_changes<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    as_person(&call, rk, WorkRecord::ChangesRequested { item: b.item }).await
}

async fn mark_merged<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    as_person(&call, rk, WorkRecord::MergeMarked { item: b.item }).await
}

async fn rate_summary<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<RateBody>) -> Response {
    let record = WorkRecord::SummaryRated {
        item: b.item,
        attempt: b.attempt,
        accurate: b.accurate,
    };
    as_person(&call, rk, record).await
}

async fn take<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ItemBody>) -> Response {
    as_person(&call, rk, WorkRecord::Taken { item: b.item }).await
}

/// The fold does not read the org log, so membership is checked here.
async fn reassign<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<ReassignBody>) -> Response {
    let record = WorkRecord::Reassigned {
        item: b.item,
        to: b.to,
    };
    as_person(&call, rk, record).await
}

async fn steer<B: Broker>(call: Call<B>, Keyed(b, rk): Keyed<SteerBody>) -> Response {
    let record = WorkRecord::Steered {
        item: b.item,
        attempt: b.attempt,
        text: b.text,
    };
    as_person(&call, rk, record).await
}

#[derive(Deserialize)]
struct ItemsQuery {
    stage: Option<Stage>,
}

#[derive(Deserialize)]
struct HistoryQuery {
    #[serde(default)]
    from: u64,
}

#[derive(Deserialize)]
struct WindowQuery {
    days: Option<u64>,
}

async fn time_to_human<B: Broker>(call: Call<B>, Query(q): Query<WindowQuery>) -> Response {
    let days = q
        .days
        .unwrap_or(30)
        .clamp(1, crate::tracker::reads::MAX_WINDOW_DAYS);
    match call.person() {
        Ok(_) => reply(call.tracker().time_to_human_action(days).await),
        Err(d) => denied(d),
    }
}

async fn summary_trust<B: Broker>(call: Call<B>, Query(q): Query<WindowQuery>) -> Response {
    let days = q
        .days
        .unwrap_or(30)
        .clamp(1, crate::tracker::reads::MAX_WINDOW_DAYS);
    match call.person() {
        Ok(_) => reply(call.tracker().summary_trust(days).await),
        Err(d) => denied(d),
    }
}

#[derive(Deserialize)]
struct LaneQuery {
    days: Option<u64>,
    /// Days after each merge in which a revert or a rework counts.
    within: Option<u64>,
}

/// The most days after a merge a revert or a rework is counted in.
const MAX_WITHIN_DAYS: u64 = 90;

/// Merges per risk lane over the last `days` days, their revert and rework
/// baselines `within` days of each merge, and the open requests' lanes now.
/// Shadow only.
async fn lane_metrics<B: Broker>(call: Call<B>, Query(q): Query<LaneQuery>) -> Response {
    let days = q
        .days
        .unwrap_or(30)
        .clamp(1, crate::tracker::reads::MAX_WINDOW_DAYS);
    let within = q.within.unwrap_or(14).clamp(1, MAX_WITHIN_DAYS);
    match call.person() {
        Ok(_) => reply(call.tracker().lane_metrics(days, within).await),
        Err(d) => denied(d),
    }
}

/// Entries My queue returns when `limit` is not given, and the most it returns.
const QUEUE_DEFAULT_LIMIT: usize = 200;
const QUEUE_MAX_LIMIT: usize = 1000;

#[derive(Deserialize)]
struct QueueQuery {
    limit: Option<usize>,
}

async fn queue<B: Broker>(call: Call<B>, Query(q): Query<QueueQuery>) -> Response {
    match call.person() {
        Ok(p) => {
            let limit = q.limit.unwrap_or(QUEUE_DEFAULT_LIMIT).min(QUEUE_MAX_LIMIT);
            reply(call.tracker().queue(&p, limit).await)
        }
        Err(d) => denied(d),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PauseBody {
    /// True pauses new claims, false takes them again.
    paused: bool,
    /// Why, said to every agent that asks for work meanwhile.
    reason: Option<String>,
}

/// A person pauses new claims before an upgrade, or takes them again. Agents
/// keep and finish what they hold; the answer says how many items are held.
async fn pause_claims<B: Broker>(call: Call<B>, Json(b): Json<PauseBody>) -> Response {
    if let Err(d) = call.person() {
        return denied(d);
    }
    let why = b
        .paused
        .then(|| b.reason.unwrap_or_else(|| "paused for maintenance".into()));
    reply(call.tracker().pause_claims(why).await)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdmissionPreviewBody {
    project: kbl_core::work::Target,
}

/// A project's imported issues that wait for a person with no agent work
/// queued: what Queue triage for existing issues would queue.
async fn admission_preview<B: Broker>(
    call: Call<B>,
    Json(b): Json<AdmissionPreviewBody>,
) -> Response {
    match call.person() {
        Ok(_) => reply(call.tracker().admission_preview(&b.project).await),
        Err(d) => denied(d),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdmissionBackfillBody {
    project: kbl_core::work::Target,
    /// The roots from the preview; each is rechecked when written.
    items: Vec<ItemId>,
}

/// Gives the named roots the triage and augment items `admit` writes, with the
/// same ids, if each still waits: created, skipped and failed, each with why.
async fn admission_backfill<B: Broker>(
    call: Call<B>,
    Json(b): Json<AdmissionBackfillBody>,
) -> Response {
    let person = match call.person() {
        Ok(p) => p,
        Err(d) => return denied(d),
    };
    reply(
        call.tracker()
            .admission_backfill(person, &b.project, b.items)
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PoolRequestBody {
    /// Names this ask once: the page makes it, and a replay starts nothing.
    request: Key,
    supervisor: Key,
    /// The project the person sees; refused unless it is the supervisor's binding.
    #[serde(default)]
    project: Option<kbl_core::work::Target>,
    /// How many workers; 0 stops the supervisor's pool.
    count: u32,
}

/// A person asks a project's supervisor for a number of workers. The tracker
/// records the ask; the supervisor applies it with its own pool and answers.
async fn pool_request<B: Broker>(call: Call<B>, Json(b): Json<PoolRequestBody>) -> Response {
    let person = match call.person() {
        Ok(p) => p,
        Err(d) => return denied(d),
    };
    reply(
        call.tracker()
            .pool_request(person, b.request, b.supervisor, b.project, b.count)
            .await,
    )
}

/// Every supervisor's binding, whether it is online, its pool and its latest
/// request. Names and counts only, so any member may read it.
async fn pools<B: Broker>(call: Call<B>) -> Response {
    match call.person() {
        Ok(_) => reply(call.tracker().pools().await),
        Err(d) => denied(d),
    }
}

/// The supervisor's own token, not a worker's.
fn supervisor_of<B: Broker>(call: &Call<B>) -> Result<AgentName, Denied> {
    match call.agent() {
        Ok(a) if a.supervisor().is_none() => Ok(a),
        Ok(_) => Err((
            StatusCode::FORBIDDEN,
            "this call is for a supervisor's token",
        )),
        Err(d) => Err(d),
    }
}

/// A supervisor says it is online with its pool, and is handed its open request.
async fn pool_poll<B: Broker>(call: Call<B>, Json(b): Json<crate::tracker::Poll>) -> Response {
    match supervisor_of(&call) {
        Ok(sup) => reply(call.tracker().pool_poll(&sup, b).await),
        Err(d) => denied(d),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PoolAckBody {
    request: Key,
    applied: bool,
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    live: u32,
}

/// A supervisor answers its latest request, once.
async fn pool_ack<B: Broker>(call: Call<B>, Json(b): Json<PoolAckBody>) -> Response {
    match supervisor_of(&call) {
        Ok(sup) => reply(
            call.tracker()
                .pool_ack(&sup, b.request, b.applied, b.reason, b.live)
                .await,
        ),
        Err(d) => denied(d),
    }
}

/// Why each agent that asked for work gets none: the ready set narrowed one
/// constraint at a time. Counts and constraint names only, so any member may read it.
async fn eligibility<B: Broker>(call: Call<B>) -> Response {
    match call.person() {
        Ok(_) => reply(call.tracker().eligibility().await),
        Err(d) => denied(d),
    }
}

async fn items<B: Broker>(call: Call<B>, Query(q): Query<ItemsQuery>) -> Response {
    match call.person() {
        Ok(_) => reply(call.tracker().items(q.stage).await),
        Err(d) => denied(d),
    }
}

/// The team's agents a person may assign an item to: the token file's and
/// the minted ones not revoked. Names only, so any member may read it.
async fn team_agents<B: Broker>(call: Call<B>) -> Response {
    if let Err(d) = call.person() {
        return denied(d);
    }
    let mut names: BTreeSet<String> = (call.team.file_agents().into_iter())
        .map(|a| a.as_str().to_owned())
        .collect();
    if let Some(org) = call.teams.org() {
        let state = org.org.state().await;
        names.extend(
            state
                .agents_in(call.team.name())
                .filter(|(_, a)| !a.revoked)
                .map(|(n, _)| n.as_str().to_owned()),
        );
    }
    Json(json!({ "agents": names })).into_response()
}

async fn item<B: Broker>(call: Call<B>, Path(id): Path<ItemId>) -> Response {
    match call.person() {
        Ok(_) => reply(call.tracker().item(&id).await),
        Err(d) => denied(d),
    }
}

/// A retro's note and what its signals said. Format 40.
async fn retro_read<B: Broker>(call: Call<B>, Path(id): Path<ItemId>) -> Response {
    match call.person() {
        Ok(_) => reply(call.tracker().retro_read(&id).await),
        Err(d) => denied(d),
    }
}

/// A merged root's provenance statement.
async fn provenance<B: Broker>(call: Call<B>, Path(id): Path<ItemId>) -> Response {
    match call.person() {
        Ok(_) => reply(call.tracker().provenance(&id).await),
        Err(d) => denied(d),
    }
}

async fn history<B: Broker>(
    call: Call<B>,
    Path(id): Path<ItemId>,
    Query(q): Query<HistoryQuery>,
) -> Response {
    match call.person() {
        Ok(_) => reply(call.tracker().history(&id, q.from).await),
        Err(d) => denied(d),
    }
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
}

fn reply(result: Result<Value, Error>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(e) => {
            let (status, extra) = match &e {
                Error::Refused { why } => (StatusCode::CONFLICT, json!({ "why": why })),
                Error::Format(_) => (StatusCode::CONFLICT, json!({ "why": "format" })),
                Error::Invalid(_) => (StatusCode::BAD_REQUEST, json!({ "why": "invalid" })),
                Error::NotHeld(_) => (StatusCode::CONFLICT, json!({ "why": "not_held" })),
                Error::Lost(_) => (StatusCode::CONFLICT, json!({ "why": "lost" })),
                Error::Felix(_) => (StatusCode::BAD_GATEWAY, json!({})),
                Error::Unavailable(_) => (StatusCode::SERVICE_UNAVAILABLE, json!({})),
                Error::Forbidden { why } => (StatusCode::FORBIDDEN, json!({ "why": why })),
            };
            let mut body = json!({ "error": e.to_string() });
            if let (Some(b), Some(x)) = (body.as_object_mut(), extra.as_object()) {
                b.extend(x.clone());
            }
            (status, Json(body)).into_response()
        }
    }
}

fn denied((status, message): Denied) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn refused(status: StatusCode, message: &str, why: &str) -> Response {
    (status, Json(json!({ "error": message, "why": why }))).into_response()
}

/// The token is not in the token file, and the org view cannot say whether it
/// is a live agent's until this tracker holds the org lease again.
fn org_unavailable() -> Response {
    let mut res = refused(
        StatusCode::SERVICE_UNAVAILABLE,
        "this tracker does not hold the org writer lease; agent tokens wait for it",
        "org_unavailable",
    );
    res.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
    res
}

#[cfg(test)]
mod tests;
