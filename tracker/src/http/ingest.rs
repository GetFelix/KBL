//! The calls only the ingest worker makes: the upstream sync records, the
//! roots it imported, its saved state, and the config the org log holds for
//! its worker group. Its token cannot claim work or write the records a
//! person writes.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use kbl_core::names::Key;
use kbl_core::org::{TeamName, TokenHash};
use kbl_core::org_fold::OrgState;
use kbl_core::work::WorkRecord;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::{App, Call, Caller, StatusCode, denied, refused, reply};
use crate::config::Worker;
use crate::felix::Broker;
use crate::tracker::{FeatureWant, Shut};

pub(super) fn routes<B: Broker>() -> Router<Arc<App<B>>> {
    Router::new()
        .route("/v1/ingest/records", post(record::<B>))
        .route("/v1/ingest/roots", get(roots::<B>))
        .route("/v1/ingest/features", get(features::<B>))
        .route("/v1/ingest/specs", post(spec_put::<B>))
        .route("/v1/ingest/docs", post(doc_put::<B>))
        // A call-graph file is up to 16 MiB of JSON, sent as the raw body.
        .route(
            "/v1/ingest/callgraphs",
            post(callgraph_put::<B>)
                .layer(DefaultBodyLimit::max(kbl_core::callgraph::MAX_INDEX_BYTES)),
        )
        // A repo's architecture files as JSON text: at most 4 MiB of text,
        // which escaping can at most double.
        .route(
            "/v1/ingest/architecture",
            post(architecture_put::<B>).layer(DefaultBodyLimit::max(
                2 * kbl_core::architecture::MAX_TOTAL_BYTES + (64 << 10),
            )),
        )
        // The same files at a request's head, and at its base when asked.
        .route(
            "/v1/ingest/architecture/request",
            post(architecture_request::<B>).layer(DefaultBodyLimit::max(
                4 * kbl_core::architecture::MAX_TOTAL_BYTES + (64 << 10),
            )),
        )
        .route(
            "/v1/ingest/slices",
            post(slice_put::<B>).layer(DefaultBodyLimit::max(kbl_core::callgraph::MAX_SLICE_BYTES)),
        )
        .route("/v1/ingest/decide", post(decide::<B>))
        .route("/v1/ingest/logins/prove", post(prove_login::<B>))
        .route(
            "/v1/ingest/state/{source}",
            get(load::<B>)
                .put(save::<B>)
                .delete(delete_old::<B>)
                // 4 MiB of state, with room for the lease claim around it.
                .layer(DefaultBodyLimit::max(5 << 20)),
        )
        .route("/v1/ingest/status/{source}", put(status::<B>))
        .route("/v1/ingest/config", get(config::<B>))
        .route("/v1/ingest/leases", put(leases::heartbeat::<B>))
        .route(
            "/v1/ingest/secrets/{name}",
            get(sealed_secret::<B>).put(reseal_secret::<B>),
        )
        .route(
            "/v1/ingest/checks/{id}",
            put(super::sources::checks::report::<B>),
        )
        .route(
            "/v1/ingest/backoff/{pool}",
            get(backoff_get::<B>).put(backoff_put::<B>),
        )
}

mod fence;
pub(super) mod leases;

/// Config long polls held at once across the tracker. One per worker; well
/// past the 200 workers the design is sized for.
pub(super) const MAX_HELD_POLLS: usize = 1024;

/// Held polls per team: a team's workers, with room to spare.
pub(super) const MAX_HELD_POLLS_PER_TEAM: usize = 256;

/// The longest a config poll is held, as `wait` asks.
const MAX_WAIT: Duration = Duration::from_secs(60);

/// How often a held poll looks for checks queued on another tracker. One
/// queued here wakes it at once.
const CHECKS_RECHECK: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
struct ConfigQuery {
    group: String,
    #[serde(default)]
    wait: u64,
    /// The worker's instance, as its lease heartbeat names it. With it the
    /// answer adds what the worker is assigned and the leases it holds.
    #[serde(default)]
    instance: Option<String>,
    /// `file` from a worker whose `ingest.json` has rules. Its team cannot
    /// also have sources connected on the tracker.
    #[serde(default)]
    managed: Option<String>,
}

#[derive(Deserialize)]
struct BackoffBody {
    /// Seconds the vendor asked the pool to wait, from now.
    wait_s: u64,
}

