//! Revert and rework baselines per risk lane and per station: of the requests
//! merged in a window, the share a later request reverted, and the share a
//! later merge in the same repo changed again, within some days of the merge.
//! They are what a lane-based merge is held against
//! (docs/work-tracker.md#baselines).
//!
//! A view over the folded state: it adds no record. A merge counts once its
//! days have passed (`settled`), so a merge from yesterday does not read as
//! one nobody reworked. Rework is read from the paths ingest recorded on each
//! request's head: a later merge that changed one of the same paths reworked
//! it. That is a first approximation; it misses a rework in other files and
//! counts a follow-up that only touched the same file for another reason.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{Item, State};
use crate::names::ItemId;
use crate::work::{Lane, WorkKind};

const DAY_MS: u64 = 86_400_000;
/// The most reworked merges a baseline lists, newest first.
pub const MAX_REWORKED: usize = 50;
/// The most shared paths listed for one rework.
pub const MAX_REWORK_PATHS: usize = 5;

/// One lane's or station's baselines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Baseline {
    /// Merges in the window whose days have passed by the window's end.
    pub settled: u64,
    /// Of those, the ones a later request reverted within the days.
    pub reverted: u64,
    /// Of those, the ones a later merge in the repo changed again within the
    /// days.
    pub reworked: u64,
    /// Merges in the window whose days have not passed yet.
    pub pending: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LaneBaseline {
    pub lane: Lane,
    #[serde(flatten)]
    pub counts: Baseline,
}

/// A station is the kind of work that made the merged root: a fix, an
/// architecture pass, a retro's change, a red default branch's fix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StationBaseline {
    pub work: WorkKind,
    #[serde(flatten)]
    pub counts: Baseline,
}

/// A merge a later one changed again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reworked {
    pub root: ItemId,
    pub pr: String,
    /// The first later merge that changed the same paths.
    pub by: ItemId,
    pub by_pr: String,
    /// When the root merged, and how long after it the later merge came.
    pub merged_ms: u64,
    pub after_ms: u64,
    /// The paths both changed, at most [`MAX_REWORK_PATHS`].
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Baselines {
    pub from_ms: u64,
    pub to_ms: u64,
    pub within_days: u64,
    pub lanes: Vec<LaneBaseline>,
    /// Only the stations with a merge in the window.
    pub stations: Vec<StationBaseline>,
    /// Settled merges that were reworked, newest first, at most
    /// [`MAX_REWORKED`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reworked: Vec<Reworked>,
}

/// A merged root: when, in which repo, at which lane, with which paths.
struct Merge<'a> {
    item: &'a Item,
    repo: &'a str,
    at_ms: u64,
}

