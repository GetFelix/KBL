//! A person's writes to a feature space and the read of its page
//! (docs/design/feature-spaces.md#routes). Each write is built under the core
//! lock, so the thread entry, proposal and ruling numbers it carries are the
//! fold's next ones, and who may act is checked against the feature as folded.

use kbl_core::artifact::ArtifactId;
use kbl_core::org::Role;
use kbl_core::redact::redact_record;
use kbl_core::work::{
    DEFAULT_FEATURE_DEPTH, DEFAULT_FEATURE_ITEMS, DocKind, DocRole, LinkProposal,
    MAX_FEATURE_DEPTH, MAX_FEATURE_ITEMS, RelKind, Source, Target, ThreadKind,
};
use kbl_core::work_fold::{Budget, Feature, ProposalState, PublishSplit, State, decide_digest};

use super::*;

/// A feature a person creates.
pub(crate) struct NewFeature {
    pub(crate) title: String,
    pub(crate) source: String,
    pub(crate) repo: String,
    pub(crate) owner: Key,
    pub(crate) upstream: Option<String>,
    pub(crate) items: Option<u32>,
    pub(crate) max_depth: Option<u8>,
}

/// What an agent under a feature reads: the feature, its spec, the set's
/// version and every current ruling with its text. None for an item under no
/// feature. The set is capped at 40 rulings of 2 KiB, so this stays small.
pub(crate) fn feature_block(state: &State, item: &ItemId) -> Option<Value> {
    let root = state.feature_of(item).filter(|r| *r != item)?;
    let f = state.features.get(root)?;
    let spec = f.spec.as_ref().map(|s| {
        json!({
            "repo": s.repo,
            "path": s.path,
            "commit": f.published.last().map(|c| &c.commit),
        })
    });
    let rulings: Vec<Value> = (f.current())
        .map(|r| json!({ "n": r.n, "title": r.title, "text": r.text }))
        .collect();
    Some(json!({
        "id": root,
        "spec": spec,
        "version": f.version,
        "rulings": rulings,
    }))
}

/// What a person asks of a feature that exists.
pub(crate) enum FeatureAct {
    Owner {
        owner: Key,
    },
    LinkSpec {
        repo: String,
        path: String,
    },
    Publish {
        commit: String,
        covers: Vec<u32>,
        resplit: bool,
    },
    /// Approves the plan a gated `split` posted: its items start (format 44).
    ApprovePlan {
        split: ItemId,
    },
    Thread {
        kind: ThreadKind,
        text: String,
        reply_to: Option<u32>,
    },
    Resolve {
        entry: u32,
    },
    Commit {
        title: String,
        text: String,
        expected_version: u64,
        supersedes: Option<u32>,
        from_proposal: Option<u32>,
        affects: Vec<ItemId>,
        /// Links between components the ruling decides.
        edges: Vec<kbl_core::architecture::Edge>,
    },
    /// Marks built items stale by hand; each gets a `rework` item.
    Stale {
        items: Vec<ItemId>,
        why: String,
    },
    /// Raises the feature's work budget, within the ceiling.
    Budget {
        items: Option<u32>,
        max_depth: Option<u8>,
    },
    Propose {
        title: String,
        text: String,
        /// The heading slug of the spec section the proposal is about.
        section: Option<String>,
        edges: Vec<kbl_core::architecture::Edge>,
    },
    Accept {
        proposal: u32,
        expected_version: u64,
        text: Option<String>,
        affects: Vec<ItemId>,
        /// Links to commit instead of the proposal's.
        edges: Option<Vec<kbl_core::architecture::Edge>>,
    },
    Reject {
        proposal: u32,
        reason: String,
    },
    Close {
        reason: String,
    },
    /// Puts a failed write-back comment back in ingest's queue.
    RetryWriteback {
        ruling: u32,
    },
    Reopen {
        reason: String,
    },
    /// Links a repo file to the feature as a doc.
    DocLink {
        kind: DocKind,
        repo: String,
        path: String,
        title: String,
    },
    DocUnlink {
        doc: u32,
    },
    DocRel {
        from: u32,
        to: u32,
        rel: RelKind,
    },
    DocRelRemove {
        rel: u32,
    },
    /// Says an item under the feature changes or reads a doc.
    ItemDoc {
        item: ItemId,
        doc: u32,
        role: DocRole,
        section: Option<String>,
    },
    ItemDocRemove {
        item: ItemId,
        doc: u32,
    },
    /// Says an item under the feature changes or reads a code symbol.
    ItemCode {
        item: ItemId,
        repo: String,
        symbol: String,
    },
    ItemCodeRemove {
        item: ItemId,
        repo: String,
        symbol: String,
    },
    /// A hard edge, a dismissal of a derived one, or their undoing: "`item` waits for `on`".
    Edge {
        item: ItemId,
        on: ItemId,
        how: EdgeAct,
    },
    AnalysisRequest,
    /// Accepts an analysis link proposal: the fold checks it again and adds it.
    AnalysisAccept {
        q: u32,
    },
    AnalysisReject {
        q: u32,
        reason: String,
    },
    /// Sets the feature's holdout acceptance scenarios; an empty list clears them.
    Scenarios {
        scenarios: Vec<kbl_core::work::Holdout>,
    },
}

/// What a person does to the edge between two items.
pub(crate) enum EdgeAct {
    Add { why: String },
    Remove,
    Dismiss,
    Restore,
}

impl FeatureAct {
    /// The act's name as a metric label: a fixed word per variant.
    fn name(&self) -> &'static str {
        match self {
            Self::Owner { .. } => "owner",
            Self::LinkSpec { .. } => "link_spec",
            Self::Publish { .. } => "publish",
            Self::ApprovePlan { .. } => "approve_plan",
            Self::Thread { .. } => "thread",
            Self::Resolve { .. } => "resolve",
            Self::Commit {
                supersedes: None, ..
            } => "commit",
            Self::Commit { .. } => "supersede",
            Self::Stale { .. } => "stale",
            Self::Budget { .. } => "budget",
            Self::Propose { .. } => "propose",
            Self::Accept { .. } => "accept",
            Self::Reject { .. } => "reject",
            Self::Close { .. } => "close",
            Self::RetryWriteback { .. } => "retry_writeback",
            Self::Reopen { .. } => "reopen",
            Self::DocLink { .. } => "doc_link",
            Self::DocUnlink { .. } => "doc_unlink",
            Self::DocRel { .. } => "doc_rel",
            Self::DocRelRemove { .. } => "doc_rel_remove",
            Self::ItemDoc { .. } => "item_doc",
            Self::ItemDocRemove { .. } => "item_doc_remove",
            Self::ItemCode { .. } => "item_code",
            Self::ItemCodeRemove { .. } => "item_code_remove",
            Self::Edge { how, .. } => match how {
                EdgeAct::Add { .. } => "edge_add",
                EdgeAct::Remove => "edge_remove",
                EdgeAct::Dismiss => "edge_dismiss",
                EdgeAct::Restore => "edge_restore",
            },
            Self::AnalysisRequest => "analysis_request",
            Self::AnalysisAccept { .. } => "analysis_accept",
            Self::AnalysisReject { .. } => "analysis_reject",
            Self::Scenarios { .. } => "scenarios",
        }
    }
}

/// Counts one feature write by act and result. The labels are fixed words,
/// never a feature, ruling or person.
fn count_act(team: &str, act: &'static str, result: &Result<Value, Error>) {
    let outcome = match result {
        Ok(_) => "ok",
        Err(Error::Refused { .. }) => "refused",
        Err(Error::Forbidden { .. }) => "forbidden",
        Err(Error::Invalid(_)) => "invalid",
        Err(_) => "error",
    };
    metrics::counter!(
        "kbl_tracker_feature_acts_total",
        "team" => team.to_string(),
        "act" => act,
        "outcome" => outcome
    )
    .increment(1);
}

