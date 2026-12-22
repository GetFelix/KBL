//! The Sources routes: a team's connections, the sources it connected with
//! their rules, its rule templates, and pause, resume and remove. Each write
//! is one org record, checked by the fold. Rules are checked here first by
//! the same core code, so a refusal says why.
//!
//! A person of the team reads. A team admin (by the org log) or an org admin
//! writes. Connecting sources and rotating a secret are for an org admin
//! until a person proof lets a team admin connect.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::body::to_bytes;
use axum::extract::Request;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use kbl_core::names::Key;
use kbl_core::org::{
    ConnectedSource, MAX_CONNECT_RECORD_BYTES, MAX_RULES_RECORD_BYTES, MAX_SOURCES_PER_RECORD,
    OrgRecord, Role, SourceRules, TeamName,
};
use kbl_core::org_fold::{Applied, OrgState};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::org::org_error;
use super::{App, Caller, bearer, denied, refused};
use crate::felix::Broker;
use crate::org::Org;

pub(super) mod checks;
pub(crate) mod secrets;

/// How long a file-managed worker's config call keeps its team from being
/// made tracker-managed. Past it the worker is taken to be gone.
pub(super) const FILE_MANAGED_HOLD: Duration = Duration::from_secs(3600);

/// A page when `limit` is not given, and the most a page may hold.
const PAGE: usize = 50;
const MAX_PAGE: usize = 200;

/// Room for the JSON around a record's own cap.
const MAX_CONNECT_BODY: usize = MAX_CONNECT_RECORD_BYTES + 16 * 1024;
const MAX_RULES_BODY: usize = MAX_RULES_RECORD_BYTES + 4 * 1024;
const MAX_SMALL_BODY: usize = 64 * 1024;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Power {
    Viewer,
    TeamAdmin,
    OrgAdmin,
}

/// Who is calling, in which team, and what they may do there.
pub(super) struct Who<B> {
    pub(super) org: Arc<Org<B>>,
    pub(super) team: TeamName,
    pub(super) by: Key,
    pub(super) power: Power,
}

