//! Which ready item `work_next` hands out when a caller filters or several
//! roots have work in the same tier, and the read-only peek at that order.
//!
//! A claim chosen here is a direct claim, like an assigned item's: it is made
//! from the state and touches no ready record, so a record for an item the
//! caller filtered out is never polled, acked or nacked. The record of the item
//! that was claimed stays in its lane and is acked as stale when polled.
//! See docs/work-tracker.md.

use std::collections::BTreeMap;

use kbl_core::work::{Assignee, FORMAT_V33, ProcedureRef, Target, WorkKind};
use kbl_core::work_fold::{Item, Project, Stage};
use serde::Deserialize;
use serde_json::{Value, json};

use super::*;

/// Most items one peek returns.
pub(crate) const MAX_PEEK: usize = 50;

/// What a caller narrows `work_next` to. Every field left empty matches all.
#[derive(Debug, Default, Clone)]
pub(crate) struct Filter {
    pub(crate) kinds: Vec<WorkKind>,
    /// Priority tiers, 0 is the highest.
    pub(crate) tiers: Vec<u8>,
    /// The repo the work lands in, as `owner/name`, without regard to case.
    pub(crate) repo: Option<String>,
    pub(crate) exclude_roots: Vec<ItemId>,
    /// Upstream facts and triage's class, read from the item's root.
    pub(crate) facets: Facets,
    /// What the caller can do now. Work whose needs are not all in it is never
    /// handed out; with none declared, only work that needs nothing is.
    pub(crate) capabilities: Vec<String>,
    /// A supervised worker's fit row, so the worker is handed only what its
    /// row picked it for.
    pub(crate) fit: Option<FitHold>,
    /// The project a bound worker may take work in, set by the tracker from the
    /// worker's `worker_started` and never from the call ([`bind_to`]).
    pub(crate) project: Option<Target>,
    /// The work procedure the caller's client attaches to each kind it claims,
    /// so a claim records the one it was made under. Not a narrowing.
    pub(crate) procedures: BTreeMap<WorkKind, ProcedureRef>,
}

/// Most kinds a caller names procedures for.
const MAX_PROCEDURES: usize = 16;

/// `filter` held to the project a worker was bound to when it started. An omitted
/// `repo` means the project's, never every repo; a `repo` that names another
/// project is refused, so a bound worker cannot widen or move its own scope.
pub(crate) fn bind_to(filter: &Filter, project: Option<&Target>) -> Result<Filter, Error> {
    let Some(p) = project else {
        return Ok(filter.clone());
    };
    if let Some(want) = &filter.repo
        && !want.eq_ignore_ascii_case(&p.repo)
    {
        return Err(Error::Refused {
            why: format!(
                "outside_project: this worker takes work in {}:{} only",
                p.source, p.repo
            ),
        });
    }
    let mut bound = filter.clone();
    bound.project = Some(p.clone());
    Ok(bound)
}

impl<B: Broker> Tracker<B> {
    /// The project `agent` was bound to at start, if it is a bound worker.
    pub(super) async fn project_of_worker(&self, agent: &AgentName) -> Option<Target> {
        let core = self.0.core.lock().await;
        core.state
            .workers
            .get(&agent_key(agent))
            .and_then(|w| w.project.clone())
    }

    /// `filter` held to `agent`'s project ([`bind_to`]).
    pub(super) async fn bind(&self, agent: &AgentName, filter: &Filter) -> Result<Filter, Error> {
        bind_to(filter, self.project_of_worker(agent).await.as_ref())
    }
}

/// A fit row's match on an item: every field listed must match, a list
/// matches any of its values. Text compares without regard to case.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RowMatch {
    pub(crate) tiers: Option<Vec<u8>>,
    pub(crate) kinds: Option<Vec<String>>,
    pub(crate) types: Option<Vec<String>>,
    pub(crate) areas: Option<Vec<String>>,
    pub(crate) sizes: Option<Vec<String>>,
    /// Matches an item that needs any of these.
    pub(crate) needs: Option<Vec<String>>,
    /// The claim's try number: 1 for the first, 2 after a failed one.
    pub(crate) attempts: Option<Vec<u32>>,
}

/// The items one worker may take: those its own row matches (all, for the
/// default profile) and no earlier row does, as the supervisor's first-match
/// fit would route them.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FitHold {
    pub(crate) row: Option<RowMatch>,
    #[serde(default)]
    pub(crate) not: Vec<RowMatch>,
}

