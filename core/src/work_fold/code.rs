//! A feature's code links and what ingest reads of the call graph
//! (docs/design/spec-editor.md#call-graph).
//!
//! A person links an item to code symbols (`item_code_linked`). Ingest reads
//! each linked repo's call graph at the default branch (`code_index_read`,
//! counts only) and runs [`crate::callgraph::analyse`] on the links
//! (`code_analysis_read`). The fold keeps the newest analysis per feature and
//! repo, and uses it only while it is current: made for the links as they are
//! (`links_version`) and against the index the log holds now. Its edges join
//! the doc edges in [`super::DocSpace::derive`] under the same order, skip,
//! dismissal and cap, so a forged file costs a dismissal and nothing more.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Reject, State};
use crate::artifact::ArtifactId;
use crate::callgraph::{
    CodeLink, CodeLinks, IndexCode, MAX_CODE_PAIRS, MAX_EDGES, MAX_NODES, check_symbol,
};
use crate::names::{ItemId, Key};
use crate::work::{
    Actor, CodeEdge, CodeOverlap, MAX_DOC_FIELD, MAX_FEATURE_ITEM_CODE, MAX_ITEM_CODE, WorkLogged,
    WorkRecord,
};

/// An item's link to a code symbol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemCode {
    pub repo: String,
    pub symbol: String,
    pub by: Key,
    pub at: u64,
    /// The link proposal whose accept made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<u32>,
}

/// A call-graph file ingest read and checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexFile {
    pub commit: String,
    pub digest: String,
    pub symbols: u64,
    pub edges: u64,
    /// The offset of the read.
    pub at: u64,
}

/// A failed read of a repo's call graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IndexError {
    pub code: IndexCode,
    pub commit: String,
    pub at: u64,
}

/// One repo's call graph as the log knows it: the newest good read, and the
/// newest failed one. A failed read leaves the good one in force.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeIndex {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<IndexFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<IndexError>,
}

impl CodeIndex {
    /// Whether the last read failed and nothing good has been read since.
    pub fn failing(&self) -> bool {
        self.error
            .as_ref()
            .is_some_and(|e| self.read.as_ref().is_none_or(|r| e.at > r.at))
    }

    /// The digest of the index in force.
    pub fn digest(&self) -> Option<&str> {
        self.read.as_ref().map(|r| r.digest.as_str())
    }
}

/// Ingest's newest analysis of a feature's code links in one repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeRead {
    pub index: String,
    pub links_version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<CodeEdge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overlaps: Vec<CodeOverlap>,
    pub slice: String,
    pub at: u64,
}

/// What ingest needs of one feature's code: per linked repo, the links, the
/// index in force and whether the analysis the log holds is current.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeWork {
    pub repo: String,
    pub links: CodeLinks,
    /// The commit and digest of the index in force.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<(String, String)>,
    /// The commit and code of a failed read that no good one has followed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<(String, IndexCode)>,
    pub analysed: bool,
}

fn plain_repo(repo: &str) -> bool {
    !repo.is_empty()
        && repo.len() <= MAX_DOC_FIELD
        && !repo.chars().any(|c| c.is_control() || c.is_whitespace())
}

