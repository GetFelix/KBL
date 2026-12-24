//! The tracker: the only writer of `work.events` and the ready streams, and the
//! claim path for agents. See docs/work-tracker.md.
//!
//! State is the fold of `work.events` ([`kbl_core::work_fold`]). A record is
//! appended only if the fold accepts it, so the log never holds one the dashboard
//! would have to explain. `work_next` polls the ready tiers as a member named
//! after the agent and writes `claimed` before it answers: a delivery is never
//! held without a record, and `done` is written before the ack.
//!
//! Locks: `core` guards the fold and the delivery table and is held for state
//! changes and appends only; each agent has its own lock for its polls and
//! extends, so one slow Felix call stalls that agent and nobody else.
//! Every Felix call has a timeout.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use felix_client::GroupRecord;
use kbl_core::codec::Codec;
use kbl_core::content::Content;
use kbl_core::names::{AgentName, ItemId, Key};
use kbl_core::work::{
    Actor, Assignee, FORMAT_V1, FORMAT_V15, FORMAT_V41, LANES, OVER_BUDGET, PrChecks, PrPhase,
    REVIEW_LANES, ReadError, ReadyRecord, RefusalReason, ReleaseWhy, RunWanted, TIERS,
    USAGE_REPORT_EVERY_MS, Usage, WORK_EVENTS, WorkKind, WorkLogged, WorkRecord, read,
    ready_stream, valid_review_tier,
};
use kbl_core::work_fold::{Light, Reject, Stage, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use tokio::time::Instant;
use tracing::Instrument as _;

use self::selection::Filter;
use crate::felix::{Broker, ConditionalWrite, ExtendError, holder_token};

mod admission;
mod architecture;
pub(crate) mod code;
mod doc_metrics;
mod eligibility;
mod fixes;
mod holdouts;
pub(crate) use architecture::{BackfillCommit, MAX_BACKFILL_BYTES};
pub(crate) use fixes::FixOf;
pub(crate) use holdouts::NewResult;
mod pools;
pub(crate) use pools::Poll;
pub(crate) mod features;
mod ingest;
pub(crate) use ingest::{FeatureWant, Shut};
pub(crate) mod logins;
pub(crate) mod reads;
mod request_keys;
mod retro;
pub(crate) mod saves;
pub(crate) mod selection;
mod snapshots;
mod texts;
mod workers;
pub(crate) use workers::NewWorker;

/// The work loop, in the reply to a claim. A host with no prompt of its own reads it there.
const LOOP_AFTER_CLAIM: &str = "Work this item to done, then call work_complete. If you need a person, ask with work_ask (see `questions`). Call work_next again. Stop when work_next says nothing is ready, or when you are asked to stop.";

/// On every `work_next` reply. A host's own chat prompt never reaches Needs
/// you, and a session run without a terminal would wait on it forever.
pub(crate) const ASK_IN_KBL: &str = "Ask a person only with work_ask, never in your host's chat or its question prompt. A work_ask question reaches the tracker's Needs you and frees you; a chat question reaches nobody.";

/// The reply to `work_next` while the agent's own stale claim is being released.
const LOOP_RETRY: &str = "Call work_next again in a few seconds. If it keeps saying this, stop.";

/// The reply to `work_next` when there is nothing to start.
const LOOP_WHEN_EMPTY: &str = "Nothing is ready for you. End your session; do not poll in a loop.";

/// How often `work_next` looks again while it waits for work.
const POLL_EVERY: Duration = Duration::from_millis(200);
/// Longest a single `work_next` waits, so a host's tool timeout is not hit.
pub(crate) const MAX_WAIT: Duration = Duration::from_secs(30);
/// How long any one Felix call may take.
const FELIX_TIMEOUT: Duration = Duration::from_secs(10);
/// How long one lease put or read may take. Short so that one hung put still
/// leaves two more renewals inside the lease.
const LEASE_TIMEOUT: Duration = Duration::from_secs(3);
/// Tries of one `work.events` write that offsets with no record keep refusing.
const WORK_WRITE_TRIES: usize = 3;
const DEFAULT_TIER: u8 = 2;
/// An item to publish: its tier, the record it had, and whether that record lapsed.
type Want = (ItemId, u8, Option<(u8, u64)>, bool);
/// Records one poll of a lane looks at before it gives up for this call.
const MAX_LOOKED_AT: u32 = 64;
/// Visibility periods after which a ready record is published again. Felix dead-letters
/// at five handouts, and a handout cannot come sooner than one period after the last.
const RECORD_LAPSE_PERIODS: u32 = 6;
/// How long a tracker without the writer lease keeps running before it exits.
const FENCE_GRACE: Duration = Duration::from_secs(10);
/// How long an agent's broker connection stays open with no call from it.
/// Allowance for clock skew between the tracker and the lease's holder of record.
const LEASE_SKEW: Duration = Duration::from_secs(1);
const MEMBER_IDLE: Duration = Duration::from_secs(600);

pub(crate) struct Settings {
    /// The repos each agent may reach beyond its own tree.
    pub(crate) grants: crate::config::Grants,
    /// How long a claim stands without an extension.
    pub(crate) visibility: Duration,
    /// Rules that accept a finished triage without a person. Empty means every
    /// triage waits for one.
    pub(crate) triage_policy: crate::policy::TriagePolicy,
    /// How long the writer lease stands without a renewal.
    pub(crate) lease_ttl: Duration,
    /// How long a starting tracker waits for another's lease to run out.
    pub(crate) lease_wait: Duration,
    /// Dies after the first delivery is polled and before `claimed` is written.
    /// For the dev-stack check.
    pub(crate) crash_after_poll: bool,
    /// Dies after a terminal record is written and before the answer. For the
    /// dev-stack check that a retried call is replayed.
    pub(crate) crash_after_done: bool,
    /// Reviewer tier names, one ready lane each. The first reads a request
    /// first and the last gives the final review.
    pub(crate) review_tiers: Vec<String>,
    /// The least a claim is charged, whatever usage the agent reports. Usage
    /// is the agent's word, so this is what bounds a tree's cost.
    pub(crate) cost_floor_micros: u64,
    /// The team's name, the `team` label on this tracker's metrics.
    pub(crate) team: String,
    /// Agent pull requests in In review at which new fix claims pause. Zero
    /// turns the limit off.
    pub(crate) review_limit: usize,
    /// Where fold snapshots are kept, if anywhere. One folder per team inside.
    pub(crate) snapshot_dir: Option<std::path::PathBuf>,
    /// Records between snapshots. A rebuild and the running tracker each save
    /// one when this many have accumulated since the newest. Zero turns it off.
    pub(crate) snapshot_every: u64,
    /// How long an agent assignee may make no call before the tracker drops it.
    pub(crate) assignee_away: Duration,
    /// Live workers one supervisor may have.
    pub(crate) max_workers: usize,
    /// Live workers the whole team may have.
    pub(crate) max_team_workers: usize,
    /// The format a log with no records starts at. One or below writes nothing.
    pub(crate) fresh_format: u32,
    /// `fix_check` items one check on one request gets before its failure
    /// goes to a person. Zero turns them off.
    pub(crate) auto_fix_tries: u8,
}

#[cfg(test)]
pub(crate) fn default_review_tiers() -> Vec<String> {
    vec!["fast".to_owned(), "deep".to_owned()]
}

impl Settings {
    /// Whether the reviewer tiers are names, distinct, and fit the lanes.
    pub(crate) fn check_review_tiers(&self) -> Result<(), String> {
        let t = &self.review_tiers;
        if t.is_empty() || t.len() > usize::from(REVIEW_LANES) {
            return Err(format!("name between 1 and {REVIEW_LANES} reviewer tiers"));
        }
        if let Some(bad) = t.iter().find(|n| !valid_review_tier(n)) {
            return Err(format!("{bad:?} is not a reviewer tier name"));
        }
        if t.iter().enumerate().any(|(i, n)| t[..i].contains(n)) {
            return Err("reviewer tiers must be different".into());
        }
        Ok(())
    }

    /// The lane a ready item is published on: its priority tier, or its
    /// reviewer tier's lane. None when a review names a tier that is not configured.
    fn lane(&self, it: &kbl_core::work_fold::Item) -> Option<u8> {
        match &it.review {
            Some(spec) => {
                let i = self.review_tiers.iter().position(|t| *t == spec.tier)?;
                Some(TIERS + u8::try_from(i).ok()?)
            }
            None => Some(it.tier.unwrap_or(DEFAULT_TIER).min(TIERS - 1)),
        }
    }
}

#[derive(Debug)]
pub(crate) enum Error {
    /// The fold would not take the record. `why` is its reason in snake case.
    Refused { why: String },
    /// The log's format is below what the record needs. Carries the whole
    /// message: which kind, which formats, and who raises it.
    Format(String),
    /// The call is malformed or over a size limit; nothing was tried.
    Invalid(String),
    /// The caller does not hold the item.
    NotHeld(String),
    /// The claim lapsed or went to another agent.
    Lost(String),
    /// Felix failed. The call did not complete.
    Felix(anyhow::Error),
    /// The tracker cannot serve right now: no writer lease, or its state is
    /// being rebuilt from the log.
    Unavailable(String),
    /// The caller's role does not allow the call. `why` names what it needs.
    Forbidden { why: String },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Refused { why } => write!(f, "refused: {why}"),
            Error::Format(m) => write!(f, "refused: {m}"),
            Error::NotHeld(m) | Error::Lost(m) | Error::Unavailable(m) | Error::Invalid(m) => {
                f.write_str(m)
            }
            Error::Felix(e) => write!(f, "Felix failed: {e:#}"),
            Error::Forbidden { why } => write!(f, "not allowed: {why}"),
        }
    }
}

/// What `read_state` gives: the fold, what it recalls, the committed tip and
/// the snapshot under way.
type Rebuilt = (State, Recall, u64, Option<snapshots::Periodic>);

/// The error for a write Felix refused and the tracker could not send again.
fn moved_under() -> Error {
    Error::Unavailable(format!("{WORK_EVENTS} moved under this write; try again"))
}

/// The error for a record the fold refused: `why` in snake case, or the
/// format message.
fn refusal(state: &State, why: Reject, logged: &WorkLogged) -> Error {
    if why == Reject::Format {
        return Error::Format(format_refusal(
            logged.record.kind(),
            logged.min_format().max(logged.v),
            state.format(),
        ));
    }
    let why = serde_json::to_value(why)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "invalid".into());
    Error::Refused { why }
}

/// Why a record was refused for its format, in words a person can act on.
fn format_refusal(kind: &str, need: u32, log: u32) -> String {
    if need > log {
        format!(
            "format: {kind} needs log format {need}, this log is at {log}; a person raises it with \
             format_raised (see docs/upgrades.md#formats)"
        )
    } else {
        format!(
            "format: {kind} is not allowed at log format {log}; a format_raised must go above the \
             log's format (see docs/upgrades.md#formats)"
        )
    }
}

/// Which claim a terminal call is for. The claim's offset names one claim;
/// an attempt number is shared by every claim of a retried attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Which {
    Attempt(u32),
    /// The offset of the claim's `claimed` record.
    Claim(u64),
}

/// What `hold_at_tip` found.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AtTip {
    Live,
    /// The state no longer shows the hold.
    Gone,
    /// The log moved past the state, which is being rebuilt.
    Moved,
}

/// One agent's delivery of one ready record.
struct Delivery {
    /// Names this delivery among all the deliveries of the same item.
    id: u64,
    item: ItemId,
    attempt: u32,
    tier: u8,
    /// None for a claim handed straight to the item's agent assignee: it
    /// was never published, so there is nothing to settle in Felix.
    record: Option<GroupRecord>,
}

/// The delivery the tracker currently stands behind for an item. Only its
/// agent may settle it: a group ack names an offset, not a delivery, so an ack
/// from a stale holder would take the next holder's delivery.
struct Owner {
    agent: AgentName,
    id: u64,
    last_extended: Instant,
    /// Handed straight to its assignee, with no ready record behind it.
    direct: bool,
}

struct LeaseHeld {
    version: u64,
    valid_until: Instant,
}

#[derive(Default)]
struct Core {
    /// What each agent last asked for work with: the filter after its
    /// binding, its review lanes, and when. Memory only, for the eligibility
    /// explanation (`eligibility.rs`); an agent that has not asked since this
    /// tracker started is not in it.
    asked: HashMap<AgentName, eligibility::Asked>,
    /// Each supervisor's last poll for dashboard pool requests (`pools.rs`).
    /// Memory only.
    supervisors: HashMap<Key, pools::Seen>,
    state: State,
    /// The offset after the last committed record read, skipped offsets
    /// included (a new shard leader's generation start). Never taken from a
    /// refusal: Felix's tail there counts offsets claimed but not committed,
    /// and writing past one would skip a record this tracker never folded.
    tail: u64,
    /// The ready record each item is waiting on: tier and stamp.
    live: HashMap<ItemId, (u8, u64)>,
    /// Since when each Ready item's `live` record has stood, and how often it was
    /// published again for lapsing. The entry starts when the item becomes Ready
    /// and is dropped when it is claimed or settled.
    published: HashMap<ItemId, (Instant, u32)>,
    owner: HashMap<ItemId, Owner>,
    /// Items whose claim the fold refused, with the log position of the refusal.
    /// They are published again only after the log moves, or every poll would
    /// publish, refuse and ack the same item forever.
    refused: HashMap<ItemId, Option<u64>>,
    /// Review lanes an agent polled and left with nothing after passing over its own
    /// reviews, by agent and tier. Polling again would pass them over again, and each
    /// pass is an ack and a fresh publish.
    emptied: HashMap<(String, u8), Emptied>,
    /// Items whose delivery a finished holder is handing back, with the settle
    /// count when the nack ended (`u64::MAX` while it runs). A group nack names
    /// an offset, not a delivery, so it also takes the lease of anyone Felix
    /// handed the record to before it landed (felix#2207).
    handed_back: HashMap<ItemId, u64>,
    /// When each root last had an item handed out, as a count of claims. Kept in
    /// memory only: a restart starts the round-robin over.
    served: HashMap<ItemId, u64>,
    served_count: u64,
    recall: Recall,
    /// Saves of snapshots from this running state. None when snapshots are off
    /// or saving stopped until the next rebuild.
    snap: Option<snapshots::Periodic>,
    /// Agents whose token was revoked. A claim checks it under this lock, so a
    /// `work_next` that passed the token check before the revoke cannot claim
    /// after the revoke has released the agent's holds.
    revoked: HashSet<AgentName>,
    /// Attempts whose completion was refused for want of evidence and the
    /// refusal logged, so a looping agent logs it once. Memory only: after a
    /// restart one more may be logged.
    completion_refused: HashSet<(ItemId, u32)>,
    /// Agents whose delivery a takeover could not look for because Felix failed,
    /// with when the sweep may free their hold anyway: one visibility after the
    /// first failure, when Felix has let the delivery lapse too.
    recovering: HashMap<String, Recovering>,
    /// Accepts whose reply was lost, until a rebuild shows their ruling landed.
    unfinished: Vec<features::Unfinished>,
}

/// A hold whose delivery a takeover could not look for yet.
struct Recovering {
    /// When the sweep may free the hold anyway.
    until: Instant,
    /// The lanes already searched, one bit per tier.
    searched: u8,
}

/// The writer lease and whether the state may be written on. Kept apart from
/// [`Core`], whose lock an append holds for a whole Felix call: renewal must not
/// wait behind one. Locked briefly and never across an await.
#[derive(Default)]
struct LeaseState {
    held: Option<LeaseHeld>,
    /// Another tracker took the writer lease.
    fenced: bool,
    /// The state may not match the log: rebuild it before serving.
    stale: bool,
    /// The lease was taken again since the last rebuild, so the state may miss
    /// another tracker's records. Unlike an offset skip, no append may use it.
    retaken: bool,
    /// Counts retakes, so a rebuild that read before one does not clear `retaken`.
    retakes: u64,
    /// Counts conditional appends Felix refused. One past `confirmed` means
    /// another tracker may hold the lease, whatever our view of it says.
    refusals: u64,
    /// `refusals` as of the last renewal Felix granted by version.
    confirmed: u64,
}

impl LeaseState {
    /// The refusals a lease put sent now answers for: only those whose state
    /// was rebuilt before it. A grant before the rebuild says nothing about
    /// records that land during it.
    fn answerable(&self) -> u64 {
        if self.stale {
            self.confirmed
        } else {
            self.refusals
        }
    }

    /// Felix refused a conditional write, or its reply was lost: rebuild the
    /// state and confirm the lease by version before the next write.
    fn refused(&mut self) {
        self.stale = true;
        self.refusals += 1;
    }
}

/// Marks the state stale if dropped while armed: see `append`.
struct Unanswered<'a> {
    lease: &'a StdMutex<LeaseState>,
    armed: bool,
}

impl Drop for Unanswered<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.lease.lock().expect("lease lock").refused();
        }
    }
}

/// What a review lane looked like when an agent last left it with nothing to take.
struct Emptied {
    at: Option<u64>,
    /// The published items in the lane that are not the agent's own work.
    others: Vec<ItemId>,
    /// A record that is leased or dead-lettered in the lane can come free without a
    /// change here, so the mark lapses after a visibility period.
    until: Instant,
}

/// GitHub reads `owner/repo` in any case, so `getfelix/felix#12` and
/// `GetFelix/felix#12` name one request. A progress record takes the casing an
/// open item already uses, so the fold's exact compare sees one request: another
/// item's is refused as `pr_in_use`, and the item's own keeps its status.
/// Rewritten before the append rather than compared in the fold, so the fold of
/// an existing log does not change. On an old log where two open items hold
/// one request in two casings, both are refused until one closes.
fn canonical_pr(state: &State, record: &mut WorkRecord) {
    let WorkRecord::Progress {
        item, pr: Some(pr), ..
    } = record
    else {
        return;
    };
    let found = state
        .items
        .values()
        .filter(|o| o.closed.is_none() && o.id != *item)
        .chain(state.items.get(item))
        .filter_map(|o| o.pr.as_ref())
        .find(|p| p.eq_ignore_ascii_case(pr));
    if let Some(p) = found {
        *pr = p.clone();
    }
}

/// Refuses evidence outside the record's own tree, or on another stream: a
/// person reads cited records as support. Checked before the append rather
/// than in the fold, so the fold of an existing log does not change.
fn evidence_in_tree(core: &Core, record: &WorkRecord, next: u64) -> Result<(), Error> {
    let root = |item: &ItemId| core.state.items.get(item).map(|i| &i.root);
    // An unknown item is the fold's to refuse.
    let Some(own) = record.item().and_then(root) else {
        return Ok(());
    };
    for e in record.evidence() {
        if e.stream != WORK_EVENTS {
            return Err(Error::Refused {
                why: "evidence_stream".into(),
            });
        }
        // A later offset is the fold's to refuse, as evidence from the future.
        if e.offset >= next {
            continue;
        }
        let in_tree = core.recall.subjects.get(&e.offset).and_then(root) == Some(own)
            // A root made by a record in another tree, such as a deferred
            // finding, points at that record from its own context.
            || core
                .state
                .items
                .get(own)
                .is_some_and(|r| r.context.values().any(|&o| o == e.offset));
        if !in_tree {
            return Err(Error::Refused {
                why: "evidence_outside_tree".into(),
            });
        }
    }
    Ok(())
}

