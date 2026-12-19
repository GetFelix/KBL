//! Where open work sits on a repo's architecture.
//!
//! An item is placed by what it says it will change: each path in its
//! `files` entry goes to the element that path falls in
//! ([`Architecture::at_path`]), and each code symbol it is linked to goes to
//! the declared element of that name. An item can sit in more than one place;
//! a place that only contains another of the same item's places is dropped,
//! so a `./` beside `core/src/graph.rs` shows the graph, not the whole system.
//!
//! A view over the folded state and the files, like the work map: it adds no
//! record. The caller passes the text of each `files` entry, which the fold
//! only points at.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::{Architecture, Element};
use crate::names::ItemId;
use crate::overlap::{WHOLE_REPO, files_offset, parse_files};
use crate::work_fold::{Stage, State};

/// Most items one answer places; past it the rest are counted.
pub const MAX_PLACED_ITEMS: usize = 400;
/// Most places one item is shown in.
pub const MAX_SPOTS: usize = 8;
/// Most paths or symbols kept to say why an item sits in a place, or why it
/// sits nowhere.
pub const MAX_FROM: usize = 5;

/// One open item's say about where its work lands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub item: ItemId,
    pub title: String,
    pub stage: Option<Stage>,
    /// Its `files` entry, read with [`parse_files`].
    pub files: Vec<String>,
    /// The code symbols it is linked to in this repo.
    pub code: Vec<String>,
}

/// What put an item in a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// A path in its `files` entry.
    Files,
    /// A code symbol it is linked to.
    Code,
}

/// One place an item sits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Spot {
    /// The element's full id; empty for the system.
    pub element: String,
    pub by: By,
    /// The paths or symbols that put it there, at most [`MAX_FROM`].
    pub from: Vec<String>,
}

/// An item with at least one place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Placed {
    pub item: ItemId,
    pub title: String,
    pub stage: Option<Stage>,
    /// Sorted by element; at most [`MAX_SPOTS`].
    pub spots: Vec<Spot>,
}

/// Why an item sits nowhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// It has no `files` entry and no code link.
    Undeclared,
    /// Nothing it names falls in any element the files describe.
    Outside,
}

/// An open item in the repo that the map can't place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unplaced {
    pub item: ItemId,
    pub title: String,
    pub stage: Option<Stage>,
    pub why: Why,
    /// For [`Why::Outside`], the paths and symbols that missed, at most
    /// [`MAX_FROM`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub from: Vec<String>,
}

/// Every open item of one repo, placed on its architecture.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Places {
    /// By item id.
    pub placed: Vec<Placed>,
    /// By item id.
    pub unplaced: Vec<Unplaced>,
    /// Items left out over [`MAX_PLACED_ITEMS`].
    pub omitted: usize,
}

/// The parts of a symbol's name, outermost first: `State::work_map`,
/// `State.work_map` and the SCIP descriptor `work_fold/State#work_map().`
/// all read as `["State", "work_map"]` at their end. A part's `(…)` is
/// dropped, and so is a part with a space or nothing in it.
/// A SCIP symbol's descriptors: what follows its scheme, manager, package
/// and version (`work_fold/State#work_map().` in `rust-analyzer cargo
/// kbl-core 0.5.0 work_fold/State#work_map().`). A descriptor can hold a
/// space inside backticks, so the split is on the first four spaces. A plain
/// name is its own descriptor.
pub(super) fn descriptors(symbol: &str) -> &str {
    let s = symbol.trim();
    if s.starts_with("local ") {
        return s;
    }
    let mut it = s.splitn(5, ' ');
    match (it.next(), it.next(), it.next(), it.next(), it.next()) {
        (Some(_), Some(_), Some(_), Some(_), Some(rest)) => rest,
        _ => s,
    }
}

