//! Source checks on request (#347). A team admin asks for a check of a
//! source, with its saved rules or a draft; the request waits in the team's
//! `work.tracker` cache, the config long poll hands it to the worker that
//! holds the source (or would, for a paused one), and that worker writes the
//! report back. Reports are advice, not records: they expire, and running a
//! check twice is harmless. See docs/design/sources.md "Checks".

use std::sync::Arc;

use axum::Json;
use axum::body::{Bytes, to_bytes};
use axum::extract::{Path, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kbl_core::org::SourceRules;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{MAX_RULES_BODY, Power, bad_rules, view, who};
use crate::felix::Broker;
use crate::http::{App, Call, denied, refused};
use crate::tracker::Tracker;

/// Checks waiting for a worker in one team. Past it a request is refused, so
/// a team cannot queue work its workers never catch up with.
pub(crate) const MAX_PENDING: usize = 8;

/// Checks kept per team, waiting or reported. With the caps on rules and
/// reports the cache entry stays near 2 MiB at most, under the 4 MiB a
/// cache value may hold.
pub(crate) const MAX_KEPT: usize = 16;

/// The largest report a worker may write.
pub(crate) const MAX_REPORT_BYTES: usize = 64 * 1024;

/// How long a check waits for a worker before it is dropped.
pub(crate) const PENDING_TTL_MS: u64 = 10 * 60_000;

/// How long a report is kept for the dashboard to read.
pub(crate) const REPORT_TTL_MS: u64 = 60 * 60_000;

/// Tries at the cache entry before a write gives up.
const TRIES: usize = 6;

/// The team's checks as the cache holds them.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Checks {
    #[serde(default)]
    checks: Vec<Check>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Check {
    pub(crate) id: String,
    pub(crate) source: String,
    /// The rules to check, resolved as ingest reads them.
    pub(crate) rules: Vec<Value>,
    /// Rules not saved yet: a dry run before Save.
    draft: bool,
    by: String,
    asked_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    done_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    report: Option<Value>,
}

impl Check {
    fn live(&self, now: u64) -> bool {
        match self.done_ms {
            Some(done) => done + REPORT_TTL_MS > now,
            None => self.asked_ms + PENDING_TTL_MS > now,
        }
    }

    fn answer(&self) -> Value {
        json!({
            "id": self.id,
            "source": self.source,
            "state": if self.done_ms.is_some() { "done" } else { "pending" },
            "draft": self.draft,
            "by": self.by,
            "asked_ms": self.asked_ms,
            "done_ms": self.done_ms,
            "expires_ms": match self.done_ms {
                Some(done) => done + REPORT_TTL_MS,
                None => self.asked_ms + PENDING_TTL_MS,
            },
            "report": self.report,
        })
    }
}

impl Checks {
    fn prune(&mut self, now: u64) {
        self.checks.retain(|c| c.live(now));
    }

    fn pending(&self) -> usize {
        self.checks.iter().filter(|c| c.done_ms.is_none()).count()
    }
}

fn down() -> Response {
    refused(
        StatusCode::BAD_GATEWAY,
        "could not reach the cache",
        "felix_unavailable",
    )
}

fn unknown_check() -> Response {
    refused(
        StatusCode::NOT_FOUND,
        "no such check, or its report expired",
        "unknown_check",
    )
}

fn team_unavailable() -> Response {
    refused(
        StatusCode::SERVICE_UNAVAILABLE,
        "the team is not serving; it is being started again",
        "team_unavailable",
    )
}

/// A fresh, unguessable check id.
fn new_id() -> Option<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// The checks still waiting for a worker. A cache that cannot be read
/// gives none, so the config answer is never held up by it.
pub(crate) async fn pending<B: Broker>(tracker: &Tracker<B>, now: u64) -> Vec<Check> {
    match tracker.source_checks::<Checks>().await {
        Ok(Some((all, _))) => all
            .checks
            .into_iter()
            .filter(|c| c.done_ms.is_none() && c.live(now))
            .collect(),
        _ => Vec::new(),
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AskBody {
    /// Rules not saved yet, as `PUT .../rules` takes them. None checks the
    /// saved rules.
    #[serde(default)]
    draft: Option<SourceRules>,
}

/// `POST /v1/teams/{team}/sources/{source}/check` `{draft?}`: queues a check
/// of the source's saved rules, or of a draft, for the worker that serves it.
/// Answers `202` with the id to read the report at.
pub(super) async fn ask<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    source: &str,
    req: Request,
) -> Response {
    let who = match who(app, team, req.headers(), Power::TeamAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let Ok(bytes) = to_bytes(req.into_body(), MAX_RULES_BODY).await else {
        return refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "the body is too large",
            "too_big",
        );
    };
    let b: AskBody = if bytes.iter().all(u8::is_ascii_whitespace) {
        AskBody::default()
    } else {
        match serde_json::from_slice::<Option<AskBody>>(&bytes) {
            Ok(b) => b.unwrap_or_default(),
            Err(e) => {
                return refused(
                    StatusCode::BAD_REQUEST,
                    &format!("the body does not parse: {e}"),
                    "invalid",
                );
            }
        }
    };
    let draft = b.draft.is_some();
    // A draft resolves against this source only, so its rules can name no
    // repo but the source's own: a dry run reads nothing the source does not.
    let rules = view(&who, |s| {
        s.connected(source).filter(|c| c.team == who.team)?;
        Some(match &b.draft {
            Some(choice) => s.draft_rules(source, choice),
            None => s
                .effective_rules(source)
                .ok_or_else(|| "the saved rules do not resolve".to_owned()),
        })
    });
    let rules = match rules {
        Ok(Some(Ok(r))) => r,
        Ok(Some(Err(why))) => return bad_rules(&why),
        Ok(None) => {
            return refused(
                StatusCode::NOT_FOUND,
                "the team has no such connected source",
                "unknown_source",
            );
        }
        Err(res) => return *res,
    };
    let Some(tracker) = app.teams.find(&who.team).and_then(|t| t.tracker()) else {
        return team_unavailable();
    };
    let Some(id) = new_id() else {
        return team_unavailable();
    };
    let now = app.leases.now_ms();
    for _ in 0..TRIES {
        let (mut all, version) = match tracker.source_checks::<Checks>().await {
            Ok(Some((c, v))) => (c, Some(v)),
            Ok(None) => (Checks::default(), None),
            Err(_) => return down(),
        };
        all.prune(now);
        // Asking again while the same check waits answers the same id.
        if let Some(same) = all
            .checks
            .iter()
            .find(|c| c.done_ms.is_none() && c.source == source && c.rules == rules)
        {
            return (StatusCode::ACCEPTED, Json(same.answer())).into_response();
        }
        if all.pending() >= MAX_PENDING {
            let mut res = refused(
                StatusCode::TOO_MANY_REQUESTS,
                "the team has too many checks waiting; try again when they finish",
                "too_many_checks",
            );
            res.headers_mut().insert(
                axum::http::header::RETRY_AFTER,
                axum::http::HeaderValue::from_static("30"),
            );
            return res;
        }
        let check = Check {
            id: id.clone(),
            source: source.to_owned(),
            rules: rules.clone(),
            draft,
            by: who.by.as_str().to_owned(),
            asked_ms: now,
            done_ms: None,
            report: None,
        };
        let answer = check.answer();
        all.checks.push(check);
        // The oldest reports make room; waiting checks are fewer than the cap.
        while all.checks.len() > MAX_KEPT {
            let Some(i) = all.checks.iter().position(|c| c.done_ms.is_some()) else {
                break;
            };
            all.checks.remove(i);
        }
        match tracker.put_source_checks(&all, version).await {
            Ok(true) => {
                app.checks_changed.send_modify(|n| *n += 1);
                return (StatusCode::ACCEPTED, Json(answer)).into_response();
            }
            Ok(false) => continue,
            Err(_) => return down(),
        }
    }
    down()
}

/// `GET /v1/teams/{team}/sources/{source}/check/{id}`: the check, waiting or
/// with its report, for the dashboard to poll.
pub(super) async fn read<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    source: &str,
    id: &str,
    headers: &axum::http::HeaderMap,
) -> Response {
    let who = match who(app, team, headers, Power::Viewer) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let Some(tracker) = app.teams.find(&who.team).and_then(|t| t.tracker()) else {
        return team_unavailable();
    };
    let now = app.leases.now_ms();
    match tracker.source_checks::<Checks>().await {
        Ok(Some((all, _))) => match all
            .checks
            .iter()
            .find(|c| c.id == id && c.source == source && c.live(now))
        {
            Some(c) => Json(c.answer()).into_response(),
            None => unknown_check(),
        },
        Ok(None) => unknown_check(),
        Err(_) => down(),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportBody {
    report: serde_json::Map<String, Value>,
}

/// `PUT /v1/ingest/checks/{id}` `{report}`: a worker of the team writes a
/// check's report. Only for a source the token's vendor may serve, at most
/// 64 KiB. A check already reported keeps its first report.
pub(crate) async fn report<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let worker = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    if body.len() > MAX_REPORT_BYTES {
        return refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "a report is at most 64 KiB",
            "too_big",
        );
    }
    let b: ReportBody = match serde_json::from_slice(&body) {
        Ok(b) => b,
        Err(e) => {
            return refused(
                StatusCode::BAD_REQUEST,
                &format!("the body does not parse: {e}"),
                "invalid",
            );
        }
    };
    let Some(org) = call.teams.org().map(|o| o.org.clone()) else {
        return refused(
            StatusCode::NOT_FOUND,
            "this tracker runs without teams: set KBL_ORG_NAMESPACE",
            "teams_off",
        );
    };
    let team = call.team.name().clone();
    let tracker = call.tracker().clone();
    let now = app.leases.now_ms();
    for _ in 0..TRIES {
        let (mut all, version) = match tracker.source_checks::<Checks>().await {
            Ok(Some((c, v))) => (c, v),
            Ok(None) => return unknown_check(),
            Err(_) => return down(),
        };
        all.prune(now);
        let Some(check) = all.checks.iter_mut().find(|c| c.id == id) else {
            return unknown_check();
        };
        // The source must still be the team's, on a connection to the
        // vendor this token is tied to.
        let serves = org.with_view(|s, _| {
            s.connected(&check.source)
                .filter(|c| c.team == team)
                .and_then(|c| s.connection(&team, &c.connection))
                .is_some_and(|c| worker.source.as_deref().is_none_or(|v| v == c.vendor))
        });
        match serves {
            None => return crate::http::org_unavailable(),
            Some(false) => {
                return denied((
                    StatusCode::FORBIDDEN,
                    "this ingest token does not serve that check's source",
                ));
            }
            Some(true) => {}
        }
        if check.done_ms.is_some() {
            return Json(json!({ "stored": false })).into_response();
        }
        check.done_ms = Some(now);
        check.report = Some(Value::Object(b.report.clone()));
        match tracker.put_source_checks(&all, Some(version)).await {
            Ok(true) => return Json(json!({ "stored": true })).into_response(),
            Ok(false) => continue,
            Err(_) => return down(),
        }
    }
    down()
}
