//! The MCP server and the tools it lists.

use std::time::Duration;

use kbl_core::content::Content;
use kbl_core::names::{AgentName, Resources, RunId};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::Instrument as _;

use crate::felix::Felix;
use crate::supervise::Supervisor;
use crate::tasks::{Post, Tasks};
use crate::work::{Http, Work};

#[derive(Clone)]
pub(crate) struct Server {
    run: RunId,
    agent: AgentName,
    felix: Felix,
    tasks: Tasks<Felix>,
    /// None when no tracker is configured.
    work: Option<Work<Http>>,
    /// None unless `KBL_SUPERVISE_CONFIG` is set.
    supervise: Option<Supervisor<Http>>,
    /// `kbl-worker` and `kbl-escalate`, for a supervised worker.
    instructions: Option<String>,
}

/// Claim timing, when the defaults (90 s claim, extended every 30 s) are overridden.
pub(crate) struct Timing {
    pub(crate) visibility: Option<Duration>,
    pub(crate) extend_every: Option<Duration>,
}

impl Server {
    pub(crate) fn new(
        run: RunId,
        agent: AgentName,
        felix: Felix,
        tracker: Option<Http>,
        timing: Timing,
        pinned: Value,
        supervise: Option<Supervisor<Http>>,
    ) -> Self {
        let tasks = Tasks::new(
            felix.clone(),
            Resources::new(run.clone()),
            agent.clone(),
            timing.visibility,
            timing.extend_every,
        );
        let work = tracker
            .map(|api| Work::new(api, timing.visibility, timing.extend_every).pinned(pinned));
        Self {
            run,
            agent,
            felix,
            tasks,
            work,
            supervise,
            instructions: None,
        }
    }

    /// Attaches `procedures` to every claim, and gives a supervised worker the
    /// skills as the server's instructions.
    pub(crate) fn with_procedures(
        mut self,
        procedures: Result<crate::procedures::Library, String>,
        supervised: bool,
    ) -> Self {
        if supervised && let Ok(l) = &procedures {
            self.instructions = Some(l.instructions());
        }
        self.work = self.work.map(|w| w.procedures(procedures));
        self
    }
}

