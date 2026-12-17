//! A feature's docs: repo files linked to it, typed links between them, the
//! links from items to docs, and the edges the fold derives from all of that
//! (docs/design/spec-editor.md).
//!
//! Everything here is a fold over records, so a replay gives the same derived
//! edges. No doc text is ever read: the fold sees paths, numbers and roles.
//! Only a person writes these records at format 31. Who among people may write
//! which is the tracker's check: the fold does not read `org.events`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::code::{CodeRead, ItemCode};
use super::{Reject, State};
use crate::artifact::ArtifactId;
use crate::doc_read::{DocSummary, MAX_DOC_BYTES, ReadCode};
use crate::names::{ItemId, Key};
use crate::work::{
    Actor, DocKind, DocRole, LinkProposal, MAX_DERIVED_PER_ITEM, MAX_DISMISSALS, MAX_DOC_FIELD,
    MAX_DOC_TITLE, MAX_DOCS, MAX_EDGE_WHY, MAX_FEATURE_ITEM_DOCS, MAX_FEATURE_REASON,
    MAX_ITEM_DOCS, MAX_LINK_DOCS, MAX_LINK_PROPOSALS, MAX_LINK_REASON, MAX_LINKS_PER_AGENT,
    MAX_OPEN_AGENT_LINKS, MAX_OPEN_LINKS_PER_AGENT, MAX_RELS, MAX_SAVE_PR, MAX_SAVE_WHY,
    MAX_SECTION, PrPhase, RelKind, SaveCode, SaveMode, Source, WorkKind, WorkLogged, WorkRecord,
};

/// A repo file linked to a feature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Doc {
    pub kind: DocKind,
    pub repo: String,
    pub path: String,
    pub title: String,
    pub by: Key,
    pub at: u64,
    /// The newest read of the file that failed, by its error code and offset.
    /// Only ingest's `doc_read` sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_error: Option<DocReadError>,
    /// The offset of the newest read that worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_ok_at: Option<u64>,
    /// What the newest good read found. A failed read leaves it in force,
    /// except `not_found`, which takes it away with the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<DocFile>,
    /// The newest save of the doc as a pull request, and how it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save: Option<DocSave>,
    /// The pull request the doc was last saved to, with its head after that save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<DocPr>,
    /// The link proposal whose accept linked it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<u32>,
}

/// Where a save stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SaveState {
    /// Requested and not yet ended. Only the tracker that holds it in memory
    /// can end it, so a restart ends it as `expired`.
    Pending,
    Saved,
    Failed,
}

/// A save of a doc as a pull request: who asked, against which commit, and
/// how it ended. The text is never here, only its digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocSave {
    pub request: u32,
    pub by: Key,
    pub at: u64,
    pub mode: SaveMode,
    pub base: String,
    pub digest: String,
    pub state: SaveState,
    /// The offset of the record that ended it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<SaveCode>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// The pull request a doc was last saved to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocPr {
    pub request: u32,
    pub by: Key,
    pub pr: String,
    pub head: String,
    pub at: u64,
    /// The pull request's phase as ingest last read it; None until it has.
    /// Only `doc_pr_read` sets it, and a save to it again takes it away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<PrPhase>,
    /// The commit a merge made, when ingest read the pull request merged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged: Option<String>,
    /// The offset of the read that set `phase`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_at: Option<u64>,
}

impl DocPr {
    /// Whether the pull request can take another commit of the doc: it is
    /// not known to be merged or closed.
    pub fn open(&self) -> bool {
        self.phase.is_none_or(|p| p == PrPhase::Open)
    }
}

/// A doc's file as ingest last read it at a default-branch commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocFile {
    pub commit: String,
    pub digest: String,
    pub bytes: u64,
    pub summary: DocSummary,
    /// Read after the log took format 43, so the summary's proofs and
    /// unproven sections are known and the readiness gate can trust them. A
    /// read from before the raise says nothing either way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gated: bool,
}

/// A failed read of a doc.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocReadError {
    pub code: String,
    pub at: u64,
    /// The default-branch commit the failed read was made at, so ingest does not
    /// try the same commit again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

impl Doc {
    /// Whether the last read failed and nothing good has been read since.
    pub fn read_failing(&self) -> bool {
        self.read_error
            .as_ref()
            .is_some_and(|e| self.read_ok_at.is_none_or(|ok| e.at > ok))
    }
}

/// A rel the fold derived from a doc's summary, shown beside the ones a
/// person added. It orders work like any rel and has no number of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DerivedRel {
    pub from: u32,
    pub to: u32,
    pub rel: RelKind,
}

/// A file a doc refers to that no linked doc is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UnlinkedRef {
    pub doc: u32,
    pub path: String,
}

/// Most unlinked references one feature lists.
pub(super) const MAX_UNLINKED_REFS: usize = 100;

/// A rel a person added between two docs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocRel {
    pub from: u32,
    pub to: u32,
    pub rel: RelKind,
    pub by: Key,
    pub at: u64,
    /// The link proposal whose accept added it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<u32>,
}

/// An item's link to a doc.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemDoc {
    pub a: u32,
    pub role: DocRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub by: Key,
    pub at: u64,
    /// The link proposal whose accept made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<u32>,
}

/// A hard edge a person added, with who and why. One a person accepted from
/// an analysis names the proposal, and `by` is the person who accepted it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandEdge {
    pub item: ItemId,
    pub on: ItemId,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    pub by: Key,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<u32>,
}

/// Where a link proposal stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum LinkState {
    /// Waiting for a person. Only an open proposal counts against the open caps.
    Open,
    /// A person accepted it and the fold added what it proposes.
    Accepted { by: Key, at: u64 },
    /// A person turned it down.
    Rejected { by: Key, at: u64 },
    /// The docs already derive the edge it proposes, so the fold took it as
    /// agreed. It adds no hard edge: the derived one holds the work.
    Confirmed { at: u64 },
}

/// An agent's link proposal on a feature: what it would add, why, and who
/// made it on which claim. It binds nothing until a person accepts it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedLink {
    pub q: u32,
    pub link: LinkProposal,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub docs: Vec<u32>,
    /// The agent, and the `analysis` item and attempt it held.
    pub by: Key,
    pub item: ItemId,
    pub attempt: u32,
    pub at: u64,
    pub at_ms: u64,
    pub state: LinkState,
}

impl ProposedLink {
    pub fn is_open(&self) -> bool {
        self.state == LinkState::Open
    }
}

/// A link proposal as a person's queue shows it: the proposal, and for an open
/// one the reason a person's accept would be refused now, if it would.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QueuedLink<'a> {
    #[serde(flatten)]
    pub link: &'a ProposedLink,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<Reject>,
}

