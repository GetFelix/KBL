//! Feature spaces: a feature's spec link, thread, rulings and proposals, and
//! the light that says whether everything the design asks for is recorded
//! (docs/design/feature-spaces.md).
//!
//! Only a person writes these records at format 30, except an agent's
//! `ruling_proposed` and `finding` thread entry, which the fold takes only
//! from the agent that holds an item under the feature. Who among people may
//! write which (owner, decider, admin) is the tracker's check: the fold does
//! not read `org.events`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::decide::DecideNote;
use super::docs::{DerivedEdge, DocSpace};
use super::{Budget, Closure, DEFAULT_COST_MICROS, DEFAULT_REDOS, Item, Reject, Stage, State};
use crate::architecture::Edge;
use crate::artifact::ArtifactId;
use crate::names::{ItemId, Key};
use crate::work::{
    Actor, FORMAT_V31, FORMAT_V43, FORMAT_V44, MAX_AFFECTS, MAX_COMMIT, MAX_COVERS,
    MAX_FEATURE_DEPTH, MAX_FEATURE_FIELD, MAX_FEATURE_ITEMS, MAX_FEATURE_REASON,
    MAX_FINDINGS_PER_AGENT, MAX_OPEN_AGENT_PROPOSALS, MAX_OPEN_PER_AGENT, MAX_OPEN_PER_PERSON,
    MAX_OPEN_PERSON_PROPOSALS, MAX_OPEN_UPSTREAM_PROPOSALS, MAX_PROPOSALS, MAX_PROPOSALS_PER_AGENT,
    MAX_PROPOSALS_PER_PERSON, MAX_PUBLISHED, MAX_RULING_EDGES, MAX_RULING_TEXT, MAX_RULING_TITLE,
    MAX_RULINGS, MAX_THREAD_ENTRIES, MAX_THREAD_FINDINGS, MAX_THREAD_FINDINGS_PER_ATTEMPT,
    MAX_THREAD_TEXT, MAX_TITLE, MAX_UPSTREAM_NAME, MAX_UPSTREAM_PROPOSALS_PER_MARKER,
    MAX_UPSTREAM_URL, MAX_WRITEBACK_RETRIES, Source, SourceChange, Target, ThreadKind, WorkKind,
    WorkLogged, WorkRecord,
};

/// A feature as its records left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feature {
    pub owner: Key,
    /// The issue that seeded it, as a link only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<SpecLink>,
    /// Published spec commits, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub published: Vec<SpecCommit>,
    /// Thread entries in order; entry `n` is at index `n - 1`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread: Vec<ThreadNote>,
    /// Every ruling ever committed, superseded ones included; ruling `n` is at index `n - 1`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rulings: Vec<Ruling>,
    /// Proposal `p` is at index `p - 1`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<RulingProposal>,
    /// One per ruling committed on a feature with an upstream issue, in ruling
    /// order. Nothing reads it for the light, so a stuck one holds nothing back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writebacks: Vec<WriteBack>,
    /// The upstream `/decide` commands handled, committed or refused, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decides: Vec<DecideNote>,
    /// Every upstream comment with an id at or below this has reached a final
    /// outcome. The next read starts after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands_through: Option<u64>,
    /// The ruling set's version: the offset of the last record that changed
    /// it, which is the feature's creation until the first ruling.
    pub version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<FeatureClosure>,
    /// The feature's docs, their links and the edges derived from them. Format 31.
    #[serde(default, skip_serializing_if = "DocSpace::is_empty")]
    pub docs: DocSpace,
}

/// The file that holds a feature's spec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecLink {
    pub repo: String,
    pub path: String,
    pub at: u64,
}

/// One published commit of the spec and the rulings its publisher says it writes in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecCommit {
    pub commit: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covers: Vec<u32>,
    pub by: Key,
    pub at: u64,
    /// The artifact id of the file at this commit, once ingest has stored it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

/// A thread entry. Its text stays in the record at `at`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadNote {
    pub n: u32,
    pub kind: ThreadKind,
    pub by: Key,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<u32>,
    /// Who an agent's `finding` speaks for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// The offset of the `thread_resolved` that resolved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<u64>,
}

/// The comment that tells a feature's upstream issue about a committed ruling.
/// The fold queues it with the commit and ingest's records settle it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteBack {
    pub ruling: u32,
    pub state: WriteBackState,
    /// Times a person put it back in the queue after a failure.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retries: u8,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum WriteBackState {
    /// Waiting for ingest.
    Queued,
    /// Posted, or found already there, at `url`. Final.
    Posted { url: String, at: u64 },
    /// Ingest gave up, for `why`. A person can retry.
    Failed { why: String, at: u64 },
}

/// A committed ruling. Kept inline because every claim under the feature carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ruling {
    pub n: u32,
    pub title: String,
    pub text: String,
    pub by: Key,
    pub at: u64,
    /// The newest published spec commit when it was committed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supersedes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_proposal: Option<u32>,
    /// The upstream comment whose `/decide` committed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// Links between components it decides. Format 61.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<Edge>,
}

/// A suggested ruling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulingProposal {
    pub p: u32,
    pub title: String,
    pub text: String,
    pub by: Key,
    pub at: u64,
    /// When the proposal was logged, in milliseconds since the epoch.
    #[serde(default)]
    pub at_ms: u64,
    /// The agent, item and attempt behind an agent's proposal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// The heading slug or JSON pointer of a doc it is about. Format 31.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub state: ProposalState,
    /// The offset of the accept or reject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<u64>,
    /// How an upstream proposal's comment differs now. The proposal keeps its text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_change: Option<SourceChange>,
    /// Links between components it would decide. Format 61.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<Edge>,
}

/// Why an item is stale and the `rework` item that redoes it. The item is
/// stale until that rework is done.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stale {
    pub rework: ItemId,
    /// The offset of the record that made it stale.
    pub at: u64,
    /// The ruling whose `affects` named it; none when a person marked it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruling: Option<u32>,
    /// The ruling that one superseded, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalState {
    Open,
    /// Accepted as ruling number `ruling`.
    Accepted {
        ruling: u32,
    },
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureClosure {
    pub by: Key,
    pub at: u64,
}

impl Feature {
    /// The ruling set: the rulings nothing superseded, in number order.
    pub fn current(&self) -> impl Iterator<Item = &Ruling> {
        self.rulings.iter().filter(|r| r.superseded_by.is_none())
    }

    pub fn ruling(&self, n: u32) -> Option<&Ruling> {
        self.rulings.get(index(n)?)
    }

    pub fn proposal(&self, p: u32) -> Option<&RulingProposal> {
        self.proposals.get(index(p)?)
    }

    /// Whether some published commit lists ruling `n`.
    pub fn covered(&self, n: u32) -> bool {
        self.published.iter().any(|c| c.covers.contains(&n))
    }

    /// The number the next committed ruling takes.
    pub(super) fn next_ruling(&self) -> u32 {
        count(self.rulings.len())
    }

    /// The proposal an accept reserved the next ruling for, if its ruling has not landed.
    pub fn reserved(&self) -> Option<u32> {
        let next = self.next_ruling();
        self.proposals
            .iter()
            .find(|p| p.state == ProposalState::Accepted { ruling: next })
            .map(|p| p.p)
    }
}

/// Whether `it` is still wanted: open, or finished as done. A dropped item is not.
fn wanted(it: &Item) -> bool {
    matches!(it.closed, None | Some(Closure::Completed | Closure::Merged))
}

