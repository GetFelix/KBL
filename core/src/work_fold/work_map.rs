//! The work map: every open item on one graph, so a person can see how the
//! work in flight relates across features and repos.
//!
//! A view over the folded state, like the feature graph: it adds no record.
//! Items sit in lanes, one per feature and one per repo for work outside a
//! feature. Four kinds of link join them: a wait (a link or a derived edge), a
//! split (a parent and the sub-task it was split into), a shared file (two
//! items whose `files` entries overlap, from [`crate::overlap`]) and a
//! relation. Waits and splits order the columns, a sub-task right of the item
//! it was split from; the other links are drawn over the same layout.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::{NeedsYou, Stage, State};
use crate::graph;
use crate::names::{ItemId, Key};
use crate::overlap::Overlap;

/// Most items one map carries. Past it, items with no link are left out
/// first, and the count of the rest is reported.
pub const MAX_MAP_NODES: usize = 400;

/// What a lane groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LaneKind {
    /// The items under one feature.
    Feature,
    /// Items outside any feature whose work lands in one repo.
    Repo,
    /// Items with neither.
    Other,
}

/// A band of rows holding the items of one feature or repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lane {
    /// `feature:<id>`, `repo:<owner/name>` or `other`.
    pub key: String,
    pub kind: LaneKind,
    /// The feature's title, the repo, or "No repo".
    pub label: String,
    /// The feature's id, for a feature lane.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature: Option<ItemId>,
    /// The first row of the band.
    pub top: u32,
    /// How many rows it takes, at least one.
    pub rows: u32,
    /// How many items it holds.
    pub items: usize,
}

/// One item on the map.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MapNode {
    pub id: ItemId,
    pub title: String,
    pub stage: Option<Stage>,
    pub holder: Option<Key>,
    pub needs: Option<NeedsYou>,
    /// Index into [`WorkMap::lanes`].
    pub lane: u32,
    pub col: u32,
    pub row: u32,
    /// How many open items it holds back, directly or not.
    pub holds: usize,
    /// A finished item shown only because an open one still waits on it
    /// (for a release).
    pub closed: bool,
    /// On a cycle of waits.
    pub cycle: bool,
    /// The repo its work lands in, when its root targets one: where the
    /// architecture map places it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
}

/// What a link between two items says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkKind {
    /// `to` waits on `from`.
    Waits,
    /// `to` is a sub-task `from` was split into.
    Split,
    /// Both expect to change the same files; `from` is suggested to go first.
    Shares,
    /// A relation: shown, never a hold.
    Related,
}

/// A link between two items on the map.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct MapLink {
    pub kind: LinkKind,
    pub from: ItemId,
    pub to: ItemId,
    /// For a wait: whether it still holds `to` back.
    pub held: bool,
    /// For a wait: derived from the feature's docs and not linked by hand.
    pub derived: bool,
    /// For a wait: it waits for a release, not a merge.
    pub release: bool,
    /// For a shared file: the paths both name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

/// The whole map, laid out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct WorkMap {
    pub lanes: Vec<Lane>,
    /// In lane order, then column, then row.
    pub nodes: Vec<MapNode>,
    /// Sorted by kind, then ends.
    pub links: Vec<MapLink>,
    pub columns: u32,
    pub rows: u32,
    /// Open items left out over [`MAX_MAP_NODES`].
    pub omitted: usize,
}