/// Serves `/v1/teams/{team}/connections...`, `/sources...`, `/rule-templates...`
/// and `/worker-keys...`.
pub(super) async fn route<B: Broker>(
    app: Arc<App<B>>,
    team: &str,
    rest: &str,
    req: Request,
) -> Response {
    let method = req.method().clone();
    let (head, tail) = match rest.split_once('/') {
        Some((h, t)) => (h, Some(t)),
        None => (rest, None),
    };
    match (head, tail, method) {
        ("connections", None, Method::GET) => list_connections(&app, team, req).await,
        ("connections", None, Method::POST) => set_connection(&app, team, req).await,
        ("connections", Some(name), Method::DELETE) if !name.contains('/') => {
            remove_connection(&app, team, name, req).await
        }
        ("connections", Some(tail), Method::PUT) => match tail.strip_suffix("/secret") {
            Some(name) if !name.contains('/') => secrets::put_secret(&app, team, name, req).await,
            _ => StatusCode::NOT_FOUND.into_response(),
        },
        ("worker-keys", Some(group), Method::GET) if !group.contains('/') => {
            secrets::list_keys(&app, team, group, req).await
        }
        ("worker-keys", Some(group), Method::POST) if !group.contains('/') => {
            secrets::add_key(&app, team, group, req).await
        }
        ("worker-keys", Some(tail), Method::DELETE) => {
            let tail = tail.to_owned();
            secrets::retire_key(&app, team, &tail, req).await
        }
        ("connections", Some(tail), Method::POST) => match tail.strip_suffix("/rotate") {
            Some(name) if !name.contains('/') => rotate(&app, team, name, req).await,
            _ => StatusCode::NOT_FOUND.into_response(),
        },
        ("sources", None, Method::GET) => list_sources(&app, team, req).await,
        ("sources", None, Method::POST) => connect(&app, team, req).await,
        ("sources", Some(verb @ ("pause" | "resume" | "remove")), Method::POST) => {
            bulk(&app, team, verb, req).await
        }
        ("sources", Some(tail), Method::POST) if tail.ends_with("/check") => {
            let source = tail.strip_suffix("/check").unwrap_or(tail);
            checks::ask(&app, team, &decode(source), req).await
        }
        ("sources", Some(tail), Method::GET) if tail.contains("/check/") => {
            match tail.rsplit_once("/check/") {
                Some((source, id)) if !id.contains('/') => {
                    checks::read(&app, team, &decode(source), id, req.headers()).await
                }
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        }
        ("sources", Some(tail), Method::PUT) => match tail.strip_suffix("/rules") {
            Some(source) => set_rules(&app, team, &decode(source), req).await,
            None => StatusCode::NOT_FOUND.into_response(),
        },
        ("sources", Some(source), Method::GET) => {
            source_detail(&app, team, &decode(source), req.headers()).await
        }
        ("rule-templates", None, Method::GET) => list_templates(&app, team, req).await,
        ("rule-templates", Some(name), Method::PUT) if !name.contains('/') => {
            set_template(&app, team, name, req).await
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

/// The caller in `team`, refused unless they hold at least `need`.
pub(super) fn who<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    headers: &HeaderMap,
    need: Power,
) -> Result<Who<B>, Box<Response>> {
    let Some(side) = app.teams.org() else {
        return Err(Box::new(refused(
            StatusCode::NOT_FOUND,
            "this tracker runs without teams: set KBL_ORG_NAMESPACE",
            "teams_off",
        )));
    };
    let org = side.org.clone();
    let Some(team) = TeamName::new(team)
        .ok()
        .filter(|t| app.teams.find(t).is_some())
    else {
        return Err(Box::new(refused(
            StatusCode::NOT_FOUND,
            "no such team",
            "unknown_team",
        )));
    };
    let unknown = || {
        Box::new(denied((
            StatusCode::UNAUTHORIZED,
            "unknown or missing token",
        )))
    };
    let token = bearer(headers).ok_or_else(unknown)?;
    let (by, power) = if let Some(person) = app.teams.org_admin(token) {
        (person, Power::OrgAdmin)
    } else {
        let found = app
            .teams
            .who(token)
            .map_err(|_| Box::new(super::org_unavailable()))?;
        if found.is_empty() {
            return Err(unknown());
        }
        let person = found.into_iter().find_map(|(t, c)| match c {
            Caller::Person(p) if *t.name() == team => Some(p),
            _ => None,
        });
        let Some(person) = person else {
            return Err(Box::new(refused(
                StatusCode::FORBIDDEN,
                "this call is for a person of the team",
                "not_a_team_person",
            )));
        };
        let role = org
            .with_view(|s, _| s.role_in(&team, &person))
            .ok_or_else(|| Box::new(super::org_unavailable()))?;
        let power = match role {
            Some(Role::OrgAdmin) => Power::OrgAdmin,
            Some(Role::Admin) => Power::TeamAdmin,
            _ => Power::Viewer,
        };
        (person, power)
    };
    if power < need {
        let (msg, why) = match need {
            Power::OrgAdmin => ("this call is for an org admin", "org_admin_required"),
            _ => ("this call is for a team admin", "team_admin_required"),
        };
        return Err(Box::new(refused(StatusCode::FORBIDDEN, msg, why)));
    }
    Ok(Who {
        org,
        team,
        by,
        power,
    })
}

/// The body as `T`, read only after the caller was let in.
pub(super) async fn body<T: DeserializeOwned>(
    req: Request,
    limit: usize,
) -> Result<T, Box<Response>> {
    let bytes = to_bytes(req.into_body(), limit).await.map_err(|_| {
        Box::new(refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "the body is too large",
            "too_big",
        ))
    })?;
    serde_json::from_slice(&bytes).map_err(|e| {
        Box::new(refused(
            StatusCode::BAD_REQUEST,
            &format!("the body does not parse: {e}"),
            "invalid",
        ))
    })
}

/// The org state as last folded, or 503 while the lease does not back it.
fn view<B: Broker, T>(who: &Who<B>, f: impl FnOnce(&OrgState) -> T) -> Result<T, Box<Response>> {
    who.org
        .with_view(|s, _| f(s))
        .ok_or_else(|| Box::new(super::org_unavailable()))
}

pub(super) async fn write<B: Broker>(who: &Who<B>, record: OrgRecord) -> Response {
    match who.org.append(who.by.clone(), record).await {
        Ok((applied, offset)) => Json(json!({
            "changed": applied == Applied::Changed,
            "offset": offset,
        }))
        .into_response(),
        Err(e) => org_error(e),
    }
}

fn bad_rules(why: &str) -> Response {
    refused(StatusCode::BAD_REQUEST, why, "bad_rules")
}

/// A path segment with its `%XX` escapes undone, so `github%3Ao%2Fr` and
/// `github:o/r` name one source.
fn decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(Some(h)), Some(Some(l))) = (
                bytes.get(i + 1).map(|b| hex(*b)),
                bytes.get(i + 2).map(|b| hex(*b)),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Deserialize)]