impl RowMatch {
    fn matches(&self, core: &Core, it: &Item) -> bool {
        let root = core.state.items.get(&it.root);
        fn class(t: Option<&kbl_core::work_fold::Tag>) -> Option<&str> {
            t.map(|t| t.value.as_str())
        }
        let one = |want: &Option<Vec<String>>, got: Option<&str>| {
            want.as_ref()
                .is_none_or(|w| got.is_some_and(|g| w.iter().any(|v| v.eq_ignore_ascii_case(g))))
        };
        let kind = serde_json::to_value(it.work).ok();
        let tier = it.tier.unwrap_or(DEFAULT_TIER).min(TIERS - 1);
        self.tiers.as_ref().is_none_or(|t| t.contains(&tier))
            && one(&self.kinds, kind.as_ref().and_then(Value::as_str))
            && one(
                &self.types,
                class(root.and_then(|r| r.class.item_type.as_ref())),
            )
            && one(&self.areas, class(root.and_then(|r| r.class.area.as_ref())))
            && one(&self.sizes, class(root.and_then(|r| r.class.size.as_ref())))
            && self.needs.as_ref().is_none_or(|w| {
                let have = core.state.needs_of(&it.id);
                w.iter()
                    .any(|v| have.iter().any(|n| n.eq_ignore_ascii_case(v)))
            })
            && self
                .attempts
                .as_ref()
                .is_none_or(|a| a.contains(&it.next_try()))
    }
}

impl FitHold {
    fn allows(&self, core: &Core, it: &Item) -> bool {
        self.row.as_ref().is_none_or(|r| r.matches(core, it))
            && !self.not.iter().any(|r| r.matches(core, it))
    }
}

/// The narrowing on a root's upstream milestone and labels and its
/// classification. Text matches without regard to case; `labels` matches a
/// root that has any one of them.
#[derive(Debug, Default, Clone, Deserialize)]
pub(crate) struct Facets {
    #[serde(default)]
    pub(crate) milestone: Option<String>,
    #[serde(default)]
    pub(crate) labels: Vec<String>,
    #[serde(default)]
    pub(crate) item_type: Option<String>,
    #[serde(default)]
    pub(crate) area: Option<String>,
    #[serde(default)]
    pub(crate) size: Option<String>,
}

impl Facets {
    fn is_empty(&self) -> bool {
        self.milestone.is_none()
            && self.labels.is_empty()
            && self.item_type.is_none()
            && self.area.is_none()
            && self.size.is_none()
    }

    fn matches(&self, root: &Item) -> bool {
        let same = |want: &Option<String>, have: Option<&str>| {
            want.as_ref()
                .is_none_or(|w| have.is_some_and(|h| h.eq_ignore_ascii_case(w)))
        };
        fn tag(t: &Option<kbl_core::work_fold::Tag>) -> Option<&str> {
            t.as_ref().map(|t| t.value.as_str())
        }
        same(&self.milestone, root.milestone.as_deref())
            && (self.labels.is_empty()
                || root
                    .labels
                    .iter()
                    .any(|l| self.labels.iter().any(|w| l.eq_ignore_ascii_case(w))))
            && same(&self.item_type, tag(&root.class.item_type))
            && same(&self.area, tag(&root.class.area))
            && same(&self.size, tag(&root.class.size))
    }
}

/// Most labels a caller may filter on.
const MAX_FILTER_LABELS: usize = 32;

impl Filter {
    /// Sets what the caller can do. Values are matched without regard to case.
    pub(crate) fn with_capabilities(mut self, capabilities: Vec<String>) -> Result<Self, Error> {
        if capabilities.len() > MAX_FILTER_LABELS {
            return Err(Error::Invalid(format!(
                "declare at most {MAX_FILTER_LABELS} capabilities"
            )));
        }
        if let Some(c) = capabilities
            .iter()
            .find(|c| !kbl_core::work::plain_class_value(c))
        {
            return Err(Error::Invalid(format!(
                "capability {c:?} is not a plain word: letters, digits, `-`, `_`, `.` or `/`"
            )));
        }
        self.capabilities = capabilities;
        Ok(self)
    }

    /// Whether a Ready item exists that this caller may not take for want of a
    /// capability. Such a caller claims from the state, so the lane's records
    /// are never polled and none is spent on the item it passes over.
    pub(super) fn skips_for_needs(&self, core: &Core) -> bool {
        core.state.items.keys().any(|id| {
            core.state.stage(id) == Some(Stage::Ready)
                && !core.state.can_take(id, &self.capabilities)
        })
    }