/// The index of 1-based number `n`.
fn index(n: u32) -> Option<usize> {
    usize::try_from(n.checked_sub(1)?).ok()
}

/// The 1-based number after `len` entries. The caps keep it far below `u32::MAX`.
fn count(len: usize) -> u32 {
    u32::try_from(len).map_or(u32::MAX, |n| n.saturating_add(1))
}

/// A feature's light. `Closed` is a feature a person closed; the rest are
/// the design's four colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Light {
    Green,
    Amber,
    Red,
    Gray,
    Closed,
}

/// A linked doc whose newest read failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocError {
    pub doc: u32,
    pub code: String,
}

/// The light and every count behind it, so the page can say why. Lists are
/// numbers and ids in ascending order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeatureLight {
    pub light: Light,
    pub open: bool,
    pub spec_published: bool,
    pub open_proposals: Vec<u32>,
    /// An accepted proposal whose ruling is not written yet. Until it is, no
    /// other ruling can be committed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserved: Option<u32>,
    /// Unresolved thread entries of kind `question`.
    pub open_questions: Vec<u32>,
    /// Current rulings no published commit covers.
    pub uncovered: Vec<u32>,
    /// Items under the feature that wait on a person.
    pub needs_you: Vec<ItemId>,
    pub budget_spent: bool,
    /// Items under the feature that are not done, or dropped by a person.
    pub not_done: Vec<ItemId>,
    /// Items a ruling or a person made stale whose rework is not done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stale: Vec<ItemId>,
    /// `rework` items still open.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open_rework: Vec<ItemId>,
    /// Derived edges the fold skipped for a cycle, between items not yet
    /// finished. Format 31.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_skipped: Vec<DerivedEdge>,
    /// Derived edges left out over the per-item cap, between items not yet
    /// finished. Format 31.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub derived_omitted: Vec<DerivedEdge>,
    /// Linked docs whose newest read failed, by doc number and error code.
    /// Format 31.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doc_errors: Vec<DocError>,
    /// Items under the feature, and those that are not `split` items.
    pub items: u32,
    pub work_items: u32,
}

impl State {
    /// Whether commit `commit` of feature `id`'s spec may be published: ingest
    /// read it as the doc the spec link names after the log took format 43
    /// (a read from before says nothing about proofs), and in that read every section
    /// that states a requirement names a proof, and every scenario a proof
    /// names is one the feature's holdout scenarios hold. Format 43.
    pub(crate) fn publish_ready(
        &self,
        id: &ItemId,
        f: &Feature,
        commit: &str,
    ) -> Result<(), Reject> {
        let link = f.spec.as_ref().ok_or(Reject::MissingField)?;
        let read = f
            .docs
            .docs
            .values()
            .filter(|d| d.repo == link.repo && d.path == link.path)
            .filter_map(|d| d.read.as_ref())
            .find(|r| r.commit == commit && r.gated)
            .ok_or(Reject::SpecUnread)?;
        if !read.summary.unproven.is_empty() {
            return Err(Reject::Unproven);
        }
        // Only a read from format 52 lists them.
        if !read.summary.unshaped.is_empty() {
            return Err(Reject::Unshaped);
        }
        let held = self
            .holdouts
            .get(id)
            .map(|h| h.names.as_slice())
            .unwrap_or_default();
        if read
            .summary
            .proofs
            .iter()
            .any(|p| p.kind == crate::doc_read::ProofKind::Scenario && !held.contains(&p.name))
        {
            return Err(Reject::UnknownProof);
        }
        Ok(())
    }

    /// The feature `item` belongs to: its root, when that is a feature.
    pub fn feature_of(&self, item: &ItemId) -> Option<&ItemId> {
        let root = &self.items.get(item)?.root;
        self.features.contains_key(root).then_some(root)
    }

    /// The board stage of a feature root: never Ready, since it is never claimed.
    pub(super) fn feature_stage(&self, id: &ItemId, f: &Feature) -> Stage {
        if f.closed.is_some() {
            Stage::Closed
        } else if self.needs_you(id).is_some() {
            Stage::NeedsYou
        } else {
            Stage::Blocked
        }
    }

    /// The features `person` holds unfinished work under: one pass over the
    /// items, counting what `feature_light` counts as not done.
    pub fn features_held_by(&self, person: &Key) -> BTreeSet<ItemId> {
        let mut out = BTreeSet::new();
        for i in self.items.values() {
            let mine = matches!(&i.assignee, Some(crate::work::Assignee::Person(p)) if p == person);
            if mine
                && i.root != i.id
                && self.features.contains_key(&i.root)
                && !self.finished(i)
                && !self.moot_rework(i)
            {
                out.insert(i.root.clone());
            }
        }
        out
    }

    /// The light of feature `id`, from recorded fields only. Gray (no spec
    /// published) is checked first, then red (a person must act), then amber
    /// (agents have work), so the most urgent reason shows.
    pub fn feature_light(&self, id: &ItemId) -> Option<FeatureLight> {
        let under: Vec<&Item> = self
            .items
            .values()
            .filter(|i| i.root == *id && i.id != *id)
            .collect();
        self.light_of(id, &under)
    }

    /// Every feature's light, from one pass over the items instead of one per
    /// feature. Equal to `feature_light` for each id.
    pub fn feature_lights(&self) -> BTreeMap<ItemId, FeatureLight> {
        let mut groups: BTreeMap<&ItemId, Vec<&Item>> =
            self.features.keys().map(|id| (id, Vec::new())).collect();
        for i in self.items.values().filter(|i| i.root != i.id) {
            if let Some(g) = groups.get_mut(&i.root) {
                g.push(i);
            }
        }
        groups
            .into_iter()
            .filter_map(|(id, under)| Some((id.clone(), self.light_of(id, &under)?)))
            .collect()
    }

