//! Where merged work struggles on a repo's architecture: of the roots merged
//! in a window, how many a later request reverted, rolled back, reworked or
//! changed again, and how many fix checks and failed attempts they took, per
//! element (docs/architecture.md#where-work-struggles).
//!
//! A view over the folded state, like placement: it adds no record. A root is
//! placed by the paths ingest read on its request, or its `files` entry when
//! there are none; path evidence stops at a component or module, and only a
//! code link places it on a declared type, function or method. Each count
//! rolls up the tree, and a root counts once per element however many of its
//! files the element holds. Hotspots rank parts of the code, never people or
//! agents.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::{Architecture, Element};
use crate::names::ItemId;
use crate::overlap::{files_offset, parse_files};
use crate::work::WorkKind;
use crate::work_fold::State;

/// Most merged roots one answer reads; past it the newest are kept and the
/// rest are counted.
pub const MAX_HOT_ROOTS: usize = 2000;
/// Fewest merges in an element before its rates mean anything.
pub const MIN_SAMPLE: u32 = 5;
/// Most example roots kept per count.
pub const MAX_HOT_EXAMPLES: usize = 5;
/// Days after a merge in which a later merge of the same paths is a follow-up.
pub const FOLLOWUP_DAYS: u64 = 14;

/// One merged root and what came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub item: ItemId,
    /// The paths its request changed, or its `files` entry.
    pub paths: Vec<String>,
    /// Ingest cut the paths short: the root lands on the system.
    pub truncated: bool,
    /// The code symbols it is linked to in this repo.
    pub code: Vec<String>,
    pub reverted: bool,
    pub rolled_back: u32,
    pub rework: u32,
    pub fix_checks: u32,
    pub failed_attempts: u32,
    /// A later merge changed one of its paths within [`FOLLOWUP_DAYS`].
    pub followed_up: bool,
}

/// What the merged roots in one element came to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Heat {
    pub merged: u32,
    pub reverted: u32,
    pub rolled_back: u32,
    pub rework: u32,
    pub fix_checks: u32,
    pub failed_attempts: u32,
    pub followups: u32,
    /// Up to [`MAX_HOT_EXAMPLES`] roots for each nonzero count but `merged`,
    /// by the count's name.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub examples: BTreeMap<&'static str, Vec<ItemId>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hotspot {
    /// The element's full id; empty for the system.
    pub element: String,
    #[serde(flatten)]
    pub heat: Heat,
}

/// Every element with a merged root in the window, by id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Hotspots {
    pub from_ms: u64,
    pub to_ms: u64,
    pub min_sample: u32,
    pub followup_days: u64,
    pub elements: Vec<Hotspot>,
    /// Roots with paths of which none falls in an element now.
    pub moved: u32,
    /// Roots with no paths and no code link.
    pub unplaced: u32,
    /// Roots left out over [`MAX_HOT_ROOTS`].
    pub omitted: usize,
}

impl Heat {
    fn add(&mut self, d: &Done) {
        self.merged += 1;
        let mut note = |name: &'static str, n: u32, count: &mut u32| {
            if n == 0 {
                return;
            }
            *count += n;
            let ex = self.examples.entry(name).or_default();
            if ex.len() < MAX_HOT_EXAMPLES && !ex.contains(&d.item) {
                ex.push(d.item.clone());
            }
        };
        note("reverted", u32::from(d.reverted), &mut self.reverted);
        note("rolled_back", d.rolled_back, &mut self.rolled_back);
        note("rework", d.rework, &mut self.rework);
        note("fix_checks", d.fix_checks, &mut self.fix_checks);
        note(
            "failed_attempts",
            d.failed_attempts,
            &mut self.failed_attempts,
        );
        note("followups", u32::from(d.followed_up), &mut self.followups);
    }
}

impl Architecture {
    /// The element path evidence lands on: the one the path falls in, or the
    /// nearest component or module above a declared element.
    fn path_spot(&self, path: &str) -> Option<&Element> {
        let mut e = self.place_path(path)?;
        while e.kind.declared() {
            e = e.parent.as_deref().and_then(|p| self.get(p))?;
        }
        Some(e)
    }

