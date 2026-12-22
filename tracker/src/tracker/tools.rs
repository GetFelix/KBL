//! The work tools an agent calls beyond claiming: post, link, context,
//! progress, decide, record a step, edit, answer. Each appends one record
//! the fold accepts, attributed to the agent whose token made the call. The
//! tracker writes no text of its own.
//!
//! A refusal leaves no record, with two exceptions: a root that ran out of
//! budget is flagged (as for a claim), and the first time an attempt hits a
//! per-attempt cap the refusal is logged, so a looping agent cannot fill the
//! stream with refusals either.

use kbl_core::artifact::{ArtifactId, INLINE_LIMIT};
use kbl_core::content::Content;
use kbl_core::names::{AgentName, ItemId, Key};
use kbl_core::redact::redact;
use kbl_core::work::{
    Actor, DoneWhen, Evidence, FORMAT_V5, FORMAT_V6, FORMAT_V14, FORMAT_V18, FindingVerdict,
    MAX_ASK_OPTION_LEN, MAX_ASK_OPTIONS, MAX_ENV, MAX_FINDING_FILE, MAX_FINDING_TITLE, MAX_HEAD,
    MAX_PR_REF, MAX_REVERT_TEST, MAX_SCENARIO, MAX_VERDICT_WHY, MergeVerdict, NewPrerequisite,
    Phase, RefusalReason, RevertCheck, ReviewPass, Severity, Target, Then, ThreadKind, Unclear,
    Usage, WorkKind, WorkRecord,
};
use kbl_core::work_fold::{State, env_ok, sha_ok};
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};

use super::{Core, Error, TextRead, Tracker, Which, agent_key, holds, replay};
use crate::felix::Broker;

/// Longest title, command, file name or reason an agent may write.
const MAX_FIELD: usize = 4096;
const MAX_OPTIONS: usize = 16;
const MAX_EVIDENCE: usize = 32;
/// Dependencies and split titles one triage answer may carry.
const MAX_TRIAGE_LIST: usize = 8;
const MAX_SPLIT_TITLE: usize = 256;

/// What `work_post` creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Post {
    /// A child under the item the agent holds.
    Child(WorkKind),
    /// Out-of-scope work: a root once a person accepts it.
    Proposal,
}

impl Post {
    pub(crate) fn parse(s: &str) -> Result<Self, Error> {
        Ok(match s {
            "split" => Post::Child(WorkKind::Split),
            "augment" => Post::Child(WorkKind::Augment),
            "question" => Post::Child(WorkKind::Question),
            "test" => Post::Child(WorkKind::Test),
            "proposal" | "fix" => Post::Proposal,
            other => {
                return Err(Error::Invalid(format!(
                    "{other:?} is not a kind of work you can post: use split, augment, question, test, or proposal for work outside this item"
                )));
            }
        })
    }
}

/// The work another item has to wait for.
pub(crate) enum Prereq {
    /// A proposal to create in the target repo's Triage.
    New {
        target: Target,
        title: String,
        why: Content,
        evidence: Vec<Evidence>,
    },
    /// An item that exists already, if the agent's grants can see it.
    Existing(ItemId),
}

/// What a person's answer adds to its text.
#[derive(Default)]
pub(crate) struct Reply {
    /// One of the question's options.
    pub(crate) chosen: Option<String>,
    /// The work belongs in this repo: a prerequisite there, with this title,
    /// instead of resume work.
    pub(crate) moves_to: Option<(Target, String)>,
}

/// What a decision carries, as the agent wrote it.
pub(crate) struct Decide {
    pub(crate) phase: Phase,
    pub(crate) so_far: String,
    pub(crate) question: String,
    pub(crate) options: Vec<String>,
    pub(crate) chosen: String,
    pub(crate) why: String,
    pub(crate) commit: String,
    pub(crate) evidence: Vec<Evidence>,
    pub(crate) revert_check: Option<RevertCheck>,
    /// Chosen without asking a person, to be checked at handoff.
    pub(crate) assumed: bool,
}

/// One finding of a review, as the reviewer wrote it.
pub(crate) struct NewFinding {
    pub(crate) severity: Severity,
    pub(crate) file: String,
    pub(crate) line: u32,
    pub(crate) title: String,
    pub(crate) scenario: String,
    pub(crate) verdict: FindingVerdict,
}

impl<B: Broker> Tracker<B> {
    /// Creates a child under the item the agent holds, or a proposal. The same
    /// `key` again answers with the item the first call made.
    pub(crate) async fn post(
        &self,
        agent: &AgentName,
        parent: &ItemId,
        key: Key,
        kind: Post,
        title: String,
    ) -> Result<Value, Error> {
        field("title", &title)?;
        if title.is_empty() {
            return Err(Error::Invalid("a title is needed".into()));
        }
        self.begin().await?;
        let (work, parent_of) = match kind {
            Post::Child(w) => (w, Some(parent.clone())),
            Post::Proposal => (WorkKind::Fix, None),
        };
        // Proposals are keyed per agent, children per parent.
        let id = item_for(parent_of.as_ref(), kind, agent, &key);
        let reply = {
            let mut core = self.0.core.lock().await;
            held(&core, agent, parent)?;
            if let Some(existing) = core.state.items.get(&id) {
                if existing.work != work || existing.parent != parent_of {
                    return Err(Error::Refused {
                        why: "key_reused".into(),
                    });
                }
                // The stage and closure say whether the key hit a dead item.
                return Ok(json!({
                    "item": id, "created": false, "work": work,
                    "stage": core.state.stage(&id),
                    "closure": existing.closed,
                }));
            }
            if work == WorkKind::Fix && parent_of.is_none() {
                self.proposal_room(&mut core, agent, parent, "post").await?;
            }
            let record = WorkRecord::Proposed {
                item: id.clone(),
                parent: parent_of,
                key,
                work,
                title,
                review: None,
            };
            let offset = self
                .agent_append(&mut core, agent, parent, "post", record)
                .await?;
            json!({ "item": id, "created": true, "work": work, "offset": offset })
        };
        self.sync_ready().await;
        Ok(reply)
    }