    /// Adds the facet narrowing. The values are free text, so only their count is checked.
    pub(crate) fn with_facets(mut self, facets: Facets) -> Result<Self, Error> {
        if facets.labels.len() > MAX_FILTER_LABELS {
            return Err(Error::Invalid(format!(
                "filter on at most {MAX_FILTER_LABELS} labels"
            )));
        }
        self.facets = facets;
        Ok(self)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.kinds.is_empty()
            && self.tiers.is_empty()
            && self.repo.is_none()
            && self.exclude_roots.is_empty()
            && self.facets.is_empty()
            && self.fit.is_none()
            && self.project.is_none()
    }

    /// Sets the procedures the caller's client attaches, by kind. A kind that
    /// is not one, or a name or revision out of shape, is refused.
    pub(crate) fn with_procedures(
        mut self,
        procedures: &BTreeMap<String, ProcedureRef>,
    ) -> Result<Self, Error> {
        if procedures.len() > MAX_PROCEDURES {
            return Err(Error::Invalid(format!(
                "name procedures for at most {MAX_PROCEDURES} kinds"
            )));
        }
        let mut parsed = BTreeMap::new();
        for (k, p) in procedures {
            let kind: WorkKind = serde_json::from_value(json!(k))
                .map_err(|_| Error::Invalid(format!("procedure for {k:?}: not a kind of work")))?;
            if !p.is_valid() {
                return Err(Error::Invalid(format!(
                    "procedure for {k}: a name of a-z, 0-9 and - and a hex revision, each at most 64 bytes"
                )));
            }
            parsed.insert(kind, p.clone());
        }
        self.procedures = parsed;
        Ok(self)
    }

    /// The procedure a claim of `item` records: the caller's for the item's
    /// kind, on a log that can hold it.
    pub(super) fn procedure_for(&self, core: &Core, item: &ItemId) -> Option<ProcedureRef> {
        if core.state.format() < FORMAT_V33 {
            return None;
        }
        let kind = core.state.items.get(item)?.work;
        self.procedures.get(&kind).cloned()
    }

    /// Holds the caller to a fit row, as a supervised worker is.
    pub(crate) fn with_fit(mut self, fit: Option<FitHold>) -> Self {
        self.fit = fit;
        self
    }

    /// Reads the wire form, naming the first value that means nothing.
    pub(crate) fn parse(
        kinds: &[String],
        tiers: &[u8],
        repo: Option<&str>,
        exclude_roots: &[ItemId],
    ) -> Result<Self, Error> {
        let mut parsed = Vec::new();
        for k in kinds {
            let kind: WorkKind = serde_json::from_value(json!(k)).map_err(|_| {
                Error::Invalid(format!(
                    "{k:?} is not a kind of work; use triage, augment, fix, split, question, test, resume or review"
                ))
            })?;
            parsed.push(kind);
        }
        if let Some(t) = tiers.iter().find(|t| **t >= TIERS) {
            return Err(Error::Invalid(format!(
                "tier {t} does not exist; tiers run from 0 to {}",
                TIERS - 1
            )));
        }
        if exclude_roots.len() > MAX_EXCLUDED {
            return Err(Error::Invalid(format!(
                "exclude at most {MAX_EXCLUDED} roots"
            )));
        }
        Ok(Self {
            kinds: parsed,
            tiers: tiers.to_vec(),
            repo: repo.map(str::to_owned),
            exclude_roots: exclude_roots.to_vec(),
            facets: Facets::default(),
            capabilities: Vec::new(),
            fit: None,
            project: None,
            procedures: BTreeMap::new(),
        })
    }

    pub(super) fn matches(&self, core: &Core, it: &Item) -> bool {
        self.first_miss(core, it).is_none()
    }