    /// The light of feature `id` given the items under it, in item order.
    fn light_of(&self, id: &ItemId, under: &[&Item]) -> Option<FeatureLight> {
        let f = self.features.get(id)?;
        let root = self.items.get(id)?;
        let open_proposals: Vec<u32> = f
            .proposals
            .iter()
            .filter(|p| p.state == ProposalState::Open)
            .map(|p| p.p)
            .collect();
        let open_questions: Vec<u32> = f
            .thread
            .iter()
            .filter(|e| e.kind == ThreadKind::Question && e.resolved.is_none())
            .map(|e| e.n)
            .collect();
        let uncovered: Vec<u32> = f
            .current()
            .filter(|r| !f.covered(r.n))
            .map(|r| r.n)
            .collect();
        let needs_you: Vec<ItemId> = under
            .iter()
            .filter(|i| self.needs_you(&i.id).is_some())
            .map(|i| i.id.clone())
            .collect();
        let not_done: Vec<ItemId> = under
            .iter()
            .filter(|i| !self.finished(i) && !self.moot_rework(i))
            .map(|i| i.id.clone())
            .collect();
        let stale: Vec<ItemId> = under
            .iter()
            .filter(|i| self.is_stale(i))
            .map(|i| i.id.clone())
            .collect();
        let open_rework: Vec<ItemId> = under
            .iter()
            .filter(|i| i.work == WorkKind::Rework && i.closed.is_none())
            .filter(|i| !self.moot_rework(i))
            .map(|i| i.id.clone())
            .collect();
        let work_items = under
            .iter()
            .filter(|i| {
                !matches!(
                    i.work,
                    WorkKind::Split | WorkKind::SpecUpdate | WorkKind::Rework | WorkKind::Analysis
                )
            })
            .count();
        let budget_spent = root.over_budget;
        let open = f.closed.is_none();
        let spec_published = !f.published.is_empty();
        let reserved = f.reserved();
        // A skipped or omitted edge between finished items orders nothing, so it is no alarm.
        let live =
            |e: &&DerivedEdge| !self.is_closed(&e.waiter) && !self.is_closed(&e.prerequisite);
        let derived_skipped: Vec<DerivedEdge> = f
            .docs
            .derived
            .skipped
            .iter()
            .filter(live)
            .cloned()
            .collect();
        let derived_omitted: Vec<DerivedEdge> = f
            .docs
            .derived
            .omitted
            .iter()
            .filter(live)
            .cloned()
            .collect();
        let doc_errors: Vec<DocError> = f
            .docs
            .docs
            .iter()
            .filter(|(_, d)| d.read_failing())
            .filter_map(|(n, d)| {
                Some(DocError {
                    doc: *n,
                    code: d.read_error.as_ref()?.code.clone(),
                })
            })
            .collect();
        let red = !open_proposals.is_empty()
            || !derived_skipped.is_empty()
            || !derived_omitted.is_empty()
            || !doc_errors.is_empty()
            || reserved.is_some()
            || !open_questions.is_empty()
            || !uncovered.is_empty()
            || !stale.is_empty()
            || !open_rework.is_empty()
            || !needs_you.is_empty()
            || budget_spent;
        let light = if !open {
            Light::Closed
        } else if !spec_published {
            Light::Gray
        } else if red {
            Light::Red
        } else if !not_done.is_empty() || work_items == 0 {
            Light::Amber
        } else {
            Light::Green
        };
        Some(FeatureLight {
            light,
            open,
            spec_published,
            open_proposals,
            reserved,
            open_questions,
            uncovered,
            needs_you,
            budget_spent,
            not_done,
            stale,
            open_rework,
            derived_skipped,
            derived_omitted,
            doc_errors,
            items: u32::try_from(under.len()).unwrap_or(u32::MAX),
            work_items: u32::try_from(work_items).unwrap_or(u32::MAX),
        })
    }

    /// The ruling set's version a claim of `item` carries: the feature's
    /// current one, or none for an item under no feature.
    pub fn rulings_version_of(&self, item: &ItemId) -> Option<u64> {
        let root = self.feature_of(item).filter(|r| **r != *item)?;
        self.features.get(root).map(|f| f.version)
    }

    /// Whether `version` is one the feature of `item` has had: `item` must be
    /// under a feature, and the set cannot be read at a version it has not reached.
    pub(super) fn feature_version_of(&self, item: &ItemId, version: u64) -> Result<(), Reject> {
        let root = self.feature_of(item).filter(|r| *r != item);
        let f = root.and_then(|r| self.features.get(r));
        if version > f.ok_or(Reject::NotAFeature)?.version {
            return Err(Reject::BadNumber);
        }
        Ok(())
    }

    /// Folds `rulings_seen`: the holder of an item under a feature says it read
    /// the set at `version`, and the item's built-on version moves up to it.
    /// Never down, so an old read cannot hide that the set moved.
    pub(super) fn rulings_seen(
        &mut self,
        item: &ItemId,
        version: u64,
        rec: &WorkLogged,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Agent {
            return Err(Reject::ActorNotAllowed);
        }
        let it = self.item(item)?;
        match &it.hold {
            Some(h) if h.by == rec.by && it.closed.is_none() => {}
            _ => return Err(Reject::NotHolder),
        }
        self.feature_version_of(item, version)?;
        if it.rulings_built_on.is_some_and(|b| version < b) {
            return Err(Reject::BadNumber);
        }
        self.item_mut(item)?.rulings_built_on = Some(version);
        Ok(())
    }

    /// Whether `src` is the writer of `rec`: the agent itself, holding an item
    /// under feature `id` on that attempt. A claim that has ended no longer speaks.
    pub(super) fn check_source(
        &self,
        id: &ItemId,
        rec: &WorkLogged,
        src: &Source,
    ) -> Result<(), Reject> {
        let Source::Agent {
            agent,
            item,
            attempt,
        } = src
        else {
            return Err(Reject::ActorNotAllowed);
        };
        if *agent != rec.by {
            return Err(Reject::ActorNotAllowed);
        }
        let it = self.items.get(item).ok_or(Reject::UnknownItem)?;
        if item == id || self.feature_of(item) != Some(id) {
            return Err(Reject::NotAFeature);
        }
        match &it.hold {
            Some(h) if h.by == rec.by && h.attempt == *attempt && it.closed.is_none() => Ok(()),
            _ => Err(Reject::NotHolder),
        }
    }

