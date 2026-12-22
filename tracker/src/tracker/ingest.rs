//! What the ingest worker may do through the tracker. It writes only the
//! records upstream sync needs, as the tracker's role under its own name, and
//! keeps its cursor in Felix so a restart does not import again.

use kbl_core::artifact::INLINE_LIMIT;
use kbl_core::content::Content;
use kbl_core::names::{ItemId, Key};
use kbl_core::work::{
    Actor, ArchitectureReason, CloseWhy, IncidentSource, PrPhase, ReviewPass, ReviewSpec, Source,
    WorkKind, WorkRecord,
};
use kbl_core::work_fold::{State, WriteBackState};
use serde_json::{Value, json};

use super::{Error, TextRead, Tracker};
use crate::felix::Broker;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// Features one listing names, and spec commits it asks to copy for each.
const MAX_LISTED_FEATURES: usize = 100;
const MAX_UNFETCHED: usize = 3;
/// Queued write-backs one feature shows in a listing.
const MAX_LISTED_WRITEBACKS: usize = 5;

/// What a worker asks the features listing for. Every field narrows or pages;
/// none widens what its token and the team's closed sources allow.
#[derive(Default)]
pub(crate) struct FeatureWant {
    pub(crate) source: Option<String>,
    pub(crate) repos: Option<BTreeSet<String>>,
    /// The last feature item the worker read; the page starts after it.
    pub(crate) after: Option<String>,
    pub(crate) limit: usize,
}

/// Longest saved state: a cache value, not a log.
const MAX_STATE_BYTES: usize = 4 << 20;

/// The source whose worker reads pull requests. Its token may record a
/// request's state on a root from any source, since an agent's request lives
/// here whatever tracker the issue is in.
const PULL_REQUEST_SOURCE: &str = "github";

/// The sources one ingest call may not reach, by lower-case source id.
#[derive(Default)]
pub(crate) struct Shut {
    /// Another team's sources, and those this team removed.
    closed: Arc<BTreeSet<String>>,
    /// For a token bound to a team, the only sources it reaches.
    only: Option<Arc<BTreeSet<String>>>,
}

impl Shut {
    pub(crate) fn new(closed: Arc<BTreeSet<String>>, only: Option<Arc<BTreeSet<String>>>) -> Self {
        Self { closed, only }
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        let id = id.to_ascii_lowercase();
        self.closed.contains(&id) || self.only.as_ref().is_some_and(|o| !o.contains(&id))
    }

    /// Whether the token is bound to a team, so everything it does not own
    /// is shut, not only what another team owns.
    pub(crate) fn team_bound(&self) -> bool {
        self.only.is_some()
    }

    /// Whether a team-bound token's team owns a source of `vendor`.
    pub(crate) fn has_vendor(&self, vendor: &str) -> bool {
        self.only.as_ref().is_some_and(|o| {
            o.iter()
                .any(|s| s.split_once(':').is_some_and(|(v, _)| v == vendor))
        })
    }

    /// Whether a team-bound token may keep state under `source`: the id of a
    /// source its team owns, or the name of a vendor it has a source of.
    pub(crate) fn keeps(&self, source: &str) -> bool {
        if source.contains(':') {
            self.only.is_some() && !self.contains(source)
        } else {
            self.has_vendor(source)
        }
    }

    pub(crate) fn has_target(&self, source: &str, repo: &str) -> bool {
        !self.contains(&format!("{source}:{repo}"))
    }

    /// Whether every source `record` touches is the team's, and it touches at
    /// least one: each existing item it names, by its root's target and its
    /// own, and each source the record names itself. A record this cannot
    /// place is refused.
    fn covers(&self, state: &State, record: &WorkRecord) -> bool {
        let mut ids = source_ids(state, record);
        match record {
            WorkRecord::SourceStalled { source, repo, .. } => {
                ids.push(format!("{source}:{repo}"));
            }
            WorkRecord::Incident { repos, .. } => {
                ids.extend(repos.iter().map(|t| format!("{}:{}", t.source, t.repo)));
            }
            _ => {}
        }
        // An import names its item before the item is there, or attaches an
        // accepted prerequisite; either way its own id says the source.
        if !matches!(record, WorkRecord::Imported { .. }) {
            for id in targets(record).into_iter().chain(record.item()) {
                let Some(item) = state.items.get(id) else {
                    continue;
                };
                let root = state.items.get(&item.root).and_then(|r| r.target.as_ref());
                let Some(root) = root else {
                    return false;
                };
                ids.extend(
                    std::iter::once(root)
                        .chain(item.target.as_ref())
                        .map(|t| format!("{}:{}", t.source, t.repo)),
                );
            }
        }
        !ids.is_empty() && ids.iter().all(|id| !self.contains(id))
    }
}