/// What a person saw when they chose to set a price: the price it replaces, or
/// that there was none.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ExpectedPrice {
    Seen { price_micros: u64, since_ms: u64 },
    None,
}

/// Refuses a `price_set` whose expected price (or expected absence of one) is
/// not what is in effect when the new price starts. Checked before the append, so the fold of an existing log
/// does not change.
fn price_is_expected(
    core: &Core,
    logged: &WorkLogged,
    expected: ExpectedPrice,
) -> Result<(), Error> {
    let WorkRecord::PriceSet {
        model,
        unit,
        effective_from_ms,
        ..
    } = &logged.record
    else {
        return Ok(());
    };
    let from = effective_from_ms.unwrap_or(logged.at_ms);
    let in_effect = core
        .state
        .prices_in_effect(from)
        .into_iter()
        .find(|p| p.model == *model && p.unit == *unit);
    let same = match (expected, in_effect) {
        (ExpectedPrice::None, found) => found.is_none(),
        (
            ExpectedPrice::Seen {
                price_micros,
                since_ms,
            },
            Some(p),
        ) => p.price_micros == price_micros && p.since_ms == since_ms,
        (ExpectedPrice::Seen { .. }, None) => false,
    };
    if same {
        Ok(())
    } else {
        Err(Error::Refused {
            why: "price_changed".into(),
        })
    }
}

/// Refuses a redo of an item whose pull request has a failed check unless it
/// names a note written since the check failed, so a failure is not rerun
/// unread. Checked before the append, like evidence, so the fold of an
/// existing log does not change.
fn retry_has_note(core: &Core, record: &WorkRecord) -> Result<(), Error> {
    let WorkRecord::ForkedFrom { item, note, .. } = record else {
        return Ok(());
    };
    // A closed, held or already redone item gets the fold's refusal, not a
    // request for a note that would not help.
    let red = core.state.items.get(item).filter(|it| {
        it.closed.is_none()
            && it.hold.is_none()
            && it.pending_fork.is_none()
            && it
                .pr_status
                .as_ref()
                .is_some_and(|s| s.phase == PrPhase::Open && s.checks == PrChecks::Red)
    });
    let Some(it) = red else {
        return Ok(());
    };
    // A note the item does not have is the fold's to refuse.
    if note.is_some_and(|n| Some(n) > it.red_since) {
        return Ok(());
    }
    Err(Error::Refused {
        why: "note_required".into(),
    })
}

/// What the tracker keeps per record offset, so a call does not scan the log.
#[derive(Default)]
struct Recall {
    /// The text of context, note, question, answer, decision and triage records.
    texts: texts::Texts,
    /// The item each record names, so evidence can be held to its tree.
    subjects: HashMap<u64, ItemId>,
    /// Edges ingest made: its `linked` found no edge and the fold created it
    /// from that record. Ingest may unlink only these. The fold keeps no author
    /// for an edge, and one from a prerequisite, an answer or anyone else's
    /// link is never ingest's to remove.
    ingest_edges: HashSet<(ItemId, ItemId)>,
    /// The claims of each attempt and how each ended, so a terminal call
    /// retried after a lost answer can be told what it already wrote. A retry
    /// after a release or lapse claims the same attempt number again.
    attempts: HashMap<(ItemId, u32), Vec<ClaimLog>>,
    /// The attempt each `claimed` record is in, by its offset.
    claims: HashMap<u64, (ItemId, u32)>,
    /// The request keys callers sent lately, so a retry is answered with the first write.
    requests: request_keys::Requests,
}

/// What reading a record's text back from the log found.
#[derive(Clone)]
enum TextRead {
    Text(Content),
    /// The record is there and has no text.
    NoText,
    /// No record at the offset: retention trimmed it.
    Gone,
}

/// One `claimed` record and the record that ended it.
#[derive(Clone, Serialize, Deserialize)]
struct ClaimLog {
    offset: u64,
    by: Key,
    /// Handed straight to its agent assignee, so no ready record stands
    /// behind it. Kept so a restart recovers it as such after a reassign.
    /// Required: a snapshot from before it is skipped and the log refolded.
    direct: bool,
    ended: Option<Ended>,
}

/// The record that ended a claim.
#[derive(Clone, Serialize, Deserialize)]
struct Ended {
    offset: u64,
    kind: String,
    /// What a `prerequisite` named, so a retry naming another is not replayed.
    prerequisite: Option<ItemId>,
    actor: Actor,
    by: Key,
}

impl Recall {
    /// `created` says the record made an edge that was not there before it.
    /// `state` is the fold with the record applied.
    fn remember(
        &mut self,
        offset: u64,
        logged: &WorkLogged,
        state: &State,
        me: &Key,
        created: bool,
        rejected: bool,
    ) {
        let record = &logged.record;
        if !rejected {
            self.requests.remember(offset, logged);
        }
        if let Some(item) = record.item() {
            self.subjects.insert(offset, item.clone());
        }
        if !rejected {
            self.attempt(offset, logged, state);
        }
        match record {
            WorkRecord::Linked { item, to } => {
                let edge = (item.clone(), to.clone());
                if logged.actor == Actor::Tracker && logged.by != *me {
                    if created {
                        self.ingest_edges.insert(edge);
                    }
                } else {
                    // A person or an agent who links it makes it theirs too.
                    self.ingest_edges.remove(&edge);
                }
            }
            WorkRecord::Unlinked { item, to } => {
                self.ingest_edges.remove(&(item.clone(), to.clone()));
            }
            // The waiter is `item` on the build and triage paths alike, and an
            // agent's wait (and its release ask) is not ingest's to drop.
            WorkRecord::Prerequisite {
                item, prerequisite, ..
            } => {
                self.ingest_edges
                    .remove(&(item.clone(), prerequisite.clone()));
            }
            _ => {}
        }
        if let Some(text) = texts::text_of(record) {
            self.texts.insert(offset, text);
        }
    }

    fn attempt(&mut self, offset: u64, logged: &WorkLogged, state: &State) {
        let (item, attempt, ends) = match &logged.record {
            WorkRecord::Claimed { item, attempt, .. } => (item, *attempt, false),
            WorkRecord::Done { item, attempt, .. }
            | WorkRecord::Released { item, attempt, .. }
            | WorkRecord::GaveUp { item, attempt, .. } => (item, *attempt, true),
            // A triage prerequisite leaves the claim going on.
            WorkRecord::Prerequisite {
                item,
                attempt,
                triage: None,
                ..
            } => (item, *attempt, true),
            _ => return,
        };
        let claims = self.attempts.entry((item.clone(), attempt)).or_default();
        if !ends {
            self.claims.insert(offset, (item.clone(), attempt));
            // Claims from before the flag were direct only for an item assigned
            // to the claimer: a lane claim is never written for one
            // (`claim_from` acks it), so that was exactly `try_assigned`.
            let flagged = matches!(&logged.record, WorkRecord::Claimed { direct: true, .. });
            let direct = flagged
                || state.items.get(item).and_then(|i| i.assignee.as_ref())
                    == Some(&Assignee::Agent(logged.by.clone()));
            claims.push(ClaimLog {
                offset,
                by: logged.by.clone(),
                direct,
                ended: None,
            });
        } else if let Some(c) = claims.last_mut().filter(|c| c.ended.is_none()) {
            c.ended = Some(Ended {
                offset,
                kind: logged.record.kind().to_owned(),
                prerequisite: match &logged.record {
                    WorkRecord::Prerequisite { prerequisite, .. } => Some(prerequisite.clone()),
                    _ => None,
                },
                actor: logged.actor,
                by: logged.by.clone(),
            });
        }
    }

    /// Whether `agent`'s newest claim of `attempt` was handed straight to it.
    fn direct(&self, item: &ItemId, attempt: u32, agent: &str) -> bool {
        self.attempts
            .get(&(item.clone(), attempt))
            .and_then(|c| c.last())
            .is_some_and(|c| c.direct && c.by.as_str() == agent)
    }

    /// The offset of the newest `claimed` record of `attempt`.
    fn claimed(&self, item: &ItemId, attempt: u32) -> Option<u64> {
        let claims = self.attempts.get(&(item.clone(), attempt))?;
        claims.last().map(|c| c.offset)
    }

    /// The offset of the record that ended the claim `which` names, if `agent`
    /// itself wrote it as `kind`. By attempt, that is `agent`'s latest claim of
    /// it. A record the tracker or a person wrote, such as `released lapsed`, is
    /// not the agent's outcome.
    fn ended_by(
        &self,
        item: &ItemId,
        which: Which,
        agent: &AgentName,
        kind: &str,
        prerequisite: Option<&ItemId>,
    ) -> Option<u64> {
        let mine = |c: &&ClaimLog| c.by.as_str() == agent.as_str();
        let claim = match which {
            Which::Attempt(a) => self
                .attempts
                .get(&(item.clone(), a))?
                .iter()
                .rev()
                .find(mine)?,
            Which::Claim(at) => {
                let key = self.claims.get(&at).filter(|(i, _)| i == item)?;
                self.attempts.get(key)?.iter().find(|c| c.offset == at)?
            }
        };
        let ended = claim.ended.as_ref()?;
        let theirs = ended.kind == kind
            && ended.prerequisite.as_ref() == prerequisite
            && ended.actor == Actor::Agent
            && ended.by.as_str() == agent.as_str();
        theirs.then_some(ended.offset)
    }

    /// Whether the claim `agent` holds on `attempt` is not the one `which` names.
    fn other_claim(&self, item: &ItemId, attempt: u32, which: Option<Which>) -> bool {
        match which {
            None => false,
            Some(Which::Attempt(a)) => a != attempt,
            Some(Which::Claim(at)) => self.claimed(item, attempt) != Some(at),
        }
    }
}

/// Whether `record` is a `linked` whose edge `state` does not have.
fn edge_absent(state: &State, record: &WorkRecord) -> bool {
    matches!(record, WorkRecord::Linked { item, to } if !state.edges.contains(&(item.clone(), to.clone())))
}

/// What to do to Felix once the core lock is released.
enum Op {
    Ack(String, AgentName, u64),
    Nack(String, AgentName, GroupRecord),
}

type Slot = Arc<Mutex<Option<Delivery>>>;

/// Ends a hand-back mark if the settle task unwinds before it does, so a panic
/// cannot leave the item unclaimable until the tracker restarts.
struct HandBack<B: Broker>(Option<(Tracker<B>, ItemId)>);

impl<B: Broker> Drop for HandBack<B> {
    fn drop(&mut self) {
        // Drop cannot await the core lock, so the end runs on a task of its own.
        if let Some((me, item)) = self.0.take()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(async move { me.handed_back(&item).await });
        }
    }
}

struct Inner<B> {
    broker: B,
    core: Mutex<Core>,
    /// Taken after `core` when both are held.
    lease: StdMutex<LeaseState>,
    slots: StdMutex<HashMap<AgentName, Slot>>,
    /// One ready-record sync at a time.
    sync: Mutex<()>,
    /// One rebuild of the state at a time.
    reload: Mutex<()>,
    /// One renewal at a time: two renewals by the same version would refuse
    /// one of them, and the loser would fence a tracker that holds the lease.
    renewing: Mutex<()>,
    settings: Settings,
    me: Key,
    holder: String,
    stamp: AtomicU64,
    next_delivery: AtomicU64,
    /// Why a person paused new claims, while they are paused: before an
    /// upgrade, so the work in hand can finish first. Memory only: a restarted
    /// tracker takes claims again.
    claims_paused: StdMutex<Option<String>>,
    /// Counts the hand-backs that have ended. See `Core::handed_back`.
    settles: AtomicU64,
    /// A round of `retry_recovering` is running.
    retrying: AtomicBool,
    /// Request keys whose write is in progress.
    running: StdMutex<HashSet<(request_keys::Caller, Key)>>,
    /// When each agent last called, and when this tracker started, for
    /// telling an agent assignee that went away.
    seen: StdMutex<(Instant, HashMap<String, Instant>)>,
    workers: StdMutex<workers::WorkerTokens>,
    /// Whether `Core::unfinished` holds an accept, so `begin` locks the core
    /// to finish it only when there is one.
    parked: AtomicBool,
    /// Parsed call graphs for symbol search, and each person's searches.
    code: StdMutex<code::CodeCache>,
    /// One change to the list of repos' architecture trees at a time.
    architecture: Mutex<()>,
    /// The trees last read back for an agent's slice, by digest, newest last.
    architecture_trees: StdMutex<Vec<(String, Arc<kbl_core::architecture::Architecture>)>>,
}

pub(crate) struct Tracker<B>(Arc<Inner<B>>);

impl<B> Clone for Tracker<B> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<B: Broker> Tracker<B> {
    /// Takes the writer lease, rebuilds the state from the start of
    /// `work.events`, takes back the deliveries Felix still holds for agents the
    /// log shows holding, and publishes every ready item.
    pub(crate) async fn start(broker: B, settings: Settings) -> anyhow::Result<Self> {
        settings.check_review_tiers().map_err(anyhow::Error::msg)?;
        let tracker = Self(Arc::new(Inner {
            broker,
            core: Mutex::new(Core::default()),
            lease: StdMutex::default(),
            slots: StdMutex::default(),
            sync: Mutex::new(()),
            reload: Mutex::new(()),
            renewing: Mutex::new(()),
            settings,
            me: Key::new("tracker").expect("a valid key"),
            holder: holder_token()?,
            stamp: AtomicU64::new(now_micros()),
            next_delivery: AtomicU64::new(1),
            claims_paused: StdMutex::new(None),
            settles: AtomicU64::new(0),
            retrying: AtomicBool::new(false),
            parked: AtomicBool::new(false),
            running: StdMutex::default(),
            seen: StdMutex::new((Instant::now(), HashMap::new())),
            workers: StdMutex::default(),
            code: StdMutex::default(),
            architecture: Mutex::new(()),
            architecture_trees: StdMutex::default(),
        }));
        // Read once before taking the lease: a build that cannot read the log
        // must not hold the lease and keep a build that can from starting.
        tracker.read_state().await?;
        tracker.acquire_lease().await?;
        let (state, recall, tail, snap) = tracker.read_state().await?;
        {
            let mut core = tracker.0.core.lock().await;
            core.state = state;
            tracker.refresh_workers(&core.state);
            core.recall = recall;
            core.tail = tail;
            core.snap = snap;
        }
        // Like a retake: the lease was granted before the read, so it is
        // confirmed by version before the first write.
        tracker.lease().refusals = 1;
        let holders: Vec<AgentName> = {
            let core = tracker.0.core.lock().await;
            core.state
                .items
                .values()
                .filter(|i| i.closed.is_none())
                .filter_map(|i| i.hold.as_ref())
                .filter_map(|h| AgentName::agent_or_worker(h.by.as_str()).ok())
                .collect()
        };
        for agent in holders {
            tracker.recover(&agent).await;
        }
        tracker
            .seed_empty_log()
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        // A hold whose delivery was not found is gone: free the item.
        tracker.sweep().await;
        tracker.sync_ready().await;
        Ok(tracker)
    }

    /// A log with no records starts at `fresh_format`: no older reader exists
    /// to protect, and the raise is the log's first record. A log with records
    /// keeps its format until a person raises it.
    async fn seed_empty_log(&self) -> Result<(), Error> {
        let to = self.0.settings.fresh_format;
        if to <= FORMAT_V1 {
            return Ok(());
        }
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        // Offsets with no record (a new Raft leader's blank) do not make a log used.
        if core.state.at.is_some() {
            return Ok(());
        }
        // A raise is a person's record; the tracker writes it on the person's behalf.
        self.append(
            &mut core,
            Actor::Person,
            self.0.me.clone(),
            WorkRecord::FormatRaised { to },
        )
        .await?;
        Ok(())
    }

    /// The format the log is at: the highest a record on it may have.
    pub(crate) async fn log_format(&self) -> u32 {
        self.0.core.lock().await.state.format()
    }

    /// Agent pull requests in In review at which new fix claims pause; zero is no limit.
    pub(crate) fn review_limit(&self) -> usize {
        self.0.settings.review_limit
    }

    /// Puts the hold on `item` straight into the log, for a test whose broker
    /// delivers no lane.
    #[cfg(test)]
    pub(crate) async fn hold_for_test(&self, agent: &AgentName, item: &ItemId) {
        let mut core = self.0.core.lock().await;
        let claim = WorkRecord::Claimed {
            item: item.clone(),
            attempt: 1,
            deadline_ms: now_ms() + 600_000,
            direct: false,
            rulings_version: core.state.rulings_version_of(item),
            procedure: None,
        };
        self.append(&mut core, Actor::Agent, agent_key(agent), claim)
            .await
            .unwrap();
    }

    /// Claims the highest-priority ready item for `agent`, waiting up to `wait`.
    #[cfg(test)]
    pub(crate) async fn next(&self, agent: &AgentName, wait: Duration) -> Result<Value, Error> {
        self.next_for(agent, wait, &[]).await
    }

    /// Like `next`, and the agent also takes reviews of the tiers it names.
    #[cfg(test)]
    pub(crate) async fn next_for(
        &self,
        agent: &AgentName,
        wait: Duration,
        reviews: &[String],
    ) -> Result<Value, Error> {
        self.next_filtered(agent, wait, reviews, &Filter::default())
            .await
    }