    /// The merged roots of `work` counted on every element they land in and
    /// every element above, once each.
    pub fn hotspots(&self, work: &[Done], from_ms: u64, to_ms: u64) -> Hotspots {
        let mut out = Hotspots {
            from_ms,
            to_ms,
            min_sample: MIN_SAMPLE,
            followup_days: FOLLOWUP_DAYS,
            ..Hotspots::default()
        };
        let Some(system) = self.system() else {
            return out;
        };
        let mut heat: BTreeMap<String, Heat> = BTreeMap::new();
        for d in work {
            let mut spots: BTreeSet<&str> = BTreeSet::new();
            if d.truncated {
                spots.insert(system.id.as_str());
            } else {
                spots.extend(
                    d.paths
                        .iter()
                        .filter_map(|p| self.path_spot(p))
                        .map(|e| e.id.as_str()),
                );
            }
            spots.extend(
                d.code
                    .iter()
                    .filter_map(|s| self.place_symbol(s))
                    .map(|e| e.id.as_str()),
            );
            if spots.is_empty() {
                if d.paths.is_empty() && d.code.is_empty() {
                    out.unplaced += 1;
                } else {
                    out.moved += 1;
                }
                continue;
            }
            // Each spot and everything above it, once.
            let mut counted: BTreeSet<&str> = BTreeSet::new();
            for s in spots {
                counted.extend(self.trail(s).into_iter().map(|e| e.id.as_str()));
            }
            for id in counted {
                heat.entry(id.to_owned()).or_default().add(d);
            }
        }
        out.elements = heat
            .into_iter()
            .map(|(element, heat)| Hotspot { element, heat })
            .collect();
        out
    }
}

impl State {
    /// The roots of `repo` merged in `from_ms..to_ms`, newest first, at most
    /// [`MAX_HOT_ROOTS`], with how many more there were. `files_text` returns
    /// the text of the context record at an offset, as for
    /// [`State::architecture_work`].
    pub fn architecture_done<'a>(
        &self,
        repo: &str,
        from_ms: u64,
        to_ms: u64,
        files_text: impl Fn(u64) -> Option<&'a str>,
    ) -> (Vec<Done>, usize) {
        let mut merged = self.merges_with_followups(repo, from_ms, to_ms, FOLLOWUP_DAYS);
        merged.reverse();
        let omitted = merged.len().saturating_sub(MAX_HOT_ROOTS);
        merged.truncate(MAX_HOT_ROOTS);
        // Rework items by the item they redo, so a root's are a lookup.
        let mut rework_of: BTreeMap<&ItemId, u32> = BTreeMap::new();
        for it in self.items.values() {
            if let Some(of) = &it.rework_of {
                *rework_of.entry(of).or_default() += 1;
            }
        }
        let mut out: Vec<Done> = merged
            .into_iter()
            .filter_map(|(id, by)| {
                let it = self.items.get(&id)?;
                let pr = &it.lane_at_merge.as_ref()?.pr;
                let changes = it.changes.as_ref().filter(|c| &c.pr == pr);
                let (paths, truncated) = match changes {
                    Some(c) if !c.paths.is_empty() || c.truncated => (c.paths.clone(), c.truncated),
                    _ => (
                        files_offset(it)
                            .and_then(&files_text)
                            .map(parse_files)
                            .unwrap_or_default(),
                        false,
                    ),
                };
                let code = self
                    .features
                    .get(&it.root)
                    .and_then(|f| f.docs.item_code.get(&id))
                    .map(|list| {
                        list.iter()
                            .filter(|c| c.repo == repo)
                            .map(|c| c.symbol.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                let mut d = Done {
                    item: id.clone(),
                    paths,
                    truncated,
                    code,
                    reverted: it.reverted.is_some(),
                    rolled_back: it.rollbacks,
                    rework: 0,
                    fix_checks: 0,
                    failed_attempts: 0,
                    followed_up: by.is_some(),
                };
                // The root and every item under it.
                let mut stack = vec![&id];
                let mut seen: BTreeSet<&ItemId> = BTreeSet::new();
                while let Some(at) = stack.pop() {
                    if !seen.insert(at) {
                        continue;
                    }
                    let Some(i) = self.items.get(at) else {
                        continue;
                    };
                    d.rework += rework_of.get(at).copied().unwrap_or(0);
                    if at != &id && i.work == WorkKind::FixCheck {
                        d.fix_checks += 1;
                    }
                    d.failed_attempts +=
                        u32::try_from(i.paths.iter().filter(|p| p.closed || !p.done).count())
                            .unwrap_or(u32::MAX);
                    stack.extend(i.children.iter());
                }
                Some(d)
            })
            .collect();
        out.sort_by(|a, b| a.item.cmp(&b.item));
        (out, omitted)
    }
}

#[cfg(test)]
mod tests;