/// Whether ingest may write this record. Budgets, claims, answers and the
/// records a person writes are not among them. Of the feature records it may
/// write an upstream proposal and the two about what it read, never a ruling.
fn allowed(record: &WorkRecord) -> bool {
    match record {
        WorkRecord::RulingProposed { source, .. } => {
            matches!(source, Some(Source::Upstream { .. }))
        }
        WorkRecord::SpecFetched { .. }
        | WorkRecord::ProposalSourceChanged { .. }
        | WorkRecord::WritebackPosted { .. }
        | WorkRecord::WritebackFailed { .. }
        | WorkRecord::CommandsRead { .. } => true,
        // Only a read of a file, never a link: which files are docs is a person's call.
        WorkRecord::DocRead { .. } => true,
        // The state of the pull request a doc was saved to, read upstream.
        WorkRecord::DocPrRead { .. } => true,
        // What it read of a call graph and the analysis of it; never a code link.
        WorkRecord::CodeIndexRead { .. } | WorkRecord::CodeAnalysisRead { .. } => true,
        // A policy acceptance is the tracker's own write, never ingest's.
        WorkRecord::Accepted { admitted_by, .. } => admitted_by.is_none(),
        WorkRecord::IntakeTier { .. } => true,
        // A repo with no architecture files, or whose head moved; never a person's review.
        WorkRecord::ArchitectureRequested { reason, .. } => matches!(
            reason,
            ArchitectureReason::Missing | ArchitectureReason::Sweep
        ),
        WorkRecord::Imported { .. }
        | WorkRecord::Context { .. }
        | WorkRecord::Linked { .. }
        | WorkRecord::Unlinked { .. }
        | WorkRecord::Updated { .. }
        | WorkRecord::LeftScope { .. }
        | WorkRecord::ReturnedToScope { .. }
        | WorkRecord::PrStatus { .. }
        | WorkRecord::CheckEvidence { .. }
        | WorkRecord::PrChanges { .. }
        // What people with write access said on a root's request; never who.
        | WorkRecord::ReviewComments { .. }
        | WorkRecord::FlakeRetried { .. }
        | WorkRecord::SourceStalled { .. }
        | WorkRecord::MainStatus { .. }
        | WorkRecord::Reopened { .. }
        | WorkRecord::Shipped { .. } => true,
        // The start of a lane-based merge, which the fold takes only for a
        // root that is due at that request and head.
        WorkRecord::AutoMergeStarted { .. } => true,
        // Where a merged request's merge went, and the request that undid it.
        WorkRecord::Deployed { .. }
        | WorkRecord::RolledBack { .. }
        | WorkRecord::Reverted { .. } => true,
        // An incident read from an incident source; a hand-written one is a
        // person's, and which roots caused it is a person's call.
        WorkRecord::Incident { source, .. } => *source != IncidentSource::Manual,
        // Whether it opens fix work is the tracker's call, under `auto_fix_tries`.
        WorkRecord::CheckFailed { fix, .. } | WorkRecord::RunEnded { fix, .. } => !fix,
        // Upstream's labels and milestone and a rule's class; never a person's title or tier.
        WorkRecord::Edited { title, tier, .. } => title.is_none() && tier.is_none(),
        // The two items an admitted root starts with.
        WorkRecord::Proposed { work, .. } => matches!(work, WorkKind::Triage | WorkKind::Augment),
        WorkRecord::Closed { why, .. } => matches!(
            why,
            CloseWhy::Completed | CloseWhy::Upstream | CloseWhy::Merged
        ),
        _ => false,
    }
}

/// The existing items a record acts on. Ingest may touch only roots it
/// imported, so these must all be among them.
fn targets(record: &WorkRecord) -> Vec<&ItemId> {
    match record {
        WorkRecord::Accepted { item, .. }
        | WorkRecord::IntakeTier { item, .. }
        | WorkRecord::Context { item, .. }
        | WorkRecord::Updated { item, .. }
        | WorkRecord::LeftScope { item }
        | WorkRecord::ReturnedToScope { item }
        | WorkRecord::PrStatus { item, .. }
        | WorkRecord::CheckEvidence { item, .. }
        | WorkRecord::PrChanges { item, .. }
        | WorkRecord::FlakeRetried { item, .. }
        | WorkRecord::CheckFailed { item, .. }
        | WorkRecord::RunEnded { item, .. }
        | WorkRecord::Reopened { item }
        | WorkRecord::Shipped { item, .. }
        | WorkRecord::Deployed { item, .. }
        | WorkRecord::RolledBack { item, .. }
        | WorkRecord::Reverted { item, .. }
        | WorkRecord::Edited { item, .. }
        | WorkRecord::Closed { item, .. } => vec![item],
        WorkRecord::Linked { item, to } | WorkRecord::Unlinked { item, to } => vec![item, to],
        WorkRecord::Proposed {
            parent: Some(parent),
            ..
        } => vec![parent],
        _ => Vec::new(),
    }
}

/// The org source ids (`github:o/r`) a record is about: its targets' roots'
/// repos, an imported issue's repo, or a reported default branch's.
fn source_ids(state: &kbl_core::work_fold::State, record: &WorkRecord) -> Vec<String> {
    let mut ids: Vec<String> = targets(record)
        .into_iter()
        .filter_map(|item| {
            let root = state.items.get(&state.items.get(item)?.root)?;
            let t = root.target.as_ref()?;
            Some(format!("{}:{}", t.source, t.repo))
        })
        .collect();
    // A feature record is about its feature's repo, and a spec copy also about
    // the repo the spec is read from.
    if let WorkRecord::RulingProposed { item, .. }
    | WorkRecord::SpecFetched { item, .. }
    | WorkRecord::ProposalSourceChanged { item, .. }
    | WorkRecord::WritebackPosted { item, .. }
    | WorkRecord::WritebackFailed { item, .. }
    | WorkRecord::DocRead { item, .. }
    | WorkRecord::DocPrRead { item, .. }
    | WorkRecord::CodeAnalysisRead { item, .. }
    | WorkRecord::CommandsRead { item, .. } = record
        && let Some(t) = state.items.get(item).and_then(|it| it.target.as_ref())
    {
        ids.push(format!("{}:{}", t.source, t.repo));
        if let Some(link) = state.features.get(item).and_then(|f| f.spec.as_ref())
            && matches!(record, WorkRecord::SpecFetched { .. })
        {
            ids.push(format!("{}:{}", t.source, link.repo));
        }
        // A read is also about the repo its doc lives in.
        if let WorkRecord::DocRead { a, .. } | WorkRecord::DocPrRead { a, .. } = record
            && let Some(d) = state.features.get(item).and_then(|f| f.docs.docs.get(a))
        {
            ids.push(format!("{}:{}", t.source, d.repo));
        }
        // An analysis is also about the repo whose code it read.
        if let WorkRecord::CodeAnalysisRead { repo, .. } = record {
            ids.push(format!("{}:{repo}", t.source));
        }
    }
    // An index read is about the repo for every open feature that reads its code.
    if let WorkRecord::CodeIndexRead { repo, .. } = record {
        for (id, f) in &state.features {
            if let Some(t) = state.items.get(id).and_then(|it| it.target.as_ref())
                && f.closed.is_none()
                && state.code_work(id).iter().any(|w| w.repo == *repo)
            {
                ids.push(format!("{}:{repo}", t.source));
            }
        }
    }
    match record {
        WorkRecord::Imported {
            source,
            upstream_id,
            ..
        } => {
            if let Some((repo, _)) = upstream_id.split_once('#')
                && repo.contains('/')
            {
                ids.push(format!("{source}:{repo}"));
            }
        }
        WorkRecord::MainStatus { source, repo, .. } => ids.push(format!("{source}:{repo}")),
        WorkRecord::ArchitectureRequested { target, .. } => {
            ids.push(format!("{}:{}", target.source, target.repo))
        }
        _ => {}
    }
    ids
}

/// The flake list as ingest and people read it.
/// The checks that flipped on unchanged code often enough to be flake
/// suspects and are not on the flake list, most recently flipped first.
pub(crate) fn flake_suspects(state: &kbl_core::work_fold::State) -> Vec<Value> {
    state
        .flake_suspects()
        .into_iter()
        .map(|f| {
            json!({
                "source": f.target.source,
                "repo": f.target.repo,
                "check": f.check,
                "flips": f.flips,
                "heads": f.heads,
            })
        })
        .collect()
}