    /// The first of the filter's constraints `it` does not meet, in the order a
    /// person reads them: the worker's project, then the repo, kinds, tiers,
    /// capabilities, fit, facets and excluded roots. None when it meets them all.
    /// The one test claims run, so an explanation is never a second scheduler.
    pub(super) fn first_miss(&self, core: &Core, it: &Item) -> Option<&'static str> {
        if !self.project.as_ref().is_none_or(|p| {
            core.state
                .project_of(&it.id)
                .is_some_and(|q| q == Project::of(p))
        }) {
            return Some("project");
        }
        if !self.repo.as_ref().is_none_or(|want| {
            core.state
                .repo_of(&it.id)
                .is_some_and(|t| t.repo.eq_ignore_ascii_case(want))
        }) {
            return Some("repo");
        }
        if !(self.kinds.is_empty() || self.kinds.contains(&it.work)) {
            return Some("kinds");
        }
        if !(self.tiers.is_empty()
            || self
                .tiers
                .contains(&it.tier.unwrap_or(DEFAULT_TIER).min(TIERS - 1)))
        {
            return Some("tiers");
        }
        if !core.state.can_take(&it.id, &self.capabilities) {
            return Some("capabilities");
        }
        if !self.fit.as_ref().is_none_or(|f| f.allows(core, it)) {
            return Some("fit");
        }
        if !(self.facets.is_empty()
            || core
                .state
                .items
                .get(&it.root)
                .is_some_and(|r| self.facets.matches(r)))
        {
            return Some("facets");
        }
        if self.exclude_roots.contains(&it.root) {
            return Some("excluded");
        }
        None
    }
}

/// Most roots a caller may exclude in one call.
const MAX_EXCLUDED: usize = 64;

/// A ready item this agent could claim, with what orders it.
#[derive(Clone)]
pub(super) struct Candidate {
    pub(super) item: ItemId,
    pub(super) root: ItemId,
    pub(super) lane: u8,
    /// Work an answer started: it waits behind other roots' ready work.
    follow_up: bool,
    ready_for: Duration,
}

/// Whether a person's answer made this item ready: a resume item, or an item
/// whose asker let go and that carries the question and its answer.
fn is_follow_up(it: &Item) -> bool {
    let has = |name: &str| Key::new(name).is_ok_and(|k| it.context.contains_key(&k));
    it.work == WorkKind::Resume || (has("question") && has("answer"))
}

impl<B: Broker> Tracker<B> {
    /// The ready items `agent` may claim from the lanes, matching `filter`, in no
    /// order. An item the agent may not take without the filter is not here:
    /// its assignee's, its own review, one the fold refused at this log position.
    pub(super) fn candidates(
        &self,
        core: &Core,
        agent: &AgentName,
        review: &[u8],
        filter: &Filter,
    ) -> Vec<Candidate> {
        let key = agent_key(agent);
        let now = Instant::now();
        let at_ms = now_ms();
        core.state
            .items
            .iter()
            .filter(|(id, _)| core.state.stage(id) == Some(Stage::Ready))
            .filter(|(id, _)| !core.state.blocked_at(id, at_ms))
            .filter(|(id, _)| core.refused.get(*id) != Some(&core.state.at))
            .filter(|(_, it)| !matches!(it.assignee, Some(Assignee::Agent(_))))
            .filter(|(id, _)| !self.review_full(&core.state, id))
            .filter(|(id, _)| core.state.line_holds(id).is_none())
            .filter_map(|(id, it)| {
                let lane = self.0.settings.lane(it)?;
                if lane >= TIERS && !review.contains(&lane) {
                    return None;
                }
                if lane >= TIERS && core.state.worked_on(&it.root, &key) {
                    return None;
                }
                // Each contender is its own try: one agent works one of them.
                if core.state.contender_kept_from(id, &key) {
                    return None;
                }
                filter.matches(core, it).then(|| Candidate {
                    item: id.clone(),
                    root: it.root.clone(),
                    lane,
                    follow_up: is_follow_up(it),
                    ready_for: core
                        .published
                        .get(id)
                        .map_or(Duration::ZERO, |(at, _)| now.duration_since(*at)),
                })
            })
            .collect()
    }

    /// `pool` in the order they are handed out: by lane, then round-robin across
    /// roots, the root served longest ago first, oldest ready item first within a
    /// root. Follow-ups of an answer go after other roots' ordinary work in the
    /// lane until they have been ready for one visibility period.
    pub(super) fn ordered(&self, core: &Core, mut pool: Vec<Candidate>) -> Vec<Candidate> {
        let patience = self.0.settings.visibility;
        let mut served = core.served.clone();
        let mut next = core.served_count;
        let mut out = Vec::with_capacity(pool.len());
        while !pool.is_empty() {
            let lane = pool.iter().map(|c| c.lane).min().unwrap_or(0);
            let behind = |c: &Candidate| {
                c.follow_up
                    && c.ready_for < patience
                    && pool
                        .iter()
                        .any(|o| o.lane == lane && !o.follow_up && o.root != c.root)
            };
            let Some(i) = pool
                .iter()
                .enumerate()
                .filter(|(_, c)| c.lane == lane)
                .min_by(|(_, a), (_, b)| {
                    let rank = |c: &Candidate| {
                        (
                            behind(c),
                            served.get(&c.root).copied().unwrap_or(0),
                            std::cmp::Reverse(c.ready_for),
                        )
                    };
                    rank(a).cmp(&rank(b)).then_with(|| a.item.cmp(&b.item))
                })
                .map(|(i, _)| i)
            else {
                break;
            };
            let c = pool.swap_remove(i);
            next += 1;
            served.insert(c.root.clone(), next);
            out.push(c);
        }
        out
    }

