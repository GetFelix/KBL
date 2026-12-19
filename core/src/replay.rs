//! Policy replay: what a repo's past would have looked like under candidate
//! lane rules or review checks (docs/work-tracker.md#replaying-a-policy).
//!
//! Lane rules are read on every read of a root's lane and nowhere else, so
//! folding the log a second time with the candidate in force over any
//! `lanes_set` changes only the lanes, `lane_at_merge`, and what reads them:
//! the gate, the auto-merges due, and the baselines. The replay folds twice
//! and compares. It writes nothing.
//!
//! Review checks open items, so a second fold with other checks would open
//! reviews nobody worked and refuse the records of the ones that never
//! opened. They are matched instead: the real fold is stepped, and at each
//! `pr_changes` the candidate's checks are matched against the request's
//! changed paths, with the same matching the fold opens check reviews by.

use serde::Serialize;

use std::collections::{BTreeMap, BTreeSet};

use crate::names::ItemId;
use crate::work::{
    Lane, LaneRule, ReviewCheck, ReviewPass, Target, WorkKind, WorkLogged, WorkRecord,
};
use crate::work_fold::{
    LaneGate, LaneRules, Reject, State, check_lane_rules, check_matches, check_review_checks, fold,
};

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

/// One request a check would have reviewed, or did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckRequest {
    pub root: ItemId,
    pub title: String,
    pub pr: String,
    /// For a dropped check: the fix items its review of this request raised.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fixes: Vec<ItemId>,
}

/// What one check name would have changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckChange {
    pub name: String,
    /// Requests the candidate's check would have reviewed and no check of
    /// that name did, at most [`MAX_REPLAY_ROWS`], and how many in all.
    pub added: Vec<CheckRequest>,
    pub added_count: usize,
    /// Requests a check of that name reviewed that the candidate would not
    /// have, with what those reviews raised.
    pub dropped: Vec<CheckRequest>,
    pub dropped_count: usize,
    /// The fix items the dropped reviews raised, in all.
    pub dropped_fixes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckReplay {
    pub target: Target,
    pub from_ms: u64,
    pub to_ms: u64,
    /// Requests whose changes ingest recorded in the window.
    pub requests: u64,
    /// By check name; a name with nothing added or dropped is left out.
    pub checks: Vec<CheckChange>,
}

/// The candidate checks as the fold would keep them, or the fold's reason.
pub fn checks_candidate(
    target: &Target,
    checks: &[ReviewCheck],
) -> Result<Vec<ReviewCheck>, Reject> {
    let kept = check_review_checks(target, checks)?;
    if kept.is_empty() {
        return Err(Reject::BadReviewCheck);
    }
    Ok(kept)
}

/// Replays `candidate` review checks for `target` over the requests whose
/// changes were recorded in `from_ms..to_ms`.
pub fn replay_checks(
    log: &[(u64, WorkLogged)],
    target: &Target,
    candidate: &[ReviewCheck],
    from_ms: u64,
    to_ms: u64,
) -> CheckReplay {
    // (root, request) -> the candidate's check names that matched any of
    // the request's recorded changes in the window.
    let mut would: BTreeMap<(ItemId, String), BTreeSet<String>> = BTreeMap::new();
    let mut s = State::default();
    for (offset, rec) in log {
        s.apply(*offset, rec);
        let WorkRecord::PrChanges { item, .. } = &rec.record else {
            continue;
        };
        if !(from_ms..to_ms).contains(&rec.at_ms) {
            continue;
        }
        let Some(r) = s.items.get(item) else { continue };
        let (Some(changes), Some(t)) = (&r.changes, &r.target) else {
            continue;
        };
        if t != target || r.parent.is_some() || changes.at != *offset {
            continue;
        }
        let names = would.entry((item.clone(), changes.pr.clone())).or_default();
        for c in candidate {
            if check_matches(c, changes).is_some() {
                names.insert(c.name.clone());
            }
        }
    }
    // What did open: each request's check reviews by name, with the fix
    // items their findings raised.
    let mut did: BTreeMap<(ItemId, String), BTreeMap<String, Vec<ItemId>>> = BTreeMap::new();
    for key in would.keys() {
        let Some(r) = s.items.get(&key.0) else {
            continue;
        };
        let by_name = did.entry(key.clone()).or_default();
        for c in &r.children {
            let Some(it) = s.items.get(c) else { continue };
            let (Some(spec), Some(brief)) = (&it.review, &it.check) else {
                continue;
            };
            if spec.pass != ReviewPass::Check || spec.pr != key.1 {
                continue;
            }
            let fixes: Vec<ItemId> = r
                .children
                .iter()
                .filter_map(|f| s.items.get(f))
                .filter(|f| {
                    f.work == WorkKind::Fix && f.finding.is_some_and(|o| it.findings.contains(&o))
                })
                .map(|f| f.id.clone())
                .collect();
            by_name.entry(brief.name.clone()).or_default().extend(fixes);
        }
    }
    let mut changes: BTreeMap<String, CheckChange> = BTreeMap::new();
    let entry = |changes: &mut BTreeMap<String, CheckChange>, name: &str| {
        changes
            .entry(name.to_owned())
            .or_insert_with(|| CheckChange {
                name: name.to_owned(),
                added: Vec::new(),
                added_count: 0,
                dropped: Vec::new(),
                dropped_count: 0,
                dropped_fixes: 0,
            })
            .clone()
    };
    for (key, names) in &would {
        let title = s
            .items
            .get(&key.0)
            .map(|r| r.title.clone())
            .unwrap_or_default();
        let opened = did.get(key).cloned().unwrap_or_default();
        let request = |fixes: Vec<ItemId>| CheckRequest {
            root: key.0.clone(),
            title: title.clone(),
            pr: key.1.clone(),
            fixes,
        };
        for name in names.iter().filter(|n| !opened.contains_key(*n)) {
            let mut c = entry(&mut changes, name);
            c.added_count += 1;
            if c.added.len() < MAX_REPLAY_ROWS {
                c.added.push(request(Vec::new()));
            }
            changes.insert(name.clone(), c);
        }
        for (name, fixes) in opened.iter().filter(|(n, _)| !names.contains(*n)) {
            let mut c = entry(&mut changes, name);
            c.dropped_count += 1;
            c.dropped_fixes += fixes.len();
            if c.dropped.len() < MAX_REPLAY_ROWS {
                c.dropped.push(request(fixes.clone()));
            }
            changes.insert(name.clone(), c);
        }
    }
    CheckReplay {
        target: target.clone(),
        from_ms,
        to_ms,
        requests: would.len() as u64,
        checks: changes.into_values().collect(),
    }
}

#[cfg(test)]
mod tests;