pub(crate) fn flake_list(state: &kbl_core::work_fold::State) -> Vec<Value> {
    state
        .flakes
        .iter()
        .map(|(name, f)| {
            json!({
                "flake": name,
                "check": f.check,
                "pattern": f.pattern,
                "issue": f.issue,
                "hits": f.hits,
            })
        })
        .collect()
}

/// The id of a root's review of a request: the same on every retry.
fn review_id(root: &ItemId, pr: &str, pass: &str) -> ItemId {
    let hash =
        kbl_core::artifact::ArtifactId::of(format!("review\n{root}\n{pr}\n{pass}").as_bytes());
    ItemId::new(format!("w{}", &hash.as_str()[2..22])).expect("hash characters are valid")
}

fn review_key(pr: &str, pass: ReviewPass) -> Key {
    let hash = kbl_core::artifact::ArtifactId::of(format!("{pr}\n{pass:?}").as_bytes());
    Key::new(format!("review-{}", &hash.as_str()[2..18])).expect("hash characters are valid")
}

fn refused(why: &str) -> Error {
    Error::Refused { why: why.into() }
}

impl<B: Broker> Tracker<B> {
    /// For a context record over an entry no agent owns: the offset of the
    /// entry now and what reading its text back found. The read happens with
    /// the core lock dropped.
    async fn stored_context(&self, record: &WorkRecord) -> Result<Option<(u64, TextRead)>, Error> {
        let WorkRecord::Context { item, entry, .. } = record else {
            return Ok(None);
        };
        let at = {
            let mut core = self.0.core.lock().await;
            let Some(it) = core.state.items.get(item) else {
                return Ok(None);
            };
            let Some(&at) = it.context.get(entry) else {
                return Ok(None);
            };
            if it.context_agents.contains_key(entry) {
                return Ok(None);
            }
            if let Some(t) = Self::cached_text(&mut core, at) {
                return Ok(Some((at, TextRead::Text(t))));
            }
            at
        };
        let read = self
            .read_texts(&[at])
            .await?
            .remove(&at)
            .unwrap_or(TextRead::Gone);
        if let TextRead::Text(t) = &read {
            self.0.core.lock().await.recall.texts.insert(at, t.clone());
        }
        Ok(Some((at, read)))
    }

    /// [`Self::ingest_record_in`] for a worker that is not tied to a source.
    #[cfg(test)]
    pub(crate) async fn ingest_record(&self, by: Key, record: WorkRecord) -> Result<Value, Error> {
        self.ingest_record_in(by, None, record).await
    }

    /// [`Self::ingest_record_checked`] with no source closed.
    #[cfg(test)]
    pub(crate) async fn ingest_record_in(
        &self,
        by: Key,
        source: Option<&str>,
        record: WorkRecord,
    ) -> Result<Value, Error> {
        self.ingest_record_checked(by, source, record, None).await
    }

    /// Appends an upstream sync record if the fold accepts it. A worker tied
    /// to a `source` acts only on that source's roots, except that the pull
    /// request worker may also record the state of a request for any root.
    /// A record about a source in `closed` is refused: one another team
    /// owns, or one this team removed. A root is matched by its target, and
    /// one without a target is not checked. For a team-bound token a record
    /// must be placed in the team's own sources ([`Shut::covers`]).
    pub(crate) async fn ingest_record_checked(
        &self,
        by: Key,
        source: Option<&str>,
        record: WorkRecord,
        closed: Option<&Shut>,
    ) -> Result<Value, Error> {
        let proposal = matches!(record, WorkRecord::RulingProposed { .. });
        let result = self.ingest_record_inner(by, source, record, closed).await;
        if proposal {
            let outcome = if result.is_ok() { "relayed" } else { "refused" };
            metrics::counter!(
                "kbl_tracker_feature_upstream_total",
                "team" => self.0.settings.team.clone(),
                "outcome" => outcome
            )
            .increment(1);
        }
        result
    }

