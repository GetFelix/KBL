//! Supervise: this agent starts and tops up a pool of worker agents from the
//! launch profiles in `KBL_SUPERVISE_CONFIG`. Nothing here calls a model; a
//! worker is a configured command or hook, picked by a fixed table. See
//! docs/design/supervise.md.

mod config;
mod environment;
mod render;
mod tree;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use kbl_core::names::AgentName;
use serde_json::{Value, json};
use tokio::process::Child;
use tokio::sync::Mutex;

pub(crate) use config::Config;
use config::{COMMAND_VARS, Fields, Kind, PATH_VARS, Profile, check_model};
use environment::{Bind, RUNTIME_ENV, Run, Runtime, User};
use render::Vars;

use crate::work::{CallError, TrackerApi};

/// The most reviewer tiers a pool names; the tracker has four review lanes.
const MAX_REVIEW_TIERS: usize = 4;
/// The most workers one pool asks for, the fold's own cap. The tracker's
/// caps are usually lower and are the ones that bind.
pub(crate) const MAX_POOL: usize = 64;
/// Worker names one supervisor name can give out, `-w1` to `-w99999`.
const MAX_NAMES: u32 = 99_999;
/// Workers in a row that fail or exit too soon before the top-up pauses.
const PAUSE_AFTER: u32 = 3;
/// How often the supervisor records that its workers' processes are running.
/// The dashboard calls a worker silent after several of these are missed.
const HEARTBEAT: Duration = Duration::from_secs(60);
/// How often the supervisor tells the tracker it is online and asks for a
/// request a person made on the dashboard.
const POOL_POLL: Duration = Duration::from_secs(5);
/// Longest reason the supervisor gives for refusing a request, in bytes.
const MAX_REQUEST_REASON: usize = 500;
/// How many ready items one look at the queue reads.
const PEEK: u64 = 50;
/// How long a hook may take to answer.
const HOOK_TIMEOUT: Duration = Duration::from_secs(10);
/// Launches in one round, so a round (which holds the pool) stays short
/// even when every hook takes its whole timeout.
const LAUNCHES_PER_ROUND: usize = 8;

/// What every worker's MCP config carries besides its own name and token:
/// the run, the addresses, and Felix credentials by reference.
pub(crate) struct Base {
    pub(crate) env: BTreeMap<String, String>,
    pub(crate) tracker_url: String,
}

/// Reads the supervisor's environment, for `pass_env` and hook bearers.
pub(crate) type EnvReader = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub(crate) struct Supervisor<T>(Arc<Inner<T>>);

impl<T> Clone for Supervisor<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

struct Inner<T> {
    api: T,
    me: AgentName,
    config: Config,
    base: Base,
    kbl_mcp: PathBuf,
    state_dir: PathBuf,
    hook: reqwest::Client,
    /// Reads the supervisor's environment, for `pass_env` and hook bearers.
    env: EnvReader,
    pool: Mutex<Pool>,
}

#[derive(Default)]
struct Pool {
    target: usize,
    filter: Value,
    profile: Option<String>,
    model: Option<String>,
    armed: bool,
    paused: Option<String>,
    quick_failures: u32,
    workers: BTreeMap<String, Running>,
    finished: Vec<Value>,
    failed: Vec<Value>,
    /// Every worker name this supervisor has had, so none is asked for twice.
    used: BTreeSet<String>,
    last_error: Option<String>,
    /// The last dashboard request this pool applied, and its answer: one whose
    /// answer was lost is answered again, not applied twice.
    answered: Option<(String, Value)>,
}

struct Running {
    kind: Kind,
    profile: String,
    vendor: String,
    model: Option<String>,
    /// How the fit chose this worker: the 1-based row, `default`, or `pool`
    /// when the call named the profile.
    fit: String,
    /// The worker's filter, the pool's plus the hold on its fit row.
    filter: Value,
    /// It has held an item; a one-item profile's worker ends after it.
    held_once: bool,
    started: Instant,
    child: Option<Child>,
    /// What ends the child's whole process tree.
    tree: Option<tree::Tree>,
    /// The MCP config holding the worker's token, removed when it stops.
    config_file: Option<PathBuf>,
    /// The worker's output log, read for its last line when it ends badly.
    log: Option<PathBuf>,
    /// The runtime whose container `kbl-<worker>` runs the worker, so the
    /// stop ends the container and not only the runtime's client.
    container: Option<Runtime>,
    /// The container's env file, removed when it stops.
    env_file: Option<PathBuf>,
    /// What its `worker_started` recorded of its environment.
    environment: Option<Value>,
    /// The tracker did not take the stop yet; it is sent again each round.
    stop_pending: bool,
}

/// Why a launch did not happen.
#[derive(Debug)]
enum Launch {
    /// The tracker's worker cap: no more this round.
    Cap,
    /// Every launch would fail the same way until a person changes something:
    /// the pool pauses at once and spends no item's tries.
    Config(String),
    Failed(String),
}

impl<T: TrackerApi> Supervisor<T> {
    pub(crate) fn new(
        api: T,
        me: AgentName,
        config: Config,
        base: Base,
        env: EnvReader,
    ) -> Result<Self> {
        // The longest name the pool can give a worker must still be a name.
        AgentName::agent_or_worker(&format!("{}-w{MAX_NAMES}", me.as_str())).map_err(|_| {
            anyhow::anyhow!(
                "the agent name {} is too long to name workers after",
                me.as_str()
            )
        })?;
        let kbl_mcp = match &config.kbl_mcp {
            Some(p) => render::absolute(p),
            None => std::env::current_exe().context("find this kbl-mcp binary")?,
        };
        let state_dir = match &config.state_dir {
            Some(d) => render::absolute(d),
            None => env("HOME")
                .map(|h| PathBuf::from(h).join(".local/state/kbl/supervise"))
                .context("set state_dir in the supervise config, or HOME")?,
        }
        .join(me.as_str());
        render::private_dir(&state_dir)?;
        let hook = reqwest::Client::builder()
            .timeout(HOOK_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self(Arc::new(Inner {
            api,
            me,
            config,
            base,
            kbl_mcp,
            state_dir,
            hook,
            env,
            pool: Mutex::new(Pool::default()),
        })))
    }

