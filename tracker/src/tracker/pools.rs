//! Starting a project's agents from the dashboard (docs/design/kbl-builds-kbl.md,
//! step 10). A person records a request naming a supervisor and a count; the
//! supervisor, which polls here, applies it with its own `supervise_start` and
//! answers once. No command leaves the browser: the request names only how
//! many workers the supervisor's existing pool should have.
use std::time::Duration;

use kbl_core::names::{AgentName, Key};
use kbl_core::work::{Actor, MAX_POOL_REASON, MAX_WORKERS_PER_SUPERVISOR, Target, WorkRecord};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Broker, Error, Tracker, agent_key, now_ms};

/// What a supervisor last told the tracker when it polled. Memory only: a
/// supervisor that has not polled since this tracker started is not listed
/// until it does, which it does every few seconds.
#[derive(Debug, Clone)]
pub(super) struct Seen {
    project: Option<Target>,
    live: u32,
    target: u32,
    paused: Option<String>,
    at_ms: u64,
}

/// A supervisor that has not polled for this long is shown offline.
pub(crate) const ONLINE: Duration = Duration::from_secs(60);

/// Longest pause reason a supervisor reports, in bytes; longer is cut.
const MAX_PAUSED: usize = 300;

/// A supervisor's poll: its project binding and its pool as it is now.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Poll {
    #[serde(default)]
    pub(crate) project: Option<Target>,
    #[serde(default)]
    pub(crate) live: u32,
    #[serde(default)]
    pub(crate) target: u32,
    #[serde(default)]
    pub(crate) paused: Option<String>,
}

impl<B: Broker> Tracker<B> {
    /// A supervisor polls: the tracker notes it as online with its pool, and
    /// answers with its latest request if it has not answered that one.
    pub(crate) async fn pool_poll(&self, sup: &AgentName, poll: Poll) -> Result<Value, Error> {
        if poll.project.as_ref().is_some_and(|p| !p.is_project()) {
            return Err(Error::Invalid(
                "project must name a source and an owner/name repo".into(),
            ));
        }
        self.begin().await?;
        let key = agent_key(sup);
        let mut core = self.0.core.lock().await;
        let mut paused = poll.paused;
        if let Some(p) = &mut paused
            && p.len() > MAX_PAUSED
        {
            let mut cut = MAX_PAUSED;
            while !p.is_char_boundary(cut) {
                cut -= 1;
            }
            p.truncate(cut);
        }
        core.supervisors.insert(
            key.clone(),
            Seen {
                project: poll.project,
                live: poll.live,
                target: poll.target,
                paused,
                at_ms: now_ms(),
            },
        );
        let open = core
            .state
            .pools
            .get(&key)
            .filter(|p| p.ack.is_none())
            .map(|p| json!({ "request": p.request, "count": p.count, "project": p.project }));
        Ok(json!({ "request": open }))
    }

    /// The supervisor's answer to its latest request: applied, with its live
    /// count then, or refused with why. Recorded once; a second answer is refused.
    pub(crate) async fn pool_ack(
        &self,
        sup: &AgentName,
        request: Key,
        applied: bool,
        reason: Option<String>,
        live: u32,
    ) -> Result<Value, Error> {
        if reason.as_ref().is_some_and(|r| r.len() > MAX_POOL_REASON) {
            return Err(Error::Invalid(format!(
                "reason is at most {MAX_POOL_REASON} bytes"
            )));
        }
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        let record = WorkRecord::PoolAcknowledged {
            request,
            applied,
            reason,
            live,
        };
        let offset = self
            .append(&mut core, Actor::Agent, agent_key(sup), record)
            .await?;
        // The answer is newer than the supervisor's last poll: an applied
        // request's count is its pool's target now.
        let count = core.state.pools.get(&agent_key(sup)).map(|p| p.count);
        if let Some(seen) = core.supervisors.get_mut(&agent_key(sup)) {
            seen.live = live;
            if let (true, Some(c)) = (applied, count) {
                seen.target = c;
            }
        }
        Ok(json!({ "kind": "pool_acknowledged", "offset": offset }))
    }

    /// A person asks `supervisor` for `count` workers, 0 to stop its pool. The
    /// supervisor must have polled with a project binding, and `project`, when
    /// given, must be that binding: a request never retargets a pool.
    pub(crate) async fn pool_request(
        &self,
        person: Key,
        request: Key,
        supervisor: Key,
        project: Option<Target>,
        count: u32,
    ) -> Result<Value, Error> {
        if count as usize > MAX_WORKERS_PER_SUPERVISOR {
            return Err(Error::Invalid(format!(
                "count is at most {MAX_WORKERS_PER_SUPERVISOR}"
            )));
        }
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        let Some(seen) = core.supervisors.get(&supervisor) else {
            return Err(Error::Refused {
                why: "unknown_supervisor".into(),
            });
        };
        let Some(bound) = seen.project.clone() else {
            return Err(Error::Refused {
                why: "supervisor_not_bound".into(),
            });
        };
        if let Some(p) = &project
            && !(p.source == bound.source && p.repo.eq_ignore_ascii_case(&bound.repo))
        {
            return Err(Error::Refused {
                why: "wrong_project".into(),
            });
        }
        let record = WorkRecord::PoolRequested {
            request: request.clone(),
            supervisor,
            project: bound,
            count,
        };
        let offset = self
            .append(&mut core, Actor::Person, person, record)
            .await?;
        Ok(json!({ "kind": "pool_requested", "request": request, "offset": offset }))
    }

    /// Every supervisor that has polled or been asked: its binding, whether it
    /// is online, its pool as it last said, how many of its workers hold work,
    /// and its latest request with the answer.
    pub(crate) async fn pools(&self) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let s = &core.state;
        let now = now_ms();
        let mut names: Vec<&Key> = core.supervisors.keys().chain(s.pools.keys()).collect();
        names.sort();
        names.dedup();
        let list: Vec<Value> = names
            .into_iter()
            .map(|sup| {
                let seen = core.supervisors.get(sup);
                let workers: Vec<&Key> = s.live_workers(sup).map(|(k, _)| k).collect();
                let busy = s
                    .items
                    .values()
                    .filter(|i| i.closed.is_none())
                    .filter(|i| i.hold.as_ref().is_some_and(|h| workers.contains(&&h.by)))
                    .count();
                let req = s.pools.get(sup);
                json!({
                    "supervisor": sup,
                    "project": seen.and_then(|v| v.project.clone()).or_else(|| req.map(|r| r.project.clone())),
                    "online": seen.is_some_and(|v| now.saturating_sub(v.at_ms) < ONLINE.as_millis() as u64),
                    "seen_ms": seen.map(|v| v.at_ms),
                    "live": seen.map_or(workers.len() as u32, |v| v.live),
                    "target": seen.map(|v| v.target),
                    "paused": seen.and_then(|v| v.paused.clone()),
                    "busy": busy,
                    "request": req,
                })
            })
            .collect();
        Ok(json!({ "supervisors": list, "at": now }))
    }
}