/// An accept whose reply was lost. Its `proposal_accepted` may be on the log
/// without the ruling after it, which would hold the feature's next ruling
/// number for good. The tracker writes the ruling once it sees that record at
/// `at`, the offset the accept was conditional on, and forgets the entry once
/// the log shows anything else there.
#[derive(Clone)]
pub(super) struct Unfinished {
    feature: ItemId,
    proposal: u32,
    at: u64,
    /// The `proposal_accepted` as it was sent.
    accepted: Vec<u8>,
    ruling: WorkLogged,
    /// The note a `/decide` command leaves, written after the ruling as a
    /// write of its own. It is best effort: a refusal of the note cannot
    /// undo or hold back the ruling.
    then: Option<WorkLogged>,
}

/// What became of a parked accept.
enum Settled {
    /// The ruling landed, or the entry no longer applies.
    Gone,
    /// Not known yet: the log was not readable, or the write may still land.
    Kept,
}

/// Whether `person` may commit, supersede, accept or reject a ruling, link the
/// spec and resolve the thread on `feature`. The feature's owner, a team or
/// org admin, and a decider whose grant covers the feature's repo may.
/// `decider` is the repos of the person's grant: empty is every repo of the
/// team, and `None` is no grant. The member role alone adds nothing here.
pub(crate) fn may_decide(
    role: Role,
    person: &Key,
    feature: &Feature,
    target: Option<&Target>,
    decider: Option<&[String]>,
) -> bool {
    if role >= Role::Admin || feature.owner == *person {
        return true;
    }
    // Matched as a pair: "github:Org" with repo "x" is not "github" with "Org:x".
    let covers = |repos: &[String]| {
        repos.is_empty()
            || target.is_some_and(|t| {
                repos.iter().any(|r| {
                    r.split_once(':')
                        .is_some_and(|(s, repo)| s == t.source && repo == t.repo)
                })
            })
    };
    decider.is_some_and(covers)
}

/// Refuses `act` unless `role` (and ownership, for a close) allows it.
fn allowed(
    act: &FeatureAct,
    role: Role,
    person: &Key,
    f: &Feature,
    target: Option<&Target>,
    decider: Option<&[String]>,
) -> Result<(), Error> {
    let (ok, why) = match act {
        FeatureAct::Owner { .. } => (role >= Role::Admin, "admin_required"),
        // A finding is an agent's entry; a person's token never writes one.
        FeatureAct::Thread {
            kind: ThreadKind::Finding,
            ..
        } => (false, "agents_write_findings"),
        FeatureAct::Thread { .. } | FeatureAct::Propose { .. } => {
            (role >= Role::Reviewer, "reviewer_required")
        }
        FeatureAct::Close { .. }
        | FeatureAct::Reopen { .. }
        | FeatureAct::Budget { .. }
        | FeatureAct::RetryWriteback { .. } => (
            role >= Role::Admin || f.owner == *person,
            "owner_or_admin_required",
        ),
        // Who owns or decides the feature says which files are its docs.
        FeatureAct::DocLink { .. } | FeatureAct::DocUnlink { .. } => (
            may_decide(role, person, f, target, decider),
            "decider_required",
        ),
        // Wiring work to docs and to each other is triage.
        FeatureAct::DocRel { .. }
        | FeatureAct::DocRelRemove { .. }
        | FeatureAct::ItemDoc { .. }
        | FeatureAct::ItemDocRemove { .. }
        | FeatureAct::ItemCode { .. }
        | FeatureAct::ItemCodeRemove { .. }
        | FeatureAct::Edge { .. }
        // Deciding what an analysis proposed is the same wiring, so the same role.
        | FeatureAct::AnalysisAccept { .. }
        | FeatureAct::AnalysisReject { .. } => (role >= Role::Triager, "triager_required"),
        FeatureAct::AnalysisRequest => (
            role >= Role::Triager || may_decide(role, person, f, target, decider),
            "triager_required",
        ),
        FeatureAct::LinkSpec { .. }
        | FeatureAct::Publish { .. }
        // Starting the work a split planned is the decider's call, like the publish that asked for it.
        | FeatureAct::ApprovePlan { .. }
        | FeatureAct::Resolve { .. }
        | FeatureAct::Commit { .. }
        | FeatureAct::Stale { .. }
        | FeatureAct::Accept { .. }
        | FeatureAct::Reject { .. }
        // What the work must pass to be accepted is the decider's to say.
        | FeatureAct::Scenarios { .. } => (
            may_decide(role, person, f, target, decider),
            "decider_required",
        ),
    };
    if ok {
        Ok(())
    } else {
        Err(Error::Forbidden { why: why.into() })
    }
}

/// The number after `len` entries, as the fold counts them.
fn next(len: usize) -> u32 {
    u32::try_from(len).map_or(u32::MAX, |n| n.saturating_add(1))
}