/// Why the fold derived an edge. A same-doc edge sorts before a one-hop one,
/// so the first reason found for a pair is the plainest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "rule", rename_all = "snake_case")]
pub enum Rule {
    /// The waiting item reads doc `doc`, which the other changes.
    SameDoc { doc: u32 },
    /// The other item changes doc `changes`; the waiting item links doc
    /// `links`, which depends on it through rel `rel`.
    OneHop { changes: u32, links: u32, rel: u32 },
    /// As `OneHop`, through a rel the fold derived from a doc's summary.
    OneHopRead {
        changes: u32,
        links: u32,
        rel: RelKind,
    },
    /// Code the waiting item links calls code the other links, in one or two
    /// calls, by ingest's current analysis of the call graph. The path is in
    /// the analysis's slice.
    Calls,
}

/// "`waiter` waits for `prerequisite`", derived from docs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DerivedEdge {
    pub waiter: ItemId,
    pub prerequisite: ItemId,
    #[serde(flatten)]
    pub rule: Rule,
}

/// Two items that both change one doc. Ordering them is a person's call, so
/// they get a flag and no edge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overlap {
    pub doc: u32,
    pub a: ItemId,
    pub b: ItemId,
}

/// What the fold derived from a feature's docs, rebuilt after every record
/// that can change it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Derived {
    /// Edges that hold work back, in the order they were placed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied: Vec<DerivedEdge>,
    /// Edges that would have made a cycle with the ones already placed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<DerivedEdge>,
    /// Edges left out because the waiting item already has the most allowed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omitted: Vec<DerivedEdge>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overlaps: Vec<Overlap>,
}

impl Derived {
    fn is_empty(&self) -> bool {
        self.applied.is_empty()
            && self.skipped.is_empty()
            && self.omitted.is_empty()
            && self.overlaps.is_empty()
    }
}

/// A feature's docs and what hangs off them. Empty for a feature that never
/// linked one, and then left out of the stored state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocSpace {
    /// How many doc numbers were handed out. A number is never reused.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub docs_issued: u32,
    /// Linked docs by number.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub docs: BTreeMap<u32, Doc>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rels_issued: u32,
    /// Rels by number.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rels: BTreeMap<u32, DocRel>,
    /// Each item's doc links, in the order they were made.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub item_docs: BTreeMap<ItemId, Vec<ItemDoc>>,
    /// Hard edges a person added, in the order they were added.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hand_edges: Vec<HandEdge>,
    /// Derived edges a person dismissed, as `(waiter, prerequisite)`.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub dismissed: BTreeSet<(ItemId, ItemId)>,
    /// How many analyses a person asked for, and the offset of the last ask.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub analysis_requests: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_analysis_request: Option<u64>,
    #[serde(default, skip_serializing_if = "Derived::is_empty")]
    pub derived: Derived,
    /// How many save numbers were handed out. A number is never reused.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub saves_issued: u32,
    /// Link proposals from analysis, numbered from one in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<ProposedLink>,
    /// Each item's code links, in the order they were made.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub item_code: BTreeMap<ItemId, Vec<ItemCode>>,
    /// Moves on with every change to the code links, so an analysis made for
    /// older links is stale.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub code_version: u32,
    /// Ingest's newest analysis of the code links, by repo.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub code: BTreeMap<String, CodeRead>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// What one doc's summary derives, given every linked doc of the feature by
/// `(repo, path)`: the rels from doc `a` (in `repo`) to the linked docs its
/// summary names, and the files it names that no linked doc is. The fold
/// derives with this, and the editor's preview runs it on the summary of an
/// unsaved text, so the preview shows what the fold makes once that text is
/// merged and read.
pub fn summary_rels(
    a: u32,
    repo: &str,
    summary: &DocSummary,
    linked: &BTreeMap<(&str, &str), u32>,
) -> (BTreeSet<DerivedRel>, BTreeSet<String>) {
    let named = summary
        .ops
        .iter()
        .flat_map(|o| {
            let acc = o.accepts.iter().map(|r| (r, RelKind::Accepts));
            acc.chain(o.returns.iter().map(|r| (r, RelKind::Returns)))
        })
        .chain(summary.refs.iter().map(|r| (&r.to, RelKind::References)));
    let (mut rels, mut unlinked) = (BTreeSet::new(), BTreeSet::new());
    for (target, rel) in named {
        let path = target.split('#').next().unwrap_or("");
        match linked.get(&(repo, path)) {
            Some(&to) if to != a => {
                rels.insert(DerivedRel { from: a, to, rel });
            }
            Some(_) => {}
            None => {
                unlinked.insert(path.to_owned());
            }
        }
    }
    (rels, unlinked)
}

impl DocSpace {
    pub(super) fn is_empty(&self) -> bool {
        *self == DocSpace::default()
    }

    /// Marks each open edge proposal that an applied derived edge already
    /// makes as confirmed: the docs agree, so no person needs to.
    fn confirm_derived(&mut self, offset: u64) {
        let applied = &self.derived.applied;
        for p in &mut self.proposals {
            if let (LinkState::Open, LinkProposal::Edge { item, on }) = (&p.state, &p.link)
                && applied
                    .iter()
                    .any(|e| e.waiter == *item && e.prerequisite == *on)
            {
                p.state = LinkState::Confirmed { at: offset };
            }
        }
    }

    /// How many links the feature's items have to docs.
    fn item_link_count(&self) -> usize {
        self.item_docs.values().map(Vec::len).sum()
    }

    /// Every linked doc by `(repo, path)`, as derivation looks a file up.
    fn by_path(&self) -> BTreeMap<(&str, &str), u32> {
        self.docs
            .iter()
            .map(|(a, d)| ((d.repo.as_str(), d.path.as_str()), *a))
            .collect()
    }

    /// The rels the fold derives from the docs' summaries: an `api` doc
    /// accepts or returns the linked doc its operations name, and a `model`
    /// doc references the linked doc its `$ref`s name. A file that no linked
    /// doc is makes none.
    pub fn derived_rels(&self) -> BTreeSet<DerivedRel> {
        let by_path = self.by_path();
        let mut out = BTreeSet::new();
        for (a, doc) in &self.docs {
            let Some(read) = &doc.read else { continue };
            out.extend(summary_rels(*a, &doc.repo, &read.summary, &by_path).0);
        }
        out
    }

    /// Files the docs' summaries name that no linked doc is, so the page can
    /// offer to link them. Sorted, and cut at [`MAX_UNLINKED_REFS`].
    pub fn unlinked_refs(&self) -> Vec<UnlinkedRef> {
        let by_path = self.by_path();
        let mut out = BTreeSet::new();
        for (a, doc) in &self.docs {
            let Some(read) = &doc.read else { continue };
            let (_, unlinked) = summary_rels(*a, &doc.repo, &read.summary, &by_path);
            out.extend(
                unlinked
                    .into_iter()
                    .map(|path| UnlinkedRef { doc: *a, path }),
            );
        }
        out.into_iter().take(MAX_UNLINKED_REFS).collect()
    }