struct Paging {
    limit: Option<usize>,
    after: Option<String>,
}

fn paging(req: &Request) -> Result<(usize, Option<String>), Box<Response>> {
    let q = req.uri().query().unwrap_or("");
    let p: Paging = query_paging(q).ok_or_else(|| {
        Box::new(refused(
            StatusCode::BAD_REQUEST,
            "limit is a number",
            "invalid",
        ))
    })?;
    Ok((p.limit.unwrap_or(PAGE).clamp(1, MAX_PAGE), p.after))
}

/// `limit` and `after` from a query string.
fn query_paging(q: &str) -> Option<Paging> {
    let mut p = Paging {
        limit: None,
        after: None,
    };
    for pair in q.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = decode(&v.replace('+', " "));
        match k {
            "limit" => p.limit = Some(v.parse().ok()?),
            "after" => p.after = Some(v),
            _ => {}
        }
    }
    Some(p)
}

/// The team saw a worker whose `ingest.json` has rules within the hold.
fn file_managed_lately<B>(app: &App<B>, team: &TeamName) -> bool {
    app.file_managed
        .lock()
        .expect("file managed lock")
        .get(team)
        .is_some_and(|at| at.elapsed() < FILE_MANAGED_HOLD)
}

fn config_conflict() -> Response {
    refused(
        StatusCode::CONFLICT,
        "a worker of this team takes its rules from ingest.json; remove them there first",
        "config_conflict",
    )
}

// --- Connections ---

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectionBody {
    name: Key,
    vendor: String,
    group: Key,
    pool: Key,
    /// `none`, `file:<name>`, or the connection's own `sealed:<name>` to keep
    /// a pasted secret.
    secret: String,
}