/// The records `act` writes on feature `item`, and the numbers to answer with.
fn records_for(
    state: &State,
    item: &ItemId,
    f: &Feature,
    act: FeatureAct,
) -> Result<(Vec<WorkRecord>, Value), Error> {
    let item = item.clone();
    let ruling = next(f.rulings.len());
    Ok(match act {
        FeatureAct::Owner { owner } => {
            (vec![WorkRecord::FeatureOwnerSet { item, owner }], json!({}))
        }
        FeatureAct::LinkSpec { repo, path } => {
            (vec![WorkRecord::SpecLinked { item, repo, path }], json!({}))
        }
        FeatureAct::Publish {
            commit,
            covers,
            resplit,
        } => {
            let rec = WorkRecord::SpecPublished {
                item,
                commit,
                covers,
                resplit,
            };
            (vec![rec], json!({}))
        }
        FeatureAct::ApprovePlan { split } => {
            (vec![WorkRecord::PlanApproved { item, split }], json!({}))
        }
        FeatureAct::Thread {
            kind,
            text,
            reply_to,
        } => {
            let n = next(f.thread.len());
            let rec = WorkRecord::ThreadEntry {
                item,
                n,
                entry_kind: kind,
                text,
                reply_to,
                source: None,
            };
            (vec![rec], json!({ "n": n }))
        }
        FeatureAct::Resolve { entry } => {
            (vec![WorkRecord::ThreadResolved { item, entry }], json!({}))
        }
        FeatureAct::Commit {
            title,
            text,
            expected_version,
            supersedes,
            from_proposal,
            affects,
            edges,
        } => {
            let rec = WorkRecord::RulingCommitted {
                edges,
                item,
                n: ruling,
                title,
                text,
                supersedes,
                from_proposal,
                expected_version,
                affects,
            };
            (vec![rec], json!({ "ruling": ruling }))
        }
        FeatureAct::Stale { items, why } => (
            vec![WorkRecord::ItemMarkedStale { item, items, why }],
            json!({}),
        ),
        FeatureAct::Budget { items, max_depth } => raise_budget(state, item, items, max_depth)?,
        FeatureAct::Propose {
            title,
            text,
            section,
            edges,
        } => {
            let p = next(f.proposals.len());
            (
                vec![WorkRecord::RulingProposed {
                    edges,
                    section,
                    item,
                    p,
                    title,
                    text,
                    source: None,
                }],
                json!({ "proposal": p }),
            )
        }
        FeatureAct::Accept {
            proposal,
            expected_version,
            text,
            affects,
            edges,
        } => {
            let prop = f.proposal(proposal).ok_or_else(|| Error::Refused {
                why: "unknown_entry".into(),
            })?;
            let accepted = WorkRecord::ProposalAccepted {
                item: item.clone(),
                p: proposal,
                ruling,
            };
            // The decider may commit an edited text; the proposal keeps its own.
            let committed = WorkRecord::RulingCommitted {
                edges: edges.unwrap_or_else(|| prop.edges.clone()),
                item,
                n: ruling,
                title: prop.title.clone(),
                text: text.unwrap_or_else(|| prop.text.clone()),
                supersedes: None,
                from_proposal: Some(proposal),
                expected_version,
                affects,
            };
            (
                vec![accepted, committed],
                json!({ "proposal": proposal, "ruling": ruling }),
            )
        }
        FeatureAct::Reject { proposal, reason } => (
            vec![WorkRecord::ProposalRejected {
                item,
                p: proposal,
                reason,
            }],
            json!({ "proposal": proposal }),
        ),
        FeatureAct::Close { reason } => {
            (vec![WorkRecord::FeatureClosed { item, reason }], json!({}))
        }
        FeatureAct::RetryWriteback { ruling } => (
            vec![WorkRecord::WritebackRetried { item, ruling }],
            json!({ "ruling": ruling }),
        ),
        FeatureAct::Reopen { reason } => (
            vec![WorkRecord::FeatureReopened { item, reason }],
            json!({}),
        ),
        FeatureAct::DocLink {
            kind,
            repo,
            path,
            title,
        } => {
            // Only a repo the team already works in, so a link cannot aim ingest elsewhere.
            if !known_repo(state, &item, f, &repo) {
                return Err(Error::Refused {
                    why: "unknown_repo".into(),
                });
            }
            let a = f.docs.docs_issued.saturating_add(1);
            let rec = WorkRecord::DocLinked {
                item,
                a,
                doc_kind: kind,
                repo,
                path,
                title,
            };
            (vec![rec], json!({ "doc": a }))
        }
        FeatureAct::DocUnlink { doc } => (
            vec![WorkRecord::DocUnlinked { item, a: doc }],
            json!({ "doc": doc }),
        ),
        FeatureAct::DocRel { from, to, rel } => {
            let l = f.docs.rels_issued.saturating_add(1);
            let rec = WorkRecord::DocRelAdded {
                item,
                l,
                from,
                to,
                rel,
            };
            (vec![rec], json!({ "rel": l }))
        }
        FeatureAct::DocRelRemove { rel } => (
            vec![WorkRecord::DocRelRemoved { item, l: rel }],
            json!({ "rel": rel }),
        ),
        FeatureAct::ItemDoc {
            item: work,
            doc,
            role,
            section,
        } => {
            under(state, &item, &[&work])?;
            let rec = WorkRecord::ItemDocLinked {
                item: work,
                a: doc,
                role,
                section,
            };
            (vec![rec], json!({}))
        }
        FeatureAct::ItemDocRemove { item: work, doc } => {
            under(state, &item, &[&work])?;
            (
                vec![WorkRecord::ItemDocUnlinked { item: work, a: doc }],
                json!({}),
            )
        }
        FeatureAct::ItemCode {
            item: work,
            repo,
            symbol,
        } => {
            under(state, &item, &[&work])?;
            // Code in a repo the team's work names, as a doc must be.
            if !known_repo(state, &item, f, &repo) {
                return Err(Error::Refused {
                    why: "unknown_repo".into(),
                });
            }
            let rec = WorkRecord::ItemCodeLinked {
                item: work,
                repo,
                symbol,
            };
            (vec![rec], json!({}))
        }
        FeatureAct::ItemCodeRemove {
            item: work,
            repo,
            symbol,
        } => {
            under(state, &item, &[&work])?;
            let rec = WorkRecord::ItemCodeUnlinked {
                item: work,
                repo,
                symbol,
            };
            (vec![rec], json!({}))
        }
        FeatureAct::Edge {
            item: waiter,
            on,
            how,
        } => {
            under(state, &item, &[&waiter, &on])?;
            let rec = match how {
                EdgeAct::Add { why } => WorkRecord::EdgeAdded {
                    item: waiter,
                    on,
                    why,
                },
                EdgeAct::Remove => WorkRecord::EdgeRemoved { item: waiter, on },
                EdgeAct::Dismiss => WorkRecord::DependencyDismissed { item: waiter, on },
                EdgeAct::Restore => WorkRecord::DependencyRestored { item: waiter, on },
            };
            (vec![rec], json!({}))
        }
        FeatureAct::AnalysisRequest => (vec![WorkRecord::AnalysisRequested { item }], json!({})),
        FeatureAct::Scenarios { scenarios } => {
            let names: Vec<String> = scenarios.iter().map(|s| s.name.clone()).collect();
            (
                vec![WorkRecord::ScenariosSet { item, scenarios }],
                json!({ "scenarios": names }),
            )
        }
        FeatureAct::AnalysisAccept { q } => {
            // A proposed doc or code link goes through the link route's repo rule too.
            let doc_repo =
                f.docs
                    .proposals
                    .get((q as usize).wrapping_sub(1))
                    .and_then(|p| match &p.link {
                        LinkProposal::Doc { repo, .. } | LinkProposal::ItemCode { repo, .. } => {
                            Some(repo.clone())
                        }
                        _ => None,
                    });
            if let Some(repo) = doc_repo
                && !known_repo(state, &item, f, &repo)
            {
                return Err(Error::Refused {
                    why: "unknown_repo".into(),
                });
            }
            (
                vec![WorkRecord::AnalysisAccepted { item, q }],
                json!({ "proposal": q }),
            )
        }
        FeatureAct::AnalysisReject { q, reason } => (
            vec![WorkRecord::AnalysisRejected { item, q, reason }],
            json!({ "proposal": q }),
        ),
    })
}

/// Refuses unless every item in `items` is under feature `feature`, so a body
/// that names another feature's item writes nothing.
fn under(state: &State, feature: &ItemId, items: &[&ItemId]) -> Result<(), Error> {
    let ok = items.iter().all(|i| {
        state
            .items
            .get(*i)
            .is_some_and(|it| it.root == *feature && it.id != *feature)
    });
    if ok {
        Ok(())
    } else {
        Err(Error::Refused {
            why: "outside_feature".into(),
        })
    }
}

/// Whether `repo` is one the team's work already names: the feature's own, its
/// spec's, a linked doc's, or the repo of any root the team imports.
fn known_repo(state: &State, feature: &ItemId, f: &Feature, repo: &str) -> bool {
    let own = state
        .items
        .get(feature)
        .and_then(|i| i.target.as_ref())
        .is_some_and(|t| t.repo == repo);
    own || f.spec.as_ref().is_some_and(|s| s.repo == repo)
        || f.docs.docs.values().any(|d| d.repo == repo)
        || state
            .items
            .values()
            .any(|i| i.target.as_ref().is_some_and(|t| t.repo == repo))
}

/// The `budget_set` that raises feature `item` to `items` in its tree and
/// depth `max_depth`, each left as it is when not given. Never down, and
/// never past the ceiling; the cost and redo limits stay as they are.
fn raise_budget(
    state: &State,
    item: ItemId,
    items: Option<u32>,
    max_depth: Option<u8>,
) -> Result<(Vec<WorkRecord>, Value), Error> {
    let refused = |why: &str| Error::Refused { why: why.into() };
    let Budget {
        items_left,
        max_depth: depth,
        ..
    } = state
        .budgets
        .get(&item)
        .ok_or(refused("not_a_feature"))?
        .clone();
    if items.is_none() && max_depth.is_none() {
        return Err(Error::Invalid("give items, max_depth or both".into()));
    }
    let used = state.items.values().filter(|i| i.root == item).count();
    let used = u32::try_from(used).unwrap_or(u32::MAX);
    let total = items_left.saturating_add(used);
    let (items, max_depth) = (items.unwrap_or(total), max_depth.unwrap_or(depth));
    if items > MAX_FEATURE_ITEMS || max_depth > MAX_FEATURE_DEPTH {
        return Err(refused("over_ceiling"));
    }
    if items < total || max_depth < depth {
        return Err(refused("budget_not_raised"));
    }
    if (items, max_depth) == (total, depth) {
        return Err(refused("no_change"));
    }
    let record = WorkRecord::FeatureBudgetRaised {
        item,
        items_left: items - used,
        max_depth,
    };
    Ok((
        vec![record],
        json!({ "items": items, "max_depth": max_depth }),
    ))
}

