//! Architecture history (format 58). The tracker keeps one tree per repo, the
//! latest read; each read whose tree differs from the last also goes on the
//! log as `architecture_changed`, with what changed. The fold keeps, per
//! repo, the digest of the tree its records end at, so a record must start
//! from it, and a short list of the changes with their counts and the roots
//! merged in the repo since the change before. The full deltas stay on the
//! log and are read by offset.

use serde::{Deserialize, Serialize};

use super::{Reject, State};
use crate::architecture::{DeltaCounts, MAX_DELTA_ENTRIES};
use crate::names::ItemId;
use crate::work::{Actor, MAX_MAIN_REPOS, MAX_PR_REF, Target, WorkLogged};

/// Changes a repo keeps in the fold; older ones stay on the log.
pub const MAX_ARCHITECTURE_CHANGES: usize = 200;
/// Roots one change names as the merges it may carry.
pub const MAX_CHANGE_ROOTS: usize = 50;
/// The longest digest a record takes.
const MAX_DIGEST: usize = 100;

/// One change to a repo's architecture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureChange {
    /// The offset of its `architecture_changed`, where the delta is.
    pub at: u64,
    pub at_ms: u64,
    pub commit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    pub counts: DeltaCounts,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// Roots merged in the repo after the change before this one and before
    /// this one: the merges it may carry. A window, not proof; a change with
    /// none came from a push no root made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<ItemId>,
    /// The commit's time, for a backfilled change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed_ms: Option<u64>,
    /// A person sent it from the repo's git history (format 59).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub backfill: bool,
}

/// A repo's architecture history: the tree its records end at and its last
/// changes, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchitectureHistory {
    pub target: Target,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    /// Changes ever recorded, kept or not.
    pub count: u32,
    pub changes: Vec<ArchitectureChange>,
    /// Roots merged in the repo since the last change, oldest first; the
    /// next change names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merged: Vec<ItemId>,
}

impl ArchitectureHistory {
    /// Whether a change from ingest's reads has gone on; a backfill is
    /// refused from then on. Backfills only go before live changes, so the
    /// newest change says, kept or not.
    pub fn live(&self) -> bool {
        self.changes.last().is_some_and(|c| !c.backfill)
    }
}

fn commit_ok(c: &str) -> bool {
    c.len() == 40 && c.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl State {
    /// A repo's architecture history, if it has one.
    pub fn architecture_history(&self, target: &Target) -> Option<&ArchitectureHistory> {
        self.architecture_histories
            .iter()
            .find(|h| h.target == *target)
    }

    /// Folds `architecture_changed`. Every check runs before the first change.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn architecture_changed(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        target: &Target,
        commit: &str,
        (committed_ms, backfill): (Option<u64>, bool),
        from_digest: Option<&str>,
        digest: Option<&str>,
        delta: &crate::architecture::Delta,
    ) -> Result<(), Reject> {
        // Ingest's reads come through the tracker; a backfill is a person's.
        let by = if backfill {
            Actor::Person
        } else {
            Actor::Tracker
        };
        if rec.actor != by {
            return Err(Reject::ActorNotAllowed);
        }
        if target.source.is_empty() || target.repo.is_empty() || commit.is_empty() {
            return Err(Reject::MissingField);
        }
        if target.source.len() > MAX_PR_REF
            || target.repo.len() > MAX_PR_REF
            || from_digest.is_some_and(|d| d.is_empty() || d.len() > MAX_DIGEST)
            || digest.is_some_and(|d| d.is_empty() || d.len() > MAX_DIGEST)
            || delta.listed() > MAX_DELTA_ENTRIES
        {
            return Err(Reject::TooLong);
        }
        if !commit_ok(commit) {
            return Err(Reject::BadArchitecture);
        }
        let at = self
            .architecture_histories
            .iter()
            .position(|h| h.target == *target);
        // A backfill goes before the repo's first live change, never after,
        // so the history reads in commit order.
        if backfill && at.is_some_and(|i| self.architecture_histories[i].live()) {
            return Err(Reject::HistoryStarted);
        }
        let current = at.and_then(|i| self.architecture_histories[i].digest.as_deref());
        if current == digest && at.is_some() {
            return Err(Reject::Duplicate);
        }
        if current != from_digest {
            return Err(Reject::StaleTree);
        }
        if at.is_none() && self.architecture_histories.len() >= MAX_MAIN_REPOS {
            return Err(Reject::LimitReached);
        }
        // The first record is the baseline: it carries no merges, and none
        // were collected before the repo had a history.
        let roots = match at {
            Some(i) if !backfill => std::mem::take(&mut self.architecture_histories[i].merged),
            _ => Vec::new(),
        };
        let change = ArchitectureChange {
            at: offset,
            at_ms: rec.at_ms,
            commit: commit.to_owned(),
            digest: digest.map(str::to_owned),
            counts: delta.counts,
            truncated: delta.truncated,
            roots,
            committed_ms,
            backfill,
        };
        let i = match at {
            Some(i) => i,
            None => {
                self.architecture_histories.push(ArchitectureHistory {
                    target: target.clone(),
                    digest: None,
                    count: 0,
                    changes: Vec::new(),
                    merged: Vec::new(),
                });
                self.architecture_histories.len() - 1
            }
        };
        let h = &mut self.architecture_histories[i];
        h.digest = digest.map(str::to_owned);
        h.count = h.count.saturating_add(1);
        h.changes.push(change);
        if h.changes.len() > MAX_ARCHITECTURE_CHANGES {
            h.changes.remove(0);
        }
        Ok(())
    }

    /// Notes a merge of `item` for the next change of its repo's history.
    /// A repo with no history yet collects nothing: its first change is the
    /// baseline.
    pub(super) fn architecture_merged(&mut self, item: &ItemId) {
        let Some(target) = self.items.get(item).and_then(|it| it.target.clone()) else {
            return;
        };
        let Some(h) = self
            .architecture_histories
            .iter_mut()
            .find(|h| h.target == target)
        else {
            return;
        };
        if h.merged.len() < MAX_CHANGE_ROOTS && !h.merged.contains(item) {
            h.merged.push(item.clone());
        }
    }
}