impl State {
    /// Folds a code record: a person's code link or unlink, or one of
    /// ingest's reads. Every refusal comes before the change.
    pub(super) fn code_step(&mut self, offset: u64, rec: &WorkLogged) -> Result<(), Reject> {
        let writer = match rec.record {
            WorkRecord::CodeIndexRead { .. } | WorkRecord::CodeAnalysisRead { .. } => {
                Actor::Tracker
            }
            _ => Actor::Person,
        };
        if rec.actor != writer {
            return Err(Reject::ActorNotAllowed);
        }
        match &rec.record {
            WorkRecord::ItemCodeLinked { item, repo, symbol } => {
                let feature = self.check_item_code(item, repo, symbol)?;
                self.link_code(&feature, item, repo, symbol, rec.by.clone(), offset, None)?;
            }
            WorkRecord::ItemCodeUnlinked { item, repo, symbol } => {
                let feature = self.feature_for_item(item)?;
                let d = &mut self
                    .features
                    .get_mut(&feature)
                    .ok_or(Reject::NotAFeature)?
                    .docs;
                let list = d.item_code.get_mut(item).ok_or(Reject::UnknownEntry)?;
                let before = list.len();
                list.retain(|c| !(c.repo == *repo && c.symbol == *symbol));
                if list.len() == before {
                    return Err(Reject::UnknownEntry);
                }
                if list.is_empty() {
                    d.item_code.remove(item);
                }
                d.code_version = d.code_version.saturating_add(1);
            }
            WorkRecord::CodeIndexRead {
                repo,
                commit,
                digest,
                symbols,
                edges,
                error,
            } => {
                if !plain_repo(repo) {
                    return Err(Reject::BadPath);
                }
                if !crate::callgraph::commit_id(commit) {
                    return Err(Reject::BadSpec);
                }
                // Only a repo some open feature links code in, so the map stays
                // the size of what people link.
                if !self.code_wanted(repo) {
                    return Err(Reject::UnknownEntry);
                }
                let now = self.code_indexes.get(repo).cloned().unwrap_or_default();
                let next = match (digest, error) {
                    (Some(d), None) => {
                        if ArtifactId::parse(d).is_err() {
                            return Err(Reject::BadSpec);
                        }
                        if *symbols > MAX_NODES as u64 || *edges > MAX_EDGES as u64 {
                            return Err(Reject::TooLong);
                        }
                        let same = now.read.as_ref().is_some_and(|r| {
                            r.commit == *commit
                                && r.digest == *d
                                && r.symbols == *symbols
                                && r.edges == *edges
                        });
                        if same && !now.failing() {
                            return Err(Reject::NoChange);
                        }
                        CodeIndex {
                            read: Some(IndexFile {
                                commit: commit.clone(),
                                digest: d.clone(),
                                symbols: *symbols,
                                edges: *edges,
                                at: offset,
                            }),
                            error: now.error,
                        }
                    }
                    (None, Some(code)) => {
                        if *symbols != 0 || *edges != 0 {
                            return Err(Reject::BadSpec);
                        }
                        // A repo with no index branch says so once, not at every
                        // commit the branch moves to.
                        if now.failing()
                            && now.error.as_ref().is_some_and(|e| {
                                e.code == *code
                                    && (e.commit == *commit || *code == IndexCode::NotFound)
                            })
                        {
                            return Err(Reject::NoChange);
                        }
                        CodeIndex {
                            read: now.read,
                            error: Some(IndexError {
                                code: *code,
                                commit: commit.clone(),
                                at: offset,
                            }),
                        }
                    }
                    _ => return Err(Reject::MissingField),
                };
                let moved =
                    self.code_indexes.get(repo).and_then(CodeIndex::digest) != next.digest();
                self.code_indexes.insert(repo.clone(), next);
                // Every analysis against the old index is stale now.
                if moved {
                    self.docs_dirty.0 = true;
                }
            }
            WorkRecord::CodeAnalysisRead {
                item,
                repo,
                index,
                links_version,
                edges,
                overlaps,
                slice,
            } => {
                let f = self.features.get(item).ok_or(Reject::NotAFeature)?;
                if f.closed.is_some() {
                    return Err(Reject::FeatureClosed);
                }
                if ArtifactId::parse(index).is_err() || ArtifactId::parse(slice).is_err() {
                    return Err(Reject::BadSpec);
                }
                // Made for the links as they are and the index in force, or not at all.
                let current = self.code_indexes.get(repo).and_then(CodeIndex::digest);
                if current != Some(index.as_str()) || *links_version != f.docs.code_version {
                    return Err(Reject::NotCurrent);
                }
                if edges.len() > MAX_CODE_PAIRS || overlaps.len() > MAX_CODE_PAIRS {
                    return Err(Reject::TooLong);
                }
                // Each pair is two different items that link code in this repo,
                // in order and once.
                let links_here = |i: &ItemId| {
                    f.docs
                        .item_code
                        .get(i)
                        .is_some_and(|l| l.iter().any(|c| c.repo == *repo))
                };
                let pairs = edges
                    .iter()
                    .map(|e| (&e.item, &e.on))
                    .chain(overlaps.iter().map(|o| (&o.a, &o.b)));
                for (a, b) in pairs {
                    if a == b {
                        return Err(Reject::BadSpec);
                    }
                    if !self.under(a, item) || !self.under(b, item) {
                        return Err(Reject::OutsideFeature);
                    }
                    if !links_here(a) || !links_here(b) {
                        return Err(Reject::BadSpec);
                    }
                }
                if edges.windows(2).any(|w| w[0] >= w[1])
                    || overlaps.windows(2).any(|w| w[0] >= w[1])
                    || overlaps.iter().any(|o| o.a >= o.b)
                {
                    return Err(Reject::Duplicate);
                }
                let read = CodeRead {
                    index: index.clone(),
                    links_version: *links_version,
                    edges: edges.clone(),
                    overlaps: overlaps.clone(),
                    slice: slice.clone(),
                    at: offset,
                };
                let same = f.docs.code.get(repo).is_some_and(|c| {
                    CodeRead {
                        at: offset,
                        ..c.clone()
                    } == read
                });
                if same {
                    return Err(Reject::NoChange);
                }
                let d = &mut self.features.get_mut(item).ok_or(Reject::NotAFeature)?.docs;
                d.code.insert(repo.clone(), read);
            }
            _ => return Err(Reject::NotAFeature),
        }
        Ok(())
    }