impl State {
    /// The work map of everything open. `overlaps` are the shared-file pairs
    /// [`crate::overlap::overlaps`] found on this state; the caller reads the
    /// `files` entries the fold only points at.
    pub fn work_map(&self, overlaps: &[Overlap]) -> WorkMap {
        // Every open item but the feature items themselves, which are lanes.
        let open: BTreeSet<&ItemId> = self
            .items
            .keys()
            .filter(|id| !self.features.contains_key(*id))
            .filter(|id| self.stage(id).is_some_and(is_open))
            .collect();
        // A finished prerequisite an open item still waits on, for a release.
        let mut closed: BTreeSet<&ItemId> = BTreeSet::new();
        for (from, to) in self.edges.iter().chain(&self.derived_edges) {
            if open.contains(from)
                && !open.contains(to)
                && self.waits_on(from, to)
                && self.items.contains_key(to)
                && !self.features.contains_key(to)
            {
                closed.insert(to);
            }
        }
        let all: BTreeSet<&ItemId> = open.union(&closed).copied().collect();

        let mut links = self.links_among(&all, overlaps);
        let linked: BTreeSet<&ItemId> = links.iter().flat_map(|l| [&l.from, &l.to]).collect();
        // Over the cap, keep the linked items first, then by id.
        let mut keep: Vec<&ItemId> = all.iter().copied().collect();
        keep.sort_by_key(|id| (!linked.contains(id), *id));
        let omitted = keep.len().saturating_sub(MAX_MAP_NODES);
        keep.truncate(MAX_MAP_NODES);
        let kept: BTreeSet<&ItemId> = keep.into_iter().collect();
        links.retain(|l| kept.contains(&l.from) && kept.contains(&l.to));

        // Lanes, features first, then repos, then the rest.
        let mut lane_of: BTreeMap<&ItemId, (LaneKind, String)> = BTreeMap::new();
        for id in &kept {
            lane_of.insert(id, self.lane_key(id));
        }
        let mut lane_keys: Vec<(LaneKind, String)> = lane_of.values().cloned().collect();
        lane_keys.sort();
        lane_keys.dedup();
        let lane_index: BTreeMap<&(LaneKind, String), usize> =
            lane_keys.iter().enumerate().map(|(i, k)| (k, i)).collect();

        // Columns from the waits alone; rows packed again inside each lane.
        let ids: Vec<ItemId> = kept.iter().map(|id| (*id).clone()).collect();
        let waits: Vec<(ItemId, ItemId)> = links
            .iter()
            .filter(|l| l.kind == LinkKind::Waits)
            .map(|l| (l.from.clone(), l.to.clone()))
            .collect();
        // A split also orders columns, parent before sub-task, unless a wait
        // already runs the other way; cycles are still judged on waits alone.
        let mut order = waits.clone();
        order.extend(
            links
                .iter()
                .filter(|l| l.kind == LinkKind::Split)
                .filter(|l| !reaches(&waits, &l.to, &l.from))
                .map(|l| (l.from.clone(), l.to.clone())),
        );
        let placed = graph::layout(&ids, &order);
        let cyclic_waits = if order.len() == waits.len() {
            placed.cyclic.clone()
        } else {
            graph::layout(&ids, &waits).cyclic
        };
        let mut by_lane_col: BTreeMap<(usize, u32), Vec<(u32, &ItemId)>> = BTreeMap::new();
        for id in &kept {
            let cell = placed
                .cells
                .get(*id)
                .copied()
                .unwrap_or(graph::Cell { col: 0, row: 0 });
            let lane = lane_index[&lane_of[id]];
            by_lane_col
                .entry((lane, cell.col))
                .or_default()
                .push((cell.row, id));
        }
        let mut heights = vec![1u32; lane_keys.len()];
        for ((lane, _), cells) in &mut by_lane_col {
            cells.sort();
            heights[*lane] = heights[*lane].max(cells.len() as u32);
        }
        let mut tops = Vec::with_capacity(heights.len());
        let mut at = 0;
        for h in &heights {
            tops.push(at);
            at += h;
        }

        let holds = self.holds_up();
        let cyclic: BTreeSet<&ItemId> = cyclic_waits.iter().collect();
        let mut nodes = Vec::with_capacity(kept.len());
        let mut counts = vec![0usize; lane_keys.len()];
        for ((lane, col), cells) in &by_lane_col {
            for (rank, (_, id)) in cells.iter().enumerate() {
                let Some(item) = self.items.get(*id) else {
                    continue;
                };
                counts[*lane] += 1;
                nodes.push(MapNode {
                    id: (*id).clone(),
                    title: item.title.clone(),
                    stage: self.stage(id),
                    holder: item.hold.as_ref().map(|h| h.by.clone()),
                    needs: self.needs_you(id),
                    lane: *lane as u32,
                    col: *col,
                    row: tops[*lane] + rank as u32,
                    holds: holds.get(*id).copied().unwrap_or(0),
                    closed: closed.contains(*id),
                    cycle: cyclic.contains(*id),
                    repo: self.repo_of(id).map(|t| t.repo.clone()),
                });
            }
        }
        let lanes = lane_keys
            .iter()
            .enumerate()
            .map(|(i, (kind, key))| Lane {
                key: key.clone(),
                kind: *kind,
                label: self.lane_label(*kind, key),
                feature: key
                    .strip_prefix("feature:")
                    .and_then(|f| ItemId::new(f).ok()),
                top: tops[i],
                rows: heights[i],
                items: counts[i],
            })
            .collect();
        WorkMap {
            lanes,
            nodes,
            links,
            columns: placed.columns.max(1),
            rows: at,
            omitted,
        }
    }