    /// Whether an upstream proposal `src` may be added to feature `id`: it names
    /// the feature's own source, repo and upstream issue, no earlier proposal
    /// came from the same comment, and the feature's room for upstream
    /// proposals is not used up. Agents' proposals are counted apart.
    fn check_upstream(&self, id: &ItemId, src: &Source, f: &Feature) -> Result<(), Reject> {
        let Source::Upstream {
            source,
            repo,
            issue,
            comment,
            author,
            url,
            digest,
            marked_by,
        } = src
        else {
            return Err(Reject::ActorNotAllowed);
        };
        let target = self
            .items
            .get(id)
            .and_then(|it| it.target.as_ref())
            .ok_or(Reject::NotAFeature)?;
        if *source != target.source
            || *repo != target.repo
            || f.upstream.as_deref() != Some(issue.as_str())
        {
            return Err(Reject::BadSpec);
        }
        if comment.is_empty() || author.is_empty() || url.is_empty() {
            return Err(Reject::MissingField);
        }
        if comment.len() > MAX_UPSTREAM_NAME
            || author.len() > MAX_UPSTREAM_NAME
            || marked_by.len() > MAX_UPSTREAM_NAME
            || url.len() > MAX_UPSTREAM_URL
        {
            return Err(Reject::TooLong);
        }
        // The page links it, so it must be a web link and nothing a browser runs.
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return Err(Reject::BadSpec);
        }
        ArtifactId::parse(digest).map_err(|_| Reject::BadSpec)?;
        let upstream = || {
            f.proposals.iter().filter_map(|q| match &q.source {
                Some(Source::Upstream {
                    comment, marked_by, ..
                }) => Some((q, comment, marked_by)),
                _ => None,
            })
        };
        // Any state: a rejected proposal is not made again by the next sync.
        if upstream().any(|(_, c, _)| c == comment) {
            return Err(Reject::Duplicate);
        }
        // The open count frees as proposals are decided; one writer's lifetime
        // share does not, and does not touch another writer's.
        if upstream().filter(|(_, _, m)| *m == marked_by).count()
            >= MAX_UPSTREAM_PROPOSALS_PER_MARKER
            || upstream()
                .filter(|(q, _, _)| q.state == ProposalState::Open)
                .count()
                >= MAX_OPEN_UPSTREAM_PROPOSALS
        {
            return Err(Reject::LimitReached);
        }
        Ok(())
    }

    /// Folds one feature record. Every refusal comes before the first change.
    pub(super) fn feature_step(&mut self, offset: u64, rec: &WorkLogged) -> Result<(), Reject> {
        // An agent writes only a proposal or a finding. Ingest, which writes as
        // the tracker, writes only an upstream proposal and the two records
        // about what it read. The per-kind checks below say who may write each.
        let by_agent = matches!(
            &rec.record,
            WorkRecord::RulingProposed { .. }
                | WorkRecord::ThreadEntry {
                    entry_kind: ThreadKind::Finding,
                    ..
                }
        );
        let by_ingest = matches!(
            &rec.record,
            WorkRecord::RulingProposed { .. }
                | WorkRecord::SpecFetched { .. }
                | WorkRecord::ProposalSourceChanged { .. }
                | WorkRecord::WritebackPosted { .. }
                | WorkRecord::WritebackFailed { .. }
                | WorkRecord::CommandsRead { .. }
        );
        let only_ingest = matches!(
            &rec.record,
            WorkRecord::SpecFetched { .. }
                | WorkRecord::ProposalSourceChanged { .. }
                | WorkRecord::WritebackPosted { .. }
                | WorkRecord::WritebackFailed { .. }
                | WorkRecord::CommandsRead { .. }
        );
        let allowed = match rec.actor {
            Actor::Person => !only_ingest,
            Actor::Agent => by_agent,
            Actor::Tracker => by_ingest,
        };
        if !allowed {
            return Err(Reject::ActorNotAllowed);
        }
        if let WorkRecord::FeatureCreated {
            item,
            title,
            owner,
            source,
            repo,
            upstream,
            items,
            max_depth,
        } = &rec.record
        {
            if self.items.contains_key(item) {
                return Err(Reject::Duplicate);
            }
            if title.is_empty()
                || source.is_empty()
                || repo.is_empty()
                || upstream.as_ref().is_some_and(String::is_empty)
                || *items == 0
                || *max_depth == 0
            {
                return Err(Reject::MissingField);
            }
            let field_long = [source, repo]
                .into_iter()
                .chain(upstream)
                .any(|s| s.len() > MAX_FEATURE_FIELD);
            if title.len() > MAX_TITLE || field_long {
                return Err(Reject::TooLong);
            }
            let mut root = Self::blank(item, WorkKind::Feature, title);
            root.accepted = true;
            root.target = Some(Target {
                source: source.clone(),
                repo: repo.clone(),
            });
            self.budgets.insert(
                item.clone(),
                Budget {
                    // The feature takes one of its tree's slots, as any root does.
                    items_left: items - 1,
                    max_depth: *max_depth,
                    cost_left_micros: DEFAULT_COST_MICROS,
                    redos_per_item: DEFAULT_REDOS,
                    asks_left: None,
                },
            );
            self.new_item(root);
            self.features.insert(
                item.clone(),
                Feature {
                    owner: owner.clone(),
                    upstream: upstream.clone(),
                    spec: None,
                    published: Vec::new(),
                    thread: Vec::new(),
                    rulings: Vec::new(),
                    proposals: Vec::new(),
                    writebacks: Vec::new(),
                    decides: Vec::new(),
                    commands_through: None,
                    version: offset,
                    closed: None,
                    docs: DocSpace::default(),
                },
            );
            return Ok(());
        }
        let id = rec.record.item().ok_or(Reject::NotAFeature)?;
        let f = self.features.get(id).ok_or(Reject::NotAFeature)?;
        if let WorkRecord::FeatureReopened { reason, .. } = &rec.record {
            check_reason(reason)?;
            if f.closed.is_none() {
                return Err(Reject::NotClosed);
            }
            self.feature_mut(id)?.closed = None;
            return Ok(());
        }
        // Nothing is queued while closed: a reopen does not release what was refused.
        if f.closed.is_some() {
            return Err(Reject::FeatureClosed);
        }
        let by = rec.by.clone();
        match &rec.record {
            WorkRecord::FeatureOwnerSet { owner, .. } => {
                if f.owner == *owner {
                    return Err(Reject::NoChange);
                }
                self.feature_mut(id)?.owner = owner.clone();
            }
            WorkRecord::SpecLinked { repo, path, .. } => {
                if repo.is_empty() || path.is_empty() {
                    return Err(Reject::MissingField);
                }
                if repo.len() > MAX_FEATURE_FIELD || path.len() > MAX_FEATURE_FIELD {
                    return Err(Reject::TooLong);
                }
                if f.spec
                    .as_ref()
                    .is_some_and(|l| l.repo == *repo && l.path == *path)
                {
                    return Err(Reject::NoChange);
                }
                let f = self.feature_mut(id)?;
                // Commits of another file say nothing about this one: they no
                // longer count as published or covering. They stay on the log.
                f.published.clear();
                f.spec = Some(SpecLink {
                    repo: repo.clone(),
                    path: path.clone(),
                    at: offset,
                });
            }
            WorkRecord::SpecPublished {
                commit,
                covers,
                resplit,
                ..
            } => {
                let link = f.spec.as_ref().ok_or(Reject::MissingField)?.at;
                // Length first: the repeat check below is quadratic.
                if commit.len() > MAX_COMMIT || covers.len() > MAX_COVERS {
                    return Err(Reject::BadSpec);
                }
                let hex = commit.len() == 40
                    && commit
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
                let repeats = covers
                    .iter()
                    .enumerate()
                    .any(|(i, n)| covers[..i].contains(n));
                // A cover may name a superseded ruling: it was written in, and stays so.
                let unknown = covers.iter().any(|n| f.ruling(*n).is_none());
                if !hex || repeats || unknown {
                    return Err(Reject::BadSpec);
                }
                // From format 43 a commit publishes only once ingest has read it
                // as the spec doc and every requirement in it names its proof.
                if self.format() >= FORMAT_V43 {
                    self.publish_ready(id, f, commit)?;
                }
                // The same commit again says nothing new unless it covers more or asks to split.
                let said = f.published.last().filter(|c| c.commit == *commit);
                if !*resplit && said.is_some_and(|c| covers.iter().all(|n| c.covers.contains(n))) {
                    return Err(Reject::NoChange);
                }
                let first = f.published.is_empty();
                let f = self.feature_mut(id)?;
                f.published.push(SpecCommit {
                    commit: commit.clone(),
                    covers: covers.clone(),
                    by,
                    at: offset,
                    digest: None,
                });
                // Past the cap the oldest commit leaves. What it covered stays
                // covered, but only the rulings still current: a superseded one
                // no longer counts, so the set cannot outgrow the ruling cap.
                if f.published.len() > MAX_PUBLISHED {
                    let old = f.published.remove(0);
                    let current: BTreeSet<u32> = f.current().map(|r| r.n).collect();
                    let head = &mut f.published[0].covers;
                    head.retain(|n| current.contains(n));
                    let mut kept: BTreeSet<u32> = head.iter().copied().collect();
                    for n in old.covers {
                        if current.contains(&n) && kept.insert(n) {
                            head.push(n);
                        }
                    }
                }
                if first || *resplit {
                    let title = format!("Split the spec at {}", &commit[..7]);
                    let entries = [("spec", link), ("published", offset)];
                    self.open_feature_item(id, WorkKind::Split, &title, offset, entries);
                }
                // From format 31 the first publish also asks an agent to map the docs.
                if first && self.format() >= FORMAT_V31 && self.open_analysis(id).is_none() {
                    let title = format!("Analyse the docs at {}", &commit[..7]);
                    let entries = [("spec", link), ("published", offset)];
                    self.open_feature_item(id, WorkKind::Analysis, &title, offset, entries);
                }
            }
            WorkRecord::PlanApproved { split, .. } => {
                let s = self.items.get(split).ok_or(Reject::UnknownItem)?;
                if s.root != *id {
                    return Err(Reject::OutsideFeature);
                }
                if s.work != WorkKind::Split || !s.gated {
                    return Err(Reject::NoPlan);
                }
                if s.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // Only a finished plan is approved: the agent first posts it and says done.
                if !self.plan_waiting(split, s) {
                    return Err(Reject::NotReady);
                }
                // The split ends here, and only it: its children become live work.
                self.item_mut(split)?.closed = Some(Closure::Completed);
                self.track(split);
            }
            WorkRecord::ThreadEntry {
                n,
                entry_kind,
                text,
                reply_to,
                source,
                ..
            } => {
                if count(f.thread.len()) > MAX_THREAD_ENTRIES {
                    return Err(Reject::LimitReached);
                }
                if *n != count(f.thread.len()) {
                    return Err(Reject::BadNumber);
                }
                check_text(text, MAX_THREAD_TEXT)?;
                if reply_to.is_some_and(|r| r == 0 || r >= *n) {
                    return Err(Reject::UnknownEntry);
                }
                match (rec.actor, entry_kind, source) {
                    (Actor::Person, ThreadKind::Finding, _) => {
                        return Err(Reject::ActorNotAllowed);
                    }
                    (Actor::Agent, ThreadKind::Finding, Some(src)) => {
                        // A finding stands alone: it answers no one.
                        if reply_to.is_some() {
                            return Err(Reject::UnknownEntry);
                        }
                        self.check_source(id, rec, src)?;
                        let mine = |n: &ThreadNote| n.source.as_ref() == Some(src);
                        let agents = || f.thread.iter().filter(|n| n.source.is_some());
                        // Only unresolved findings count feature-wide, so a decider
                        // resolving them frees room; the per-agent share is lifetime.
                        if agents().filter(|n| n.resolved.is_none()).count() >= MAX_THREAD_FINDINGS
                            || agents().filter(|n| n.by == by).count() >= MAX_FINDINGS_PER_AGENT
                            || f.thread.iter().filter(|n| mine(n)).count()
                                >= MAX_THREAD_FINDINGS_PER_ATTEMPT
                        {
                            return Err(Reject::LimitReached);
                        }
                    }
                    (Actor::Person, _, None) => {}
                    // Anyone else, or a person with a source of their own.
                    _ => return Err(Reject::ActorNotAllowed),
                }
                self.feature_mut(id)?.thread.push(ThreadNote {
                    n: *n,
                    kind: *entry_kind,
                    by,
                    at: offset,
                    reply_to: *reply_to,
                    source: source.clone(),
                    resolved: None,
                });
            }
            WorkRecord::ThreadResolved { entry, .. } => {
                let i = index(*entry)
                    .filter(|i| *i < f.thread.len())
                    .ok_or(Reject::UnknownEntry)?;
                if f.thread[i].resolved.is_some() {
                    return Err(Reject::NoChange);
                }
                self.feature_mut(id)?.thread[i].resolved = Some(offset);
            }
            WorkRecord::RulingCommitted {
                n,
                title,
                text,
                supersedes,
                from_proposal,
                expected_version,
                affects,
                edges,
                ..
            } => {
                check_text(title, MAX_RULING_TITLE)?;
                check_text(text, MAX_RULING_TEXT)?;
                check_ruling_edges(edges)?;
                // The committer must have read the set as it is now, so two
                // deciders cannot commit past each other unseen.
                if *expected_version != f.version {
                    return Err(Reject::RulingsMoved);
                }
                if *n != f.next_ruling() {
                    return Err(Reject::BadNumber);
                }
                // An accept reserves the next number for its own ruling.
                match (f.reserved(), from_proposal) {
                    (None, None) => {}
                    (Some(p), Some(q)) if p == *q => {}
                    (Some(_), None) => return Err(Reject::BadNumber),
                    (_, Some(q)) => {
                        f.proposal(*q).ok_or(Reject::UnknownEntry)?;
                        return Err(Reject::ProposalClosed);
                    }
                }
                // Only a current ruling may be superseded, so a chain is a line.
                if let Some(old) = supersedes {
                    if f.ruling(*old).is_none_or(|r| r.superseded_by.is_some()) {
                        return Err(Reject::NotCurrent);
                    }
                } else if f.current().count() >= MAX_RULINGS {
                    return Err(Reject::TooManyRulings);
                }
                // Checked with the rest, before the ruling lands: a bad item writes nothing.
                if !affects.is_empty() {
                    self.check_marks(id, affects)?;
                }
                let spec_commit = f.published.last().map(|c| c.commit.clone());
                let link = f.spec.as_ref().map(|l| l.at);
                let seen = f.published.last().map(|c| c.at);
                let f = self.feature_mut(id)?;
                if let Some(i) = supersedes.and_then(index) {
                    f.rulings[i].superseded_by = Some(*n);
                }
                f.rulings.push(Ruling {
                    n: *n,
                    title: title.clone(),
                    text: text.clone(),
                    by,
                    at: offset,
                    spec_commit,
                    supersedes: *supersedes,
                    superseded_by: None,
                    from_proposal: *from_proposal,
                    via: None,
                    edges: edges.clone(),
                });
                f.version = offset;
                // Only a feature with an upstream issue has anyone to tell.
                if f.upstream.is_some() {
                    f.writebacks.push(WriteBack {
                        ruling: *n,
                        state: WriteBackState::Queued,
                        retries: 0,
                    });
                }
                // With no spec linked there is nothing to edit; the person writes
                // it in and publishes with `covers`.
                if let Some(link) = link {
                    let title = format!("Write D{n} into the spec: {title}")
                        .chars()
                        .take(MAX_TITLE)
                        .collect::<String>();
                    let mut entries = vec![("ruling", offset), ("spec", link)];
                    entries.extend(seen.map(|at| ("published", at)));
                    self.open_feature_item(id, WorkKind::SpecUpdate, &title, offset, entries);
                }
                self.mark_stale(offset, id, affects, Some(*n), *supersedes);
            }
            WorkRecord::FeatureBudgetRaised {
                items_left,
                max_depth,
                ..
            } => {
                let b = self.budgets.get(id).ok_or(Reject::UnknownItem)?;
                let used = self.items.values().filter(|i| i.root == *id).count();
                let total = u64::from(*items_left) + used as u64;
                if *items_left < b.items_left
                    || *max_depth < b.max_depth
                    || *max_depth > MAX_FEATURE_DEPTH
                    || total > u64::from(MAX_FEATURE_ITEMS)
                {
                    return Err(Reject::BadBudget);
                }
                let b = self.budgets.get_mut(id).ok_or(Reject::UnknownItem)?;
                b.items_left = *items_left;
                b.max_depth = *max_depth;
                self.item_mut(id)?.over_budget = false;
            }
            WorkRecord::ItemMarkedStale { items, why, .. } => {
                check_reason(why)?;
                if items.is_empty() {
                    return Err(Reject::BadAffects);
                }
                self.check_marks(id, items)?;
                self.mark_stale(offset, id, items, None, None);
            }
            WorkRecord::RulingProposed {
                p,
                title,
                text,
                source,
                section,
                edges,
                ..
            } => {
                if *p != count(f.proposals.len()) {
                    return Err(Reject::BadNumber);
                }
                check_ruling_edges(edges)?;
                // An upstream comment names no links: only a person or an
                // agent working the feature proposes structure.
                if !edges.is_empty() && matches!(source, Some(Source::Upstream { .. })) {
                    return Err(Reject::ActorNotAllowed);
                }
                super::docs::check_section(section)?;
                check_text(title, MAX_RULING_TITLE)?;
                check_text(text, MAX_RULING_TEXT)?;
                // Length first: the counts below walk the list.
                if f.proposals.len() >= MAX_PROPOSALS {
                    return Err(Reject::LimitReached);
                }
                match (rec.actor, source) {
                    (Actor::Person, None) => {
                        let people = || f.proposals.iter().filter(|q| q.source.is_none());
                        let mine = |q: &&RulingProposal| q.by == by;
                        let open = |q: &&RulingProposal| q.state == ProposalState::Open;
                        // The share is lifetime; the open counts free as proposals are decided.
                        if people().filter(mine).count() >= MAX_PROPOSALS_PER_PERSON
                            || people().filter(open).count() >= MAX_OPEN_PERSON_PROPOSALS
                            || people().filter(open).filter(mine).count() >= MAX_OPEN_PER_PERSON
                        {
                            return Err(Reject::LimitReached);
                        }
                    }
                    (Actor::Agent, Some(src @ Source::Agent { .. })) => {
                        self.check_source(id, rec, src)?;
                        let agents = || {
                            f.proposals
                                .iter()
                                .filter(|q| matches!(q.source, Some(Source::Agent { .. })))
                        };
                        let mine = |q: &&RulingProposal| q.by == by;
                        let open = |q: &&RulingProposal| q.state == ProposalState::Open;
                        // The share is lifetime; the open counts free as proposals are decided.
                        if agents().filter(mine).count() >= MAX_PROPOSALS_PER_AGENT
                            || agents().filter(open).count() >= MAX_OPEN_AGENT_PROPOSALS
                            || agents().filter(open).filter(mine).count() >= MAX_OPEN_PER_AGENT
                        {
                            return Err(Reject::LimitReached);
                        }
                    }
                    (Actor::Tracker, Some(src @ Source::Upstream { .. })) => {
                        self.check_upstream(id, src, f)?;
                    }
                    _ => return Err(Reject::ActorNotAllowed),
                }
                self.feature_mut(id)?.proposals.push(RulingProposal {
                    p: *p,
                    title: title.clone(),
                    text: text.clone(),
                    by,
                    at: offset,
                    at_ms: rec.at_ms,
                    source: source.clone(),
                    section: section.clone(),
                    state: ProposalState::Open,
                    decided_at: None,
                    source_change: None,
                    edges: edges.clone(),
                });
            }
            WorkRecord::SpecFetched { commit, digest, .. } => {
                ArtifactId::parse(digest).map_err(|_| Reject::BadSpec)?;
                let of = |c: &&SpecCommit| c.commit == *commit;
                if !f.published.iter().any(|c| c.commit == *commit) {
                    return Err(Reject::BadSpec);
                }
                // The first copy stands: a commit names one file's bytes.
                if f.published
                    .iter()
                    .filter(of)
                    .any(|c| c.digest.as_ref().is_some_and(|d| d != digest))
                {
                    return Err(Reject::Duplicate);
                }
                if f.published.iter().filter(of).all(|c| c.digest.is_some()) {
                    return Err(Reject::NoChange);
                }
                for c in &mut self.feature_mut(id)?.published {
                    if c.commit == *commit {
                        c.digest = Some(digest.clone());
                    }
                }
            }
            WorkRecord::ProposalSourceChanged { p, change, .. } => {
                let i = open_proposal(f, *p)?;
                let prop = &f.proposals[i];
                let Some(Source::Upstream { digest: first, .. }) = &prop.source else {
                    return Err(Reject::NotAProposal);
                };
                // Back to the text it was read with is no change at all.
                let next = match change {
                    SourceChange::Edited { digest } => {
                        ArtifactId::parse(digest).map_err(|_| Reject::BadSpec)?;
                        (digest != first).then(|| change.clone())
                    }
                    SourceChange::Removed => Some(change.clone()),
                };
                if next == prop.source_change {
                    return Err(Reject::NoChange);
                }
                self.feature_mut(id)?.proposals[i].source_change = next;
            }
            WorkRecord::WritebackPosted { ruling, url, .. } => {
                let i = writeback(f, *ruling)?;
                if url.is_empty() {
                    return Err(Reject::MissingField);
                }
                if url.len() > MAX_UPSTREAM_URL {
                    return Err(Reject::TooLong);
                }
                if !url.starts_with("https://") && !url.starts_with("http://") {
                    return Err(Reject::BadSpec);
                }
                // Posted is final. A second worker that also posted, or found
                // the first one's comment, changes nothing.
                if matches!(f.writebacks[i].state, WriteBackState::Posted { .. }) {
                    return Err(Reject::Duplicate);
                }
                self.feature_mut(id)?.writebacks[i].state = WriteBackState::Posted {
                    url: url.clone(),
                    at: offset,
                };
            }
            WorkRecord::CommandsRead { through, .. } => {
                if *through == 0 {
                    return Err(Reject::BadSpec);
                }
                // Only forward: a late or replayed record cannot make ingest
                // read an old thread again.
                if f.commands_through.is_some_and(|t| *through <= t) {
                    return Err(Reject::NoChange);
                }
                self.feature_mut(id)?.commands_through = Some(*through);
            }
            WorkRecord::WritebackFailed { ruling, why, .. } => {
                let i = writeback(f, *ruling)?;
                check_reason(why)?;
                // A failure after the comment landed, or a second failure,
                // adds nothing.
                if f.writebacks[i].state != WriteBackState::Queued {
                    return Err(Reject::NoChange);
                }
                self.feature_mut(id)?.writebacks[i].state = WriteBackState::Failed {
                    why: why.clone(),
                    at: offset,
                };
            }
            WorkRecord::WritebackRetried { ruling, .. } => {
                let i = writeback(f, *ruling)?;
                if !matches!(f.writebacks[i].state, WriteBackState::Failed { .. }) {
                    return Err(Reject::NoChange);
                }
                if f.writebacks[i].retries >= MAX_WRITEBACK_RETRIES {
                    return Err(Reject::LimitReached);
                }
                let w = &mut self.feature_mut(id)?.writebacks[i];
                w.retries += 1;
                w.state = WriteBackState::Queued;
            }
            WorkRecord::ProposalAccepted { p, ruling, .. } => {
                let i = open_proposal(f, *p)?;
                if *ruling != f.next_ruling() || f.reserved().is_some() {
                    return Err(Reject::BadNumber);
                }
                let prop = &mut self.feature_mut(id)?.proposals[i];
                prop.state = ProposalState::Accepted { ruling: *ruling };
                prop.decided_at = Some(offset);
            }
            WorkRecord::ProposalRejected { p, reason, .. } => {
                let i = open_proposal(f, *p)?;
                check_reason(reason)?;
                let prop = &mut self.feature_mut(id)?.proposals[i];
                prop.state = ProposalState::Rejected;
                prop.decided_at = Some(offset);
            }
            WorkRecord::FeatureClosed { reason, .. } => {
                check_reason(reason)?;
                self.feature_mut(id)?.closed = Some(FeatureClosure { by, at: offset });
            }
            _ => return Err(Reject::NotAFeature),
        }
        Ok(())
    }

    /// Done for the light: merged or completed, or dropped by a person. A
    /// cancelled item counts as its cause does: the nearest ancestor that was
    /// not cancelled. Work an agent's `done` made moot is done only once that
    /// work is, and never counts as a person's drop.
    fn finished(&self, it: &Item) -> bool {
        let mut it = it;
        while it.closed == Some(Closure::Cancelled) {
            match it.parent.as_ref().and_then(|p| self.items.get(p)) {
                Some(parent) if parent.closed.is_some() => it = parent,
                // Cancelled under work that is still open: moot, not done yet.
                _ => return false,
            }
        }
        match it.closed {
            Some(Closure::Merged | Closure::Completed) => true,
            Some(Closure::Dismissed | Closure::Rejected) => !it.closed_by_sync,
            Some(Closure::Cancelled | Closure::Upstream) | None => false,
        }
    }

    /// Opens one tracker-made item directly under feature `id`, paid from its
    /// budget. One the budget cannot pay for is not opened and the feature
    /// goes red as over budget; the record that asked for it still lands, so
    /// a decision or a publish is never held back by the item count.
    pub(super) fn open_feature_item<'a>(
        &mut self,
        id: &ItemId,
        work: WorkKind,
        title: &str,
        offset: u64,
        entries: impl IntoIterator<Item = (&'a str, u64)>,
    ) {
        let item_id = feature_item_id(id, work, offset);
        // Check before charging: a taken id opens nothing and costs nothing.
        if self.items.contains_key(&item_id) {
            return;
        }
        let pays = self.budgets.get_mut(id).is_some_and(|b| {
            let pays = b.max_depth >= 1 && b.items_left > 0 && b.cost_left_micros > 0;
            if pays {
                b.items_left -= 1;
            }
            pays
        });
        if !pays {
            self.flag_over_budget(id);
            return;
        }
        let mut it = Self::blank(&item_id, work, title);
        it.parent = Some(id.clone());
        it.root = id.clone();
        it.depth = 1;
        it.accepted = true;
        // From format 44 what a split posts is a plan a person approves first.
        it.gated = work == WorkKind::Split && self.format() >= FORMAT_V44;
        for (key, at) in entries {
            it.context.insert(Key::new(key).expect("a valid key"), at);
        }
        self.new_item(it);
    }

    /// The plans of feature `id` nobody has approved yet: one for each open
    /// gated `split` directly under it, oldest first. Format 44.
    pub fn plans(&self, id: &ItemId) -> Vec<Plan> {
        let Some(root) = self.items.get(id) else {
            return Vec::new();
        };
        let budget = self.budgets.get(id).map(BudgetLeft::from);
        root.children
            .iter()
            .filter_map(|c| self.items.get(c))
            .filter(|s| s.work == WorkKind::Split && s.gated && s.closed.is_none())
            .map(|s| Plan {
                split: s.id.clone(),
                title: s.title.clone(),
                waiting: self.plan_waiting(&s.id, s),
                items: self
                    .open_children(&s.id)
                    .into_iter()
                    .filter_map(|c| self.items.get(c))
                    .map(|i| PlanItem {
                        id: i.id.clone(),
                        title: i.title.clone(),
                        work: i.work,
                        after: self.held_from(&i.id).cloned().collect(),
                    })
                    .collect(),
                budget: budget.clone(),
            })
            .collect()
    }

    /// The `split` item the publish at `offset` opened, if the budget paid for it.
    pub fn published_split(&self, feature: &ItemId, offset: u64) -> Option<&ItemId> {
        let id = feature_item_id(feature, WorkKind::Split, offset);
        self.items
            .get_key_value(&id)
            .filter(|(_, i)| i.parent.as_ref() == Some(feature) && i.work == WorkKind::Split)
            .map(|(k, _)| k)
    }

    /// Whether a publish on feature `id` is due to open a `split` item: the
    /// spec's first commit, or one sent with `resplit`. Asked before the publish.
    pub fn split_due(&self, id: &ItemId, resplit: bool) -> bool {
        resplit
            || self
                .features
                .get(id)
                .is_some_and(|f| f.published.is_empty())
    }

    /// What the publish at `offset` did about the split, given whether one was
    /// due ([`State::split_due`]). The tracker answers a publish with this, and
    /// [`preview_publish`] calls it on a copy, so the two cannot disagree.
    pub fn publish_split(&self, feature: &ItemId, offset: u64, due: bool) -> PublishSplit {
        match self.published_split(feature, offset) {
            Some(id) => PublishSplit::Opened(id.clone()),
            // The publish stands; the owner raises the budget and publishes again with `resplit`.
            None if due => PublishSplit::Refused,
            None => PublishSplit::NotDue,
        }
    }

    /// A `rework` item for an item since dropped: nothing left to redo, so it
    /// never holds the light.
    fn moot_rework(&self, it: &Item) -> bool {
        it.rework_of
            .as_ref()
            .and_then(|o| self.items.get(o))
            .is_some_and(|o| !wanted(o))
    }

    /// Whether `it` is stale: marked, still wanted (open or done, not
    /// dropped), and its rework not done.
    pub fn is_stale(&self, it: &Item) -> bool {
        wanted(it)
            && it
                .stale
                .as_ref()
                .and_then(|s| self.items.get(&s.rework))
                .is_some_and(|r| !self.finished(r))
    }

    /// Whether `items` may be marked stale under feature `id`: each is under
    /// it, was claimed, is open or done (not dropped), is no rework item and
    /// has no open rework, and the budget pays for one rework each.
    fn check_marks(&self, id: &ItemId, items: &[ItemId]) -> Result<(), Reject> {
        // The length first: the repeat check must never run on an oversized list.
        if items.len() > MAX_AFFECTS {
            return Err(Reject::BadAffects);
        }
        let mut seen = std::collections::HashSet::with_capacity(items.len());
        if !items.iter().all(|n| seen.insert(n)) {
            return Err(Reject::BadAffects);
        }
        for n in items {
            let it = self.items.get(n).ok_or(Reject::BadAffects)?;
            let open_rework = it
                .stale
                .as_ref()
                .and_then(|s| self.items.get(&s.rework))
                .is_some_and(|r| r.closed.is_none());
            let built = !it.paths.is_empty()
                && matches!(it.closed, None | Some(Closure::Completed | Closure::Merged));
            if it.root != *id
                || it.id == *id
                || it.work == WorkKind::Rework
                || !built
                || open_rework
            {
                return Err(Reject::BadAffects);
            }
        }
        let b = self.budgets.get(id).ok_or(Reject::UnknownItem)?;
        let deepest = items
            .iter()
            .filter_map(|n| self.items.get(n))
            .map(|i| i.depth)
            .max();
        let pays = u32::try_from(items.len()).is_ok_and(|n| n <= b.items_left)
            && deepest.is_none_or(|d| d <= b.max_depth)
            && (items.is_empty() || b.cost_left_micros > 0);
        if pays {
            Ok(())
        } else {
            Err(Reject::OverBudget)
        }
    }

    /// Marks each of `items` stale and opens its `rework` item beside it,
    /// paid from the feature's budget. `check_marks` has passed.
    fn mark_stale(
        &mut self,
        offset: u64,
        feature: &ItemId,
        items: &[ItemId],
        ruling: Option<u32>,
        replaced: Option<u32>,
    ) {
        let replaced_at = replaced
            .and_then(|n| self.features.get(feature)?.ruling(n))
            .map(|r| r.at);
        for n in items {
            let Some(it) = self.items.get(n) else {
                continue;
            };
            let id = derived_feature_id("rework", n, offset);
            let title: String = format!("Rework: {}", it.title).chars().take(200).collect();
            let mut r = Self::blank(&id, WorkKind::Rework, &title);
            r.parent = it.parent.clone();
            r.root = feature.clone();
            r.depth = it.depth;
            r.accepted = true;
            r.tier = it.tier;
            r.rework_of = Some(n.clone());
            // The item's own last decision tells the next agent where it got to.
            let so_far = it
                .paths
                .iter()
                .rev()
                .find_map(|p| p.decisions.last())
                .copied();
            for (name, at) in [
                (
                    if ruling.is_some() { "ruling" } else { "marked" },
                    Some(offset),
                ),
                ("replaced", replaced_at),
                ("so_far", so_far),
            ] {
                if let (Ok(entry), Some(at)) = (Key::new(name), at) {
                    r.context.insert(entry, at);
                }
            }
            if let Some(b) = self.budgets.get_mut(feature) {
                b.items_left = b.items_left.saturating_sub(1);
            }
            self.new_item(r);
            self.retro_signal(
                offset,
                super::RetroSignal {
                    kind: super::SignalKind::Rework,
                    item: id.clone(),
                    attempt: None,
                    at: offset,
                    severity: None,
                    group: None,
                },
            );
            if let Some(it) = self.items.get_mut(n) {
                it.stale = Some(Stale {
                    rework: id,
                    at: offset,
                    ruling,
                    replaced,
                });
            }
        }
    }

    fn feature_mut(&mut self, id: &ItemId) -> Result<&mut Feature, Reject> {
        self.features.get_mut(id).ok_or(Reject::NotAFeature)
    }
}