    async fn ingest_record_inner(
        &self,
        by: Key,
        source: Option<&str>,
        mut record: WorkRecord,
        closed: Option<&Shut>,
    ) -> Result<Value, Error> {
        if !allowed(&record) {
            return Err(refused("not_allowed"));
        }
        if let WorkRecord::Context {
            text: Content::Text(text),
            ..
        } = &record
            && text.len() > INLINE_LIMIT
        {
            return Err(refused("too_big"));
        }
        // A record with no existing target (`Proposed` without a parent) is
        // refused by the fold: only the two admitted-root items are allowed.
        if matches!(record, WorkRecord::Proposed { parent: None, .. }) {
            return Err(refused("not_allowed"));
        }
        // A worker tied to a source imports only that source's issues, and
        // reports only that source's default branches and architecture.
        let imports = match &record {
            WorkRecord::Imported { source, .. } | WorkRecord::MainStatus { source, .. } => {
                Some(source.as_str())
            }
            WorkRecord::ArchitectureRequested { target, .. } => Some(target.source.as_str()),
            _ => None,
        };
        if source.is_some() && imports.is_some() && imports != source {
            return Err(refused("wrong_source"));
        }
        // Secret shapes in a comment are cut as in any proposal.
        if matches!(
            record,
            WorkRecord::RulingProposed { .. } | WorkRecord::WritebackFailed { .. }
        ) {
            kbl_core::redact::redact_record(&mut record);
        }
        // The copy a `spec_fetched` names must be one ingest stored here.
        if let WorkRecord::SpecFetched { digest, .. } = &record
            && !matches!(
                self.0.broker.cursor_get(&spec_name(digest)).await,
                Ok(Some(_))
            )
        {
            return Err(refused("no_such_copy"));
        }
        // The call graph or slice a code record names must be one stored here.
        self.check_code_record(&record).await?;
        self.begin().await?;
        let kind = record.kind();
        let stored = self.stored_context(&record).await?;
        let offset = {
            let mut core = self.0.core.lock().await;
            let sources = core.state.imported_sources();
            let reaches = |item: &ItemId| match (sources.get(item), source) {
                (None, _) => false,
                (Some(_), None) => true,
                (Some(root), Some(own)) => {
                    *root == own
                        || (own == PULL_REQUEST_SOURCE
                            && matches!(
                                record,
                                WorkRecord::PrStatus { .. }
                                    | WorkRecord::CheckEvidence { .. }
                                    | WorkRecord::PrChanges { .. }
                                    | WorkRecord::ReviewComments { .. }
                                    | WorkRecord::CheckFailed { .. }
                                    | WorkRecord::Deployed { .. }
                                    | WorkRecord::RolledBack { .. }
                                    | WorkRecord::Reverted { .. }
                            ))
                }
            };
            // A run's wait may be on a child of an imported root.
            let reached = match &record {
                WorkRecord::RunEnded { item, .. } => {
                    core.state.items.get(item).is_some_and(|i| reaches(&i.root))
                }
                _ => targets(&record).into_iter().all(reaches),
            };
            if !reached {
                return Err(refused("not_imported"));
            }
            drop(sources);
            // A worker tied to a source writes about that source's features
            // only, and an upstream proposal numbers itself here, so a race
            // with a person's proposal costs a retry and nothing else.
            if matches!(
                record,
                WorkRecord::RulingProposed { .. }
                    | WorkRecord::SpecFetched { .. }
                    | WorkRecord::ProposalSourceChanged { .. }
                    | WorkRecord::WritebackPosted { .. }
                    | WorkRecord::WritebackFailed { .. }
                    | WorkRecord::CommandsRead { .. }
                    | WorkRecord::DocRead { .. }
                    | WorkRecord::DocPrRead { .. }
                    | WorkRecord::CodeAnalysisRead { .. }
            ) {
                let item = record
                    .item()
                    .cloned()
                    .ok_or_else(|| refused("not_a_feature"))?;
                let Some(f) = core.state.features.get(&item) else {
                    return Err(refused("not_a_feature"));
                };
                let own = core
                    .state
                    .items
                    .get(&item)
                    .and_then(|it| it.target.as_ref())
                    .map(|t| t.source.as_str());
                if source.is_some() && own != source {
                    return Err(refused("wrong_source"));
                }
                if let WorkRecord::RulingProposed { p, .. } = &mut record {
                    *p = u32::try_from(f.proposals.len() + 1).unwrap_or(u32::MAX);
                }
            }
            // A doc read's proofs and unproven sections are format 43, its
            // unshaped sections and property proofs 52. On an older log the read
            // goes in without them, so it lands at the log's format.
            if let WorkRecord::DocRead {
                summary: Some(s), ..
            } = &mut record
            {
                s.fit_to(core.state.format());
            }
            if !Self::code_index_source_ok(&core.state, &record, source) {
                return Err(refused("wrong_source"));
            }
            if let Some(closed) = closed
                && (source_ids(&core.state, &record)
                    .iter()
                    .any(|id| closed.contains(id))
                    || (closed.team_bound() && !closed.covers(&core.state, &record)))
            {
                return Err(refused("source_closed"));
            }
            // The station runs only for a repo the team has work in.
            if let WorkRecord::ArchitectureRequested { target, .. } = &record
                && Self::architecture_repo_wanted(
                    &core.state,
                    &target.repo,
                    Some(&target.source),
                    closed,
                )
                .is_none()
            {
                return Err(refused("not_wanted"));
            }
            if let WorkRecord::Closed {
                item,
                why: CloseWhy::Merged,
            } = &record
                && !merged_request_reported(&core.state, item)
            {
                return Err(refused("not_merged"));
            }
            // A release can carry only a merge the tracker has seen, and the
            // release a person recorded stands.
            if let WorkRecord::Shipped { item, .. } = &record {
                if !merged_request_reported(&core.state, item) {
                    return Err(refused("not_merged"));
                }
                if core
                    .state
                    .items
                    .get(item)
                    .is_some_and(|it| it.release.is_some())
                {
                    return Err(refused("already_shipped"));
                }
            }
            // Deploy evidence is about a merge the tracker has seen.
            if let WorkRecord::Deployed { item, .. }
            | WorkRecord::RolledBack { item, .. }
            | WorkRecord::Reverted { item, .. } = &record
                && !merged_request_reported(&core.state, item)
            {
                return Err(refused("not_merged"));
            }
            // Ingest removes only an edge it made, so it may not take over one
            // that a prerequisite, an answer, a person or an agent made.
            if let WorkRecord::Linked { item, to } | WorkRecord::Unlinked { item, to } = &record {
                let edge = (item.clone(), to.clone());
                let ours = core.recall.ingest_edges.contains(&edge);
                match (&record, core.state.edges.contains(&edge)) {
                    (WorkRecord::Linked { .. }, true) if !ours => {
                        return Err(refused("already_linked"));
                    }
                    (WorkRecord::Unlinked { .. }, false) => return Err(refused("not_linked")),
                    (WorkRecord::Unlinked { .. }, true) if !ours => {
                        return Err(refused("not_ingests"));
                    }
                    _ => {}
                }
            }
            // Ingest that lost its saved state writes every open root's entries
            // again. The same text over an entry no agent owns changes nothing a
            // read shows, so it is not logged.
            if let WorkRecord::Context { item, entry, text } = &record
                && let Some(it) = core.state.items.get(item)
                && let Some(&at) = it.context.get(entry)
                && !it.context_agents.contains_key(entry)
                && let Some((known, read)) = &stored
                && *known == at
            {
                match read {
                    TextRead::Text(old) if old == text => {
                        return Ok(json!({ "kind": kind, "offset": at, "unchanged": true }));
                    }
                    // Retention trimmed the stored text, so readers can no longer
                    // see it. Writing the current text may repeat an entry; skipping
                    // would leave the item without it.
                    TextRead::Gone => {
                        eprintln!(
                            "kbl-tracker: context {entry} on {item} at offset {at}: \
                             previous text trimmed; writing current text"
                        );
                    }
                    _ => {}
                }
            }
            // A failed check becomes fix work while the check has tries left
            // and no fix for it is still open; otherwise a person reads it.
            if let WorkRecord::CheckFailed {
                item,
                pr,
                check,
                fix,
                ..
            } = &mut record
            {
                let tries = core.state.fix_check_tries(item, pr, check);
                *fix = tries < usize::from(self.0.settings.auto_fix_tries)
                    && !core.state.fix_check_open(item, pr, check);
            }
            // A failed run becomes fix work while its chain of fixes has
            // tries left; otherwise a person reads it.
            if let WorkRecord::RunEnded { item, fix, .. } = &mut record {
                *fix = core.state.run_fix_depth(item) < usize::from(self.0.settings.auto_fix_tries);
            }
            let opened = match &record {
                WorkRecord::PrStatus { item, status } if status.phase == PrPhase::Open => {
                    Some((item.clone(), status.pr.clone()))
                }
                _ => None,
            };
            let offset = self.append(&mut core, Actor::Tracker, by, record).await?;
            if let Some((root, pr)) = opened {
                self.open_reviews(&mut core, &root, &pr).await;
            }
            offset
        };
        self.sync_ready().await;
        Ok(json!({ "kind": kind, "offset": offset }))
    }

