//! Policy replay: what a repo's past would have looked like under candidate
//! lane rules (docs/work-tracker.md#replaying-a-policy).
//!
//! Lane rules are read on every read of a root's lane and nowhere else, so
//! folding the log a second time with the candidate in force over any
//! `lanes_set` changes only the lanes, `lane_at_merge`, and what reads them:
//! the gate, the auto-merges due, and the baselines. The replay folds twice
//! and compares. It writes nothing.

use serde::Serialize;

use crate::names::ItemId;
use crate::work::{Lane, LaneRule, Target, WorkLogged};
use crate::work_fold::{LaneGate, LaneRules, Reject, State, check_lane_rules, fold};

/// The most rows one section of a replay lists; its counts stay whole.
pub const MAX_REPLAY_ROWS: usize = 500;

/// A root's lane and whether a lane-based merge would have taken it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Judged {
    pub lane: Lane,
    pub would_merge: bool,
}

/// A root whose lane or would-merge differs under the candidate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Changed {
    pub item: ItemId,
    pub title: String,
    pub pr: String,
    /// When it merged; none for an open root.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merged_ms: Option<u64>,
    pub now: Judged,
    pub candidate: Judged,
}

/// What happened to the merges one set of rules would have auto-merged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct WouldMerge {
    pub merged: u64,
    pub reverted: u64,
    pub rolled_back: u64,
    /// Merges with any disagreement signal, reverts and rollbacks included.
    pub disagreed: u64,
}

/// The two folds' counts of refused records, which should match; a
/// difference means the candidate changed what a record was judged against,
/// such as an auto-merge the candidate would not have allowed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Refused {
    pub now: usize,
    pub candidate: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LaneReplay {
    pub target: Target,
    pub from_ms: u64,
    pub to_ms: u64,
    /// Merged roots of the repo in the window.
    pub merged: u64,
    /// Under the rules in force then, and under the candidate.
    pub would_merge_now: WouldMerge,
    pub would_merge_candidate: WouldMerge,
    /// Merged roots in the window whose lane or would-merge differs, newest
    /// first, at most [`MAX_REPLAY_ROWS`], and how many in all.
    pub changed_merged: Vec<Changed>,
    pub changed_merged_count: usize,
    /// Open roots whose lane now differs, at most [`MAX_REPLAY_ROWS`].
    pub changed_open: Vec<Changed>,
    pub changed_open_count: usize,
    /// The repo's gate for a lane-based merge under each.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_now: Option<LaneGate>,
    pub gate_candidate: LaneGate,
    /// The first auto-merge in the window, if one happened: from it on the
    /// past is not a pure counterfactual, since a merge happened or did not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_auto_merge_ms: Option<u64>,
    pub refused: Refused,
}

/// The candidate as the fold would keep it, or the fold's reason for refusing
/// it. An empty list is refused: there is nothing to replay.
pub fn lane_candidate(
    target: &Target,
    rules: &[LaneRule],
    default: Option<Lane>,
) -> Result<LaneRules, Reject> {
    let kept = check_lane_rules(target, rules)?;
    if kept.is_empty() {
        return Err(Reject::BadLane);
    }
    Ok(LaneRules {
        target: target.clone(),
        rules: kept,
        default: default.unwrap_or(Lane::High),
        // No offset holds it; the highest says it is newer than any.
        version: u64::MAX,
    })
}

/// The merge time from which the last `n` merged roots of `target` count.
pub fn last_merges_from(log: &[(u64, WorkLogged)], target: &Target, n: usize) -> Option<u64> {
    let s = fold(log);
    let mut at: Vec<u64> = s
        .items
        .values()
        .filter(|it| it.target.as_ref() == Some(target))
        .filter_map(|it| it.lane_at_merge.as_ref().map(|o| o.at_ms))
        .collect();
    at.sort_unstable_by(|a, b| b.cmp(a));
    at.get(n.saturating_sub(1)).or(at.last()).copied()
}