    /// The held item cannot go on until work in another tree is done. The
    /// claim ends as blocked, which costs no try, and the item waits on the
    /// prerequisite. This is the one cross-tree link an agent may make, and
    /// only into a source and repo its grants name or those of its own tree.
    ///
    /// From a held triage item, the item under triage waits instead and the
    /// claim goes on, so the work is found before anyone builds.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn prerequisite(
        &self,
        agent: &AgentName,
        item: &ItemId,
        claim: Option<Which>,
        key: Key,
        which: Prereq,
        done_when: DoneWhen,
        usage: Vec<Usage>,
    ) -> Result<Value, Error> {
        let (prerequisite, new) = match which {
            Prereq::New {
                target,
                title,
                why,
                evidence,
            } => {
                field("title", &title)?;
                field("repo", &target.repo)?;
                field("source", &target.source)?;
                check_content("why", &why)?;
                check_evidence(&evidence)?;
                if title.is_empty() || target.repo.is_empty() || target.source.is_empty() {
                    return Err(Error::Invalid(
                        "a source, a repo and a title are needed".into(),
                    ));
                }
                let id = item_for(None, Post::Proposal, agent, &key);
                let new = NewPrerequisite {
                    target,
                    title,
                    why,
                    evidence,
                };
                (id, Some(new))
            }
            Prereq::Existing(id) => (id, None),
        };
        self.begin().await?;
        let created = new.is_some();
        {
            let mut core = self.0.core.lock().await;
            let under = core
                .state
                .items
                .get(item)
                .filter(|i| i.work == WorkKind::Triage)
                .and_then(|i| i.parent.clone());
            let waiter = under.as_ref().unwrap_or(item);
            let reply = |created| match &under {
                Some(target) => waiting(target, item, &prerequisite, created),
                None => json!({
                    "item": item, "status": "blocked",
                    "prerequisite": prerequisite, "created": created
                }),
            };
            let linked = core
                .state
                .edges
                .contains(&(waiter.clone(), prerequisite.clone()));
            if under.is_some() {
                // This claim goes on, so only its holder gets an answer.
                held(&core, agent, item)?;
            }
            if let Some(n) = &new {
                // A retry after the claim ended answers with what the first call made.
                if let Some(old) = core.state.items.get(&prerequisite) {
                    let same =
                        old.proposed_by_agent && old.target.as_ref() == Some(&n.target) && linked;
                    if !same {
                        return Err(Error::Refused {
                            why: "key_reused".into(),
                        });
                    }
                    // A triage holder's retry that changes `done_when` would otherwise look done.
                    let released = core
                        .state
                        .release_edges
                        .contains(&(waiter.clone(), prerequisite.clone()));
                    if under.is_some() && !asks_no_more(&core, released, done_when) {
                        return Err(Error::Invalid(format!(
                            "`done_when` differs from the first call; name {prerequisite} with `existing` to change it"
                        )));
                    }
                    return Ok(reply(false));
                }
            }
            let current = held(&core, agent, item);
            // A retry of the post that ended this attempt, after its answer was lost.
            if under.is_none()
                && current
                    .as_ref()
                    .map_or(true, |h| core.recall.other_claim(item, *h, claim))
                && let Some(r) = replay(&core, agent, item, claim, "prerequisite", reply(created))
            {
                return Ok(r);
            }
            current?;
            if under.is_some() {
                if &prerequisite == item {
                    return Err(Error::Invalid(format!(
                        "`existing` names {item}, the triage item itself"
                    )));
                }
                // The claim goes on, so a repeat would only use up a post.
                let released = core
                    .state
                    .release_edges
                    .contains(&(waiter.clone(), prerequisite.clone()));
                if linked && asks_no_more(&core, released, done_when) {
                    return Ok(reply(false));
                }
            }
            let allowed = self.visible_targets(&core, agent, item);
            let seen = match &new {
                Some(n) => allowed.contains(&n.target),
                None => visible(&core, &allowed, item, &prerequisite),
            };
            if !seen {
                // The same answer for an item that is missing and one the agent may not see.
                return Err(Error::Refused {
                    why: if new.is_some() {
                        "no_grant"
                    } else {
                        "unknown_item"
                    }
                    .into(),
                });
            }
            if new.is_some() {
                self.proposal_room(&mut core, agent, item, "prerequisite")
                    .await?;
            }
            if let Some(target) = &under {
                let attempt = held(&core, agent, item)?;
                let reply = reply(created);
                // Nothing is charged here: triage reports its cost when it completes.
                let record = WorkRecord::Prerequisite {
                    item: target.clone(),
                    attempt,
                    prerequisite,
                    key,
                    new,
                    done_when,
                    cost_micros: 0,
                    usage: Vec::new(),
                    floor_micros: 0,
                    triage: Some(item.clone()),
                };
                // Appended under the lock the caps were checked under: this
                // claim goes on, so a second call could otherwise race past them.
                self.agent_append(&mut core, agent, item, "prerequisite", record)
                    .await?;
                drop(core);
                // The item under triage is no longer Ready.
                self.sync_ready().await;
                return Ok(reply);
            }
        }
        let record = {
            let prerequisite = prerequisite.clone();
            let item = item.clone();
            move |attempt| WorkRecord::Prerequisite {
                item,
                attempt,
                prerequisite,
                key,
                new,
                done_when,
                cost_micros: 0,
                usage,
                floor_micros: self.floor(),
                triage: None,
            }
        };
        let reply = json!({
            "item": item, "status": "blocked",
            "prerequisite": prerequisite, "created": created
        });
        let result = self
            .finish(agent, item, claim, "prerequisite", false, record, reply)
            .await;
        if let Err(Error::Refused { why }) = &result {
            let mut core = self.0.core.lock().await;
            self.note_refusal(&mut core, agent, item, "prerequisite", why)
                .await;
        }
        result
    }

    /// The targets `agent` may reach from `item`: its grants and its own tree's target.
    fn visible_targets<'a>(
        &'a self,
        core: &'a Core,
        agent: &AgentName,
        item: &ItemId,
    ) -> BTreeSet<&'a Target> {
        let mut targets: BTreeSet<&Target> = self
            .0
            .settings
            .grants
            .get(Self::grant_name(&core.state, agent))
            .into_iter()
            .flatten()
            .collect();
        let own = core
            .state
            .items
            .get(item)
            .and_then(|i| core.state.items.get(&i.root))
            .and_then(|r| r.target.as_ref());
        targets.extend(own);
        targets
    }

    /// Adds the edge "`item` waits on `to`". Refused when it would close a cycle.
    pub(crate) async fn link(
        &self,
        agent: &AgentName,
        item: &ItemId,
        to: &ItemId,
    ) -> Result<Value, Error> {
        self.begin().await?;
        {
            let mut core = self.0.core.lock().await;
            // A replay would append a record that changes nothing.
            if core.state.edges.contains(&(item.clone(), to.clone())) {
                return Err(Error::Refused {
                    why: "already_linked".into(),
                });
            }
            let record = WorkRecord::Linked {
                item: item.clone(),
                to: to.clone(),
            };
            self.agent_append(&mut core, agent, item, "link", record)
                .await?;
        }
        self.sync_ready().await;
        Ok(json!({ "item": item, "waits_on": to }))
    }

    /// Writes a context entry; the same `entry` again replaces it.
    pub(crate) async fn context_add(
        &self,
        agent: &AgentName,
        item: &ItemId,
        entry: Key,
        text: Content,
    ) -> Result<Value, Error> {
        check_content("text", &text)?;
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        // Refused here, not in the fold: a log that holds such a replacement must
        // keep folding as it always has. Upstream text, the fold's own entries and
        // other people's notes stay as written.
        // From format 6 the `prerequisite` entry is the fold's alone: an agent
        // writing it would clear what marks the item as a prerequisite.
        let reserved = core.state.format() >= FORMAT_V6 && entry.as_str() == "prerequisite";
        if reserved
            || core.state.items.get(item).is_some_and(|it| {
                it.context.contains_key(&entry)
                    && it.context_agents.get(&entry) != Some(&agent_key(agent))
            })
        {
            return Err(Error::Refused {
                why: "not_your_entry".into(),
            });
        }
        let record = WorkRecord::Context {
            item: item.clone(),
            entry: entry.clone(),
            text,
        };
        let offset = self
            .agent_append(&mut core, agent, item, "context", record)
            .await?;
        Ok(json!({ "item": item, "entry": entry, "offset": offset }))
    }

    /// What an agent should know before it works on `item`: its context
    /// entries, and the notes people wrote for the attempt it is on. The agent
    /// must hold the item or its parent.
    pub(crate) async fn context_read(
        &self,
        agent: &AgentName,
        item: &ItemId,
    ) -> Result<Value, Error> {
        self.begin().await?;
        // Texts the cache let go are read with the lock dropped, then the whole
        // read is redone against the state as it is by then.
        let mut fetched: HashMap<u64, TextRead> = HashMap::new();
        loop {
            let mut core = self.0.core.lock().await;
            let it = core.state.items.get(item).ok_or_else(|| Error::Refused {
                why: "unknown_item".into(),
            })?;
            let parent_held = it
                .parent
                .as_ref()
                .and_then(|p| core.state.items.get(p))
                .is_some_and(|p| holds(p, agent));
            if !holds(it, agent) && !parent_held {
                return Err(Error::NotHeld(format!(
                    "you hold neither {item} nor its parent"
                )));
            }
            // What a verifier notes on its item stays its own: the root's
            // holder is the author the holdout scenarios are kept from.
            if it.verify.is_some() && !holds(it, agent) {
                return Err(Error::NotHeld(format!("you do not hold {item}")));
            }
            let attempt = it.hold.as_ref().map(|h| h.attempt);
            let offsets = match attempt {
                Some(a) => core.state.human_inputs_on_path(item, a),
                None => it.human_inputs.clone(),
            };
            // Ingest writes the issue and intake entries on the root, so a
            // triage or augment child reads its ancestors' entries too.
            let chain = core.state.ancestry(item);
            let mut context: Vec<(ItemId, Key, u64)> = Vec::new();
            // Root first, so the issue text comes before the item's own notes.
            for id in chain.iter().rev() {
                let i = &core.state.items[id];
                context.extend(i.context.iter().map(|(e, o)| (id.clone(), e.clone(), *o)));
            }
            let target = nearest_target(&core.state, item);
            // Agents' findings on the feature above, at most 100.
            let findings: Vec<(u32, u64)> = core
                .state
                .feature_of(item)
                .filter(|r| *r != item)
                .and_then(|r| core.state.features.get(r))
                .map(|f| {
                    let found = f.thread.iter().filter(|e| e.kind == ThreadKind::Finding);
                    found.map(|e| (e.n, e.at)).collect()
                })
                .unwrap_or_default();
            let mut texts: HashMap<u64, Option<Content>> = HashMap::new();
            let mut missing: Vec<u64> = Vec::new();
            for o in (context.iter().map(|(_, _, o)| o))
                .chain(&offsets)
                .chain(findings.iter().map(|(_, o)| o))
            {
                if let Some(t) = Self::cached_text(&mut core, *o) {
                    texts.insert(*o, Some(t));
                } else {
                    match fetched.get(o) {
                        Some(TextRead::Text(t)) => {
                            core.recall.texts.insert(*o, t.clone());
                            texts.insert(*o, Some(t.clone()));
                        }
                        Some(TextRead::NoText | TextRead::Gone) => {
                            texts.insert(*o, None);
                        }
                        None => missing.push(*o),
                    }
                }
            }
            if !missing.is_empty() {
                drop(core);
                fetched.extend(self.read_texts(&missing).await?);
                continue;
            }
            let mut entries: Vec<Value> = Vec::new();
            for (from, entry, offset) in context {
                let text = texts.get(&offset).cloned().flatten();
                entries
                    .push(json!({ "from": from, "entry": entry, "offset": offset, "text": text }));
            }
            let mut notes: Vec<Value> = Vec::new();
            for o in &offsets {
                let text = texts.get(o).cloned().flatten();
                notes.push(json!({ "offset": o, "text": text }));
            }
            let findings: Vec<Value> = findings
                .iter()
                .map(|(n, o)| json!({ "n": n, "text": texts.get(o).cloned().flatten() }))
                .collect();
            let it = &core.state.items[item];
            // What the item waited on, so a resumed claim knows what landed and where.
            let waited: Vec<Value> = core
                .state
                .edges
                .iter()
                .filter(|(a, _)| a == item)
                .filter_map(|(_, b)| core.state.items.get(b))
                .map(|p| {
                    json!({
                        "item": p.id,
                        "title": p.title,
                        "repo": p.target.as_ref().map(|t| &t.repo),
                        "stage": core.state.stage(&p.id),
                        "pr": p.pr,
                        "release": p.release,
                    })
                })
                .collect();
            let mut out = json!({
                "item": item,
                "title": it.title,
                "work": it.work,
                "parent": it.parent,
                "target": target,
                "context": entries,
                "notes": notes,
                "findings": findings,
                "open_question": it.open_question,
                "prerequisites": waited,
            });
            // A check review reads the request for one concern: the check's
            // text and the changed paths it matched.
            if let Some(c) = &it.check {
                out["check"] = json!(c);
            }
            // A select review reads the branches the contenders pushed; a
            // contender learns it opens no request; a root tried by
            // contenders starts from the branch that was picked.
            if it
                .review
                .as_ref()
                .is_some_and(|r| r.pass == ReviewPass::Select)
            {
                let tried: Vec<Value> = it
                    .parent
                    .as_ref()
                    .map(|root| core.state.contenders_of(root))
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|c| core.state.items.get(c))
                    .map(|c| {
                        json!({
                            "item": c.id,
                            "contender": c.contender,
                            "branch": c.branch,
                            "closed": c.closed,
                        })
                    })
                    .collect();
                out["contenders"] = json!(tried);
            }
            if let Some(k) = it.contender {
                out["contender"] = json!(k);
            }
            if let Some(sel) = &it.selection {
                out["selection"] = json!(sel);
            }
            // What agents in the tree chose without asking, for whoever picks
            // the work up next and for the reviewer, who checks each one.
            if let Some(r) = core.state.items.get(&it.root)
                && r.assumed_total > 0
            {
                out["assumptions"] = json!(r.assumptions);
                out["assumed_total"] = json!(r.assumed_total);
            }
            super::rulings_said(&core.state, item, &mut out, false);
            drop(core);
            // The part of the repo's map the work is in, read with no lock held.
            if let Some(slice) = self.architecture_slice(item).await {
                out["architecture"] = slice.to_json();
            }
            return Ok(out);
        }
    }

    /// The rules in effect for an item the agent holds. Read-only.
    pub(crate) async fn rules_read(
        &self,
        agent: &AgentName,
        item: &ItemId,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let it = core.state.items.get(item).ok_or_else(|| Error::Refused {
            why: "unknown_item".into(),
        })?;
        if !holds(it, agent) {
            return Err(Error::NotHeld(format!("you do not hold {item}")));
        }
        Ok(json!({ "item": item, "rules": core.state.rules_for(item) }))
    }

    /// Asks a person a question; the item waits in Needs you until one answers.
    ///
    /// `options` are choices a person can pick; they may always type something
    /// else. `default` is the option taken when they answer without choosing.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn ask(
        &self,
        agent: &AgentName,
        item: &ItemId,
        which: Option<Which>,
        text: Content,
        options: Vec<String>,
        default: Option<String>,
        usage: Vec<Usage>,
    ) -> Result<Value, Error> {
        check_content("text", &text)?;
        check_options(&options, default.as_deref())?;
        // From format 14 the question ends the hold, so the delivery is settled
        // like a release's; `finish` answers whether the claim goes on.
        self.finish(
            agent,
            item,
            which,
            "question",
            true,
            |attempt| WorkRecord::Question {
                item: item.clone(),
                attempt,
                text,
                options,
                default,
                cost_micros: 0,
                usage,
                floor_micros: self.floor(),
            },
            json!({ "item": item, "status": "waiting" }),
        )
        .await
    }

    /// Records a plan, a branch or a PR on the item the agent holds.
    pub(crate) async fn progress(
        &self,
        agent: &AgentName,
        item: &ItemId,
        note: Content,
        branch: Option<String>,
        pr: Option<String>,
    ) -> Result<Value, Error> {
        check_content("note", &note)?;
        for (name, v) in [("branch", &branch), ("pr", &pr)] {
            if let Some(v) = v {
                field(name, v)?;
            }
        }
        if let (Some(pr), Some(p)) = (&pr, self.project_of_worker(agent).await)
            && !pr_in(pr, &p)
        {
            return Err(Error::Refused {
                why: format!(
                    "pr_outside_project: this worker's pull requests go to {}; name one as owner/name#number",
                    p.repo
                ),
            });
        }
        self.held_write(agent, item, "progress", |attempt| WorkRecord::Progress {
            item: item.clone(),
            attempt,
            note,
            branch,
            pr,
        })
        .await
    }

    /// Records a decision. The reply's `offset` is what an edit cites, and what
    /// a person forks from.
    pub(crate) async fn decide(
        &self,
        agent: &AgentName,
        item: &ItemId,
        d: Decide,
    ) -> Result<Value, Error> {
        for (name, v) in [
            ("so_far", &d.so_far),
            ("question", &d.question),
            ("chosen", &d.chosen),
            ("why", &d.why),
            ("commit", &d.commit),
        ] {
            field(name, v)?;
        }
        if d.why.is_empty() {
            return Err(Error::Invalid("why is needed".into()));
        }
        if d.options.len() > MAX_OPTIONS {
            return Err(Error::Invalid(format!("at most {MAX_OPTIONS} options")));
        }
        for o in &d.options {
            field("option", o)?;
        }
        check_evidence(&d.evidence)?;
        if let Some(c) = &d.revert_check {
            if c.test.is_empty() {
                return Err(Error::Invalid("a revert check names its test".into()));
            }
            if c.test.len() > MAX_REVERT_TEST {
                return Err(Error::Invalid(format!(
                    "the test name is {} bytes; at most {MAX_REVERT_TEST}",
                    c.test.len()
                )));
            }
        }
        self.held_write(agent, item, "decide", |attempt| WorkRecord::Decision {
            item: item.clone(),
            attempt,
            phase: d.phase,
            so_far: d.so_far,
            question: d.question,
            options: d.options,
            chosen: d.chosen,
            why: d.why,
            commit: d.commit,
            evidence: d.evidence,
            revert_check: d.revert_check,
            assumed: d.assumed,
        })
        .await
    }

    /// Records one finding of the review the agent holds. A `fix` becomes a
    /// child of the request's root and a `defer` a proposal, both made by the fold.
    pub(crate) async fn finding(
        &self,
        agent: &AgentName,
        item: &ItemId,
        f: NewFinding,
    ) -> Result<Value, Error> {
        bounded("file", &f.file, MAX_FINDING_FILE)?;
        bounded("title", &f.title, MAX_FINDING_TITLE)?;
        bounded("scenario", &f.scenario, MAX_SCENARIO)?;
        if f.line == 0 {
            return Err(Error::Invalid("a finding names a line, from 1".into()));
        }
        if f.verdict == FindingVerdict::Defer {
            let mut core = self.0.core.lock().await;
            held(&core, agent, item)?;
            self.proposal_room(&mut core, agent, item, "finding")
                .await?;
        }
        let reply = self
            .held_write(agent, item, "finding", |attempt| WorkRecord::Finding {
                item: item.clone(),
                attempt,
                severity: f.severity,
                file: f.file,
                line: f.line,
                title: f.title,
                scenario: f.scenario,
                verdict: f.verdict,
            })
            .await?;
        // A fix or a deferred proposal may be ready or waiting for a person.
        self.sync_ready().await;
        Ok(reply)
    }

    /// Records how the final review ends, on the head commit it read: the
    /// one given, or the one CI last settled on. A person merges.
    pub(crate) async fn review_verdict(
        &self,
        agent: &AgentName,
        item: &ItemId,
        verdict: MergeVerdict,
        why: String,
        head: Option<String>,
    ) -> Result<Value, Error> {
        bounded("why", &why, MAX_VERDICT_WHY)?;
        if let Some(h) = &head {
            bounded("head", h, MAX_HEAD)?;
        }
        self.held_write(agent, item, "review_verdict", |attempt| {
            WorkRecord::ReviewVerdict {
                item: item.clone(),
                attempt,
                verdict,
                why,
                head,
            }
        })
        .await
    }

    /// Records which contender the select review the agent holds picks:
    /// the root goes on from the branch it pushed.
    pub(crate) async fn select(
        &self,
        agent: &AgentName,
        item: &ItemId,
        winner: ItemId,
        why: String,
    ) -> Result<Value, Error> {
        bounded("why", &why, MAX_VERDICT_WHY)?;
        self.held_write(agent, item, "selected", |attempt| WorkRecord::Selected {
            item: item.clone(),
            attempt,
            winner,
            why,
        })
        .await
    }

    /// Records the answer of the triage item the agent holds: a proposal for
    /// the item it triages. A person accepts or edits it; nothing is accepted here.
    pub(crate) async fn triage(
        &self,
        agent: &AgentName,
        item: &ItemId,
        answer: TriageAnswer,
    ) -> Result<Value, Error> {
        let TriageAnswer {
            tier,
            why,
            duplicate_of,
            unclear,
            depends_on,
            related,
            split,
            item_type,
            area,
            size,
            needs,
        } = answer;
        bounded("why", &why, MAX_FIELD)?;
        check_needs(needs.as_deref())?;
        // Compared with the standing answer, which was stored redacted.
        let why = redact(&why).into_owned();
        triage_lists(&depends_on, &related, &split)?;
        self.begin().await?;

        let reply = {
            let mut core = self.0.core.lock().await;
            let attempt = held(&core, agent, item)?;
            if !related.is_empty() && core.state.format() < FORMAT_V18 {
                return Err(Error::Refused {
                    why: "needs_format_18".into(),
                });
            }
            let target = core
                .state
                .items
                .get(item)
                .filter(|i| i.work == WorkKind::Triage)
                .and_then(|i| i.parent.clone())
                .ok_or_else(|| Error::Invalid(format!("{item} is not a triage item")))?;
            // A missing item and one outside the agent's grants get the same refusal.
            let allowed = self.visible_targets(&core, agent, item);
            if let Some(d) = &duplicate_of
                && (d == &target || !visible(&core, &allowed, item, d))
            {
                return Err(Error::Invalid(format!(
                    "duplicate_of names {d}, which is not another item"
                )));
            }
            for d in &depends_on {
                if d == &target || d == item || !visible(&core, &allowed, item, d) {
                    return Err(Error::Invalid(format!(
                        "depends_on names {d}, which is not another item"
                    )));
                }
            }
            for d in &related {
                if d == &target
                    || d == item
                    || depends_on.contains(d)
                    || !visible(&core, &allowed, item, d)
                {
                    return Err(Error::Invalid(format!(
                        "related names {d}, which is not another item (or is also in depends_on)"
                    )));
                }
            }
            // The same answer again is a retry, not a new record.
            let standing = core
                .state
                .items
                .get(&target)
                .and_then(|i| i.proposal.as_ref());
            if let Some(p) = standing
                && p.by.as_ref() == Some(&agent_key(agent))
                && (p.tier, &p.why, &p.duplicate_of, p.unclear)
                    == (tier, &why, &duplicate_of, unclear)
                // After a person adjusted the lists, the agent's own repeat is still a retry.
                && (p.edited
                    || (&p.depends_on, &p.related, &p.split) == (&depends_on, &related, &split))
                && same_class(&core, &target, [&item_type, &area, &size])
                && same_needs(&core, &target, &needs)
            {
                return Ok(
                    json!({ "item": item, "attempt": attempt, "triaged": target, "offset": p.at }),
                );
            }
            if core.state.triage_full(item, attempt) {
                let why = "limit_reached".to_owned();
                self.note_refusal(&mut core, agent, item, "triage", &why)
                    .await;
                return Err(Error::Refused { why });
            }
            let record = WorkRecord::Triaged {
                item: target.clone(),
                tier,
                why,
                duplicate_of,
                unclear,
                depends_on,
                related,
                split,
                item_type,
                area,
                size,
                needs,
            };
            let offset = self
                .agent_append(&mut core, agent, item, "triage", record)
                .await?;
            json!({ "item": item, "attempt": attempt, "triaged": target, "offset": offset })
        };
        // An unclear answer takes its item out of Ready.
        self.sync_ready().await;
        Ok(reply)
    }

    /// Records a command the agent ran: what it was, its exit code, its output.
    pub(crate) async fn record_step(
        &self,
        agent: &AgentName,
        item: &ItemId,
        command: String,
        exit_code: i32,
        output: Content,
    ) -> Result<Value, Error> {
        field("command", &command)?;
        check_content("output", &output)?;
        self.held_write(agent, item, "record_step", |attempt| WorkRecord::Step {
            item: item.clone(),
            attempt,
            command,
            exit_code,
            output,
        })
        .await
    }

    /// Records a code change and the decision it carries out.
    pub(crate) async fn edit(
        &self,
        agent: &AgentName,
        item: &ItemId,
        file: String,
        hunk: Content,
        decision: u64,
    ) -> Result<Value, Error> {
        field("file", &file)?;
        check_content("hunk", &hunk)?;
        self.held_write(agent, item, "edit", |attempt| WorkRecord::Edit {
            item: item.clone(),
            attempt,
            file,
            hunk,
            decision,
        })
        .await
    }

    /// Answers the open question on `item`, as the agent holding a question
    /// item under it.
    pub(crate) async fn answer(
        &self,
        agent: &AgentName,
        item: &ItemId,
        question: u64,
        text: Content,
        evidence: Vec<Evidence>,
        chosen: Option<String>,
    ) -> Result<Value, Error> {
        check_content("text", &text)?;
        check_evidence(&evidence)?;
        check_answered(&text, chosen.as_deref())?;
        self.begin().await?;
        let offset = {
            let mut core = self.0.core.lock().await;
            // An agent's answer never moves work to another repo.
            let record = WorkRecord::Answer {
                item: item.clone(),
                question,
                text,
                evidence,
                chosen,
                then: Some(Then::Resume),
            };
            self.agent_append(&mut core, agent, item, "answer", record)
                .await?
        };
        self.sync_ready().await;
        Ok(json!({ "item": item, "offset": offset }))
    }

    /// A person answers a question an agent asked, or one asked of the item.
    /// `question` defaults to the open one.
    pub(crate) async fn person_answer(
        &self,
        person: Key,
        item: &ItemId,
        question: Option<u64>,
        text: Content,
        evidence: Vec<Evidence>,
        reply: Reply,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let (question, default, resume) = {
            let core = self.0.core.lock().await;
            let it = core.state.items.get(item);
            let question = question
                .or_else(|| it.and_then(|i| i.open_question))
                .ok_or_else(|| Error::Refused {
                    why: "no_open_question".into(),
                })?;
            let default = it
                .filter(|i| i.open_question == Some(question))
                .and_then(|i| i.ask.as_ref())
                .and_then(|a| a.default.clone());
            // From format 14 the asker let go when it asked: the item itself
            // goes back to Ready with the answer, instead of a resume item.
            let resume = core.state.format() < FORMAT_V14 || it.is_none_or(|i| i.hold.is_some());
            (question, default, resume)
        };
        // Answering without choosing or typing takes the question's default.
        let chosen = reply.chosen.or_else(|| {
            matches!(&text, Content::Text(t) if t.is_empty())
                .then_some(default)
                .flatten()
        });
        check_answered(&text, chosen.as_deref())?;
        let then = match reply.moves_to {
            Some((target, title)) => Some(Then::Prerequisite { target, title }),
            None => resume.then_some(Then::Resume),
        };
        let mut record = WorkRecord::Answer {
            item: item.clone(),
            question,
            text,
            evidence,
            chosen,
            then,
        };
        // People paste tokens too. `chosen` is cut the same way the options were.
        kbl_core::redact::redact_record(&mut record);
        self.person_record(person, record).await
    }

    /// Writes a record that names the attempt the agent is on, found from the log.
    pub(super) async fn held_write(
        &self,
        agent: &AgentName,
        item: &ItemId,
        op: &str,
        record: impl FnOnce(u32) -> WorkRecord,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        let attempt = held(&core, agent, item)?;
        let offset = self
            .agent_append(&mut core, agent, item, op, record(attempt))
            .await?;
        let mut reply = json!({ "item": item, "attempt": attempt, "offset": offset });
        super::rulings_said(&core.state, item, &mut reply, false);
        Ok(reply)
    }

    /// Appends as the agent. A root out of budget is flagged, and the first cap
    /// an attempt hits is logged.
    pub(super) async fn agent_append(
        &self,
        core: &mut Core,
        agent: &AgentName,
        item: &ItemId,
        op: &str,
        record: WorkRecord,
    ) -> Result<u64, Error> {
        let result = self
            .append(core, Actor::Agent, agent_key(agent), record)
            .await;
        if let Err(Error::Refused { why }) = &result {
            self.note_refusal(core, agent, item, op, why).await;
        }
        result
    }

    /// Refuses a proposal when the agent has as many waiting for a person as
    /// it may, from `held`'s root or in all, or when the proposals waiting
    /// from the root already fill what is left of its work budget.
    async fn proposal_room(
        &self,
        core: &mut Core,
        agent: &AgentName,
        held: &ItemId,
        op: &str,
    ) -> Result<(), Error> {
        let Some(root) = core.state.items.get(held).map(|i| i.root.clone()) else {
            return Ok(());
        };
        let why = if core.state.proposals_full(&agent_key(agent), &root) {
            "limit_reached"
        } else if core.state.proposals_exceed_budget(&root) {
            "over_budget"
        } else {
            return Ok(());
        }
        .to_owned();
        self.note_refusal(core, agent, held, op, &why).await;
        Err(Error::Refused { why })
    }

    /// Logs the refusals the stream should show: a root out of budget, and the
    /// first cap an attempt hits.
    async fn note_refusal(
        &self,
        core: &mut Core,
        agent: &AgentName,
        item: &ItemId,
        op: &str,
        why: &str,
    ) {
        match why {
            "over_budget" | "too_deep" => self.log_over_budget(core, item).await,
            "limit_reached" => {
                let held = core.state.held_by(agent.as_str());
                let logged = held.as_ref().is_none_or(|(i, attempt)| {
                    core.state
                        .items
                        .get(i)
                        .and_then(|it| it.paths.iter().find(|p| p.attempt == *attempt))
                        .is_none_or(|p| p.capped)
                });
                if let (false, Some((held, _))) = (logged, held) {
                    let refusal = WorkRecord::Refused {
                        item: Some(held),
                        op: op.to_owned(),
                        reason: RefusalReason::Limit,
                    };
                    let _ = self
                        .append(core, Actor::Tracker, self.0.me.clone(), refusal)
                        .await;
                }
            }
            _ => {}
        }
    }
}

