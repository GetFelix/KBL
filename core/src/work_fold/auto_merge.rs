//! Auto-merge for the low lane (format 57). Risk lanes sort requests into
//! low, medium and high; the shadow gate counts low-lane merges a lane-based
//! merge would have taken and whether any disagreed. Once a repo's gate is
//! open, a person may turn auto-merge on for it: a low-lane request that is
//! `merge_ready` then merges without a person. The tracker records that it is
//! merging (`auto_merge_started`) before it asks the forge to merge that exact
//! head, and the fold takes the record only when the request is due.
//!
//! The kill switch is in the fold too: a revert or a rollback of an
//! auto-merged root, or a red default branch whose only suspect it is, turns
//! auto-merge off for the repo and stops its line, so a person looks before
//! anything else lands. Turning it on again is a person's choice.

use serde::{Deserialize, Serialize};

use super::{LineCause, Reject, State};
use crate::names::ItemId;
use crate::work::{Actor, Lane, MAX_HEAD, MAX_PR_REF, PrPhase, Target, WorkLogged};

/// Why the kill switch turned a repo's auto-merge off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TripWhy {
    Reverted,
    RolledBack,
    BrokeMain,
    /// A person confirmed it caused an incident (format 60).
    Incident,
}

impl TripWhy {
    fn words(self) -> &'static str {
        match self {
            TripWhy::Reverted => "was reverted",
            TripWhy::RolledBack => "was rolled back",
            TripWhy::BrokeMain => "turned the default branch red",
            TripWhy::Incident => "caused an incident",
        }
    }
}

/// The kill switch's trip: when, which auto-merged root and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trip {
    pub at: u64,
    pub at_ms: u64,
    pub item: ItemId,
    pub why: TripWhy,
}

/// A repo's auto-merge: whether it is on, the lane rules it was turned on
/// under, and the kill switch's last trip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoMerge {
    pub target: Target,
    pub on: bool,
    /// The offset of the `auto_merge_set` that turned it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    /// The repo's lane rules version when it was turned on. New rules stop
    /// merges until a person turns it on again under them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tripped: Option<Trip>,
}

/// On a root: the head the tracker started merging by its lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoMergeNote {
    pub pr: String,
    pub head: String,
    pub at: u64,
    pub at_ms: u64,
}

impl State {
    /// A repo's auto-merge, if a person ever set it.
    pub fn auto_merge(&self, target: &Target) -> Option<&AutoMerge> {
        self.auto_merges.iter().find(|a| a.target == *target)
    }

    /// Folds `auto_merge_set`. Every check runs before the first change.
    pub(super) fn auto_merge_set(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        target: &Target,
        on: bool,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        if target.source.is_empty() || target.repo.is_empty() {
            return Err(Reject::MissingField);
        }
        if target.source.len() > MAX_PR_REF || target.repo.len() > MAX_PR_REF {
            return Err(Reject::TooLong);
        }
        let now = self.auto_merge(target).is_some_and(|a| a.on);
        if now == on {
            return Err(Reject::NoChange);
        }
        let rules = if on {
            let gate = self.lane_gate(target).ok_or(Reject::GateClosed)?;
            if !gate.open {
                return Err(Reject::GateClosed);
            }
            Some(gate.version)
        } else {
            None
        };
        let i = match self.auto_merges.iter().position(|a| a.target == *target) {
            Some(i) => i,
            None if self.auto_merges.len() >= crate::work::MAX_MAIN_REPOS => {
                return Err(Reject::LimitReached);
            }
            None => {
                self.auto_merges.push(AutoMerge {
                    target: target.clone(),
                    on: false,
                    since: None,
                    rules: None,
                    tripped: None,
                });
                self.auto_merges.len() - 1
            }
        };
        let a = &mut self.auto_merges[i];
        a.on = on;
        if on {
            a.since = Some(offset);
            a.rules = rules;
            a.tripped = None;
        }
        Ok(())
    }