/// The index of proposal `p`, which must be open.
fn open_proposal(f: &Feature, p: u32) -> Result<usize, Reject> {
    let i = index(p)
        .filter(|i| *i < f.proposals.len())
        .ok_or(Reject::UnknownEntry)?;
    if f.proposals[i].state != ProposalState::Open {
        return Err(Reject::ProposalClosed);
    }
    Ok(i)
}

/// The write-back queued for ruling `n`.
fn writeback(f: &Feature, n: u32) -> Result<usize, Reject> {
    f.writebacks
        .iter()
        .position(|w| w.ruling == n)
        .ok_or(Reject::UnknownEntry)
}

fn check_text(text: &str, max: usize) -> Result<(), Reject> {
    if text.is_empty() {
        return Err(Reject::MissingField);
    }
    if text.len() > max {
        return Err(Reject::TooLong);
    }
    Ok(())
}

fn check_reason(reason: &str) -> Result<(), Reject> {
    check_text(reason, MAX_FEATURE_REASON)
}

/// The prefix of every id the fold derives for an item it opens under a
/// feature. A `proposed` naming one is refused, so a caller cannot take an id
/// before the fold derives it.
pub(super) const DERIVED_ID_PREFIX: &str = "fx-";

/// The id of the item a record at `offset` opens under a feature: the same on every replay.
/// What a spec publish did about the work split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishSplit {
    /// The `split` item it opened.
    Opened(ItemId),
    /// A split was due and the budget could not pay for it: `split_refused`.
    Refused,
    /// No split was due: a later commit, sent without `resplit`.
    NotDue,
}