/// The answer to a prerequisite posted from triage: `target` waits and the claim stands.
fn waiting(target: &ItemId, triage: &ItemId, prerequisite: &ItemId, created: bool) -> Value {
    json!({
        "item": target, "status": "waiting", "claim": "held",
        "triage": triage, "prerequisite": prerequisite, "created": created
    })
}

/// Whether `other` is in `item`'s tree or in a repo the agent may reach.
fn visible(core: &Core, allowed: &BTreeSet<&Target>, item: &ItemId, other: &ItemId) -> bool {
    core.state.items.get(other).is_some_and(|p| {
        let own = core.state.items.get(item).map(|i| &i.root) == Some(&p.root);
        let target = core
            .state
            .items
            .get(&p.root)
            .and_then(|r| r.target.as_ref());
        own || target.is_some_and(|t| allowed.contains(t))
    })
}

/// Whether a prerequisite asking `done_when` on a link that waits for a release
/// (`released`) or only a merge would change nothing. From format 5 the fold
/// keeps the stricter ask.
fn asks_no_more(core: &Core, released: bool, done_when: DoneWhen) -> bool {
    let wants = done_when == DoneWhen::Released;
    released == wants || (released && core.state.format() >= FORMAT_V5)
}

/// The attempt `agent` holds `item` on, from the log.
pub(super) fn held(core: &Core, agent: &AgentName, item: &ItemId) -> Result<u32, Error> {
    core.state
        .items
        .get(item)
        .filter(|i| holds(i, agent))
        .and_then(|i| i.hold.as_ref())
        .map(|h| h.attempt)
        .ok_or_else(|| Error::NotHeld(format!("you do not hold {item}")))
}