    /// Runs the top-up every `top_up_seconds` until the process ends.
    pub(crate) fn spawn_top_up(&self) {
        let me = self.clone();
        let every = self.0.config.top_up_every();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                me.round().await;
            }
        });
    }

    /// Records every `HEARTBEAT` which command workers' processes are still
    /// running, so a person can tell a busy worker from a stuck one.
    pub(crate) fn spawn_heartbeat(&self) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(HEARTBEAT);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                me.beat().await;
            }
        });
    }

    /// Polls every `POOL_POLL` for a request a person made on the dashboard.
    pub(crate) fn spawn_requests(&self) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(POOL_POLL);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                me.poll_requests().await;
            }
        });
    }

    /// One poll: tell the tracker this supervisor is online, with its project
    /// and pool, and apply the request it hands back. The request carries only
    /// a count, applied with this pool's own `start` (on the pool's filter,
    /// profile and model, or the project's when it has none) or `stop`, so a
    /// request never retargets the pool or runs anything else. A tracker too
    /// old for this answers with an error, which is left alone.
    pub(crate) async fn poll_requests(&self) {
        let (live_now, target, paused) = {
            let pool = self.0.pool.lock().await;
            (live(&pool), pool.target, pool.paused.clone())
        };
        let body = json!({
            "project": self.0.config.project,
            "live": live_now,
            "target": target,
            "paused": paused,
        });
        let Ok(answer) = self.0.api.call("/v1/work/pools/poll", body).await else {
            return;
        };
        let Some(request) = answer["request"]["request"].as_str().map(str::to_owned) else {
            return;
        };
        let count = answer["request"]["count"].as_u64().unwrap_or(0);
        let again = {
            let pool = self.0.pool.lock().await;
            pool.answered
                .as_ref()
                .filter(|(r, _)| *r == request)
                .map(|(_, ack)| ack.clone())
        };
        let ack = match again {
            Some(ack) => ack,
            None => {
                let result = if count == 0 {
                    self.stop(None, true).await
                } else {
                    let (filter, profile, model) = {
                        let pool = self.0.pool.lock().await;
                        if pool.armed {
                            (
                                pool.filter.clone(),
                                pool.profile.clone(),
                                pool.model.clone(),
                            )
                        } else {
                            (json!({}), None, None)
                        }
                    };
                    let count = usize::try_from(count).unwrap_or(usize::MAX);
                    self.start(count, filter, profile, model).await
                };
                let mut pool = self.0.pool.lock().await;
                let reason = result.as_ref().err().map(|e| {
                    let mut text = format!("{e:#}");
                    if text.len() > MAX_REQUEST_REASON {
                        let mut cut = MAX_REQUEST_REASON;
                        while !text.is_char_boundary(cut) {
                            cut -= 1;
                        }
                        text.truncate(cut);
                    }
                    text
                });
                let ack = json!({
                    "request": request,
                    "applied": result.is_ok(),
                    "reason": reason,
                    "live": live(&pool),
                });
                pool.answered = Some((request.clone(), ack.clone()));
                ack
            }
        };
        let _ = self.0.api.call("/v1/work/pools/ack", ack).await;
    }

    /// One heartbeat: a `worker_alive` for the workers whose process is
    /// running now. A tracker below format 26 refuses it, which is fine.
    pub(crate) async fn beat(&self) {
        let alive: Vec<String> = {
            let mut pool = self.0.pool.lock().await;
            pool.workers
                .iter_mut()
                .filter(|(_, r)| !r.stop_pending)
                .filter_map(|(name, r)| {
                    let child = r.child.as_mut()?;
                    matches!(child.try_wait(), Ok(None)).then(|| name.clone())
                })
                .collect()
        };
        if alive.is_empty() {
            return;
        }
        let _ = self
            .0
            .api
            .call("/v1/work/workers/alive", json!({ "workers": alive }))
            .await;
    }

    /// One top-up round: reap, then fill the pool.
    pub(crate) async fn round(&self) {
        let mut pool = self.0.pool.lock().await;
        if !pool.armed && pool.workers.is_empty() {
            return;
        }
        let result = self.reap(&mut pool).await;
        let result = match result {
            Ok(()) => self.top_up(&mut pool).await.map(|_| ()),
            Err(e) => Err(e),
        };
        pool.last_error = result.err().map(|e| format!("{e:#}"));
    }

    /// `filter` for a supervisor bound to `project`: its `repo` is the project's,
    /// and naming another is refused, so a pool cannot be pointed at a project its
    /// workers are not bound to. The tracker holds each worker to it too.
    fn held_to_project(
        mut filter: Value,
        project: Option<&kbl_core::work::Target>,
    ) -> Result<Value> {
        let Some(p) = project else {
            return Ok(filter);
        };
        let Some(into) = filter.as_object_mut() else {
            bail!("filter must be an object");
        };
        match into.get("repo").and_then(Value::as_str) {
            Some(r) if !r.eq_ignore_ascii_case(&p.repo) => bail!(
                "this supervisor is bound to {}:{}; start a supervisor for {r} to work there",
                p.source,
                p.repo
            ),
            _ => {
                into.insert("repo".into(), json!(p.repo));
            }
        }
        Ok(filter)
    }

    /// `filter` held to the kinds there is a work procedure for: those it names,
    /// each of which must have one, or all of them when it names none. A worker
    /// is never handed work it has no procedure for.
    fn held_to_kinds(mut filter: Value) -> Result<Value> {
        let known = crate::procedures::kinds();
        let Some(into) = filter.as_object_mut() else {
            bail!("filter must be an object");
        };
        let named: Vec<String> = into
            .get("kinds")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|k| k.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(k) = named.iter().find(|k| !known.contains(&k.as_str())) {
            bail!(
                "there is no work procedure for {k} work, so a pool cannot take it; a pool takes {}",
                known.join(", ")
            );
        }
        // A review reaches only an agent that names its reviewer tier, so a
        // pool asked for reviews without one would start workers that wait.
        let tiers = into
            .get("review_tiers")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if tiers > MAX_REVIEW_TIERS {
            bail!("review_tiers names at most {MAX_REVIEW_TIERS} reviewer tiers");
        }
        if tiers == 0 && named.iter().any(|k| k == "review") {
            bail!(
                "a pool that takes review work names the reviewer tiers it reviews in review_tiers, such as [\"fast\"]"
            );
        }
        if named.is_empty() {
            into.insert("kinds".into(), json!(known));
        }
        Ok(filter)
    }

    /// `supervise_start`: the pool becomes `count` workers on `filter`.
    pub(crate) async fn start(
        &self,
        count: usize,
        filter: Value,
        profile: Option<String>,
        model: Option<String>,
    ) -> Result<Value> {
        if !(1..=MAX_POOL).contains(&count) {
            bail!("count must be 1 to {MAX_POOL}");
        }
        if let Some(p) = &profile {
            self.0.config.profile(p)?;
        }
        if let Some(m) = &model {
            check_model(m)?;
        }
        let filter = Self::held_to_kinds(Self::held_to_project(
            filter,
            self.0.config.project.as_ref(),
        )?)?;
        let mut pool = self.0.pool.lock().await;
        self.reap(&mut pool).await?;
        pool.target = count;
        pool.filter = filter;
        pool.profile = profile;
        pool.model = model;
        pool.armed = true;
        pool.paused = None;
        pool.quick_failures = 0;
        let started = self.top_up(&mut pool).await?;
        let live = live(&pool);
        Ok(json!({
            "started": started,
            "live": live,
            "target": count,
            "note": match &pool.paused {
                Some(why) => format!("The pool is paused: {why}."),
                None if started.is_empty() && live < count => "Nothing was started: no ready work matches the filter, or the tracker's worker cap is reached. The top-up keeps looking.".into(),
                None => "The top-up keeps the pool full while ready work matches the filter.".into(),
            },
        }))
    }

    /// `supervise_stop`: one worker, lowering the pool by one, or all of them.
    pub(crate) async fn stop(&self, worker: Option<String>, all: bool) -> Result<Value> {
        let mut pool = self.0.pool.lock().await;
        let names: Vec<String> = match (worker, all) {
            (None, true) => {
                pool.armed = false;
                pool.target = 0;
                self.adopt(&mut pool).await?;
                pool.workers.keys().cloned().collect()
            }
            (Some(w), false) => {
                if !pool.workers.contains_key(&w) {
                    bail!("{w} is not one of this supervisor's live workers");
                }
                pool.target = pool.target.saturating_sub(1);
                vec![w]
            }
            _ => bail!("give either worker or all: true"),
        };
        let mut stopped = Vec::new();
        for name in names {
            self.stop_worker(&mut pool, &name).await;
            if !pool.workers.contains_key(&name) {
                stopped.push(name);
            }
        }
        let pending: Vec<&String> = pool.workers.keys().collect();
        Ok(json!({ "stopped": stopped, "stop_pending": pending, "target": pool.target }))
    }

    /// `supervise_status`: the pool, what each worker holds, who finished or
    /// failed since the last call, and the queue's shape.
    pub(crate) async fn status(&self) -> Result<Value> {
        let mut pool = self.0.pool.lock().await;
        self.reap(&mut pool).await?;
        let listed = self.0.api.get("/v1/work/workers").await.map_err(text)?;
        let holds: BTreeMap<&str, &Value> = listed["workers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| Some((w["worker"].as_str()?, &w["holds"])))
            .collect();
        let workers: Vec<Value> = pool
            .workers
            .iter()
            .map(|(name, r)| {
                json!({
                    "worker": name,
                    "kind": if r.kind == Kind::Hook { "hook" } else { "command" },
                    "vendor": r.vendor,
                    "profile": r.profile,
                    "model": r.model,
                    "fit": r.fit,
                    "environment": r.environment,
                    "held_to": r.filter["fit_hold"],
                    "running_s": r.started.elapsed().as_secs(),
                    "holds": holds.get(name.as_str()).copied().unwrap_or(&Value::Null),
                    "stop_pending": r.stop_pending,
                })
            })
            .collect();
        let queue = if pool.armed {
            let peeked = self.peek(&pool.filter).await?;
            let mut q = shape(&peeked);
            // What the pool's kinds leave out, so ready work that no worker
            // takes says why rather than looking stuck.
            let mut wide = pool.filter.clone();
            if let Some(o) = wide.as_object_mut() {
                o.remove("kinds");
            }
            q["excluded"] = excluded(&self.peek(&wide).await?, &pool.filter);
            q
        } else {
            Value::Null
        };
        let finished = std::mem::take(&mut pool.finished);
        let failed = std::mem::take(&mut pool.failed);
        Ok(json!({
            "target": pool.target,
            "top_up": if !pool.armed { "off" } else if pool.paused.is_some() { "paused" } else { "on" },
            "paused_because": pool.paused,
            "last_error": pool.last_error,
            "filter": pool.filter,
            "workers": workers,
            "finished": finished,
            "failed": failed,
            "queue": queue,
        }))
    }

    /// Stops the live workers the tracker lists for this supervisor that this
    /// pool does not track: an earlier process left them, or a start whose
    /// reply was lost made them. Runs every round, so neither holds a cap
    /// slot for long.
    async fn adopt(&self, pool: &mut Pool) -> Result<Value> {
        let listed = self.0.api.get("/v1/work/workers").await.map_err(text)?;
        for w in listed["workers"].as_array().into_iter().flatten() {
            let Some(name) = w["worker"].as_str() else {
                continue;
            };
            pool.used.insert(name.to_owned());
            if w["stopped_ms"].is_null() && !pool.workers.contains_key(name) {
                self.0
                    .api
                    .call("/v1/work/workers/stop", json!({ "worker": name }))
                    .await
                    .map_err(text)?;
                // Its container outlived the process that started it.
                let runtime = w["profile"]
                    .as_str()
                    .and_then(|p| self.0.config.profile(p).ok())
                    .and_then(Profile::container)
                    .map(|e| e.runtime);
                if let Some(runtime) = runtime {
                    self.remove_container(runtime, name);
                }
            }
        }
        Ok(listed)
    }

    /// Notes the workers whose process ended and stops them on the tracker,
    /// and sends again any stop the tracker did not take.
    async fn reap(&self, pool: &mut Pool) -> Result<()> {
        let listed = self.adopt(pool).await?;
        let min_run = Duration::from_secs(self.0.config.min_run_seconds);
        let mut ended = Vec::new();
        for (name, r) in pool.workers.iter_mut() {
            let Some(child) = r.child.as_mut() else {
                continue;
            };
            if let Ok(Some(status)) = child.try_wait() {
                let ran = r.started.elapsed();
                // A worker that fails or leaves at once says why in its log.
                let last = (status.code() != Some(0) || ran < min_run)
                    .then(|| r.log.as_deref().and_then(last_log_line))
                    .flatten();
                ended.push((name.clone(), status.code(), ran, last));
                r.child = None;
            }
        }
        for (name, code, ran, last) in ended {
            let mut how = json!({ "exit": code });
            if let Some(line) = last {
                how["last_log_line"] = json!(line);
            }
            self.note_end(pool, &name, code == Some(0), how, ran, min_run);
            self.stop_worker(pool, &name).await;
        }
        // A one-item profile's worker ends once it let go of its item, so the
        // next launch is fitted again.
        let holds: BTreeMap<&str, &Value> = listed["workers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| Some((w["worker"].as_str()?, &w["holds"])))
            .collect();
        let spent: Vec<String> = pool
            .workers
            .iter_mut()
            .filter(|(_, r)| r.kind == Kind::Command && !r.stop_pending)
            .filter_map(|(name, r)| {
                let held = holds.get(name.as_str()).is_some_and(|h| !h.is_null());
                let one = self.0.config.profile(&r.profile).is_ok_and(|p| p.one_item);
                r.held_once |= held;
                // A worker that took and finished its item between rounds
                // reported itself done to the tracker, so a round never saw
                // the hold.
                let reported = listed["workers"].as_array().is_some_and(|l| {
                    l.iter().any(|w| {
                        w["worker"].as_str() == Some(name.as_str()) && !w["stopped_ms"].is_null()
                    })
                });
                (one && ((r.held_once && !held) || reported)).then(|| name.clone())
            })
            .collect();
        for name in spent {
            let ran = pool.workers[&name].started.elapsed();
            self.note_end(
                pool,
                &name,
                true,
                json!({ "ended_by": "one_item" }),
                ran,
                min_run,
            );
            self.stop_worker(pool, &name).await;
        }
        // A hook worker has no process to watch: the tracker shows it ended,
        // by its own `worker_finished` or because someone stopped it.
        let hosted: Vec<(String, bool)> = pool
            .workers
            .iter()
            .filter(|(_, r)| r.kind == Kind::Hook && !r.stop_pending)
            .filter_map(|(name, _)| {
                let w = listed["workers"]
                    .as_array()?
                    .iter()
                    .find(|w| w["worker"].as_str() == Some(name))?;
                (!w["stopped_ms"].is_null()).then_some((name.clone(), w["finished"] == true))
            })
            .collect();
        for (name, finished) in hosted {
            let ran = pool.workers[&name].started.elapsed();
            let how = json!({ "ended_by": if finished { "worker" } else { "stop" } });
            self.note_end(pool, &name, finished, how, ran, min_run);
            pool.workers.remove(&name);
        }
        let pending: Vec<String> = pool
            .workers
            .iter()
            .filter(|(_, r)| r.stop_pending)
            .map(|(n, _)| n.clone())
            .collect();
        for name in pending {
            self.stop_worker(pool, &name).await;
        }
        Ok(())
    }

    /// Records how a worker ended, and pauses the top-up after too many quick
    /// or failed ends in a row.
    fn note_end(
        &self,
        pool: &mut Pool,
        name: &str,
        ok: bool,
        how: Value,
        ran: Duration,
        min_run: Duration,
    ) {
        let r = &pool.workers[name];
        let mut outcome = json!({
            "worker": name,
            "profile": r.profile,
            "model": r.model,
            "fit": r.fit,
            "ran_s": ran.as_secs(),
        });
        if let (Some(into), Some(from)) = (outcome.as_object_mut(), how.as_object()) {
            into.extend(from.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        if ok {
            pool.finished.push(outcome);
        } else {
            pool.failed.push(outcome);
        }
        if !ok || ran < min_run {
            pool.quick_failures += 1;
            if pool.quick_failures >= PAUSE_AFTER && pool.paused.is_none() {
                pool.paused = Some(format!(
                    "{PAUSE_AFTER} workers in a row failed or exited within {} s; supervise_start resumes",
                    min_run.as_secs()
                ));
            }
        } else {
            pool.quick_failures = 0;
        }
    }

    /// Starts workers until the pool is full or the ready work runs out, one
    /// per ready item that no idle worker is already waiting for.
    async fn top_up(&self, pool: &mut Pool) -> Result<Vec<String>> {
        if !pool.armed || pool.paused.is_some() {
            return Ok(Vec::new());
        }
        let peeked = self.peek(&pool.filter).await?;
        let mut ready = peeked["next"].as_array().cloned().unwrap_or_default();
        // An idle worker is held to its fit row, so it waits for the first
        // ready item of that row, not for just any.
        let mut surplus = Vec::new();
        for (name, label, age) in self.idle(pool).await? {
            let at = ready
                .iter()
                .position(|i| self.fit_label(pool, &Fields::of_peeked(i)) == label);
            match at {
                Some(at) => {
                    ready.remove(at);
                }
                // Its row has nothing ready. Past a round it is not about to
                // get an item, so it may be recycled for another row's.
                None if age >= self.0.config.top_up_every() => surplus.push(name),
                None => {}
            }
        }
        // A full pool of workers idle on rows with no work would starve the
        // rows that have some.
        let free = pool.target.saturating_sub(live(pool));
        for name in surplus.into_iter().take(ready.len().saturating_sub(free)) {
            self.stop_worker(pool, &name).await;
        }
        let live = live(pool);
        if live >= pool.target {
            return Ok(Vec::new());
        }
        let room = (pool.target - live)
            .min(ready.len())
            .min(LAUNCHES_PER_ROUND);
        let mut started = Vec::new();
        for item in ready.iter().take(room) {
            match self.launch(pool, &Fields::of_peeked(item)).await {
                Ok(name) => started.push(name),
                Err(Launch::Cap) => break,
                Err(Launch::Config(why)) => {
                    pool.paused = Some(format!("{why}; supervise_start resumes"));
                    pool.last_error = Some(why);
                    break;
                }
                Err(Launch::Failed(why)) => {
                    pool.quick_failures += 1;
                    if pool.quick_failures >= PAUSE_AFTER {
                        pool.paused = Some(format!(
                            "{PAUSE_AFTER} launches in a row failed, the last with: {why}; supervise_start resumes"
                        ));
                        pool.last_error = Some(why);
                        break;
                    }
                    pool.last_error = Some(why);
                }
            }
        }
        Ok(started)
    }

    /// How the fit would label a launch for `item`, as `Running::fit` does.
    fn fit_label(&self, pool: &Pool, item: &Fields) -> String {
        if pool.profile.is_some() {
            return "pool".into();
        }
        match self.0.config.fit(Some(item)) {
            Some(p) => p.row.map_or("default".into(), |n| n.to_string()),
            None => String::new(),
        }
    }

    /// The fit of each live worker that holds nothing yet: each is about to
    /// take a ready item.
    async fn idle(&self, pool: &Pool) -> Result<Vec<(String, String, Duration)>> {
        let listed = self.0.api.get("/v1/work/workers").await.map_err(text)?;
        let holding: BTreeSet<&str> = listed["workers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| !w["holds"].is_null())
            .filter_map(|w| w["worker"].as_str())
            .collect();
        Ok(pool
            .workers
            .iter()
            // A hook worker may never take anything this pool can see.
            .filter(|(n, r)| {
                r.kind == Kind::Command && !r.stop_pending && !holding.contains(n.as_str())
            })
            .map(|(n, r)| (n.clone(), r.fit.clone(), r.started.elapsed()))
            .collect())
    }

    async fn peek(&self, filter: &Value) -> Result<Value> {
        let mut body = json!({ "limit": PEEK });
        if let (Some(into), Some(from)) = (body.as_object_mut(), filter.as_object()) {
            into.extend(from.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        self.0.api.call("/v1/work/peek", body).await.map_err(text)
    }

    async fn launch(&self, pool: &mut Pool, item: &Fields) -> Result<String, Launch> {
        let cfg = &self.0.config;
        let mut filter = pool.filter.clone();
        let (profile_name, fit_model, fit) = match &pool.profile {
            Some(p) => (p.clone(), None, "pool".to_owned()),
            None => match cfg.fit(Some(item)) {
                Some(pick) => {
                    // The worker keeps to the items this row picked it for.
                    if let (Some(hold), Some(into)) = (cfg.hold(pick.row), filter.as_object_mut()) {
                        into.insert("fit_hold".into(), hold);
                    }
                    (
                        pick.profile.to_owned(),
                        pick.model.map(str::to_owned),
                        pick.row.map_or("default".to_owned(), |n| n.to_string()),
                    )
                }
                None => {
                    return Err(Launch::Failed(
                        "no fit row matches and there is no default_profile".into(),
                    ));
                }
            },
        };
        let profile = cfg.profile(&profile_name).map_err(fail)?;
        if let (true, Some(into)) = (profile.one_item, filter.as_object_mut()) {
            into.insert("one_item".into(), json!(true));
        }
        let model = pool
            .model
            .clone()
            .or(fit_model)
            .or_else(|| profile.model.clone());
        if profile.kind == Kind::Command && profile.needs_model() && model.is_none() {
            return Err(Launch::Failed(format!(
                "profile {profile_name} fills {{model}} and this launch has none"
            )));
        }
        // The worker reads the same directory when it starts. A file that does
        // not load would leave it unable to claim, so nothing starts and the
        // pool pauses until a person fixes it; no item spends a try.
        if let Err(e) = crate::procedures::Library::load(cfg.procedures.as_deref()) {
            return Err(Launch::Config(format!(
                "the work procedures did not load: {e:#}"
            )));
        }
        if profile.container().is_some() {
            self.fits_a_container(&profile_name)
                .map_err(|e| Launch::Config(format!("{e:#}")))?;
        }
        let Some(worker) = self.next_name(pool) else {
            return Err(Launch::Cap);
        };
        let environment = profile.environment.as_ref().and_then(|e| e.record());
        let mut body = json!({
            "worker": worker,
            "vendor": profile.vendor,
            "profile": profile_name,
            "model": model,
            "project": cfg.project,
            "exchange": profile.kind == Kind::Hook,
        });
        if let Some(e) = &environment {
            body["environment"] = e.clone();
        }
        let reply = match self.0.api.call("/v1/work/workers", body).await {
            Ok(r) => r,
            Err(CallError::Refused(m)) if m.contains("worker_cap") => return Err(Launch::Cap),
            // An older log cannot hold the binding. Starting the worker unbound
            // would let it take any project's work, so nothing starts until a
            // person raises the log's format.
            // Likewise a container worker: one started without the record
            // would run isolated with nothing to show it.
            Err(CallError::Refused(m)) if m.contains("needs log format") => {
                return Err(Launch::Config(if environment.is_some() {
                    format!("profile {profile_name} runs its workers in a container, and {m}")
                } else {
                    format!("this supervisor is bound to a project, and {m}")
                }));
            }
            // A start whose answer was lost may have landed; the next round's
            // adopt stops it.
            Err(e) => return Err(Launch::Failed(text(e).to_string())),
        };
        let mut running = Running {
            kind: profile.kind,
            profile: profile_name,
            vendor: profile.vendor.clone(),
            model,
            fit,
            filter: filter.clone(),
            held_once: false,
            started: Instant::now(),
            child: None,
            tree: None,
            config_file: None,
            log: None,
            container: None,
            env_file: None,
            environment,
            stop_pending: false,
        };
        let went = match profile.kind {
            Kind::Command => {
                let token = reply["token"].as_str().unwrap_or_default();
                self.spawn(profile, &worker, token, &filter, &mut running)
            }
            Kind::Hook => {
                let code = reply["code"].as_str().unwrap_or_default();
                self.call_hook(profile, &worker, code, &running, &filter)
                    .await
            }
        };
        pool.workers.insert(worker.clone(), running);
        if let Err(e) = went {
            // The token is live on the tracker: stop it before anything else.
            self.stop_worker(pool, &worker).await;
            return Err(Launch::Failed(format!("{worker}: {e:#}")));
        }
        Ok(worker)
    }

    fn next_name(&self, pool: &mut Pool) -> Option<String> {
        let name = (1..=MAX_NAMES)
            .map(|n| format!("{}-w{n}", self.0.me.as_str()))
            .find(|n| !pool.used.contains(n))?;
        pool.used.insert(name.clone());
        Some(name)
    }

    /// Writes the worker's MCP config and starts its command, with an empty
    /// environment plus what the profile passes, so no secret of the
    /// supervisor's reaches the worker.
    fn spawn(
        &self,
        profile: &Profile,
        worker: &str,
        token: &str,
        filter: &Value,
        running: &mut Running,
    ) -> Result<()> {
        if token.is_empty() {
            bail!("the tracker answered no token");
        }
        let own = self.0.state_dir.join(worker);
        render::private_dir(&own)?;
        let workdir = match &profile.workdir {
            Some(w) => {
                let vars = Vars {
                    model: None,
                    worker,
                    mcp_config_path: None,
                    workdir: None,
                };
                let dir = render::absolute(Path::new(&render::fill(w, &["worker"], &vars)?));
                if !dir.exists() {
                    render::private_dir(&dir)?;
                }
                dir
            }
            None => own.clone(),
        };
        let workdir_s = workdir.to_str().context("the workdir is not UTF-8")?;
        let path_vars = Vars {
            model: None,
            worker,
            mcp_config_path: None,
            workdir: Some(workdir_s),
        };
        let config_file = match &profile.mcp_config_file {
            Some(f) => render::absolute(Path::new(&render::fill(f, &PATH_VARS, &path_vars)?)),
            None => own.join(match profile.mcp_config {
                config::Format::Json => "mcp.json",
                config::Format::Toml => "mcp.toml",
            }),
        };
        let mut env = self.0.base.env.clone();
        env.insert("KBL_AGENT".into(), worker.into());
        env.insert("KBL_TRACKER_TOKEN".into(), token.into());
        env.insert("KBL_WORK_FILTER".into(), filter.to_string());
        if let Some(dir) = &self.0.config.procedures {
            env.insert(
                "KBL_PROCEDURES_DIR".into(),
                dir.to_str()
                    .context("the procedures path is not UTF-8")?
                    .into(),
            );
        }
        let container = profile.container();
        // In a container the MCP config starts the image's own kbl-mcp, or
        // this one mounted at the same path.
        let kbl_mcp = container
            .and_then(|c| c.kbl_mcp.clone())
            .unwrap_or_else(|| self.0.kbl_mcp.clone());
        let text = render::mcp_config(profile.mcp_config, &kbl_mcp, &env)?;
        render::write_private(&config_file, &text)?;
        running.config_file = Some(config_file.clone());
        let config_s = config_file
            .to_str()
            .context("the MCP config path is not UTF-8")?;
        let vars = Vars {
            model: running.model.as_deref(),
            worker,
            mcp_config_path: Some(config_s),
            workdir: Some(workdir_s),
        };
        let (program, args) = profile.command.split_first().expect("checked at load");
        let args = args
            .iter()
            .map(|a| render::fill(a, &COMMAND_VARS, &vars))
            .collect::<Result<Vec<_>>>()?;
        let log_path = own.join("out.log");
        let log = render::create_private_log(&log_path).context("open the worker's log")?;
        running.log = Some(log_path);
        // What the worker's own process gets: an empty environment plus what
        // the profile passes and sets.
        let mut worker_env: BTreeMap<String, String> = profile
            .pass_env
            .iter()
            .filter_map(|name| Some((name.clone(), (self.0.env)(name)?)))
            .collect();
        for (k, v) in &profile.fixed_env() {
            worker_env.insert(k.clone(), render::fill(v, &PATH_VARS, &path_vars)?);
        }
        let mut cmd = match container {
            None => {
                let mut cmd = tokio::process::Command::new(program);
                cmd.args(&args)
                    .current_dir(&workdir)
                    .env_clear()
                    .envs(&worker_env);
                cmd
            }
            Some(c) => {
                // Mounted, so the container reaches them at the paths its
                // MCP config and command name.
                let mut binds = vec![Bind::same(&workdir, true)];
                if !config_file.starts_with(&workdir) {
                    binds.push(Bind::same(&config_file, false));
                }
                if c.kbl_mcp.is_none() {
                    binds.push(Bind::same(&self.0.kbl_mcp, false));
                }
                for name in ["KBL_FELIX_CA_FILE", "KBL_FELIX_ID_TOKEN_FILE"] {
                    if let Some(p) = env.get(name).map(PathBuf::from)
                        && p.is_absolute()
                        && p.exists()
                    {
                        binds.push(Bind::same(&p, false));
                    }
                }
                if let Some(dir) = &self.0.config.procedures {
                    binds.push(Bind::same(dir, false));
                }
                binds.extend(c.binds());
                let env_path = own.join("container.env");
                render::write_private(&env_path, &environment::env_file(&worker_env)?)?;
                running.env_file = Some(env_path.clone());
                let argv = environment::run_argv(
                    c,
                    &Run {
                        supervisor: self.0.me.as_str(),
                        worker,
                        workdir: &workdir,
                        env_file: &env_path,
                        binds: &binds,
                        user: self.container_user(c.runtime),
                        program,
                        args: &args,
                    },
                )?;
                running.container = Some(c.runtime);
                let mut cmd = tokio::process::Command::new(c.runtime.program());
                cmd.args(&argv)
                    .current_dir(&own)
                    .env_clear()
                    .envs(self.runtime_env());
                cmd
            }
        };
        cmd.stdin(Stdio::null())
            .stdout(Stdio::from(log.try_clone()?))
            .stderr(Stdio::from(log))
            .kill_on_drop(true);
        // Its own group or job, so a stop ends what the vendor's CLI started too.
        tree::configure(&mut cmd);
        let started = container.map_or(program.as_str(), |c| c.runtime.program());
        let child = cmd.spawn().with_context(|| format!("start {started}"))?;
        running.tree = Some(tree::Tree::attach(&child));
        running.child = Some(child);
        Ok(())
    }

    /// The supervisor's variables the runtime's own CLI gets, from
    /// [`RUNTIME_ENV`] only.
    fn runtime_env(&self) -> Vec<(&'static str, String)> {
        RUNTIME_ENV
            .iter()
            .filter_map(|name| Some((*name, (self.0.env)(name)?)))
            .collect()
    }

    /// Who the container runs as: this user, so what it writes in the
    /// workdir stays this user's, read from the state directory this
    /// process made.
    fn container_user(&self, runtime: Runtime) -> User {
        match runtime {
            Runtime::Podman => User::KeepId,
            Runtime::Docker => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt as _;
                    if let Ok(m) = std::fs::metadata(&self.0.state_dir) {
                        return User::Id(m.uid(), m.gid());
                    }
                }
                User::Image
            }
        }
    }

    /// Refuses a container launch that could not work, before any worker
    /// token is asked for: every one would fail the same way.
    fn fits_a_container(&self, profile: &str) -> Result<()> {
        if self.0.base.env.contains_key("KBL_FELIX_ID_TOKEN_COMMAND") {
            bail!(
                "profile {profile} runs its workers in a container, which cannot run KBL_FELIX_ID_TOKEN_COMMAND, a program on this host; give workers KBL_FELIX_ID_TOKEN_FILE instead"
            );
        }
        let tracker = &self.0.base.tracker_url;
        let broker = self.0.base.env.get("KBL_FELIX_BROKER");
        for addr in std::iter::once(tracker).chain(broker) {
            if environment::on_loopback(addr) {
                bail!(
                    "profile {profile} runs its workers in a container, which does not share this host's loopback, so it cannot reach {addr}; use an address the container's network reaches"
                );
            }
        }
        Ok(())
    }

    /// Ends the worker's container by name, running or not, off the pool's
    /// lock. A container already gone makes the runtime fail, which is fine.
    fn remove_container(&self, runtime: Runtime, worker: &str) {
        let mut cmd = tokio::process::Command::new(runtime.program());
        cmd.args(environment::stop_argv(worker))
            .env_clear()
            .envs(self.runtime_env())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match cmd.spawn() {
            Ok(mut child) => {
                tokio::spawn(async move {
                    let _ = child.wait().await;
                });
            }
            Err(e) => {
                tracing::warn!(worker, error = %e, "could not run {} to end the container", runtime.program());
            }
        }
    }

    /// Hands a hosted agent its worker name and a one-time code; the token
    /// itself stays with the tracker until the agent trades the code.
    async fn call_hook(
        &self,
        profile: &Profile,
        worker: &str,
        code: &str,
        running: &Running,
        filter: &Value,
    ) -> Result<()> {
        if code.is_empty() {
            bail!("the tracker answered no code");
        }
        let url = profile.url.as_deref().expect("checked at load");
        let mut req = self.0.hook.post(url).json(&json!({
            "worker": worker,
            "supervisor": self.0.me.as_str(),
            "code": code,
            "tracker_url": self.0.base.tracker_url,
            "vendor": running.vendor,
            "profile": running.profile,
            "model": running.model,
            "filter": filter,
        }));
        if let Some(name) = &profile.hook_token_env {
            let bearer = (self.0.env)(name).with_context(|| format!("{name} is not set"))?;
            req = req.bearer_auth(bearer);
        }
        let status = req
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("the hook did not answer: {}", e.without_url()))?
            .status();
        if !status.is_success() {
            bail!("the hook answered {status}");
        }
        Ok(())
    }

    /// Stops a worker: on the tracker first, so its token dies before its
    /// process does, then the process and its config file.
    async fn stop_worker(&self, pool: &mut Pool, name: &str) {
        let Some(r) = pool.workers.get_mut(name) else {
            return;
        };
        let stopped = match self
            .0
            .api
            .call("/v1/work/workers/stop", json!({ "worker": name }))
            .await
        {
            // `bad_worker`: the tracker has it stopped already, or never had it.
            // Any other refusal (a revoked token) leaves the stop to retry.
            Ok(_) => true,
            Err(CallError::Refused(m)) => m.contains("bad_worker"),
            Err(_) => false,
        };
        // The container first: killing the runtime's client alone would
        // leave it running.
        if let Some(runtime) = r.container.take() {
            self.remove_container(runtime, name);
        }
        if let Some(child) = r.child.take() {
            kill_group(r.tree.take(), child);
        }
        if let Some(f) = r.config_file.take() {
            let _ = tokio::fs::remove_file(f).await;
        }
        if let Some(f) = r.env_file.take() {
            let _ = tokio::fs::remove_file(f).await;
        }
        if stopped {
            pool.workers.remove(name);
        } else {
            r.stop_pending = true;
        }
    }
}

/// Kills the worker's whole process tree, then reaps the child off the
/// pool's lock.
fn kill_group(tree: Option<tree::Tree>, mut child: Child) {
    if let Some(tree) = tree {
        tree.kill();
    }
    let _ = child.start_kill();
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
}

/// Longest log line `supervise_status` repeats.
const LOG_LINE_MAX: usize = 300;

/// The last non-blank line of a worker's log, read from its final 4 KiB,
/// without control characters and cut to `LOG_LINE_MAX` characters.
fn last_log_line(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(4096))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let line = text.lines().rev().map(str::trim).find(|l| !l.is_empty())?;
    Some(
        line.chars()
            .filter(|c| !c.is_control())
            .take(LOG_LINE_MAX)
            .collect(),
    )
}

fn live(pool: &Pool) -> usize {
    pool.workers.values().filter(|r| !r.stop_pending).count()
}

/// Ready counts by kind and by tier, from a peek.
fn shape(peeked: &Value) -> Value {
    let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
    let mut tiers: BTreeMap<String, u64> = BTreeMap::new();
    let next = peeked["next"].as_array().cloned().unwrap_or_default();
    for it in &next {
        *kinds
            .entry(it["work"].as_str().unwrap_or("?").to_owned())
            .or_default() += 1;
        *tiers.entry(it["tier"].to_string()).or_default() += 1;
    }
    json!({ "ready": next.len(), "ready_counted_up_to": PEEK, "by_kind": kinds, "by_tier": tiers })
}

/// Ready work a pool on `filter` does not take for want of a procedure, by
/// kind, with why.
fn excluded(peeked: &Value, filter: &Value) -> Value {
    let taken: Vec<&str> = filter["kinds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let known = crate::procedures::kinds();
    let mut by: BTreeMap<String, u64> = BTreeMap::new();
    for it in peeked["next"].as_array().into_iter().flatten() {
        let kind = it["work"].as_str().unwrap_or("?");
        if !taken.contains(&kind) {
            *by.entry(kind.to_owned()).or_default() += 1;
        }
    }
    Value::Array(
        by.into_iter()
            .map(|(kind, n)| {
                let why = if known.contains(&kind.as_str()) {
                    "this pool's kinds leave it out".to_owned()
                } else {
                    format!("there is no work procedure for {kind} work")
                };
                json!({ "kind": kind, "ready": n, "why": why })
            })
            .collect(),
    )
}

fn text(e: CallError) -> anyhow::Error {
    anyhow::Error::msg(crate::work::message(e))
}

fn fail(e: anyhow::Error) -> Launch {
    Launch::Failed(format!("{e:#}"))
}

#[cfg(all(test, unix))]
mod tests;