/// The commit panel's list: items claimed under `feature` on an older set
/// than the current one, with their stage, for a decider to tick. None is
/// ticked for them, and an empty `affects` leaves them alone.
fn built_panel(state: &State, feature: &ItemId, f: &Feature) -> Vec<Value> {
    state
        .items
        .values()
        .filter(|i| i.root == *feature && i.id != *feature && i.work != WorkKind::Rework)
        .filter(|i| !i.paths.is_empty() && !state.is_stale(i))
        .filter(|i| i.rulings_built_on.is_none_or(|b| b < f.version))
        .map(|i| {
            json!({
                "id": i.id,
                "title": i.title,
                "work": i.work,
                "stage": state.stage(&i.id),
                "built_on": i.rulings_built_on,
            })
        })
        .collect()
}

/// A new feature's id: the person, the time and the title, hashed.
fn feature_id(person: &Key, title: &str) -> ItemId {
    let hash = ArtifactId::of(format!("feature\n{person}\n{}\n{title}", now_ms()).as_bytes());
    ItemId::new(format!("f{}", &hash.as_str()[2..22])).expect("hash characters are valid")
}

impl<B: Broker> Tracker<B> {
    /// The feature block for an item the agent holds, and the version the item
    /// is built on. With `ack`, writes `rulings_seen` for the version read, so
    /// the item's built-on version moves up to it.
    pub(crate) async fn rulings_read(
        &self,
        agent: &AgentName,
        item: &ItemId,
        ack: bool,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        let it = core.state.items.get(item).ok_or_else(|| Error::Refused {
            why: "unknown_item".into(),
        })?;
        if !holds(it, agent) {
            return Err(Error::NotHeld(format!("you do not hold {item}")));
        }
        let Some(block) = feature_block(&core.state, item) else {
            return Err(Error::Refused {
                why: "not_under_a_feature".into(),
            });
        };
        let version = block["version"].as_u64().unwrap_or(0);
        let mut answer = json!({ "item": item, "feature": block });
        if ack {
            let seen = WorkRecord::RulingsSeen {
                item: item.clone(),
                version,
            };
            let offset = self
                .agent_append(&mut core, agent, item, "rulings_seen", seen)
                .await?;
            answer["seen"] = json!({ "version": version, "offset": offset });
        }
        answer["built_on"] = json!(core.state.items[item].rulings_built_on);
        Ok(answer)
    }

    /// The agent holding `item` proposes a ruling on the feature above it. The
    /// agent comes from the token and the item and attempt from the claim, so
    /// the proposal names who really held it. It commits nothing: only a
    /// decider's accept does.
    pub(crate) async fn agent_propose(
        &self,
        agent: &AgentName,
        item: &ItemId,
        title: String,
        text: String,
        section: Option<String>,
        edges: Vec<kbl_core::architecture::Edge>,
    ) -> Result<Value, Error> {
        let result = self
            .agent_feature_note(agent, item, "ruling_proposed", |f, feature, source| {
                let p = next(f.proposals.len());
                let rec = WorkRecord::RulingProposed {
                    edges,
                    section,
                    item: feature,
                    p,
                    title,
                    text,
                    source: Some(source),
                };
                (rec, json!({ "proposal": p }))
            })
            .await;
        count_act(&self.0.settings.team, "agent_propose", &result);
        result
    }

    /// The agent holding `item` leaves a finding on the thread of the feature
    /// above it. It never holds the light.
    pub(crate) async fn agent_finding(
        &self,
        agent: &AgentName,
        item: &ItemId,
        text: String,
    ) -> Result<Value, Error> {
        self.agent_feature_note(agent, item, "feature_finding", |f, feature, source| {
            let n = next(f.thread.len());
            let rec = WorkRecord::ThreadEntry {
                item: feature,
                n,
                entry_kind: ThreadKind::Finding,
                text,
                reply_to: None,
                source: Some(source),
            };
            (rec, json!({ "n": n }))
        })
        .await
    }

    /// The feature an analysis item `item` that `agent` holds maps, and the
    /// attempt it holds it on. Only the holder of an `analysis` item reads a
    /// feature's docs this way or proposes links.
    fn analysis_held(
        core: &Core,
        agent: &AgentName,
        item: &ItemId,
    ) -> Result<(ItemId, u32), Error> {
        let attempt = tools::held(core, agent, item)?;
        let it = &core.state.items[item];
        if it.work != WorkKind::Analysis {
            return Err(Error::Refused {
                why: "not_analysis".into(),
            });
        }
        let feature = (core.state.feature_of(item))
            .filter(|r| *r != item)
            .cloned()
            .ok_or_else(|| Error::Refused {
                why: "not_under_a_feature".into(),
            })?;
        Ok((feature, attempt))
    }

    /// What the holder of an `analysis` item reads to map the feature above it:
    /// its docs with ingest's last summaries, the rels by hand and derived, the
    /// items with their links and stages, the edges, and the link proposals so
    /// far, and per repo the code index in force, the code links and their
    /// overlaps. No file's text is on the log, so none is here, and no symbol
    /// search: the agent proposes a symbol and a person checks it
    /// (docs/design/spec-editor.md#call-graph).
    pub(crate) async fn agent_docs(
        &self,
        agent: &AgentName,
        item: &ItemId,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let (feature, attempt) = Self::analysis_held(&core, agent, item)?;
        let s = &core.state;
        let f = s.features.get(&feature).ok_or_else(|| Error::Refused {
            why: "not_a_feature".into(),
        })?;
        let d = &f.docs;
        let docs: Vec<Value> = (d.docs.iter())
            .map(|(a, doc)| {
                json!({
                    "a": a,
                    "kind": doc.kind,
                    "repo": doc.repo,
                    "path": doc.path,
                    "title": doc.title,
                    "read": doc.read.as_ref().map(|r| json!({
                        "commit": r.commit,
                        "summary": r.summary,
                    })),
                    "error": doc.read_error.as_ref().map(|e| &e.code),
                })
            })
            .collect();
        let rels: Vec<Value> = (d.rels.iter())
            .map(|(l, r)| json!({ "l": l, "from": r.from, "to": r.to, "rel": r.rel }))
            .collect();
        let derived_rels: Vec<Value> = (d.derived_rels().into_iter())
            .map(|r| json!({ "from": r.from, "to": r.to, "rel": r.rel }))
            .collect();
        let items: Vec<Value> = (s.items.values())
            .filter(|i| i.root == feature && i.id != feature)
            .map(|i| {
                json!({
                    "id": i.id,
                    "title": i.title,
                    "work": i.work,
                    "stage": s.stage(&i.id),
                    "docs": d.item_docs.get(&i.id).map(|l| {
                        l.iter()
                            .map(|l| json!({ "a": l.a, "role": l.role, "section": l.section }))
                            .collect::<Vec<_>>()
                    }),
                })
            })
            .collect();
        let graph = s.feature_graph(&feature).unwrap_or_default();
        let edges: Vec<Value> = (graph.edges.iter())
            .map(|e| {
                let kind = match &e.kind {
                    kbl_core::work_fold::EdgeKind::Hard { .. } => "hard",
                    kbl_core::work_fold::EdgeKind::Derived { .. } => "derived",
                };
                json!({ "kind": kind, "item": e.dependent, "on": e.prerequisite })
            })
            .collect();
        let proposals: Vec<Value> = (d.proposals.iter())
            .map(|p| json!({ "q": p.q, "link": p.link, "state": p.state, "mine": p.by == agent_key(agent) }))
            .collect();
        Ok(json!({
            "item": item,
            "attempt": attempt,
            "feature": feature,
            "spec": f.spec,
            "docs": docs,
            "rels": rels,
            "derived_rels": derived_rels,
            "unlinked_refs": d.unlinked_refs(),
            "items": items,
            "edges": edges,
            "dismissed": d.dismissed.iter().map(|(i, on)| json!({ "item": i, "on": on })).collect::<Vec<_>>(),
            "proposals": proposals,
            "code_index": super::code::agent_code(s, &feature),
        }))
    }