#[derive(Deserialize, JsonSchema)]
struct TaskPostArgs {
    /// What the task is, in a line.
    title: String,
    /// The full instructions for the worker.
    body: Option<String>,
    /// The task or plan this one comes from. Defaults to `root`.
    parent: Option<String>,
    /// A lease key the worker should take before touching something shared.
    lease: Option<String>,
    /// Milliseconds since the Unix epoch after which the task is not worth finishing.
    deadline_ms: Option<u64>,
    /// An id of your own, 1 to 64 characters of A-Z, a-z, 0-9, - and _. Made up when left out.
    id: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct TaskClaimArgs {
    /// Seconds to wait for a task before answering that there is none. Default 10, at most 30.
    wait_seconds: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkFindingArgs {
    /// Defaults to the review you hold.
    item: Option<String>,
    /// `low`, `medium`, `high` or `critical`.
    severity: String,
    /// The file the finding is in.
    file: String,
    /// The line, from 1.
    line: u32,
    /// One line naming the problem.
    title: String,
    /// The concrete case that goes wrong, so the author can reproduce it.
    scenario: String,
    /// `fix` (the author fixes it), `defer` (a person decides whether it is work) or `dismiss`.
    verdict: String,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkTriageArgs {
    /// Defaults to the triage item you hold.
    item: Option<String>,
    /// The tier you propose, 0 (most urgent) to 3.
    tier: u8,
    /// One line on why that tier, or what is unclear.
    why: String,
    /// The id of an item this one repeats, if you found one.
    duplicate_of: Option<String>,
    /// Set when you cannot settle the item: `scope`, `repo` or `acceptance`. It goes to a person as a question.
    unclear: Option<String>,
    /// Ids of items this one should wait on. A person decides whether to link them.
    depends_on: Option<Vec<String>>,
    /// Ids of items to schedule with this one, for example because they should run on the same machines. Unlike `depends_on`, a related item is never blocked and blocks nothing. A person decides whether to relate them.
    related: Option<Vec<String>>,
    /// Titles this item should be split into, if it is too big for one change. A person decides; nothing is created.
    split: Option<Vec<String>>,
    /// The item's type, one of the `types` in the rules' vocabulary (work_rules). A value outside it is refused.
    item_type: Option<String>,
    /// The item's code area, one of the vocabulary's `areas`.
    area: Option<String>,
    /// The item's expected size, one of the vocabulary's `sizes` (`S`, `M` or `L` when it lists none). S: one file or function. M: a few files in one crate. L: several crates, a format, concurrency, durability or a security boundary. A team adds `XL` (needs design, unknowns, or a split) to its vocabulary.
    size: Option<String>,
    /// What doing the work needs, from the vocabulary's `needs`, such as `azure` or `gpu`. Only agents that declare all of them are handed the work. An empty list clears what you set before.
    needs: Option<Vec<String>>,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkSelectArgs {
    /// Defaults to the review you hold.
    item: Option<String>,
    /// The contender item you pick. It must have finished with a branch.
    winner: String,
    /// Why this contender over the others.
    why: String,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkVerdictArgs {
    /// Defaults to the review you hold.
    item: Option<String>,
    /// `merge` or `block`. A person decides; this is your recommendation.
    verdict: String,
    /// Why.
    why: String,
    /// The head commit you reviewed. A merge recommendation counts only while
    /// CI's results are on this commit; one on a commit CI has since moved past
    /// is refused. Left out, the commit CI last settled on.
    head: Option<String>,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct TaskCompleteArgs {
    /// The id of the task you hold.
    task: String,
    /// Your result, as text.
    result: String,
}

#[derive(Deserialize, JsonSchema)]
struct TaskReleaseArgs {
    /// The id of the task you hold.
    task: String,
    /// Why you are handing it back.
    reason: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct TaskGiveUpArgs {
    /// The id of the task you hold.
    task: String,
    /// Why the task cannot be done.
    reason: String,
}

#[derive(Deserialize, JsonSchema)]
struct WorkNextArgs {
    /// Seconds to wait for an item before answering that there is none. Default 10, at most 30.
    wait_seconds: Option<u64>,
    /// Reviewer tiers you take reviews of, such as `fast` or `deep`. Without one you are given ordinary work only. You are never given a review of work you did.
    review_tiers: Option<Vec<String>>,
    /// Only take work of these kinds: `triage`, `augment`, `fix`, `split`, `question`, `test`, `resume` or `review` (reviews need `review_tiers` too). Leave out to take any kind.
    kinds: Option<Vec<String>>,
    /// Only take work in these priority tiers, 0 the highest. Leave out to take any tier.
    tiers: Option<Vec<u8>>,
    /// Only take work that lands in this repo, as `owner/name`.
    repo: Option<String>,
    /// Ids of roots whose work you do not want, such as one you just finished a child of.
    exclude_roots: Option<Vec<String>>,
    #[serde(flatten)]
    facets: Facets,
}

impl WorkNextArgs {
    /// The narrowing fields as the tracker's route reads them.
    fn filter(&self) -> serde_json::Value {
        filter_json(
            &self.kinds,
            &self.tiers,
            &self.repo,
            &self.exclude_roots,
            &self.facets,
        )
    }
}

/// Narrowing on the root's upstream milestone and labels and its classification.
#[derive(Deserialize, JsonSchema, Default)]
struct Facets {
    /// Only take work whose root is in this milestone, without regard to case.
    milestone: Option<String>,
    /// Only take work whose root has at least one of these upstream labels, without regard to case.
    labels: Option<Vec<String>>,
    /// Only take work whose root triage or a person classed as this type.
    item_type: Option<String>,
    /// Only take work whose root is in this area.
    area: Option<String>,
    /// Only take work whose root has this size, such as `S`, `M` or `L`.
    size: Option<String>,
    /// What you can do right now, such as `azure`, `gpu` or `network`. You are handed work whose needs are all in this list; work that needs something you leave out stays for others. Left out, you are handed only work that needs nothing.
    capabilities: Option<Vec<String>>,
}

fn filter_json(
    kinds: &Option<Vec<String>>,
    tiers: &Option<Vec<u8>>,
    repo: &Option<String>,
    exclude_roots: &Option<Vec<String>>,
    facets: &Facets,
) -> serde_json::Value {
    let mut f = serde_json::Map::new();
    if let Some(k) = kinds {
        f.insert("kinds".into(), serde_json::json!(k));
    }
    if let Some(t) = tiers {
        f.insert("tiers".into(), serde_json::json!(t));
    }
    if let Some(r) = repo {
        f.insert("repo".into(), serde_json::json!(r));
    }
    if let Some(e) = exclude_roots {
        f.insert("exclude_roots".into(), serde_json::json!(e));
    }
    for (name, v) in [
        ("milestone", &facets.milestone),
        ("item_type", &facets.item_type),
        ("area", &facets.area),
        ("size", &facets.size),
    ] {
        if let Some(v) = v {
            f.insert(name.into(), serde_json::json!(v));
        }
    }
    if let Some(l) = &facets.labels {
        f.insert("labels".into(), serde_json::json!(l));
    }
    if let Some(c) = &facets.capabilities {
        f.insert("capabilities".into(), serde_json::json!(c));
    }
    serde_json::Value::Object(f)
}

#[derive(Deserialize, JsonSchema)]
struct WorkPeekArgs {
    /// How many items to list, default 10, at most 50.
    limit: Option<u64>,
    /// Reviewer tiers you take reviews of, as for `work_next`.
    review_tiers: Option<Vec<String>>,
    /// Only list work of these kinds, as for `work_next`.
    kinds: Option<Vec<String>>,
    /// Only list work in these priority tiers, 0 the highest.
    tiers: Option<Vec<u8>>,
    /// Only list work that lands in this repo, as `owner/name`.
    repo: Option<String>,
    /// Ids of roots whose work is left out.
    exclude_roots: Option<Vec<String>>,
    #[serde(flatten)]
    facets: Facets,
}

#[derive(Deserialize, JsonSchema)]
struct SuperviseStartArgs {
    /// How many workers the pool keeps, 1 to 64. The tracker's caps may allow fewer.
    count: usize,
    /// Only start workers for, and only let them take, work of these kinds.
    kinds: Option<Vec<String>>,
    /// Only work in these priority tiers, 0 the highest.
    tiers: Option<Vec<u8>>,
    /// Only work that lands in this repo, as `owner/name`.
    repo: Option<String>,
    /// Ids of roots whose work is left out.
    exclude_roots: Option<Vec<String>>,
    /// The reviewer tiers, such as `fast` or `deep`, whose reviews this pool takes. A pool
    /// takes no review without them, and one whose `kinds` name `review` must give them.
    review_tiers: Option<Vec<String>>,
    #[serde(flatten)]
    facets: Facets,
    /// A launch profile from the supervise config for every worker, instead of the fit table.
    profile: Option<String>,
    /// A model for every worker, instead of the fit table's or the profile's.
    model: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct SuperviseStopArgs {
    /// The worker to stop, such as `sup-w3`.
    worker: Option<String>,
    /// Stop every worker and turn the top-up off.
    all: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkExtendArgs {
    /// The id of the item you hold.
    item: String,
    /// What each model used since your claim or your last ask, the whole so far, as for
    /// work_complete. Sent with this and every later extension; the tracker charges what rose.
    usage: Option<Vec<UsageArg>>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkCompleteArgs {
    /// The id of the item you hold.
    item: String,
    /// What each model used during this attempt, one entry per model. The tracker prices it
    /// and charges at least its cost floor.
    usage: Option<Vec<UsageArg>>,
    /// Not read any more: sending it is refused. Report `usage` instead.
    cost_micros: Option<u64>,
    /// GitHub Actions runs in the item's repo that must succeed before the item moves
    /// on, at most 8. Name them when the work is done but its evidence takes hours.
    runs: Option<Vec<RunArg>>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct RunArg {
    /// The run's page: `https://github.com/<owner>/<repo>/actions/runs/<id>`.
    url: String,
    /// What the run shows when it passes, for people to read. Only the run's
    /// conclusion decides, so the workflow must fail when this does not hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wants: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkReleaseArgs {
    /// The id of the item you hold.
    item: String,
    /// Why you are handing it back.
    reason: Option<String>,
    /// `failed` (default), `waits_on_person` or `waits_on_outside`. Only a failure uses a try.
    why: Option<String>,
    /// What each model used during this attempt, one entry per model. The tracker prices it
    /// and charges at least its cost floor.
    usage: Option<Vec<UsageArg>>,
    /// Not read any more: sending it is refused. Report `usage` instead.
    cost_micros: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkPostArgs {
    /// The item you hold, which the new work is created under.
    item: Option<String>,
    /// Your own key for this piece of work, 1 to 64 characters of A-Z, a-z, 0-9, - and _. Sending the same key again returns the first item instead of making a second.
    key: String,
    /// `split`, `augment`, `question` or `test` for work inside this item, `proposal` for a bug or task outside it, or `prerequisite` when you cannot go on until work in another repo is done. A proposal waits for a person to accept it.
    work: String,
    /// What the work is, in a line. Not used with `existing`.
    #[serde(default)]
    title: String,
    /// `prerequisite` only: the source of the repo that needs the work, such as `github`.
    target_source: Option<String>,
    /// `prerequisite` only: the repo that needs the work, as `owner/repo`. It must be one you may reach.
    target_repo: Option<String>,
    /// `prerequisite` only: why you cannot go on without it.
    why: Option<String>,
    /// `prerequisite` only: stream and offset of the steps that show it.
    evidence: Option<Vec<EvidenceArg>>,
    /// `prerequisite` only: the id of an item that already exists, instead of making a new one. Give it and nothing else.
    existing: Option<String>,
    /// `prerequisite` only: `merged` (the default) or `released`, for work you need shipped in a release.
    done_when: Option<String>,
    /// `prerequisite` only: what each model used so far, one entry per model. The tracker
    /// prices it and charges at least its cost floor.
    usage: Option<Vec<UsageArg>>,
    /// Not read any more: sending it is refused. Report `usage` instead.
    cost_micros: Option<u64>,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Not used with `prerequisite`, which is retried by its claim. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkLinkArgs {
    /// The item that must wait.
    item: String,
    /// The item it waits on. Refused if that would make a cycle.
    waits_on: String,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkContextArgs {
    /// The item to read or add to. Defaults to the one you hold.
    item: Option<String>,
    /// Give `entry` and `text` to add context; leave both out to read it. The same entry again replaces it.
    entry: Option<String>,
    text: Option<String>,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkRulesArgs {
    /// Defaults to the item you hold.
    item: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkScenariosArgs {
    /// Defaults to the verify item you hold.
    item: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkScenarioResultArgs {
    /// Defaults to the verify item you hold.
    item: Option<String>,
    /// The head commit you ran the scenario on: the verify item's own. A result
    /// on any other head is refused.
    head: String,
    /// The scenario's name, as work_scenarios lists it.
    scenario: String,
    /// `passed`, `failed` or `unknown` (you could not run it).
    result: String,
    /// One short line on what you saw. Never the scenario's text.
    note: Option<String>,
    /// A link to the run or log, if there is one.
    url: Option<String>,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkRulingsArgs {
    /// Defaults to the item you hold.
    item: Option<String>,
    /// Say you read this set: the item's built-on version moves up to it.
    #[serde(default)]
    ack: bool,
}

#[derive(Deserialize, JsonSchema)]
struct WorkProposeRulingArgs {
    /// Defaults to the item you hold. It must be under a feature.
    item: Option<String>,
    /// The ruling in at most 120 bytes.
    title: String,
    /// What you propose and why, at most 2 KiB. A decider reads it as written.
    text: String,
    /// The heading slug of the spec section the proposal is about, at most 128 bytes, such as `retention-window`. Without it the proposal lists under "Not placed" in the spec's margin.
    section: Option<String>,
    /// Links between components your change adds and the proposal decides, at most 20, each by the lifted ids the request's `structure` names, such as `{"from": "app/ui", "to": "tracker/http"}`. Once a decider commits it, the ruling covers those links.
    edges: Option<Vec<EdgeArg>>,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. Send it again with the same key and arguments if you did not see the answer: the tracker answers with the first write (`replayed: true`) instead of writing twice.
    request_key: Option<String>,
}

/// A link between two components or containers, by their full element ids.
#[derive(Deserialize, JsonSchema)]
struct EdgeArg {
    /// The part that uses, such as `app/ui`.
    from: String,
    /// The part it uses, such as `tracker/http`.
    to: String,
}

#[derive(Deserialize, JsonSchema)]
struct WorkDocsArgs {
    /// Defaults to the item you hold. It must be an `analysis` item.
    item: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkProposeLinkArgs {
    /// Defaults to the item you hold. It must be an `analysis` item.
    item: Option<String>,
    /// What to add, as an object whose `what` says the kind: `{"what": "edge", "item", "on"}` (item waits for on), `{"what": "item_doc", "item", "a", "role": "changes"|"reads", "section"?}`, `{"what": "doc", "doc_kind": "spec"|"design"|"component"|"api"|"model"|"flow", "repo", "path", "title"}`, `{"what": "doc_rel", "from", "to", "rel": "uses"|"accepts"|"returns"|"references"|"covers"}` or `{"what": "item_code", "item", "repo", "symbol"}`. Docs are named by their number `a` from work_docs.
    link: Value,
    /// Why, in plain text, at most 200 bytes. A person reads it as written.
    reason: String,
    /// The numbers of the docs the proposal rests on, at most 4.
    #[serde(default)]
    docs: Vec<u32>,
    /// Your own key for this write, as for work_propose_ruling.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkRetroProposeArgs {
    /// Defaults to the item you hold. It must be a `retro` item.
    item: Option<String>,
    /// The one change, as an object whose `kind` says which: `{"kind": "rules", "text"}` (new text for the repo's rules, in place of the text in effect, at most 8 KiB), `{"kind": "check", "command", "ci"?}` (a new rules check, at most 500 bytes, and the CI check name that runs it) or `{"kind": "procedure", "procedure", "text"}` (an edit to a work procedure such as `kbl-fix`, as text a person applies, at most 8 KiB).
    change: Value,
    /// Why, in plain text, at most 2 KiB: the cause the cited signals share.
    why: String,
    /// The offsets of the retro's signals the proposal rests on, as `retro.signals[].at` lists them.
    signals: Vec<u64>,
    /// Your own key for this write, as for work_propose_ruling.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkFeatureFindingArgs {
    /// Defaults to the item you hold. It must be under a feature.
    item: Option<String>,
    /// What you found, at most 4 KiB.
    text: String,
    /// Your own key for this write, as for work_propose_ruling.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkProgressArgs {
    /// Defaults to the item you hold.
    item: Option<String>,
    /// A plan or an update. Leave it empty to report only `usage`.
    #[serde(default)]
    note: String,
    branch: Option<String>,
    /// The pull request URL.
    pr: Option<String>,
    /// What each model used since your claim or your last ask, the whole so far, as for
    /// work_complete. The claim's extensions carry it, and the tracker charges what rose
    /// against the root's budget as you go. Report it every few minutes on a long item.
    usage: Option<Vec<UsageArg>>,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct DecideArgs {
    /// Defaults to the item you hold.
    item: Option<String>,
    /// `understand`, `reproduce`, `cause`, `fix` or `verify`.
    phase: String,
    /// What you know so far.
    so_far: String,
    /// What you were deciding.
    question: Option<String>,
    options: Option<Vec<String>>,
    chosen: Option<String>,
    /// Why you chose it.
    why: String,
    /// The commit your work stands on.
    commit: String,
    /// The earlier records this rests on.
    evidence: Option<Vec<EvidenceArg>>,
    /// For a fix: the test, and whether it failed with the fix reverted and passed with it restored.
    revert_check: Option<RevertCheckArg>,
    /// You chose without asking a person, because the question was yours to settle or the tree's asks are spent. Say in `question` what you would have asked and in `why` what you assumed; the person sees it at handoff and the reviewer checks it.
    assumed: Option<bool>,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct RevertCheckArg {
    /// The test's name.
    test: String,
    /// It failed with the fix reverted.
    failed_without_fix: bool,
    /// It passed with the fix restored.
    passed_with_fix: bool,
}

/// What one model used, in the unit your agent is billed in.
#[derive(Deserialize, Serialize, JsonSchema)]
struct UsageArg {
    /// The model id as your vendor names it.
    model: String,
    /// `tokens` or `aic` (AI credits).
    unit: String,
    /// `tokens` only: input tokens, not counting cache reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    input: Option<u64>,
    /// `tokens` only: output tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<u64>,
    /// `tokens` only: input tokens read from a prompt cache.
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_read: Option<u64>,
    /// `tokens` only: input tokens written to a prompt cache.
    #[serde(skip_serializing_if = "Option::is_none")]
    cache_write: Option<u64>,
    /// `aic` only: credits used, in thousandths (1.5 credits is 1500).
    #[serde(skip_serializing_if = "Option::is_none")]
    milli: Option<u64>,
}

/// Usage to send with the claim's extensions, checked the way the tracker
/// reads it, so a mistake is told to the agent now and not lost in the loop.
fn usage_so_far(usage: Vec<UsageArg>) -> Result<Value, String> {
    let value = serde_json::to_value(&usage).map_err(|e| e.to_string())?;
    let read: Vec<kbl_core::work::Usage> = serde_json::from_value(value.clone())
        .map_err(|e| format!("usage is one entry per model with unit `tokens` or `aic`: {e}"))?;
    if read.len() > kbl_core::work::MAX_USAGE_ENTRIES {
        return Err(format!(
            "usage holds at most {} entries, one per model",
            kbl_core::work::MAX_USAGE_ENTRIES
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    if let Some(u) = read.iter().find(|u| !seen.insert(u.model())) {
        return Err(format!(
            "usage names {} twice; give one entry per model",
            u.model()
        ));
    }
    Ok(value)
}

/// The cost fields of a report, as the tracker takes them.
fn charge(usage: Option<Vec<UsageArg>>, cost_micros: Option<u64>) -> Value {
    json!({ "usage": usage.unwrap_or_default(), "cost_micros": cost_micros })
}

#[derive(Deserialize, Serialize, JsonSchema)]
struct EvidenceArg {
    /// The stream. Only `work.events` is taken.
    stream: String,
    /// The offset of an earlier record about an item of the same tree, such as a step you recorded.
    offset: u64,
}

#[derive(Deserialize, JsonSchema)]
struct RecordStepArgs {
    /// Defaults to the item you hold.
    item: Option<String>,
    /// The command you ran.
    command: String,
    exit_code: i32,
    /// Its output. Long output is stored for you.
    output: String,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct EditArgs {
    /// Defaults to the item you hold.
    item: Option<String>,
    file: String,
    /// The change, as a diff hunk.
    hunk: String,
    /// The offset `decide` returned for the decision this edit carries out.
    decision: u64,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkAskArgs {
    /// Defaults to the item you hold.
    item: Option<String>,
    /// What you need a person to tell you. The item waits for the answer.
    question: String,
    /// Up to 8 short choices (200 bytes each). The person can always type something else instead.
    options: Option<Vec<String>>,
    /// The option taken when the person answers without choosing. Must be one of `options`.
    default: Option<String>,
    /// What each model used so far, one entry per model. Report it here: the answer ends your
    /// hold. The tracker prices it and charges at least its cost floor.
    usage: Option<Vec<UsageArg>>,
    /// Not read any more: sending it is refused. Report `usage` instead.
    cost_micros: Option<u64>,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct WorkAnswerArgs {
    /// The item the question was asked on.
    item: String,
    /// The offset of the question record.
    question: u64,
    /// Free text. Leave it empty when you pick an option.
    answer: String,
    /// One of the options the question offered.
    chosen: Option<String>,
    evidence: Option<Vec<EvidenceArg>>,
    /// Your own key for this write, 1 to 64 characters of A-Z, a-z, 0-9, - and _. If a call may have landed and you did not see the answer, send it again with the same key and the same arguments: the tracker answers with the first write (`replayed: true`) instead of writing twice. The same key with other arguments is refused. Left out, a retry writes again.
    request_key: Option<String>,
}

/// Who the agent is and where it works.
#[derive(Serialize)]
struct RunInfo<'a> {
    run: &'a str,
    agent: &'a str,
    tenant: &'a str,
    namespace: &'a str,
}

#[tool_router]
impl Server {
    #[tool(
        description = "Say which run you are in, your name in it, and the Felix tenant and namespace it lives in."
    )]
    fn run_info(&self) -> String {
        serde_json::to_string(&RunInfo {
            run: self.run.as_str(),
            agent: self.agent.as_str(),
            tenant: &self.felix.tenant,
            namespace: &self.felix.namespace,
        })
        .expect("a struct of strings serializes")
    }

    #[tool(
        description = "Post a task for the workers. Any one worker takes it and its result comes back once."
    )]
    async fn task_post(&self, Parameters(a): Parameters<TaskPostArgs>) -> Result<String, String> {
        self.tasks
            .post(Post {
                id: a.id,
                title: a.title,
                body: a.body,
                parent: a.parent,
                lease: a.lease,
                deadline_ms: a.deadline_ms,
            })
            .await
    }

    #[tool(
        description = "Take the next task, waiting a few seconds if there is none. You keep it while you work and it is extended for you. Finish with task_complete, or hand it back with task_release or task_give_up. You can hold one task at a time."
    )]
    async fn task_claim(&self, Parameters(a): Parameters<TaskClaimArgs>) -> Result<String, String> {
        self.tasks
            .claim(a.wait_seconds.map(Duration::from_secs))
            .await
    }

    #[tool(
        description = "Finish the task you hold with your result. Only the first result for a task counts; the reply says whether yours did."
    )]
    async fn task_complete(
        &self,
        Parameters(a): Parameters<TaskCompleteArgs>,
    ) -> Result<String, String> {
        self.tasks.complete(&a.task, a.result).await
    }

    #[tool(
        description = "Hand the task you hold back so another worker can take it now. It counts as one of the task's two attempts."
    )]
    async fn task_release(
        &self,
        Parameters(a): Parameters<TaskReleaseArgs>,
    ) -> Result<String, String> {
        self.tasks.release(&a.task, a.reason).await
    }

    #[tool(
        description = "Give up on the task you hold for good. It is not handed out again; a person looks at it."
    )]
    async fn task_give_up(
        &self,
        Parameters(a): Parameters<TaskGiveUpArgs>,
    ) -> Result<String, String> {
        self.tasks.give_up(&a.task, a.reason).await
    }

    #[tool(
        description = "Take the highest-priority work item you can start, waiting a few seconds if there is none. Roots take turns within a tier, so repeated calls do not keep returning children of the same root. To ask for something specific, pass kinds (such as triage or fix), tiers, repo, exclude_roots, milestone, labels (any of), item_type, area or size; an item you filter out is left for others and nothing is lost. Pass capabilities, what you can do right now (such as azure or gpu): work that needs more than that is never handed to you, and without it you are handed only work that needs nothing. Look first with work_peek. The reply carries the standing rules for the item's repo and root, with their version: follow the text and run the checks before you push. You cannot change them. You keep it while you work and it is extended for you. Finish with work_complete, or hand it back with work_release. Ask a person only with work_ask, never in your host's chat or its question prompt: nobody watching the tracker sees those. You can hold one item at a time. Keep taking items: call work_next again after each one, and stop when it says nothing is ready or you are asked to stop."
    )]
    async fn work_next(&self, Parameters(a): Parameters<WorkNextArgs>) -> Result<String, String> {
        self.work()?
            .next_filtered(
                a.wait_seconds.map(Duration::from_secs),
                a.review_tiers.clone().unwrap_or_default(),
                a.filter(),
            )
            .await
    }

    #[tool(
        description = "Start a pool of worker agents, each its own KBL agent with its own token, that take work with work_next. count is the pool size: workers are started now, one per ready item that matches the filter (kinds, tiers, repo, exclude_roots, milestone, labels, item_type, area, size, capabilities), up to count, and a timer keeps the pool full while ready work matches. Each worker is held to the filter. The profile and model of each come from the supervise config's fit table unless profile or model is given. Calling again changes the pool and resumes a paused top-up."
    )]
    async fn supervise_start(
        &self,
        Parameters(a): Parameters<SuperviseStartArgs>,
    ) -> Result<String, String> {
        let mut filter = filter_json(&a.kinds, &a.tiers, &a.repo, &a.exclude_roots, &a.facets);
        if let (Some(t), Some(f)) = (&a.review_tiers, filter.as_object_mut()) {
            f.insert("review_tiers".into(), serde_json::json!(t));
        }
        let reply = self
            .supervise()?
            .start(a.count, filter, a.profile, a.model)
            .await
            .map_err(|e| format!("{e:#}"))?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Stop one worker (worker), which lowers the pool by one, or every worker (all: true), which also turns the top-up off. The worker's token stops working first, then its process is ended. The item it held goes back when its claim runs out."
    )]
    async fn supervise_stop(
        &self,
        Parameters(a): Parameters<SuperviseStopArgs>,
    ) -> Result<String, String> {
        let reply = self
            .supervise()?
            .stop(a.worker, a.all.unwrap_or(false))
            .await
            .map_err(|e| format!("{e:#}"))?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Show the pool: each worker with its vendor, profile, model and what it holds; the workers that finished or failed since the last call; the queue's shape (ready counts by kind and tier); and whether the top-up is on, off or paused, and why."
    )]
    async fn supervise_status(&self) -> Result<String, String> {
        let reply = self
            .supervise()?
            .status()
            .await
            .map_err(|e| format!("{e:#}"))?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "List the next items work_next would hand you, in order, with each one's kind, tier, repo and root. Nothing is claimed, held or changed, so it is safe to call as often as you like. Use it to see what is waiting before you narrow work_next with kinds, tiers, repo, exclude_roots, milestone, labels, item_type, area or size. Each item shows its root's milestone, labels, type, area, size and needs. Pass capabilities as for work_next, since an item you could not take is not listed. Roots take turns, so the list can mix roots; the order can change if work arrives before you call work_next."
    )]
    async fn work_peek(&self, Parameters(a): Parameters<WorkPeekArgs>) -> Result<String, String> {
        let filter = filter_json(&a.kinds, &a.tiers, &a.repo, &a.exclude_roots, &a.facets);
        self.work()?
            .peek(a.limit, a.review_tiers.unwrap_or_default(), filter)
            .await
    }

    #[tool(
        description = "Say you are done, when you run as a worker a supervisor started. The tracker ends you: this token stops working at once, and the supervisor's pool sees you finished and can start a replacement. Anything you still hold goes back at no cost. Call it once, after your last work_complete, when work_next has nothing for you. Refused for an agent that is not a worker."
    )]
    async fn worker_finish(&self) -> Result<String, String> {
        self.work()?.finish_worker().await
    }

    #[tool(
        description = "Record one finding of the review you hold: severity, file, line, a title and the scenario that goes wrong. Its verdict decides what follows: `fix` becomes work for the pull request's author, `defer` a proposal a person accepts, `dismiss` is only recorded. Answers with the finding's offset."
    )]
    async fn work_finding(
        &self,
        Parameters(a): Parameters<WorkFindingArgs>,
    ) -> Result<String, String> {
        check_one_of(
            "severity",
            &a.severity,
            &["low", "medium", "high", "critical"],
        )?;
        check_one_of("verdict", &a.verdict, &["fix", "defer", "dismiss"])?;
        let item = self.item_or_held(a.item).await?;
        let reply = self
            .work()?
            .tool(
                "/v1/work/finding",
                with_key(
                    json!({
                        "item": item,
                        "severity": a.severity,
                        "file": a.file,
                        "line": a.line,
                        "title": a.title,
                        "scenario": a.scenario,
                        "verdict": a.verdict,
                    }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Answer the triage item you hold: propose a tier for the item it triages and say why in one line. Name `duplicate_of` if it repeats another item, `depends_on` only for items that must be done first (the item stays Blocked until they are), `related` for items that merely belong together or should be scheduled alike (nothing is blocked), and `split` for the titles it should be cut into. If you cannot settle it, set `unclear` to `scope`, `repo` or `acceptance` and it goes to a person as a question. This is a proposal; a person accepts or edits it. Set `item_type`, `area`, `size` and `needs` (what an agent must be able to do, such as `azure` or `gpu`) from the vocabulary in the rules work_next or work_rules returned; a value outside it is refused. Always set `size`, and say in `why` what drove it. Sizing rubric: S is one file or one function, no new behaviour to design; M is a few files in one crate, a clear approach; L touches several crates or a wire or log format, concurrency or durability, or a security boundary; XL needs a design first, has real unknowns, or should be split (also set `split`). When unsure between two sizes pick the larger. Supervisors route work to a model by size. Complete the triage item after."
    )]
    async fn work_triage(
        &self,
        Parameters(a): Parameters<WorkTriageArgs>,
    ) -> Result<String, String> {
        if let Some(u) = &a.unclear {
            check_one_of("unclear", u, &["scope", "repo", "acceptance"])?;
        }
        let item = self.item_or_held(a.item).await?;
        let reply = self
            .work()?
            .tool(
                "/v1/work/triage",
                with_key(
                    json!({
                        "item": item,
                        "tier": a.tier,
                        "why": a.why,
                        "duplicate_of": a.duplicate_of,
                        "unclear": a.unclear,
                        "depends_on": a.depends_on.unwrap_or_default(),
                        "related": a.related.unwrap_or_default(),
                        "split": a.split.unwrap_or_default(),
                        "item_type": a.item_type,
                        "area": a.area,
                        "size": a.size,
                        "needs": a.needs,
                    }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "End the final review you hold with a recommendation, `merge` or `block`, and why. You cannot recommend a merge while a fix a review asked for is open. A person decides whether to merge. Complete the review after."
    )]
    async fn work_verdict(
        &self,
        Parameters(a): Parameters<WorkVerdictArgs>,
    ) -> Result<String, String> {
        check_one_of("verdict", &a.verdict, &["merge", "block"])?;
        let item = self.item_or_held(a.item).await?;
        let reply = self
            .work()?
            .tool(
                "/v1/work/verdict",
                with_key(
                    json!({ "item": item, "verdict": a.verdict, "why": a.why, "head": a.head }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "End the select review you hold by picking the contender its root goes on from: the finished contender whose branch best does what the root asks, and why. Read the contenders and their branches with work_context first. Complete the review after."
    )]
    async fn work_select(
        &self,
        Parameters(a): Parameters<WorkSelectArgs>,
    ) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let reply = self
            .work()?
            .tool(
                "/v1/work/select",
                with_key(
                    json!({ "item": item, "winner": a.winner, "why": a.why }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Read the standing rules in effect for an item you hold: the text to follow and the checks to run before you push, with their version. They come with work_next too; call this to see them again. You cannot change them."
    )]
    async fn work_rules(&self, Parameters(a): Parameters<WorkRulesArgs>) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let reply = self
            .work()?
            .tool("/v1/work/rules/read", json!({ "item": item }))
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Read the holdout scenarios of the verify item you hold: each one's name, its text and any result recorded, with the head and the scenarios version to run them on. Only the holder of a verify item reads them, and never an agent that worked on the change. Keep the text to yourself: never copy it into a note, a finding, a commit or a pull request."
    )]
    async fn work_scenarios(
        &self,
        Parameters(a): Parameters<WorkScenariosArgs>,
    ) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let reply = self
            .work()?
            .tool("/v1/work/scenarios/read", json!({ "item": item }))
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Record the result of one holdout scenario on the verify item you hold: `passed`, `failed` or `unknown`, on the item's head, with an optional short note and link. One result per scenario. A failure opens a fix that names the scenario only. Complete the item once every scenario has a result."
    )]
    async fn work_scenario_result(
        &self,
        Parameters(a): Parameters<WorkScenarioResultArgs>,
    ) -> Result<String, String> {
        check_one_of("result", &a.result, &["passed", "failed", "unknown"])?;
        let item = self.item_or_held(a.item).await?;
        let reply = self
            .work()?
            .tool(
                "/v1/work/scenarios/result",
                with_key(
                    json!({
                        "item": item,
                        "head": a.head,
                        "scenario": a.scenario,
                        "result": a.result,
                        "note": a.note.unwrap_or_default(),
                        "url": a.url.unwrap_or_default(),
                    }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Read the ruling set of the feature the item you hold is under: its version, the spec commit, and every current ruling with its text. The claim carried the set; work_extend, work_progress, work_context and every other write about the item say `rulings_moved` when a decider has changed it since. Read it again here, then set `ack` to true to say you did, which moves the item's built-on version up. Read only otherwise. Refused for an item under no feature."
    )]
    async fn work_rulings(
        &self,
        Parameters(a): Parameters<WorkRulingsArgs>,
    ) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let reply = self
            .work()?
            .tool("/v1/work/rulings", json!({ "item": item, "ack": a.ack }))
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Propose a ruling on the feature the item you hold is under. It commits nothing: a decider reads it in KBL and accepts or rejects it, and you cannot do either. Give a title and the text, and the spec section's heading slug if it is about one. When your change adds a link between components, name it in `edges` and say why in the text: the request does not merge until a person covers it. At most 3 of yours are open at once on one feature; more is refused as `limit_reached` until a decider answers. Refused for an item you do not hold, an item under no feature, and a closed feature."
    )]
    async fn work_propose_ruling(
        &self,
        Parameters(a): Parameters<WorkProposeRulingArgs>,
    ) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let mut body = json!({ "item": item, "title": a.title, "text": a.text });
        if let Some(section) = a.section {
            body["section"] = json!(section);
        }
        if let Some(edges) = a.edges {
            body["edges"] = edges
                .iter()
                .map(|e| json!({ "from": e.from, "to": e.to }))
                .collect();
        }
        let reply = self
            .work()?
            .tool("/v1/work/rulings/propose", with_key(body, a.request_key))
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Read what you need to map the feature above the `analysis` item you hold: its docs with ingest's last summary of each (never the file's text), the rels by hand and derived, the files the docs name that are not linked, the items with their stage and doc links, the edges, the link proposals so far (`mine` marks yours), and `code_index`: per repo the commit of the call graph in force, the code symbols items link and the items that link one symbol in common. Read only. Refused for an item you do not hold or that is not an `analysis` item."
    )]
    async fn work_docs(&self, Parameters(a): Parameters<WorkDocsArgs>) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let reply = self
            .work()?
            .tool("/v1/work/docs", json!({ "item": item }))
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Propose a link on the feature above the `analysis` item you hold: an edge (one item waits for another), which doc an item changes or reads, a file to link as a doc, a rel between two docs, or a code symbol an item will change. It binds nothing: a triager accepts or rejects it in KBL, and you cannot do either. The tracker checks it as the record an accept would write, so a cycle, a doc that is not linked or an item outside the feature is refused, and so is the same link while one like it is open. At most 40 of yours are open at once on one feature and 200 in all; more is refused as `limit_reached`."
    )]
    async fn work_propose_link(
        &self,
        Parameters(a): Parameters<WorkProposeLinkArgs>,
    ) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        if !a.link.is_object() {
            return Err("link is an object with `what` and the fields of that kind".into());
        }
        let body = json!({ "item": item, "link": a.link, "reason": a.reason, "docs": a.docs });
        let reply = self
            .work()?
            .tool("/v1/work/docs/propose", with_key(body, a.request_key))
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Propose the one change the `retro` item you hold arrives at: new text for the repo's rules, a new rules check (with the CI check that runs it, if any), an edit to a work procedure, or a review check (`kind: review_check` with `name`, `paths` globs, `text` and an optional `tier`) when review comments are about one concern a reviewer could check for. Cite the signals it rests on by their offsets. It changes nothing: a person accepts or rejects it in KBL, and you cannot do either. One proposal per retro; complete the item without one if the signals share no cause."
    )]
    async fn work_retro_propose(
        &self,
        Parameters(a): Parameters<WorkRetroProposeArgs>,
    ) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        if !a.change.is_object() {
            return Err("change is an object with `kind` and the fields of that kind".into());
        }
        let body = json!({ "item": item, "change": a.change, "why": a.why, "signals": a.signals });
        let reply = self
            .work()?
            .tool("/v1/work/retro/propose", with_key(body, a.request_key))
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Leave a finding on the thread of the feature the item you hold is under: something you found while working that the deciders should know. At most 5 an attempt. A finding commits nothing and does not hold the feature's light. Read the findings back with work_context."
    )]
    async fn work_feature_finding(
        &self,
        Parameters(a): Parameters<WorkFeatureFindingArgs>,
    ) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let body = json!({ "item": item, "text": a.text });
        let reply = self
            .work()?
            .tool("/v1/work/rulings/finding", with_key(body, a.request_key))
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Keep the claim on the item you hold standing. For an item under a feature it also answers `rulings_moved` when a decider changed the set; call work_rulings to read what changed. work_next already does this every 30 seconds, with the latest `usage` you gave; call it only to check the claim. Once the root's cost budget is spent the tracker ends the claim (`over_budget`): stop, the item waits for a person. `line_stopped` means a person or a red default branch stopped the repo's line since your claim: you keep the item and may finish it."
    )]
    async fn work_extend(
        &self,
        Parameters(a): Parameters<WorkExtendArgs>,
    ) -> Result<String, String> {
        let work = self.work()?;
        if let Some(u) = a.usage {
            work.report_usage(&a.item, usage_so_far(u)?).await?;
        }
        work.extend(&a.item).await
    }

    #[tool(
        description = "Finish the item you hold and report what each model used. It is refused while the item has open children. A fix by a worker bound to a project needs its pull request recorded first with work_progress; if no change is needed, ask with work_ask instead. If only workflow runs are still to finish, name them in `runs`: you are free at once, the item waits on them, moves on when they all succeed, and a failed one becomes fix work."
    )]
    async fn work_complete(
        &self,
        Parameters(a): Parameters<WorkCompleteArgs>,
    ) -> Result<String, String> {
        let mut body = charge(a.usage, a.cost_micros);
        if let Some(runs) = a.runs {
            body["runs"] = json!(runs);
        }
        self.work()?.complete(&a.item, body).await
    }

    #[tool(
        description = "Hand the item you hold back. Say why with `why`: `failed` (the default) uses one of the item's two tries and another agent can take it now; `waits_on_person` or `waits_on_outside` (credit, an outage) uses no try and parks the item in Needs you until a person moves it back. Use a wait only for a real wait. If your claim lapsed while you waited, you can still send a wait once. For a question, use work_ask, never your host's chat."
    )]
    async fn work_release(
        &self,
        Parameters(a): Parameters<WorkReleaseArgs>,
    ) -> Result<String, String> {
        if let Some(w) = &a.why {
            check_one_of("why", w, &["failed", "waits_on_person", "waits_on_outside"])?;
        }
        self.work()?
            .release(&a.item, a.reason, a.why, charge(a.usage, a.cost_micros))
            .await
    }

    #[tool(
        description = "Create work under the item you hold: split, augment, question or test, live at once and counted against the root's budget. Use `proposal` for a bug or task outside this item; a person decides whether it becomes work. Use `prerequisite` when you cannot go on until work in another repo is done: give target_source, target_repo, title and why, or `existing` for an item that is already there. It ends your claim as blocked without costing a try, and the item comes back to Ready when the work is done (`done_when`: merged or released). While you hold a triage item, a `prerequisite` is for the item you are triaging: that item waits, you keep your claim and `usage` is ignored (report it when you complete), so post what it needs from other repos before you answer with work_triage. Sending the same key again is safe."
    )]
    async fn work_post(&self, Parameters(a): Parameters<WorkPostArgs>) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        if a.work != "prerequisite" {
            let reply = self
                .work()?
                .tool(
                    "/v1/work/post",
                    with_key(
                        json!({ "item": item, "key": a.key, "work": a.work, "title": a.title }),
                        a.request_key.clone(),
                    ),
                )
                .await?;
            return Ok(reply.to_string());
        }
        let why = match a.why {
            Some(w) => Some(self.content(w).await?),
            None => None,
        };
        let evidence: Vec<_> = a
            .evidence
            .unwrap_or_default()
            .into_iter()
            .map(|e| json!({ "stream": e.stream, "offset": e.offset }))
            .collect();
        // The claim ends with this call unless it is triage, so the keep-alive stops with it.
        self.work()?
            .finish_post(
                &item,
                json!({
                    "item": item, "key": a.key, "work": a.work, "title": a.title,
                    "target_source": a.target_source, "target_repo": a.target_repo,
                    "why": why, "evidence": evidence, "existing": a.existing,
                    "done_when": a.done_when.unwrap_or_else(|| "merged".into()),
                    "usage": a.usage.unwrap_or_default(),
                    "cost_micros": a.cost_micros,
                }),
            )
            .await
    }

    #[tool(
        description = "Make one item wait on another. Use it to order the children you posted. Refused if it would make a cycle."
    )]
    async fn work_link(&self, Parameters(a): Parameters<WorkLinkArgs>) -> Result<String, String> {
        let reply = self
            .work()?
            .tool(
                "/v1/work/link",
                with_key(
                    json!({ "item": a.item, "to": a.waits_on }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Read what is known about an item (context entries and notes people left), or add a context entry with `entry` and `text`. Read before you start. Under a feature, the read says `rulings_moved` when a decider changed the ruling set since your work began."
    )]
    async fn work_context(
        &self,
        Parameters(a): Parameters<WorkContextArgs>,
    ) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        match (a.entry, a.text) {
            (Some(entry), Some(text)) => {
                let text = self.content(text).await?;
                let reply = self
                    .work()?
                    .tool(
                        "/v1/work/context/add",
                        with_key(
                            json!({ "item": item, "entry": entry, "text": text }),
                            a.request_key.clone(),
                        ),
                    )
                    .await?;
                Ok(reply.to_string())
            }
            (None, None) => {
                let mut reply = self
                    .work()?
                    .tool("/v1/work/context", json!({ "item": item }))
                    .await?;
                self.inline_artifacts(&mut reply).await;
                Ok(reply.to_string())
            }
            _ => Err("give both entry and text to add context, or neither to read it".into()),
        }
    }

    #[tool(
        description = "Record a plan, a branch or a pull request on the item you hold, so a person can see how it is going. Under a feature, the answer says `rulings_moved` when a decider changed the ruling set since your work began: read it with work_rulings before you go on. Give `usage`, what each model used so far, as you go: the claim's extensions carry it and the tracker charges it against the root's budget. With only `usage` nothing is recorded but the usage. Once the budget is spent the tracker ends the claim."
    )]
    async fn work_progress(
        &self,
        Parameters(a): Parameters<WorkProgressArgs>,
    ) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let usage = a.usage.map(usage_so_far).transpose()?;
        let only_usage = a.note.is_empty() && a.branch.is_none() && a.pr.is_none();
        if let Some(u) = usage {
            self.work()?.report_usage(&item, u).await?;
            if only_usage {
                return Ok(
                    json!({ "item": item, "usage": "kept for the next extension" }).to_string(),
                );
            }
        }
        let note = self.content(a.note).await?;
        let reply = self
            .work()?
            .tool(
                "/v1/work/progress",
                with_key(
                    json!({ "item": item, "note": note, "branch": a.branch, "pr": a.pr }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Record a decision before you act on it: the phase, what you know so far, what you chose and why, and the commit you stand on. Commit your work first: a person can fork a redo from this decision, and it starts from that commit. Set `assumed` when you chose something a person might have chosen differently, instead of asking: the handoff and the review list it. Answers with the decision's offset, which an edit cites."
    )]
    async fn decide(&self, Parameters(a): Parameters<DecideArgs>) -> Result<String, String> {
        check_decision(&a.phase, &a.so_far, &a.why, &a.commit)?;
        let item = self.item_or_held(a.item).await?;
        let evidence = serde_json::to_value(a.evidence.unwrap_or_default()).unwrap_or(Value::Null);
        let reply = self
            .work()?
            .tool(
                "/v1/work/decide",
                with_key(
                    json!({
                        "item": item,
                        "phase": a.phase,
                        "so_far": a.so_far,
                        "question": a.question.unwrap_or_default(),
                        "options": a.options.unwrap_or_default(),
                        "chosen": a.chosen.unwrap_or_default(),
                        "why": a.why,
                        "commit": a.commit,
                        "evidence": evidence,
                        "revert_check": a.revert_check,
                        "assumed": a.assumed.unwrap_or(false),
                    }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Record a command you ran: the command, its exit code and its output. Long output is stored for you. Answers with the step's offset."
    )]
    async fn record_step(
        &self,
        Parameters(a): Parameters<RecordStepArgs>,
    ) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let output = self.content(a.output).await?;
        let reply = self
            .work()?
            .tool(
                "/v1/work/step",
                with_key(json!({ "item": item, "command": a.command, "exit_code": a.exit_code, "output": output }), a.request_key.clone()),
            )
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Record a code change you made: the file, the hunk, and the decision it carries out. Record the decision first."
    )]
    async fn edit(&self, Parameters(a): Parameters<EditArgs>) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let hunk = self.content(a.hunk).await?;
        let reply = self
            .work()?
            .tool(
                "/v1/work/edit",
                with_key(
                    json!({ "item": item, "file": a.file, "hunk": hunk, "decision": a.decision }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply.to_string())
    }

    #[tool(
        description = "Ask a person a question you cannot settle yourself. This is the only way to ask: never ask in your host's chat or its question prompt, which nobody watching the tracker sees. Offer options when the answer is a choice; they can always type something else. Asking ends your claim without using a try, so call work_next for other work. The item waits in Needs you until they answer, then goes back to Ready with the question and the answer in its context. If your claim lapsed while you worked, you can still ask once. Each tree has a small ask budget, 5 unless a person sets it: past it the ask is refused as `asks_spent`, and you decide with `work_decide` and `assumed: true` and go on. Ask only what you cannot reasonably assume. Answers with the question's offset."
    )]
    async fn work_ask(&self, Parameters(a): Parameters<WorkAskArgs>) -> Result<String, String> {
        let item = self.item_or_held(a.item).await?;
        let text = self.content(a.question).await?;
        // The question ends the claim, so the keep-alive stops with it.
        let reply = self
            .work()?
            .finish_tool(
                "/v1/work/ask",
                &item,
                with_key(
                    json!({
                        "item": item,
                        "text": text,
                        "options": a.options.unwrap_or_default(),
                        "default": a.default,
                        "usage": a.usage.unwrap_or_default(),
                        "cost_micros": a.cost_micros,
                    }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply)
    }

    #[tool(
        description = "Answer a question on an item while you hold a `question` item under it. Pick one of its options with `chosen`, or write free text. Cite the records your answer rests on."
    )]
    async fn work_answer(
        &self,
        Parameters(a): Parameters<WorkAnswerArgs>,
    ) -> Result<String, String> {
        let text = self.content(a.answer).await?;
        let evidence = serde_json::to_value(a.evidence.unwrap_or_default()).unwrap_or(Value::Null);
        let reply = self
            .work()?
            .tool(
                "/v1/work/answer",
                with_key(
                    json!({
                        "item": a.item,
                        "question": a.question,
                        "text": text,
                        "chosen": a.chosen,
                        "evidence": evidence,
                    }),
                    a.request_key.clone(),
                ),
            )
            .await?;
        Ok(reply.to_string())
    }
}

