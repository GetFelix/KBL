//! Policy replay: what a repo's past would have looked like under candidate
//! lane rules, review checks or triage policy
//! (docs/work-tracker.md#replaying-a-policy).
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
//!
//! The triage policy only accepts what the fold already lets it accept, so
//! it is asked, record by record, the question the tracker's sweep asks.

use serde::Serialize;

use std::collections::{BTreeMap, BTreeSet};

use crate::names::ItemId;
use crate::triage_policy::TriagePolicy;
use crate::work::{
    Lane, LaneRule, ReviewCheck, ReviewPass, Target, WorkKind, WorkLogged, WorkRecord,
};
use crate::work_fold::{
    Closure, LaneGate, LaneRules, Reject, State, check_lane_rules, check_matches,
    check_review_checks, fold,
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

/// What happened to a root the candidate policy would have accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "outcome")]
pub enum TriageOutcome {
    /// The policy in force accepted it too; `undone` if a person then took
    /// that acceptance back.
    Policy { rule: String, undone: bool },
    /// A person accepted it this long after the candidate would have, and
    /// whether they set a tier other than the triage's.
    Person { after_ms: u64, tier_changed: bool },
    /// It closed unaccepted: a person rejected or dismissed what the
    /// candidate would have sent to work.
    Closed { how: Closure },
    /// It still waits for an acceptance.
    Waiting,
}

/// A root the candidate policy would have accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TriageRow {
    pub item: ItemId,
    pub title: String,
    /// When the candidate would have accepted it, and by which rule.
    pub would_ms: u64,
    pub rule: String,
    #[serde(flatten)]
    pub outcome: TriageOutcome,
}

/// A root the policy in force accepted that the candidate would have left
/// for a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TriageDropped {
    pub item: ItemId,
    pub title: String,
    pub accepted_ms: u64,
    pub rule: String,
    /// A person took the acceptance back.
    pub undone: bool,
}

/// Counts of [`TriageOutcome`] over the window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct TriageCounts {
    pub policy: u64,
    pub policy_undone: u64,
    pub person: u64,
    pub person_tier_changed: u64,
    pub closed: u64,
    pub waiting: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TriageReplay {
    /// Roots of this repo only; none for every repo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
    pub from_ms: u64,
    pub to_ms: u64,
    /// When the log reached the policy's format. Before it no triage answer
    /// counts, so with none the replay has nothing to say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_from_ms: Option<u64>,
    /// Roots the candidate would have accepted in the window.
    pub would_accept: u64,
    pub counts: TriageCounts,
    /// The middle wait a person's acceptance took after the candidate's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub median_person_after_ms: Option<u64>,
    /// The candidate's acceptances, the ones a person disagreed with first,
    /// then newest first, at most [`MAX_REPLAY_ROWS`].
    pub rows: Vec<TriageRow>,
    /// Acceptances the policy in force made that the candidate would not
    /// have, at most [`MAX_REPLAY_ROWS`], and how many in all.
    pub dropped: Vec<TriageDropped>,
    pub dropped_count: usize,
}

fn root_of(s: &State, item: &ItemId) -> ItemId {
    let mut id = item.clone();
    while let Some(p) = s.items.get(&id).and_then(|it| it.parent.clone()) {
        id = p;
    }
    id
}

/// How much a row says about the candidate: a person's disagreement first.
fn concern(o: &TriageOutcome) -> u8 {
    match o {
        TriageOutcome::Closed { .. } => 0,
        TriageOutcome::Policy { undone: true, .. } => 1,
        TriageOutcome::Person {
            tier_changed: true, ..
        } => 2,
        TriageOutcome::Person { .. } => 3,
        TriageOutcome::Waiting => 4,
        TriageOutcome::Policy { .. } => 5,
    }
}