impl PublishSplit {
    /// The `split_refused` a publish answers with when the budget cannot pay.
    pub const REFUSED: &'static str = "over_budget";
}

/// A gated split's plan as the feature page shows it: the items its agent
/// posted, in the order it posted them, each with the items it waits on, and
/// the feature's budget after them. Format 44.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub split: ItemId,
    pub title: String,
    /// The agent has finished and the plan waits on a person to approve it or
    /// close the split; false while the agent is still posting it.
    pub waiting: bool,
    pub items: Vec<PlanItem>,
    pub budget: Option<BudgetLeft>,
}

/// One item of a [`Plan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlanItem {
    pub id: ItemId,
    pub title: String,
    pub work: WorkKind,
    /// What it waits on, by hard link or derived edge: it runs after these.
    pub after: Vec<ItemId>,
}

/// A feature's work budget as the split preview shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BudgetLeft {
    pub items_left: u32,
    pub max_depth: u8,
    pub cost_left_micros: u64,
}

impl From<&Budget> for BudgetLeft {
    fn from(b: &Budget) -> Self {
        BudgetLeft {
            items_left: b.items_left,
            max_depth: b.max_depth,
            cost_left_micros: b.cost_left_micros,
        }
    }
}

/// What publishing a spec commit would do now (docs/design/spec-editor.md#modeler-views).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PublishPreview {
    /// The fold's refusal of the publish itself, as the tracker would answer it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<Reject>,
    /// Whether the publish is due to open a split.
    pub split_due: bool,
    /// The split it would open: its id as of now (the real one follows the
    /// offset the publish lands at), title and depth.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split: Option<ItemId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<u8>,
    /// `over_budget` when a split is due and the budget cannot pay for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split_refused: Option<&'static str>,
    /// The `analysis` item the publish opens, as of now: from format 31 the
    /// first publish asks an agent to map the docs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analysis: Option<ItemId>,
    /// The feature's budget before the publish and after it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub budget: Option<BudgetLeft>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<BudgetLeft>,
}

