//! Feature spaces: a feature's spec link, thread, rulings and proposals, and
//! the light that says whether everything the design asks for is recorded
//! (docs/design/feature-spaces.md).
//!
//! Only a person writes these records at format 30. Who among people may
//! write which (owner, decider, admin) is the tracker's check: the fold does
//! not read `org.events`.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{Budget, Closure, DEFAULT_COST_MICROS, DEFAULT_REDOS, Item, Reject, Stage, State};
use crate::artifact::ArtifactId;
use crate::names::{ItemId, Key};
use crate::work::{
    Actor, MAX_COMMIT, MAX_COVERS, MAX_FEATURE_FIELD, MAX_FEATURE_REASON, MAX_PUBLISHED,
    MAX_RULING_TEXT, MAX_RULING_TITLE, MAX_RULINGS, MAX_THREAD_ENTRIES, MAX_THREAD_TEXT, MAX_TITLE,
    Target, ThreadKind, WorkKind, WorkLogged, WorkRecord,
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
    /// The ruling set's version: the offset of the last record that changed
    /// it, which is the feature's creation until the first ruling.
    pub version: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<FeatureClosure>,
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
    /// The offset of the `thread_resolved` that resolved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<u64>,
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
}

/// A suggested ruling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulingProposal {
    pub p: u32,
    pub title: String,
    pub text: String,
    pub by: Key,
    pub at: u64,
    pub state: ProposalState,
    /// The offset of the accept or reject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<u64>,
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
    fn next_ruling(&self) -> u32 {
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
    /// Items under the feature, and those that are not `split` items.
    pub items: u32,
    pub work_items: u32,
}

impl State {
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

    /// The light of feature `id`, from recorded fields only. Gray (no spec
    /// published) is checked first, then red (a person must act), then amber
    /// (agents have work), so the most urgent reason shows.
    pub fn feature_light(&self, id: &ItemId) -> Option<FeatureLight> {
        let f = self.features.get(id)?;
        let root = self.items.get(id)?;
        let under: Vec<&Item> = self
            .items
            .values()
            .filter(|i| i.root == *id && i.id != *id)
            .collect();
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
            .filter(|i| !self.finished(i))
            .map(|i| i.id.clone())
            .collect();
        let tracker_made = |i: &&Item| matches!(i.work, WorkKind::Split | WorkKind::SpecUpdate);
        let work_items = under.iter().filter(|i| !tracker_made(i)).count();
        let budget_spent = root.over_budget;
        let open = f.closed.is_none();
        let spec_published = !f.published.is_empty();
        let reserved = f.reserved();
        let red = !open_proposals.is_empty()
            || reserved.is_some()
            || !open_questions.is_empty()
            || !uncovered.is_empty()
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

    /// Folds one feature record. Every refusal comes before the first change.
    pub(super) fn feature_step(&mut self, offset: u64, rec: &WorkLogged) -> Result<(), Reject> {
        // Agents and ingest write feature records only from later formats.
        if rec.actor != Actor::Person {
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
                    version: offset,
                    closed: None,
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
            }
            WorkRecord::ThreadEntry {
                n,
                entry_kind,
                text,
                reply_to,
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
                self.feature_mut(id)?.thread.push(ThreadNote {
                    n: *n,
                    kind: *entry_kind,
                    by,
                    at: offset,
                    reply_to: *reply_to,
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
                ..
            } => {
                check_text(title, MAX_RULING_TITLE)?;
                check_text(text, MAX_RULING_TEXT)?;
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
                });
                f.version = offset;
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
            }
            WorkRecord::RulingProposed { p, title, text, .. } => {
                if *p != count(f.proposals.len()) {
                    return Err(Reject::BadNumber);
                }
                check_text(title, MAX_RULING_TITLE)?;
                check_text(text, MAX_RULING_TEXT)?;
                self.feature_mut(id)?.proposals.push(RulingProposal {
                    p: *p,
                    title: title.clone(),
                    text: text.clone(),
                    by,
                    at: offset,
                    state: ProposalState::Open,
                    decided_at: None,
                });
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
        for (key, at) in entries {
            it.context.insert(Key::new(key).expect("a valid key"), at);
        }
        self.new_item(it);
    }

    /// The `split` item the publish at `offset` opened, if the budget paid for it.
    pub fn published_split(&self, feature: &ItemId, offset: u64) -> Option<&ItemId> {
        let id = feature_item_id(feature, WorkKind::Split, offset);
        self.items
            .get_key_value(&id)
            .filter(|(_, i)| i.parent.as_ref() == Some(feature) && i.work == WorkKind::Split)
            .map(|(k, _)| k)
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
pub(super) fn feature_item_id(feature: &ItemId, work: WorkKind, offset: u64) -> ItemId {
    let hash = ArtifactId::of(format!("feature_item\n{feature}\n{work:?}\n{offset}").as_bytes());
    ItemId::new(format!("{DERIVED_ID_PREFIX}{}", &hash.as_str()[2..22]))
        .expect("hash characters are valid")
}