#[derive(Deserialize)]
struct RecordBody {
    record: WorkRecord,
    #[serde(default)]
    lease: Option<fence::Claim>,
}

#[derive(Deserialize)]
struct SaveBody {
    state: serde_json::Value,
    /// The version the state was read at; none when it was absent.
    version: Option<u64>,
    #[serde(default)]
    lease: Option<fence::Claim>,
}

#[derive(Deserialize)]
struct DeleteQuery {
    version: u64,
}

#[derive(Deserialize)]
struct StatusBody {
    ok: bool,
    #[serde(default)]
    items: u64,
    #[serde(default)]
    lease: Option<fence::Claim>,
}

const STATE_OF_OTHER: super::Denied = (
    StatusCode::FORBIDDEN,
    "this ingest token keeps another source's state",
);

impl<B> Call<B> {
    pub(super) fn worker(&self) -> Result<Worker, super::Denied> {
        match &self.caller {
            Caller::Ingest(w) => Ok(w.clone()),
            _ => Err((StatusCode::FORBIDDEN, "this call is for an ingest token")),
        }
    }
}

async fn record<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Json(body): Json<RecordBody>,
) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    // With teams on, a record about another team's source or one this team
    // removed is refused, whatever the worker's own config says.
    let closed = match shut(&app, &call, &w) {
        Ok(c) => c,
        Err(res) => return *res,
    };
    if call.teams.org().is_some() {
        let sources = match call.tracker().ingest_record_sources(&body.record).await {
            Ok(s) => s,
            Err(e) => return reply(Err(e)),
        };
        if let Err(res) = fence::check(&call, &w.key, body.lease.as_ref(), &sources).await {
            return *res;
        }
    }
    reply(
        call.tracker()
            .ingest_record_checked(w.key, w.source.as_deref(), body.record, closed.as_ref())
            .await,
    )
}

/// What `team` may not reach: the sources another team owns and those it
/// removed, and, for a worker bound to the team, every source it does not
/// own. The sets are kept per org offset so a burst of records folds the org
/// once. None while the org view is not backed.
fn closed_to<B: Broker>(
    app: &App<B>,
    org: &crate::org::Org<B>,
    team: &TeamName,
    worker: &Worker,
) -> Option<Shut> {
    let offset = org.with_view(|_, at| at)?;
    let kept = app.closed.lock().expect("closed lock").get(team).cloned();
    let sets = match kept {
        Some((at, sets)) if at == offset => sets,
        _ => {
            let (at, sets) = org.with_view(|state, at| {
                let sets = (
                    Arc::new(state.closed_to(team)),
                    Arc::new(state.owned_by(team)),
                );
                (at, sets)
            })?;
            app.closed
                .lock()
                .expect("closed lock")
                .insert(team.clone(), (at, sets.clone()));
            sets
        }
    };
    let (closed, owned) = sets;
    Some(Shut::new(closed, worker.team_bound.then_some(owned)))
}

/// [`closed_to`] for the caller's team; nothing is shut without teams.
fn shut<B: Broker>(
    app: &App<B>,
    call: &Call<B>,
    worker: &Worker,
) -> Result<Option<Shut>, Box<Response>> {
    let Some(o) = call.teams.org() else {
        return Ok(None);
    };
    closed_to(app, &o.org, call.team.name(), worker)
        .map(Some)
        .ok_or_else(|| Box::new(super::org_unavailable()))
}

#[derive(Deserialize)]
struct SpecBody {
    text: String,
}

#[derive(Deserialize, Default)]
struct FeatureParams {
    source: Option<String>,
    /// The repos the worker serves, comma separated.
    repos: Option<String>,
    after: Option<String>,
    limit: Option<usize>,
}