/// The id a keyed post gets, the same on every retry. Children are keyed by
/// parent, proposals by the agent that found them.
fn item_for(parent: Option<&ItemId>, kind: Post, agent: &AgentName, key: &Key) -> ItemId {
    let scope = match (kind, parent) {
        (Post::Child(_), Some(p)) => format!("c:{p}"),
        _ => format!("p:{agent}"),
    };
    let hash = ArtifactId::of(format!("{scope}\n{key}").as_bytes());
    // 20 characters of the hash: wide enough that a collision is not a concern.
    ItemId::new(format!("w{}", &hash.as_str()[2..22])).expect("hash characters are valid")
}

fn check_options(options: &[String], default: Option<&str>) -> Result<(), Error> {
    if options.len() > MAX_ASK_OPTIONS {
        return Err(Error::Invalid(format!("at most {MAX_ASK_OPTIONS} options")));
    }
    for (i, o) in options.iter().enumerate() {
        if o.is_empty() || options[..i].contains(o) {
            return Err(Error::Invalid(
                "options must be non-empty and different".into(),
            ));
        }
        if o.len() > MAX_ASK_OPTION_LEN {
            return Err(Error::Invalid(format!(
                "an option is {} bytes; at most {MAX_ASK_OPTION_LEN}",
                o.len()
            )));
        }
    }
    if default.is_some_and(|d| !options.iter().any(|o| o == d)) {
        return Err(Error::Invalid(
            "the default must be one of the options".into(),
        ));
    }
    Ok(())
}