    /// What each doc depends on through a rel, as `(doc, depends on, rel)`: a
    /// rel makes `from` depend on `to`, and for `covers` `to` on `from`.
    fn dependencies(&self) -> Vec<(u32, u32, Via)> {
        let live = |a: &u32| self.docs.contains_key(a);
        let mut out: Vec<(u32, u32, Via)> = self
            .rels
            .iter()
            .filter(|(_, r)| live(&r.from) && live(&r.to))
            .map(|(l, r)| match r.rel {
                RelKind::Covers => (r.to, r.from, Via::Hand(*l)),
                _ => (r.from, r.to, Via::Hand(*l)),
            })
            .collect();
        out.extend(
            self.derived_rels()
                .into_iter()
                .map(|r| (r.from, r.to, Via::Read(r.rel))),
        );
        out.sort_unstable();
        out
    }

    /// The edges the docs derive, given every hard edge `hard` as
    /// `(waiter, prerequisite)`. A pure function of the records, so a replay
    /// derives the same set in the same order.
    /// `code` is the feature's current code edges, as `(waiter,
    /// prerequisite)`: they join the doc edges under the same rules.
    pub(super) fn derive(
        &self,
        hard: &BTreeSet<(ItemId, ItemId)>,
        earlier: &BTreeSet<(ItemId, ItemId)>,
        code: &[(ItemId, ItemId)],
    ) -> Derived {
        let mut changers: BTreeMap<u32, Vec<&ItemId>> = BTreeMap::new();
        let mut links: BTreeMap<u32, Vec<&ItemId>> = BTreeMap::new();
        let mut readers: BTreeMap<u32, Vec<&ItemId>> = BTreeMap::new();
        for (item, list) in &self.item_docs {
            for l in list.iter().filter(|l| self.docs.contains_key(&l.a)) {
                links.entry(l.a).or_default().push(item);
                match l.role {
                    DocRole::Changes => changers.entry(l.a).or_default().push(item),
                    DocRole::Reads => readers.entry(l.a).or_default().push(item),
                }
            }
        }
        let mut overlaps = Vec::new();
        for (doc, who) in &changers {
            for (i, a) in who.iter().enumerate() {
                for b in &who[i + 1..] {
                    overlaps.push(Overlap {
                        doc: *doc,
                        a: (*a).clone(),
                        b: (*b).clone(),
                    });
                }
            }
        }

        // One reason per pair: the smallest, so same-doc beats one hop.
        let mut found: BTreeMap<(&ItemId, &ItemId), Rule> = BTreeMap::new();
        for (doc, who) in &readers {
            for a in changers.get(doc).into_iter().flatten() {
                for b in who {
                    if a != b {
                        let rule = Rule::SameDoc { doc: *doc };
                        found
                            .entry((*b, *a))
                            .and_modify(|r| *r = (*r).min(rule))
                            .or_insert(rule);
                    }
                }
            }
        }
        for (y, x, via) in self.dependencies() {
            for a in changers.get(&x).into_iter().flatten() {
                for b in links.get(&y).into_iter().flatten() {
                    if a != b {
                        let rule = match via {
                            Via::Hand(rel) => Rule::OneHop {
                                changes: x,
                                links: y,
                                rel,
                            },
                            Via::Read(rel) => Rule::OneHopRead {
                                changes: x,
                                links: y,
                                rel,
                            },
                        };
                        found
                            .entry((*b, *a))
                            .and_modify(|r| *r = (*r).min(rule))
                            .or_insert(rule);
                    }
                }
            }
        }

        // Code edges come last in the order of reasons, so a doc's reason wins a pair.
        for (b, a) in code {
            if a != b {
                found.entry((b, a)).or_insert(Rule::Calls);
            }
        }

        // What each item waits on, from hard edges now and derived ones as they land.
        let mut waits: BTreeMap<&ItemId, Vec<&ItemId>> = BTreeMap::new();
        for (w, p) in hard.iter().chain(earlier) {
            waits.entry(w).or_default().push(p);
        }
        let mut derived = Derived {
            overlaps,
            ..Derived::default()
        };
        let mut per_item: BTreeMap<&ItemId, usize> = BTreeMap::new();
        for ((waiter, prerequisite), rule) in found {
            if hard.contains(&(waiter.clone(), prerequisite.clone()))
                || self
                    .dismissed
                    .contains(&(waiter.clone(), prerequisite.clone()))
            {
                continue;
            }
            let edge = DerivedEdge {
                waiter: waiter.clone(),
                prerequisite: prerequisite.clone(),
                rule,
            };
            // The edge closes a cycle when the prerequisite already waits, through
            // the edges placed so far, on the item that would wait for it.
            if reaches(&waits, prerequisite, waiter) {
                derived.skipped.push(edge);
                continue;
            }
            let n = per_item.entry(waiter).or_default();
            if *n >= MAX_DERIVED_PER_ITEM {
                derived.omitted.push(edge);
                continue;
            }
            *n += 1;
            waits.entry(waiter).or_default().push(prerequisite);
            derived.applied.push(edge);
        }
        derived
    }
}

/// What a doc's dependency on another rests on: a rel a person added, by
/// number, or one derived from a summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Via {
    Hand(u32),
    Read(RelKind),
}

/// Whether `from` waits on `to`, directly or through `waits`.
fn reaches(waits: &BTreeMap<&ItemId, Vec<&ItemId>>, from: &ItemId, to: &ItemId) -> bool {
    let mut seen = BTreeSet::new();
    let mut stack = vec![from];
    while let Some(n) = stack.pop() {
        if n == to {
            return true;
        }
        if seen.insert(n) {
            stack.extend(waits.get(n).into_iter().flatten().copied());
        }
    }
    false
}

/// Whether the fold's hard edges changed since the docs last derived from them.
/// Derived from the edges, so two states are equal whether or not they carry it.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Dirty(pub(super) bool);