/// `GET /v1/ingest/features`: a page of the open features of the worker's
/// source and repos, after the last one it read.
async fn features<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Query(params): Query<FeatureParams>,
) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    let closed = match shut(&app, &call, &w) {
        Ok(c) => c,
        Err(res) => return *res,
    };
    reply(
        call.tracker()
            .ingest_features(
                w.source.as_deref(),
                closed.as_ref(),
                &FeatureWant {
                    source: params.source,
                    repos: params.repos.map(|r| {
                        r.split(',')
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .collect()
                    }),
                    after: params.after,
                    limit: params.limit.unwrap_or(0),
                },
            )
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecideBody {
    feature: kbl_core::names::ItemId,
    comment: String,
    /// The comment author's numeric id upstream, which the mapping is matched on.
    user_id: u64,
    login: String,
    #[serde(default)]
    proposal: u32,
    #[serde(default)]
    digest: String,
    created_ms: u64,
    #[serde(default)]
    edited: bool,
}

/// `POST /v1/ingest/decide`: a `/decide` comment ingest read. It relays the
/// comment's own facts; the tracker reads the mapping, the proposal and the
/// decider grant itself, and writes a ruling only if every check holds.
async fn decide<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Json(b): Json<DecideBody>,
) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    // Without an org log nobody holds a decider grant, so a command can commit
    // nothing: the token file's people are not read as deciders here.
    let Some(o) = call.teams.org() else {
        return refused(
            StatusCode::CONFLICT,
            "/decide needs the org log",
            "needs_org_log",
        );
    };
    let Some(closed) = closed_to(&app, &o.org, call.team.name(), &w) else {
        return super::org_unavailable();
    };
    let team = call.team.name().clone();
    let cmd = kbl_core::work_fold::DecideCmd {
        item: b.feature,
        comment: b.comment,
        user_id: b.user_id,
        login: b.login,
        p: b.proposal,
        digest: b.digest.to_ascii_lowercase(),
        created_ms: b.created_ms,
        edited: b.edited,
    };
    // Read at the moment of the check: a revoked or removed person fails here.
    let may =
        |person: &Key, f: &kbl_core::work_fold::Feature, t: Option<&kbl_core::work::Target>| {
            let Some(role) = o.org.role_in(&team, person) else {
                return false;
            };
            let grant = o.org.decider_in(&team, person);
            crate::tracker::features::may_decide(role, person, f, t, grant.as_deref())
        };
    reply(
        call.tracker()
            .ingest_decide(w.key, w.source.as_deref(), Some(&closed), cmd, may)
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProveBody {
    source: String,
    user_id: u64,
    login: String,
    code: String,
    comment: String,
    created_ms: u64,
    #[serde(default)]
    edited: bool,
}

/// `POST /v1/ingest/logins/prove`: the comment of `login` that carries a
/// challenge's code. The tracker maps the login to whoever made the challenge.
async fn prove_login<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Json(b): Json<ProveBody>,
) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    let closed = match shut(&app, &call, &w) {
        Ok(c) => c,
        Err(res) => return *res,
    };
    reply(
        call.tracker()
            .ingest_prove_login(
                w.key,
                w.source.as_deref(),
                closed.as_ref(),
                b.source,
                b.user_id,
                &b.login,
                &b.code,
                b.comment,
                b.created_ms,
                b.edited,
            )
            .await,
    )
}

/// `POST /v1/ingest/specs` `{text}`: stores a spec copy and answers with its hash.
async fn spec_put<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Json(body): Json<SpecBody>,
) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    match shut(&app, &call, &w) {
        Ok(c) => reply(call.tracker().ingest_spec_put(&body.text, c.as_ref()).await),
        Err(res) => *res,
    }
}

/// `POST /v1/ingest/docs` `{text}`: stores a copy of a linked doc's text that
/// a recorded read names, and answers with its hash.
async fn doc_put<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Json(body): Json<SpecBody>,
) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    match shut(&app, &call, &w) {
        Ok(c) => reply(call.tracker().ingest_doc_put(&body.text, c.as_ref()).await),
        Err(res) => *res,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CallgraphParams {
    repo: String,
    commit: String,
}

/// `POST /v1/ingest/callgraphs?repo=&commit=` with the file as the body:
/// checks a call-graph file again and stores it, answering with its digest
/// and counts for the `code_index_read` that follows.
async fn callgraph_put<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Query(q): Query<CallgraphParams>,
    body: Bytes,
) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    let closed = match shut(&app, &call, &w) {
        Ok(c) => c,
        Err(res) => return *res,
    };
    reply(
        call.tracker()
            .ingest_callgraph_put(
                w.source.as_deref(),
                closed.as_ref(),
                &q.repo,
                &q.commit,
                body.to_vec(),
            )
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchitectureFile {
    path: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchitectureBody {
    repo: String,
    commit: String,
    files: Vec<ArchitectureFile>,
}

/// `POST /v1/ingest/architecture`: the `.yaml` files ingest read under a
/// repo's `architecture/` at the default branch's head, each as its path
/// under that directory and its text. The tracker parses them and keeps the
/// tree in place of the repo's last one; no files removes it.
async fn architecture_put<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Json(b): Json<ArchitectureBody>,
) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    let closed = match shut(&app, &call, &w) {
        Ok(c) => c,
        Err(res) => return *res,
    };
    let files = b.files.into_iter().map(|f| (f.path, f.text)).collect();
    reply(
        call.tracker()
            .ingest_architecture_put(
                w.source.as_deref(),
                closed.as_ref(),
                &b.repo,
                &b.commit,
                files,
            )
            .await,
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchitectureRequestBody {
    repo: String,
    pr: String,
    head: String,
    base: String,
    files: Vec<ArchitectureFile>,
    #[serde(default)]
    base_files: Option<Vec<ArchitectureFile>>,
}

/// `POST /v1/ingest/architecture/request`: the architecture files of a
/// root's request at its head, and at its merge base when the tracker
/// answered `need_base`. The tracker writes what the request does to the
/// repo's structure.
async fn architecture_request<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Json(b): Json<ArchitectureRequestBody>,
) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    let closed = match shut(&app, &call, &w) {
        Ok(c) => c,
        Err(res) => return *res,
    };
    let pairs = |v: Vec<ArchitectureFile>| v.into_iter().map(|f| (f.path, f.text)).collect();
    reply(
        call.tracker()
            .ingest_architecture_request(
                w.source.as_deref(),
                closed.as_ref(),
                &b.repo,
                &b.pr,
                &b.head,
                &b.base,
                pairs(b.files),
                b.base_files.map(pairs),
            )
            .await,
    )
}