impl Server {
    /// The item the call names, or the one this agent holds.
    async fn item_or_held(&self, item: Option<String>) -> Result<String, String> {
        match item {
            Some(i) => Ok(i),
            None => self
                .work()?
                .held_item()
                .await
                .ok_or_else(|| "you hold no item; name one or call work_next".to_owned()),
        }
    }

    /// Short text stays in the record; longer text is stored as an artifact first.
    async fn content(&self, text: String) -> Result<Content, String> {
        self.tasks.content(text).await
    }

    /// Replaces each `{"artifact": id}` in a reply with the text it names.
    async fn inline_artifacts(&self, value: &mut Value) {
        let mut ids = Vec::new();
        collect_artifacts(value, &mut ids);
        let mut texts = std::collections::HashMap::new();
        for id in ids {
            let text = self.tasks.artifact_text(&id).await;
            texts.insert(id, text);
        }
        swap_artifacts(value, &texts);
    }

    fn supervise(&self) -> Result<&Supervisor<Http>, String> {
        self.supervise.as_ref().ok_or_else(|| {
            "the supervise tools are not set up: start kbl-mcp with KBL_SUPERVISE_CONFIG and a tracker"
                .to_owned()
        })
    }

    fn work(&self) -> Result<&Work<Http>, String> {
        self.work.as_ref().ok_or_else(|| {
            "the work tools are not set up: start kbl-mcp with KBL_TRACKER_URL and KBL_TRACKER_TOKEN"
                .to_owned()
        })
    }
}