impl PartialEq for Dirty {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Dirty {}

/// A path of plain segments: no `..`, no `.`, no empty segment, nothing absolute.
fn plain_path(path: &str) -> bool {
    !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
}

/// A commit id: 40 lowercase hex digits, so a branch name or a pull request
/// ref never stands in for one.
fn commit_id(commit: &str) -> bool {
    commit.len() == 40
        && commit
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// An https URL of bounded length with no whitespace or control character.
fn pr_url(url: &str) -> bool {
    url.starts_with("https://")
        && url.len() > "https://".len()
        && url.len() <= MAX_SAVE_PR
        && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn plain_repo(repo: &str) -> bool {
    !repo.chars().any(|c| c.is_control() || c.is_whitespace())
}

pub(super) fn check_section(section: &Option<String>) -> Result<(), Reject> {
    match section {
        Some(s) if s.is_empty() => Err(Reject::MissingField),
        Some(s) if s.len() > MAX_SECTION || s.chars().any(char::is_control) => Err(Reject::TooLong),
        _ => Ok(()),
    }
}

/// Whether a doc may be linked as `repo` and `path` titled `title`: what
/// `doc_linked` checks after its number, and an accepted proposal of a doc too.
fn check_new_doc(d: &DocSpace, repo: &str, path: &str, title: &str) -> Result<(), Reject> {
    if repo.is_empty() || path.is_empty() || title.is_empty() {
        return Err(Reject::MissingField);
    }
    if repo.len() > MAX_DOC_FIELD || path.len() > MAX_DOC_FIELD || title.len() > MAX_DOC_TITLE {
        return Err(Reject::TooLong);
    }
    if !plain_path(path) || !plain_repo(repo) || title.chars().any(char::is_control) {
        return Err(Reject::BadPath);
    }
    if d.docs.values().any(|x| x.repo == repo && x.path == path) {
        return Err(Reject::Duplicate);
    }
    if d.docs.len() >= MAX_DOCS {
        return Err(Reject::LimitReached);
    }
    Ok(())
}

/// Whether rel `rel` from doc `from` to doc `to` may be added: what
/// `doc_rel_added` checks after its number.
fn check_new_rel(d: &DocSpace, from: u32, to: u32, rel: RelKind) -> Result<(), Reject> {
    if !d.docs.contains_key(&from) || !d.docs.contains_key(&to) {
        return Err(Reject::UnknownDoc);
    }
    if from == to {
        return Err(Reject::NoChange);
    }
    if d.rels
        .values()
        .any(|r| r.from == from && r.to == to && r.rel == rel)
    {
        return Err(Reject::Duplicate);
    }
    if d.rels.len() >= MAX_RELS {
        return Err(Reject::LimitReached);
    }
    Ok(())
}

/// The index of link proposal `q`, which must be open.
fn proposal_index(d: &DocSpace, q: u32) -> Result<usize, Reject> {
    let i = (q as usize)
        .checked_sub(1)
        .filter(|i| *i < d.proposals.len())
        .ok_or(Reject::UnknownEntry)?;
    if !d.proposals[i].is_open() {
        return Err(Reject::ProposalClosed);
    }
    Ok(i)
}

/// Plain text of at most `max` bytes, not empty, with no control character.
fn plain_text(text: &str, max: usize) -> Result<(), Reject> {
    if text.is_empty() {
        return Err(Reject::MissingField);
    }
    if text.len() > max || text.chars().any(char::is_control) {
        return Err(Reject::TooLong);
    }
    Ok(())
}

/// The number `issued` docs or rels have used up, plus one.
fn next(issued: u32) -> u32 {
    issued.saturating_add(1)
}

impl State {
    /// The feature an item-level doc record is about: the item's root, which
    /// must be an open feature, and the item must not be the feature itself.
    pub(super) fn feature_for_item(&self, item: &ItemId) -> Result<ItemId, Reject> {
        let root = self.item(item)?.root.clone();
        if root == *item {
            return Err(Reject::FeatureItem);
        }
        let f = self.features.get(&root).ok_or(Reject::NotAFeature)?;
        if f.closed.is_some() {
            return Err(Reject::FeatureClosed);
        }
        Ok(root)
    }

    /// Whether `id` is an item under feature `feature`.
    pub(super) fn under(&self, id: &ItemId, feature: &ItemId) -> bool {
        self.items
            .get(id)
            .is_some_and(|i| i.root == *feature && i.id != *feature)
    }

    /// Both ends of an edge, which must be different items under one feature.
    fn edge_feature(&self, item: &ItemId, on: &ItemId) -> Result<ItemId, Reject> {
        let feature = self.feature_for_item(item)?;
        if !self.under(on, &feature) {
            return Err(Reject::OutsideFeature);
        }
        if item == on {
            return Err(Reject::Cycle);
        }
        Ok(feature)
    }

    pub(super) fn docs_step(&mut self, offset: u64, rec: &WorkLogged) -> Result<(), Reject> {
        // A read of a file is ingest's, which writes as the tracker, and so
        // is the end of a save; every link and the ask to save are a
        // person's.
        let writer = match rec.record {
            WorkRecord::DocRead { .. }
            | WorkRecord::DocSaved { .. }
            | WorkRecord::DocSaveFailed { .. }
            | WorkRecord::DocPrRead { .. } => Actor::Tracker,
            // A link proposal is the only doc record an agent writes, and it binds nothing.
            WorkRecord::AnalysisProposed { .. } => Actor::Agent,
            _ => Actor::Person,
        };
        if rec.actor != writer {
            return Err(Reject::ActorNotAllowed);
        }
        let by = rec.by.clone();
        match &rec.record {
            WorkRecord::DocRead {
                item,
                a,
                commit,
                digest,
                bytes,
                summary,
                error,
            } => {
                let f = self.features.get(item).ok_or(Reject::NotAFeature)?;
                let doc = f.docs.docs.get(a).ok_or(Reject::UnknownDoc)?;
                if !commit_id(commit) {
                    return Err(Reject::BadSpec);
                }
                if *bytes > MAX_DOC_BYTES as u64 {
                    return Err(Reject::TooLong);
                }
                match (summary, error) {
                    (Some(summary), None) => {
                        let ok = digest
                            .as_deref()
                            .is_some_and(|d| ArtifactId::parse(d).is_ok());
                        if !ok {
                            return Err(Reject::BadSpec);
                        }
                        if !summary.fits(doc.kind) {
                            return Err(Reject::TooLong);
                        }
                        let file = DocFile {
                            commit: commit.clone(),
                            digest: digest.clone().unwrap_or_default(),
                            bytes: *bytes,
                            summary: summary.clone(),
                            gated: self.format() >= crate::work::FORMAT_V43,
                        };
                        if doc.read.as_ref() == Some(&file) && !doc.read_failing() {
                            return Err(Reject::NoChange);
                        }
                        let doc = self.doc_mut(item, *a)?;
                        doc.read = Some(file);
                        doc.read_ok_at = Some(offset);
                    }
                    (None, Some(code)) => {
                        if digest
                            .as_deref()
                            .is_some_and(|d| ArtifactId::parse(d).is_err())
                        {
                            return Err(Reject::BadSpec);
                        }
                        if doc.read_failing()
                            && doc.read_error.as_ref().is_some_and(|e| {
                                e.code == code.as_str()
                                    && e.commit.as_deref() == Some(commit.as_str())
                            })
                        {
                            return Err(Reject::NoChange);
                        }
                        let doc = self.doc_mut(item, *a)?;
                        doc.read_error = Some(DocReadError {
                            code: code.as_str().to_owned(),
                            at: offset,
                            commit: Some(commit.clone()),
                        });
                        // A file that is gone takes what it said with it.
                        if *code == ReadCode::NotFound {
                            doc.read = None;
                        }
                    }
                    _ => return Err(Reject::MissingField),
                }
            }
            WorkRecord::DocLinked {
                item,
                a,
                doc_kind,
                repo,
                path,
                title,
            } => {
                let f = self.open_feature(item)?;
                let d = &f.docs;
                if *a != next(d.docs_issued) {
                    return Err(Reject::BadNumber);
                }
                check_new_doc(d, repo, path, title)?;
                self.link_doc(item, *a, *doc_kind, repo, path, title, by, offset, None)?;
            }
            WorkRecord::DocUnlinked { item, a } => {
                let f = self.open_feature(item)?;
                if !f.docs.docs.contains_key(a) {
                    return Err(Reject::UnknownDoc);
                }
                let d = &mut self.features.get_mut(item).ok_or(Reject::NotAFeature)?.docs;
                d.docs.remove(a);
                d.rels.retain(|_, r| r.from != *a && r.to != *a);
                for list in d.item_docs.values_mut() {
                    list.retain(|l| l.a != *a);
                }
                d.item_docs.retain(|_, list| !list.is_empty());
            }
            WorkRecord::DocRelAdded {
                item,
                l,
                from,
                to,
                rel,
            } => {
                let f = self.open_feature(item)?;
                let d = &f.docs;
                if *l != next(d.rels_issued) {
                    return Err(Reject::BadNumber);
                }
                check_new_rel(d, *from, *to, *rel)?;
                let d = &mut self.features.get_mut(item).ok_or(Reject::NotAFeature)?.docs;
                d.rels_issued = *l;
                d.rels.insert(
                    *l,
                    DocRel {
                        from: *from,
                        to: *to,
                        rel: *rel,
                        by,
                        at: offset,
                        proposal: None,
                    },
                );
            }
            WorkRecord::DocRelRemoved { item, l } => {
                let f = self.open_feature(item)?;
                if !f.docs.rels.contains_key(l) {
                    return Err(Reject::UnknownEntry);
                }
                let d = &mut self.features.get_mut(item).ok_or(Reject::NotAFeature)?.docs;
                d.rels.remove(l);
            }
            WorkRecord::ItemDocLinked {
                item,
                a,
                role,
                section,
            } => {
                let feature = self.check_item_doc(item, *a, section)?;
                let d = &mut self
                    .features
                    .get_mut(&feature)
                    .ok_or(Reject::NotAFeature)?
                    .docs;
                d.item_docs.entry(item.clone()).or_default().push(ItemDoc {
                    a: *a,
                    role: *role,
                    section: section.clone(),
                    by,
                    at: offset,
                    proposal: None,
                });
            }
            WorkRecord::ItemDocUnlinked { item, a } => {
                let feature = self.feature_for_item(item)?;
                let d = &self.features[&feature].docs;
                if !d
                    .item_docs
                    .get(item)
                    .is_some_and(|l| l.iter().any(|l| l.a == *a))
                {
                    return Err(Reject::UnknownEntry);
                }
                let d = &mut self
                    .features
                    .get_mut(&feature)
                    .ok_or(Reject::NotAFeature)?
                    .docs;
                if let Some(list) = d.item_docs.get_mut(item) {
                    list.retain(|l| l.a != *a);
                    if list.is_empty() {
                        d.item_docs.remove(item);
                    }
                }
            }
            WorkRecord::EdgeAdded { item, on, why } => {
                let feature = self.edge_feature(item, on)?;
                if why.len() > MAX_EDGE_WHY || why.chars().any(char::is_control) {
                    return Err(Reject::TooLong);
                }
                self.check_edge_links(item, on)?;
                self.add_hand_edge(&feature, item, on, why, by, offset, None)?;
            }
            WorkRecord::EdgeRemoved { item, on } => {
                let feature = self.edge_feature(item, on)?;
                if !self.is_linked(item, on) {
                    return Err(Reject::UnknownEntry);
                }
                self.drop_edge(&(item.clone(), on.clone()));
                self.release_edges.remove(&(item.clone(), on.clone()));
                self.features
                    .get_mut(&feature)
                    .ok_or(Reject::NotAFeature)?
                    .docs
                    .hand_edges
                    .retain(|e| !(e.item == *item && e.on == *on));
            }
            WorkRecord::DependencyDismissed { item, on } => {
                let feature = self.edge_feature(item, on)?;
                let d = &self.features[&feature].docs;
                let pair = (item.clone(), on.clone());
                if d.dismissed.contains(&pair) {
                    return Err(Reject::NoChange);
                }
                let named = |e: &&DerivedEdge| e.waiter == *item && e.prerequisite == *on;
                let d_ = &d.derived;
                if ![&d_.applied, &d_.skipped, &d_.omitted]
                    .iter()
                    .any(|l| l.iter().filter(named).count() > 0)
                {
                    return Err(Reject::UnknownEntry);
                }
                if d.dismissed.len() >= MAX_DISMISSALS {
                    return Err(Reject::LimitReached);
                }
                self.features
                    .get_mut(&feature)
                    .ok_or(Reject::NotAFeature)?
                    .docs
                    .dismissed
                    .insert(pair);
            }
            WorkRecord::DependencyRestored { item, on } => {
                let feature = self.edge_feature(item, on)?;
                let d = &mut self
                    .features
                    .get_mut(&feature)
                    .ok_or(Reject::NotAFeature)?
                    .docs;
                if !d.dismissed.remove(&(item.clone(), on.clone())) {
                    return Err(Reject::NoChange);
                }
            }
            WorkRecord::DocSaveRequested {
                item,
                request,
                a,
                base,
                digest,
                mode,
            } => {
                let f = self.open_feature(item)?;
                let d = &f.docs;
                let doc = d.docs.get(a).ok_or(Reject::UnknownDoc)?;
                if *request != next(d.saves_issued) {
                    return Err(Reject::BadNumber);
                }
                if !commit_id(base) || ArtifactId::parse(digest).is_err() {
                    return Err(Reject::BadSpec);
                }
                // One save of a doc at a time: they would write the same branch.
                if doc.save.as_ref().map(|s| s.state) == Some(SaveState::Pending) {
                    return Err(Reject::TooManyOpen);
                }
                // A commit on the doc's branch needs a pull request it was saved
                // to, and one that is still open: a merged or closed one takes
                // no more commits, so the save opens a new one.
                if *mode == SaveMode::UpdatePr && !doc.pr.as_ref().is_some_and(DocPr::open) {
                    return Err(Reject::UnknownEntry);
                }
                let save = DocSave {
                    request: *request,
                    by,
                    at: offset,
                    mode: *mode,
                    base: base.clone(),
                    digest: digest.clone(),
                    state: SaveState::Pending,
                    ended: None,
                    pr: None,
                    head: None,
                    code: None,
                    why: String::new(),
                };
                self.doc_mut(item, *a)?.save = Some(save);
                self.features
                    .get_mut(item)
                    .ok_or(Reject::NotAFeature)?
                    .docs
                    .saves_issued = *request;
            }
            WorkRecord::DocSaved {
                item,
                request,
                pr,
                head,
            } => {
                if !pr_url(pr) || !commit_id(head) {
                    return Err(Reject::BadSpec);
                }
                // A save ends even on a feature closed meanwhile: the pull request is there.
                let doc = self.pending_save(item, *request)?;
                let save = doc.save.as_mut().ok_or(Reject::UnknownEntry)?;
                save.state = SaveState::Saved;
                save.ended = Some(offset);
                save.pr = Some(pr.clone());
                save.head = Some(head.clone());
                doc.pr = Some(DocPr {
                    request: *request,
                    by: save.by.clone(),
                    pr: pr.clone(),
                    head: head.clone(),
                    at: offset,
                    phase: None,
                    merged: None,
                    phase_at: None,
                });
            }
            WorkRecord::DocPrRead {
                item,
                a,
                pr,
                phase,
                merged,
            } => {
                if !pr_url(pr) {
                    return Err(Reject::BadSpec);
                }
                match (phase, merged) {
                    (PrPhase::Merged, Some(c)) if !commit_id(c) => return Err(Reject::BadSpec),
                    (PrPhase::Open | PrPhase::Closed, Some(_)) => return Err(Reject::BadSpec),
                    _ => {}
                }
                // Read after the feature closed too: the pull request is still there.
                let f = self.features.get(item).ok_or(Reject::NotAFeature)?;
                let doc = f.docs.docs.get(a).ok_or(Reject::UnknownDoc)?;
                // Only the pull request the doc was last saved to: an older one
                // says nothing about where the doc stands.
                let held = doc.pr.as_ref().ok_or(Reject::WrongPr)?;
                if held.pr != *pr {
                    return Err(Reject::WrongPr);
                }
                if held.phase == Some(*phase) && held.merged == *merged {
                    return Err(Reject::NoChange);
                }
                let held = self.doc_mut(item, *a)?.pr.as_mut().ok_or(Reject::WrongPr)?;
                held.phase = Some(*phase);
                held.merged = merged.clone();
                held.phase_at = Some(offset);
            }
            WorkRecord::DocSaveFailed {
                item,
                request,
                code,
                why,
            } => {
                if why.len() > MAX_SAVE_WHY {
                    return Err(Reject::TooLong);
                }
                if why.chars().any(|c| c.is_control() && c != '\n') {
                    return Err(Reject::BadSpec);
                }
                let doc = self.pending_save(item, *request)?;
                let save = doc.save.as_mut().ok_or(Reject::UnknownEntry)?;
                save.state = SaveState::Failed;
                save.ended = Some(offset);
                save.code = Some(*code);
                save.why = why.clone();
            }
            WorkRecord::AnalysisRequested { item } => {
                self.open_feature(item)?;
                let d = &mut self.features.get_mut(item).ok_or(Reject::NotAFeature)?.docs;
                d.analysis_requests = d.analysis_requests.saturating_add(1);
                d.last_analysis_request = Some(offset);
                // One open at a time: a second ask while one waits is counted and opens nothing.
                if self.open_analysis(item).is_none() {
                    self.open_feature_item(
                        item,
                        WorkKind::Analysis,
                        "Analyse the docs again",
                        offset,
                        [("asked", offset)],
                    );
                }
            }
            WorkRecord::AnalysisProposed {
                item,
                q,
                link,
                reason,
                docs,
                source,
            } => self.link_proposed(offset, rec, item, *q, link, reason, docs, source)?,
            WorkRecord::AnalysisAccepted { item, q } => {
                let i = self.link_accept_check(item, *q)?;
                let p = &self.features[item].docs.proposals[i];
                let (link, why) = (p.link.clone(), p.reason.clone());
                let q = Some(*q);
                match &link {
                    LinkProposal::Edge { item: w, on } => {
                        self.add_hand_edge(item, w, on, &why, by.clone(), offset, q)?;
                    }
                    LinkProposal::ItemDoc {
                        item: w,
                        a,
                        role,
                        section,
                    } => {
                        let d = &mut self.feature_mut_docs(item)?;
                        d.item_docs.entry(w.clone()).or_default().push(ItemDoc {
                            a: *a,
                            role: *role,
                            section: section.clone(),
                            by: by.clone(),
                            at: offset,
                            proposal: q,
                        });
                    }
                    LinkProposal::Doc {
                        doc_kind,
                        repo,
                        path,
                        title,
                    } => {
                        let a = next(self.feature_mut_docs(item)?.docs_issued);
                        self.link_doc(
                            item,
                            a,
                            *doc_kind,
                            repo,
                            path,
                            title,
                            by.clone(),
                            offset,
                            q,
                        )?;
                    }
                    LinkProposal::DocRel { from, to, rel } => {
                        let d = self.feature_mut_docs(item)?;
                        let l = next(d.rels_issued);
                        d.rels_issued = l;
                        d.rels.insert(
                            l,
                            DocRel {
                                from: *from,
                                to: *to,
                                rel: *rel,
                                by: by.clone(),
                                at: offset,
                                proposal: q,
                            },
                        );
                    }
                    LinkProposal::ItemCode {
                        item: w,
                        repo,
                        symbol,
                    } => self.link_code(item, w, repo, symbol, by.clone(), offset, q)?,
                }
                self.feature_mut_docs(item)?.proposals[i].state =
                    LinkState::Accepted { by, at: offset };
            }
            WorkRecord::AnalysisRejected { item, q, reason } => {
                let f = self.open_feature(item)?;
                let i = proposal_index(&f.docs, *q)?;
                if reason.is_empty() {
                    return Err(Reject::MissingField);
                }
                if reason.len() > MAX_FEATURE_REASON {
                    return Err(Reject::TooLong);
                }
                self.feature_mut_docs(item)?.proposals[i].state =
                    LinkState::Rejected { by, at: offset };
            }
            _ => return Err(Reject::NotAFeature),
        }
        Ok(())
    }

    /// Whether a person's accept of link proposal `q` on `feature` would be
    /// taken now, and the proposal's index if so. The fold's accept runs this
    /// first, and the page asks it to show Accept disabled with the reason, so
    /// the two cannot disagree. Every rule is checked again: what was fine
    /// when proposed may not be now.
    pub fn link_accept_check(&self, feature: &ItemId, q: u32) -> Result<usize, Reject> {
        let f = self.open_feature(feature)?;
        let i = proposal_index(&f.docs, q)?;
        let link = &f.docs.proposals[i].link;
        self.check_link(feature, link)?;
        Ok(i)
    }

    /// Every link proposal on `feature` in number order, each open one with
    /// what [`State::link_accept_check`] says of an accept now. The tracker's
    /// docs read and the page's fold answer with it, so they agree.
    pub fn link_queue(&self, feature: &ItemId) -> Vec<QueuedLink<'_>> {
        let Some(f) = self.features.get(feature) else {
            return Vec::new();
        };
        f.docs
            .proposals
            .iter()
            .map(|p| QueuedLink {
                link: p,
                refused: p
                    .is_open()
                    .then(|| self.link_accept_check(feature, p.q).err())
                    .flatten(),
            })
            .collect()
    }

    /// The open `analysis` item directly under feature `feature`, if any.
    pub fn open_analysis(&self, feature: &ItemId) -> Option<&ItemId> {
        self.items.get(feature)?.children.iter().find(|c| {
            self.items
                .get(*c)
                .is_some_and(|i| i.work == WorkKind::Analysis && i.closed.is_none())
        })
    }

    fn feature_mut_docs(&mut self, feature: &ItemId) -> Result<&mut DocSpace, Reject> {
        Ok(&mut self
            .features
            .get_mut(feature)
            .ok_or(Reject::NotAFeature)?
            .docs)
    }

    /// Links doc `a` to `feature`; the checks have passed.
    #[allow(clippy::too_many_arguments)]
    fn link_doc(
        &mut self,
        feature: &ItemId,
        a: u32,
        kind: DocKind,
        repo: &str,
        path: &str,
        title: &str,
        by: Key,
        offset: u64,
        proposal: Option<u32>,
    ) -> Result<(), Reject> {
        let doc = Doc {
            kind,
            repo: repo.to_owned(),
            path: path.to_owned(),
            title: title.to_owned(),
            by,
            at: offset,
            read_error: None,
            read_ok_at: None,
            read: None,
            save: None,
            pr: None,
            proposal,
        };
        let d = self.feature_mut_docs(feature)?;
        d.docs_issued = a;
        d.docs.insert(a, doc);
        Ok(())
    }

    /// The feature `item` is under, if it may link doc `a` at `section`: what
    /// `item_doc_linked` checks.
    fn check_item_doc(
        &self,
        item: &ItemId,
        a: u32,
        section: &Option<String>,
    ) -> Result<ItemId, Reject> {
        let feature = self.feature_for_item(item)?;
        let d = &self.features[&feature].docs;
        if !d.docs.contains_key(&a) {
            return Err(Reject::UnknownDoc);
        }
        check_section(section)?;
        let mine = d.item_docs.get(item).map_or(&[][..], Vec::as_slice);
        if mine.iter().any(|l| l.a == a) {
            return Err(Reject::Duplicate);
        }
        if mine.len() >= MAX_ITEM_DOCS || d.item_link_count() >= MAX_FEATURE_ITEM_DOCS {
            return Err(Reject::LimitReached);
        }
        Ok(feature)
    }

    /// Whether a hard edge "`item` waits for `on`" is new and closes no cycle.
    fn check_edge_links(&self, item: &ItemId, on: &ItemId) -> Result<(), Reject> {
        if self.is_linked(item, on) {
            return Err(Reject::NoChange);
        }
        // Hard edges only: a derived edge that now closes a cycle is
        // skipped, so it must not stop a person's own edge.
        if self.reaches(on, item) {
            return Err(Reject::Cycle);
        }
        Ok(())
    }

    /// Adds a hard edge with who added it and why; the checks have passed.
    #[allow(clippy::too_many_arguments)]
    fn add_hand_edge(
        &mut self,
        feature: &ItemId,
        item: &ItemId,
        on: &ItemId,
        why: &str,
        by: Key,
        offset: u64,
        proposal: Option<u32>,
    ) -> Result<(), Reject> {
        self.add_edge((item.clone(), on.clone()));
        self.feature_mut_docs(feature)?.hand_edges.push(HandEdge {
            item: item.clone(),
            on: on.clone(),
            why: why.to_owned(),
            by,
            at: offset,
            proposal,
        });
        Ok(())
    }

    /// Whether what `link` proposes could be written on feature `feature` now,
    /// by the rules of the record an accept makes of it. Checked when it is
    /// proposed and again when it is accepted.
    fn check_link(&self, feature: &ItemId, link: &LinkProposal) -> Result<(), Reject> {
        let same = |f: ItemId| {
            if f == *feature {
                Ok(())
            } else {
                Err(Reject::OutsideFeature)
            }
        };
        let d = &self.open_feature(feature)?.docs;
        match link {
            LinkProposal::Edge { item, on } => {
                same(self.edge_feature(item, on)?)?;
                self.check_edge_links(item, on)
            }
            LinkProposal::ItemDoc {
                item, a, section, ..
            } => same(self.check_item_doc(item, *a, section)?),
            LinkProposal::Doc {
                repo, path, title, ..
            } => check_new_doc(d, repo, path, title),
            LinkProposal::DocRel { from, to, rel } => check_new_rel(d, *from, *to, *rel),
            LinkProposal::ItemCode { item, repo, symbol } => {
                same(self.check_item_code(item, repo, symbol)?)
            }
        }
    }

    /// Folds `analysis_proposed`: an agent holding an `analysis` item under
    /// `feature` proposes `link`. Every refusal comes before the change.
    #[allow(clippy::too_many_arguments)]
    fn link_proposed(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        feature: &ItemId,
        q: u32,
        link: &LinkProposal,
        reason: &str,
        docs: &[u32],
        source: &Source,
    ) -> Result<(), Reject> {
        let d = &self.open_feature(feature)?.docs;
        if q != next(u32::try_from(d.proposals.len()).unwrap_or(u32::MAX)) {
            return Err(Reject::BadNumber);
        }
        self.check_source(feature, rec, source)?;
        let Source::Agent { item, attempt, .. } = source else {
            return Err(Reject::ActorNotAllowed);
        };
        // Only the agent mapping the feature proposes links, not any worker under it.
        if self.items.get(item).map(|i| i.work) != Some(WorkKind::Analysis) {
            return Err(Reject::NotHolder);
        }
        plain_text(reason, MAX_LINK_REASON)?;
        if docs.len() > MAX_LINK_DOCS {
            return Err(Reject::TooLong);
        }
        if docs.iter().any(|a| !d.docs.contains_key(a)) {
            return Err(Reject::UnknownDoc);
        }
        if docs.iter().enumerate().any(|(i, a)| docs[..i].contains(a)) {
            return Err(Reject::Duplicate);
        }
        // Length first: the counts below walk the list.
        if d.proposals.len() >= MAX_LINK_PROPOSALS {
            return Err(Reject::LimitReached);
        }
        let mine = |p: &&ProposedLink| p.by == rec.by;
        let open = |p: &&ProposedLink| p.is_open();
        // The share is lifetime; the open counts free as a person decides.
        if d.proposals.iter().filter(mine).count() >= MAX_LINKS_PER_AGENT
            || d.proposals.iter().filter(open).count() >= MAX_OPEN_AGENT_LINKS
            || d.proposals.iter().filter(open).filter(mine).count() >= MAX_OPEN_LINKS_PER_AGENT
        {
            return Err(Reject::LimitReached);
        }
        if d.proposals.iter().any(|p| p.is_open() && p.link == *link) {
            return Err(Reject::Duplicate);
        }
        self.check_link(feature, link)?;
        let note = ProposedLink {
            q,
            link: link.clone(),
            reason: reason.to_owned(),
            docs: docs.to_vec(),
            by: rec.by.clone(),
            item: item.clone(),
            attempt: *attempt,
            at: offset,
            at_ms: rec.at_ms,
            state: LinkState::Open,
        };
        let d = self.feature_mut_docs(feature)?;
        d.proposals.push(note);
        d.confirm_derived(offset);
        Ok(())
    }

    /// The doc whose newest save is `request` and still pending: there is
    /// at most one end to a save.
    fn pending_save(&mut self, feature: &ItemId, request: u32) -> Result<&mut Doc, Reject> {
        let f = self.features.get_mut(feature).ok_or(Reject::NotAFeature)?;
        f.docs
            .docs
            .values_mut()
            .find(|d| {
                d.save
                    .as_ref()
                    .is_some_and(|s| s.request == request && s.state == SaveState::Pending)
            })
            .ok_or(Reject::UnknownEntry)
    }

    fn doc_mut(&mut self, feature: &ItemId, a: u32) -> Result<&mut Doc, Reject> {
        self.features
            .get_mut(feature)
            .and_then(|f| f.docs.docs.get_mut(&a))
            .ok_or(Reject::UnknownDoc)
    }

    /// The feature `id`, which must be open.
    fn open_feature(&self, id: &ItemId) -> Result<&super::Feature, Reject> {
        let f = self.features.get(id).ok_or(Reject::NotAFeature)?;
        if f.closed.is_some() {
            return Err(Reject::FeatureClosed);
        }
        Ok(f)
    }

    /// Adds a hard edge and notes that what the docs derived may have changed.
    pub(super) fn add_edge(&mut self, edge: (ItemId, ItemId)) {
        if self.edges.insert(edge) {
            self.docs_dirty.0 = true;
        }
    }

    /// Removes a hard edge and notes that what the docs derived may have changed.
    pub(super) fn drop_edge(&mut self, edge: &(ItemId, ItemId)) {
        if self.edges.remove(edge) {
            self.docs_dirty.0 = true;
            // A later edge between the same two items is a new one, with its own author.
            if let Some(f) = self
                .items
                .get(&edge.0)
                .and_then(|i| self.features.get_mut(&i.root.clone()))
            {
                f.docs
                    .hand_edges
                    .retain(|e| (&e.item, &e.on) != (&edge.0, &edge.1));
            }
        }
    }

    /// Derives again for the features a record can have changed: the one it
    /// names, and every feature with doc links when the hard edges moved.
    pub(super) fn refresh_derived(&mut self, offset: u64, rec: &WorkLogged) {
        let named = match &rec.record {
            WorkRecord::DocLinked { item, .. }
            | WorkRecord::DocUnlinked { item, .. }
            | WorkRecord::DocRelAdded { item, .. }
            | WorkRecord::DocRelRemoved { item, .. }
            | WorkRecord::DocRead { item, .. }
            | WorkRecord::AnalysisRequested { item }
            | WorkRecord::AnalysisAccepted { item, .. }
            | WorkRecord::CodeAnalysisRead { item, .. } => Some(item.clone()),
            WorkRecord::ItemDocLinked { item, .. }
            | WorkRecord::ItemDocUnlinked { item, .. }
            | WorkRecord::DependencyDismissed { item, .. }
            | WorkRecord::DependencyRestored { item, .. }
            | WorkRecord::EdgeAdded { item, .. }
            | WorkRecord::EdgeRemoved { item, .. }
            | WorkRecord::ItemCodeLinked { item, .. }
            | WorkRecord::ItemCodeUnlinked { item, .. } => {
                self.items.get(item).map(|i| i.root.clone())
            }
            _ => None,
        };
        let dirty = std::mem::take(&mut self.docs_dirty.0);
        if !dirty && named.is_none() {
            return;
        }
        // Hard links cross trees, so a loop can run through several features.
        // Every feature with docs derives in id order, each seeing the edges the
        // ones before it placed, so the result depends only on the log's state.
        let features: Vec<ItemId> = self
            .features
            .iter()
            .filter(|(_, f)| !f.docs.is_empty())
            .map(|(id, _)| id.clone())
            .collect();
        let mut earlier = BTreeSet::new();
        for id in features {
            earlier.extend(self.derive_for(&id, offset, rec.at_ms, &earlier));
        }
    }

    /// Derives for one feature and returns the edges it applied.
    fn derive_for(
        &mut self,
        feature: &ItemId,
        offset: u64,
        at_ms: u64,
        earlier: &BTreeSet<(ItemId, ItemId)>,
    ) -> Vec<(ItemId, ItemId)> {
        let Some(f) = self.features.get(feature) else {
            return Vec::new();
        };
        let code = self.code_edges(feature);
        let derived = f.docs.derive(&self.edges, earlier, &code);
        let applied = |d: &Derived| {
            d.applied
                .iter()
                .map(|e| (e.waiter.clone(), e.prerequisite.clone()))
                .collect::<Vec<_>>()
        };
        if derived == f.docs.derived {
            return applied(&derived);
        }
        let out = applied(&derived);
        let was: BTreeSet<(ItemId, ItemId)> = f
            .docs
            .derived
            .applied
            .iter()
            .map(|e| (e.waiter.clone(), e.prerequisite.clone()))
            .collect();
        let now: BTreeSet<(ItemId, ItemId)> = derived
            .applied
            .iter()
            .map(|e| (e.waiter.clone(), e.prerequisite.clone()))
            .collect();
        for pair in was.difference(&now) {
            self.derived_edges.remove(pair);
        }
        for pair in now.difference(&was) {
            self.derived_edges.insert(pair.clone());
        }
        if let Some(f) = self.features.get_mut(feature) {
            f.docs.derived = derived;
            f.docs.confirm_derived(offset);
        }
        // An edge that appears or goes holds or frees its waiter without a
        // record of its own, so the waits that follow the waiter are redone.
        let moved: BTreeSet<&ItemId> = was.symmetric_difference(&now).map(|(w, _)| w).collect();
        for waiter in moved.into_iter().cloned().collect::<Vec<_>>() {
            self.refresh_wait(&waiter, at_ms);
            self.refresh_waiting_since(&waiter, offset);
        }
        out
    }

    /// What `id` waits on, open or not: its hard links and the edges derived
    /// from docs. Hard-only checks (a cycle, an unlink) use `links_from`.
    pub(super) fn held_from<'a>(
        &'a self,
        id: &ItemId,
    ) -> impl Iterator<Item = &'a ItemId> + use<'a> {
        let owner = id.clone();
        let lowest = ItemId::new("-").expect("a valid name");
        let derived = self
            .derived_edges
            .range((owner.clone(), lowest)..)
            .take_while(move |(a, _)| *a == owner)
            .map(|(_, b)| b);
        self.links_from(id).chain(derived)
    }

    /// The items that wait on `id`, through a hard link or a derived edge.
    pub(super) fn dependents_of(&self, id: &ItemId) -> Vec<ItemId> {
        self.edges
            .iter()
            .chain(self.derived_edges.iter())
            .filter(|(_, b)| b == id)
            .map(|(a, _)| a.clone())
            .collect()
    }

    /// The plain-words reason for a derived edge, as the page shows it.
    pub fn derived_reason(&self, feature: &ItemId, e: &DerivedEdge) -> String {
        let docs = self.features.get(feature).map(|f| &f.docs);
        let path = |a: &u32| {
            docs.and_then(|d| d.docs.get(a))
                .map_or_else(|| format!("doc {a}"), |d| d.path.clone())
        };
        match e.rule {
            Rule::SameDoc { doc } => format!(
                "{} changes {}, which {} reads",
                e.prerequisite,
                path(&doc),
                e.waiter
            ),
            Rule::Calls => format!(
                "{} links code that calls code {} links, in the call graph",
                e.waiter, e.prerequisite
            ),
            Rule::OneHop { changes, links, .. } | Rule::OneHopRead { changes, links, .. } => {
                format!(
                    "{} changes {}, which {} depends on and {} links",
                    e.prerequisite,
                    path(&changes),
                    path(&links),
                    e.waiter
                )
            }
        }
    }
}