/// `POST /v1/ingest/slices` with the slice as the body: stores the slice an
/// analysis names, answering with its digest.
async fn slice_put<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    body: Bytes,
) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    match shut(&app, &call, &w) {
        Ok(c) => reply(
            call.tracker()
                .ingest_slice_put(w.source.as_deref(), c.as_ref(), body.to_vec())
                .await,
        ),
        Err(res) => *res,
    }
}

async fn roots<B: Broker>(State(app): State<Arc<App<B>>>, call: Call<B>) -> Response {
    let w = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    match shut(&app, &call, &w) {
        Ok(c) => reply(
            call.tracker()
                .ingest_roots(w.source.as_deref(), c.as_ref())
                .await,
        ),
        Err(res) => *res,
    }
}

/// The caller, if it may keep state for `source`. Refuses a worker tied to
/// another vendor, and one bound to a team that does not own the source or, for
/// a vendor's old blob, owns none of that vendor's sources.
fn may_keep<B: Broker>(
    app: &App<B>,
    call: &Call<B>,
    source: &str,
) -> Result<Worker, Box<Response>> {
    let w = call.worker().map_err(|d| Box::new(denied(d)))?;
    let shut = shut(app, call, &w)?;
    if !w.may_keep(source) || shut.is_some_and(|s| s.team_bound() && !s.keeps(source)) {
        return Err(Box::new(denied(STATE_OF_OTHER)));
    }
    Ok(w)
}

async fn load<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Path(source): Path<String>,
) -> Response {
    match may_keep(&app, &call, &source) {
        Ok(_) => reply(call.tracker().ingest_state(&source).await),
        Err(res) => *res,
    }
}

async fn save<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Path(source): Path<String>,
    Json(body): Json<SaveBody>,
) -> Response {
    let w = match may_keep(&app, &call, &source) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    // Splitting the old blob creates entries for sources other workers hold.
    let split = match source.split_once(':') {
        Some((vendor, _)) if body.version.is_none() => {
            match call.tracker().ingest_has_old(vendor).await {
                Ok(has) => has,
                Err(e) => return reply(Err(e)),
            }
        }
        _ => false,
    };
    if !split {
        let sources = std::slice::from_ref(&source);
        if let Err(res) = fence::check(&call, &w.key, body.lease.as_ref(), sources).await {
            return *res;
        }
    }
    reply(
        call.tracker()
            .ingest_save(&source, &body.state, body.version)
            .await,
    )
}

/// `DELETE /v1/ingest/state/{source}?version=`: removes the blob an older
/// build kept under an adapter's name.
async fn delete_old<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Path(source): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> Response {
    match may_keep(&app, &call, &source) {
        Ok(_) => reply(call.tracker().ingest_delete_old(&source, q.version).await),
        Err(res) => *res,
    }
}