    /// Like `next_for`, and only work that matches `filter` is taken.
    pub(crate) async fn next_filtered(
        &self,
        agent: &AgentName,
        wait: Duration,
        reviews: &[String],
        filter: &Filter,
    ) -> Result<Value, Error> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "tracker.claim",
            team = %self.0.settings.team,
            outcome = tracing::field::Empty,
        );
        let out = self
            .claim_loop(agent, wait, reviews, filter)
            .instrument(span.clone())
            .await;
        let outcome = match &out {
            Ok(v) if v["claimed"] == true && v["resumed"] == true => "resumed",
            Ok(v) if v["claimed"] == true => "claimed",
            Ok(_) => "empty",
            Err(_) => "error",
        };
        span.record("outcome", outcome);
        let team = self.0.settings.team.clone();
        metrics::counter!("kbl_tracker_claims_total", "team" => team.clone(), "outcome" => outcome)
            .increment(1);
        metrics::histogram!("kbl_tracker_claim_seconds", "team" => team, "outcome" => outcome)
            .record(started.elapsed().as_secs_f64());
        out.map(|mut v| {
            v["questions"] = ASK_IN_KBL.into();
            v
        })
    }

    async fn claim_loop(
        &self,
        agent: &AgentName,
        wait: Duration,
        reviews: &[String],
        filter: &Filter,
    ) -> Result<Value, Error> {
        let lanes = self.review_lanes(reviews)?;
        self.begin().await?;
        // A bound worker's project holds on every path below: a resumed or
        // recovered hold was claimed under it, and assigned and fresh claims take it.
        let filter = &self.bind(agent, filter).await?;
        // A filter is served by claiming from the state, which only a log at
        // format 15 can carry across a restart. Polling the lane and passing
        // over non-matching items would spend ready records, so it is refused.
        if !filter.is_empty() && self.0.core.lock().await.state.format() < FORMAT_V15 {
            return Err(Error::Refused {
                why: "needs_format_15".into(),
            });
        }
        self.remember_asked(agent, filter, &lanes).await;
        let deadline = Instant::now() + wait.min(MAX_WAIT);
        let mut moved = 0;
        loop {
            self.begin().await?;
            let slot = self.slot(agent);
            {
                let mut delivery = slot.lock().await;
                self.reconcile(agent, &mut delivery).await;
                self.resume_recover(agent, &mut delivery).await?;
                if let Some(d) = delivery.as_ref() {
                    if let Some(reply) = self.resumed(agent, d, &mut moved).await? {
                        return Ok(reply);
                    }
                    // The log moved past the state: rebuild, which drops a hold that ended.
                    continue;
                }
                let held = self.0.core.lock().await.state.held_by(agent.as_str());
                if let Some((item, _)) = held {
                    // The log says this agent holds an item, but the tracker has no
                    // delivery for it. The sweep frees the item; it is not handed
                    // back as a live claim.
                    return Ok(json!({
                        "claimed": false,
                        "note": format!("you have no current claim on {item}; it is being released"),
                        "loop": LOOP_RETRY,
                    }));
                }
                // Paused, an agent keeps what it holds (above) and takes nothing new.
                if let Some(why) = self.claims_paused() {
                    return Ok(json!({
                        "claimed": false,
                        "paused": why,
                        "note": "a person paused new claims; call again later",
                        "loop": LOOP_WHEN_EMPTY,
                    }));
                }
                self.sync_ready().await;
                if let Some(d) = self.try_assigned(agent, filter).await? {
                    let reply = claimed(&*self.0.core.lock().await, &d, false);
                    let item = d.item.clone();
                    *delivery = Some(d);
                    drop(delivery);
                    return Ok(self.with_parts(reply, &item).await);
                }
                if let Some(d) = self.try_claim(agent, &lanes, filter).await? {
                    let mut core = self.0.core.lock().await;
                    Self::served(&mut core, &d.item);
                    let reply = claimed(&core, &d, false);
                    drop(core);
                    let item = d.item.clone();
                    *delivery = Some(d);
                    drop(delivery);
                    return Ok(self.with_parts(reply, &item).await);
                }
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let mut reply = json!({ "claimed": false, "loop": LOOP_WHEN_EMPTY });
                let stopped = self.stopped_lines().await;
                if !stopped.is_empty() {
                    reply["lines_stopped"] = Value::Array(stopped);
                }
                return Ok(reply);
            }
            tokio::time::sleep(left.min(POLL_EVERY)).await;
        }
    }

    /// The repos whose line is stopped and holds back Ready work, with why,
    /// for the answer to an agent that found nothing to claim.
    async fn stopped_lines(&self) -> Vec<Value> {
        let core = self.0.core.lock().await;
        let s = &core.state;
        s.lines
            .iter()
            .filter_map(|l| {
                let stop = l.stop.as_ref()?;
                (s.line_waiting(&l.target) > 0).then(
                    || json!({ "target": l.target, "reason": stop.reason, "cause": stop.cause }),
                )
            })
            .collect()
    }

    /// Why new claims are paused, while they are.
    pub(crate) fn claims_paused(&self) -> Option<String> {
        self.0
            .claims_paused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Pauses new claims with `why`, or takes them again with `None`. Answers
    /// how many items agents hold, so an upgrade can wait for them to finish.
    pub(crate) async fn pause_claims(&self, why: Option<String>) -> Result<Value, Error> {
        if let Some(w) = &why
            && (w.trim().is_empty() || w.len() > 200 || w.chars().any(char::is_control))
        {
            return Err(Error::Invalid(
                "reason is 1 to 200 bytes with no control character".into(),
            ));
        }
        self.begin().await?;
        *self
            .0
            .claims_paused
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = why.clone();
        let core = self.0.core.lock().await;
        let held: Vec<&ItemId> = core
            .state
            .items
            .iter()
            .filter(|(_, it)| it.hold.is_some())
            .map(|(id, _)| id)
            .collect();
        Ok(json!({ "paused": why, "held": held.len(), "held_items": held }))
    }

    /// Keeps the agent's delivery standing for another visibility period.
    #[cfg(test)]
    pub(crate) async fn extend(&self, agent: &AgentName, item: &ItemId) -> Result<Value, Error> {
        self.extend_with(agent, item, None).await
    }

    /// Keeps the agent's delivery standing for another visibility period, with
    /// the usage the holder reports so far. From format 41 a rise is logged
    /// and charged, and once the root's cost budget is spent the extension is
    /// refused as `over_budget` and the claim ends.
    pub(crate) async fn extend_with(
        &self,
        agent: &AgentName,
        item: &ItemId,
        usage: Option<Vec<Usage>>,
    ) -> Result<Value, Error> {
        if usage
            .as_ref()
            .is_some_and(|u| u.len() > kbl_core::work::MAX_USAGE_ENTRIES)
        {
            return Err(Error::Invalid(format!(
                "usage holds at most {} entries, one per model",
                kbl_core::work::MAX_USAGE_ENTRIES
            )));
        }
        self.begin().await?;
        let slot = self.slot(agent);
        let mut delivery = slot.lock().await;
        if self.reconcile(agent, &mut delivery).await.as_ref() == Some(item) {
            return Err(lapsed(item));
        }
        self.resume_recover(agent, &mut delivery).await?;
        let Some(d) = delivery.as_ref().filter(|d| &d.item == item) else {
            let core = self.0.core.lock().await;
            return Err(match core.state.items.get(item) {
                Some(i) if holds(i, agent) => restarted(item),
                _ => lapsed(item),
            });
        };
        let stream = ready_stream(d.tier);
        let mut extended = self.try_extend(&stream, agent, d).await;
        if matches!(extended, Err(ExtendError::Failed(_))) {
            // The connection may have dropped; a live agent keeps its claim on a new one.
            self.0.broker.forget(Some(agent.as_str())).await;
            extended = self.try_extend(&stream, agent, d).await;
        }
        match extended {
            Ok(visible) => {
                // Checked after Felix's extend, so a log read that fails costs
                // the agent a retry, not its delivery.
                if self.hold_at_tip(agent, d).await? == AtTip::Moved {
                    return Err(Error::Unavailable(format!(
                        "{WORK_EVENTS} moved past this tracker's state; call again"
                    )));
                }
                // The hold may have been released while Felix was answering.
                let mut core = self.0.core.lock().await;
                let ours = core.owner.get(item).is_some_and(|o| o.id == d.id);
                let shown = core
                    .state
                    .items
                    .get(item)
                    .and_then(|i| i.hold.as_ref())
                    .is_some_and(|h| h.by.as_str() == agent.as_str() && h.attempt == d.attempt);
                if !(ours && shown) {
                    if ours {
                        core.owner.remove(item);
                    }
                    drop(core);
                    delivery.take();
                    return Err(lapsed(item));
                }
                if let Some(o) = core.owner.get_mut(item) {
                    o.last_extended = Instant::now();
                }
                let mut reply = json!({
                    "item": item,
                    "deadline_ms": now_ms() + visible.as_millis() as u64,
                });
                if core.state.format() >= FORMAT_V41 {
                    let usage = usage.unwrap_or_default();
                    if let Some(why) = self
                        .report_usage(&mut core, item, d.attempt, &usage)
                        .await?
                    {
                        reply["usage_refused"] = why.into();
                    }
                    let root = core.state.items.get(item).map(|i| i.root.clone());
                    if root.is_some_and(|r| core.state.cost_spent(&r)) {
                        let record = WorkRecord::Released {
                            item: item.clone(),
                            attempt: d.attempt,
                            reason: Some(OVER_BUDGET.into()),
                            why: None,
                            cost_micros: 0,
                            usage,
                            floor_micros: self.floor(),
                        };
                        self.append(&mut core, Actor::Tracker, self.0.me.clone(), record)
                            .await?;
                        // The delivery lapses in Felix by itself, as a revoked claim's does.
                        core.owner.remove(item);
                        drop(core);
                        delivery.take();
                        self.sync_ready().await;
                        return Err(Error::Refused {
                            why: OVER_BUDGET.into(),
                        });
                    }
                }
                // The claim stands: a stop takes no held work back.
                if let Some(stop) = core.state.line_holds(item) {
                    reply["line_stopped"] = json!({ "reason": stop.reason, "cause": stop.cause });
                }
                // The set may have moved since the claim. The agent can read
                // it with `work_rulings`, and an ack moves the item's version up.
                rulings_said(&core.state, item, &mut reply, true);
                Ok(reply)
            }
            Err(ExtendError::Stale) => {
                // Felix may have expired our lease early (its clock runs fast) and
                // let another tracker reclaim the delivery for the agent. Answer
                // `lost` only when this tracker still holds the lease; otherwise
                // the agent's retry reaches the tracker that does.
                if !self.confirm_lease().await {
                    return Err(Error::Unavailable(
                        "could not confirm the writer lease after Felix refused the extension"
                            .into(),
                    ));
                }
                // Felix says the delivery is gone, so there is nothing of ours to settle.
                let d = delivery.take().expect("checked above");
                let mut core = self.0.core.lock().await;
                if core.owner.get(item).is_some_and(|o| o.id == d.id) {
                    core.owner.remove(item);
                }
                Err(lapsed(item))
            }
            Err(ExtendError::Failed(e)) => Err(Error::Felix(e)),
        }
    }

    /// Logs `usage_reported` for the claim when `usage` rose over its last
    /// report and that report is a minute old, so a claim extended every 30
    /// seconds logs at most every other time and an idle one never. Usage is
    /// the whole so far, so a report held back is carried by the next one or
    /// by the report that ends the claim. Answers why the fold refused it, if
    /// it did; the extension stands either way.
    async fn report_usage(
        &self,
        core: &mut Core,
        item: &ItemId,
        attempt: u32,
        usage: &[Usage],
    ) -> Result<Option<String>, Error> {
        let (rises, last_ms) = core.state.usage_rises(item, attempt, usage);
        let due = last_ms.is_none_or(|t| now_ms().saturating_sub(t) >= USAGE_REPORT_EVERY_MS);
        if !rises || !due {
            return Ok(None);
        }
        let record = WorkRecord::UsageReported {
            item: item.clone(),
            attempt,
            usage: usage.to_vec(),
        };
        match self
            .append(core, Actor::Tracker, self.0.me.clone(), record)
            .await
        {
            Ok(_) => Ok(None),
            Err(Error::Refused { why }) => Ok(Some(why)),
            Err(e) => Err(e),
        }
    }

    async fn try_extend(
        &self,
        stream: &str,
        agent: &AgentName,
        d: &Delivery,
    ) -> Result<Duration, ExtendError> {
        // A direct claim lives only in the tracker: the sweep times it out.
        let Some(record) = &d.record else {
            return Ok(self.0.settings.visibility);
        };
        tokio::time::timeout(
            FELIX_TIMEOUT,
            self.0
                .broker
                .extend(stream, agent.as_str(), record, self.0.settings.visibility),
        )
        .await
        .unwrap_or_else(|_| {
            Err(ExtendError::Failed(anyhow::anyhow!(
                "Felix did not answer in time"
            )))
        })
    }

    /// Writes `done`, then acks the delivery. `usage` is what the agent
    /// reports; the fold prices it and charges at least the cost floor.
    #[cfg(test)]
    pub(crate) async fn complete(
        &self,
        agent: &AgentName,
        item: &ItemId,
        which: Option<Which>,
        usage: Vec<Usage>,
    ) -> Result<Value, Error> {
        self.complete_on_runs(agent, item, which, usage, Vec::new())
            .await
    }

    /// [`Self::complete`], with workflow runs the item waits on before it
    /// moves on.
    pub(crate) async fn complete_on_runs(
        &self,
        agent: &AgentName,
        item: &ItemId,
        which: Option<Which>,
        usage: Vec<Usage>,
        runs: Vec<RunWanted>,
    ) -> Result<Value, Error> {
        self.finish(
            agent,
            item,
            which,
            "done",
            false,
            |attempt| WorkRecord::Done {
                item: item.clone(),
                attempt,
                cost_micros: 0,
                usage,
                floor_micros: self.floor(),
                runs,
            },
            json!({ "item": item, "status": "done" }),
        )
        .await
    }

    /// Why `agent` may not complete `item` yet, if it may not: a `fix` held by
    /// a worker bound to a project completes only with a pull request in that
    /// project on the item or one of its ancestors, since a fix a review asked
    /// for pushes to the reviewed request. Triage, augment and the rest need
    /// none. No change needed is a person's call: the worker asks, and a person
    /// closes the item with the reason. The first refusal of an attempt is
    /// logged.
    async fn missing_evidence(
        &self,
        core: &mut Core,
        agent: &AgentName,
        item: &ItemId,
        attempt: u32,
    ) -> Option<String> {
        let project = core
            .state
            .workers
            .get(&agent_key(agent))
            .and_then(|w| w.project.clone())?;
        if core.state.items.get(item)?.work != WorkKind::Fix {
            return None;
        }
        let linked = core
            .state
            .ancestry(item)
            .iter()
            .filter_map(|id| core.state.items.get(id)?.pr.as_deref())
            .any(|pr| tools::pr_in(pr, &project));
        if linked {
            return None;
        }
        if core.completion_refused.insert((item.clone(), attempt)) {
            let refusal = WorkRecord::Refused {
                item: Some(item.clone()),
                op: "complete".into(),
                reason: RefusalReason::Invalid,
            };
            let _ = self
                .append(core, Actor::Tracker, self.0.me.clone(), refusal)
                .await;
        }
        Some(format!(
            "no_evidence: a fix completes with its pull request recorded; name it with work_progress pr (owner/name#number in {}). If no change is needed, ask with work_ask so a person can close the item with the reason",
            project.repo
        ))
    }

    /// Writes `released`, then hands the delivery back so another agent can take it.
    pub(crate) async fn release(
        &self,
        agent: &AgentName,
        item: &ItemId,
        which: Option<Which>,
        reason: Option<String>,
        why: Option<ReleaseWhy>,
        usage: Vec<Usage>,
    ) -> Result<Value, Error> {
        // Only a wait may be written after the claim lapsed: it is a note, not a failure.
        let late = why.is_some_and(ReleaseWhy::waits);
        self.finish(
            agent,
            item,
            which,
            "released",
            late,
            |attempt| WorkRecord::Released {
                item: item.clone(),
                attempt,
                reason,
                why,
                cost_micros: 0,
                usage,
                floor_micros: self.floor(),
            },
            json!({ "item": item, "status": "released" }),
        )
        .await
    }

    /// Writes `gave_up`. The item may be retried once, like a release.
    pub(crate) async fn give_up(
        &self,
        agent: &AgentName,
        item: &ItemId,
        which: Option<Which>,
        reason: String,
        usage: Vec<Usage>,
    ) -> Result<Value, Error> {
        self.finish(
            agent,
            item,
            which,
            "gave_up",
            false,
            |attempt| WorkRecord::GaveUp {
                item: item.clone(),
                attempt,
                reason,
                cost_micros: 0,
                usage,
                floor_micros: self.floor(),
            },
            json!({ "item": item, "status": "gave_up" }),
        )
        .await
    }

    /// The least a report is charged. It goes on the record, so every reader
    /// folds the same charge whatever the tracker is configured with later.
    pub(crate) fn floor(&self) -> u64 {
        self.0.settings.cost_floor_micros
    }

    /// Appends a record on behalf of a person, if the fold accepts it.
    pub(crate) async fn person_record(
        &self,
        person: Key,
        record: WorkRecord,
    ) -> Result<Value, Error> {
        tools::check_sizes(&record)?;
        self.begin().await?;
        let kind = record.kind();
        let (offset, waiting) = {
            let mut core = self.0.core.lock().await;
            // Counted before the restart, which leaves nothing waiting.
            let waiting = match &record {
                WorkRecord::LineRestarted { target, .. } => Some(core.state.line_waiting(target)),
                _ => None,
            };
            let offset = self
                .append(&mut core, Actor::Person, person, record)
                .await?;
            (offset, waiting)
        };
        self.sync_ready().await;
        let mut reply = json!({ "kind": kind, "offset": offset });
        if let Some(n) = waiting {
            reply["waiting"] = n.into();
        }
        Ok(reply)
    }

    /// `person_record` for a `price_set` that replaces the price a person read:
    /// refused as `price_changed` when another price is in effect by now.
    pub(crate) async fn person_price(
        &self,
        person: Key,
        record: WorkRecord,
        expected: ExpectedPrice,
    ) -> Result<Value, Error> {
        tools::check_sizes(&record)?;
        self.begin().await?;
        let kind = record.kind();
        let offset = {
            let mut core = self.0.core.lock().await;
            self.append_expecting(&mut core, Actor::Person, person, record, Some(expected))
                .await?
        };
        self.sync_ready().await;
        Ok(json!({ "kind": kind, "offset": offset }))
    }

    /// Frees every hold whose delivery is gone, or that has not been extended
    /// for a visibility period, so the item is Ready without waiting for
    /// another agent to poll.
    pub(crate) async fn sweep(&self) {
        if self.begin().await.is_err() {
            return;
        }
        self.retry_recovering();
        let visibility = self.0.settings.visibility;
        // The lock is taken per hold, so one slow append does not keep it for the rest.
        let lapsed: Vec<ItemId> = {
            let core = self.0.core.lock().await;
            let now = Instant::now();
            core.state
                .items
                .values()
                .filter(|i| i.closed.is_none() && i.hold.is_some())
                .filter(|i| expired(&core, &i.id, now, visibility))
                .map(|i| i.id.clone())
                .collect()
        };
        for item in lapsed {
            let mut core = self.0.core.lock().await;
            // Checked again: the agent may have extended or finished meanwhile.
            let Some(attempt) = core
                .state
                .items
                .get(&item)
                .and_then(|i| i.hold.as_ref())
                .map(|h| h.attempt)
            else {
                continue;
            };
            if !expired(&core, &item, Instant::now(), visibility) {
                continue;
            }
            let released = WorkRecord::Released {
                item: item.clone(),
                attempt,
                reason: Some("lapsed".into()),
                why: None,
                // Letting a claim lapse must not be a way to work for free.
                cost_micros: 0,
                usage: Vec::new(),
                floor_micros: self.floor(),
            };
            if self
                .append(&mut core, Actor::Tracker, self.0.me.clone(), released)
                .await
                .is_ok()
            {
                // The delivery, if any, lapses in Felix by itself; no one settles it now.
                core.owner.remove(&item);
            }
        }
        self.release_stopped_holds().await;
        self.drop_away_assignees().await;
        self.admit_by_policy().await;
        self.sync_ready().await;
    }

    /// Accepts each root whose triage is finished and that a policy rule
    /// matches, as the tracker, naming the rule. Safe to repeat: the fold
    /// refuses a second acceptance, so a crash between a triage's `done` and
    /// its acceptance is finished by the next sweep. Never rejects, closes or
    /// lowers anything, and leaves an item a person touched alone.
    pub(crate) async fn admit_by_policy(&self) {
        let policy = &self.0.settings.triage_policy;
        if policy.is_empty() {
            return;
        }
        let due: Vec<ItemId> = {
            let core = self.0.core.lock().await;
            // A log below the format refuses the record.
            if core.state.format() < kbl_core::work::FORMAT_V25 {
                return;
            }
            core.state
                .items
                .values()
                .filter(|i| i.parent.is_none() && !i.accepted && i.closed.is_none())
                .filter(|i| core.state.policy_blocker(&i.id).is_ok())
                .filter(|i| policy.matching(i).is_some())
                .map(|i| i.id.clone())
                .collect()
        };
        for item in due {
            let mut core = self.0.core.lock().await;
            // Checked again under the lock: a person may have acted since.
            if core.state.policy_blocker(&item).is_err() {
                continue;
            }
            let Some(rule) = core
                .state
                .items
                .get(&item)
                .and_then(|i| policy.matching(i))
                .map(str::to_owned)
            else {
                continue;
            };
            let accepted = WorkRecord::Accepted {
                item: item.clone(),
                tier: None,
                triage_skipped: None,
                admitted_by: Some(rule),
            };
            // A failed write is retried by the next sweep.
            let _ = self
                .append(&mut core, Actor::Tracker, self.0.me.clone(), accepted)
                .await;
        }
    }

    /// The items `agent` holds, by the log.
    pub(crate) async fn holds_of(&self, agent: &AgentName) -> Vec<ItemId> {
        let core = self.0.core.lock().await;
        core.state
            .items
            .values()
            .filter(|i| i.closed.is_none() && holds(i, agent))
            .map(|i| i.id.clone())
            .collect()
    }

    /// Releases every hold of a revoked agent, as the sweep releases a lapsed
    /// claim, and refuses its claims from now on. Answers the items released.
    pub(crate) async fn revoke(&self, agent: &AgentName) -> Result<Vec<ItemId>, Error> {
        self.0.core.lock().await.revoked.insert(agent.clone());
        self.begin().await?;
        let mut released = Vec::new();
        let mut core = self.0.core.lock().await;
        let held: Vec<(ItemId, u32)> = core
            .state
            .items
            .values()
            .filter(|i| i.closed.is_none() && holds(i, agent))
            .filter_map(|i| Some((i.id.clone(), i.hold.as_ref()?.attempt)))
            .collect();
        for (item, attempt) in held {
            let record = WorkRecord::Released {
                item: item.clone(),
                attempt,
                reason: Some("revoked".into()),
                why: None,
                cost_micros: 0,
                usage: Vec::new(),
                floor_micros: self.floor(),
            };
            self.append(&mut core, Actor::Tracker, self.0.me.clone(), record)
                .await?;
            // The delivery lapses in Felix by itself, as a lapsed claim's does.
            core.owner.remove(&item);
            released.push(item);
        }
        drop(core);
        let sup = Key::new(agent.as_str()).expect("an agent name is a key");
        released.extend(self.stop_workers(|w| w.supervisor == sup).await?);
        self.sync_ready().await;
        Ok(released)
    }

    /// Renews the writer lease, sweeps, and closes idle agent connections, until
    /// the lease is lost for good.
    pub(crate) async fn maintain(&self) {
        // Renewal runs beside the sweep, not after it: a sweep's Felix calls can
        // take the full Felix timeout each, which would let the lease lapse.
        tokio::select! {
            () = self.keep_lease() => {}
            () = self.keep_swept() => {}
        }
    }

    /// Renews the lease every third of its time to live. Returns once another
    /// tracker has held it for [`FENCE_GRACE`].
    async fn keep_lease(&self) {
        let mut every = tokio::time::interval(self.0.settings.lease_ttl / 3);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut fenced_since: Option<Instant> = None;
        loop {
            // The first tick is at once: the teams start one after another, so
            // serving can begin late in this team's lease or after it ran out.
            every.tick().await;
            self.renew_lease().await;
            if self.lease().fenced {
                let since = *fenced_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= FENCE_GRACE {
                    eprintln!("kbl-tracker: another tracker holds the writer lease; exiting");
                    return;
                }
            } else {
                fenced_since = None;
            }
        }
    }

    async fn keep_swept(&self) {
        loop {
            self.sweep().await;
            self.sample_fold().await;
            self.0.broker.close_idle(MEMBER_IDLE).await;
            tokio::time::sleep(self.0.settings.lease_ttl / 3).await;
        }
    }

    /// Sets the count of features per light for the team, from one pass over
    /// the items. Every light is set, so one with none reads zero, not stale.
    async fn sample_features(&self, team: &str) {
        let mut counts = [0usize; 5];
        {
            let core = self.0.core.lock().await;
            for l in core.state.feature_lights().values() {
                counts[match l.light {
                    Light::Green => 0,
                    Light::Amber => 1,
                    Light::Red => 2,
                    Light::Gray => 3,
                    Light::Closed => 4,
                }] += 1;
            }
        }
        let names = ["green", "amber", "red", "gray", "closed"];
        for (n, c) in names.into_iter().zip(counts) {
            metrics::gauge!("kbl_tracker_features", "team" => team.to_string(), "light" => n)
                .set(c as f64);
        }
    }

    /// Sets the fold gauges: the offset the fold has reached, the stream's
    /// committed tip, and the records between them. The tip is read from
    /// Felix, so a record another writer appended shows as lag until a rebuild.
    async fn sample_fold(&self) {
        let (applied, tail) = {
            let core = self.0.core.lock().await;
            (core.state.at, core.tail)
        };
        let team = self.0.settings.team.clone();
        // From the local fold, so a failed tip read below leaves it current.
        self.sample_features(&team).await;
        self.sample_docs(&team).await;
        match self
            .io(None, self.0.broker.read_to_tip(WORK_EVENTS, tail))
            .await
        {
            Ok((unfolded, tip)) => {
                if let Some(at) = applied {
                    metrics::gauge!("kbl_tracker_fold_applied_offset", "team" => team.clone())
                        .set(at as f64);
                }
                metrics::gauge!("kbl_tracker_stream_tip_offset", "team" => team.clone())
                    .set(tip as f64);
                metrics::gauge!("kbl_tracker_fold_lag_records", "team" => team)
                    .set(unfolded.len() as f64);
            }
            Err(_) => {
                metrics::counter!("kbl_tracker_tip_read_failures_total", "team" => team)
                    .increment(1);
            }
        }
    }

    // ---- the writer lease ----

    async fn acquire_lease(&self) -> anyhow::Result<()> {
        let deadline = Instant::now() + self.0.settings.lease_wait;
        loop {
            let started = Instant::now();
            let put = self
                .lease_io(self.0.broker.lease_put(
                    self.0.holder.as_bytes().to_vec(),
                    self.0.settings.lease_ttl,
                    None,
                ))
                .await;
            let held = match put {
                Ok(Some(version)) => Some((version, started + self.0.settings.lease_ttl)),
                // The put may have landed with its reply lost. When it is ours we
                // do not know when it was granted, so our view has run out and
                // the first renewal goes by version.
                put => match self.our_lease().await {
                    Some(version) => Some((version, Instant::now())),
                    None => {
                        put?;
                        None
                    }
                },
            };
            if let Some((version, valid_until)) = held {
                self.lease().held = Some(LeaseHeld {
                    version,
                    valid_until,
                });
                return Ok(());
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "another tracker holds the writer lease"
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    pub(crate) async fn renew_lease(&self) {
        let seen = self.lease_until();
        let _one_at_a_time = self.0.renewing.lock().await;
        // A renewal that finished while this one waited already did the work.
        if self.lease_until() != seen {
            return;
        }
        let Some((version, valid_until, refusals)) = ({
            let lease = self.lease();
            lease
                .held
                .as_ref()
                .map(|l| (l.version, l.valid_until, lease.answerable()))
        }) else {
            return;
        };
        // Felix compares a version against the live entry. Our view of the lease
        // starts before the request, so Felix's entry outlives it by up to a
        // request's latency: renew by version first, even past our expiry, and
        // take the lease again with Absent only once Felix's entry is gone.
        let mut retaken = false;
        let started = Instant::now();
        let holder = self.0.holder.as_bytes().to_vec();
        let ttl = self.0.settings.lease_ttl;
        let mut put = self
            .lease_io(self.0.broker.lease_put(holder.clone(), ttl, Some(version)))
            .await;
        // A put of ours that landed with its reply lost left the entry at a
        // version we never heard of: adopt it and renew by it.
        let mut adopted = None;
        // A refusal we cannot check against the entry proves nothing: Felix may
        // be slow, and the entry our own late put left there.
        let mut unread = false;
        if !matches!(put, Ok(Some(_))) {
            let read = self.lease_read().await;
            unread = read.is_err();
            if let Some(ours) = read.ok().flatten().filter(|&v| v != version) {
                adopted = Some(ours);
            // Judged after the refusal: the put can land after our view ran out.
            // Absent cannot take a live entry, so trying it early is safe.
            } else if matches!(put, Ok(None)) && valid_until <= Instant::now() {
                retaken = true;
                put = self
                    .lease_io(self.0.broker.lease_put(holder.clone(), ttl, None))
                    .await;
                if !matches!(put, Ok(Some(_))) {
                    adopted = self.our_lease().await;
                }
            }
        }
        if let Some(ours) = adopted {
            // With our view run out the entry may come from an Absent put that
            // landed after another tracker held the lease: a retake.
            retaken |= valid_until <= Instant::now();
            put = self
                .lease_io(self.0.broker.lease_put(holder.clone(), ttl, Some(ours)))
                .await;
            // The entry we read can run out before this put lands. With our view
            // run out nobody may hold it now, so take it with Absent.
            if matches!(put, Ok(None)) && valid_until <= Instant::now() {
                retaken = true;
                put = self
                    .lease_io(self.0.broker.lease_put(holder, ttl, None))
                    .await;
            }
        }
        let mut lease = self.lease();
        match put {
            Ok(Some(version)) => {
                lease.held = Some(LeaseHeld {
                    version,
                    valid_until: started + ttl,
                });
                lease.fenced = false;
                lease.confirmed = lease.confirmed.max(refusals);
                // Another tracker may have held it and written meanwhile. Counted
                // as a refusal: the grant came before the rebuild reads, so a
                // renewal by version must confirm the lease after it.
                if retaken {
                    lease.stale = true;
                    lease.retaken = true;
                    lease.retakes += 1;
                    lease.refusals += 1;
                }
            }
            Ok(None) if unread && !retaken => {
                eprintln!(
                    "kbl-tracker: the writer lease renewal was refused and the entry could not be read"
                );
            }
            // Someone else holds it now.
            Ok(None) => {
                lease.held = None;
                lease.fenced = true;
            }
            // A blip: the lease stands until its own expiry passes.
            Err(e) => {
                eprintln!("kbl-tracker: could not renew the writer lease: {e:#}");
                if let Some(ours) = adopted
                    && lease.held.is_some()
                {
                    // Our view still bounds the entry: whatever landed was sent
                    // after it began.
                    lease.held = Some(LeaseHeld {
                        version: ours,
                        valid_until,
                    });
                    if retaken {
                        lease.stale = true;
                        lease.retaken = true;
                        lease.retakes += 1;
                        lease.refusals += 1;
                    }
                }
            }
        }
    }

    /// Whether a lease put sent after this call began says this tracker holds
    /// the lease, and holds it without a lapse another tracker could have used.
    async fn confirm_lease(&self) -> bool {
        let asked = Instant::now();
        let ttl = self.0.settings.lease_ttl;
        // Counted, not just flagged: another call's rebuild clears `retaken`.
        let retakes = self.lease().retakes;
        // A renewal already in flight was sent too early to count, so a second
        // one may be needed. One sent after `asked` by another caller counts.
        for _ in 0..2 {
            self.renew_lease().await;
            let lease = self.lease();
            if lease.fenced || lease.retaken || lease.retakes != retakes {
                return false;
            }
            if lease
                .held
                .as_ref()
                .is_some_and(|l| l.valid_until >= asked + ttl)
            {
                return true;
            }
        }
        false
    }

    /// The version of the lease entry when it holds this tracker's name. A
    /// failed read is no answer.
    async fn our_lease(&self) -> Option<u64> {
        self.lease_read().await.ok().flatten()
    }

    /// Like `our_lease`, but a failed read is an error rather than no answer.
    async fn lease_read(&self) -> anyhow::Result<Option<u64>> {
        Ok(match self.lease_io(self.0.broker.lease_get()).await? {
            Some((holder, version)) if holder == self.0.holder.as_bytes() => Some(version),
            _ => None,
        })
    }

    // ---- claims ----

    /// The lanes of the reviewer tiers an agent asks for. Reviews are claimed
    /// only by naming their tier.
    /// Whether `tier` is one of the reviewer tiers configured here, so a
    /// review for it has a lane an agent can claim from.
    pub(crate) fn is_review_tier(&self, tier: &str) -> bool {
        self.0.settings.review_tiers.iter().any(|t| t == tier)
    }

    /// The final review's tier: the last reviewer tier configured here.
    pub(crate) fn final_review_tier(&self) -> Option<String> {
        self.0.settings.review_tiers.last().cloned()
    }

    fn review_lanes(&self, reviews: &[String]) -> Result<Vec<u8>, Error> {
        if reviews.len() > usize::from(REVIEW_LANES) {
            return Err(Error::Invalid(format!(
                "at most {REVIEW_LANES} reviewer tiers"
            )));
        }
        let mut lanes = Vec::new();
        for name in reviews {
            let i = self
                .0
                .settings
                .review_tiers
                .iter()
                .position(|t| t == name)
                .ok_or_else(|| {
                    Error::Invalid(format!(
                        "{name:?} is not a reviewer tier here: use one of {}",
                        self.0.settings.review_tiers.join(", ")
                    ))
                })?;
            let lane = TIERS + u8::try_from(i).unwrap_or(0);
            if !lanes.contains(&lane) {
                lanes.push(lane);
            }
        }
        Ok(lanes)
    }

    /// Polls the priority tiers in order, then the reviewer lanes the agent
    /// named, and returns the first delivery that turns into a claim.
    async fn try_claim(
        &self,
        agent: &AgentName,
        review: &[u8],
        filter: &Filter,
    ) -> Result<Option<Delivery>, Error> {
        let (pool, direct_ok, skips) = {
            let core = self.0.core.lock().await;
            (
                self.candidates(&core, agent, review, filter),
                core.state.format() >= FORMAT_V15,
                filter.skips_for_needs(&core),
            )
        };
        for tier in (0..TIERS).chain(review.iter().copied()) {
            // With a filter, or several roots ready in the lane, the lane's own
            // order is not the one to hand out. The claim is made from the state
            // and no record in the lane is polled, so none is spent on an item
            // that was passed over.
            // Below format 15 a direct claim on an unassigned item is not
            // restart-safe, so the lane's own order is used.
            // Work this caller lacks a capability for is passed over without polling
            // its record, so a lane that holds some is claimed from the state too.
            if direct_ok && (!filter.is_empty() || skips || Self::several_roots(&pool, tier)) {
                let ordered = {
                    let core = self.0.core.lock().await;
                    let lane: Vec<_> = pool.iter().filter(|c| c.lane == tier).cloned().collect();
                    self.ordered(&core, lane)
                };
                for c in ordered {
                    if let Some(d) = self.try_selected(agent, &c.item, filter, tier).await? {
                        return Ok(Some(d));
                    }
                }
                continue;
            }
            let stream = ready_stream(tier);
            // Nothing in this lane is for this agent: leave the records alone.
            if tier >= TIERS
                && (self.lane_is_all_own(agent, tier).await
                    || self.lane_is_emptied(agent, tier).await)
            {
                continue;
            }
            let mut passed = false;
            // Taken before the polls: an item published after the last empty poll
            // must not look like part of what the agent saw.
            let before = if tier >= TIERS {
                Some(self.lane_snapshot(agent, tier).await)
            } else {
                None
            };
            // A review of the agent's own work is for another reviewer. It is acked and
            // published again, not nacked: Felix counts every handout as an attempt and
            // dead-letters a record at its bound, so a nacking author would eat the review.
            let mut looked = 0;
            loop {
                // Stale and passed-over records are acked one by one; a lane full of
                // them must not hold the caller.
                looked += 1;
                if looked > MAX_LOOKED_AT {
                    break;
                }
                let polled_at = self.0.settles.load(Ordering::SeqCst);
                let polled = self
                    .io(
                        Some(agent.as_str()),
                        self.0
                            .broker
                            .poll(&stream, agent.as_str(), self.0.settings.visibility),
                    )
                    .await
                    .map_err(Error::Felix)?;
                let Some(record) = polled else {
                    if let (true, Some((at, others))) = (passed, before) {
                        self.mark_emptied(agent, tier, at, others).await;
                    }
                    break;
                };
                if tier >= TIERS && self.is_own_work(agent, &record).await {
                    passed = true;
                    // On its own task: a caller that gives up waiting (work_next's time
                    // is up) must not leave the record leased to this agent.
                    let me = self.clone();
                    let (agent, stream) = (agent.clone(), stream.clone());
                    tokio::spawn(async move { me.pass_over(&agent, &stream, record).await })
                        .await
                        .ok();
                    continue;
                }
                let mut ops = Vec::new();
                let taken = {
                    let mut core = self.0.core.lock().await;
                    self.claim_from(&mut core, agent, tier, record, polled_at, filter, &mut ops)
                        .await
                };
                self.run(ops).await.ok();
                if let Some(d) = taken? {
                    return Ok(Some(d));
                }
            }
        }
        Ok(None)
    }

    /// Claims a Ready item assigned to `agent`, lowest lane first, straight
    /// from the state. These items are never published, so no other agent is
    /// handed them and Felix counts no handout. The fold refuses a claim by
    /// anyone else, and the claim's write is conditional on the tail, so this
    /// cannot make a second holder.
    async fn try_assigned(
        &self,
        agent: &AgentName,
        filter: &Filter,
    ) -> Result<Option<Delivery>, Error> {
        let mut core = self.0.core.lock().await;
        if core.revoked.contains(agent) {
            return Err(Error::Refused {
                why: "agent_revoked".into(),
            });
        }
        let key = agent_key(agent);
        let now = now_ms();
        let mut mine: Vec<(u8, ItemId)> = core
            .state
            .items
            .iter()
            .filter(|(_, it)| it.assignee == Some(Assignee::Agent(key.clone())))
            .filter(|(id, _)| core.state.stage(id) == Some(Stage::Ready))
            .filter(|(id, _)| !core.state.blocked_at(id, now))
            .filter(|(id, _)| core.refused.get(*id) != Some(&core.state.at))
            .filter(|(id, _)| !self.review_full(&core.state, id))
            .filter(|(id, _)| core.state.line_holds(id).is_none())
            .filter(|(_, it)| filter.matches(&core, it))
            .map(|(id, it)| (self.0.settings.lane(it).unwrap_or(DEFAULT_TIER), id.clone()))
            .collect();
        mine.sort();
        let Some((tier, item)) = mine.into_iter().next() else {
            return Ok(None);
        };
        self.direct_claim(&mut core, agent, tier, item, filter)
            .await
    }

    /// Claims `item` for `agent` from the state, if it is still Ready, no agent
    /// is assigned it and the agent is not revoked. The lane is picked again
    /// under the lock, so a state that moved since the candidates were read
    /// cannot hand out an item that is no longer there.
    async fn try_selected(
        &self,
        agent: &AgentName,
        item: &ItemId,
        filter: &Filter,
        lane: u8,
    ) -> Result<Option<Delivery>, Error> {
        let mut core = self.0.core.lock().await;
        if core.revoked.contains(agent) {
            return Err(Error::Refused {
                why: "agent_revoked".into(),
            });
        }
        let Some(it) = core.state.items.get(item) else {
            return Ok(None);
        };
        // An edit may have moved the item to another lane, which the caller may
        // not have asked for, or out of the filter, since the candidates were read.
        let Some(tier) = self.0.settings.lane(it).filter(|t| *t == lane) else {
            return Ok(None);
        };
        if core.state.stage(item) != Some(Stage::Ready)
            || !filter.matches(&core, it)
            || matches!(it.assignee, Some(Assignee::Agent(_)))
            || core.refused.get(item) == Some(&core.state.at)
            || self.review_full(&core.state, item)
            || core.state.line_holds(item).is_some()
            || (tier >= TIERS && core.state.worked_on(&it.root, &agent_key(agent)))
            || core.state.contender_kept_from(item, &agent_key(agent))
        {
            return Ok(None);
        }
        self.direct_claim(&mut core, agent, tier, item.clone(), filter)
            .await
    }

    /// Writes the claim of a Ready `item` straight from the state, with no
    /// delivery in Felix to settle. The fold refuses a claim by anyone else, and
    /// the claim's write is conditional on the tail, so this cannot make a second
    /// holder. The item's ready record, if one stands, is acked as stale when it
    /// is next polled.
    async fn direct_claim(
        &self,
        core: &mut Core,
        agent: &AgentName,
        tier: u8,
        item: ItemId,
        filter: &Filter,
    ) -> Result<Option<Delivery>, Error> {
        // The one place every claim from the state passes, so a blocked item
        // is skipped here whoever asked, with no record written or spent.
        if core.state.blocked_at(&item, now_ms()) {
            return Ok(None);
        }
        let key = agent_key(agent);
        let attempt = core.state.items[&item].next_attempt();
        let claim = WorkRecord::Claimed {
            item: item.clone(),
            attempt,
            deadline_ms: now_ms() + self.0.settings.visibility.as_millis() as u64,
            // Below 15 the fold refuses the flag; the assignee rule covers it.
            direct: core.state.format() >= FORMAT_V15,
            rulings_version: core.state.rulings_version_of(&item),
            procedure: filter.procedure_for(core, &item),
        };
        match self.append(core, Actor::Agent, key, claim).await {
            Ok(_) => {
                core.published.remove(&item);
                core.live.remove(&item);
                let id = self.0.next_delivery.fetch_add(1, Ordering::Relaxed);
                core.owner.insert(
                    item.clone(),
                    Owner {
                        agent: agent.clone(),
                        id,
                        last_extended: Instant::now(),
                        direct: true,
                    },
                );
                Ok(Some(Delivery {
                    id,
                    item,
                    attempt,
                    tier,
                    record: None,
                }))
            }
            Err(Error::Refused { why }) => {
                // Looked at again only once the log moves, like a refused ready record.
                eprintln!("kbl-tracker: {item} not claimable ({why}); skipped");
                let at = core.state.at;
                // A block that ends by time moves no log, so it must not be held back.
                if why != "blocked" {
                    core.refused.insert(item.clone(), at);
                }
                if why == "over_budget" {
                    self.log_over_budget(core, &item).await;
                }
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// After a restart, stands behind a hold that was a direct claim without
    /// looking in Felix, whoever the item is assigned to now: no ready record
    /// stands behind it, and polling for one would cost other records a
    /// handout. The hold runs one visibility from here, past any deadline the
    /// last tracker gave, unless the agent extends it.
    async fn adopt_direct(
        &self,
        agent: &AgentName,
        item: &ItemId,
        attempt: u32,
        delivery: &mut Option<Delivery>,
    ) -> bool {
        let mut core = self.0.core.lock().await;
        // The hold may have lapsed since `recover` read it.
        if core.state.held_by(agent.as_str()) != Some((item.clone(), attempt))
            || !core.recall.direct(item, attempt, agent.as_str())
        {
            return false;
        }
        let tier = core
            .state
            .items
            .get(item)
            .and_then(|i| self.0.settings.lane(i))
            .unwrap_or(DEFAULT_TIER);
        let id = self.0.next_delivery.fetch_add(1, Ordering::Relaxed);
        core.recovering.remove(agent.as_str());
        core.owner.insert(
            item.clone(),
            Owner {
                agent: agent.clone(),
                id,
                last_extended: Instant::now(),
                direct: true,
            },
        );
        *delivery = Some(Delivery {
            id,
            item: item.clone(),
            attempt,
            tier,
            record: None,
        });
        true
    }

    /// Drops the agent assignee of each Ready item whose agent was revoked or
    /// has made no call for `assignee_away`, so the item goes to the team.
    /// Written to the log, so every reader sees why the item moved.
    async fn drop_away_assignees(&self) {
        let away = self.0.settings.assignee_away;
        // Read at each check: an agent that calls during a long loop keeps its item.
        let gone = |core: &Core, a: &Key| {
            let revoked = core.revoked.iter().any(|r| r.as_str() == a.as_str());
            let last = {
                let seen = self.0.seen.lock().expect("seen lock");
                seen.1.get(a.as_str()).copied().unwrap_or(seen.0)
            };
            revoked || last.elapsed() >= away
        };
        let items: Vec<ItemId> = {
            let core = self.0.core.lock().await;
            core.state
                .items
                .keys()
                .filter(|id| core.state.stage(id) == Some(Stage::Ready))
                .filter(|id| assigned_agent(&core.state, id).is_some_and(|a| gone(&core, a)))
                .cloned()
                .collect()
        };
        for item in items {
            let mut core = self.0.core.lock().await;
            // Checked again: a claim or a person may have moved it meanwhile.
            let still = core.state.stage(&item) == Some(Stage::Ready)
                && assigned_agent(&core.state, &item).is_some_and(|a| gone(&core, a));
            if !still {
                continue;
            }
            let record = WorkRecord::Reassigned {
                item: item.clone(),
                to: None,
            };
            if let Err(e) = self
                .append(&mut core, Actor::Tracker, self.0.me.clone(), record)
                .await
            {
                eprintln!("kbl-tracker: could not drop the away assignee of {item}: {e}");
            }
        }
    }

    /// Whether the lane has published Ready items and every one is a review of a
    /// tree this agent worked on. Items with no record in the lane (refused, or
    /// passed over and not yet published again) do not count.
    async fn lane_is_all_own(&self, agent: &AgentName, tier: u8) -> bool {
        let core = self.0.core.lock().await;
        let key = agent_key(agent);
        let mut any = false;
        for (id, it) in &core.state.items {
            let published = core.live.get(id).is_some_and(|(t, _)| *t == tier);
            if !published || core.state.stage(id) != Some(Stage::Ready) {
                continue;
            }
            any = true;
            if !core.state.worked_on(&it.root, &key) {
                return false;
            }
        }
        any
    }

    /// The published items in the lane that this agent has not worked on, in order.
    fn lane_others(core: &Core, agent: &AgentName, tier: u8) -> Vec<ItemId> {
        let key = agent_key(agent);
        let mut ids: Vec<ItemId> = core
            .live
            .iter()
            .filter(|(_, (t, _))| *t == tier)
            .filter(|(id, _)| {
                core.state
                    .items
                    .get(*id)
                    .is_none_or(|it| !core.state.worked_on(&it.root, &key))
            })
            .map(|(id, _)| (*id).clone())
            .collect();
        ids.sort();
        ids
    }

    /// The log position and the other agents' published items in the lane.
    async fn lane_snapshot(&self, agent: &AgentName, tier: u8) -> (Option<u64>, Vec<ItemId>) {
        let core = self.0.core.lock().await;
        (core.state.at, Self::lane_others(&core, agent, tier))
    }

    /// Remembers that the agent passed over its own reviews here and found nothing else.
    async fn mark_emptied(
        &self,
        agent: &AgentName,
        tier: u8,
        at: Option<u64>,
        others: Vec<ItemId>,
    ) {
        let mut core = self.0.core.lock().await;
        let mark = Emptied {
            at,
            others,
            until: Instant::now() + self.0.settings.visibility,
        };
        core.emptied.insert((agent.as_str().to_owned(), tier), mark);
    }

    /// Whether the lane is as the agent left it empty-handed.
    async fn lane_is_emptied(&self, agent: &AgentName, tier: u8) -> bool {
        let core = self.0.core.lock().await;
        core.emptied
            .get(&(agent.as_str().to_owned(), tier))
            .is_some_and(|m| {
                Instant::now() < m.until
                    && m.at == core.state.at
                    && m.others == Self::lane_others(&core, agent, tier)
            })
    }

    /// Whether the ready record is a review of a tree this agent worked on.
    async fn is_own_work(&self, agent: &AgentName, record: &GroupRecord) -> bool {
        let Ok(ready) = ReadyRecord::decode(&record.payload) else {
            return false;
        };
        let core = self.0.core.lock().await;
        let key = agent_key(agent);
        core.state
            .items
            .get(&ready.item)
            .is_some_and(|it| core.state.worked_on(&it.root, &key))
    }

    /// Acks a ready record this agent may not take and forgets that it was
    /// published, so a later sync publishes it again with a fresh stamp.
    async fn pass_over(&self, agent: &AgentName, stream: &str, record: GroupRecord) {
        if let Ok(ready) = ReadyRecord::decode(&record.payload) {
            let mut core = self.0.core.lock().await;
            // A newer record for the item stays live.
            if core.live.get(&ready.item) == Some(&(ready.tier, ready.stamp)) {
                core.live.remove(&ready.item);
            }
        }
        let ops = vec![Op::Ack(stream.to_owned(), agent.clone(), record.offset)];
        if let Err(e) = self.run(ops).await {
            eprintln!("kbl-tracker: could not ack a passed-over review: {e:#}");
        }
    }

    /// Turns one delivery into a claim, or settles it when it no longer
    /// describes claimable work.
    #[allow(clippy::too_many_arguments)]
    async fn claim_from(
        &self,
        core: &mut Core,
        agent: &AgentName,
        tier: u8,
        record: GroupRecord,
        polled_at: u64,
        filter: &Filter,
        ops: &mut Vec<Op>,
    ) -> Result<Option<Delivery>, Error> {
        let stream = ready_stream(tier);
        let ack =
            |ops: &mut Vec<Op>, offset| ops.push(Op::Ack(stream.clone(), agent.clone(), offset));
        let nack = |ops: &mut Vec<Op>, rec: &GroupRecord| {
            ops.push(Op::Nack(stream.clone(), agent.clone(), rec.clone()))
        };
        if core.revoked.contains(agent) {
            nack(ops, &record);
            return Err(Error::Refused {
                why: "agent_revoked".into(),
            });
        }
        let Ok(ready) = ReadyRecord::decode(&record.payload) else {
            eprintln!(
                "kbl-tracker: {stream} offset {} is not a ready record; acked",
                record.offset
            );
            ack(ops, record.offset);
            return Ok(None);
        };
        let item = ready.item.clone();
        // Only its assignee takes an agent's item, and straight from the state
        // (`try_assigned`). An ack spends none of Felix's handouts, and the
        // record is not published again, so no other agent sees it twice.
        if assigned_agent(&core.state, &item).is_some() {
            if core.live.get(&item) == Some(&(ready.tier, ready.stamp)) {
                core.live.remove(&item);
            }
            ack(ops, record.offset);
            return Ok(None);
        }
        // A newer record for the item (another tier, or published after a restart) wins.
        // No entry means this is the only record the tracker knows of, so it is adopted.
        match core.live.get(&item) {
            Some(&(t, s)) if (t, s) != (ready.tier, ready.stamp) => {
                ack(ops, record.offset);
                return Ok(None);
            }
            Some(_) => {}
            None => {
                core.live.insert(item.clone(), (ready.tier, ready.stamp));
            }
        }
        if ready.tier != tier {
            ack(ops, record.offset);
            return Ok(None);
        }
        // Polled before the last holder's nack ended, so that nack takes this
        // delivery too. It is no claim; the record comes round again.
        if core.handed_back.get(&item).is_some_and(|t| *t > polled_at) {
            return Ok(None);
        }
        match core.state.stage(&item) {
            Some(Stage::Ready) => {
                if self.review_full(&core.state, &item) || core.state.line_holds(&item).is_some() {
                    // Like a refusal: published again only after the log moves, which
                    // is the only way the count or the line can change.
                    core.live.remove(&item);
                    core.refused.insert(item.clone(), core.state.at);
                    ack(ops, record.offset);
                    return Ok(None);
                }
            }
            Some(Stage::Held) => {
                let Some(hold) = core.state.items.get(&item).and_then(|i| i.hold.clone()) else {
                    return Ok(None);
                };
                // A direct claim has no record, so this one is from before it and
                // says nothing about the holder; the sweep lapses direct claims.
                // After a restart the owner is not back yet, so the log says.
                if core.owner.get(&item).is_some_and(|o| o.direct)
                    || core.recall.direct(&item, hold.attempt, hold.by.as_str())
                {
                    core.live.remove(&item);
                    ack(ops, record.offset);
                    return Ok(None);
                }
                // Felix handed the item out again, so the old claim lapsed.
                let lapse = WorkRecord::Released {
                    item: item.clone(),
                    attempt: hold.attempt,
                    reason: Some("lapsed".into()),
                    why: None,
                    cost_micros: 0,
                    usage: Vec::new(),
                    floor_micros: self.floor(),
                };
                if let Err(e) = self
                    .append(core, Actor::Tracker, self.0.me.clone(), lapse)
                    .await
                {
                    nack(ops, &record);
                    return Err(e);
                }
            }
            _ => {
                core.live.remove(&item);
                ack(ops, record.offset);
                return Ok(None);
            }
        }
        // Acked, not refused: the item is published again once the block ends,
        // which a refusal would hold back until the log moves.
        if core.state.blocked_at(&item, now_ms()) {
            core.live.remove(&item);
            ack(ops, record.offset);
            return Ok(None);
        }
        // Needs set after the candidates were read: the caller cannot take it, so the
        // record goes back as it does for a block, and the next call claims from the state.
        if !core.state.can_take(&item, &filter.capabilities) {
            core.live.remove(&item);
            ack(ops, record.offset);
            return Ok(None);
        }
        if self.0.settings.crash_after_poll {
            std::process::exit(70);
        }
        let attempt = core.state.items[&item].next_attempt();
        let claim = WorkRecord::Claimed {
            item: item.clone(),
            attempt,
            deadline_ms: now_ms() + self.0.settings.visibility.as_millis() as u64,
            direct: false,
            rulings_version: core.state.rulings_version_of(&item),
            procedure: filter.procedure_for(core, &item),
        };
        match self
            .append(core, Actor::Agent, agent_key(agent), claim)
            .await
        {
            Ok(_) => {
                core.handed_back.remove(&item);
                core.published.remove(&item);
                let id = self.0.next_delivery.fetch_add(1, Ordering::Relaxed);
                // Whoever held the item before no longer owns its delivery, so
                // nothing it does later can settle this one.
                core.owner.insert(
                    item.clone(),
                    Owner {
                        agent: agent.clone(),
                        id,
                        last_extended: Instant::now(),
                        direct: false,
                    },
                );
                Ok(Some(Delivery {
                    id,
                    item,
                    attempt,
                    tier,
                    record: Some(record),
                }))
            }
            Err(Error::Refused { why }) => {
                eprintln!("kbl-tracker: {item} not claimable ({why}); skipped");
                core.live.remove(&item);
                if why != "blocked" {
                    core.refused.insert(item.clone(), core.state.at);
                }
                if why == "over_budget" {
                    self.log_over_budget(core, &item).await;
                }
                ack(ops, record.offset);
                Ok(None)
            }
            Err(e) => {
                nack(ops, &record);
                Err(e)
            }
        }
    }

    /// Whether `item` is a new fix claim while In review plus held fixes is at the
    /// limit. Triage, answers, reviews, resumed work and fixes a review asked for
    /// never wait on it: a finding fix closes without entering In review, and
    /// pausing it would strand the PR whose review asked for it.
    fn review_full(&self, state: &State, item: &ItemId) -> bool {
        let limit = self.0.settings.review_limit;
        limit > 0
            && state
                .items
                .get(item)
                .is_some_and(|i| i.work == WorkKind::Fix && i.finding.is_none())
            && state.review_load() >= limit
    }

    /// Writes the tracker's refusal so the root sits in Needs you and its ready
    /// items are not published again. A root already flagged is not logged twice.
    async fn log_over_budget(&self, core: &mut Core, item: &ItemId) {
        let flagged = core
            .state
            .items
            .get(item)
            .and_then(|i| core.state.items.get(&i.root))
            .is_none_or(|r| r.over_budget);
        if flagged {
            return;
        }
        let refusal = WorkRecord::Refused {
            item: Some(item.clone()),
            op: "claim".into(),
            reason: RefusalReason::Budget,
        };
        let _ = self
            .append(core, Actor::Tracker, self.0.me.clone(), refusal)
            .await;
    }

    /// Shared tail of complete, release, give_up and ask: write the record the
    /// fold accepts, then settle the delivery. With `late`, an agent whose claim
    /// lapsed may still write it; the fold accepts that once, while nobody has
    /// claimed since. With `attempt`, a call whose claim
    /// already ended answers with the record that ended it, if this agent wrote
    /// it for that attempt as `kind`: the retry of a call whose answer was lost.
    #[allow(clippy::too_many_arguments)]
    async fn finish(
        &self,
        agent: &AgentName,
        item: &ItemId,
        which: Option<Which>,
        kind: &'static str,
        late: bool,
        record: impl FnOnce(u32) -> WorkRecord,
        mut reply: Value,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let slot = self.slot(agent);
        let mut delivery = slot.lock().await;
        if self.reconcile(agent, &mut delivery).await.as_ref() == Some(item) {
            let mut core = self.0.core.lock().await;
            self.recall_current()?;
            if let Some(r) = replay(&core, agent, item, which, kind, reply.clone()) {
                return Ok(r);
            }
            return match lapsed_attempt(&core, agent, item).filter(|_| late) {
                Some(attempt) => {
                    self.late(&mut core, agent, item, record(attempt), reply)
                        .await
                }
                None => Err(lapsed(item)),
            };
        }
        let mut ops = Vec::new();
        let mut marked = false;
        let offset;
        {
            let mut core = self.0.core.lock().await;
            let held = match holding(&core, delivery.as_ref(), agent, item) {
                Ok(held) if core.recall.other_claim(item, held, which) => Err(lapsed(item)),
                held => held,
            };
            let held = match held {
                Ok(held) => held,
                Err(e) => {
                    self.recall_current()?;
                    if let Some(r) = replay(&core, agent, item, which, kind, reply.clone()) {
                        return Ok(r);
                    }
                    return match lapsed_attempt(&core, agent, item).filter(|_| late) {
                        Some(attempt) => {
                            self.late(&mut core, agent, item, record(attempt), reply)
                                .await
                        }
                        None => Err(e),
                    };
                }
            };
            // Checked under the same lock as the write, so nothing lands between.
            if kind == "done"
                && let Some(why) = self.missing_evidence(&mut core, agent, item, held).await
            {
                return Err(Error::Refused { why });
            }
            core.published.remove(item);
            offset = match self
                .append(&mut core, Actor::Agent, agent_key(agent), record(held))
                .await
            {
                Err(Error::Refused { why }) if why == "open_children" => {
                    return Err(Error::Refused {
                        why: format!("open_children: {}", open_children_note(&core.state, item)),
                    });
                }
                done => done?,
            };
            // Below format 14 a question keeps the hold, and its delivery with it.
            let goes_on = core.state.items.get(item).is_some_and(|i| holds(i, agent));
            if kind == "question" {
                reply["claim"] = if goes_on { "held" } else { "ended" }.into();
            }
            let ready = core.state.stage(item) == Some(Stage::Ready);
            if !ready && !goes_on {
                core.live.remove(item);
            }
            if !goes_on
                && let Some(d) = delivery.take()
                && core.owner.get(item).is_some_and(|o| o.id == d.id)
            {
                core.owner.remove(item);
                marked = settle_op(&mut core, agent, d, ready, &mut ops);
            }
        }
        drop(delivery);
        if self.0.settings.crash_after_done {
            std::process::exit(70);
        }
        let settled = self.settle(item, ops, marked).await;
        let warning = settled
            .err()
            .map(|e| format!("the work is recorded but the delivery was not settled: {e:#}"));
        if kind == "done" {
            self.admit_by_policy().await;
        }
        self.sync_ready().await;
        reply["offset"] = offset.into();
        let counter = match kind {
            "done" => Some("kbl_tracker_completions_total"),
            "released" => Some("kbl_tracker_releases_total"),
            "question" => None,
            _ => Some("kbl_tracker_give_ups_total"),
        };
        if let Some(counter) = counter {
            metrics::counter!(counter, "team" => self.0.settings.team.clone()).increment(1);
        }
        Ok(with_warning(reply, warning))
    }

    /// Writes the record of an agent whose claim lapsed. Its delivery went with
    /// the lapse, so there is nothing to settle; an item it parks leaves Ready.
    async fn late(
        &self,
        core: &mut Core,
        agent: &AgentName,
        item: &ItemId,
        record: WorkRecord,
        mut reply: Value,
    ) -> Result<Value, Error> {
        let offset = self
            .append(core, Actor::Agent, agent_key(agent), record)
            .await?;
        if core.state.stage(item) != Some(Stage::Ready) {
            core.live.remove(item);
        }
        reply["offset"] = offset.into();
        reply["late"] = true.into();
        if reply.get("status").is_some_and(|s| s == "waiting") {
            reply["claim"] = "ended".into();
        }
        Ok(reply)
    }

    /// Called under `core` before a replay. A write whose reply was lost leaves
    /// the state showing its record but the claim index without it, until the
    /// rebuild; a retry that passed `begin` before then must not be told `lost`.
    fn recall_current(&self) -> Result<(), Error> {
        let lease = self.lease();
        if lease.stale || lease.retaken {
            return Err(Error::Unavailable("the state is being rebuilt".into()));
        }
        Ok(())
    }

    /// The fold is the truth for holds. If it no longer shows `agent` holding what
    /// it has a delivery for (a person closed it, an attempt was closed, another
    /// agent took it), the delivery is dropped. It is settled in Felix only when
    /// the tracker still stands behind that exact delivery for this agent.
    async fn reconcile(
        &self,
        agent: &AgentName,
        delivery: &mut Option<Delivery>,
    ) -> Option<ItemId> {
        let d = delivery.as_ref()?;
        let item = d.item.clone();
        let mut ops = Vec::new();
        let mut marked = false;
        {
            let mut core = self.0.core.lock().await;
            let ours = core
                .owner
                .get(&d.item)
                .is_some_and(|o| o.id == d.id && &o.agent == agent);
            let shown = core
                .state
                .items
                .get(&d.item)
                .and_then(|i| i.hold.as_ref())
                .is_some_and(|h| h.by.as_str() == agent.as_str() && h.attempt == d.attempt);
            if shown && ours {
                return None;
            }
            let d = delivery.take().expect("checked above");
            if ours {
                core.owner.remove(&d.item);
                let ready = core.state.stage(&d.item) == Some(Stage::Ready);
                if !ready {
                    core.live.remove(&d.item);
                }
                marked = settle_op(&mut core, agent, d, ready, &mut ops);
            }
        }
        self.settle(&item, ops, marked).await.ok();
        Some(item)
    }

    /// Settles a finished holder's delivery, then ends the hand-back mark if
    /// this call set it (`marked`). It runs on its own task: a caller that goes
    /// away mid-nack must not leave the mark set, or the item is never claimed
    /// again. Only the call that set the mark ends it, so another caller cannot
    /// end it while the nack is still on its way.
    async fn settle(&self, item: &ItemId, ops: Vec<Op>, marked: bool) -> anyhow::Result<()> {
        if ops.is_empty() && !marked {
            return Ok(());
        }
        let (me, item) = (self.clone(), item.clone());
        tokio::spawn(async move {
            let mut mark = HandBack(marked.then(|| (me.clone(), item)));
            let settled = me.run(ops).await;
            if let Some((me, item)) = mark.0.take() {
                me.handed_back(&item).await;
            }
            settled
        })
        .await
        .unwrap_or_else(|e| Err(anyhow::anyhow!("the settle did not finish: {e}")))
    }

    /// Marks the hand-back of `item` as ended, whether or not the nack landed:
    /// a delivery polled from now on is a lease of its own. An item that left
    /// Ready meanwhile needs no mark.
    async fn handed_back(&self, item: &ItemId) {
        let mut core = self.0.core.lock().await;
        if core.state.stage(item) != Some(Stage::Ready) {
            core.handed_back.remove(item);
        } else if let Some(t) = core.handed_back.get_mut(item) {
            *t = self.0.settles.fetch_add(1, Ordering::SeqCst) + 1;
        }
    }

    /// Takes back the delivery Felix still holds for `agent`, whose first poll on
    /// its connection reclaims it. Any other delivery the agent had is handed back.
    async fn recover(&self, agent: &AgentName) {
        let slot = self.slot(agent);
        let mut delivery = slot.lock().await;
        self.recover_into(agent, &mut delivery).await;
    }

    /// `recover` with the agent's slot already locked. A poll that fails leaves
    /// the hold recovering, so the sweep keeps it until one visibility after the
    /// first failure; only an answer from Felix shows the delivery is gone.
    async fn recover_into(&self, agent: &AgentName, delivery: &mut Option<Delivery>) {
        let held = self.0.core.lock().await.state.held_by(agent.as_str());
        let Some((item, attempt)) = held.filter(|_| delivery.is_none()) else {
            self.0.core.lock().await.recovering.remove(agent.as_str());
            return;
        };
        // A direct claim is never looked for in Felix, even if its hold ended
        // since the read above.
        let direct = self
            .0
            .core
            .lock()
            .await
            .recall
            .direct(&item, attempt, agent.as_str());
        if direct {
            if !self.adopt_direct(agent, &item, attempt, delivery).await {
                self.0.core.lock().await.recovering.remove(agent.as_str());
            }
            return;
        }
        // The broker reclaims in a connection's first poll, so that poll goes to
        // the tier the item was published on. Lanes an earlier try already
        // searched are skipped: polling them again would cost their head record
        // another attempt.
        let (first, mut searched) = {
            let core = self.0.core.lock().await;
            let first = core
                .state
                .items
                .get(&item)
                .and_then(|i| self.0.settings.lane(i))
                .unwrap_or(DEFAULT_TIER);
            let searched = core
                .recovering
                .get(agent.as_str())
                .map_or(0, |r| r.searched);
            (first, searched)
        };
        let mut others = Vec::new();
        let mut failed = false;
        let tiers: Vec<u8> = std::iter::once(first)
            .chain((0..LANES).filter(|t| *t != first))
            .filter(|t| searched & (1 << t) == 0)
            .collect();
        'tiers: for tier in tiers {
            let stream = ready_stream(tier);
            // Bounded, in case the broker keeps handing records back.
            for _ in 0..64 {
                let polled = self
                    .io(
                        Some(agent.as_str()),
                        self.0
                            .broker
                            .poll(&stream, agent.as_str(), self.0.settings.visibility),
                    )
                    .await;
                let record = match polled {
                    Ok(Some(record)) => record,
                    Ok(None) => break,
                    Err(_) => {
                        failed = true;
                        break 'tiers;
                    }
                };
                let ready = ReadyRecord::decode(&record.payload);
                let mut core = self.0.core.lock().await;
                if let Ok(ready) = &ready
                    && ready.item == item
                    // A revoke or a person may have ended the hold during the poll.
                    && core.state.held_by(agent.as_str()) == Some((item.clone(), attempt))
                {
                    let id = self.0.next_delivery.fetch_add(1, Ordering::Relaxed);
                    core.live.insert(item.clone(), (ready.tier, ready.stamp));
                    core.published.remove(&item);
                    core.owner.insert(
                        item.clone(),
                        Owner {
                            agent: agent.clone(),
                            id,
                            last_extended: Instant::now(),
                            direct: false,
                        },
                    );
                    *delivery = Some(Delivery {
                        id,
                        item: item.clone(),
                        attempt,
                        tier,
                        record: Some(record),
                    });
                    break 'tiers;
                }
                // Felix hands back a member's own claims before new work, so a
                // record of the item or of a claimable one means nothing of ours
                // is left on this tier. Polling on would cost every Ready record
                // an attempt.
                let done = ready.as_ref().is_ok_and(|r| {
                    r.item == item || core.state.stage(&r.item) == Some(Stage::Ready)
                });
                drop(core);
                others.push(Op::Nack(stream.clone(), agent.clone(), record));
                if done {
                    break;
                }
            }
            searched |= 1 << tier;
        }
        {
            let mut core = self.0.core.lock().await;
            if failed && delivery.is_none() {
                let until = Instant::now() + self.0.settings.visibility;
                let r = core
                    .recovering
                    .entry(agent.as_str().to_owned())
                    .or_insert(Recovering { until, searched: 0 });
                r.searched = searched;
            } else {
                core.recovering.remove(agent.as_str());
            }
        }
        self.run(others).await.ok();
    }

    /// Starts `recover` again, on a task of its own, for every agent whose
    /// recover failed and whose hold has not run out. The sweep does not wait
    /// for it: a lane that hangs must not hold up the lease renewal behind the
    /// sweep. One round runs at a time.
    fn retry_recovering(&self) {
        if self.0.retrying.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            let agents: Vec<AgentName> = {
                let mut core = me.0.core.lock().await;
                let now = Instant::now();
                core.recovering.retain(|_, r| now < r.until);
                core.recovering
                    .keys()
                    .filter_map(|a| AgentName::agent_or_worker(a.as_str()).ok())
                    .collect()
            };
            let mut tries = tokio::task::JoinSet::new();
            for agent in agents {
                let me = me.clone();
                tries.spawn(async move { me.recover(&agent).await });
            }
            while tries.join_next().await.is_some() {}
            me.0.retrying.store(false, Ordering::SeqCst);
        });
    }

    /// The reply that resumes `d`, or none when the log has moved past the
    /// state and the caller should rebuild and look again. A second move in
    /// one call errs, so a busy log cannot hold the caller in a loop.
    async fn resumed(
        &self,
        agent: &AgentName,
        d: &Delivery,
        moved: &mut u32,
    ) -> Result<Option<Value>, Error> {
        match self.hold_at_tip(agent, d).await? {
            AtTip::Live => {
                let reply = claimed(&*self.0.core.lock().await, d, true);
                return Ok(Some(self.with_parts(reply, &d.item).await));
            }
            // The next round's reconcile drops it.
            AtTip::Gone => return Ok(None),
            AtTip::Moved => {}
        }
        *moved += 1;
        if *moved > 1 {
            return Err(Error::Unavailable(format!(
                "{WORK_EVENTS} keeps moving under this claim; call again"
            )));
        }
        Ok(None)
    }

    /// Whether `d`'s hold stands at the tip of the log. The single check
    /// before a held claim is answered to its agent (a resume, an extension):
    /// memory misses a release another writer appended after a failover, so
    /// the log is read from the tail. A tip that moved marks the state
    /// refused, as a refused write would, so the next call rebuilds and
    /// confirms the lease. A fresh claim needs no check: its write is
    /// conditional on the tail.
    async fn hold_at_tip(&self, agent: &AgentName, d: &Delivery) -> Result<AtTip, Error> {
        // Assumes the tip read shows every acknowledged write; Felix does not
        // promise that after a leader is deposed (docs/work-tracker.md).
        let tail = self.0.core.lock().await.tail;
        // From one before the tail, so a tip a failover lowered shows too.
        let (_, tip) = self
            .io(
                None,
                self.0
                    .broker
                    .read_to_tip(WORK_EVENTS, tail.saturating_sub(1)),
            )
            .await
            .map_err(|e| {
                Error::Unavailable(format!("could not check your claim against the log: {e:#}"))
            })?;
        let core = self.0.core.lock().await;
        let mut lease = self.lease();
        if lease.stale || lease.retaken {
            return Ok(AtTip::Moved);
        }
        // Our own write may land during the read and raise the tail; it was
        // conditional on the tail, so nothing foreign came before it.
        let lowered = core.tail == tail && tip < tail;
        if tip > core.tail || lowered {
            lease.refused();
            return Ok(AtTip::Moved);
        }
        let ours = core.owner.get(&d.item).is_some_and(|o| o.id == d.id);
        let shown = core
            .state
            .items
            .get(&d.item)
            .and_then(|i| i.hold.as_ref())
            .is_some_and(|h| h.by.as_str() == agent.as_str() && h.attempt == d.attempt);
        Ok(if ours && shown {
            AtTip::Live
        } else {
            AtTip::Gone
        })
    }

    /// For an agent whose recover failed: tries again, and errs while Felix still
    /// fails, so the agent calls again instead of hearing its claim is lost.
    async fn resume_recover(
        &self,
        agent: &AgentName,
        delivery: &mut Option<Delivery>,
    ) -> Result<(), Error> {
        let pending = |core: &Core| {
            core.recovering
                .get(agent.as_str())
                .is_some_and(|r| Instant::now() < r.until)
        };
        if delivery.is_some() || !pending(&*self.0.core.lock().await) {
            return Ok(());
        }
        self.recover_into(agent, delivery).await;
        if delivery.is_none() && pending(&*self.0.core.lock().await) {
            return Err(Error::Felix(anyhow::anyhow!(
                "the tracker could not yet take back your claim after a restart; call again"
            )));
        }
        Ok(())
    }

    // ---- ready records ----

    /// Whether an item's ready record has stood so long that Felix has likely
    /// dead-lettered it. The tracker cannot see a dead letter, and a Ready item
    /// whose record is gone would never be claimed.
    fn record_lapsed(&self, core: &Core, id: &ItemId) -> bool {
        core.published.get(id).is_some_and(|(at, n)| {
            // Backs off with each republish, so an idle lane does not fill up.
            let periods = RECORD_LAPSE_PERIODS << (*n).min(4);
            at.elapsed() >= self.0.settings.visibility * periods
        })
    }

    /// Publishes a ready record for every Ready item that has none for its tier,
    /// or whose record has lapsed. The old record, if it survives, is stale by
    /// stamp and is acked when polled.
    async fn sync_ready(&self) {
        let _one_at_a_time = self.0.sync.lock().await;
        let want: Vec<Want> = {
            let mut core = self.0.core.lock().await;
            // The clock of a record runs only while its item is Ready: a long hold
            // does not make the record look old once the item is released.
            // A blocked item is not published, and its clock restarts when the block ends.
            let now = now_ms();
            let ready: Vec<ItemId> = core
                .state
                .items
                .keys()
                .filter(|id| core.state.stage(id) == Some(Stage::Ready))
                .filter(|id| !core.state.blocked_at(id, now))
                .cloned()
                .collect();
            core.published.retain(|id, _| ready.iter().any(|r| r == id));
            // A hand-back still running keeps its mark; its own call ends it.
            core.handed_back
                .retain(|id, t| *t == u64::MAX || ready.iter().any(|r| r == id));
            for id in &ready {
                core.published
                    .entry(id.clone())
                    .or_insert((Instant::now(), 0));
            }
            core.state
                .items
                .iter()
                .filter(|(id, _)| ready.contains(id))
                .filter(|(id, _)| core.refused.get(*id) != Some(&core.state.at))
                // Handed to its assignee by `try_assigned`, never through a lane.
                .filter(|(_, it)| !matches!(it.assignee, Some(Assignee::Agent(_))))
                .filter_map(|(id, it)| Some((id.clone(), self.0.settings.lane(it)?)))
                .filter_map(|(id, tier)| {
                    let missing = core.live.get(&id).is_none_or(|(t, _)| *t != tier);
                    let lapsed = !missing && self.record_lapsed(&core, &id);
                    (missing || lapsed).then(|| {
                        let prior = core.live.get(&id).copied();
                        (id, tier, prior, lapsed)
                    })
                })
                .collect()
        };
        for (item, tier, prior, lapsed) in want {
            let stamp = self.0.stamp.fetch_add(1, Ordering::Relaxed);
            let record = ReadyRecord {
                item: item.clone(),
                tier,
                stamp,
            };
            match self
                .io(
                    None,
                    self.0.broker.publish(&ready_stream(tier), record.encode()),
                )
                .await
            {
                Ok(_) => {
                    let mut core = self.0.core.lock().await;
                    // A claim or another sync may have landed while the lock was off.
                    // The new record is then left unrecorded and acked as stale when
                    // it is delivered; recording it would name a Held item's record.
                    if core.state.stage(&item) == Some(Stage::Ready)
                        && core.live.get(&item).copied() == prior
                    {
                        let n = core.published.get(&item).map_or(0, |(_, n)| *n);
                        core.published.insert(
                            item.clone(),
                            (Instant::now(), if lapsed { n + 1 } else { 0 }),
                        );
                        core.live.insert(item, (tier, stamp));
                    }
                }
                // The next sync tries again.
                Err(e) => eprintln!("kbl-tracker: could not publish {item} as ready: {e:#}"),
            }
        }
    }

    // ---- the log ----

    /// Appends `record` if the fold accepts it, and applies it to the live state.
    async fn append(
        &self,
        core: &mut Core,
        actor: Actor,
        by: Key,
        record: WorkRecord,
    ) -> Result<u64, Error> {
        self.append_expecting(core, actor, by, record, None).await
    }

    /// `append`, refusing a `price_set` when `expected` is not the price in
    /// effect for its model and unit. Checked under the same lock as the
    /// write, so two posts that read the same price cannot both land.
    async fn append_expecting(
        &self,
        core: &mut Core,
        actor: Actor,
        by: Key,
        record: WorkRecord,
        expected: Option<ExpectedPrice>,
    ) -> Result<u64, Error> {
        for _ in 1..WORK_WRITE_TRIES {
            let sent = self
                .append_once(core, actor, by.clone(), record.clone(), expected)
                .await?;
            if let Some(offset) = sent {
                return Ok(offset);
            }
        }
        self.append_once(core, actor, by, record, expected)
            .await?
            .ok_or_else(moved_under)
    }

    /// One try at `append_expecting`. `None`: Felix refused the write over
    /// offsets that hold no record, and the state is ready for another try.
    async fn append_once(
        &self,
        core: &mut Core,
        actor: Actor,
        by: Key,
        mut record: WorkRecord,
        expected: Option<ExpectedPrice>,
    ) -> Result<Option<u64>, Error> {
        self.writable()?;
        // Under this lock, so nothing this tracker writes lands between an
        // accept and its ruling. A failed finish leaves the state stale.
        self.finish_parked(core).await;
        self.writable()?;
        // A kind this build does not know decodes to `unknown`. Logging it
        // would put a record on the log that says nothing.
        if record == WorkRecord::Unknown {
            return Err(Error::Invalid("unknown kind of record".into()));
        }
        // Every route (agent, person, ingest) ends here, so one check bounds them all.
        tools::check_sizes(&record)?;
        canonical_pr(&core.state, &mut record);
        // A log below format 8 cannot carry usage: its report is charged the floor.
        record.fit_charge(core.state.format());
        if actor == Actor::Agent {
            kbl_core::redact::redact_record(&mut record);
        }
        let req = (actor != Actor::Tracker)
            .then(request_keys::current)
            .flatten();
        // From the state, never the payload: a worker's every record names its supervisor.
        let sup = Self::supervisor_of(&core.state, actor, &by);
        let logged = WorkLogged::new(now_ms(), by, actor, record)
            .with_request(req)
            .with_supervisor(sup);
        // The tracker is the only writer, so the next offset is the one after the
        // last applied, or the read tip when a generation start moved it.
        let guess = core.state.at.map_or(0, |a| a + 1).max(core.tail);
        // Only for a writer the fold lets act, so no one else learns which tree a record is in.
        if core.state.may_cite(&logged).is_ok() {
            evidence_in_tree(core, &logged.record, guess)?;
        }
        retry_has_note(core, &logged.record)?;
        if let Some(expected) = expected {
            price_is_expected(core, &logged, expected)?;
        }
        let absent = edge_absent(&core.state, &logged.record);
        let apply_span = tracing::info_span!(
            "tracker.fold.apply",
            team = %self.0.settings.team,
            record.kind = logged.record.kind(),
        )
        .entered();
        // Applied before the write: a refusal changes nothing, and a failed write
        // marks the state stale so the next call rebuilds it from the log.
        let applied = core.state.at;
        if let Err(why) = core.state.try_apply(guess, &logged) {
            return Err(refusal(&core.state, why, &logged));
        }
        // Not held across the write below.
        drop(apply_span);
        // A stop takes the token away before the write, landed or not: a stop
        // that did not land comes back with the rebuild.
        if matches!(
            logged.record,
            WorkRecord::WorkerStopped { .. } | WorkRecord::WorkerFinished
        ) {
            self.refresh_workers(&core.state);
        }
        // Conditional on the tail: if another tracker took the lease and wrote,
        // Felix refuses this, whatever this tracker's clock says.
        // A caller that drops this future mid-write (a client that hung up)
        // leaves a record that may have landed and was applied above, with
        // nothing learned from the reply. Armed until the reply is handled, the
        // guard marks the state stale so the next call rebuilds from the log,
        // which also re-learns a request key the record carried.
        let mut unanswered = Unanswered {
            lease: &self.0.lease,
            armed: true,
        };
        let written = self
            .io(
                None,
                self.0
                    .broker
                    .publish_if(WORK_EVENTS, logged.encode(), guess),
            )
            .await;
        unanswered.armed = false;
        match written {
            Ok(ConditionalWrite::Written { offset }) => {
                core.tail = offset + 1;
                core.recall
                    .remember(offset, &logged, &core.state, &self.0.me, absent, false);
                self.note_landed(core, offset, &logged);
                if matches!(logged.record, WorkRecord::WorkerStarted { .. }) {
                    self.refresh_workers(&core.state);
                }
                if logged.req.is_some() {
                    request_keys::landed();
                }
                Ok(Some(offset))
            }
            // The record was applied above, so the state is rebuilt, and the
            // lease checked with Felix, before the next write.
            Ok(ConditionalWrite::Refused { .. }) => {
                self.lease().refused();
                if self.catch_up_past_blanks(core, applied, guess).await {
                    Ok(None)
                } else {
                    Err(moved_under())
                }
            }
            // A lost reply may have been a refusal: check the lease too.
            Err(e) => {
                self.lease().refused();
                Err(Error::Felix(e))
            }
        }
    }

    /// Refuses a write while this tracker may not be the log's only writer, or
    /// while its state may not match the log.
    fn writable(&self) -> Result<(), Error> {
        let writer = self.lease();
        if let Some(why) = unavailable(&writer, self.lease_margin()) {
            return Err(Error::Unavailable(why));
        }
        // A retake after begin() rebuilt: the state may miss another tracker's records.
        // Stale after a refused or failed write: the state holds a record the
        // log may not, so an append on it could land on another writer's record.
        if writer.retaken || writer.stale {
            return Err(Error::Unavailable("the state is being rebuilt".into()));
        }
        // A caller past begin() can get here after another call's rebuild and
        // before its lease check, while another tracker may hold the lease.
        if writer.refusals > writer.confirmed {
            return Err(Error::Unavailable(
                "checking the writer lease after a refused write".into(),
            ));
        }
        Ok(())
    }

    /// The record at `offset` landed and is applied: the one point where the
    /// state is exactly the fold of the log to `offset`. Takes the copy a
    /// periodic snapshot is built from, and saves it off the async workers so
    /// the append does not wait on hashing or disk.
    fn note_landed(&self, core: &mut Core, offset: u64, logged: &WorkLogged) {
        let Some(snap) = core.snap.as_mut() else {
            return;
        };
        match snap.note(offset, logged, &core.state, &core.recall) {
            Ok(None) => {}
            Ok(Some(job)) => self.spawn_save(job),
            Err(why) => {
                eprintln!("kbl-tracker: {why}; snapshots stop until the next rebuild");
                core.snap = None;
            }
        }
    }

    /// Runs a save off the async workers and then hands its anchor back to the
    /// core, which may start the next one.
    fn spawn_save(&self, job: snapshots::Job) {
        let me = self.clone();
        tokio::spawn(async move {
            let id = job.id();
            let anchor = tokio::task::spawn_blocking(move || job.run())
                .await
                .ok()
                .flatten();
            let mut core = me.0.core.lock().await;
            let core = &mut *core;
            let Some(snap) = core.snap.as_mut() else {
                return;
            };
            match snap.finished(id, anchor, &core.state, &core.recall) {
                Ok(None) => {}
                Ok(Some(next)) => me.spawn_save(next),
                Err(()) => {
                    eprintln!(
                        "kbl-tracker: could not build a snapshot; saving stops until the next rebuild"
                    );
                    core.snap = None;
                }
            }
        });
    }

    /// Refuses to serve without the writer lease, and rebuilds the state first
    /// if it may not match the log.
    async fn begin(&self) -> Result<(), Error> {
        // Renew first when the lease is too close to running out for a write to
        // land. While the state is stale this does not confirm a refused write.
        let renew = {
            let lease = self.lease();
            !lease.fenced
                && lease
                    .held
                    .as_ref()
                    .is_some_and(|l| l.valid_until <= Instant::now() + self.lease_margin())
        };
        if renew {
            self.renew_lease().await;
        }
        let (stale, refused) = {
            let lease = self.lease();
            if let Some(why) = unavailable(&lease, self.lease_margin()) {
                return Err(Error::Unavailable(why));
            }
            (lease.stale, lease.refusals > lease.confirmed)
        };
        if stale {
            self.rebuild().await?;
        }
        // Felix refused a write, so another tracker may hold the lease. Checked
        // after the rebuild: a grant then means no one else wrote since the read.
        if refused {
            self.renew_lease().await;
            let lease = self.lease();
            if let Some(why) = unavailable(&lease, self.lease_margin()) {
                return Err(Error::Unavailable(why));
            }
            if lease.refusals > lease.confirmed {
                return Err(Error::Unavailable(
                    "checking the writer lease after a refused write".into(),
                ));
            }
        }
        // Whether or not this call rebuilt: an earlier one may have rebuilt and
        // then failed before it could finish.
        self.finish_accepts().await;
        Ok(())
    }

    /// Rebuilds the state from the log, unless another call just did.
    async fn rebuild(&self) -> Result<(), Error> {
        let _one_at_a_time = self.0.reload.lock().await;
        let retakes = {
            // Taken for its wait: an append holds `core` over its write, so the
            // read below starts after any write already under way.
            let _core = self.0.core.lock().await;
            let lease = self.lease();
            if !lease.stale {
                return Ok(());
            }
            lease.retakes
        };
        // Built beside the live state and swapped in on success, so a failed read
        // leaves the tracker refusing to serve rather than serving nothing.
        let read = self.read_to_rebuild().await?;
        let mut core = self.0.core.lock().await;
        self.install(&mut core, read, retakes);
        Ok(())
    }

    /// After a refused write, under its core lock: reads the log again. A Raft
    /// shard writes entries of its own as it forms or changes leader, and they
    /// take offsets without holding a record. When the log holds no record the
    /// state lacks, takes the new tip, confirms the lease and returns true:
    /// the write can be sent again. `applied` is `state.at` before the write.
    async fn catch_up_past_blanks(
        &self,
        core: &mut Core,
        applied: Option<u64>,
        guess: u64,
    ) -> bool {
        let retakes = self.lease().retakes;
        let Ok(read) = self.read_to_rebuild().await else {
            return false;
        };
        let (state, _, tail, _) = &read;
        if state.at != applied || *tail <= guess {
            return false;
        }
        self.install(core, read, retakes);
        // After the read, as in `begin`: no one else wrote since it.
        self.renew_lease().await;
        self.writable().is_ok()
    }

    /// The log read afresh, on a stream still fit to write to.
    async fn read_to_rebuild(&self) -> Result<Rebuilt, Error> {
        let rebuilt_at = Instant::now();
        let read = self
            .read_state()
            .instrument(tracing::info_span!(
                "tracker.fold.rebuild",
                team = %self.0.settings.team
            ))
            .await
            .map_err(|e| Error::Unavailable(format!("rebuilding from the log failed: {e:#}")))?;
        // After the read, so a failure leaves the state stale and every call
        // refused: the tracker serves again once the stream is fixed.
        self.0.broker.check_acks().await.map_err(|e| {
            Error::Unavailable(format!(
                "{e:#}; the tracker is refusing work until it is fixed"
            ))
        })?;
        let team = self.0.settings.team.clone();
        metrics::counter!("kbl_tracker_fold_rebuilds_total", "team" => team.clone()).increment(1);
        metrics::histogram!("kbl_tracker_fold_rebuild_seconds", "team" => team)
            .record(rebuilt_at.elapsed().as_secs_f64());
        Ok(read)
    }

    /// Swaps in a state read by `read_to_rebuild`. `retakes` is the lease's
    /// count from before the read.
    fn install(&self, core: &mut Core, read: Rebuilt, retakes: u64) {
        let (state, recall, tail, snap) = read;
        core.state = state;
        self.refresh_workers(&core.state);
        core.recall = recall;
        core.snap = snap;
        // Assigned, not raised: a shard failover can lower the tip.
        core.tail = tail;
        // A retake during the read may have let records in that it missed.
        let mut lease = self.lease();
        if lease.retakes == retakes {
            lease.stale = false;
            lease.retaken = false;
        }
    }

    /// The fold of every record in `work.events`, and the committed tip.
    async fn read_state(&self) -> anyhow::Result<Rebuilt> {
        let mut entries = Vec::new();
        let (records, tail) = self
            .io(None, self.0.broker.read_to_tip(WORK_EVENTS, 0))
            .await?;
        for (offset, payload) in records {
            match read(&payload) {
                Ok(rec) => entries.push((offset, rec)),
                // Folding past a record of a newer format would give a state its
                // writer did not mean, so the tracker does not serve at all.
                Err(e @ ReadError::Newer { .. }) => {
                    anyhow::bail!("{WORK_EVENTS} offset {offset}: {e}")
                }
                Err(e) => eprintln!("kbl-tracker: {WORK_EVENTS} offset {offset}: {e}; skipped"),
            }
        }
        let store = snapshots::Store::new(&self.0.settings);
        // The disk work (reads, hashing the log, fsyncs) runs off the async workers.
        let (entries, restored, generation) = match store.clone() {
            Some(store) => {
                tokio::task::spawn_blocking(move || {
                    // Before restoring, so a save of the state this replaces
                    // writes nothing after the files are judged.
                    let generation = store.begin_generation();
                    let restored = store.restore(&entries);
                    (entries, restored, generation)
                })
                .await?
            }
            None => (entries, None, 0),
        };
        let (mut state, mut recall, from, saved) = match restored {
            Some((saved, recall)) => (saved.state(), recall, saved.records() as usize, Some(saved)),
            None => (State::default(), Recall::default(), 0, None),
        };
        for (offset, rec) in &entries[from..] {
            let absent = edge_absent(&state, &rec.record);
            state.apply(*offset, rec);
            let created = absent && !edge_absent(&state, &rec.record);
            // The append path remembers only what the fold took; so does a rebuild.
            let rejected = state.rejections.last().is_some_and(|r| r.offset == *offset);
            recall.remember(*offset, rec, &state, &self.0.me, created, rejected);
        }
        let mut snap = None;
        if let Some(store) = store {
            (state, recall, snap) = tokio::task::spawn_blocking(move || {
                let anchor = store.save(generation, &entries, saved.as_ref(), &state, &recall);
                let snap = snapshots::Periodic::new(store, generation, anchor, &entries);
                (state, recall, snap)
            })
            .await?;
        }
        Ok((state, recall, tail, snap))
    }

    /// The text at `offset` if memory still has it.
    fn cached_text(core: &mut Core, offset: u64) -> Option<Content> {
        core.recall.texts.get(offset).cloned()
    }

    /// Reads the texts of the records at `offsets` back from the log, for the
    /// ones the cache let go. The caller puts what it gets in the cache.
    async fn read_texts(&self, offsets: &[u64]) -> Result<HashMap<u64, TextRead>, Error> {
        Ok(self
            .read_records(offsets)
            .await?
            .into_iter()
            .map(|(o, rec)| {
                let read = match rec {
                    None => TextRead::Gone,
                    Some(r) => texts::text_of(&r)
                        .or_else(|| texts::signal_text(&r))
                        .map_or(TextRead::NoText, TextRead::Text),
                };
                (o, read)
            })
            .collect())
    }

    /// Reads the records at `offsets` back from the log; `None` where
    /// retention trimmed one or the offset holds none. It takes no lock:
    /// callers drop the core lock first, so a slow read stalls no writer. One
    /// pass over the log serves every offset, and a page that starts
    /// elsewhere or skips a blank offset is scanned to the exact record.
    async fn read_records(
        &self,
        offsets: &[u64],
    ) -> Result<HashMap<u64, Option<WorkRecord>>, Error> {
        let mut pending: BTreeSet<u64> = offsets.iter().copied().collect();
        let mut found = HashMap::new();
        let mut from = 0;
        while let Some(&want) = pending.first() {
            from = from.max(want);
            let (records, next) = self
                .io(None, self.0.broker.read_page(WORK_EVENTS, from))
                .await
                .map_err(|e| {
                    Error::Unavailable(format!("reading a record from the log failed: {e:#}"))
                })?;
            for (o, payload) in records {
                // A wanted offset the page passed holds no record.
                while let Some(&w) = pending.first()
                    && w < o
                {
                    pending.pop_first();
                    found.insert(w, None);
                }
                if pending.first() == Some(&o) {
                    pending.pop_first();
                    let rec = read(&payload).map_err(|e| {
                        Error::Unavailable(format!("{WORK_EVENTS} offset {o} does not decode: {e}"))
                    })?;
                    found.insert(o, Some(rec.record));
                }
            }
            match next {
                Some(n) => from = n,
                None => break,
            }
        }
        // Past the end of the log, or trimmed away.
        for w in pending {
            found.insert(w, None);
        }
        Ok(found)
    }

    fn slot(&self, agent: &AgentName) -> Slot {
        let now = Instant::now();
        let mut seen = self.0.seen.lock().expect("seen lock");
        seen.1.insert(agent.as_str().to_owned(), now);
        drop(seen);
        self.0
            .slots
            .lock()
            .expect("slots lock")
            .entry(agent.clone())
            .or_default()
            .clone()
    }

    /// A Felix call with a time limit. A failure or a timeout means the
    /// connection it used may be dead, so it is dropped and the next call opens
    /// a new one. `member` names an agent's connection; none is the log's.
    async fn io<T>(
        &self,
        member: Option<&str>,
        call: impl Future<Output = anyhow::Result<T>>,
    ) -> anyhow::Result<T> {
        self.io_within(FELIX_TIMEOUT, member, call).await
    }

    /// A call on the lease key, with the lease's shorter time limit.
    async fn lease_io<T>(
        &self,
        call: impl Future<Output = anyhow::Result<T>>,
    ) -> anyhow::Result<T> {
        self.io_within(LEASE_TIMEOUT, None, call).await
    }

    async fn io_within<T>(
        &self,
        limit: Duration,
        member: Option<&str>,
        call: impl Future<Output = anyhow::Result<T>>,
    ) -> anyhow::Result<T> {
        let done = tokio::time::timeout(limit, call)
            .await
            .map_err(|_| anyhow::anyhow!("Felix did not answer in time"))
            .and_then(|r| r);
        if done.is_err() {
            self.0.broker.forget(member).await;
        }
        done
    }

    /// Runs the Felix settles decided under the core lock. A settle that fails
    /// is tried once more on a new connection. Failures are logged; the first
    /// is returned.
    async fn run(&self, ops: Vec<Op>) -> anyhow::Result<()> {
        let mut first = Ok(());
        for op in ops {
            let mut done = Ok(());
            for _ in 0..2 {
                done = match &op {
                    Op::Ack(stream, agent, offset) => {
                        self.io(
                            Some(agent.as_str()),
                            self.0.broker.ack(stream, agent.as_str(), *offset),
                        )
                        .await
                    }
                    Op::Nack(stream, agent, record) => {
                        self.io(
                            Some(agent.as_str()),
                            self.0.broker.nack(stream, agent.as_str(), record),
                        )
                        .await
                    }
                };
                if done.is_ok() {
                    break;
                }
            }
            if let Err(e) = done {
                eprintln!("kbl-tracker: settling a delivery failed: {e:#}");
                if first.is_ok() {
                    first = Err(e);
                }
            }
        }
        first
    }

    fn lease_until(&self) -> Option<Instant> {
        self.lease().held.as_ref().map(|l| l.valid_until)
    }

    fn lease(&self) -> std::sync::MutexGuard<'_, LeaseState> {
        self.0.lease.lock().expect("lease lock")
    }

    /// How long before the lease runs out the tracker stops writing. Capped at
    /// half the lease, so a write can still take longer than what is left (7.5 s
    /// against a 10 s Felix timeout by default). What makes a late write safe is
    /// that every append is conditional on the tail: Felix refuses it once
    /// another tracker has written.
    fn lease_margin(&self) -> Duration {
        (FELIX_TIMEOUT + LEASE_SKEW).min(self.0.settings.lease_ttl / 2)
    }
}

/// Whether the hold on `item` has no delivery behind it, or was last extended
/// a visibility period ago.
fn expired(core: &Core, item: &ItemId, now: Instant, visibility: Duration) -> bool {
    let holder = core.state.items.get(item).and_then(|i| i.hold.as_ref());
    if holder.is_some_and(|h| {
        core.recovering
            .get(h.by.as_str())
            .is_some_and(|r| now < r.until)
    }) {
        return false;
    }
    core.owner
        .get(item)
        .is_none_or(|o| now.duration_since(o.last_extended) >= visibility)
}

/// Why the tracker cannot serve, if it cannot.
fn unavailable(lease: &LeaseState, margin: Duration) -> Option<String> {
    if lease.fenced {
        return Some("another tracker holds the writer lease".into());
    }
    match &lease.held {
        Some(l) if l.valid_until > Instant::now() + margin => None,
        _ => Some("this tracker does not hold the writer lease".into()),
    }
}

/// The agent an item is assigned to, if it is assigned to one.
fn assigned_agent<'a>(state: &'a State, item: &ItemId) -> Option<&'a Key> {
    match state.items.get(item)?.assignee.as_ref()? {
        Assignee::Agent(a) => Some(a),
        Assignee::Person(_) => None,
    }
}

