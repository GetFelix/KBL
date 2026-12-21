//! `PUT /v1/ingest/leases`: a worker's heartbeat, which renews the source
//! leases it holds and takes the ones rendezvous hashing gives it once they are
//! free. Who is live is one cache entry per group, so every tracker computes
//! the same assignment; a lease itself only moves by a version-checked write,
//! so even trackers that read membership at different moments never make two
//! holders.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::response::IntoResponse as _;
use futures::StreamExt as _;
use kbl_core::lease::{self, FENCE_MS, HEARTBEAT_MS, LEASE_MS, Lease, Step};
use kbl_core::names::Key;
use kbl_core::org::TeamName;
use kbl_core::sealed::normalize_fingerprint;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{App, Arc, Call, Json, Response, State, StatusCode, denied, refused};
use crate::felix::Broker;
use crate::tracker::Tracker;

/// Live workers one group may have. Past it a new worker is refused, so a
/// token cannot grow the table without bound.
pub(crate) const MAX_MEMBERS: usize = 256;

/// Lease reads and writes one heartbeat has in flight.
const IN_FLIGHT: usize = 16;

/// Tries at the membership entry before a heartbeat gives up with `503`.
/// With the backoff below they span about 10 s, room for a whole group
/// starting at once to get through one at a time.
const JOIN_TRIES: u32 = 12;

/// The first backoff after a lost write; each retry doubles it, to
/// [`JOIN_BACKOFF_MAX`], and waits a random part of it.
const JOIN_BACKOFF: Duration = Duration::from_millis(10);
const JOIN_BACKOFF_MAX: Duration = Duration::from_secs(2);

/// How long a worker that left stays refused. Longer than any heartbeat it
/// sent before leaving can still be on its way.
const LEFT_MS: u64 = 10 * 60_000;

/// This tracker's view of each group. The leases and membership themselves
/// live in the cache; this holds only what the config answer shows and the
/// owner map, each group behind its own lock.
#[derive(Default)]
pub(crate) struct Groups {
    groups: Mutex<HashMap<(TeamName, Key), Arc<Group>>>,
    /// Added to the wall clock, so a test can let leases run out.
    pub(crate) skew_ms: AtomicU64,
}

#[derive(Default)]
struct Group {
    view: Mutex<View>,
    /// Bumped when the view changes, to wake held config polls.
    changed: watch::Sender<u64>,
}

#[derive(Default)]
struct View {
    /// Live members as of the last membership read, sorted.
    members: Vec<String>,
    /// The connection's sources the owner map was computed for.
    sources: Vec<String>,
    /// Source to its rendezvous owner among `members`. Recomputed only when
    /// `members` or `sources` change, not on every heartbeat.
    owners: HashMap<String, String>,
    /// Worker to the leases its last heartbeat here answered.
    held: BTreeMap<String, Vec<(String, u64)>>,
}

impl View {
    fn refresh(&mut self, members: Vec<String>, sources: &[String]) -> bool {
        self.held.retain(|w, _| members.binary_search(w).is_ok());
        if self.members == members && self.sources == sources {
            return false;
        }
        self.owners = sources
            .iter()
            .filter_map(|s| {
                let o = lease::owner(s, members.iter().map(String::as_str))?;
                Some((s.clone(), o.to_owned()))
            })
            .collect();
        self.members = members;
        self.sources = sources.to_vec();
        true
    }

    fn assigned<'a>(&self, sources: &'a [String], me: &str) -> Vec<&'a String> {
        sources
            .iter()
            .filter(|s| self.owners.get(*s).map(String::as_str) == Some(me))
            .collect()
    }
}

/// The group's live members: member to the tracker time it last heartbeated.
type Members = BTreeMap<String, u64>;

/// The group's membership as the cache holds it.
#[derive(Default, Serialize, Deserialize)]
struct Membership {
    #[serde(default)]
    live: Members,
    /// Members that left, to the tracker time they stay refused until. A
    /// member is a worker run, so a heartbeat it sent before leaving that
    /// lands after cannot bring it back.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    left: BTreeMap<String, u64>,
    /// Live members that cannot poll, to why (`no_credential`, ...). They
    /// are given no sources, and the Sources page says why.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    problems: BTreeMap<String, String>,
    /// Live members that did not re-seal a secret, to the fingerprints of
    /// the group's keys their `trusted_keys` does not list.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    unpinned: BTreeMap<String, Vec<String>>,
}

impl Membership {
    fn prune(&mut self, now: u64) {
        self.live.retain(|_, seen| *seen + LEASE_MS > now);
        self.left.retain(|_, until| *until > now);
        let live = &self.live;
        self.problems.retain(|m, _| live.contains_key(m));
        self.unpinned.retain(|m, _| live.contains_key(m));
    }