/// The body of a write, with the caller's request key when it sent one.
fn with_key(mut body: Value, key: Option<String>) -> Value {
    if let Some(key) = key {
        body["request_key"] = key.into();
    }
    body
}

const PHASES: [&str; 5] = ["understand", "reproduce", "cause", "fix", "verify"];

fn check_phase(phase: &str) -> Result<(), String> {
    if PHASES.contains(&phase) {
        Ok(())
    } else {
        Err(format!(
            "phase is {phase:?}; use one of {}",
            PHASES.join(", ")
        ))
    }
}

/// A redo starts from a decision's `so_far` and `commit`, so neither may be blank.
/// A blank `so_far` or `commit` is refused with the tracker's own
/// `refused: missing_field`, so callers see one answer whichever side checks.
fn check_decision(phase: &str, so_far: &str, why: &str, commit: &str) -> Result<(), String> {
    check_phase(phase)?;
    if so_far.trim().is_empty() {
        return Err("refused: missing_field: so_far is needed".into());
    }
    if why.trim().is_empty() {
        return Err("why is needed".into());
    }
    if commit.trim().is_empty() {
        return Err(
            "refused: missing_field: commit is needed; commit your work first, a redo starts from it"
                .into(),
        );
    }
    Ok(())
}

fn check_one_of(name: &str, value: &str, allowed: &[&str]) -> Result<(), String> {
    if allowed.contains(&value) {
        Ok(())
    } else {
        Err(format!(
            "{name} is {value:?}; use one of {}",
            allowed.join(", ")
        ))
    }
}