/// `PUT /v1/ingest/status/{source}`: how the holder's last poll went.
async fn status<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Path(source): Path<String>,
    Json(body): Json<StatusBody>,
) -> Response {
    let w = match may_keep(&app, &call, &source) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let sources = std::slice::from_ref(&source);
    if let Err(res) = fence::check(&call, &w.key, body.lease.as_ref(), sources).await {
        return *res;
    }
    let at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    reply(
        call.tracker()
            .ingest_status(&source, body.ok, body.items, &w.key, at_ms)
            .await,
    )
}

const POOL_OF_OTHER: super::Denied = (
    StatusCode::FORBIDDEN,
    "no connection of this team spends that budget pool",
);

/// The org and the pool, when one of the caller's team's connections spends it.
fn pool_for<B: Broker>(
    call: &Call<B>,
    worker: &Worker,
    pool: String,
) -> Result<(Arc<crate::org::Org<B>>, Key), Box<Response>> {
    let Ok(pool) = Key::new(pool) else {
        return Err(Box::new(refused(
            StatusCode::BAD_REQUEST,
            "pool is a key",
            "invalid",
        )));
    };
    let Some(org) = call.teams.org().map(|o| o.org.clone()) else {
        return Err(Box::new(refused(
            StatusCode::NOT_FOUND,
            "this tracker runs without teams: set KBL_ORG_NAMESPACE",
            "teams_off",
        )));
    };
    let team = call.team.name();
    let spends = org
        .with_view(|state, _| state.team_spends_pool(team, &pool, worker.source.as_deref()))
        .ok_or_else(|| Box::new(super::org_unavailable()))?;
    if spends {
        Ok((org, pool))
    } else {
        Err(Box::new(denied(POOL_OF_OTHER)))
    }
}

fn backoff_answer(res: Result<u64, crate::org::OrgError>) -> Response {
    use crate::org::OrgError;
    match res {
        Ok(ms) => Json(json!({ "remaining_ms": ms })).into_response(),
        Err(OrgError::Refused(why)) => refused(StatusCode::CONFLICT, why, why),
        Err(OrgError::Unavailable(e)) => {
            refused(StatusCode::SERVICE_UNAVAILABLE, &e, "org_unavailable")
        }
        Err(OrgError::Felix(_)) => refused(
            StatusCode::BAD_GATEWAY,
            "could not reach the cache",
            "felix_unavailable",
        ),
    }
}

/// `GET /v1/ingest/backoff/{pool}`: how long the pool is held off, in
/// milliseconds from now. Zero when it is not.
async fn backoff_get<B: Broker>(call: Call<B>, Path(pool): Path<String>) -> Response {
    let worker = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    match pool_for(&call, &worker, pool) {
        Ok((org, pool)) => backoff_answer(org.pool_backoff(&pool).await),
        Err(res) => *res,
    }
}

/// `PUT /v1/ingest/backoff/{pool}` `{wait_s}`: a worker the vendor told to
/// wait holds the whole pool off. The later time wins, at most an hour.
async fn backoff_put<B: Broker>(
    call: Call<B>,
    Path(pool): Path<String>,
    Json(body): Json<BackoffBody>,
) -> Response {
    let worker = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    match pool_for(&call, &worker, pool) {
        Ok((org, pool)) => backoff_answer(
            org.raise_pool_backoff(&pool, body.wait_s.saturating_mul(1000))
                .await,
        ),
        Err(res) => *res,
    }
}

#[derive(Deserialize)]
struct SecretQuery {
    #[serde(default)]
    version: Option<u64>,
}

