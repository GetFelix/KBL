//! The work tools: how an agent claims, extends, finishes and hands back work
//! items. Every call goes to the tracker over REST with the agent's own token;
//! the tracker does the Felix work and writes the records. See
//! docs/work-tracker.md.
//!
//! While an item is held, this process extends the claim on a timer, the same
//! loop the task tools use.

use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tracing::Instrument as _;

use kbl_core::record::ClaimLostCause;

use crate::felix::ExtendError;
use crate::keepalive::{self, Claim, Health, at_risk};
use crate::procedures::Library;

/// How long a claim stands without an extension, when the tracker does not say.
const VISIBILITY: Duration = Duration::from_secs(90);
/// How often a held claim is extended.
const EXTEND_EVERY: Duration = Duration::from_secs(30);
/// How long a call to the tracker may take. `work_next` waits up to 30 s inside it.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

/// Why a call to the tracker did not succeed.
#[derive(Debug)]
pub(crate) enum CallError {
    /// The claim lapsed or went to another agent.
    Lost(String),
    /// The tracker refused: the agent does not hold the item, the fold said no.
    Refused(String),
    /// The tracker could not be reached or failed.
    Down(String),
    /// The tracker ended the claim because its root's cost budget is spent.
    OverBudget(String),
}

/// The tracker's REST API, so the tools' rules can be tested without one.
pub(crate) trait TrackerApi: Clone + Send + Sync + 'static {
    fn call(
        &self,
        path: &str,
        body: Value,
    ) -> impl Future<Output = Result<Value, CallError>> + Send;

    /// A read: `path` carries any query.
    fn get(&self, path: &str) -> impl Future<Output = Result<Value, CallError>> + Send;
}

#[derive(Clone)]
pub(crate) struct Http {
    client: reqwest::Client,
    base: String,
    token: String,
}

impl Http {
    pub(crate) fn new(base: &str, token: String) -> Result<Self, reqwest::Error> {
        Ok(Self {
            client: reqwest::Client::builder().timeout(CALL_TIMEOUT).build()?,
            base: base.trim_end_matches('/').to_owned(),
            token,
        })
    }
}