    /// The live members that can poll: the ones sources go to.
    fn ready(&self) -> Vec<String> {
        self.live
            .keys()
            .filter(|m| !self.problems.contains_key(*m))
            .cloned()
            .collect()
    }
}

/// The longest problem a worker may report, and what it may hold.
const MAX_PROBLEM_BYTES: usize = 40;

fn problem_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= MAX_PROBLEM_BYTES
        && p.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
}

/// How a group's workers stand, for the Sources page: how many are live,
/// how many of those can poll, and the problems the rest reported. None when
/// the cache cannot be read.
pub(crate) async fn workers<B: Broker>(
    tracker: &Tracker<B>,
    group: &Key,
    now: u64,
) -> Option<Value> {
    let mut m = match tracker.group_members::<Membership>(group).await {
        Ok(Some((m, _))) => m,
        Ok(None) => Membership::default(),
        Err(_) => return None,
    };
    m.prune(now);
    let mut problems: BTreeMap<&str, usize> = BTreeMap::new();
    for p in m.problems.values() {
        *problems.entry(p.as_str()).or_default() += 1;
    }
    let mut view = json!({
        "live": m.live.len(),
        "ready": m.ready().len(),
        "problems": problems,
    });
    let unpinned: BTreeSet<&String> = m.unpinned.values().flatten().collect();
    if !unpinned.is_empty() {
        view["unpinned"] = json!(unpinned);
    }
    Some(view)
}

/// A random wait up to `JOIN_BACKOFF` doubled `attempt` times.
fn backoff(attempt: u32) -> Duration {
    let cap = JOIN_BACKOFF
        .saturating_mul(1 << attempt.min(16))
        .min(JOIN_BACKOFF_MAX);
    let mut b = [0u8; 4];
    let r = getrandom::fill(&mut b).map_or(u32::MAX / 2, |()| u32::from_le_bytes(b));
    cap.mul_f64(f64::from(r) / f64::from(u32::MAX))
}

impl Group {
    fn bump(&self) {
        self.changed.send_modify(|n| *n += 1);
    }
}

impl Groups {
    pub(crate) fn now_ms(&self) -> u64 {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        wall + self.skew_ms.load(Ordering::SeqCst)
    }

    fn group(&self, team: &TeamName, group: &Key) -> Arc<Group> {
        self.groups
            .lock()
            .expect("lease groups lock")
            .entry((team.clone(), group.clone()))
            .or_default()
            .clone()
    }

    /// What the config answer says about `me`, from this tracker's last view:
    /// the sources it is assigned and the leases its last heartbeat here got,
    /// with a receiver that changes when either may have. Advisory only; the
    /// heartbeat answer is what the worker acts on. Reads nothing from Felix,
    /// so a held poll stays cheap.
    pub(super) fn view(
        &self,
        team: &TeamName,
        group: &Key,
        me: &str,
        sources: &[String],
    ) -> (Value, watch::Receiver<u64>) {
        let g = self.group(team, group);
        let view = g.view.lock().expect("lease view lock");
        let leases: Vec<Value> = view
            .held
            .get(me)
            .into_iter()
            .flatten()
            .map(|(s, e)| json!({ "source": s, "epoch": e }))
            .collect();
        let answer = json!({ "assigned": view.assigned(sources, me), "leases": leases });
        (answer, g.changed.subscribe())
    }

    /// The worker a check of `source` goes to, from this tracker's last
    /// view: the one whose heartbeat here holds its lease, else (a paused
    /// source has no lease) its rendezvous owner among the live members.
    pub(super) fn check_runner(
        &self,
        team: &TeamName,
        group: &Key,
        source: &str,
    ) -> Option<String> {
        let g = self.group(team, group);
        let view = g.view.lock().expect("lease view lock");
        let holder = view
            .held
            .iter()
            .find(|(_, held)| held.iter().any(|(s, _)| s == source))
            .map(|(w, _)| w.clone());
        holder.or_else(|| {
            lease::owner(source, view.members.iter().map(String::as_str)).map(str::to_owned)
        })
    }
}

/// Why a membership write did not go through.
enum Join {
    Full,
    /// This worker run already left the group.
    Left,
    Failed,
}