impl State {
    /// Every merged root with a time, by repo and time, so a merge's
    /// followers are a short scan.
    fn merges_by_repo(&self) -> BTreeMap<&str, Vec<Merge<'_>>> {
        let mut by_repo: BTreeMap<&str, Vec<Merge<'_>>> = BTreeMap::new();
        for it in self.items.values() {
            let (Some(o), Some(t)) = (&it.lane_at_merge, &it.target) else {
                continue;
            };
            by_repo.entry(t.repo.as_str()).or_default().push(Merge {
                item: it,
                repo: t.repo.as_str(),
                at_ms: o.at_ms,
            });
        }
        for list in by_repo.values_mut() {
            list.sort_by(|a, b| (a.at_ms, &a.item.id).cmp(&(b.at_ms, &b.item.id)));
        }
        by_repo
    }

    /// The roots of `repo` merged in `from_ms..to_ms`, oldest first, each
    /// with the first later merge that changed one of its paths within
    /// `within_days`: the rework the baselines count, as one definition.
    pub fn merges_with_followups(
        &self,
        repo: &str,
        from_ms: u64,
        to_ms: u64,
        within_days: u64,
    ) -> Vec<(ItemId, Option<ItemId>)> {
        let within = within_days.saturating_mul(DAY_MS);
        let by_repo = self.merges_by_repo();
        let Some(list) = by_repo.get(repo) else {
            return Vec::new();
        };
        list.iter()
            .enumerate()
            .filter(|(_, m)| (from_ms..to_ms).contains(&m.at_ms))
            .map(|(i, m)| {
                let by = followup(list, i, within).map(|(n, _, _)| n.item.id.clone());
                (m.item.id.clone(), by)
            })
            .collect()
    }

    /// Revert and rework baselines over the merges whose `pr_status` was
    /// written in `from_ms..to_ms`, each counted `within_days` after its merge.
    pub fn baselines(&self, from_ms: u64, to_ms: u64, within_days: u64) -> Baselines {
        let within = within_days.saturating_mul(DAY_MS);
        let by_repo = self.merges_by_repo();
        let mut lanes: Vec<LaneBaseline> = Lane::ALL
            .iter()
            .map(|&lane| LaneBaseline {
                lane,
                counts: Baseline::default(),
            })
            .collect();
        let mut stations: BTreeMap<WorkKind, Baseline> = BTreeMap::new();
        let mut reworked: Vec<Reworked> = Vec::new();
        for list in by_repo.values() {
            for (i, m) in list.iter().enumerate() {
                if !(from_ms..to_ms).contains(&m.at_ms) {
                    continue;
                }
                let o = m.item.lane_at_merge.as_ref().expect("listed with one");
                let station = stations.entry(m.item.work).or_default();
                let lane = &mut lanes[o.lane as usize].counts;
                if m.at_ms.saturating_add(within) > to_ms {
                    lane.pending += 1;
                    station.pending += 1;
                    continue;
                }
                lane.settled += 1;
                station.settled += 1;
                let reverted = m
                    .item
                    .reverted
                    .as_ref()
                    .is_some_and(|r| r.at_ms.saturating_sub(m.at_ms) <= within);
                lane.reverted += u64::from(reverted);
                station.reverted += u64::from(reverted);
                if let Some((n, by_pr, shared)) = followup(list, i, within) {
                    lane.reworked += 1;
                    station.reworked += 1;
                    reworked.push(Reworked {
                        root: m.item.id.clone(),
                        pr: o.pr.clone(),
                        by: n.item.id.clone(),
                        by_pr,
                        merged_ms: m.at_ms,
                        after_ms: n.at_ms - m.at_ms,
                        paths: shared,
                    });
                }
            }
        }
        reworked.sort_by(|a, b| (b.merged_ms, &b.root).cmp(&(a.merged_ms, &a.root)));
        reworked.truncate(MAX_REWORKED);
        Baselines {
            from_ms,
            to_ms,
            within_days,
            lanes,
            stations: stations
                .into_iter()
                .map(|(work, counts)| StationBaseline { work, counts })
                .collect(),
            reworked,
        }
    }
}

/// The first merge after `list[i]` in its repo, within `within` ms, that
/// changed one of the same paths: the later merge, its request and the paths
/// both changed, at most [`MAX_REWORK_PATHS`]. None when the merge has no
/// recorded paths.
fn followup<'a>(
    list: &'a [Merge<'a>],
    i: usize,
    within: u64,
) -> Option<(&'a Merge<'a>, String, Vec<String>)> {
    let m = &list[i];
    let o = m.item.lane_at_merge.as_ref()?;
    let paths = changed_paths(m.item, &o.pr);
    if paths.is_empty() {
        return None;
    }
    list[i + 1..]
        .iter()
        .take_while(|n| n.at_ms.saturating_sub(m.at_ms) <= within)
        .filter(|n| n.at_ms > m.at_ms && n.repo == m.repo)
        .find_map(|n| {
            let pr = &n.item.lane_at_merge.as_ref()?.pr;
            let theirs = changed_paths(n.item, pr);
            let shared: Vec<String> = paths
                .iter()
                .filter(|p| theirs.contains(p))
                .take(MAX_REWORK_PATHS)
                .map(|p| (*p).to_owned())
                .collect();
            (!shared.is_empty()).then(|| (n, pr.clone(), shared))
        })
}

/// The paths ingest recorded on the request that merged, or none when its
/// last read was of another request.
fn changed_paths<'a>(item: &'a Item, pr: &str) -> Vec<&'a str> {
    item.changes
        .as_ref()
        .filter(|c| c.pr == pr)
        .map(|c| c.paths.iter().map(String::as_str).collect())
        .unwrap_or_default()
}