impl TrackerApi for Http {
    async fn call(&self, path: &str, body: Value) -> Result<Value, CallError> {
        // The path is one of the tracker's fixed routes, never an item id.
        let span = tracing::info_span!(
            "tracker.request",
            otel.kind = "client",
            http.route = path,
            http.response.status_code = tracing::field::Empty,
        );
        let sent = self
            .client
            .post(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .headers(span.in_scope(kbl_trace::headers))
            .json(&body)
            .send()
            .instrument(span.clone())
            .await;
        if let Ok(response) = &sent {
            span.record("http.response.status_code", response.status().as_u16());
        }
        answer(sent).await
    }

    async fn get(&self, path: &str) -> Result<Value, CallError> {
        let sent = self
            .client
            .get(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .send()
            .await;
        answer(sent).await
    }
}

/// Puts the procedure for the claimed item's kind on a claim reply, fresh or
/// resumed, and the skills on the first claim this process makes, so a worker
/// whose host does not read the server's instructions still has them.
fn attach(reply: &mut Value, library: &Library, skills_sent: &std::sync::atomic::AtomicBool) {
    let kind = reply["item"]["work"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    // A verify review runs the root's holdout scenarios, so it takes the
    // verify procedure; other reviews take the review procedure.
    let procedure = if kind == "review" && !reply["item"]["verify"].is_null() {
        library.for_pass("verify")
    } else {
        library.for_kind(&kind)
    };
    reply["procedure"] = match procedure {
        Some(p) => p.json(),
        None => Value::Null,
    };
    if !skills_sent.swap(true, std::sync::atomic::Ordering::SeqCst) {
        reply["skills"] = library.skills_json();
    }
}

async fn answer(sent: Result<reqwest::Response, reqwest::Error>) -> Result<Value, CallError> {
    let response =
        sent.map_err(|e| CallError::Down(format!("could not reach the tracker: {e}")))?;
    let status = response.status();
    let reply: Value = response.json().await.unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(reply);
    }
    let message = reply["error"]
        .as_str()
        .map_or_else(|| format!("the tracker answered {status}"), str::to_owned);
    Err(match (status.as_u16(), reply["why"].as_str()) {
        (409, Some("lost")) => CallError::Lost(message),
        (409, Some("over_budget")) => CallError::OverBudget(message),
        (400..=499, _) => CallError::Refused(message),
        _ => CallError::Down(message),
    })
}

/// The one item this agent holds, and the loop that keeps its claim alive.
struct Held {
    item: String,
    /// The attempt the claim is on. Terminal calls send it so a retry after a
    /// lost answer is replayed rather than told the claim is lost.
    attempt: Option<u64>,
    /// The offset of the claim's `claimed` record, which names this claim
    /// exactly: a retried attempt reuses its number.
    claim: Option<u64>,
    extender: JoinHandle<()>,
    health: Arc<StdMutex<Health>>,
    /// What the claim's loop shares with the tools: the usage to send with
    /// the next extension, and why the tracker ended the claim.
    shared: Arc<StdMutex<Shared>>,
}

/// The latest usage the agent reported for its claim, the whole so far, and
/// the tracker's reason when it ended the claim.
#[derive(Default)]
struct Shared {
    usage: Option<Value>,
    ended: Option<String>,
}

struct Inner<T> {
    api: T,
    /// Also taken for the whole of a claim, so two calls cannot both take an item.
    held: Mutex<Option<Held>>,
    visibility: Duration,
    extend_every: Duration,
    /// Narrowing a supervisor set for this worker, laid over what the agent asks.
    pinned: Value,
    /// An item was claimed; a `one_item` worker takes no second.
    claimed_once: std::sync::atomic::AtomicBool,
    /// The procedures attached to each claim, or why they did not load. A
    /// worker whose procedures did not load claims nothing.
    procedures: Result<Arc<Library>, String>,
    /// The skills went out with a claim reply already.
    skills_sent: std::sync::atomic::AtomicBool,
}

pub(crate) struct Work<T>(Arc<Inner<T>>);

impl<T> Clone for Work<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: TrackerApi> Work<T> {
    pub(crate) fn new(
        api: T,
        visibility: Option<Duration>,
        extend_every: Option<Duration>,
    ) -> Self {
        Self(Arc::new(Inner {
            api,
            held: Mutex::new(None),
            visibility: visibility.unwrap_or(VISIBILITY),
            extend_every: extend_every.unwrap_or(EXTEND_EVERY),
            pinned: json!({}),
            claimed_once: std::sync::atomic::AtomicBool::new(false),
            procedures: Ok(Arc::new(Library::built_in())),
            skills_sent: std::sync::atomic::AtomicBool::new(false),
        }))
    }

    /// The procedures to attach to claims, or why they did not load.
    pub(crate) fn procedures(mut self, procedures: Result<Library, String>) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("procedures set before the work tools are shared")
            .procedures = procedures.map(Arc::new);
        self
    }

    /// Lays `filter` over the narrowing of every `work_next` and `work_peek`,
    /// so a worker stays on the work its supervisor started it for whatever
    /// the agent asks.
    pub(crate) fn pinned(mut self, filter: Value) -> Self {
        Arc::get_mut(&mut self.0)
            .expect("pinned before the work tools are shared")
            .pinned = filter;
        self
    }

    #[cfg(test)]
    pub(crate) async fn next(&self, wait: Option<Duration>) -> Result<String, String> {
        self.next_for(wait, Vec::new()).await
    }

    /// Like `next`, and the agent also takes reviews of the tiers it names.
    #[cfg(test)]
    pub(crate) async fn next_for(
        &self,
        wait: Option<Duration>,
        review_tiers: Vec<String>,
    ) -> Result<String, String> {
        self.next_filtered(wait, review_tiers, json!({})).await
    }

    /// Like `next_for`, and `filter` holds the narrowing fields (`kinds`,
    /// `tiers`, `repo`, `exclude_roots`) the tracker reads.
    pub(crate) async fn next_filtered(
        &self,
        wait: Option<Duration>,
        review_tiers: Vec<String>,
        filter: Value,
    ) -> Result<String, String> {
        let mut held = self.0.held.lock().await;
        if let Some(lost) = lost(&mut held) {
            return Err(lost);
        }
        if self.0.pinned["one_item"] == true
            && self
                .0
                .claimed_once
                .load(std::sync::atomic::Ordering::SeqCst)
            && held.is_none()
        {
            // Tell the tracker, so the supervisor ends the process even if
            // the agent ignores the refusal. Best effort: a round stops it too.
            let _ = self.0.api.call("/v1/work/workers/finish", json!({})).await;
            return Err("this worker takes one item and its item is done; exit now".into());
        }
        if let Some(h) = held.as_ref() {
            let mut msg = format!("you already hold {}; complete or release it first", h.item);
            if let Some(risk) = at_risk(&h.health) {
                msg.push_str(&format!(". {risk}"));
            }
            return Err(msg);
        }
        // Without its procedures a worker would take work it has no way to do
        // well, so it takes none and spends no try.
        let library = match &self.0.procedures {
            Ok(l) => l.clone(),
            Err(why) => {
                return Err(format!(
                    "the work procedures did not load, so nothing was claimed: {why}"
                ));
            }
        };
        let mut body = match wait {
            Some(w) => json!({ "wait_seconds": w.as_secs() }),
            None => json!({}),
        };
        if !review_tiers.is_empty() {
            body["review_tiers"] = json!(review_tiers);
        }
        for from in [&filter, &self.0.pinned] {
            if let (Some(into), Some(from)) = (body.as_object_mut(), from.as_object()) {
                into.extend(from.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
        }
        if let Some(o) = body.as_object_mut() {
            o.remove("one_item");
            o.insert("procedures".into(), library.wire());
        }
        let mut reply = self
            .0
            .api
            .call("/v1/work/next", body)
            .await
            .map_err(message)?;
        if reply["claimed"] == true {
            attach(&mut reply, &library, &self.0.skills_sent);
        }
        if let Some(item) = reply["claimed"]
            .as_bool()
            .filter(|c| *c)
            .and_then(|_| reply["item"]["id"].as_str())
        {
            self.0
                .claimed_once
                .store(true, std::sync::atomic::Ordering::SeqCst);
            let health = Health::fresh();
            let shared = Arc::new(StdMutex::new(Shared::default()));
            let extender = tokio::spawn(keepalive::keep_alive(
                WorkClaim {
                    work: self.clone(),
                    item: item.to_owned(),
                    shared: shared.clone(),
                },
                self.0.extend_every,
                self.0.visibility,
                health.clone(),
            ));
            *held = Some(Held {
                item: item.to_owned(),
                attempt: reply["attempt"].as_u64(),
                claim: reply["offset"].as_u64(),
                extender,
                health,
                shared,
            });
        }
        Ok(reply.to_string())
    }

    /// The next items `work_next` would hand out, in order. Nothing is claimed.
    /// (The procedures are a claim's, so a peek neither sends nor gets one.)
    pub(crate) async fn peek(
        &self,
        limit: Option<u64>,
        review_tiers: Vec<String>,
        filter: Value,
    ) -> Result<String, String> {
        let mut body = json!({});
        if let Some(n) = limit {
            body["limit"] = json!(n);
        }
        if !review_tiers.is_empty() {
            body["review_tiers"] = json!(review_tiers);
        }
        for from in [&filter, &self.0.pinned] {
            if let (Some(into), Some(from)) = (body.as_object_mut(), from.as_object()) {
                into.extend(from.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
        }
        if let Some(o) = body.as_object_mut() {
            o.remove("one_item");
        }
        let reply = self
            .0
            .api
            .call("/v1/work/peek", body)
            .await
            .map_err(message)?;
        Ok(reply.to_string())
    }

    /// A worker says it is done: the tracker ends it, gives back any item it
    /// holds, and kills its token. The local claim loop stops with it.
    pub(crate) async fn finish_worker(&self) -> Result<String, String> {
        let mut held = self.0.held.lock().await;
        let reply = self
            .0
            .api
            .call("/v1/work/workers/finish", json!({}))
            .await
            .map_err(message)?;
        if let Some(h) = held.take() {
            h.extender.abort();
        }
        Ok(reply.to_string())
    }

    /// The item this agent holds, which the tools that act on "the item" default to.
    pub(crate) async fn held_item(&self) -> Option<String> {
        self.0.held.lock().await.as_ref().map(|h| h.item.clone())
    }

    /// A tool that writes or reads a record through the tracker. A refusal
    /// comes back as the reason and leaves the claim as it was.
    pub(crate) async fn tool(&self, path: &str, body: Value) -> Result<Value, String> {
        self.0.api.call(path, body).await.map_err(message)
    }

    /// Extends the claim now, with the latest usage the agent reported.
    pub(crate) async fn extend(&self, item: &str) -> Result<String, String> {
        let usage = self.usage_of(item).await;
        match self
            .0
            .api
            .call("/v1/work/extend", extend_body(item, usage))
            .await
        {
            Ok(r) => Ok(r.to_string()),
            Err(CallError::OverBudget(_)) => {
                // The claim is over: stop extending it.
                if let Some(h) = self.0.held.lock().await.take_if(|h| h.item == item) {
                    h.extender.abort();
                }
                Err(over_budget(item))
            }
            Err(e) => Err(message(e)),
        }
    }

    /// Keeps `usage`, what each model used since the claim or its last ask,
    /// to send with the next extension of the claim on `item`. Only for the
    /// item this process holds.
    pub(crate) async fn report_usage(&self, item: &str, usage: Value) -> Result<(), String> {
        let held = self.0.held.lock().await;
        let Some(h) = held.as_ref().filter(|h| h.item == item) else {
            return Err(format!(
                "usage goes with the claim, and you do not hold {item}; report it with work_complete or work_release"
            ));
        };
        h.shared.lock().expect("shared lock").usage = Some(usage);
        Ok(())
    }

    async fn usage_of(&self, item: &str) -> Option<Value> {
        let held = self.0.held.lock().await;
        held.as_ref()
            .filter(|h| h.item == item)
            .and_then(|h| h.shared.lock().expect("shared lock").usage.clone())
    }

    /// `charge` is the report's `usage` (and a stray `cost_micros`, which the
    /// tracker refuses) as the tracker takes them.
    pub(crate) async fn complete(&self, item: &str, charge: Value) -> Result<String, String> {
        let mut body = charge;
        body["item"] = json!(item);
        self.finish("/v1/work/complete", body, item).await
    }

    pub(crate) async fn release(
        &self,
        item: &str,
        reason: Option<String>,
        why: Option<String>,
        charge: Value,
    ) -> Result<String, String> {
        let mut body = charge;
        body["item"] = json!(item);
        body["reason"] = json!(reason);
        if let Some(why) = why {
            body["why"] = json!(why);
        }
        self.finish("/v1/work/release", body, item).await
    }

    /// A call that may end the claim, such as a question. The tracker
    /// answers `"claim": "held"` when it does not.
    pub(crate) async fn finish_tool(
        &self,
        path: &str,
        item: &str,
        body: Value,
    ) -> Result<String, String> {
        self.finish(path, body, item).await
    }

    /// A post that ends the claim, such as a prerequisite. One posted from
    /// triage answers `"claim": "held"` and the claim goes on.
    pub(crate) async fn finish_post(&self, item: &str, body: Value) -> Result<String, String> {
        self.finish("/v1/work/post", body, item).await
    }

    /// Calls the tracker, then stops extending the claim if the item is settled
    /// or gone. A refusal or an outage leaves the claim held, so the agent can try again.
    async fn finish(&self, path: &str, mut body: Value, item: &str) -> Result<String, String> {
        let mut held = self.0.held.lock().await;
        let ours = held.as_ref().filter(|h| h.item == item);
        let risk = ours.and_then(|h| at_risk(&h.health));
        if let Some(h) = ours {
            if let Some(attempt) = h.attempt {
                body["attempt"] = attempt.into();
            }
            if let Some(claim) = h.claim {
                body["claim"] = claim.into();
            }
        }
        let result = self.0.api.call(path, body).await;
        let settled = match &result {
            Ok(reply) => reply["claim"] != "held",
            Err(e) => matches!(e, CallError::Lost(_) | CallError::OverBudget(_)),
        };
        if settled && let Some(h) = held.take_if(|h| h.item == item) {
            h.extender.abort();
        }
        let mut reply = result.map_err(message)?;
        if let Some(risk) = risk {
            reply["warning"] = risk.into();
        }
        Ok(reply.to_string())
    }
}

/// A held item's claim, extended through the tracker.
struct WorkClaim<T> {
    work: Work<T>,
    item: String,
    shared: Arc<StdMutex<Shared>>,
}

/// An extension's body: the item, and the usage so far when the agent
/// reported any. The tracker charges what rose since its last report.
fn extend_body(item: &str, usage: Option<Value>) -> Value {
    let mut body = json!({ "item": item });
    if let Some(u) = usage {
        body["usage"] = u;
    }
    body
}

impl<T: TrackerApi> Claim for WorkClaim<T> {
    async fn extend(&self) -> Result<Duration, ExtendError> {
        let inner = &self.work.0;
        let usage = self.shared.lock().expect("shared lock").usage.clone();
        match inner
            .api
            .call("/v1/work/extend", extend_body(&self.item, usage))
            .await
        {
            Ok(reply) => Ok(reply["deadline_ms"].as_u64().map_or(inner.visibility, |d| {
                Duration::from_millis(d.saturating_sub(now_ms()))
            })),
            Err(CallError::Lost(m)) => Err(ExtendError::Stale(anyhow::anyhow!(m))),
            Err(CallError::OverBudget(m)) => {
                self.shared.lock().expect("shared lock").ended = Some(over_budget(&self.item));
                Err(ExtendError::Stale(anyhow::anyhow!(m)))
            }
            Err(CallError::Refused(m) | CallError::Down(m)) => {
                Err(ExtendError::Failed(anyhow::anyhow!(m)))
            }
        }
    }

    async fn extended(&self, _visible: Duration) {}

    async fn failed(&self, error: &anyhow::Error) {
        let error = kbl_core::redact::redact(&format!("{error:#}")).into_owned();
        eprintln!("kbl-mcp: extending {} failed: {error}", self.item);
    }

    async fn lost(&self, _cause: ClaimLostCause) {
        eprintln!("kbl-mcp: the claim on {} is lost", self.item);
    }
}

/// If the held item's claim was lost, drops the hold and says so once.
fn lost(held: &mut Option<Held>) -> Option<String> {
    let gone = held
        .as_ref()
        .is_some_and(|h| h.health.lock().expect("health lock").lost);
    if !gone {
        return None;
    }
    let h = held.take()?;
    h.extender.abort();
    if let Some(why) = h.shared.lock().expect("shared lock").ended.take() {
        return Some(why);
    }
    Some(format!(
        "your claim on {} lapsed and the tracker may have given it to another agent. Stop working on it; use work_next for new work",
        h.item
    ))
}

/// What the agent is told when the tracker ended its claim over budget.
fn over_budget(item: &str) -> String {
    format!(
        "the tracker ended your claim on {item}: its root's cost budget is spent, so the work waits in Needs you until a person raises the budget. Stop working on it; use work_next for new work"
    )
}

pub(crate) fn message(e: CallError) -> String {
    match e {
        CallError::Lost(m)
        | CallError::Refused(m)
        | CallError::Down(m)
        | CallError::OverBudget(m) => m,
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests;