    /// Whether `repo` is an open feature's own repo or one its items link
    /// code in: the repos whose index ingest reads and a person searches.
    fn code_wanted(&self, repo: &str) -> bool {
        self.features.iter().any(|(id, f)| {
            f.closed.is_none()
                && (self.own_repo(id) == Some(repo)
                    || f.docs.item_code.values().flatten().any(|c| c.repo == repo))
        })
    }

    fn own_repo(&self, feature: &ItemId) -> Option<&str> {
        self.items
            .get(feature)
            .and_then(|i| i.target.as_ref())
            .map(|t| t.repo.as_str())
    }

    /// The feature `item` is under, if it may link `symbol` of `repo`: what
    /// `item_code_linked` checks, and an accepted code proposal too.
    pub(super) fn check_item_code(
        &self,
        item: &ItemId,
        repo: &str,
        symbol: &str,
    ) -> Result<ItemId, Reject> {
        let feature = self.feature_for_item(item)?;
        if repo.is_empty() || symbol.is_empty() {
            return Err(Reject::MissingField);
        }
        if repo.len() > MAX_DOC_FIELD || symbol.len() > crate::work::MAX_SYMBOL {
            return Err(Reject::TooLong);
        }
        if !plain_repo(repo) || check_symbol(symbol).is_err() {
            return Err(Reject::BadPath);
        }
        let d = &self.features[&feature].docs;
        let mine = d.item_code.get(item).map_or(&[][..], Vec::as_slice);
        if mine.iter().any(|c| c.repo == repo && c.symbol == symbol) {
            return Err(Reject::Duplicate);
        }
        let all: usize = d.item_code.values().map(Vec::len).sum();
        if mine.len() >= MAX_ITEM_CODE || all >= MAX_FEATURE_ITEM_CODE {
            return Err(Reject::LimitReached);
        }
        Ok(feature)
    }