/// Queues the Felix settle for a finished delivery and returns whether it
/// marked a hand-back. A Ready item goes back to the lane by a nack, unless an
/// agent is assigned it: that item is never claimed from a lane, so its record
/// is acked and no handout of Felix's is spent on it.
fn settle_op(
    core: &mut Core,
    agent: &AgentName,
    d: Delivery,
    ready: bool,
    ops: &mut Vec<Op>,
) -> bool {
    let Some(record) = d.record else {
        return false;
    };
    let stream = ready_stream(d.tier);
    if ready && assigned_agent(&core.state, &d.item).is_none() {
        core.handed_back.insert(d.item, u64::MAX);
        ops.push(Op::Nack(stream, agent.clone(), record));
        true
    } else {
        // Acked, so a later sync must publish afresh if the item goes to a lane.
        core.live.remove(&d.item);
        ops.push(Op::Ack(stream, agent.clone(), record.offset));
        false
    }
}

/// Names the children that keep `item` from finishing and who holds each, so
/// the agent knows what to finish or release.
fn open_children_note(state: &State, item: &ItemId) -> String {
    let named: Vec<String> = state
        .open_children(item)
        .into_iter()
        .filter_map(|c| state.items.get(c))
        .filter(|c| c.work != WorkKind::Review)
        .map(|c| match &c.hold {
            Some(h) => format!("{} ({:?}, held by {})", c.id, c.work, h.by),
            None if c.paths.is_empty() => format!("{} ({:?}, not started)", c.id, c.work),
            None => format!("{} ({:?}, has recorded work)", c.id, c.work),
        })
        .collect();
    format!("{item} has open children: {}", named.join(", "))
}