fn collect_artifacts(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => match map.get("artifact").and_then(Value::as_str) {
            Some(id) => out.push(id.to_owned()),
            None => map.values().for_each(|v| collect_artifacts(v, out)),
        },
        Value::Array(a) => a.iter().for_each(|v| collect_artifacts(v, out)),
        _ => {}
    }
}

fn swap_artifacts(v: &mut Value, texts: &std::collections::HashMap<String, String>) {
    match v {
        Value::Object(map) => {
            let id = map
                .get("artifact")
                .and_then(Value::as_str)
                .map(str::to_owned);
            match id.and_then(|id| texts.get(&id)) {
                Some(text) => *v = json!({ "text": text }),
                None => map.values_mut().for_each(|v| swap_artifacts(v, texts)),
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| swap_artifacts(v, texts)),
        _ => {}
    }
}

/// The span for one tool call. Named like the metrics label: a name outside
/// the tool list is `unknown`, so a caller cannot mint span names or values.
fn tool_span(
    router: &rmcp::handler::server::router::tool::ToolRouter<Server>,
    tool: &str,
) -> tracing::Span {
    let tool = if router.has_route(tool) {
        tool
    } else {
        "unknown"
    };
    tracing::info_span!(
        "mcp.tool",
        otel.name = format!("mcp.tool {tool}"),
        tool,
        outcome = tracing::field::Empty,
    )
}

#[tool_handler]
impl ServerHandler for Server {
    async fn call_tool(
        &self,
        request: rmcp::model::CallToolRequestParams,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
    ) -> Result<rmcp::model::CallToolResponse, rmcp::ErrorData> {
        let router = Self::tool_router();
        let tool = request.name.to_string();
        let known = router.has_route(&tool);
        let started = std::time::Instant::now();
        let span = tool_span(&router, &tool);
        let tcc = rmcp::handler::server::tool::ToolCallContext::new(self, request, context);
        let result = router.call(tcc).instrument(span.clone()).await;
        crate::metrics::tool_finished(&tool, known, started.elapsed(), &result);
        span.record("outcome", crate::metrics::outcome(&result));
        result
    }

    fn get_info(&self) -> ServerConfig {
        let info = ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("kbl-mcp", env!("CARGO_PKG_VERSION")));
        match &self.instructions {
            Some(text) => info.with_instructions(text.clone()),
            None => info,
        }
    }
}

#[cfg(test)]
mod tests;