/// `GET /v1/teams/{team}/connections?limit=&after=`. The secret reference
/// is a name, never a secret.
async fn list_connections<B: Broker>(app: &Arc<App<B>>, team: &str, req: Request) -> Response {
    let who = match who(app, team, req.headers(), Power::Viewer) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let (limit, after) = match paging(&req) {
        Ok(p) => p,
        Err(res) => return *res,
    };
    let page = view(&who, |s| {
        let mut rows: Vec<Value> = s
            .connections_in(&who.team)
            .filter(|(n, _)| after.as_deref().is_none_or(|a| n.as_str() > a))
            .take(limit + 1)
            .map(|(name, c)| {
                json!({
                    "name": name,
                    "vendor": c.vendor,
                    "group": c.group,
                    "pool": c.pool,
                    "secret": c.secret,
                    "secret_version": c.secret_version,
                    "app": c.app,
                    "keys": secrets::key_rows(s, &who.team, &c.group),
                    "sources": c.sources.len(),
                    "active_sources": s.active_sources(c).len(),
                })
            })
            .collect();
        let next = (rows.len() > limit).then(|| {
            rows.truncate(limit);
            rows.last().map(|r| r["name"].clone())
        });
        (rows, next.flatten(), s.format())
    });
    let (mut rows, next, format) = match page {
        Ok(v) => v,
        Err(res) => return *res,
    };
    // Who serves each connection, and what its pasted secret is sealed to,
    // from the team's cache. A cache that cannot be read leaves them null.
    if let Some(tracker) = app.teams.find(&who.team).and_then(|t| t.tracker()) {
        let now = app.leases.now_ms();
        for row in &mut rows {
            let (Ok(name), Ok(group)) = (
                Key::new(row["name"].as_str().unwrap_or_default()),
                Key::new(row["group"].as_str().unwrap_or_default()),
            ) else {
                continue;
            };
            row["workers"] = json!(super::ingest::leases::workers(&tracker, &group, now).await);
            if row["secret"].as_str() == Some(secrets::sealed_ref(&name).as_str()) {
                let version = row["secret_version"].as_u64().unwrap_or(0);
                if let Some(s) = secrets::standing(&tracker, &name, version).await {
                    row["sealed_to"] = json!(s.sealed_to);
                    row["rotate_at_vendor"] = json!(s.exposed);
                    row["expires"] = json!(s.expires);
                }
            }
        }
    }
    Json(json!({ "connections": rows, "next": next, "org_format": format })).into_response()
}

/// How the workers of each connection named in `rows` stand, by connection
/// name: [`super::ingest::leases::workers`] for the connection's group.
async fn workers_of<B: Broker>(
    app: &Arc<App<B>>,
    who: &Who<B>,
    rows: &[Value],
) -> serde_json::Map<String, Value> {
    let names: std::collections::BTreeSet<&str> = rows
        .iter()
        .filter_map(|r| r["connection"].as_str())
        .collect();
    let groups: Vec<(String, Key)> = view(who, |s| {
        names
            .iter()
            .filter_map(|n| {
                let n = Key::new(*n).ok()?;
                let c = s.connection(&who.team, &n)?;
                Some((n.as_str().to_owned(), c.group.clone()))
            })
            .collect()
    })
    .unwrap_or_default();
    let mut out = serde_json::Map::new();
    let Some(tracker) = app.teams.find(&who.team).and_then(|t| t.tracker()) else {
        return out;
    };
    let now = app.leases.now_ms();
    for (name, group) in groups {
        let w = super::ingest::leases::workers(&tracker, &group, now).await;
        out.insert(name, json!(w));
    }
    out
}