fn holds(item: &kbl_core::work_fold::Item, agent: &AgentName) -> bool {
    item.hold
        .as_ref()
        .is_some_and(|h| h.by.as_str() == agent.as_str())
}

/// The attempt `agent` holds `item` on: from its delivery, or from the log when
/// the tracker has no delivery for it.
fn holding(
    core: &Core,
    delivery: Option<&Delivery>,
    agent: &AgentName,
    item: &ItemId,
) -> Result<u32, Error> {
    if let Some(d) = delivery {
        return if &d.item == item {
            Ok(d.attempt)
        } else {
            Err(Error::NotHeld(format!("you hold {}, not {item}", d.item)))
        };
    }
    match core.state.items.get(item) {
        Some(i) if holds(i, agent) => Ok(i.hold.as_ref().map_or(1, |h| h.attempt)),
        // Someone else holds it or it is closed: the claim was lost.
        Some(i) if i.hold.is_some() || i.closed.is_some() => Err(lapsed(item)),
        _ => Err(Error::NotHeld(format!("you do not hold {item}"))),
    }
}

/// The answer to a terminal call retried after its record landed: `reply`
/// with the offset of the record that ended `attempt`, when `agent` wrote it as
/// `kind`. Without an attempt nothing is replayed, as for an older `kbl-mcp`.
fn replay(
    core: &Core,
    agent: &AgentName,
    item: &ItemId,
    which: Option<Which>,
    kind: &str,
    mut reply: Value,
) -> Option<Value> {
    // A prerequisite's answer names what it waits on; the retry must name the same.
    let prerequisite = reply["prerequisite"]
        .as_str()
        .and_then(|p| ItemId::new(p).ok());
    let offset = core
        .recall
        .ended_by(item, which?, agent, kind, prerequisite.as_ref())?;
    reply["offset"] = offset.into();
    reply["replayed"] = true.into();
    Some(reply)
}