/// An answer picks an option or says something, one of the two.
fn check_answered(text: &Content, chosen: Option<&str>) -> Result<(), Error> {
    let empty = matches!(text, Content::Text(t) if t.is_empty());
    if chosen.is_none() == empty {
        return Err(Error::Invalid(
            "answer with one of the options or with text, not both".into(),
        ));
    }
    Ok(())
}

fn check_evidence(evidence: &[Evidence]) -> Result<(), Error> {
    if evidence.len() > MAX_EVIDENCE {
        return Err(Error::Invalid(format!(
            "at most {MAX_EVIDENCE} evidence entries"
        )));
    }
    for e in evidence {
        field("evidence stream", &e.stream)?;
    }
    Ok(())
}

/// What an agent proposes for the item under triage.
#[derive(Clone)]
pub(crate) struct TriageAnswer {
    pub(crate) tier: u8,
    pub(crate) why: String,
    pub(crate) duplicate_of: Option<ItemId>,
    pub(crate) unclear: Option<Unclear>,
    pub(crate) depends_on: Vec<ItemId>,
    pub(crate) related: Vec<ItemId>,
    pub(crate) split: Vec<String>,
    /// Classification from the team's vocabulary.
    pub(crate) item_type: Option<String>,
    pub(crate) area: Option<String>,
    pub(crate) size: Option<String>,
    /// What the work needs, from the vocabulary's `needs`.
    pub(crate) needs: Option<Vec<String>>,
}