    /// The holder of an `analysis` item proposes `link` on the feature above
    /// it. The agent comes from the token and the item and attempt from the
    /// claim. It binds nothing: only a person's accept adds what it proposes.
    pub(crate) async fn agent_propose_link(
        &self,
        agent: &AgentName,
        item: &ItemId,
        link: LinkProposal,
        reason: String,
        docs: Vec<u32>,
    ) -> Result<Value, Error> {
        let result = self
            .agent_propose_link_inner(agent, item, link, reason, docs)
            .await;
        count_act(&self.0.settings.team, "agent_propose_link", &result);
        result
    }

    async fn agent_propose_link_inner(
        &self,
        agent: &AgentName,
        item: &ItemId,
        link: LinkProposal,
        reason: String,
        docs: Vec<u32>,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        let (feature, attempt) = Self::analysis_held(&core, agent, item)?;
        let f = (core.state.features.get(&feature)).ok_or_else(|| Error::Refused {
            why: "not_a_feature".into(),
        })?;
        // A doc only in a repo the team already works in, as the link route says.
        if let LinkProposal::Doc { repo, .. } = &link
            && !known_repo(&core.state, &feature, f, repo)
        {
            return Err(Error::Refused {
                why: "unknown_repo".into(),
            });
        }
        let q = next(f.docs.proposals.len());
        let mut record = WorkRecord::AnalysisProposed {
            item: feature.clone(),
            q,
            link,
            reason,
            docs,
            source: Source::Agent {
                agent: agent_key(agent),
                item: item.clone(),
                attempt,
            },
        };
        // Agents paste secrets too.
        redact_record(&mut record);
        let offset = self
            .agent_append(&mut core, agent, item, "analysis_proposed", record)
            .await?;
        Ok(json!({ "feature": feature, "proposal": q, "offset": offset }))
    }

    /// Writes one record for the holder of `item` on its feature, numbered
    /// under the core lock so the number is the fold's next one.
    async fn agent_feature_note(
        &self,
        agent: &AgentName,
        item: &ItemId,
        op: &str,
        build: impl FnOnce(&Feature, ItemId, Source) -> (WorkRecord, Value),
    ) -> Result<Value, Error> {
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        let attempt = tools::held(&core, agent, item)?;
        let feature = core
            .state
            .feature_of(item)
            .filter(|r| *r != item)
            .cloned()
            .ok_or_else(|| Error::Refused {
                why: "not_under_a_feature".into(),
            })?;
        let f = core
            .state
            .features
            .get(&feature)
            .ok_or_else(|| Error::Refused {
                why: "not_a_feature".into(),
            })?;
        let source = Source::Agent {
            agent: agent_key(agent),
            item: item.clone(),
            attempt,
        };
        let (record, mut answer) = build(f, feature.clone(), source);
        let offset = self
            .agent_append(&mut core, agent, item, op, record)
            .await?;
        answer["feature"] = json!(feature);
        answer["offset"] = json!(offset);
        Ok(answer)
    }

    /// Creates a feature owned by `new.owner`, for a triager or above.
    pub(crate) async fn feature_create(
        &self,
        person: Key,
        role: Role,
        new: NewFeature,
    ) -> Result<Value, Error> {
        if role < Role::Triager {
            return Err(Error::Forbidden {
                why: "triager_required".into(),
            });
        }
        let items = new.items.unwrap_or(DEFAULT_FEATURE_ITEMS);
        let max_depth = new.max_depth.unwrap_or(DEFAULT_FEATURE_DEPTH);
        if items > MAX_FEATURE_ITEMS || max_depth > MAX_FEATURE_DEPTH {
            return Err(Error::Invalid(format!(
                "a feature takes at most {MAX_FEATURE_ITEMS} items and depth {MAX_FEATURE_DEPTH}"
            )));
        }
        let item = feature_id(&person, &new.title);
        let mut record = WorkRecord::FeatureCreated {
            item: item.clone(),
            title: new.title,
            owner: new.owner,
            source: new.source,
            repo: new.repo,
            upstream: new.upstream,
            items,
            max_depth,
        };
        redact_record(&mut record);
        let result = self.person_record(person, record).await;
        count_act(&self.0.settings.team, "create", &result);
        let mut answer = result?;
        answer["item"] = json!(item);
        Ok(answer)
    }

    /// Writes what `person` asks of `feature`, if their role or decider grant
    /// allows it and the fold takes every record it writes.
    pub(crate) async fn feature_act(
        &self,
        person: Key,
        role: Role,
        decider: Option<Vec<String>>,
        feature: &ItemId,
        act: FeatureAct,
    ) -> Result<Value, Error> {
        let name = act.name();
        let decided = match &act {
            FeatureAct::AnalysisAccept { q } | FeatureAct::AnalysisReject { q, .. } => Some(*q),
            _ => None,
        };
        let result = self
            .feature_act_inner(person, role, decider, feature, act)
            .await;
        count_act(&self.0.settings.team, name, &result);
        if let (Some(q), Ok(_)) = (decided, &result) {
            self.observe_link_wait(feature, q).await;
        }
        result
    }

    async fn feature_act_inner(
        &self,
        person: Key,
        role: Role,
        decider: Option<Vec<String>>,
        feature: &ItemId,
        act: FeatureAct,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let mut answer = {
            let mut core = self.0.core.lock().await;
            let f = core
                .state
                .features
                .get(feature)
                .ok_or_else(|| Error::Refused {
                    why: "not_a_feature".into(),
                })?;
            let target = core
                .state
                .items
                .get(feature)
                .and_then(|i| i.target.as_ref());
            allowed(&act, role, &person, f, target, decider.as_deref())?;
            // A split is due on the first commit of a spec, or when asked for.
            let split_due = match &act {
                FeatureAct::Publish { resplit, .. } => {
                    Some(core.state.split_due(feature, *resplit))
                }
                _ => None,
            };
            let (mut records, numbers) = records_for(&core.state, feature, f, act)?;
            // People paste tokens too.
            records.iter_mut().for_each(redact_record);
            let kind = records[0].kind();
            let offset = if let [WorkRecord::ProposalAccepted { p, .. }, _] = records.as_slice() {
                let p = *p;
                self.append_accept(&mut core, person, feature, p, records, None)
                    .await?
            } else {
                let record = records.pop().expect("an act writes a record");
                self.append(&mut core, Actor::Person, person, record)
                    .await?
            };
            let mut answer = numbers;
            answer["kind"] = json!(kind);
            answer["offset"] = json!(offset);
            answer["item"] = json!(feature);
            // The same function the page's split preview runs on a copy of the fold.
            if let Some(due) = split_due {
                match core.state.publish_split(feature, offset, due) {
                    PublishSplit::Opened(split) => answer["split"] = json!(split),
                    PublishSplit::Refused => answer["split_refused"] = json!(PublishSplit::REFUSED),
                    PublishSplit::NotDue => {}
                }
            }
            answer
        };
        self.sync_ready().await;
        if let Some(o) = answer.as_object_mut() {
            o.retain(|_, v| !v.is_null());
        }
        Ok(answer)
    }