/// The attempt whose hold on `item` lapsed from `agent`, if nobody claimed since.
fn lapsed_attempt(core: &Core, agent: &AgentName, item: &ItemId) -> Option<u32> {
    core.state
        .items
        .get(item)
        .filter(|i| i.hold.is_none())
        .and_then(|i| i.lapsed.as_ref())
        .filter(|h| h.by.as_str() == agent.as_str())
        .map(|h| h.attempt)
}

fn lapsed(item: &ItemId) -> Error {
    Error::Lost(format!(
        "your claim on {item} lapsed and may have gone to another agent. Stop working on it; use work_next for new work"
    ))
}

fn restarted(item: &ItemId) -> Error {
    Error::Lost(format!(
        "the tracker has no delivery for your claim on {item}, so it cannot extend it. It will be released; use work_next for new work"
    ))
}

/// One line telling an agent what a triage or augment item is for.
fn purpose(work: WorkKind) -> Option<&'static str> {
    match work {
        WorkKind::Triage => Some(
            "Triage: propose a tier, dependencies and any split for the imported item it sits under. A person accepts it before anyone fixes the root.",
        ),
        WorkKind::Augment => Some(
            "Augment: add the missing context the root needs (reproduction, links, acceptance) so the fix can start.",
        ),
        WorkKind::FixCheck => Some(
            "Fix check: make the failed check pass on the root's pull request and push to that request. Read context check_log for the job's log.",
        ),
        WorkKind::FixMain => Some(
            "Fix main: make the failing check pass on the repo's default branch and open a pull request with the fix. Read context main_log for the job's log; fix_main.suspects are the roots merged since it was last green.",
        ),
        WorkKind::UpdateBranch => Some(
            "Update branch: merge the default branch into the root's pull request, resolve the conflicts keeping the intent of both sides, and push to that request. Name in your report every hunk where you had to choose one behaviour over another. Read context branch_conflict for the request's state.",
        ),
        WorkKind::SpecUpdate => Some(
            "Spec update: edit the feature's spec so it says what ruling `ruling` decided, and open a pull request for a person to review and merge. Read context ruling for its text and spec for the file. Do not publish the spec; a person does.",
        ),
        WorkKind::Rework => Some(
            "Rework: a ruling or a person made the item it sits beside stale. Redo that item's work to match the current rulings, and push to its pull request. Read context ruling (or marked) for what changed, replaced for the ruling it replaced, and so_far for where the item had got to.",
        ),
        WorkKind::Retro => Some(
            "Retro: the repo in retro.target kept failing. Read each signal with work_context (one entry per signal, retro.signals says what each is), find the one cause behind most of them, and propose with work_retro_propose the smallest rules text, rules check or procedure edit that would have prevented them, citing the signals. A person accepts or rejects it. If no shared cause stands out, complete without a proposal.",
        ),
        WorkKind::Architecture => Some(
            "Architecture: bring the repo in architecture.target's architecture/ files in line with its code at its default branch. With no files (reason missing), run `kbl-tool arch draft --scip index.scip` from a SCIP index of the checkout and write it to architecture/, then say what each part is for and split the large ones into components. Otherwise run `kbl-tool arch check` and `kbl-tool arch calls` and fix what they name. Change only files under architecture/, keep `arch check` passing, and open a pull request for a person to review. If nothing has drifted, complete without one.",
        ),
        WorkKind::Analysis => Some(
            "Analysis: map the feature's docs. Read them with work_docs, then propose with work_propose_link which docs each item changes or reads (item_doc), which item must wait for which (edge), files that should be linked (doc), how two docs relate (doc_rel) and the code symbols an item will change (item_code). Each proposal binds nothing until a person accepts it, so give a short plain reason and the docs it rests on. Flowcharts go in a pull request that adds Mermaid files. Do not edit docs or link anything yourself.",
        ),
        _ => None,
    }
}