/// `POST /v1/teams/{team}/connections`: `connection_set`. The sources it
/// serves are kept: they change with `sources_connected` and `source_removed`.
async fn set_connection<B: Broker>(app: &Arc<App<B>>, team: &str, req: Request) -> Response {
    let who = match who(app, team, req.headers(), Power::TeamAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let b: ConnectionBody = match body(req, MAX_SMALL_BODY).await {
        Ok(b) => b,
        Err(res) => return *res,
    };
    if !kbl_core::intake::VENDORS.contains(&b.vendor.as_str()) {
        return refused(
            StatusCode::BAD_REQUEST,
            "vendor is github, gitlab, jira or ado",
            "invalid",
        );
    }
    let current = match view(&who, |s| s.connection(&who.team, &b.name).cloned()) {
        Ok(c) => c,
        Err(res) => return *res,
    };
    let sealed = secrets::sealed_ref(&b.name);
    let was_sealed = current
        .as_ref()
        .is_some_and(|c| c.secret.as_deref() == Some(sealed.as_str()));
    // A pasted secret comes only through `PUT .../secret`, sealed in the
    // browser; this call may keep it but not point at one.
    if b.secret.starts_with("sealed:") && !(was_sealed && b.secret == sealed) {
        return refused(
            StatusCode::BAD_REQUEST,
            "paste a secret with PUT /v1/teams/{team}/connections/{name}/secret",
            "invalid",
        );
    }
    // Replacing a pasted secret is the org admin's, as pasting it is.
    if was_sealed && b.secret != sealed && who.power < Power::OrgAdmin {
        return refused(
            StatusCode::FORBIDDEN,
            "replacing a pasted secret is for an org admin",
            "org_admin_required",
        );
    }
    let (sources, app_kept) = match &current {
        // The App's private key is the secret, so the App goes with it.
        Some(c) if c.secret.as_deref() == Some(b.secret.as_str()) => {
            (c.sources.clone(), c.app.clone())
        }
        Some(c) => (c.sources.clone(), None),
        None => (Vec::new(), None),
    };
    let record = OrgRecord::ConnectionSet {
        team: who.team.clone(),
        name: b.name,
        vendor: b.vendor,
        group: b.group,
        pool: b.pool,
        sources,
        secret: Some(b.secret),
        app: app_kept,
    };
    write(&who, record).await
}

/// `DELETE /v1/teams/{team}/connections/{name}`: `connection_removed`,
/// refused while the connection serves a source.
async fn remove_connection<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    name: &str,
    req: Request,
) -> Response {
    let who = match who(app, team, req.headers(), Power::TeamAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let Ok(name) = Key::new(decode(name)) else {
        return refused(
            StatusCode::BAD_REQUEST,
            "a connection name is a key",
            "invalid",
        );
    };
    let record = OrgRecord::ConnectionRemoved {
        team: who.team.clone(),
        name,
    };
    write(&who, record).await
}

/// `POST /v1/teams/{team}/connections/{name}/rotate`: `connection_rotated`
/// with the next version, so its workers read the secret again. Org admin.
async fn rotate<B: Broker>(app: &Arc<App<B>>, team: &str, name: &str, req: Request) -> Response {
    let who = match who(app, team, req.headers(), Power::OrgAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let Ok(name) = Key::new(decode(name)) else {
        return refused(
            StatusCode::BAD_REQUEST,
            "a connection name is a key",
            "invalid",
        );
    };
    let version = match view(&who, |s| {
        s.connection(&who.team, &name).map(|c| c.secret_version)
    }) {
        Ok(Some(v)) => v + 1,
        Ok(None) => {
            return refused(
                StatusCode::NOT_FOUND,
                "no such connection",
                "unknown_connection",
            );
        }
        Err(res) => return *res,
    };
    let record = OrgRecord::ConnectionRotated {
        team: who.team.clone(),
        name,
        version,
    };
    write(&who, record).await
}

// --- Sources ---

/// One row of the sources list: no rules, which the detail call answers.
fn source_row(s: &OrgState, source: &str, cs: &kbl_core::org_fold::ConnectedSource) -> Value {
    let vendor = s
        .connection(&cs.team, &cs.connection)
        .map(|c| c.vendor.clone());
    json!({
        "source": source,
        "connection": cs.connection,
        "vendor": vendor,
        "level": cs.level,
        "paused": cs.paused,
        "template": cs.rules.template,
        "rules": cs.rules.rules.len(),
        "changed_ms": cs.changed_ms,
    })
}

/// `GET /v1/teams/{team}/sources?limit=&after=`: the team's connected
/// sources in id order, a page at a time.
async fn list_sources<B: Broker>(app: &Arc<App<B>>, team: &str, req: Request) -> Response {
    let who = match who(app, team, req.headers(), Power::Viewer) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let (limit, after) = match paging(&req) {
        Ok(p) => p,
        Err(res) => return *res,
    };
    let page = view(&who, |s| {
        let mut rows: Vec<Value> = s
            .connected_in(&who.team, after.as_deref())
            .take(limit + 1)
            .map(|(src, cs)| source_row(s, src, cs))
            .collect();
        let next = (rows.len() > limit).then(|| {
            rows.truncate(limit);
            rows.last().map(|r| r["source"].clone())
        });
        (rows, next.flatten())
    });
    let (rows, next) = match page {
        Ok(v) => v,
        Err(res) => return *res,
    };
    // The page's connections, each with how its workers stand, so the page
    // can say plainly when nothing polls a source.
    let workers = workers_of(app, &who, &rows).await;
    Json(json!({ "sources": rows, "next": next, "workers": workers })).into_response()
}

/// `GET /v1/teams/{team}/sources/{source}`: the source with its rules as
/// saved and as its worker reads them.
async fn source_detail<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    source: &str,
    headers: &HeaderMap,
) -> Response {
    let who = match who(app, team, headers, Power::Viewer) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let found = view(&who, |s| {
        let cs = s.connected(source).filter(|c| c.team == who.team)?;
        let mut row = source_row(s, source, cs);
        row["rules"] = json!(cs.rules);
        row["effective"] = json!(s.effective_rules(source));
        Some(row)
    });
    match found {
        Ok(Some(mut v)) => {
            let workers = workers_of(app, &who, std::slice::from_ref(&v)).await;
            v["workers"] = workers.into_values().next().unwrap_or(Value::Null);
            Json(v).into_response()
        }
        Ok(None) => refused(
            StatusCode::NOT_FOUND,
            "the team has no such connected source",
            "unknown_source",
        ),
        Err(res) => *res,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectBody {
    connection: Key,
    sources: Vec<ConnectedSource>,
}

/// `POST /v1/teams/{team}/sources`: one `sources_connected` of up to 100
/// sources, saved paused with their rules. Org admin, with no person proof.
async fn connect<B: Broker>(app: &Arc<App<B>>, team: &str, req: Request) -> Response {
    let who = match who(app, team, req.headers(), Power::OrgAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let b: ConnectBody = match body(req, MAX_CONNECT_BODY).await {
        Ok(b) => b,
        Err(res) => return *res,
    };
    if b.sources.is_empty() || b.sources.len() > MAX_SOURCES_PER_RECORD {
        return refused(
            StatusCode::BAD_REQUEST,
            "a connect names 1 to 100 sources",
            "too_many",
        );
    }
    if file_managed_lately(app, &who.team) {
        return config_conflict();
    }
    let problem = view(&who, |s| {
        b.sources.iter().find_map(|cs| {
            s.explain_rules(&who.team, &b.connection, &cs.source, cs.level, &cs.choice())
                .map(|why| format!("{}: {why}", cs.source))
        })
    });
    match problem {
        Ok(Some(why)) => return bad_rules(&why),
        Ok(None) => {}
        Err(res) => return *res,
    }
    let record = OrgRecord::SourcesConnected {
        team: who.team.clone(),
        connection: b.connection,
        sources: b.sources,
    };
    write(&who, record).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RulesBody {
    #[serde(default)]
    template: Option<Key>,
    #[serde(default)]
    overrides: Map<String, Value>,
    #[serde(default)]
    rules: Vec<Value>,
}

/// `PUT /v1/teams/{team}/sources/{source}/rules`: `rules_set`. The source
/// id may be sent as is or percent-encoded.
async fn set_rules<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    source: &str,
    req: Request,
) -> Response {
    let who = match who(app, team, req.headers(), Power::TeamAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let b: RulesBody = match body(req, MAX_RULES_BODY).await {
        Ok(b) => b,
        Err(res) => return *res,
    };
    let choice = SourceRules {
        template: b.template,
        overrides: b.overrides,
        rules: b.rules,
    };
    let problem = view(&who, |s| {
        let cs = s.connected(source).filter(|c| c.team == who.team)?;
        Some(s.explain_rules(&who.team, &cs.connection, source, cs.level, &choice))
    });
    match problem {
        Ok(None) => {
            return refused(
                StatusCode::NOT_FOUND,
                "the team has no such connected source",
                "unknown_source",
            );
        }
        Ok(Some(Some(why))) => return bad_rules(&why),
        Ok(Some(None)) => {}
        Err(res) => return *res,
    }
    let record = OrgRecord::RulesSet {
        team: who.team.clone(),
        source: source.to_owned(),
        template: choice.template,
        overrides: choice.overrides,
        rules: choice.rules,
    };
    write(&who, record).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BulkBody {
    sources: Vec<String>,
}

/// `POST /v1/teams/{team}/sources/pause`, `/resume`, `/remove`: one record
/// for up to 100 sources. Workers drop a paused or removed source before
/// their next repo read.
async fn bulk<B: Broker>(app: &Arc<App<B>>, team: &str, verb: &str, req: Request) -> Response {
    let who = match who(app, team, req.headers(), Power::TeamAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let b: BulkBody = match body(req, MAX_SMALL_BODY).await {
        Ok(b) => b,
        Err(res) => return *res,
    };
    if b.sources.is_empty() || b.sources.len() > MAX_SOURCES_PER_RECORD {
        return refused(
            StatusCode::BAD_REQUEST,
            "a call names 1 to 100 sources",
            "too_many",
        );
    }
    if verb == "resume" && file_managed_lately(app, &who.team) {
        return config_conflict();
    }
    let unknown = view(&who, |s| {
        b.sources
            .iter()
            .find(|src| match verb {
                "remove" => s.source_owner(src) != Some(&who.team) && !s.is_removed(&who.team, src),
                _ => !s.connected(src).is_some_and(|c| c.team == who.team),
            })
            .cloned()
    });
    match unknown {
        Ok(Some(src)) => {
            return refused(
                StatusCode::NOT_FOUND,
                &format!("the team has no source {src}"),
                "unknown_source",
            );
        }
        Ok(None) => {}
        Err(res) => return *res,
    }
    let (team, sources) = (who.team.clone(), b.sources);
    let record = match verb {
        "pause" => OrgRecord::SourcePaused { team, sources },
        "resume" => OrgRecord::SourceResumed { team, sources },
        _ => OrgRecord::SourceRemoved { team, sources },
    };
    write(&who, record).await
}

// --- Templates ---

/// `GET /v1/teams/{team}/rule-templates?limit=&after=`, with their rules.
async fn list_templates<B: Broker>(app: &Arc<App<B>>, team: &str, req: Request) -> Response {
    let who = match who(app, team, req.headers(), Power::Viewer) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let (limit, after) = match paging(&req) {
        Ok(p) => p,
        Err(res) => return *res,
    };
    let after = match after.map(Key::new).transpose() {
        Ok(a) => a,
        Err(_) => return refused(StatusCode::BAD_REQUEST, "after is a key", "invalid"),
    };
    let page = view(&who, |s| {
        let mut rows: Vec<Value> = s
            .templates_in(&who.team, after.as_ref())
            .take(limit + 1)
            .map(|(name, rules)| json!({ "name": name, "rules": rules }))
            .collect();
        let next = (rows.len() > limit).then(|| {
            rows.truncate(limit);
            rows.last().map(|r| r["name"].clone())
        });
        json!({ "templates": rows, "next": next.flatten() })
    });
    match page {
        Ok(v) => Json(v).into_response(),
        Err(res) => *res,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateBody {
    rules: Vec<Value>,
}

/// `PUT /v1/teams/{team}/rule-templates/{name}`: `rules_template_set`,
/// refused when a rule names a `repo` or a source naming it would not pass.
async fn set_template<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    name: &str,
    req: Request,
) -> Response {
    let who = match who(app, team, req.headers(), Power::TeamAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let Ok(name) = Key::new(decode(name)) else {
        return refused(
            StatusCode::BAD_REQUEST,
            "a template name is a key",
            "invalid",
        );
    };
    let b: TemplateBody = match body(req, MAX_RULES_BODY).await {
        Ok(b) => b,
        Err(res) => return *res,
    };
    match view(&who, |s| s.explain_template(&who.team, &name, &b.rules)) {
        Ok(Some(why)) => return bad_rules(&why),
        Ok(None) => {}
        Err(res) => return *res,
    }
    let record = OrgRecord::RulesTemplateSet {
        team: who.team.clone(),
        name,
        rules: b.rules,
    };
    write(&who, record).await
}

/// Notes a config call from a worker whose `ingest.json` has rules.
pub(super) fn saw_file_managed<B>(app: &App<B>, team: &TeamName) {
    app.file_managed
        .lock()
        .expect("file managed lock")
        .insert(team.clone(), Instant::now());
}