/// Whether the needs an answer repeats are the ones already standing on
/// `target`, by triage or a person. Needs it leaves out are no change.
fn same_needs(core: &Core, target: &ItemId, new: &Option<Vec<String>>) -> bool {
    let Some(new) = new else { return true };
    let Some(it) = core.state.items.get(target) else {
        return false;
    };
    let stand = it.class.needs.as_ref();
    match stand {
        None => new.is_empty(),
        Some(n) if n.by == kbl_core::work_fold::ClassBy::Person => true,
        Some(n) => {
            n.by == kbl_core::work_fold::ClassBy::Triage
                && n.values.len() == new.len()
                && new
                    .iter()
                    .all(|v| n.values.iter().any(|h| h.eq_ignore_ascii_case(v)))
        }
    }
}

/// Whether the values an answer repeats are the ones triage already set on
/// `target`. A value it leaves out is no change.
fn same_class(core: &Core, target: &ItemId, new: [&Option<String>; 3]) -> bool {
    let Some(it) = core.state.items.get(target) else {
        return false;
    };
    let have = [&it.class.item_type, &it.class.area, &it.class.size];
    new.iter().zip(have).all(|(n, h)| {
        n.as_ref().is_none_or(|n| {
            h.as_ref().is_some_and(|h| {
                // A person's value stands whatever the answer says, so a repeat is still a repeat.
                h.by == kbl_core::work_fold::ClassBy::Person
                    || (h.by == kbl_core::work_fold::ClassBy::Triage
                        && h.value.eq_ignore_ascii_case(n))
            })
        })
    })
}

/// The dependencies and split titles of a triage answer: few, distinct, short.
fn triage_lists(depends_on: &[ItemId], related: &[ItemId], split: &[String]) -> Result<(), Error> {
    if depends_on.len() > MAX_TRIAGE_LIST
        || related.len() > MAX_TRIAGE_LIST
        || split.len() > MAX_TRIAGE_LIST
    {
        return Err(Error::Invalid(format!(
            "at most {MAX_TRIAGE_LIST} dependencies and {MAX_TRIAGE_LIST} split titles"
        )));
    }
    let distinct: BTreeSet<_> = depends_on.iter().collect();
    if distinct.len() != depends_on.len() {
        return Err(Error::Invalid("depends_on repeats an item".into()));
    }
    let distinct: BTreeSet<_> = related.iter().collect();
    if distinct.len() != related.len() {
        return Err(Error::Invalid("related repeats an item".into()));
    }
    for title in split {
        bounded("split title", title, MAX_SPLIT_TITLE)?;
    }
    Ok(())
}

/// A required text no longer than `max` bytes.
pub(super) fn bounded(name: &str, value: &str, max: usize) -> Result<(), Error> {
    if value.is_empty() {
        return Err(Error::Invalid(format!("{name} is needed")));
    }
    if value.len() > max {
        return Err(Error::Invalid(format!(
            "{name} is {} bytes; at most {max}",
            value.len()
        )));
    }
    Ok(())
}

fn check_jobs(jobs: &[String]) -> Result<(), Error> {
    if jobs.len() > kbl_core::work::MAX_FAILED_JOBS {
        return Err(Error::Invalid(format!(
            "at most {} jobs",
            kbl_core::work::MAX_FAILED_JOBS
        )));
    }
    jobs.iter()
        .try_for_each(|j| bounded("a job", j, kbl_core::work::MAX_CHECK_NAME))
}

fn field(name: &str, value: &str) -> Result<(), Error> {
    if value.len() > MAX_FIELD {
        return Err(Error::Invalid(format!(
            "{name} is {} bytes; at most {MAX_FIELD}",
            value.len()
        )));
    }
    Ok(())
}

/// Inline text stays under the record limit; anything bigger is an artifact
/// the caller stored first.
fn check_content(name: &str, content: &Content) -> Result<(), Error> {
    match content {
        Content::Text(t) if t.len() > INLINE_LIMIT => Err(Error::Invalid(format!(
            "{name} is {} bytes; over {INLINE_LIMIT} it must be an artifact: store it and pass its id",
            t.len()
        ))),
        _ => Ok(()),
    }
}