    /// A feature's page: owner, spec, published commits, thread with texts,
    /// every ruling, proposals, the ruling set's version, the plans waiting
    /// for approval and the light.
    pub(crate) async fn feature_get(&self, feature: &ItemId) -> Result<Value, Error> {
        self.begin().await?;
        let (f, light, title, built, plans, mut texts, missing) = {
            let mut core = self.0.core.lock().await;
            let s = &core.state;
            let f = s
                .features
                .get(feature)
                .cloned()
                .ok_or_else(|| Error::Refused {
                    why: "not_a_feature".into(),
                })?;
            let light = s.feature_light(feature);
            let title = s.items.get(feature).map(|i| i.title.clone());
            let built = built_panel(s, feature, &f);
            let plans = s.plans(feature);
            let mut texts = HashMap::new();
            let mut missing = Vec::new();
            for e in &f.thread {
                match Self::cached_text(&mut core, e.at) {
                    Some(t) => {
                        texts.insert(e.at, t);
                    }
                    None => missing.push(e.at),
                }
            }
            (f, light, title, built, plans, texts, missing)
        };
        if !missing.is_empty() {
            for (o, read) in self.read_texts(&missing).await? {
                if let TextRead::Text(t) = read {
                    texts.insert(o, t);
                }
            }
        }
        let thread: Vec<Value> = f
            .thread
            .iter()
            .map(|e| {
                let mut v = json!(e);
                v["text"] = json!(texts.get(&e.at));
                v
            })
            .collect();
        let current: Vec<u32> = f.current().map(|r| r.n).collect();
        let proposals_open: Vec<u32> = (f.proposals.iter())
            .filter(|p| p.state == ProposalState::Open)
            .map(|p| p.p)
            .collect();
        // What an upstream `/decide` names: the digest of the title and text.
        let proposals: Vec<Value> = (f.proposals.iter())
            .map(|p| {
                let mut v = json!(p);
                v["decide_digest"] = json!(&decide_digest(&p.title, &p.text)[..16]);
                v
            })
            .collect();
        Ok(json!({
            "item": feature,
            "title": title,
            "owner": f.owner,
            "upstream": f.upstream,
            "spec": f.spec,
            "published": f.published,
            "thread": thread,
            "rulings": f.rulings,
            "current": current,
            "proposals": proposals,
            "decides": f.decides,
            "open_proposals": proposals_open,
            "version": f.version,
            "built": built,
            // Each split's plan that waits for a decider's approval (format 44).
            "plans": plans,
            "closed": f.closed,
            "light": light,
        }))
    }

    /// The copy ingest stored of the feature's spec at a published `commit`,
    /// for the page's diff of two commits (docs/design/spec-editor.md#modeler-views).
    /// It reads only a copy the log names for that commit, and checks the bytes
    /// against the name: no other cache entry is reachable, and nothing is stored.
    pub(crate) async fn feature_spec_copy(
        &self,
        feature: &ItemId,
        commit: &str,
    ) -> Result<Value, Error> {
        let refused = |why: &str| Error::Refused { why: why.into() };
        self.begin().await?;
        let digest = {
            let core = self.0.core.lock().await;
            let f = (core.state.features.get(feature)).ok_or_else(|| refused("not_a_feature"))?;
            let c = (f.published.iter().rev().find(|c| c.commit == commit))
                .ok_or_else(|| refused("unknown_commit"))?;
            c.digest.clone().ok_or_else(|| refused("no_copy"))?
        };
        let got = self
            .io(
                None,
                self.0.broker.cursor_get(&super::ingest::spec_name(&digest)),
            )
            .await
            .map_err(Error::Felix)?;
        let Some((bytes, _)) = got else {
            return Err(refused("no_copy"));
        };
        if ArtifactId::of(&bytes).as_str() != digest {
            return Err(refused("no_copy"));
        }
        let text = String::from_utf8(bytes).map_err(|_| refused("no_copy"))?;
        Ok(json!({ "commit": commit, "digest": digest, "text": text }))
    }

    /// The text of linked doc `doc` as ingest last read it, from the copy
    /// stored under the read's digest, for the editor to start from
    /// (docs/design/spec-editor.md#opening-the-text). It reads only the copy the
    /// log's newest good read names and checks the bytes against the name;
    /// nothing is stored. `no_copy` when ingest has not stored one yet.
    pub(crate) async fn feature_doc_text(
        &self,
        feature: &ItemId,
        doc: u32,
    ) -> Result<Value, Error> {
        let refused = |why: &str| Error::Refused { why: why.into() };
        self.begin().await?;
        let (commit, digest) = {
            let core = self.0.core.lock().await;
            let f = (core.state.features.get(feature)).ok_or_else(|| refused("not_a_feature"))?;
            let d = f.docs.docs.get(&doc).ok_or_else(|| refused("not_a_doc"))?;
            let r = d.read.as_ref().ok_or_else(|| refused("not_read"))?;
            (r.commit.clone(), r.digest.clone())
        };
        let got = self
            .io(
                None,
                self.0.broker.cursor_get(&super::ingest::doc_name(&digest)),
            )
            .await
            .map_err(Error::Felix)?;
        let Some((bytes, _)) = got else {
            return Err(refused("no_copy"));
        };
        if ArtifactId::of(&bytes).as_str() != digest {
            return Err(refused("no_copy"));
        }
        let text = String::from_utf8(bytes).map_err(|_| refused("no_copy"))?;
        Ok(json!({ "doc": doc, "commit": commit, "digest": digest, "text": text }))
    }