/// What a verify item is for. Its scenarios are holdouts: the author never read them.
const VERIFY_PURPOSE: &str = "Verify: run each holdout acceptance scenario against the head in verify.head of the root's pull request. Read them with work_scenarios and record passed, failed or unknown for each with work_scenario_result. Never copy a scenario's text anywhere the author can read: not into a note, a context entry, a comment or the pull request.";

/// What a check review is for: one concern, the paths it matched, nothing else.
const CHECK_PURPOSE: &str = "Review check: read the root's pull request for the one concern in check.text, starting from the changed paths in check.paths (all of the request when check.truncated). Record each problem with work_finding: fix for what this request must change, defer for what is out of its scope. Leave everything outside the check to the first and final reviews. Complete with no findings if the request meets the check.";

/// What a fix whose head was green before the default branch moved adds to its purpose.
const SEMANTIC_CONFLICT: &str = " Semantic conflict: the head was green before the default branch moved, so look first at what the default branch changed since.";

/// What a `fix_check` for a flake suspect adds to its purpose (format 48).
const FLAKE_SUSPECT: &str = " Flake suspect: this check has failed and then passed on the same commit before. Re-run the failed check once before changing code. If it passes, write that in a progress note and finish without a change; if it fails again, fix it as usual.";

/// What a fix a person asked for with a note adds to its purpose (format 64).
const ASKED: &str = " A person asked for this fix: read their note in context asked first.";