/// Writes `me` into the group's membership at `now` (or out of it, when
/// `leave`), dropping members past their expiry, and answers who is live.
/// A lost write race backs off before it reads again, so a group that
/// starts at once spreads out instead of retrying in step.
async fn join<B: Broker>(
    tracker: &Tracker<B>,
    group: &Key,
    me: &str,
    now: u64,
    leave: bool,
    problem: Option<&str>,
    unpinned: &[String],
) -> Result<Vec<String>, Join> {
    for attempt in 0..JOIN_TRIES {
        if attempt > 0 {
            tokio::time::sleep(backoff(attempt)).await;
        }
        let Ok(current) = tracker.group_members::<Membership>(group).await else {
            return Err(Join::Failed);
        };
        let (mut m, version) = match current {
            Some((m, v)) => (m, Some(v)),
            None => (Membership::default(), None),
        };
        m.prune(now);
        if leave {
            m.live.remove(me);
            m.left.insert(me.to_owned(), now + LEFT_MS);
        } else {
            if m.left.contains_key(me) {
                return Err(Join::Left);
            }
            if !m.live.contains_key(me) && m.live.len() >= MAX_MEMBERS {
                return Err(Join::Full);
            }
            m.live.insert(me.to_owned(), now);
        }
        match problem {
            Some(p) if !leave => m.problems.insert(me.to_owned(), p.to_owned()),
            _ => m.problems.remove(me),
        };
        if leave || unpinned.is_empty() {
            m.unpinned.remove(me);
        } else {
            m.unpinned.insert(me.to_owned(), unpinned.to_vec());
        }
        match tracker.put_group_members(group, &m, version).await {
            Ok(true) => return Ok(m.ready()),
            Ok(false) => continue,
            Err(_) => return Err(Join::Failed),
        }
    }
    Err(Join::Failed)
}

#[derive(Deserialize)]
pub(super) struct HeartbeatBody {
    group: String,
    /// Tells apart workers that share a token. Drawn fresh on every start,
    /// so it names one run: once that run leaves, it is not let back in.
    instance: String,
    /// The worker is stopping: release what it holds and leave the group.
    #[serde(default)]
    leave: bool,
    /// The sources the worker holds now. One no longer assigned to it is
    /// still answered while its lease is live, so it is not dropped early.
    #[serde(default)]
    held: Vec<String>,
    /// Why the worker cannot poll, such as `no_credential`: it stays a
    /// member, so the Sources page can say so, but is given no sources.
    #[serde(default)]
    problem: Option<String>,
    /// Keys of the group the worker would not re-seal to, by fingerprint.
    #[serde(default)]
    unpinned: Vec<String>,
}

/// The worker as leases and the group name it: its token's name and instance.
pub(super) fn member(worker: &Key, instance: &Key) -> String {
    format!("{worker}/{instance}")
}