/// `GET /v1/ingest/secrets/{name}?version=`: the pasted secret of the team's
/// connection `name`, sealed to its group's keys, at `version` or the
/// current one. Ciphertext: only a worker holding one of those keys opens
/// it. A token tied to a vendor reads only a connection to that vendor.
async fn sealed_secret<B: Broker>(
    call: Call<B>,
    Path(name): Path<String>,
    Query(q): Query<SecretQuery>,
) -> Response {
    let worker = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    let Ok(name) = Key::new(name) else {
        return refused(
            StatusCode::BAD_REQUEST,
            "a connection name is a key",
            "invalid",
        );
    };
    let Some(org) = call.teams.org().map(|o| o.org.clone()) else {
        return refused(
            StatusCode::NOT_FOUND,
            "this tracker runs without teams: set KBL_ORG_NAMESPACE",
            "teams_off",
        );
    };
    let team = call.team.name().clone();
    let reference = super::sources::secrets::sealed_ref(&name);
    let current = org.with_view(|state, _| {
        state
            .connection(&team, &name)
            .filter(|c| worker.source.as_deref().is_none_or(|v| v == c.vendor))
            .filter(|c| c.secret.as_deref() == Some(reference.as_str()))
            .map(|c| c.secret_version)
    });
    let current = match current {
        None => return super::org_unavailable(),
        Some(None) => {
            return refused(
                StatusCode::NOT_FOUND,
                "the team has no connection of that name with a pasted secret",
                "unknown_connection",
            );
        }
        Some(Some(v)) => v,
    };
    let version = q.version.unwrap_or(current);
    match super::sources::secrets::for_worker(call.tracker(), &name, version).await {
        Ok(Some(e)) => Json(e).into_response(),
        Ok(None) => refused(
            StatusCode::NOT_FOUND,
            "no secret is kept at that version; paste it again",
            "unknown_version",
        ),
        Err(()) => refused(
            StatusCode::BAD_GATEWAY,
            "could not reach the cache",
            "felix_unavailable",
        ),
    }
}

/// `PUT /v1/ingest/secrets/{name}` `{envelope, key, proof}`: a worker's
/// re-seal of the connection's current secret to its group's active keys.
/// The ciphertext alone changes; nothing goes on the log.
async fn reseal_secret<B: Broker>(
    call: Call<B>,
    Path(name): Path<String>,
    Json(body): Json<super::sources::secrets::Reseal>,
) -> Response {
    let worker = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    let Ok(name) = Key::new(name) else {
        return refused(
            StatusCode::BAD_REQUEST,
            "a connection name is a key",
            "invalid",
        );
    };
    if let Err(e) = body.envelope().check() {
        return refused(StatusCode::BAD_REQUEST, &e.to_string(), "bad_envelope");
    }
    let team = call.team.name().clone();
    if body.envelope().team != team.as_str() || body.envelope().connection != name.as_str() {
        return refused(
            StatusCode::BAD_REQUEST,
            "the secret was sealed for another team or connection",
            "bad_envelope",
        );
    }
    let Some(org) = call.teams.org().map(|o| o.org.clone()) else {
        return refused(
            StatusCode::NOT_FOUND,
            "this tracker runs without teams: set KBL_ORG_NAMESPACE",
            "teams_off",
        );
    };
    let reference = super::sources::secrets::sealed_ref(&name);
    let current = org.with_view(|state, _| {
        state
            .connection(&team, &name)
            .filter(|c| worker.source.as_deref().is_none_or(|v| v == c.vendor))
            .filter(|c| c.secret.as_deref() == Some(reference.as_str()))
            .map(|c| (c.secret_version, group_keys(state, &team, &c.group)))
    });
    let (version, keys) = match current {
        None => return super::org_unavailable(),
        Some(None) => {
            return refused(
                StatusCode::NOT_FOUND,
                "the team has no connection of that name with a pasted secret",
                "unknown_connection",
            );
        }
        Some(Some(c)) => c,
    };
    match super::sources::secrets::reseal(call.tracker(), &name, version, &keys, &body).await {
        Ok(()) => Json(json!({ "resealed": true })).into_response(),
        Err(res) => *res,
    }
}

/// The group's active keys, each id with its public key.
fn group_keys(state: &OrgState, team: &TeamName, group: &Key) -> Vec<(String, String)> {
    state
        .group_keys(team, group)
        .map(|(id, public)| (id.as_str().to_owned(), public.to_owned()))
        .collect()
}