/// What a `fix_check` with no recorded failure adds to its purpose: a person
/// asked for it before ingest could report the check (format 64).
const NO_LOG: &str = " No log of this failure is recorded, so there is no context check_log: open the failed job at fix_check.url, or the checks of the request's head commit.";

/// What a `fix_check` opened for a failed run is for.
const RUN_FIX_PURPOSE: &str = "Fix run: make the workflow run in fix_run pass, pushing to the root's pull request. Read context run-failure for its failing jobs. To show it passes, start the workflow again and complete with that run's link in `runs`.";

/// What an `update_branch` opened because the default branch went green adds to its purpose.
const MAIN_GREEN: &str = " The default branch is green again after a break this request's check inherited from it: merge it in so the check runs on the fix. If the check still fails after that, it is the request's own failure and becomes fix work.";

/// `purpose` for `item`, with the semantic conflict or green-main note where it applies.
fn purpose_of(item: &kbl_core::work_fold::Item) -> Option<String> {
    // A `split` the fold opened for a published spec reads the spec; any other split is an agent's own.
    if item.work == WorkKind::Split && item.context.keys().any(|k| k.as_str() == "published") {
        return Some(
            "Split the feature: read the spec file at the commit in context published, then post `split` children with work_post, one per piece of work, with dependencies where one needs another. You may not publish the spec or create a feature."
                .to_owned(),
        );
    }
    if item.verify.is_some() {
        return Some(VERIFY_PURPOSE.to_owned());
    }
    if item.check.is_some() {
        return Some(CHECK_PURPOSE.to_owned());
    }
    if item.fix_run.is_some() {
        return Some(RUN_FIX_PURPOSE.to_owned());
    }
    let p = purpose(item.work)?;
    let semantic = item.fix_check.as_ref().is_some_and(|f| f.semantic_conflict);
    let main_green = item.update_branch.as_ref().is_some_and(|u| u.main_green);
    let suspect = item.fix_check.as_ref().is_some_and(|f| f.flips > 0);
    let mut out = if semantic {
        format!("{p}{SEMANTIC_CONFLICT}")
    } else if main_green {
        format!("{p}{MAIN_GREEN}")
    } else {
        p.to_owned()
    };
    if suspect {
        out.push_str(FLAKE_SUSPECT);
    }
    let holds = |entry: &str| item.context.keys().any(|k| k.as_str() == entry);
    if item.fix_check.is_some() && !holds("check_log") {
        out.push_str(NO_LOG);
    }
    if (item.fix_check.is_some() || item.fix_main.is_some()) && holds("asked") {
        out.push_str(ASKED);
    }
    Some(out)
}

fn claimed(core: &Core, delivery: &Delivery, resumed: bool) -> Value {
    let state = &core.state;
    let item = state.items.get(&delivery.item);
    // A review reads its root's request. A fix a review asked for lands on that
    // request's branch, so its author goes on from there.
    let owner = item
        .filter(|i| {
            i.review.is_some()
                || i.finding.is_some()
                || i.fix_check.is_some()
                || i.update_branch.is_some()
        })
        .and_then(|i| i.parent.as_ref())
        .and_then(|p| state.items.get(p))
        // A failed run's fix pushes to the root's request, however deep it sits.
        .or_else(|| {
            item.filter(|i| i.fix_run.is_some())
                .and_then(|i| state.items.get(&i.root))
        });
    let pr_branch = match owner {
        Some(root) => kbl_core::work::pr_branch(&root.id),
        None => kbl_core::work::pr_branch(&delivery.item),
    };
    let mut reply = json!({
        "claimed": true,
        "resumed": resumed,
        "attempt": delivery.attempt,
        // The `claimed` record's offset.
        "offset": core.recall.claimed(&delivery.item, delivery.attempt),
        "item": {
            "id": delivery.item,
            "title": item.map(|i| i.title.as_str()),
            "work": item.map(|i| i.work),
            "tier": item.and_then(|i| i.tier),
            "parent": item.and_then(|i| i.parent.as_ref()),
            "root": item.map(|i| &i.root),
            "branch": item.and_then(|i| i.branch.as_ref()),
            // The head branch to open the pull request from; it links the request to this item.
            "pr_branch": pr_branch,
            "pr": owner.or(item).and_then(|i| i.pr.as_ref()),
            "review": item.and_then(|i| i.review.as_ref()),
            // The head and scenarios version a verify item runs; the text is
            // read with `work_scenarios`.
            "verify": item.and_then(|i| i.verify.as_ref()),
            // The concern a check review reads for and the paths it matched.
            "check": item.and_then(|i| i.check.as_ref()),
            "finding": item.and_then(|i| i.finding),
            // The failed check to make pass; its log excerpt is context `check_log`.
            "fix_check": item.and_then(|i| i.fix_check.as_ref()),
            // The failed run to make pass; its jobs are context `run-failure`.
            "fix_run": item.and_then(|i| i.fix_run.as_ref()),
            // The red default branch to make green; its log excerpt is context `main_log`.
            "fix_main": item.and_then(|i| i.fix_main.as_ref()),
            // The conflicting request to bring up to date; its state is context `branch_conflict`.
            "update_branch": item.and_then(|i| i.update_branch.as_ref()),
            // The stale item to redo.
            "rework_of": item.and_then(|i| i.rework_of.as_ref()),
            // The repo a retro is for and the signals it reads; their records
            // are its context entries.
            "retro": item.and_then(|i| i.retro.as_ref()).map(|r| json!({
                "target": r.target,
                "signals": r.signals,
                "count": r.count,
                "threshold": r.threshold,
            })),
            // The repo whose architecture files to draft or bring up to
            // date, why the pass opened and the head it opened for.
            "architecture": item.and_then(|i| i.architecture.as_ref()),
            "context": item.map(|i| i.context.keys().collect::<Vec<_>>()),
            "purpose": item.and_then(purpose_of),
        },
        "deadline_ms": item.and_then(|i| i.hold.as_ref()).map(|h| h.deadline_ms),
        // Read-only for the agent: only a person's `rules_set` changes it.
        "rules": state.rules_for(&delivery.item),
        "target": tools::nearest_target(state, &delivery.item),
        "loop": LOOP_AFTER_CLAIM,
    });
    // An item under a feature carries the ruling set it is built on, inline.
    if let Some(feature) = features::feature_block(state, &delivery.item) {
        reply["feature"] = feature;
        reply["rulings_version"] = json!(item.and_then(|i| i.rulings_built_on));
    }
    reply
}

/// Tells the holder of `item`, on any answer about it, whether the ruling set
/// of the feature above moved past the version its work is built on: the
/// version now, the one built on, and `rulings_moved` when they differ. Only
/// versions: no ruling text and no proposal, so nothing unapproved reaches
/// the holder and nothing about its work changes. `always` also gives the
/// versions when nothing moved, as the claim's extension always has.
pub(crate) fn rulings_said(state: &State, item: &ItemId, reply: &mut Value, always: bool) {
    let Some(now) = state.rulings_version_of(item) else {
        return;
    };
    let built_on = state.items.get(item).and_then(|i| i.rulings_built_on);
    let moved = built_on != Some(now);
    if always || moved {
        reply["rulings_version"] = json!(now);
        reply["built_on"] = json!(built_on);
    }
    if moved {
        reply["rulings_moved"] = json!(true);
    }
}

impl<B: Broker> Tracker<B> {
    /// A claim's reply with the parts of the repo's architecture map the work
    /// is in, named at the end of its purpose. The full slice is in
    /// `work_context`. Nothing is added when the repo has no map.
    async fn with_parts(&self, mut reply: Value, item: &ItemId) -> Value {
        let Some(slice) = self.architecture_slice(item).await else {
            return reply;
        };
        if let Some(line) = slice.purpose_line() {
            let purpose = match reply["item"]["purpose"].as_str() {
                Some(p) => format!("{p}{line}"),
                None => line.trim_start().to_owned(),
            };
            reply["item"]["purpose"] = json!(purpose);
        }
        reply["item"]["parts"] = slice.parts();
        reply
    }
}

fn with_warning(mut reply: Value, warning: Option<String>) -> Value {
    if let Some(w) = warning {
        reply["warning"] = w.into();
    }
    reply
}

fn agent_key(agent: &AgentName) -> Key {
    Key::new(agent.as_str()).expect("an agent name is a key")
}

/// Microseconds, so a restarted tracker's stamps start past the old one's.
fn now_micros() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64)
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

mod tools;

pub(crate) use tools::{Decide, NewFinding, Post, Prereq, Reply, TriageAnswer};

#[cfg(test)]
mod tests;