    /// Links `item` to `symbol` of `repo`; the checks have passed.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn link_code(
        &mut self,
        feature: &ItemId,
        item: &ItemId,
        repo: &str,
        symbol: &str,
        by: Key,
        offset: u64,
        proposal: Option<u32>,
    ) -> Result<(), Reject> {
        let d = &mut self
            .features
            .get_mut(feature)
            .ok_or(Reject::NotAFeature)?
            .docs;
        d.item_code.entry(item.clone()).or_default().push(ItemCode {
            repo: repo.to_owned(),
            symbol: symbol.to_owned(),
            by,
            at: offset,
            proposal,
        });
        d.code_version = d.code_version.saturating_add(1);
        Ok(())
    }

    /// The analyses of `feature` that are current, by repo: made for the code
    /// links as they are, against the index the log holds now.
    pub fn code_current(&self, feature: &ItemId) -> Vec<(&str, &CodeRead)> {
        let Some(f) = self.features.get(feature) else {
            return Vec::new();
        };
        f.docs
            .code
            .iter()
            .filter(|(repo, c)| {
                c.links_version == f.docs.code_version
                    && self.code_indexes.get(*repo).and_then(CodeIndex::digest)
                        == Some(c.index.as_str())
            })
            .map(|(repo, c)| (repo.as_str(), c))
            .collect()
    }

    /// The derived code edges of `feature`, as `(waiter, prerequisite)`, from
    /// its current analyses.
    pub(super) fn code_edges(&self, feature: &ItemId) -> Vec<(ItemId, ItemId)> {
        let mut out: Vec<(ItemId, ItemId)> = self
            .code_current(feature)
            .into_iter()
            .flat_map(|(_, c)| c.edges.iter().map(|e| (e.item.clone(), e.on.clone())))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Pairs of open items under `feature` that a current analysis says link
    /// one symbol, with the first such symbol: a warning that blocks nothing.
    pub fn code_overlaps(&self, feature: &ItemId) -> Vec<(ItemId, ItemId, String)> {
        let Some(f) = self.features.get(feature) else {
            return Vec::new();
        };
        let open = |i: &ItemId| self.items.get(i).is_some_and(|it| it.closed.is_none());
        let mut out = Vec::new();
        for (repo, c) in self.code_current(feature) {
            for o in &c.overlaps {
                if !open(&o.a) || !open(&o.b) {
                    continue;
                }
                let of = |i: &ItemId| {
                    f.docs
                        .item_code
                        .get(i)
                        .into_iter()
                        .flatten()
                        .filter(|l| l.repo == repo)
                        .map(|l| l.symbol.as_str())
                        .collect::<std::collections::BTreeSet<_>>()
                };
                let shared = of(&o.a)
                    .intersection(&of(&o.b))
                    .next()
                    .map(|s| (*s).to_owned());
                if let Some(symbol) = shared {
                    out.push((o.a.clone(), o.b.clone(), symbol));
                }
            }
        }
        out
    }

    /// What ingest reads and analyses for `feature`: one entry for its own
    /// repo and one per repo its items link code in, in repo order.
    pub fn code_work(&self, feature: &ItemId) -> Vec<CodeWork> {
        let Some(f) = self.features.get(feature) else {
            return Vec::new();
        };
        let current: BTreeMap<&str, &CodeRead> = self.code_current(feature).into_iter().collect();
        let mut by_repo: BTreeMap<&str, Vec<CodeLink>> = BTreeMap::new();
        if let Some(own) = self.own_repo(feature) {
            by_repo.entry(own).or_default();
        }
        for (item, list) in &f.docs.item_code {
            for c in list {
                by_repo.entry(&c.repo).or_default().push(CodeLink {
                    item: item.clone(),
                    symbol: c.symbol.clone(),
                });
            }
        }
        by_repo
            .into_iter()
            .map(|(repo, mut links)| {
                links.sort();
                // With no links there is nothing to analyse.
                let analysed = links.is_empty() || current.contains_key(repo);
                let index = self.code_indexes.get(repo);
                CodeWork {
                    repo: repo.to_owned(),
                    links: CodeLinks {
                        feature: feature.clone(),
                        repo: repo.to_owned(),
                        links_version: f.docs.code_version,
                        links,
                    },
                    index: index
                        .and_then(|i| i.read.as_ref())
                        .map(|r| (r.commit.clone(), r.digest.clone())),
                    error: index
                        .filter(|i| i.failing())
                        .and_then(|i| i.error.as_ref())
                        .map(|e| (e.commit.clone(), e.code)),
                    analysed,
                }
            })
            .collect()
    }
}