    /// The open features `person` is tied to: owner, assigned unfinished work
    /// under them, or allowed to decide by the same check the write routes run.
    /// At most `cap` ids in id order, and whether more were left out.
    pub(crate) async fn feature_mine(
        &self,
        person: &Key,
        role: Role,
        decider: Option<&[String]>,
        cap: usize,
    ) -> Result<(Vec<ItemId>, bool), Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let s = &core.state;
        // One pass over the items, not one light per feature, so a Home load costs the same
        // for every member however many features there are.
        let held = s.features_held_by(person);
        let mut ids = Vec::new();
        let mut truncated = false;
        for (id, f) in &s.features {
            if f.closed.is_some() {
                continue;
            }
            let target = s.items.get(id).and_then(|i| i.target.as_ref());
            if may_decide(role, person, f, target, decider) || held.contains(id) {
                if ids.len() == cap {
                    truncated = true;
                    break;
                }
                ids.push(id.clone());
            }
        }
        Ok((ids, truncated))
    }

    /// `feature_get` plus what `person` may do on the page, read with the
    /// checks the write routes run. The dashboard enables a button from this
    /// and nothing else; the route still refuses a call the fold does not allow.
    pub(crate) async fn feature_get_for(
        &self,
        feature: &ItemId,
        person: &Key,
        role: Role,
        decider: Option<&[String]>,
    ) -> Result<Value, Error> {
        let mut page = self.feature_get(feature).await?;
        let core = self.0.core.lock().await;
        let f = core.state.features.get(feature).ok_or(Error::Refused {
            why: "not_a_feature".into(),
        })?;
        let target = (core.state.items.get(feature)).and_then(|i| i.target.as_ref());
        let can = |act: FeatureAct| allowed(&act, role, person, f, target, decider).is_ok();
        page["viewer"] = json!({
            "person": person,
            "role": role,
            "owner": f.owner == *person,
            "decide": can(FeatureAct::Resolve { entry: 1 }),
            "comment": can(FeatureAct::Thread { kind: ThreadKind::Comment, text: String::new(), reply_to: None }),
            "propose": can(FeatureAct::Propose { title: String::new(), text: String::new(), section: None, edges: Vec::new() }),
            "close": can(FeatureAct::Close { reason: String::new() }),
            "retry": can(FeatureAct::RetryWriteback { ruling: 1 }),
        });
        Ok(page)
    }

    /// The docs page of a feature: its docs with what ingest last read, the
    /// rels by hand and derived, the files they name that no doc is, each
    /// item's links, the edges with their reasons, each flow doc's bound steps
    /// with their items' stages, and what the caller may do.
    /// It carries counts of a summary and never its text, and no file's text
    /// is on the log. Any person of the team reads it.
    pub(crate) async fn feature_docs_get(
        &self,
        feature: &ItemId,
        person: &Key,
        role: Role,
        decider: Option<&[String]>,
        saving: bool,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let s = &core.state;
        let f = s.features.get(feature).ok_or_else(|| Error::Refused {
            why: "not_a_feature".into(),
        })?;
        let target = s.items.get(feature).and_then(|i| i.target.as_ref());
        let can = |act: FeatureAct| allowed(&act, role, person, f, target, decider).is_ok();
        // Why Save is off for the caller, first reason first, or none.
        let save_off = if !saving {
            Some("not_configured")
        } else if role < Role::Triager {
            Some("triager_required")
        } else if f.closed.is_some() {
            Some("feature_closed")
        } else if target.is_none_or(|t| t.source != "github") {
            Some("not_github")
        } else {
            None
        };
        let d = &f.docs;
        let docs: Vec<Value> = d
            .docs
            .iter()
            .map(|(a, doc)| {
                let read = doc.read.as_ref().map(|r| {
                    json!({
                        "commit": r.commit,
                        "digest": r.digest,
                        "bytes": r.bytes,
                        "at": doc.read_ok_at,
                        "found": {
                            "ops": r.summary.ops.len(),
                            "defs": r.summary.defs.len(),
                            "refs": r.summary.refs.len(),
                            "sections": r.summary.sections.len(),
                            "covers": r.summary.covers,
                            "nodes": r.summary.nodes.len(),
                            "proofs": r.summary.proofs,
                            "unproven": r.summary.unproven,
                            "unshaped": r.summary.unshaped,
                        },
                        // Read after format 43, so publishing can go by its proofs.
                        "gated": r.gated,
                    })
                });
                json!({
                    "a": a,
                    "kind": doc.kind,
                    "repo": doc.repo,
                    "path": doc.path,
                    "title": doc.title,
                    "by": doc.by,
                    "read": read,
                    "error": doc.read_error.as_ref().map(|e| json!({ "code": e.code, "at": e.at, "commit": e.commit })),
                    "failing": doc.read_failing(),
                    "save": doc.save.as_ref().map(|v| json!({
                        "request": v.request,
                        "by": v.by,
                        "mode": v.mode,
                        "base": v.base,
                        "state": v.state,
                        "at": v.at,
                        "ended": v.ended,
                        "pr": v.pr,
                        "head": v.head,
                        "code": v.code,
                        "why": (!v.why.is_empty()).then_some(&v.why),
                    })),
                    "pr": doc.pr.as_ref().map(|p| json!({
                        "request": p.request,
                        "by": p.by,
                        "pr": p.pr,
                        "head": p.head,
                        "at": p.at,
                        "phase": p.phase,
                        "merged": p.merged,
                        "phase_at": p.phase_at,
                    })),
                })
            })
            .collect();
        let rels: Vec<Value> = d
            .rels
            .iter()
            .map(|(l, r)| json!({ "l": l, "from": r.from, "to": r.to, "rel": r.rel, "by": r.by }))
            .collect();
        let derived_rels: Vec<Value> = d
            .derived_rels()
            .into_iter()
            .map(|r| json!({ "from": r.from, "to": r.to, "rel": r.rel }))
            .collect();
        let item_links: Vec<Value> = d
            .item_docs
            .iter()
            .flat_map(|(item, list)| {
                let title = s.items.get(item).map(|i| i.title.clone());
                list.iter().map(move |l| {
                    json!({
                        "item": item,
                        "title": title,
                        "a": l.a,
                        "role": l.role,
                        "section": l.section,
                        "by": l.by,
                    })
                })
            })
            .collect();
        let graph = s.feature_graph(feature).unwrap_or_default();
        let edges: Vec<Value> = graph
            .edges
            .iter()
            .map(|e| match &e.kind {
                kbl_core::work_fold::EdgeKind::Hard { added } => json!({
                    "kind": "hard",
                    "item": e.dependent,
                    "on": e.prerequisite,
                    "by": added.as_ref().map(|a| &a.0),
                    "why": added.as_ref().map(|a| &a.1),
                }),
                kbl_core::work_fold::EdgeKind::Derived { reason } => json!({
                    "kind": "derived",
                    "item": e.dependent,
                    "on": e.prerequisite,
                    "reason": reason,
                }),
            })
            .collect();
        let not_applied: Vec<Value> = graph
            .not_applied
            .iter()
            .map(|n| json!({ "item": n.dependent, "on": n.prerequisite, "cycle": n.cycle, "reason": n.reason }))
            .collect();
        let dismissed: Vec<Value> = d
            .dismissed
            .iter()
            .map(|(item, on)| json!({ "item": item, "on": on }))
            .collect();
        let overlaps: Vec<Value> = d
            .derived
            .overlaps
            .iter()
            .map(|o| json!({ "doc": o.doc, "a": o.a, "b": o.b }))
            .collect();
        let items: Vec<Value> = s
            .items
            .values()
            .filter(|i| i.root == *feature && i.id != *feature)
            .map(|i| json!({ "id": i.id, "title": i.title }))
            .collect();
        Ok(json!({
            "feature": feature,
            "closed": f.closed.is_some(),
            "docs": docs,
            "rels": rels,
            "derived_rels": derived_rels,
            "unlinked_refs": d.unlinked_refs(),
            "item_links": item_links,
            "items": items,
            "edges": edges,
            "not_applied": not_applied,
            "dismissed": dismissed,
            "overlaps": overlaps,
            "analysis_requests": d.analysis_requests,
            "analysis": s.open_analysis(feature),
            "proposals": s.link_queue(feature),
            // Each flow doc's bound steps, with the items that change their docs at their recorded stage.
            "flows": s.flow_overlays(feature),
            // Code links, each repo's call graph in force and the code overlaps.
            "code": super::code::code_page(s, feature),
            "viewer": {
                "role": role,
                "link": can(FeatureAct::DocLink { kind: DocKind::Spec, repo: String::new(), path: String::new(), title: String::new() }),
                "wire": can(FeatureAct::DocRelRemove { rel: 1 }),
                "analysis": can(FeatureAct::AnalysisRequest),
                "decide_links": can(FeatureAct::AnalysisAccept { q: 1 }),
                "code_link": can(FeatureAct::ItemCode { item: feature.clone(), repo: String::new(), symbol: String::new() }),
                "code_search": role >= Role::Viewer,
                "save": save_off.is_none(),
                "save_off": save_off,
            },
        }))
    }

    /// Appends an accept's `proposal_accepted` and `ruling_committed` in one
    /// conditional write at consecutive offsets. Both are folded first, so a
    /// refusal of either writes nothing. Felix answers a written batch whole;
    /// a lost reply can leave the first record alone on the log, so the ruling
    /// is parked in `unfinished` until the log shows how much landed.
    ///
    /// `then` is written after the ruling, as the tracker's own record under
    /// the name it carries, in a batch of its own: the fold may refuse it (the
    /// mapping it names can be gone by then) without costing the ruling.
    pub(super) async fn append_accept(
        &self,
        core: &mut Core,
        by: Key,
        feature: &ItemId,
        proposal: u32,
        records: Vec<WorkRecord>,
        then: Option<(Key, WorkRecord)>,
    ) -> Result<u64, Error> {
        self.writable()?;
        self.finish_parked(core).await;
        let req = request_keys::current();
        let at_ms = now_ms();
        let mut logged = Vec::with_capacity(records.len());
        for (i, record) in records.into_iter().enumerate() {
            tools::check_sizes(&record)?;
            // Only the first record carries the request key, as for any call.
            let key = if i == 0 { req.clone() } else { None };
            logged
                .push(WorkLogged::new(at_ms, by.clone(), Actor::Person, record).with_request(key));
        }
        let ruling = logged.last().expect("an accept writes two records").clone();
        let then = match then {
            Some((who, record)) => {
                tools::check_sizes(&record)?;
                Some(WorkLogged::new(at_ms, who, Actor::Tracker, record))
            }
            None => None,
        };
        let parked = Unfinished {
            feature: feature.clone(),
            proposal,
            at: Self::next_offset(core),
            accepted: logged[0].encode(),
            ruling,
            then: then.clone(),
        };
        let same = |u: &Unfinished| u.feature == *feature && u.proposal == proposal;
        core.unfinished.retain(|u| !same(u));
        core.unfinished.push(parked);
        // Before the write: a caller that drops this call leaves the entry for later calls.
        self.0.parked.store(true, Ordering::SeqCst);
        let written = self.write_logged(core, &logged).await;
        // Kept only when Felix's answer was lost: the batch may be half on the log.
        if !matches!(written, Err(Error::Felix(_))) {
            core.unfinished.retain(|u| !same(u));
        }
        self.0
            .parked
            .store(!core.unfinished.is_empty(), Ordering::SeqCst);
        let offset = written?;
        if req.is_some() {
            request_keys::landed();
        }
        self.write_note(core, then).await;
        Ok(offset)
    }

    /// Writes the note that went with an accept, if any. The ruling is already
    /// on the log, so a failure here is logged and nothing else.
    async fn write_note(&self, core: &mut Core, note: Option<WorkLogged>) {
        let Some(note) = note else {
            return;
        };
        if let Err(e) = self.write_logged(core, &[note]).await {
            eprintln!("kbl-tracker: the note of a committed /decide was not written: {e}");
        }
    }

    /// The offset the next append is conditional on.
    fn next_offset(core: &Core) -> u64 {
        core.state.at.map_or(0, |a| a + 1).max(core.tail)
    }

    /// Writes `logged` in one conditional append at the next offsets, folding
    /// every record first on a copy of the state, so a refusal changes nothing.
    /// Offsets with no record that take the write's place are passed over.
    async fn write_logged(&self, core: &mut Core, logged: &[WorkLogged]) -> Result<u64, Error> {
        for _ in 1..WORK_WRITE_TRIES {
            if let Some(offset) = self.write_once(core, logged).await? {
                return Ok(offset);
            }
        }
        self.write_once(core, logged).await?.ok_or_else(moved_under)
    }

    /// One try at `write_logged`; `None` as for `append_once`.
    async fn write_once(
        &self,
        core: &mut Core,
        logged: &[WorkLogged],
    ) -> Result<Option<u64>, Error> {
        self.writable()?;
        let guess = Self::next_offset(core);
        let mut trial = core.state.clone();
        for (at, l) in (guess..).zip(logged) {
            trial
                .try_apply(at, l)
                .map_err(|why| refusal(&trial, why, l))?;
        }
        let applied = core.state.at;
        core.state = trial;
        let payloads: Vec<Vec<u8>> = logged.iter().map(WorkLogged::encode).collect();
        // A parked accept is looked for where its latest try was sent, which
        // is past the first when empty offsets refused that one.
        for u in core
            .unfinished
            .iter_mut()
            .filter(|u| u.accepted == payloads[0])
        {
            u.at = guess;
        }
        // As in `append`: a caller that drops this mid-write leaves the state stale.
        let mut unanswered = Unanswered {
            lease: &self.0.lease,
            armed: true,
        };
        let written = self
            .io(
                None,
                self.0.broker.publish_all_if(WORK_EVENTS, payloads, guess),
            )
            .await;
        unanswered.armed = false;
        match written {
            Ok(ConditionalWrite::Written { offset }) => {
                let last = offset + logged.len() as u64 - 1;
                core.tail = last + 1;
                for (at, l) in (offset..).zip(logged) {
                    core.recall
                        .remember(at, l, &core.state, &self.0.me, false, false);
                    if at < last {
                        if let Some(snap) = core.snap.as_mut() {
                            snap.carry(at, l);
                        }
                    } else {
                        self.note_landed(core, at, l);
                    }
                }
                Ok(Some(offset))
            }
            Ok(ConditionalWrite::Refused { .. }) => {
                self.lease().refused();
                if self.catch_up_past_blanks(core, applied, guess).await {
                    Ok(None)
                } else {
                    Err(moved_under())
                }
            }
            Err(e) => {
                self.lease().refused();
                Err(Error::Felix(e))
            }
        }
    }

    /// Finishes parked accepts for a call that has not taken the core lock,
    /// such as a read. What fails stays parked, and the call never sees it.
    pub(super) async fn finish_accepts(&self) {
        if !self.0.parked.load(Ordering::SeqCst) {
            return;
        }
        let mut core = self.0.core.lock().await;
        self.finish_parked(&mut core).await;
    }

    /// Writes the ruling of each parked accept whose `proposal_accepted` is
    /// on the log alone, under the caller's core lock and before its own
    /// write. Only on a state that matches the log; a failure here is not the
    /// caller's, so it is logged and the entry kept or dropped.
    pub(super) async fn finish_parked(&self, core: &mut Core) {
        if core.unfinished.is_empty() || self.writable().is_err() {
            return;
        }
        // Each entry leaves the list only once it is settled, so a caller
        // dropped at an await below loses none.
        let mut i = 0;
        while let Some(u) = core.unfinished.get(i).cloned() {
            match self.settle_accept(core, &u).await {
                Settled::Gone => {
                    core.unfinished.remove(i);
                }
                Settled::Kept => i += 1,
            }
        }
        self.0
            .parked
            .store(!core.unfinished.is_empty(), Ordering::SeqCst);
    }

    async fn settle_accept(&self, core: &mut Core, u: &Unfinished) -> Settled {
        let Some(f) = core.state.features.get(&u.feature) else {
            return Settled::Gone;
        };
        if f.reserved() != Some(u.proposal) {
            // Not yet written and nothing else at its offset: it may still land.
            let open = f.proposal(u.proposal).map(|p| p.state) == Some(ProposalState::Open);
            return if open && Self::next_offset(core) <= u.at {
                Settled::Kept
            } else {
                Settled::Gone
            };
        }
        // The reservation must be this accept's: another accept of the same
        // proposal, by another call or tracker, gets no ruling from here.
        let page = self
            .io(None, self.0.broker.read_page(WORK_EVENTS, u.at))
            .await;
        let ours = match page {
            Ok((records, _)) => records.iter().any(|(o, p)| *o == u.at && *p == u.accepted),
            Err(e) => {
                eprintln!("kbl-tracker: reading a lost accept back failed: {e:#}");
                return Settled::Kept;
            }
        };
        if !ours {
            return Settled::Gone;
        }
        match self
            .write_logged(core, std::slice::from_ref(&u.ruling))
            .await
        {
            Ok(_) => {
                self.write_note(core, u.then.clone()).await;
                Settled::Gone
            }
            Err(e @ (Error::Felix(_) | Error::Unavailable(_))) => {
                eprintln!("kbl-tracker: writing a lost accept's ruling failed: {e}");
                Settled::Kept
            }
            Err(e) => {
                eprintln!("kbl-tracker: the fold refused a lost accept's ruling: {e}");
                Settled::Gone
            }
        }
    }
}