pub(super) fn name_parts(symbol: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for part in descriptors(symbol).split(['/', '#', '.', ':', '!']) {
        let part = part.split('(').next().unwrap_or(part);
        // rust-analyzer names a method `impl#[State]work_map().`, or
        // `impl#[State][Display]fmt().` for a trait's: the type it is on, then
        // the name. The `impl` before them names nothing.
        if part == "impl" {
            continue;
        }
        if let Some(rest) = part.strip_prefix('[')
            && let Some((owner, after)) = rest.split_once(']')
        {
            // `Sync<S, T>` is the type Sync.
            let owner = owner.trim_matches('`');
            out.push(owner.split('<').next().unwrap_or(owner));
            out.push(after.rsplit(']').next().unwrap_or(after));
            continue;
        }
        out.push(part);
    }
    out.into_iter()
        .map(|p| p.trim_matches('`').trim())
        .filter(|p| !p.is_empty() && !p.contains(char::is_whitespace))
        .collect()
}

impl Architecture {
    /// The innermost element holding every one of `ids`: the system when
    /// they share nothing deeper.
    fn common(&self, ids: &[&str]) -> Option<String> {
        let mut trails = ids.iter().map(|id| self.trail(id));
        let first = trails.next()?;
        let mut keep = first.len();
        for t in trails {
            keep = keep.min(
                first
                    .iter()
                    .zip(&t)
                    .take_while(|(a, b)| a.id == b.id)
                    .count(),
            );
        }
        keep.checked_sub(1).map(|i| first[i].id.clone())
    }

    /// The element a `files` path falls in. A directory no element holds
    /// goes to the innermost element holding every element inside it.
    pub fn place_path(&self, path: &str) -> Option<&Element> {
        if path == WHOLE_REPO {
            return self.system();
        }
        if let Some(e) = self.at_path(path) {
            return Some(e);
        }
        if !path.ends_with('/') {
            return None;
        }
        let inside: Vec<&str> = self
            .elements
            .iter()
            .filter(|e| e.path.as_deref().is_some_and(|p| p.starts_with(path)))
            .map(|e| e.id.as_str())
            .collect();
        if inside.is_empty() {
            return None;
        }
        self.common(&inside).and_then(|id| self.get(&id))
    }

    /// The declared element a code symbol names: the type, interface,
    /// function or method whose name (its `symbol`, or its name) ends the
    /// symbol. Where the symbol names an owner too (`State` in
    /// `State::work_map`), an element under an owner of that name wins.
    /// Several matches go to the innermost element holding them all, unless
    /// that is the system, which says nothing.
    pub fn place_symbol(&self, symbol: &str) -> Option<&Element> {
        let parts = name_parts(symbol);
        let (last, owner) = match parts.as_slice() {
            [] => return None,
            [.., o, l] => (*l, Some(*o)),
            [l] => (*l, None),
        };
        let own_parts = |e: &Element| -> Vec<String> {
            name_parts(e.symbol.as_deref().unwrap_or(&e.name))
                .into_iter()
                .map(str::to_owned)
                .collect()
        };
        let named: Vec<&Element> = self
            .elements
            .iter()
            .filter(|e| e.kind.declared())
            .filter(|e| own_parts(e).last().is_some_and(|n| n == last))
            .collect();
        let owned: Vec<&Element> = match owner {
            Some(o) => named
                .iter()
                .copied()
                .filter(|e| {
                    let own = own_parts(e);
                    own.len() >= 2 && own[own.len() - 2] == o
                        || e.parent
                            .as_deref()
                            .and_then(|p| self.get(p))
                            .filter(|p| p.kind.declared())
                            .is_some_and(|p| own_parts(p).last().is_some_and(|n| n == o))
                })
                .collect(),
            None => vec![],
        };
        let pick = if owned.is_empty() { named } else { owned };
        match pick.as_slice() {
            [] => None,
            [one] => Some(one),
            many => {
                let ids: Vec<&str> = many.iter().map(|e| e.id.as_str()).collect();
                self.common(&ids)
                    .filter(|id| !id.is_empty())
                    .and_then(|id| self.get(&id))
            }
        }
    }