    /// When a request opens, the root gets a first-pass review and a final
    /// review of it, each for a reviewer tier, the final waiting for the first.
    /// Once per request: the ids come from the root and the request. Each piece
    /// is written only if it is missing, so a retry finishes a partial write.
    /// The tracker writes them itself, so ingest's token gains no new power.
    async fn open_reviews(&self, core: &mut super::Core, root: &ItemId, pr: &str) {
        let tiers = &self.0.settings.review_tiers;
        let (Some(first_tier), Some(final_tier)) = (tiers.first(), tiers.last()) else {
            return;
        };
        let id = |pass: &str| review_id(root, pr, pass);
        let (first, last) = (id("first"), id("final"));
        let plan = [
            (&first, ReviewPass::First, first_tier, "First-pass review"),
            (&last, ReviewPass::Final, final_tier, "Final review"),
        ];
        for (item, pass, tier, title) in plan {
            if core.state.items.contains_key(item) {
                continue;
            }
            let record = WorkRecord::Proposed {
                item: item.clone(),
                parent: Some(root.clone()),
                key: review_key(pr, pass),
                work: WorkKind::Review,
                title: format!("{title}: {pr}").chars().take(200).collect(),
                review: Some(ReviewSpec {
                    pass,
                    tier: tier.clone(),
                    pr: pr.to_owned(),
                }),
            };
            if let Err(e) = self
                .append(core, Actor::Tracker, self.0.me.clone(), record)
                .await
            {
                eprintln!("kbl-tracker: could not open the {title} for {pr}: {e}");
                return;
            }
        }
        if core.state.is_linked(&last, &first) {
            return;
        }
        let wait = WorkRecord::Linked {
            item: last,
            to: first,
        };
        if let Err(e) = self
            .append(core, Actor::Tracker, self.0.me.clone(), wait)
            .await
        {
            eprintln!("kbl-tracker: could not order the reviews of {pr}: {e}");
        }
    }

    /// Every imported root: what ingest needs to count a rule's open roots and
    /// to write back to the right pull request. Also the prerequisites ingest
    /// may open an upstream issue for. A worker tied to a source other than the
    /// pull request source sees only that source's; the pull request worker
    /// sees every root, to record a request's state on it.
    pub(crate) async fn ingest_roots(
        &self,
        tied: Option<&str>,
        closed: Option<&Shut>,
    ) -> Result<Value, Error> {
        let only = tied.filter(|s| *s != PULL_REQUEST_SOURCE);
        self.begin().await?;
        let mut fetched: HashMap<u64, TextRead> = HashMap::new();
        loop {
            let mut core = self.0.core.lock().await;
            let roots: Vec<Value> = core
                .state
                .imported()
                .filter(|(source, _, _)| only.is_none_or(|o| o == *source))
                .filter_map(|(source, upstream_id, item)| {
                    let it = core.state.items.get(item)?;
                    if let Some(c) = closed.filter(|c| c.team_bound())
                        && !(it.target.as_ref()).is_some_and(|t| c.has_target(&t.source, &t.repo))
                    {
                        return None;
                    }
                    Some(json!({
                        "item": item,
                        "source": source,
                        "upstream_id": upstream_id,
                        "stage": core.state.stage(item),
                        "closed": it.closed.is_some(),
                        "closed_by_sync": it.closed_by_sync,
                        "closed_by_merge": it.closed == Some(kbl_core::work_fold::Closure::Merged),
                        "left_scope_by_sync": it.left_scope_by_sync,
                        "reopened_by": it.reopened_by,
                        "has_children": !it.children.is_empty(),
                        "held": it.hold.is_some(),
                        "pr": it.pr,
                        "claimed_at_ms": it.first_claim_ms,
                        "pr_status": it.pr_status,
                        "waiting_runs": core
                            .state
                            .waiting_runs(item)
                            .map(|(item, url)| json!({ "item": item, "url": url }))
                            .collect::<Vec<_>>(),
                        "merge_ready": core.state.merge_ready(item),
                        "release": it.release,
                        "awaits_release": core.state.awaits_release(item),
                        // When the tracker saw the merge, and where it went
                        // since (format 53), for the deploy and revert reads.
                        "merged_at_ms": it.lane_at_merge.as_ref().map(|o| o.at_ms),
                        "deploys": it.deploys,
                        "reverted": it.reverted.is_some(),
                        // The head a lane-based merge would merge now
                        // (format 57), and whether its start is recorded.
                        "auto_merge": core.state.auto_merge_ready(item).map(|(pr, head, started)| {
                            json!({ "pr": pr, "head": head, "started": started })
                        }),
                    }))
                })
                .collect();
            let prerequisite = Key::new("prerequisite").expect("a valid key");
            let unopened: Vec<_> = core
                .state
                .unopened_prerequisites()
                .into_iter()
                .filter_map(|(it, waiter)| {
                    let target = it.target.as_ref()?;
                    if only.is_some_and(|o| o != target.source.as_str())
                        || closed.is_some_and(|c| {
                            c.team_bound() && !c.has_target(&target.source, &target.repo)
                        })
                    {
                        return None;
                    }
                    let at = it.context.get(&prerequisite).copied();
                    Some((
                        it.id.clone(),
                        it.title.clone(),
                        target.clone(),
                        waiter.map(str::to_owned),
                        at,
                    ))
                })
                .collect();
            // Texts the cache let go are read with the lock dropped, then this is redone.
            let mut missing: Vec<u64> = Vec::new();
            let mut whys: HashMap<u64, Option<Content>> = HashMap::new();
            for at in unopened.iter().filter_map(|u| u.4) {
                if let Some(t) = Self::cached_text(&mut core, at) {
                    whys.insert(at, Some(t));
                } else {
                    match fetched.get(&at) {
                        Some(TextRead::Text(t)) => {
                            core.recall.texts.insert(at, t.clone());
                            whys.insert(at, Some(t.clone()));
                        }
                        Some(TextRead::NoText | TextRead::Gone) => {
                            whys.insert(at, None);
                        }
                        None => missing.push(at),
                    }
                }
            }
            if !missing.is_empty() {
                drop(core);
                fetched.extend(self.read_texts(&missing).await?);
                continue;
            }
            let mut prerequisites: Vec<Value> = Vec::new();
            for (id, title, target, waiter, at) in unopened {
                // The `why` of the record that created it, when it is inline text.
                let why = match at.and_then(|a| whys.get(&a).cloned().flatten()) {
                    Some(Content::Text(t)) => Some(t),
                    _ => None,
                };
                prerequisites.push(json!({
                    "item": id,
                    "title": title,
                    "source": target.source,
                    "repo": target.repo,
                    "why": why,
                    "needed_by": waiter,
                }));
            }
            let flakes = flake_list(&core.state);
            return Ok(json!({
                "roots": roots,
                "prerequisites": prerequisites,
                "flakes": flakes,
            }));
        }
    }