/// The size rules for any record a caller writes.
pub(super) fn check_sizes(record: &WorkRecord) -> Result<(), Error> {
    match record {
        WorkRecord::Answer {
            text,
            evidence,
            chosen,
            then,
            ..
        } => {
            check_content("text", text)?;
            check_evidence(evidence)?;
            if let Some(c) = chosen {
                field("chosen", c)?;
            }
            if let Some(Then::Prerequisite { target, title }) = then {
                field("title", title)?;
                field("target source", &target.source)?;
                field("target repo", &target.repo)?;
                if title.is_empty() || target.source.is_empty() || target.repo.is_empty() {
                    return Err(Error::Invalid("a target and a title are needed".into()));
                }
            }
            Ok(())
        }
        WorkRecord::Question {
            text,
            options,
            default,
            ..
        } => {
            check_content("text", text)?;
            check_options(options, default.as_deref())
        }
        WorkRecord::Context { text, .. }
        | WorkRecord::HumanInput { text, .. }
        | WorkRecord::Steered { text, .. } => check_content("text", text),
        WorkRecord::FixAsked { note, .. } => {
            note.as_ref().map_or(Ok(()), |n| check_content("note", n))
        }
        WorkRecord::MainFixAsked { target, note } => {
            bounded("source", &target.source, kbl_core::work::MAX_PR_REF)?;
            bounded("repo", &target.repo, kbl_core::work::MAX_PR_REF)?;
            note.as_ref().map_or(Ok(()), |n| check_content("note", n))
        }
        WorkRecord::Edited {
            title,
            depends_on,
            split,
            labels,
            milestone,
            needs,
            ..
        } => {
            upstream_facts(labels.as_ref(), milestone.as_deref())?;
            check_needs(needs.as_deref())?;
            if let Some(title) = title {
                field("title", title)?;
                if title.is_empty() {
                    return Err(Error::Invalid("a title is needed".into()));
                }
            }
            // A person's advice is held to the bounds of triage's own.
            triage_lists(
                depends_on.as_deref().unwrap_or_default(),
                &[],
                split.as_deref().unwrap_or_default(),
            )
        }
        WorkRecord::ResourceLifted { resource } => field("resource", resource),
        // Bounded before the fold, so an oversized list is never walked.
        WorkRecord::SpecPublished { commit, covers, .. }
            if commit.len() > kbl_core::work::MAX_COMMIT
                || covers.len() > kbl_core::work::MAX_COVERS =>
        {
            Err(Error::Invalid(format!(
                "a commit of at most {} bytes and at most {} covers, not {} bytes and {}",
                kbl_core::work::MAX_COMMIT,
                kbl_core::work::MAX_COVERS,
                commit.len(),
                covers.len()
            )))
        }
        // Bounded before the fold, which also bounds them, so no route reaches it with more.
        WorkRecord::RulingProposed {
            title,
            text,
            source,
            section,
            ..
        } => {
            bounded("title", title, kbl_core::work::MAX_RULING_TITLE)?;
            bounded("text", text, kbl_core::work::MAX_RULING_TEXT)?;
            if let Some(section) = section {
                bounded("section", section, kbl_core::work::MAX_SECTION)?;
            }
            // Upstream's strings are bounded here, before the fold reads them.
            if let Some(kbl_core::work::Source::Upstream {
                source,
                repo,
                issue,
                comment,
                author,
                url,
                digest,
                marked_by,
            }) = source
            {
                use kbl_core::work::{MAX_FEATURE_FIELD, MAX_UPSTREAM_NAME, MAX_UPSTREAM_URL};
                bounded("source", source, MAX_FEATURE_FIELD)?;
                bounded("repo", repo, MAX_FEATURE_FIELD)?;
                bounded("issue", issue, MAX_FEATURE_FIELD)?;
                bounded("comment", comment, MAX_UPSTREAM_NAME)?;
                bounded("author", author, MAX_UPSTREAM_NAME)?;
                bounded("url", url, MAX_UPSTREAM_URL)?;
                bounded("digest", digest, MAX_UPSTREAM_NAME)?;
                if marked_by.len() > MAX_UPSTREAM_NAME {
                    return Err(Error::Invalid("marked_by is too long".into()));
                }
            }
            Ok(())
        }
        // Bounded before the fold, so a long list or string is never walked.
        WorkRecord::DocLinked {
            repo, path, title, ..
        } => {
            bounded("repo", repo, kbl_core::work::MAX_DOC_FIELD)?;
            bounded("path", path, kbl_core::work::MAX_DOC_FIELD)?;
            bounded("title", title, kbl_core::work::MAX_DOC_TITLE)
        }
        WorkRecord::ItemDocLinked {
            section: Some(section),
            ..
        } => bounded("section", section, kbl_core::work::MAX_SECTION),
        WorkRecord::EdgeAdded { why, .. } if why.len() > kbl_core::work::MAX_EDGE_WHY => {
            Err(Error::Invalid(format!(
                "a reason of at most {} bytes",
                kbl_core::work::MAX_EDGE_WHY
            )))
        }
        WorkRecord::DocPrRead { pr, merged, .. } => {
            bounded("pr", pr, kbl_core::work::MAX_SAVE_PR)?;
            match merged {
                Some(c) => bounded("merged", c, kbl_core::work::MAX_COMMIT),
                None => Ok(()),
            }
        }
        WorkRecord::DocRead {
            commit,
            digest,
            summary,
            ..
        } => {
            bounded("commit", commit, kbl_core::work::MAX_COMMIT)?;
            if let Some(digest) = digest {
                bounded("digest", digest, kbl_core::work::MAX_UPSTREAM_NAME)?;
            }
            if summary.as_ref().is_some_and(|s| !s.within_caps()) {
                return Err(Error::Invalid(
                    "a summary within the caps of a doc read".into(),
                ));
            }
            Ok(())
        }
        WorkRecord::DocSaveRequested { base, digest, .. } => {
            bounded("base", base, kbl_core::work::MAX_COMMIT)?;
            bounded("digest", digest, kbl_core::work::MAX_UPSTREAM_NAME)
        }
        WorkRecord::ItemCodeLinked { repo, symbol, .. }
        | WorkRecord::ItemCodeUnlinked { repo, symbol, .. } => {
            bounded("repo", repo, kbl_core::work::MAX_DOC_FIELD)?;
            bounded("symbol", symbol, kbl_core::work::MAX_SYMBOL)
        }
        WorkRecord::CodeIndexRead {
            repo,
            commit,
            digest,
            ..
        } => {
            bounded("repo", repo, kbl_core::work::MAX_DOC_FIELD)?;
            bounded("commit", commit, kbl_core::work::MAX_COMMIT)?;
            if let Some(digest) = digest {
                bounded("digest", digest, kbl_core::work::MAX_UPSTREAM_NAME)?;
            }
            Ok(())
        }
        WorkRecord::CodeAnalysisRead {
            repo,
            index,
            slice,
            edges,
            overlaps,
            ..
        } => {
            bounded("repo", repo, kbl_core::work::MAX_DOC_FIELD)?;
            bounded("index", index, kbl_core::work::MAX_UPSTREAM_NAME)?;
            bounded("slice", slice, kbl_core::work::MAX_UPSTREAM_NAME)?;
            let max = kbl_core::callgraph::MAX_CODE_PAIRS;
            if edges.len() > max || overlaps.len() > max {
                return Err(Error::Invalid(format!(
                    "at most {max} edges and {max} overlaps"
                )));
            }
            Ok(())
        }
        WorkRecord::DocSaved { pr, head, .. } => {
            bounded("pr", pr, kbl_core::work::MAX_SAVE_PR)?;
            bounded("head", head, kbl_core::work::MAX_COMMIT)
        }
        WorkRecord::DocSaveFailed { why, .. } => bounded("why", why, kbl_core::work::MAX_SAVE_WHY),
        WorkRecord::SpecFetched { commit, digest, .. } => {
            bounded("commit", commit, kbl_core::work::MAX_COMMIT)?;
            bounded("digest", digest, kbl_core::work::MAX_UPSTREAM_NAME)
        }
        WorkRecord::WritebackPosted { url, .. } => {
            bounded("url", url, kbl_core::work::MAX_UPSTREAM_URL)
        }
        WorkRecord::WritebackFailed { why, .. } => {
            bounded("why", why, kbl_core::work::MAX_FEATURE_REASON)
        }
        WorkRecord::ProposalSourceChanged {
            change: kbl_core::work::SourceChange::Edited { digest },
            ..
        } => bounded("digest", digest, kbl_core::work::MAX_UPSTREAM_NAME),
        WorkRecord::ThreadEntry { text, .. } => {
            bounded("text", text, kbl_core::work::MAX_THREAD_TEXT)
        }
        WorkRecord::RulingCommitted { affects: items, .. }
        | WorkRecord::ItemMarkedStale { items, .. }
            if items.len() > kbl_core::work::MAX_AFFECTS =>
        {
            Err(Error::Invalid(format!(
                "at most {} items, not {}",
                kbl_core::work::MAX_AFFECTS,
                items.len()
            )))
        }
        WorkRecord::FlakeSet {
            check,
            pattern,
            issue,
            ..
        } => {
            bounded("check", check, kbl_core::work::MAX_CHECK_NAME)?;
            bounded("issue", issue, kbl_core::work::MAX_FLAKE_ISSUE)?;
            if let Some(p) = pattern {
                bounded("pattern", p, kbl_core::work::MAX_FLAKE_PATTERN)?;
            }
            Ok(())
        }
        WorkRecord::FlakeRetried { check, .. } => {
            bounded("check", check, kbl_core::work::MAX_CHECK_NAME)
        }
        WorkRecord::RunEnded {
            url,
            conclusion,
            head,
            failed,
            ..
        } => {
            bounded("url", url, kbl_core::work::MAX_CHECK_URL)?;
            bounded("conclusion", conclusion, kbl_core::work::MAX_RUN_CONCLUSION)?;
            // A run that was not found names no commit and no job.
            if !head.is_empty() {
                bounded("head", head, kbl_core::work::MAX_HEAD)?;
            }
            if !failed.is_empty() {
                bounded("failed", failed, kbl_core::work::MAX_CHECK_LOG)?;
            }
            Ok(())
        }
        WorkRecord::CheckFailed {
            pr,
            check,
            url,
            head,
            log,
            jobs,
            ..
        } => {
            check_jobs(jobs)?;
            bounded("pr", pr, kbl_core::work::MAX_PR_REF)?;
            bounded("check", check, kbl_core::work::MAX_CHECK_NAME)?;
            bounded("head", head, kbl_core::work::MAX_HEAD)?;
            // A check may have no link and its log may be unreadable.
            for (name, v, max) in [
                ("url", url, kbl_core::work::MAX_CHECK_URL),
                ("log", log, kbl_core::work::MAX_CHECK_LOG),
            ] {
                if v.len() > max {
                    return Err(Error::Invalid(format!("{name} is over {max} bytes")));
                }
            }
            Ok(())
        }
        WorkRecord::MainStatus {
            source,
            repo,
            head,
            check,
            url,
            log,
            jobs,
            ..
        } => {
            check_jobs(jobs)?;
            bounded("source", source, kbl_core::work::MAX_PR_REF)?;
            bounded("repo", repo, kbl_core::work::MAX_PR_REF)?;
            bounded("head", head, kbl_core::work::MAX_HEAD)?;
            for (name, v, max) in [
                ("check", check, kbl_core::work::MAX_CHECK_NAME),
                ("url", url, kbl_core::work::MAX_CHECK_URL),
                ("log", log, kbl_core::work::MAX_CHECK_LOG),
            ] {
                if let Some(v) = v
                    && v.len() > max
                {
                    return Err(Error::Invalid(format!("{name} is over {max} bytes")));
                }
            }
            Ok(())
        }
        WorkRecord::Shipped { release, .. } => {
            field("release", release)?;
            if release.is_empty() {
                return Err(Error::Invalid("a release is needed".into()));
            }
            Ok(())
        }
        WorkRecord::Deployed { env, sha, .. } | WorkRecord::RolledBack { env, sha, .. } => {
            if !env_ok(env) {
                return Err(Error::Invalid(format!(
                    "an environment is 1 to {MAX_ENV} letters, digits and -_./"
                )));
            }
            if !sha_ok(sha) {
                return Err(Error::Invalid("a commit is 40 lowercase hex digits".into()));
            }
            Ok(())
        }
        WorkRecord::Reverted { pr, .. } => {
            if pr.is_empty() || pr.len() > MAX_PR_REF {
                return Err(Error::Invalid(format!(
                    "a reverting request is 1 to {MAX_PR_REF} bytes"
                )));
            }
            Ok(())
        }
        WorkRecord::RulesSet { text, target, .. } => {
            field("target source", &target.source)?;
            field("target repo", &target.repo)?;
            if let Some(text) = text
                && text.len() > kbl_core::work::MAX_RULES_TEXT
            {
                return Err(Error::Invalid(format!(
                    "rules text is {} bytes; at most {}",
                    text.len(),
                    kbl_core::work::MAX_RULES_TEXT
                )));
            }
            Ok(())
        }
        WorkRecord::Progress {
            note, branch, pr, ..
        } => {
            check_content("note", note)?;
            if let Some(b) = branch {
                field("branch", b)?;
            }
            if let Some(p) = pr {
                field("pr", p)?;
            }
            Ok(())
        }
        WorkRecord::Step { output, .. } => check_content("output", output),
        WorkRecord::Edit { hunk, .. } => check_content("hunk", hunk),
        WorkRecord::Proposed { title, .. } => field("title", title),
        WorkRecord::Imported {
            source,
            upstream_id,
            title,
            labels,
            milestone,
            ..
        } => {
            field("source", source)?;
            field("upstream_id", upstream_id)?;
            upstream_facts(Some(labels), milestone.as_deref())?;
            field("title", title)
        }
        WorkRecord::Updated {
            title: Some(title), ..
        } => field("title", title),
        WorkRecord::Released {
            reason: Some(reason),
            ..
        }
        | WorkRecord::GaveUp { reason, .. } => field("reason", reason),
        WorkRecord::Triaged {
            why,
            depends_on,
            related,
            split,
            ..
        } => {
            field("why", why)?;
            triage_lists(depends_on, related, split)
        }
        // Only a holding agent writes these, through the tools, but a person's
        // record is held to the same bounds.
        WorkRecord::Finding {
            file,
            title,
            scenario,
            ..
        } => {
            bounded("file", file, MAX_FINDING_FILE)?;
            bounded("title", title, MAX_FINDING_TITLE)?;
            bounded("scenario", scenario, MAX_SCENARIO)
        }
        WorkRecord::ReviewVerdict { why, head, .. } => {
            if let Some(h) = head {
                bounded("head", h, MAX_HEAD)?;
            }
            bounded("why", why, MAX_VERDICT_WHY)
        }
        // Bounded before the fold, which also bounds them, so a long list or
        // text is never walked.
        WorkRecord::ScenariosSet { scenarios, .. } => {
            use kbl_core::work::{MAX_HOLDOUT_NAME, MAX_HOLDOUT_TEXT, MAX_HOLDOUTS};
            if scenarios.len() > MAX_HOLDOUTS {
                return Err(Error::Invalid(format!(
                    "at most {MAX_HOLDOUTS} scenarios, not {}",
                    scenarios.len()
                )));
            }
            for s in scenarios {
                bounded("name", &s.name, MAX_HOLDOUT_NAME)?;
                bounded("text", &s.text, MAX_HOLDOUT_TEXT)?;
            }
            Ok(())
        }
        WorkRecord::ScenarioResult {
            head,
            scenario,
            note,
            url,
            ..
        } => {
            use kbl_core::work::{MAX_CHECK_URL, MAX_HOLDOUT_NAME, MAX_HOLDOUT_NOTE};
            bounded("head", head, MAX_HEAD)?;
            bounded("scenario", scenario, MAX_HOLDOUT_NAME)?;
            if !note.is_empty() {
                bounded("note", note, MAX_HOLDOUT_NOTE)?;
            }
            if url.is_empty() {
                return Ok(());
            }
            bounded("url", url, MAX_CHECK_URL)
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests;

/// A record's needs are checked against the vocabulary by the fold; here only
/// their number and length, so a record that carries far more is not stored whole.
pub(super) fn check_needs(needs: Option<&[String]>) -> Result<(), Error> {
    use kbl_core::work::{MAX_CLASS_LEN, MAX_NEEDS};
    let Some(needs) = needs else { return Ok(()) };
    if needs.len() > MAX_NEEDS || needs.iter().any(|n| n.len() > MAX_CLASS_LEN) {
        return Err(Error::Invalid(format!(
            "at most {MAX_NEEDS} needs, each up to {MAX_CLASS_LEN} bytes"
        )));
    }
    Ok(())
}

/// Upstream's labels and milestone are cut by the fold, but a record that
/// carries far more than it keeps is refused here instead of stored whole.
fn upstream_facts(labels: Option<&Vec<String>>, milestone: Option<&str>) -> Result<(), Error> {
    use kbl_core::work::{MAX_LABEL_LEN, MAX_LABELS, MAX_MILESTONE_LEN};
    if let Some(l) = labels {
        if l.len() > MAX_LABELS * 8 {
            return Err(Error::Invalid(format!(
                "{} labels; at most {}",
                l.len(),
                MAX_LABELS * 8
            )));
        }
        if l.iter().any(|x| x.len() > MAX_LABEL_LEN * 4) {
            return Err(Error::Invalid("a label is too long".into()));
        }
    }
    if milestone.is_some_and(|m| m.len() > MAX_MILESTONE_LEN * 4) {
        return Err(Error::Invalid("the milestone is too long".into()));
    }
    Ok(())
}

/// The target of the nearest ancestor (or the item) that has one: the core's rule,
/// which the work filter and the dashboard read too.
pub(super) fn nearest_target(state: &State, item: &ItemId) -> Option<Target> {
    state.target_of(item).cloned()
}

/// Whether `pr` names a pull or merge request in `project`'s repo: `owner/name#7`,
/// or a GitHub `.../owner/name/pull/7` or GitLab `.../owner/name/-/merge_requests/7` address.
pub(super) fn pr_in(pr: &str, project: &Target) -> bool {
    let repo = if let Some((repo, n)) = pr.rsplit_once('#') {
        (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(repo)
    } else {
        let path = pr
            .strip_prefix("https://")
            .and_then(|rest| rest.split_once('/'))
            .map(|(_, path)| path.trim_end_matches('/'));
        path.and_then(|p| {
            let (repo, n) = p
                .rsplit_once("/-/merge_requests/")
                .or_else(|| p.rsplit_once("/pull/"))?;
            (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(repo)
        })
    };
    repo.is_some_and(|r| r.eq_ignore_ascii_case(&project.repo))
}