    /// Whether the lane's ready items for this agent come from more than one root,
    /// the case where the order of the lane's records is not the fair one.
    pub(super) fn several_roots(pool: &[Candidate], lane: u8) -> bool {
        let mut roots = pool.iter().filter(|c| c.lane == lane).map(|c| &c.root);
        roots.next().is_some_and(|first| roots.any(|r| r != first))
    }

    /// Notes that `item`'s root was just served, for the round-robin.
    pub(super) fn served(core: &mut Core, item: &ItemId) {
        let Some(root) = core.state.items.get(item).map(|i| i.root.clone()) else {
            return;
        };
        core.served_count += 1;
        let at = core.served_count;
        if core.served.len() > 4096 {
            let state = &core.state;
            core.served.retain(|r, _| state.items.contains_key(r));
        }
        core.served.insert(root, at);
    }

    /// The next `limit` items `agent` would be handed, in order, and nothing
    /// claimed. Items assigned to this agent come first, as in a claim.
    pub(crate) async fn peek(
        &self,
        agent: &AgentName,
        limit: usize,
        reviews: &[String],
        filter: &Filter,
    ) -> Result<Value, Error> {
        let lanes = self.review_lanes(reviews)?;
        self.begin().await?;
        let filter = &self.bind(agent, filter).await?;
        // Paused, nothing would be handed out, so nothing is listed.
        if let Some(why) = self.claims_paused() {
            return Ok(json!({ "next": [], "paused": why }));
        }
        self.sync_ready().await;
        let core = self.0.core.lock().await;
        if core.revoked.contains(agent) {
            return Err(Error::Refused {
                why: "agent_revoked".into(),
            });
        }
        let key = agent_key(agent);
        let mut mine: Vec<(u8, &ItemId)> = core
            .state
            .items
            .iter()
            .filter(|(_, it)| it.assignee == Some(Assignee::Agent(key.clone())))
            .filter(|(id, _)| core.state.stage(id) == Some(Stage::Ready))
            .filter(|(id, _)| !core.state.blocked_at(id, now_ms()))
            .filter(|(id, _)| core.refused.get(*id) != Some(&core.state.at))
            .filter(|(id, _)| !self.review_full(&core.state, id))
            .filter(|(id, _)| core.state.line_holds(id).is_none())
            .filter(|(_, it)| filter.matches(&core, it))
            .map(|(id, it)| (self.0.settings.lane(it).unwrap_or(DEFAULT_TIER), id))
            .collect();
        mine.sort();
        let limit = limit.clamp(1, MAX_PEEK);
        let pool = self.candidates(&core, agent, &lanes, filter);
        let list: Vec<Value> = mine
            .into_iter()
            .map(|(_, id)| (id.clone(), true))
            .chain(
                self.ordered(&core, pool)
                    .into_iter()
                    .map(|c| (c.item, false)),
            )
            .take(limit)
            .enumerate()
            .filter_map(|(n, (id, assigned))| {
                let it = core.state.items.get(&id)?;
                let root = core.state.items.get(&it.root);
                Some(json!({
                    "position": n + 1,
                    "item": id,
                    "title": it.title,
                    "work": it.work,
                    "tier": it.tier.unwrap_or(DEFAULT_TIER).min(TIERS - 1),
                    "root": it.root,
                    "repo": core.state.repo_of(&id).map(|t| &t.repo),
                    "assigned_to_you": assigned,
                    "milestone": root.and_then(|r| r.milestone.as_ref()),
                    "labels": root.map(|r| &r.labels),
                    "type": root.and_then(|r| r.class.item_type.as_ref()).map(|t| &t.value),
                    "area": root.and_then(|r| r.class.area.as_ref()).map(|t| &t.value),
                    "size": root.and_then(|r| r.class.size.as_ref()).map(|t| &t.value),
                    "needs": core.state.needs_of(&id),
                    "attempt": it.next_try(),
                }))
            })
            .collect();
        Ok(json!({
            "next": list,
            "note": "Nothing is claimed. work_next may hand out a different item if the work changes first.",
        }))
    }
}