pub(super) async fn heartbeat<B: Broker>(
    State(app): State<Arc<App<B>>>,
    call: Call<B>,
    Json(body): Json<HeartbeatBody>,
) -> Response {
    let worker = match call.worker() {
        Ok(w) => w,
        Err(d) => return denied(d),
    };
    let (Ok(group), Ok(instance)) = (Key::new(body.group), Key::new(body.instance)) else {
        return refused(
            StatusCode::BAD_REQUEST,
            "group and instance are keys",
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
    let Some(found) = org.with_view(|state, _| {
        super::connection_for(state, &team, &group, worker.source.as_deref())
            .map(|(_, c)| (state.active_sources(c), state.pool_sources(&c.pool)))
    }) else {
        return super::super::org_unavailable();
    };
    // Only a connection of the worker's own team names the sources, and the
    // leases sit in that team's namespace: another team's are out of reach.
    let Some((sources, pool_sources)) = found else {
        return refused(
            StatusCode::CONFLICT,
            "no connection of this team names this group",
            "no_connection",
        );
    };
    let me = member(&worker.key, &instance);
    let tracker = call.tracker();
    let groups = &app.leases;
    let g = groups.group(&team, &group);
    let now = groups.now_ms();
    if body.problem.as_deref().is_some_and(|p| !problem_ok(p)) {
        return refused(
            StatusCode::BAD_REQUEST,
            "a problem is a short snake_case word",
            "invalid",
        );
    }
    if body.unpinned.len() > kbl_core::org::MAX_KEYS_PER_GROUP
        || body
            .unpinned
            .iter()
            .any(|f| f.len() > 39 || normalize_fingerprint(f).is_none())
    {
        return refused(
            StatusCode::BAD_REQUEST,
            "unpinned lists key fingerprints",
            "invalid",
        );
    }
    let joined = join(
        tracker,
        &group,
        &me,
        now,
        body.leave,
        body.problem.as_deref(),
        &body.unpinned,
    )
    .await;
    if body.leave {
        // By what the cache says this worker holds, not by any tracker's
        // memory: the worker may have heartbeated elsewhere. Released even
        // when the membership write failed, so the next holder need not
        // wait out the leases.
        release_all(tracker, groups, &sources, &me).await;
    }
    let members = match joined {
        Ok(m) => m,
        Err(Join::Left) => {
            return refused(
                StatusCode::CONFLICT,
                "this worker run left the group; a new run draws a new instance",
                "left",
            );
        }
        Err(Join::Full) => {
            return refused(
                StatusCode::TOO_MANY_REQUESTS,
                "this group has as many live workers as it may",
                "too_many_workers",
            );
        }
        Err(Join::Failed) => {
            return refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "could not record the heartbeat; try again",
                "unavailable",
            );
        }
    };
    if body.leave {
        let mut view = g.view.lock().expect("lease view lock");
        view.held.remove(&me);
        view.refresh(members, &sources);
        drop(view);
        g.bump();
        return Json(json!({ "leases": [] })).into_response();
    }
    let assigned: Vec<String> = {
        let mut view = g.view.lock().expect("lease view lock");
        let moved = view.refresh(members, &sources);
        let assigned = view.assigned(&sources, &me).into_iter().cloned().collect();
        drop(view);
        if moved {
            g.bump();
        }
        assigned
    };
    let leaving: Vec<String> = body
        .held
        .into_iter()
        .filter(|s| sources.contains(s) && !assigned.contains(s))
        .collect();
    let who = me.as_str();
    let mut got: Vec<(String, u64)> = futures::stream::iter(assigned)
        .map(|s| async move {
            let epoch = take_or_renew(tracker, &s, who, now).await;
            epoch.map(|e| (s, e))
        })
        .buffer_unordered(IN_FLIGHT)
        .filter_map(|x| async move { x })
        .collect()
        .await;
    got.sort();
    // A source whose share moved is not renewed, but while its lease is live
    // the worker still holds it: it is told how long, rather than dropped.
    let mut winding: Vec<(String, u64, u64)> = futures::stream::iter(leaving)
        .map(|s| async move {
            let (l, _) = tracker.source_lease(&s).await.ok()??;
            l.held_by(who, now)
                .then(|| (s, l.epoch, l.expires_ms.saturating_sub(now)))
        })
        .buffer_unordered(IN_FLIGHT)
        .filter_map(|x| async move { x })
        .collect()
        .await;
    winding.sort();
    {
        let mut view = g.view.lock().expect("lease view lock");
        if view.held.get(&me) != Some(&got) {
            view.held.insert(me.clone(), got.clone());
            drop(view);
            g.bump();
        }
    }
    let leases: Vec<Value> = got
        .iter()
        .map(|(s, e)| json!({ "source": s, "epoch": e }))
        .chain(
            winding
                .iter()
                .map(|(s, e, left)| json!({ "source": s, "epoch": e, "until_ms": left })),
        )
        .collect();
    Json(json!({
        "leases": leases,
        // Read with the sources just assigned, so a worker's share of the pool
        // never uses a count older than the leases it came with.
        "pool_sources": pool_sources,
        "lease_ms": LEASE_MS,
        "fence_ms": FENCE_MS,
        "heartbeat_ms": HEARTBEAT_MS,
    }))
    .into_response()
}

/// The epoch `me` holds `source` at after this heartbeat, or none. A failed
/// read or write counts as not held, which stops the worker polling it.
async fn take_or_renew<B: Broker>(
    tracker: &Tracker<B>,
    source: &str,
    me: &str,
    now: u64,
) -> Option<u64> {
    let current = tracker.source_lease(source).await.ok()?;
    let (lease, version) = match &current {
        Some((l, v)) => (Some(l), Some(*v)),
        None => (None, None),
    };
    let step = lease::step(lease, me, true, now);
    let next = lease::next(lease, me, step, now)?;
    debug_assert!(step != Step::Leave);
    match tracker.put_source_lease(source, &next, version).await {
        Ok(true) => Some(next.epoch),
        _ => None,
    }
}

/// Releases the leases `me` holds among `sources`, so the next holder need
/// not wait for them to expire.
async fn release_all<B: Broker>(
    tracker: &Tracker<B>,
    groups: &Groups,
    sources: &[String],
    me: &str,
) {
    let now = groups.now_ms();
    futures::stream::iter(sources)
        .for_each_concurrent(IN_FLIGHT, |s| async move {
            if let Ok(Some((l, v))) = tracker.source_lease(s).await
                && l.holder.as_deref() == Some(me)
            {
                let released = Lease {
                    holder: None,
                    epoch: l.epoch,
                    expires_ms: now,
                };
                let _ = tracker.put_source_lease(s, &released, Some(v)).await;
            }
        })
        .await;
}