/// `GET /v1/ingest/config?group=&wait=`: the connection the org log gives the
/// worker's group in its team, the sources it serves and the pool's budget.
/// With `If-None-Match` set to the last `ETag`, the call is held until the
/// answer changes or `wait` seconds pass, then answers `304`.
async fn config<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Query(q): Query<ConfigQuery>,
    headers: HeaderMap,
) -> Response {
    let worker = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    let Ok(group) = Key::new(q.group) else {
        return refused(StatusCode::BAD_REQUEST, "group is a key", "invalid");
    };
    let me = match q.instance.map(Key::new).transpose() {
        Ok(i) => i.map(|i| leases::member(&worker.key, &i)),
        Err(_) => return refused(StatusCode::BAD_REQUEST, "instance is a key", "invalid"),
    };
    let Some(org) = call.teams.org().map(|o| o.org.clone()) else {
        return refused(
            StatusCode::NOT_FOUND,
            "this tracker runs without teams: set KBL_ORG_NAMESPACE",
            "teams_off",
        );
    };
    let team = call.team.name().clone();
    if q.managed.as_deref() == Some("file") {
        super::sources::saw_file_managed(&app, &team);
        match org.with_view(|state, _| state.has_connected(&team)) {
            None => return super::org_unavailable(),
            Some(true) => {
                return refused(
                    StatusCode::CONFLICT,
                    "this team's sources are managed on the tracker; take the rules out of ingest.json",
                    "config_conflict",
                );
            }
            Some(false) => {}
        }
    }
    let tracker = call.tracker().clone();
    // A held poll must not keep one of the team's call slots for a minute.
    let Call { _slot, .. } = call;
    drop(_slot);
    let seen = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let wait = Duration::from_secs(q.wait).min(MAX_WAIT);
    let held = match seen {
        Some(_) if !wait.is_zero() => match hold_slot(&app, &team) {
            Some(slots) => Some(slots),
            // Answering 304 at once would make every worker poll in a loop.
            None => return busy(),
        },
        _ => None,
    };
    let mut changes = org.watch();
    let mut queued = app.checks_changed.subscribe();
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        changes.borrow_and_update();
        queued.borrow_and_update();
        let checks = super::sources::checks::pending(&tracker, app.leases.now_ms()).await;
        let Some((pasted, keys)) = org.with_view(|state, _| {
            let tied = worker.source.as_deref();
            let pasted = match connection_for(state, &team, &group, tied) {
                Some(_) => super::sources::secrets::pasted_in(state, &team, &group, tied),
                None => Vec::new(),
            };
            (pasted, group_keys(state, &team, &group))
        }) else {
            return super::org_unavailable();
        };
        let (sealed_to, reseal) =
            super::sources::secrets::for_config(&tracker, pasted, &keys).await;
        // Leases change without an org record, so a held poll also wakes on
        // the group's heartbeats.
        let Some((body, moved)) = org.with_view(|state, _| {
            let mut body = config_answer(state, &team, &group, worker.source.as_deref());
            let sources = connection_for(state, &team, &group, worker.source.as_deref())
                .map(|(_, c)| state.active_sources(c));
            let mut moved = None;
            // A worker that names its instance gets the rules of the sources
            // it is assigned or holds; one that does not, all of them.
            let mut wanted: Option<std::collections::BTreeSet<String>> = None;
            if let (Some(me), Some(sources)) = (&me, &sources) {
                let (view, rx) = app.leases.view(&team, &group, me, sources);
                let named = |v: &Value, key: &str| -> Vec<String> {
                    v.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|x| x.as_str().or_else(|| x[key].as_str()))
                        .map(str::to_owned)
                        .collect()
                };
                let mut w = std::collections::BTreeSet::new();
                w.extend(named(&view["assigned"], "source"));
                w.extend(named(&view["leases"], "source"));
                wanted = Some(w);
                body["assigned"] = view["assigned"].clone();
                body["leases"] = view["leases"].clone();
                moved = Some(rx);
            }
            if let Some(sources) = &sources {
                body["rules"] = json!(source_rules(state, sources, wanted.as_ref()));
            }
            // A check goes to the worker holding its source, or for a paused
            // source to the one that would; a worker that does not name its
            // instance runs alone and gets them all.
            if let Some((_, c)) = connection_for(state, &team, &group, worker.source.as_deref()) {
                let mine: Vec<Value> = checks
                    .iter()
                    .filter(|k| c.sources.contains(&k.source))
                    .filter(|k| {
                        me.as_ref().is_none_or(|me| {
                            app.leases.check_runner(&team, &group, &k.source).as_ref() == Some(me)
                        })
                    })
                    .map(|k| json!({ "id": k.id, "source": k.source, "rules": k.rules }))
                    .collect();
                body["checks"] = json!(mine);
            }
            if let Some(to) = connection_for(state, &team, &group, worker.source.as_deref())
                .and_then(|(n, _)| sealed_to.get(n))
            {
                body["connection"]["sealed_to"] = json!(to);
            }
            if !reseal.is_empty() {
                body["reseal"] = json!(reseal);
            }
            (body, moved)
        }) else {
            return super::org_unavailable();
        };
        let mut moved = moved;
        let etag = etag_of(&body);
        if seen.as_deref() != Some(etag.as_str()) {
            let mut res = Json(body).into_response();
            if let Ok(v) = HeaderValue::from_str(&etag) {
                res.headers_mut().insert(header::ETAG, v);
            }
            return res;
        }
        let woke = async {
            let moved = async {
                match moved.as_mut() {
                    Some(rx) => rx.changed().await.is_ok(),
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                r = changes.changed() => r.is_ok(),
                r = moved => r,
                r = queued.changed() => r.is_ok(),
                () = tokio::time::sleep(CHECKS_RECHECK) => true,
            }
        };
        if held.is_none() || tokio::time::timeout_at(deadline, woke).await.is_err() {
            let mut res = StatusCode::NOT_MODIFIED.into_response();
            if let Ok(v) = HeaderValue::from_str(&etag) {
                res.headers_mut().insert(header::ETAG, v);
            }
            return res;
        }
    }
}