fn would_merge(s: &State, target: &Target, from_ms: u64, to_ms: u64) -> WouldMerge {
    let mut out = WouldMerge::default();
    for it in s.items.values() {
        let Some(o) = &it.lane_at_merge else { continue };
        if it.target.as_ref() != Some(target) || !o.would_merge {
            continue;
        }
        if !(from_ms..to_ms).contains(&o.at_ms) {
            continue;
        }
        out.merged += 1;
        let d = s.disagreement(&it.id).unwrap_or_default();
        out.reverted += u64::from(d.reverted);
        out.rolled_back += u64::from(d.rolled_back);
        out.disagreed += u64::from(d.any());
    }
    out
}

/// Replays `log` with `candidate` in force for its repo, over the merges in
/// `from_ms..to_ms`.
pub fn replay_lanes(
    log: &[(u64, WorkLogged)],
    candidate: LaneRules,
    from_ms: u64,
    to_ms: u64,
) -> LaneReplay {
    let target = candidate.target.clone();
    let now = fold(log);
    let mut with = State::default();
    with.with_lane_candidate(candidate);
    for (offset, rec) in log {
        with.apply(*offset, rec);
    }
    let mut changed_merged: Vec<Changed> = Vec::new();
    let mut changed_open: Vec<Changed> = Vec::new();
    let mut merged = 0;
    let mut first_auto_merge_ms: Option<u64> = None;
    for (id, it) in &now.items {
        if it.target.as_ref() != Some(&target) || it.parent.is_some() {
            continue;
        }
        if let Some(n) = it.auto_merge.as_ref().map(|a| a.at_ms)
            && (from_ms..to_ms).contains(&n)
        {
            first_auto_merge_ms = Some(first_auto_merge_ms.map_or(n, |f| f.min(n)));
        }
        let other = with.items.get(id);
        match (
            &it.lane_at_merge,
            other.and_then(|o| o.lane_at_merge.as_ref()),
        ) {
            (Some(a), Some(b)) if (from_ms..to_ms).contains(&a.at_ms) => {
                merged += 1;
                if a.lane != b.lane || a.would_merge != b.would_merge {
                    changed_merged.push(Changed {
                        item: id.clone(),
                        title: it.title.clone(),
                        pr: a.pr.clone(),
                        merged_ms: Some(a.at_ms),
                        now: Judged {
                            lane: a.lane,
                            would_merge: a.would_merge,
                        },
                        candidate: Judged {
                            lane: b.lane,
                            would_merge: b.would_merge,
                        },
                    });
                }
            }
            (None, _) if it.closed.is_none() => {
                let (Some(a), Some(b)) = (now.lane(id), with.lane(id)) else {
                    continue;
                };
                if a.lane != b.lane || a.would_merge != b.would_merge {
                    changed_open.push(Changed {
                        item: id.clone(),
                        title: it.title.clone(),
                        pr: a.pr.clone(),
                        merged_ms: None,
                        now: Judged {
                            lane: a.lane,
                            would_merge: a.would_merge,
                        },
                        candidate: Judged {
                            lane: b.lane,
                            would_merge: b.would_merge,
                        },
                    });
                }
            }
            _ => {}
        }
    }
    changed_merged.sort_by(|a, b| (b.merged_ms, &b.item).cmp(&(a.merged_ms, &a.item)));
    let (changed_merged_count, changed_open_count) = (changed_merged.len(), changed_open.len());
    changed_merged.truncate(MAX_REPLAY_ROWS);
    changed_open.truncate(MAX_REPLAY_ROWS);
    LaneReplay {
        from_ms,
        to_ms,
        merged,
        would_merge_now: would_merge(&now, &target, from_ms, to_ms),
        would_merge_candidate: would_merge(&with, &target, from_ms, to_ms),
        changed_merged,
        changed_merged_count,
        changed_open,
        changed_open_count,
        gate_now: now.lane_gate(&target),
        gate_candidate: with
            .lane_gate(&target)
            .expect("the candidate gives the repo rules"),
        first_auto_merge_ms,
        refused: Refused {
            now: now.rejections.len(),
            candidate: with.rejections.len(),
        },
        target,
    }
}

#[cfg(test)]
mod tests;