    /// Every item of `work` placed, or listed as not placed.
    pub fn place(&self, work: &[Work]) -> Places {
        let mut sorted: Vec<&Work> = work.iter().collect();
        sorted.sort_by(|a, b| a.item.cmp(&b.item));
        sorted.dedup_by(|a, b| a.item == b.item);
        let omitted = sorted.len().saturating_sub(MAX_PLACED_ITEMS);
        sorted.truncate(MAX_PLACED_ITEMS);

        let mut out = Places {
            omitted,
            ..Places::default()
        };
        for w in sorted {
            let mut spots: BTreeMap<(String, By), Vec<String>> = BTreeMap::new();
            let mut missed: Vec<String> = Vec::new();
            let mut note = |spots: &mut BTreeMap<(String, By), Vec<String>>,
                            e: Option<&Element>,
                            by: By,
                            what: &str| match e {
                Some(e) => {
                    let from = spots.entry((e.id.clone(), by)).or_default();
                    if from.len() < MAX_FROM && !from.iter().any(|f| f == what) {
                        from.push(what.to_owned());
                    }
                }
                None => {
                    if missed.len() < MAX_FROM {
                        missed.push(what.to_owned());
                    }
                }
            };
            for p in &w.files {
                note(&mut spots, self.place_path(p), By::Files, p);
            }
            for s in &w.code {
                note(&mut spots, self.place_symbol(s), By::Code, s);
            }
            // A place that only holds another of this item's places says less.
            let ids: BTreeSet<String> = spots.keys().map(|(id, _)| id.clone()).collect();
            let holds_another = |id: &str| {
                ids.iter()
                    .any(|o| o != id && (id.is_empty() || o.starts_with(&format!("{id}/"))))
            };
            let mut kept: Vec<Spot> = spots
                .into_iter()
                .filter(|((id, _), _)| !holds_another(id))
                .map(|((element, by), from)| Spot { element, by, from })
                .collect();
            kept.truncate(MAX_SPOTS);
            if kept.is_empty() {
                let why = if w.files.is_empty() && w.code.is_empty() {
                    Why::Undeclared
                } else {
                    Why::Outside
                };
                out.unplaced.push(Unplaced {
                    item: w.item.clone(),
                    title: w.title.clone(),
                    stage: w.stage,
                    why,
                    from: missed,
                });
            } else {
                out.placed.push(Placed {
                    item: w.item.clone(),
                    title: w.title.clone(),
                    stage: w.stage,
                    spots: kept,
                });
            }
        }
        out
    }
}

impl State {
    /// The open items whose work lands in `repo`: those whose root targets
    /// it, and those linked to code in it. `files_text` returns the text of
    /// the context record at an offset, as for [`crate::overlap::overlaps`].
    /// Feature items are left out; their sub-tasks carry the work.
    pub fn architecture_work<'a>(
        &self,
        repo: &str,
        files_text: impl Fn(u64) -> Option<&'a str>,
    ) -> Vec<Work> {
        let mut out = Vec::new();
        for id in self.items.keys() {
            let stage = self.stage(id);
            if !stage.is_some_and(|s| !matches!(s, Stage::Done | Stage::Closed)) {
                continue;
            }
            out.extend(self.architecture_work_of(repo, id, &files_text));
        }
        out
    }

    /// What one item says about where its work lands in `repo`, open or
    /// not: none for a feature, or an item neither in the repo nor linked to
    /// code there.
    pub fn architecture_work_of<'a>(
        &self,
        repo: &str,
        id: &ItemId,
        files_text: impl Fn(u64) -> Option<&'a str>,
    ) -> Option<Work> {
        if self.features.contains_key(id) {
            return None;
        }
        let item = self.items.get(id)?;
        let in_repo = self.repo_of(id).is_some_and(|t| t.repo == repo);
        let code: Vec<String> = self
            .features
            .get(&item.root)
            .and_then(|f| f.docs.item_code.get(id))
            .map(|list| {
                list.iter()
                    .filter(|c| c.repo == repo)
                    .map(|c| c.symbol.clone())
                    .collect()
            })
            .unwrap_or_default();
        if !in_repo && code.is_empty() {
            return None;
        }
        // An item of another repo linked to code here: its files are that repo's.
        let files = files_offset(item)
            .filter(|_| in_repo)
            .and_then(files_text)
            .map(parse_files)
            .unwrap_or_default();
        Some(Work {
            item: id.clone(),
            title: item.title.clone(),
            stage: self.stage(id),
            files,
            code,
        })
    }
}

#[cfg(test)]
mod tests;