/// The tracker's publish run on a copy of `state`: the `spec_published` that
/// `by` would write, applied by the fold, then [`State::publish_split`]. It is
/// the same code the publish runs, so the preview refuses what publish refuses
/// and promises no split the budget cannot pay for. The tracker's own checks
/// before the fold (who may publish, and the record's size) are not here: the
/// page shows the role check on the button, and the dialog bounds the fields.
pub fn preview_publish(
    state: &State,
    feature: &ItemId,
    by: Key,
    commit: &str,
    covers: &[u32],
    resplit: bool,
) -> PublishPreview {
    let mut copy = state.clone();
    let due = copy.split_due(feature, resplit);
    let had_analysis = copy.open_analysis(feature).cloned();
    let mut out = PublishPreview {
        split_due: due,
        budget: copy.budgets.get(feature).map(BudgetLeft::from),
        ..PublishPreview::default()
    };
    let rec = WorkLogged::new(
        0,
        by,
        Actor::Person,
        WorkRecord::SpecPublished {
            item: feature.clone(),
            commit: commit.to_owned(),
            covers: covers.to_vec(),
            resplit,
        },
    );
    let offset = copy.at.map_or(0, |a| a + 1);
    if let Err(why) = copy.try_apply(offset, &rec) {
        out.refused = Some(why);
        return out;
    }
    match copy.publish_split(feature, offset, due) {
        PublishSplit::Opened(id) => {
            let it = copy.items.get(&id);
            out.title = it.map(|i| i.title.clone());
            out.depth = it.map(|i| i.depth);
            out.split = Some(id);
        }
        PublishSplit::Refused => out.split_refused = Some(PublishSplit::REFUSED),
        PublishSplit::NotDue => {}
    }
    out.analysis = copy
        .open_analysis(feature)
        .filter(|a| had_analysis.as_ref() != Some(*a))
        .cloned();
    out.after = copy.budgets.get(feature).map(BudgetLeft::from);
    out
}

pub(super) fn feature_item_id(feature: &ItemId, work: WorkKind, offset: u64) -> ItemId {
    derived_feature_id(&format!("{work:?}"), feature, offset)
}

/// An id the fold derives under the reserved prefix: the same on every replay.
fn derived_feature_id(tag: &str, item: &ItemId, at: u64) -> ItemId {
    let hash = ArtifactId::of(format!("feature_item\n{tag}\n{item}\n{at}").as_bytes());
    ItemId::new(format!("{DERIVED_ID_PREFIX}{}", &hash.as_str()[2..22]))
        .expect("hash characters are valid")
}

/// At most [`MAX_RULING_EDGES`] links, each with two different, short ends,
/// none twice.
fn check_ruling_edges(edges: &[Edge]) -> Result<(), Reject> {
    if edges.len() > MAX_RULING_EDGES {
        return Err(Reject::LimitReached);
    }
    if !edges.iter().all(super::structure::edge_ok) {
        return Err(Reject::BadArchitecture);
    }
    let unique: std::collections::BTreeSet<&Edge> = edges.iter().collect();
    if unique.len() != edges.len() {
        return Err(Reject::Duplicate);
    }
    Ok(())
}