/// Replays `candidate` as the triage acceptance policy over `log`, for the
/// roots of `target` (every repo with none) the candidate would have
/// accepted in `from_ms..to_ms`.
///
/// The policy only accepts; whether a root may be accepted at all is the
/// fold's (`State::policy_blocker`). So the real fold is stepped, and after
/// each record its root is asked what the tracker's sweep asks: is it free
/// for the policy, and does the candidate match it. The first yes is when
/// the candidate would have accepted it. What the log then shows for that
/// root is the outcome: the policy in force took it too, a person accepted
/// it later, or a person closed it. From the candidate's acceptance on, the
/// log is not a counterfactual: work that would have started did not.
pub fn replay_triage(
    log: &[(u64, WorkLogged)],
    target: Option<&Target>,
    candidate: &TriagePolicy,
    from_ms: u64,
    to_ms: u64,
) -> TriageReplay {
    let mut s = State::default();
    // Root -> when and by which rule the candidate would have accepted it,
    // and what happened once the log decided it.
    let mut would: BTreeMap<ItemId, (u64, String, Option<TriageOutcome>)> = BTreeMap::new();
    let mut dropped: BTreeMap<ItemId, TriageDropped> = BTreeMap::new();
    let mut policy_from_ms = None;
    for (offset, rec) in log {
        let before = match &rec.record {
            WorkRecord::Accepted { item, tier, .. } => s.items.get(item).map(|it| {
                let triage_tier = it.proposal.as_ref().map(|p| p.tier);
                (it.accepted, tier.is_some_and(|t| Some(t) != triage_tier))
            }),
            _ => None,
        };
        let held = match &rec.record {
            WorkRecord::AdmissionUndone { item } => s.items.get(item).is_some_and(|it| it.accepted),
            _ => false,
        };
        s.apply(*offset, rec);
        if policy_from_ms.is_none() && s.policy_from().is_some() {
            policy_from_ms = Some(rec.at_ms);
        }
        let Some(item) = rec.record.item() else {
            continue;
        };
        let root = root_of(&s, item);
        let Some(it) = s.items.get(&root) else {
            continue;
        };
        if target.is_some_and(|t| it.target.as_ref() != Some(t)) {
            continue;
        }
        match &rec.record {
            WorkRecord::Accepted {
                item, admitted_by, ..
            } if *item == root && it.accepted && before.is_some_and(|(was, _)| !was) => {
                let tier_changed = before.is_some_and(|(_, c)| c);
                match (would.get_mut(&root), admitted_by) {
                    (Some((_, _, o @ None)), Some(rule)) => {
                        *o = Some(TriageOutcome::Policy {
                            rule: rule.clone(),
                            undone: false,
                        });
                    }
                    (Some((at, _, o @ None)), None) => {
                        *o = Some(TriageOutcome::Person {
                            after_ms: rec.at_ms.saturating_sub(*at),
                            tier_changed,
                        });
                    }
                    (None, Some(rule)) if (from_ms..to_ms).contains(&rec.at_ms) => {
                        dropped.insert(
                            root.clone(),
                            TriageDropped {
                                item: root.clone(),
                                title: it.title.clone(),
                                accepted_ms: rec.at_ms,
                                rule: rule.clone(),
                                undone: false,
                            },
                        );
                    }
                    _ => {}
                }
                continue;
            }
            WorkRecord::AdmissionUndone { item } if *item == root && held && !it.accepted => {
                if let Some((_, _, Some(TriageOutcome::Policy { undone, .. }))) =
                    would.get_mut(&root)
                {
                    *undone = true;
                }
                if let Some(d) = dropped.get_mut(&root) {
                    d.undone = true;
                }
                continue;
            }
            _ => {}
        }
        match would.get_mut(&root) {
            Some((_, _, o @ None)) => {
                if let (Some(how), false) = (it.closed, it.accepted) {
                    *o = Some(TriageOutcome::Closed { how });
                }
            }
            Some(_) => {}
            None => {
                if !it.accepted
                    && (from_ms..to_ms).contains(&rec.at_ms)
                    && s.policy_blocker(&root).is_ok()
                    && let Some(rule) = candidate.matching(it)
                {
                    would.insert(root, (rec.at_ms, rule.to_owned(), None));
                }
            }
        }
    }
    let mut counts = TriageCounts::default();
    let mut waits: Vec<u64> = Vec::new();
    let mut rows: Vec<TriageRow> = Vec::with_capacity(would.len());
    for (item, (at, rule, outcome)) in would {
        let outcome = outcome.unwrap_or(TriageOutcome::Waiting);
        match &outcome {
            TriageOutcome::Policy { undone, .. } => {
                counts.policy += 1;
                counts.policy_undone += u64::from(*undone);
            }
            TriageOutcome::Person {
                after_ms,
                tier_changed,
            } => {
                counts.person += 1;
                counts.person_tier_changed += u64::from(*tier_changed);
                waits.push(*after_ms);
            }
            TriageOutcome::Closed { .. } => counts.closed += 1,
            TriageOutcome::Waiting => counts.waiting += 1,
        }
        let title = s
            .items
            .get(&item)
            .map(|it| it.title.clone())
            .unwrap_or_default();
        rows.push(TriageRow {
            item,
            title,
            would_ms: at,
            rule,
            outcome,
        });
    }
    waits.sort_unstable();
    rows.sort_by(|a, b| {
        (concern(&a.outcome), std::cmp::Reverse(a.would_ms), &a.item).cmp(&(
            concern(&b.outcome),
            std::cmp::Reverse(b.would_ms),
            &b.item,
        ))
    });
    let would_accept = rows.len() as u64;
    rows.truncate(MAX_REPLAY_ROWS);
    let mut dropped: Vec<TriageDropped> = dropped.into_values().collect();
    dropped.sort_by(|a, b| (b.accepted_ms, &b.item).cmp(&(a.accepted_ms, &a.item)));
    let dropped_count = dropped.len();
    dropped.truncate(MAX_REPLAY_ROWS);
    TriageReplay {
        target: target.cloned(),
        from_ms,
        to_ms,
        policy_from_ms,
        would_accept,
        counts,
        median_person_after_ms: waits.get(waits.len() / 2).copied(),
        rows,
        dropped,
        dropped_count,
    }
}

#[cfg(test)]
mod tests;