/// A held slot in the tracker and in the team, or none when either is full.
fn hold_slot<B>(
    app: &App<B>,
    team: &TeamName,
) -> Option<(OwnedSemaphorePermit, OwnedSemaphorePermit)> {
    let per_team = app
        .team_polls
        .lock()
        .expect("team polls lock")
        .entry(team.clone())
        .or_insert_with(|| Arc::new(Semaphore::new(MAX_HELD_POLLS_PER_TEAM)))
        .clone();
    let team_slot = per_team.try_acquire_owned().ok()?;
    let slot = app.polls.clone().try_acquire_owned().ok()?;
    Some((slot, team_slot))
}

fn busy() -> Response {
    let mut res = refused(
        StatusCode::TOO_MANY_REQUESTS,
        "too many config polls are held; try again later",
        "too_many_polls",
    );
    res.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("30"));
    res
}

/// The answer for `group` in `team`. A group no connection names gets
/// `connection: null`, and its worker stays file-managed. A token tied to a
/// vendor sees only a connection to that vendor.
fn config_answer(state: &OrgState, team: &TeamName, group: &Key, tied: Option<&str>) -> Value {
    let Some((name, c)) = connection_for(state, team, group, tied) else {
        return json!({ "org_format": state.format(), "connection": null, "budget": null });
    };
    // The pool's budget, not a share: the split per worker follows the
    // leases each holds, so it comes with them.
    let budget = state.budget(&c.pool).map(|b| {
        json!({
            "per_hour": b.per_hour,
            "kept_back": b.kept_back,
            "wake_cap": b.wake_cap,
            "pool_sources": state.pool_sources(&c.pool),
        })
    });
    // A paused source is left out, so no worker leases or polls it; the
    // rules come with each connected source that runs.
    let active = state.active_sources(c);
    let running: std::collections::HashSet<&String> = active.iter().collect();
    let paused: Vec<&String> = c.sources.iter().filter(|s| !running.contains(s)).collect();
    json!({
        "org_format": state.format(),
        "connection": {
            "name": name,
            "vendor": c.vendor,
            "group": c.group,
            "pool": c.pool,
            "sources": active,
            "paused": paused,
            "secret": c.secret,
            "secret_version": c.secret_version,
            "app": c.app,
        },
        "managed": if state.has_connected(team) { "tracker" } else { "file" },
        "rules": [],
        "budget": budget,
    })
}

/// The rules of each connected source in `sources`, or of those in `wanted`
/// when given. A source with none (one `source_added` for a file-managed
/// worker) is left out.
fn source_rules(
    state: &OrgState,
    sources: &[String],
    wanted: Option<&std::collections::BTreeSet<String>>,
) -> Vec<Value> {
    sources
        .iter()
        .filter(|s| wanted.is_none_or(|w| w.contains(*s)))
        .filter_map(|s| {
            state
                .effective_rules(s)
                .map(|r| json!({ "source": s, "rules": r }))
        })
        .collect()
}

/// The connection naming `group` in `team`. A token tied to a vendor sees
/// only a connection to that vendor.
fn connection_for<'a>(
    state: &'a OrgState,
    team: &TeamName,
    group: &Key,
    tied: Option<&str>,
) -> Option<(&'a Key, &'a kbl_core::org_fold::Connection)> {
    state
        .connection_of_group(team, group)
        .filter(|(_, c)| tied.is_none_or(|v| v == c.vendor))
}

/// A digest of the answer, so a record for another team or group leaves a
/// worker's poll held.
fn etag_of(body: &Value) -> String {
    let digest = TokenHash::of(&body.to_string());
    format!("\"{}\"", &digest.as_str()[..24])
}