    /// The lane an item sits in: its feature, else its repo, else none.
    fn lane_key(&self, id: &ItemId) -> (LaneKind, String) {
        if let Some(item) = self.items.get(id)
            && item.root != *id
            && self.features.contains_key(&item.root)
        {
            return (LaneKind::Feature, format!("feature:{}", item.root));
        }
        match self.repo_of(id) {
            Some(t) => (LaneKind::Repo, format!("repo:{}", t.repo)),
            None => (LaneKind::Other, "other".into()),
        }
    }

    fn lane_label(&self, kind: LaneKind, key: &str) -> String {
        match kind {
            LaneKind::Feature => key
                .strip_prefix("feature:")
                .and_then(|f| ItemId::new(f).ok())
                .and_then(|f| self.items.get(&f))
                .map(|i| i.title.clone())
                .unwrap_or_else(|| key.trim_start_matches("feature:").to_owned()),
            LaneKind::Repo => key.trim_start_matches("repo:").to_owned(),
            LaneKind::Other => "No repo".into(),
        }
    }

    /// Every link between two items of `among`, deduplicated and sorted.
    fn links_among(&self, among: &BTreeSet<&ItemId>, overlaps: &[Overlap]) -> Vec<MapLink> {
        let mut out: BTreeSet<MapLink> = BTreeSet::new();
        let link = |kind, from: &ItemId, to: &ItemId| MapLink {
            kind,
            from: from.clone(),
            to: to.clone(),
            held: false,
            derived: false,
            release: false,
            files: Vec::new(),
        };
        // `(a, b)` in the edges: a waits on b, so b comes first.
        for (a, b) in &self.edges {
            if among.contains(a) && among.contains(b) {
                out.insert(MapLink {
                    held: self.waits_on(a, b),
                    release: self.release_edges.contains(&(a.clone(), b.clone())),
                    ..link(LinkKind::Waits, b, a)
                });
            }
        }
        for (a, b) in &self.derived_edges {
            if among.contains(a)
                && among.contains(b)
                && !self.edges.contains(&(a.clone(), b.clone()))
            {
                out.insert(MapLink {
                    held: self.waits_on(a, b),
                    derived: true,
                    ..link(LinkKind::Waits, b, a)
                });
            }
        }
        for id in among {
            let Some(item) = self.items.get(*id) else {
                continue;
            };
            for child in &item.children {
                if among.contains(child) {
                    out.insert(link(LinkKind::Split, id, child));
                }
            }
        }
        for o in overlaps {
            if among.contains(&o.first) && among.contains(&o.then) {
                out.insert(MapLink {
                    files: o.files.clone(),
                    ..link(LinkKind::Shares, &o.first, &o.then)
                });
            }
        }
        for (a, b) in &self.related {
            if a < b && among.contains(a) && among.contains(b) {
                out.insert(link(LinkKind::Related, a, b));
            }
        }
        out.into_iter().collect()
    }
}

/// Whether `to` can be reached from `from` along `edges`, each `(first, then)`.
fn reaches(edges: &[(ItemId, ItemId)], from: &ItemId, to: &ItemId) -> bool {
    let mut seen: BTreeSet<&ItemId> = BTreeSet::new();
    let mut stack = vec![from];
    while let Some(at) = stack.pop() {
        if at == to {
            return true;
        }
        if seen.insert(at) {
            stack.extend(edges.iter().filter(|(a, _)| a == at).map(|(_, b)| b));
        }
    }
    false
}

fn is_open(stage: Stage) -> bool {
    !matches!(stage, Stage::Done | Stage::Closed)
}