    /// The request and head a lane-based merge would merge `root` at now, if
    /// it would: the root is open with its request open, low and
    /// `merge_ready`, its repo has auto-merge on under the rules in force,
    /// and its line runs. `true` once the tracker recorded that it started
    /// merging that head, so a merge the forge did not finish is asked again.
    pub fn auto_merge_ready(&self, root: &ItemId) -> Option<(String, String, bool)> {
        let it = self.items.get(root)?;
        if it.parent.is_some() || it.closed.is_some() || !it.runs_passed() {
            return None;
        }
        let status = it.pr_status.as_ref()?;
        if status.phase != PrPhase::Open {
            return None;
        }
        let view = self.lane(root)?;
        if view.lane != Lane::Low || !view.would_merge || view.pr != status.pr {
            return None;
        }
        let head = view.head.clone()?;
        let target = it.target.as_ref()?;
        let a = self.auto_merge(target)?;
        if !a.on || a.rules.is_none() || a.rules != view.rules {
            return None;
        }
        if self.line(target).is_some_and(|l| l.stop.is_some()) {
            return None;
        }
        let started = it
            .auto_merge
            .as_ref()
            .is_some_and(|n| n.pr == view.pr && n.head == head);
        Some((view.pr, head, started))
    }

    /// The request and head a lane-based merge would merge `root` at now, if
    /// it would and the tracker has not yet started merging that head.
    pub fn auto_merge_due(&self, root: &ItemId) -> Option<(String, String)> {
        match self.auto_merge_ready(root)? {
            (pr, head, false) => Some((pr, head)),
            _ => None,
        }
    }

    /// Roots a lane-based merge would merge now, with the request and head.
    pub fn auto_merges_due(&self) -> Vec<(ItemId, String, String)> {
        self.items
            .keys()
            .filter_map(|id| {
                let (pr, head) = self.auto_merge_due(id)?;
                Some((id.clone(), pr, head))
            })
            .collect()
    }

    /// Folds `auto_merge_started`: the tracker's, for a root that is due on
    /// that request and head.
    pub(super) fn auto_merge_started(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        pr: &str,
        head: &str,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Tracker {
            return Err(Reject::ActorNotAllowed);
        }
        if pr.is_empty() || head.is_empty() {
            return Err(Reject::MissingField);
        }
        if pr.len() > MAX_PR_REF || head.len() > MAX_HEAD {
            return Err(Reject::TooLong);
        }
        let it = self.item(item)?;
        if it
            .auto_merge
            .as_ref()
            .is_some_and(|n| n.pr == pr && n.head == head)
        {
            return Err(Reject::Duplicate);
        }
        match self.auto_merge_due(item) {
            Some((p, h)) if p == pr && h == head => {}
            _ => return Err(Reject::NotDueToMerge),
        }
        self.item_mut(item)?.auto_merge = Some(AutoMergeNote {
            pr: pr.to_owned(),
            head: head.to_owned(),
            at: offset,
            at_ms: rec.at_ms,
        });
        Ok(())
    }

    /// Whether `root` merged by its lane: the tracker started merging the
    /// request it merged as, on the head the lane read at merge.
    pub fn auto_merged(&self, root: &ItemId) -> bool {
        let Some(it) = self.items.get(root) else {
            return false;
        };
        match (&it.auto_merge, &it.lane_at_merge) {
            (Some(n), Some(o)) => n.pr == o.pr && o.head.as_deref() == Some(n.head.as_str()),
            _ => false,
        }
    }

    /// The kill switch: an auto-merged `root` was reverted, rolled back or
    /// turned the default branch red. Its repo's auto-merge goes off and the
    /// repo's line stops. Part of folding the record that showed it.
    pub(super) fn trip_auto_merge(&mut self, offset: u64, at_ms: u64, root: &ItemId, why: TripWhy) {
        if !self.auto_merged(root) {
            return;
        }
        let Some(target) = self.items.get(root).and_then(|r| r.target.clone()) else {
            return;
        };
        let Some(a) = self.auto_merges.iter_mut().find(|a| a.target == target) else {
            return;
        };
        if !a.on {
            return;
        }
        a.on = false;
        a.tripped = Some(Trip {
            at: offset,
            at_ms,
            item: root.clone(),
            why,
        });
        let title = self
            .items
            .get(root)
            .map(|r| r.title.clone())
            .unwrap_or_default();
        let reason = format!(
            "Auto-merge turned itself off: \"{title}\" {} after it merged by its lane.",
            why.words()
        );
        self.stop_line(offset, at_ms, &target, LineCause::KillSwitch, reason, None);
    }
}