    /// A source's ingest lease and the version to write it back at.
    pub(crate) async fn source_lease(
        &self,
        source: &str,
    ) -> Result<Option<(kbl_core::lease::Lease, u64)>, Error> {
        match self.0.broker.source_lease_get(source).await {
            Ok(Some((bytes, version))) => serde_json::from_slice(&bytes)
                .map(|l| Some((l, version)))
                .map_err(|e| Error::Felix(anyhow::anyhow!("a source lease is not JSON: {e}"))),
            Ok(None) => Ok(None),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// Writes a source's lease if nobody wrote it since `version`.
    pub(crate) async fn put_source_lease(
        &self,
        source: &str,
        lease: &kbl_core::lease::Lease,
        version: Option<u64>,
    ) -> Result<bool, Error> {
        let bytes = serde_json::to_vec(lease).map_err(|_| refused("invalid"))?;
        match self.0.broker.source_lease_put(source, bytes, version).await {
            Ok(put) => Ok(put.is_some()),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// A worker group's membership entry and the version to write it back at.
    pub(crate) async fn group_members<T: serde::de::DeserializeOwned>(
        &self,
        group: &Key,
    ) -> Result<Option<(T, u64)>, Error> {
        match self.0.broker.group_members_get(group.as_str()).await {
            Ok(Some((bytes, version))) => serde_json::from_slice(&bytes)
                .map(|m| Some((m, version)))
                .map_err(|e| Error::Felix(anyhow::anyhow!("a group's members are not JSON: {e}"))),
            Ok(None) => Ok(None),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// Writes a group's members if nobody wrote them since `version`.
    pub(crate) async fn put_group_members<T: serde::Serialize>(
        &self,
        group: &Key,
        members: &T,
        version: Option<u64>,
    ) -> Result<bool, Error> {
        let bytes = serde_json::to_vec(members).map_err(|_| refused("invalid"))?;
        match self
            .0
            .broker
            .group_members_put(group.as_str(), bytes, version)
            .await
        {
            Ok(put) => Ok(put.is_some()),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// A connection's sealed secrets and the version to write them back at.
    pub(crate) async fn sealed_secret<T: serde::de::DeserializeOwned>(
        &self,
        connection: &Key,
    ) -> Result<Option<(T, u64)>, Error> {
        match self.0.broker.sealed_secret_get(connection.as_str()).await {
            Ok(Some((bytes, version))) => serde_json::from_slice(&bytes)
                .map(|m| Some((m, version)))
                .map_err(|e| Error::Felix(anyhow::anyhow!("a sealed secret is not JSON: {e}"))),
            Ok(None) => Ok(None),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// Writes a connection's sealed secrets if nobody wrote them since `version`.
    pub(crate) async fn put_sealed_secret<T: serde::Serialize>(
        &self,
        connection: &Key,
        value: &T,
        version: Option<u64>,
    ) -> Result<bool, Error> {
        let bytes = serde_json::to_vec(value).map_err(|_| refused("invalid"))?;
        match self
            .0
            .broker
            .sealed_secret_put(connection.as_str(), bytes, version)
            .await
        {
            Ok(put) => Ok(put.is_some()),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// The team's source checks and the version to write them back at.
    pub(crate) async fn source_checks<T: serde::de::DeserializeOwned>(
        &self,
    ) -> Result<Option<(T, u64)>, Error> {
        match self.0.broker.source_checks_get().await {
            Ok(Some((bytes, version))) => serde_json::from_slice(&bytes)
                .map(|m| Some((m, version)))
                .map_err(|e| Error::Felix(anyhow::anyhow!("the source checks are not JSON: {e}"))),
            Ok(None) => Ok(None),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// Writes the team's source checks if nobody wrote them since `version`.
    pub(crate) async fn put_source_checks<T: serde::Serialize>(
        &self,
        checks: &T,
        version: Option<u64>,
    ) -> Result<bool, Error> {
        let bytes = serde_json::to_vec(checks).map_err(|_| refused("invalid"))?;
        match self.0.broker.source_checks_put(bytes, version).await {
            Ok(put) => Ok(put.is_some()),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// The open features ingest works on: the upstream issue to read, the spec
    /// to copy and what it already read. A worker tied to a source sees that
    /// source's features, and none whose repo is in `closed`. The page is cut
    /// from what the worker asked for (`want`) before it is limited, so
    /// another worker's features never take its places.
    pub(crate) async fn ingest_features(
        &self,
        tied: Option<&str>,
        closed: Option<&Shut>,
        want: &FeatureWant,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let shut = |source: &str, repo: &str| closed.is_some_and(|c| !c.has_target(source, repo));
        let mut ids: Vec<&ItemId> = core.state.features.keys().collect();
        ids.sort();
        // Past the cursor first, then wrapped around to the start.
        let split = want
            .after
            .as_deref()
            .map_or(0, |a| ids.partition_point(|id| id.as_str() <= a));
        ids.rotate_left(split);
        let limit = match want.limit {
            0 => MAX_LISTED_FEATURES,
            n => n.min(MAX_LISTED_FEATURES),
        };
        let mut out = Vec::new();
        for id in ids {
            let f = &core.state.features[id];
            let Some(t) = core.state.items.get(id).and_then(|it| it.target.as_ref()) else {
                continue;
            };
            if f.closed.is_some()
                || tied.is_some_and(|s| s != t.source)
                || want.source.as_deref().is_some_and(|s| s != t.source)
                || want.repos.as_ref().is_some_and(|r| !r.contains(&t.repo))
                || shut(&t.source, &t.repo)
            {
                continue;
            }
            let spec = f
                .spec
                .as_ref()
                .filter(|l| !shut(&t.source, &l.repo))
                .map(|l| json!({ "repo": l.repo, "path": l.path }));
            // Newest first: the commit people are looking at is copied first.
            let mut unfetched: Vec<&str> = Vec::new();
            for c in f.published.iter().rev().filter(|c| c.digest.is_none()) {
                if !unfetched.contains(&c.commit.as_str()) {
                    unfetched.push(&c.commit);
                }
            }
            unfetched.truncate(MAX_UNFETCHED);
            let proposals: Vec<Value> = f
                .proposals
                .iter()
                .filter_map(|q| match &q.source {
                    Some(Source::Upstream {
                        comment, digest, ..
                    }) => Some(json!({
                        "p": q.p,
                        "comment": comment,
                        "digest": digest,
                        "open": q.state == kbl_core::work_fold::ProposalState::Open,
                        "change": q.source_change,
                    })),
                    _ => None,
                })
                .collect();
            // The committed text is what ingest copies, verbatim; nothing else
            // from a ruling is read. Oldest first, a few at a time.
            let writebacks: Vec<Value> = f
                .writebacks
                .iter()
                .filter(|w| w.state == WriteBackState::Queued)
                .filter_map(|w| {
                    let r = f.ruling(w.ruling)?;
                    Some(json!({
                        "ruling": r.n,
                        "title": r.title,
                        "text": r.text,
                        "committer": r.by,
                        "supersedes": r.supersedes,
                    }))
                })
                .take(MAX_LISTED_WRITEBACKS)
                .collect();
            // Logins waiting to prove a challenge, so ingest relays a code only
            // from one of them, and the comments a command already settled.
            let pending: Vec<&str> = (core.state.login_challenges.iter())
                .filter(|c| c.source == t.source)
                .map(|c| c.login.as_str())
                .collect();
            let decided: Vec<&str> = f.decides.iter().map(|d| d.comment.as_str()).collect();
            // Accounts that map to a person, so ingest drops a command from
            // anyone else before it costs a request or a note.
            let mapped: Vec<u64> = (core.state.logins.iter())
                .filter(|m| m.source == t.source)
                .map(|m| m.user_id)
                .collect();
            let prs = core.state.format() >= kbl_core::work::FORMAT_V42;
            let gated = core.state.format() >= kbl_core::work::FORMAT_V43;
            // The files to read at the default branch: where each was last read, so
            // ingest reads again only when the branch has moved.
            let docs: Vec<Value> = f
                .docs
                .docs
                .iter()
                .filter(|(_, d)| !shut(&t.source, &d.repo))
                .map(|(a, d)| {
                    json!({
                        "a": a,
                        "kind": d.kind,
                        "repo": d.repo,
                        "path": d.path,
                        // A read from before format 43 says nothing about proofs, so
                        // after the raise ingest reads the file once more.
                        "read_commit": d.read.as_ref().filter(|r| r.gated || !gated).map(|r| &r.commit),
                        "error_commit": d.read_error.as_ref().filter(|_| d.read_failing()).and_then(|e| e.commit.as_ref()),
                        // The pull request the doc was last saved to, while it may still
                        // change: a merge or a close is final. Only on a log that takes
                        // its reads.
                        "pr": d.pr.as_ref().filter(|p| prs && p.open()).map(|p| json!({ "url": p.pr, "phase": p.phase })),
                    })
                })
                .collect();
            // The repos whose call graph ingest reads, with the links to analyse.
            let code: Vec<_> = core
                .state
                .code_work(id)
                .into_iter()
                .filter(|w| !shut(&t.source, &w.repo))
                .collect();
            out.push(json!({
                "item": id,
                "docs": docs,
                "code": code,
                "source": t.source,
                "repo": t.repo,
                "upstream": f.upstream,
                "writebacks": writebacks,
                "decided": decided,
                "pending_logins": pending,
                "mapped_users": mapped,
                "commands_through": f.commands_through,
                "spec": spec,
                "unfetched": unfetched,
                "proposals": proposals,
            }));
            if out.len() >= limit {
                break;
            }
        }
        Ok(json!({ "features": out }))
    }

    /// Stores a spec copy under its content hash and answers with the hash.
    /// The same bytes twice store once. A hash is only known after the copy is
    /// read, so the gate is that some open feature has a published commit
    /// still waiting for its copy; with none waiting nothing is stored.
    pub(crate) async fn ingest_spec_put(
        &self,
        text: &str,
        closed: Option<&Shut>,
    ) -> Result<Value, Error> {
        if text.len() > kbl_core::work::MAX_SPEC_BYTES {
            return Err(refused("too_big"));
        }
        let digest = kbl_core::artifact::ArtifactId::of(text.as_bytes());
        self.begin().await?;
        let waiting = {
            let core = self.0.core.lock().await;
            core.state.features.iter().any(|(id, f)| {
                f.closed.is_none()
                    && f.published.iter().any(|c| c.digest.is_none())
                    && closed.filter(|c| c.team_bound()).is_none_or(|c| {
                        (core.state.items.get(id).and_then(|i| i.target.as_ref())).is_some_and(
                            |t| {
                                let spec = f.spec.as_ref();
                                c.has_target(&t.source, &t.repo)
                                    && spec.is_none_or(|l| c.has_target(&t.source, &l.repo))
                            },
                        )
                    })
            })
        };
        if !waiting {
            return Err(refused("not_wanted"));
        }
        match self
            .0
            .broker
            .cursor_put(&spec_name(digest.as_str()), text.as_bytes().to_vec(), None)
            .await
        {
            // Absent, or already there: the same bytes either way.
            Ok(_) => Ok(json!({ "digest": digest })),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// Stores a copy of a linked doc's text under its content hash and answers
    /// with the hash, for the editor to start from the published text
    /// (docs/design/spec-editor.md#opening-the-text). The gate is the log: some
    /// open feature has a linked doc whose newest good read names this hash, so
    /// only text ingest read and recorded is stored. The same bytes twice store
    /// once, and a doc that is also a spec shares nothing with the spec copies.
    pub(crate) async fn ingest_doc_put(
        &self,
        text: &str,
        closed: Option<&Shut>,
    ) -> Result<Value, Error> {
        if text.len() > kbl_core::doc_read::MAX_DOC_BYTES {
            return Err(refused("too_big"));
        }
        let digest = kbl_core::artifact::ArtifactId::of(text.as_bytes());
        self.begin().await?;
        let wanted = {
            let core = self.0.core.lock().await;
            core.state.features.iter().any(|(id, f)| {
                let target = core.state.items.get(id).and_then(|i| i.target.as_ref());
                f.closed.is_none()
                    && f.docs.docs.values().any(|d| {
                        d.read.as_ref().is_some_and(|r| r.digest == digest.as_str())
                            && closed.filter(|c| c.team_bound()).is_none_or(|c| {
                                target.is_some_and(|t| {
                                    c.has_target(&t.source, &t.repo)
                                        && c.has_target(&t.source, &d.repo)
                                })
                            })
                    })
            })
        };
        if !wanted {
            return Err(refused("not_wanted"));
        }
        match self
            .0
            .broker
            .cursor_put(&doc_name(digest.as_str()), text.as_bytes().to_vec(), None)
            .await
        {
            Ok(_) => Ok(json!({ "digest": digest })),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    pub(crate) async fn ingest_state(&self, source: &str) -> Result<Value, Error> {
        let name = state_name(source)?;
        match self.0.broker.cursor_get(&name).await {
            Ok(Some((bytes, version))) => {
                let state: Value = serde_json::from_slice(&bytes)
                    .map_err(|e| Error::Felix(anyhow::anyhow!("saved state is not JSON: {e}")))?;
                Ok(json!({ "state": state, "version": version }))
            }
            Ok(None) => Ok(json!({ "state": null, "version": null })),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// Removes the blob an older ingest kept under `name`, once it is split
    /// into per-source entries.
    pub(crate) async fn ingest_delete_old(&self, name: &str, version: u64) -> Result<Value, Error> {
        let name = Key::new(name).map_err(|_| refused("invalid"))?;
        match self.0.broker.cursor_delete(name.as_str(), version).await {
            Ok(true) => Ok(json!({})),
            Ok(false) => Err(refused("stale_state")),
            Err(e) => Err(Error::Felix(e)),
        }
    }

    /// Writes how a source's last poll went to `ingest/status/{source}`, with
    /// the size of its state and whether that is past three quarters of the cap.
    pub(crate) async fn ingest_status(
        &self,
        source: &str,
        ok: bool,
        items: u64,
        worker: &Key,
        at_ms: u64,
    ) -> Result<Value, Error> {
        if !is_source_id(source) {
            return Err(refused("invalid"));
        }
        let state = self
            .0
            .broker
            .cursor_get(&state_name(source)?)
            .await
            .map_err(Error::Felix)?;
        let bytes = state.map_or(0, |(b, _)| b.len());
        let near_cap = bytes >= MAX_STATE_BYTES / 4 * 3;
        let status = json!({
            "ok": ok,
            "items": items,
            "state_bytes": bytes,
            "near_cap": near_cap,
            "worker": worker,
            "at_ms": at_ms,
        });
        let name = format!("ingest/status/{source}");
        let version = self
            .0
            .broker
            .cursor_get(&name)
            .await
            .map_err(Error::Felix)?
            .map(|(_, v)| v);
        // Only the lease holder writes it, so a lost race is its own retry.
        self.0
            .broker
            .cursor_put(&name, status.to_string().into_bytes(), version)
            .await
            .map_err(Error::Felix)?;
        Ok(json!({ "near_cap": near_cap }))
    }

    /// Whether `name`'s old blob is still there to be split.
    pub(crate) async fn ingest_has_old(&self, name: &str) -> Result<bool, Error> {
        let name = Key::new(name).map_err(|_| refused("invalid"))?;
        let got = self.0.broker.cursor_get(name.as_str()).await;
        Ok(got.map_err(Error::Felix)?.is_some())
    }

    /// The `vendor:repo` sources `record` is about: those of the items it
    /// names, and the repos their issues were imported from.
    pub(crate) async fn ingest_record_sources(
        &self,
        record: &WorkRecord,
    ) -> Result<Vec<String>, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let mut ids = source_ids(&core.state, record);
        let roots: BTreeSet<&ItemId> = targets(record)
            .into_iter()
            .filter_map(|item| core.state.items.get(item).map(|it| &it.root))
            .collect();
        ids.extend(core.state.upstream_repos(&roots));
        Ok(ids)
    }

    /// Saves ingest's state if nobody saved since `version`.
    pub(crate) async fn ingest_save(
        &self,
        source: &str,
        state: &Value,
        version: Option<u64>,
    ) -> Result<Value, Error> {
        let name = state_name(source)?;
        let bytes = serde_json::to_vec(state).map_err(|_| refused("invalid"))?;
        if bytes.len() > MAX_STATE_BYTES {
            return Err(refused("too_big"));
        }
        match self.0.broker.cursor_put(&name, bytes, version).await {
            Ok(Some(version)) => Ok(json!({ "version": version })),
            Ok(None) => Err(refused("stale_state")),
            Err(e) => Err(Error::Felix(e)),
        }
    }
}

/// Whether the item's reported request has a merged status. Ingest may close
/// as merged, or record a release, on no other evidence.
fn merged_request_reported(state: &State, item: &ItemId) -> bool {
    state.items.get(item).is_some_and(|it| {
        it.pr_status
            .as_ref()
            .is_some_and(|s| s.phase == PrPhase::Merged && it.pr.as_deref() == Some(s.pr.as_str()))
    })
}

/// The cache name of a stored spec copy. A state name is a key, which has no
/// `:`, so the two never meet.
pub(super) fn spec_name(digest: &str) -> String {
    format!("spec:{digest}")
}

/// The cache name of a stored doc copy, beside the spec copies.
pub(super) fn doc_name(digest: &str) -> String {
    format!("doc:{digest}")
}

/// Whether `source` reads as `vendor:repo`.
pub(crate) fn is_source_id(source: &str) -> bool {
    source.split_once(':').is_some_and(|(vendor, repo)| {
        Key::new(vendor).is_ok()
            && !repo.is_empty()
            && source.len() <= 300
            && !repo.chars().any(|c| c.is_control() || c.is_whitespace())
    })
}

/// The cursor name of a source's state: `ingest/state/{source}` for a source
/// id, and the adapter's name for the blob older builds kept.
fn state_name(source: &str) -> Result<String, Error> {
    if is_source_id(source) {
        return Ok(format!("ingest/state/{source}"));
    }
    Key::new(source)
        .map(|k| k.as_str().to_owned())
        .map_err(|_| refused("invalid"))
}
