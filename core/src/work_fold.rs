//! The fold from a prefix of `work.events` to item state.
//!
//! Pure: no clock, no I/O, no model. [`State::apply`] takes one record and
//! either changes the state or returns why it did not. A rejected record is
//! kept in [`State::rejections`], which is the validation view: what a record
//! would have done had the tracker let it through. The live tracker and a
//! replay run the same code, so they agree by construction.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::artifact::ArtifactId;
use crate::names::{AgentName, ItemId, Key};
use crate::work::{
    Actor, Assignee, CloseWhy, DoneWhen, Evidence, FORMAT, FORMAT_V1, FORMAT_V4, FORMAT_V5,
    FORMAT_V6, FORMAT_V8, FORMAT_V13, FORMAT_V14, FORMAT_V21, FORMAT_V25, FORMAT_V27, FORMAT_V30,
    FORMAT_V38, FORMAT_V41, FORMAT_V45, FORMAT_V46, FORMAT_V55, FindingVerdict, MAX_ASK_OPTION_LEN,
    MAX_ASK_OPTIONS, MAX_BLOCK_REASON, MAX_BLOCK_RESOURCE, MAX_CHECK_BYTES, MAX_FINDING_FILE,
    MAX_FINDING_TITLE, MAX_FINDINGS, MAX_MAIN_REPOS, MAX_MAIN_SUSPECTS, MAX_POOL_REASON,
    MAX_PR_REF, MAX_RELATED, MAX_REVERT_TEST, MAX_REVIEWER, MAX_REVIEWS_PER_ROOT, MAX_RULE_CHECKS,
    MAX_RULE_SCOPES, MAX_RULES_TEXT, MAX_RUN_CONCLUSION, MAX_RUN_WANTS, MAX_SCENARIO, MAX_TITLE,
    MAX_USAGE_ENTRIES, MAX_VERDICT_WHY, MAX_WAIT_RUNS, MAX_WORKERS_PER_SUPERVISOR, MainState,
    MergeVerdict, Mergeable, NewPrerequisite, OVER_BUDGET, PrChecks, PrPhase, PrReview, PrSnapshot,
    PriceUnit, RUN_NOT_FOUND, RUN_SUCCESS, RefusalReason, ReleaseWhy, ReviewPass, ReviewSpec,
    RunWanted, SUPERVISOR_GONE, TIERS, Target, Then, Unclear, Usage, WORK_EVENTS, WorkKind,
    WorkLogged, WorkRecord, is_run_url, valid_review_tier,
};
use crate::work::{
    CheckResult, CheckRun, ClassDim, DEFAULT_SIZES, MAX_BRANCH_UPDATES, MAX_CHECK_LOG,
    MAX_CHECK_NAME, MAX_CHECK_URL, MAX_EVIDENCE_CHECKS, MAX_FAILED_JOBS, MAX_FLAKE_ISSUE,
    MAX_FLAKE_PATTERN, MAX_FLAKES, MAX_HEAD, MAX_LABEL_LEN, MAX_LABELS, MAX_MILESTONE_LEN,
    MAX_NEEDS, Vocabulary, WorkerEnvironment, plain_class_value,
};

mod architecture;
mod architecture_drift;
mod architecture_history;
mod auto_merge;
mod baselines;
mod check_flips;
mod code;
mod contenders;
mod decide;
mod deploys;
mod docs;
mod feature;
mod fixes;
mod flows;
mod graph;
mod holdouts;
mod human_wait;
mod incidents;
mod lanes;
mod lines;
mod projects;
mod retro;
mod review_checks;
mod snapshots;
mod structure;
mod trust;
mod usage;
mod verification;
mod waiting_since;
mod work_map;

pub use snapshots::{
    Anchor, FOLD_REV, Lineage, SNAPSHOT_EVERY, Saved, Snapshot, Snapshots, fold_to,
};

#[cfg(test)]
mod tests;

pub use architecture::{ArchitectureNote, ArchitectureScope};
pub use architecture_drift::{DriftPoint, MAX_DRIFT_POINTS, RepoDrift};
pub use architecture_history::{
    ArchitectureChange, ArchitectureHistory, MAX_ARCHITECTURE_CHANGES, MAX_CHANGE_ROOTS,
};
pub use auto_merge::{AutoMerge, AutoMergeNote, Trip, TripWhy};
pub use baselines::{
    Baseline, Baselines, LaneBaseline, MAX_REWORK_PATHS, MAX_REWORKED, Reworked, StationBaseline,
};
pub use check_flips::CheckFlips;
pub use code::{CodeIndex, CodeRead, CodeWork, IndexError, IndexFile, ItemCode};
pub use contenders::Selection;
pub use decide::{
    DecideCmd, DecideNote, LoginChallengeNote, LoginMap, Verdict, challenge_digest, decide_digest,
};
pub use deploys::{Deploy, Revert, RollBack, env_ok, sha_ok};
pub use docs::{
    Derived, DerivedEdge, DerivedRel, Doc, DocFile, DocPr, DocReadError, DocRel, DocSave, DocSpace,
    HandEdge, ItemDoc, LinkState, Overlap, ProposedLink, QueuedLink, Rule, SaveState, UnlinkedRef,
    summary_rels,
};
pub use feature::{
    BudgetLeft, DocError, Feature, FeatureClosure, FeatureLight, Light, Plan, PlanItem,
    ProposalState, PublishPreview, PublishSplit, Ruling, RulingProposal, SpecCommit, SpecLink,
    Stale, ThreadNote, WriteBack, WriteBackState, preview_publish,
};
pub use flows::{FlowOverlay, FlowStep, StepItem, StepStatus};
pub use graph::{EdgeKind, FeatureGraph, GraphEdge, NotApplied};
pub use holdouts::{HoldoutOutcome, HoldoutResults, Holdouts, VerifySpec};
pub use human_wait::{HumanWaitStats, KindStats, QueueEntry, WaitKind};
pub use incidents::{
    Attribution, DEFAULT_WINDOW_HOURS, Incident, IncidentKey, IncidentWindow, MAX_INCIDENTS,
    MAX_ROOT_INCIDENTS, MAX_SUSPECTS, Suspect, SuspectChange, Suspects,
};
pub use lanes::{
    BUILT_IN_HIGH, ChangesNote, Disagreed, Disagreement, DisagreementCount, LaneBy, LaneCount,
    LaneGate, LaneOutcome, LaneRules, LaneStats, LaneView, LaneWhy, MAX_DISAGREED, MAX_GATE_ROOTS,
    check_lane_rules, glob_matches,
};
pub use lines::{Line, LineCause, LineStint, LineStop};
pub use projects::{MAX_ANCESTORS, Project, ProjectCount};
pub use retro::{
    MAX_SEEN_COMMENTS, RetroDecision, RetroNote, RetroProposal, RetroScope, RetroSignal,
    SignalKind, largest_comment_group, retro_count,
};
pub use review_checks::{
    CheckBrief, MAX_CHECK_PATHS, ReviewChecks, check_matches, check_review_checks,
};
pub use structure::{CoveredEdge, MAX_ROOT_APPROVED, StructureNote, StructureView};
pub use trust::{MIN_SAMPLE, TrustStats};
pub use usage::Reported;
pub use verification::{RevertProof, Verification};
pub use waiting_since::WaitingSince;
pub use work_map::{Lane, LaneKind, LinkKind, MAX_MAP_NODES, MapLink, MapNode, WorkMap};

const DEFAULT_MAX_ITEMS: u32 = 12;
const DEFAULT_MAX_DEPTH: u8 = 3;
const DEFAULT_COST_MICROS: u64 = 10_000_000;
const DEFAULT_REDOS: u8 = 3;
/// Questions a tree may put to a person before its agents must decide and
/// mark the choice assumed (format 46). A person's `budget_set` moves it.
const DEFAULT_ASKS: u32 = 5;
/// Assumed decisions a root lists for the handoff and review. More are still
/// decisions on their paths and are counted.
const MAX_ASSUMPTIONS: usize = 20;
/// Bytes of an assumption's question and choice kept in the state, and of its why.
const ASSUMPTION_TEXT: usize = 200;
const ASSUMPTION_WHY: usize = 500;
/// Claims one attempt may take, counting the first: a retry after a release,
/// a lapse or a give-up is the second.
const ATTEMPTS_ALLOWED: u32 = 2;
/// Attempts that may be open on one item at once: the current one and the one compared with it.
const OPEN_ATTEMPTS: usize = 2;
const DEFAULT_TIER: u8 = 2;
/// Longest rule name an `accepted` record carries as its triage-skipped reason.
const MAX_RULE_NAME: usize = 120;
/// What one attempt may write, per kind. A looping agent is refused at the cap
/// instead of filling the stream.
const MAX_DECISIONS: usize = 200;
const MAX_STEPS: usize = 500;
const MAX_EDITS: usize = 500;
const MAX_PROGRESS: u32 = 100;
const MAX_CONTEXT: u32 = 100;
const MAX_QUESTIONS: u32 = 20;
const MAX_ANSWERS: u32 = 10;
const MAX_LINKS: u32 = 100;
/// Distinct repos that may be reported unreadable at once.
const MAX_STALLS: usize = 64;
/// Children and proposals together.
const MAX_POSTS: u32 = 24;
/// Proposals an agent has waiting for a person, over all its attempts.
const MAX_PENDING_PER_AGENT: usize = 16;
/// Proposals waiting for a person that came from work under one root.
const MAX_PENDING_PER_ROOT: usize = 8;
/// Different triage answers one attempt may log. A repeat of the answer on record is not counted.
const MAX_TRIAGES: u32 = 4;
/// Distinct agents remembered as having worked an item, for the self-review rule.
const MAX_WORKERS: usize = 32;

/// Most `check_failed` records one root keeps. Past it a failure is refused
/// and the item waits in Needs you on the red check as before.
const MAX_CHECK_FAILURES: usize = 32;

/// A root's work budget. Agent records only ever lower it; a person's
/// `budget_set` is the one way up.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    pub items_left: u32,
    pub max_depth: u8,
    pub cost_left_micros: u64,
    /// Redos one item may take. A limit, not a pool, so it never counts down.
    pub redos_per_item: u8,
    /// Questions the tree may still put to a person. None until the first
    /// question from format 46, which draws from `DEFAULT_ASKS`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks_left: Option<u32>,
}

impl Budget {
    fn for_new_root() -> Self {
        Budget {
            // The root takes one of the tree's slots.
            items_left: DEFAULT_MAX_ITEMS - 1,
            max_depth: DEFAULT_MAX_DEPTH,
            cost_left_micros: DEFAULT_COST_MICROS,
            redos_per_item: DEFAULT_REDOS,
            asks_left: None,
        }
    }
}

/// A choice an agent made without asking, kept on the root for the handoff
/// and the review (format 46). Texts are cut to the state's bounds; the
/// decision at `offset` holds them whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assumption {
    pub offset: u64,
    pub item: ItemId,
    pub attempt: u32,
    pub question: String,
    pub chosen: String,
    pub why: String,
}

/// What claims cost, summed over the reports that end or pause them (`done`,
/// `released`, `gave_up`, `question`, `prerequisite`). Derived from the
/// items, so it needs no record of its own.
///
/// From format 8 a report's cost is its usage priced with the prices in effect
/// when it was logged, or its floor if that is more. Below format 8 it is the
/// `cost_micros` the report carried.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spend {
    /// Everything charged, floors and costs reported before format 8 included.
    pub total_micros: u64,
    /// Per root, over the root and everything under it.
    pub by_root: BTreeMap<ItemId, u64>,
    /// Reviews only, per the reviewer tier each one asked for.
    pub by_review_tier: BTreeMap<String, u64>,
    /// Per `source:repo` of the item's root. Work under a root with no repo is
    /// in the total and its root only.
    pub by_repo: BTreeMap<String, u64>,
    /// Usage and its priced cost per model. The total is more than their sum
    /// by the floors and by costs reported before format 8.
    #[serde(default)]
    pub by_model: BTreeMap<String, ModelSpend>,
    /// Models with usage that has no price yet. That usage is charged the
    /// floor until a `price_set` prices it, with the unit that waits.
    #[serde(default)]
    pub unpriced: BTreeSet<ModelUnit>,
    /// Every price set, by model, unit and start, so a page can show what is in
    /// effect, what is scheduled and how it changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prices: Vec<PriceEntry>,
}

/// A model's unit, as the usage that waits for a price names it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ModelUnit {
    pub model: String,
    pub unit: PriceUnit,
}

/// One `price_set` as recorded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceEntry {
    pub model: String,
    pub unit: PriceUnit,
    pub price_micros: u64,
    /// When it starts, in milliseconds.
    pub effective_from_ms: u64,
    /// The vendor day an import copied it from; none for a price a person typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
}

/// The latest `price_set` for a model and unit at the time asked about:
/// `prices_in_effect(now)` is what prices usage now, and `prices_in_effect(u64::MAX)`
/// is the latest set, including one that has not started yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceInEffect {
    pub model: String,
    pub unit: PriceUnit,
    pub price_micros: u64,
    /// When this price took effect, in milliseconds.
    pub since_ms: u64,
}

/// One model's usage and what the priced part of it cost.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSpend {
    #[serde(default)]
    pub input: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub cache_read: u64,
    #[serde(default)]
    pub cache_write: u64,
    /// AI credits, in thousandths.
    #[serde(default)]
    pub aic_milli: u64,
    /// The cost of the usage that has a price.
    #[serde(default)]
    pub cost_micros: u64,
    /// Some of the usage has no price yet.
    #[serde(default)]
    pub unpriced: bool,
}

impl ModelSpend {
    fn add_amount(&mut self, unit: PriceUnit, n: u64) {
        let slot = match unit {
            PriceUnit::Input => &mut self.input,
            PriceUnit::Output => &mut self.output,
            PriceUnit::CacheRead => &mut self.cache_read,
            PriceUnit::CacheWrite => &mut self.cache_write,
            PriceUnit::Aic => &mut self.aic_milli,
        };
        *slot = slot.saturating_add(n);
    }

    fn add(&mut self, o: &ModelSpend) {
        for (unit, n) in [
            (PriceUnit::Input, o.input),
            (PriceUnit::Output, o.output),
            (PriceUnit::CacheRead, o.cache_read),
            (PriceUnit::CacheWrite, o.cache_write),
            (PriceUnit::Aic, o.aic_milli),
        ] {
            self.add_amount(unit, n);
        }
        self.cost_micros = self.cost_micros.saturating_add(o.cost_micros);
        self.unpriced |= o.unpriced;
    }
}

/// A report with usage that had no price when it was logged. It was charged
/// the floor plus its priced part; a later price draws the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Unpriced {
    item: ItemId,
    root: ItemId,
    floor_micros: u64,
    /// The cost of the usage priced so far.
    priced_micros: u64,
    /// What the report was charged so far.
    charged_micros: u64,
    /// `(model, unit, amount)` still without a price.
    waiting: Vec<(String, PriceUnit, u64)>,
}

/// The latest `rules_set` for one scope: a repo, or a root in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesSet {
    pub target: Target,
    pub root: Option<ItemId>,
    pub text: Option<String>,
    pub checks: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocabulary: Option<Vocabulary>,
    /// The CI check that verifies each of `checks`, by command. Format 36.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<BTreeMap<String, String>>,
    /// The offset of the record, which is the version.
    pub version: u64,
}

/// One rules check in effect, the CI check that verifies it, and that
/// check's result on the current head.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleCheck {
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<CheckResult>,
}

/// The rules an item works under: the root's keys over the repo's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesInEffect {
    pub text: Option<String>,
    pub checks: Vec<String>,
    /// The CI check that verifies a rules check, from the same layer as
    /// `checks`, so a root's own checks never borrow the repo's mapping.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ci: BTreeMap<String, String>,
    /// What triage may classify with; the root's over the repo's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocabulary: Option<Vocabulary>,
    /// The newest of the records that contribute.
    pub version: u64,
    pub repo_version: Option<u64>,
    pub root_version: Option<u64>,
}

/// One workflow run an item waits on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitRun {
    pub url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wants: String,
    /// The run's conclusion, once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conclusion: Option<String>,
    /// The commit it ran on.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub head: String,
    /// The `fix_check` item its failure opened, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<ItemId>,
}

impl WaitRun {
    pub fn failed(&self) -> bool {
        self.conclusion.as_deref().is_some_and(|c| c != RUN_SUCCESS)
    }
}

/// The board column an item sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// An agent's out-of-scope proposal, waiting for a person.
    Proposed,
    /// Nobody has accepted it yet.
    Triage,
    NeedsYou,
    Blocked,
    Ready,
    Held,
    /// An attempt finished and nobody has closed the item.
    InReview,
    /// Merged, or finished work that needs no merge.
    Done,
    /// Dismissed, closed upstream, cancelled with its root, or a rejected proposal.
    Closed,
}

/// How an item ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Closure {
    Merged,
    /// A non-fix item whose attempt finished.
    Completed,
    Dismissed,
    Upstream,
    /// An ancestor was closed.
    Cancelled,
    Rejected,
}

/// Why an item is in Needs you.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NeedsYou {
    Question,
    OverBudget,
    /// A dependency was dismissed, rejected or cancelled. A person relinks or closes.
    DependencyDropped,
    /// The open attempt used its claims.
    TriesUsed,
    /// Every attempt was closed and none was redone.
    NoOpenAttempt,
    /// The upstream issue left its intake rule and nobody holds the item.
    LeftScope,
    /// A check on the pull request failed, which `Item::pr_status` names.
    CheckFailed,
    /// Triage could not settle what the item is, which `Item::ask` says.
    Unclear,
    /// A person moved it here with `flagged`.
    Flagged,
    /// A person recorded the merge and upstream shows the request not merged.
    MergeDisputed,
    /// A person took it: it would be Ready, and waits on them instead.
    Taken,
    /// The agent of a gated `split` has posted its plan: the children wait
    /// until a person approves it with `plan_approved` or closes the split.
    /// Format 44.
    PlanWaiting,
    /// The request is ready but for its structure: it adds links between
    /// components no person covered, or its architecture is not read on
    /// its head. Format 61.
    StructureRuling,
}

/// What the open question offers, kept so an answer can be checked and the
/// work that follows it can be built from the log alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    pub options: Vec<String>,
    pub default: Option<String>,
    /// The attempt that asked. Triage asks as attempt 0.
    pub attempt: u32,
    /// Set when the question is triage's: it could not settle the item.
    pub unclear: Option<Unclear>,
}

/// What an open pull request waits for, where the board words it specially.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrWaits {
    /// Checks pass and nobody has been asked to review.
    CiGreenNoReviewer,
    /// Approved and not merged: a person merges it.
    ApprovedNotMerged,
}

impl Item {
    /// Whether every run the item waited on succeeded; true when it waited on none.
    pub fn runs_passed(&self) -> bool {
        self.runs
            .iter()
            .all(|r| r.conclusion.as_deref() == Some(RUN_SUCCESS))
    }

    /// Made by a `prerequisite` record. A deferred finding also targets a
    /// repo and waits for a person, but is not one; neither is an item an
    /// agent wrote a `prerequisite` context entry onto.
    pub fn is_prerequisite(&self) -> bool {
        self.finding.is_none()
            && self
                .context
                .keys()
                .any(|k| k.as_str() == "prerequisite" && !self.context_agents.contains_key(k))
    }

    /// The attempt number a claim must name: the open attempt for a retry after a
    /// release, lapse or give-up, a new one otherwise.
    pub fn next_attempt(&self) -> u32 {
        let retry = self.pending_fork.is_none() && !self.paths.is_empty();
        if retry {
            self.open_path().map_or(1, |p| p.attempt)
        } else {
            self.paths.last().map_or(1, |p| p.attempt + 1)
        }
    }

    /// The try the next claim is: 1 for a first claim or a redo, one more than
    /// the open attempt's claims for a retry after a release, lapse or give-up.
    pub fn next_try(&self) -> u32 {
        let retry = self.pending_fork.is_none() && !self.paths.is_empty();
        match self.open_path() {
            Some(p) if retry => p.tries.saturating_add(1),
            _ => 1,
        }
    }

    /// The offset of the newest note on the item, addressed to an attempt or not.
    pub fn newest_note(&self) -> Option<u64> {
        let on_paths = self.paths.iter().flat_map(|p| p.human_inputs.iter());
        self.human_inputs.iter().chain(on_paths).max().copied()
    }

    /// The newest attempt that is not closed.
    pub fn open_path(&self) -> Option<&Path> {
        self.paths.iter().rev().find(|p| !p.closed)
    }
}

/// A snooze: when a person set it and until when My queue hides the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snooze {
    pub at_ms: u64,
    pub until_ms: u64,
    /// The reason the item waited when it was snoozed. A wait for another
    /// reason shows it again even when its start is unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<WaitKind>,
}

/// Who chose a class value. A person's choice is never replaced by triage or a rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClassBy {
    /// An intake rule mapped it from a label.
    Rule,
    Triage,
    Person,
}

/// One class value and who chose it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub value: String,
    pub by: ClassBy,
}

/// What a root's work needs and who chose it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeedSet {
    pub values: Vec<String>,
    pub by: ClassBy,
}

/// An item's type, area and size, and what its work needs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Class {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_type: Option<Tag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Tag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Tag>,
    /// What an agent must be able to do to take the root's work. Format 20.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<NeedSet>,
}

impl Class {
    pub fn is_empty(&self) -> bool {
        self.item_type.is_none()
            && self.area.is_none()
            && self.size.is_none()
            && self.needs.is_none()
    }

    /// The needs in force, empty when none.
    pub fn needs(&self) -> &[String] {
        self.needs.as_ref().map_or(&[], |n| &n.values)
    }

    /// Sets the needs for `by`, with the same precedence as a class value. An
    /// empty list from triage or a rule removes only what that actor set.
    fn set_needs(&mut self, values: Vec<String>, by: ClassBy) {
        let standing = self.needs.as_ref().map(|n| n.by);
        if by != ClassBy::Person && standing == Some(ClassBy::Person) {
            return;
        }
        if by == ClassBy::Rule && standing == Some(ClassBy::Triage) {
            return;
        }
        if values.is_empty() {
            // An empty list removes only what the same actor set.
            if by == ClassBy::Person || standing == Some(by) {
                self.needs = None;
            }
            return;
        }
        self.needs = Some(NeedSet { values, by });
    }

    /// Sets a value for `by`, unless a person chose the slot and `by` is not a person.
    fn set(&mut self, dim: ClassDim, value: String, by: ClassBy) {
        let slot = self.slot(dim);
        if by != ClassBy::Person && slot.as_ref().is_some_and(|t| t.by == ClassBy::Person) {
            return;
        }
        if by == ClassBy::Rule && slot.as_ref().is_some_and(|t| t.by == ClassBy::Triage) {
            return;
        }
        *slot = Some(Tag { value, by });
    }

    fn slot(&mut self, dim: ClassDim) -> &mut Option<Tag> {
        match dim {
            ClassDim::Type => &mut self.item_type,
            ClassDim::Area => &mut self.area,
            ClassDim::Size => &mut self.size,
        }
    }
}

/// Upstream's labels, cut to what an item keeps: at most [`MAX_LABELS`],
/// each at most [`MAX_LABEL_LEN`] bytes, with empty and repeated ones dropped
/// (repeats judged without regard to case).
pub fn clean_labels(labels: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in labels {
        let l = cut_chars(l.trim(), MAX_LABEL_LEN);
        if !l.is_empty()
            && !out.iter().any(|o| o.eq_ignore_ascii_case(&l))
            && out.len() < MAX_LABELS
        {
            out.push(l);
        }
    }
    out
}

/// A milestone cut to [`MAX_MILESTONE_LEN`] bytes; empty is none.
pub fn clean_milestone(m: &str) -> Option<String> {
    let m = cut_chars(m.trim(), MAX_MILESTONE_LEN);
    (!m.is_empty()).then_some(m)
}

fn cut_chars(s: &str, max: usize) -> String {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

/// What holds an item back from every claim, as a person set it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub at_ms: u64,
    pub by: Key,
    /// The block ends at this time. None: it lasts until a person lifts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<u64>,
    /// The outside resource the item waits on, such as `azure-vms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    pub reason: String,
}

impl Block {
    /// Whether the block still holds the item at `now_ms`. A time that has
    /// passed ends it with no record: the fold is asked at claim time.
    pub fn holds_at(&self, now_ms: u64) -> bool {
        self.until_ms.is_none_or(|u| now_ms < u)
    }
}

/// A person's ask that someone review the pull request an item reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewAsk {
    pub reviewer: String,
    /// The request the ask was made on. A status for another request drops it.
    pub pr: String,
    /// What upstream showed when the ask was made. The ask is answered by a
    /// review that differs from it, not by one that repeats it.
    pub review: PrReview,
    pub at_ms: u64,
}

/// A person's record that the item's pull request merged, kept so the panel
/// and the API can tell it from a merge upstream reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeMark {
    pub by: Key,
    /// Offset of the `merge_marked` record.
    pub offset: u64,
}

/// A person's request that the pull request an item reports change before it merges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesAsk {
    pub pr: String,
    pub at_ms: u64,
}

/// Longest a snooze may run, so a typo cannot hide an item for good.
pub const MAX_SNOOZE_MS: u64 = 30 * 86_400_000;
/// Furthest out a block may end, so a typo in the date cannot park an item for years.
pub const MAX_BLOCK_MS: u64 = 366 * 86_400_000;

/// Who holds an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hold {
    pub by: Key,
    pub attempt: u32,
    pub deadline_ms: u64,
    /// When the holder last wrote a record on this attempt, in the tracker's clock.
    #[serde(default)]
    pub active_ms: u64,
}

/// What triage work proposed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub tier: u8,
    pub why: String,
    pub duplicate_of: Option<ItemId>,
    #[serde(default)]
    pub unclear: Option<Unclear>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<ItemId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<ItemId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub split: Vec<String>,
    /// A person adjusted the advice, so an agent's repeat of its own answer is a retry, not a new one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
    pub at: u64,
    /// Who wrote it, so a retry by the same writer can be told from a new holder's answer.
    /// Left out of the state's wire form; a replay of the log sets it again.
    #[serde(skip)]
    pub by: Option<Key>,
}

/// Where an attempt branched from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fork {
    pub from_attempt: u32,
    pub at: u64,
    pub note: Option<u64>,
}

/// One attempt. A redo is a new path that names the decision it branched at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Path {
    pub attempt: u32,
    /// Claims taken on this path, retries included.
    pub tries: u32,
    pub done: bool,
    /// Closed or abandoned by a person.
    pub closed: bool,
    pub forked_from: Option<Fork>,
    pub decisions: Vec<u64>,
    pub steps: Vec<u64>,
    pub edits: Vec<u64>,
    /// Offsets of the `human_input` records addressed to this attempt.
    pub human_inputs: Vec<u64>,
    #[serde(default)]
    pub progress: u32,
    /// Context entries the attempt wrote, on its item or the one it works for.
    #[serde(default)]
    pub context_writes: u32,
    /// Children and proposals the attempt created.
    #[serde(default)]
    pub posts: u32,
    /// Triage answers the attempt logged, as the holder of a triage item.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub triages: u32,
    /// Questions the attempt asked.
    #[serde(default)]
    pub questions: u32,
    /// Answers the attempt wrote, as the holder of a question item.
    #[serde(default)]
    pub answers: u32,
    /// Edges the attempt added.
    #[serde(default)]
    pub links: u32,
    /// A cap refusal is already on the log for this attempt.
    #[serde(default)]
    pub capped: bool,
    /// Findings the attempt recorded, when the item is a review.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub findings: u32,
    /// Offsets of the decisions whose revert check failed without the fix
    /// and passed with it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proven: Vec<u64>,
    /// The test each decision's revert check named, which CI verifies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub revert_tests: Vec<RevertClaim>,
    /// A person's latest mark of the summary this attempt handed off: true if
    /// accurate. None until someone marks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_accurate: Option<bool>,
    /// The work procedure the latest try was claimed under. Format 33.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub procedure: Option<crate::work::ProcedureRef>,
}

/// The test a decision's revert check named, and whether the decision claimed
/// it proved the fix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevertClaim {
    /// The decision's offset.
    pub at: u64,
    pub test: String,
    pub proven: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Models with usage waiting for a price that a log may hold. A report that
/// would add one past this is refused until a person prices some.
const MAX_UNPRICED_MODELS: usize = 32;

/// Longest model name a report or price may carry.
const MAX_MODEL_LEN: usize = 100;

/// A real calendar day written `YYYY-MM-DD`, as an import writes the day it
/// copied prices. The tool and the dashboard refuse the same impossible days.
fn day_ok(d: &str) -> bool {
    let shaped = d.len() == 10
        && d.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    if !shaped {
        return false;
    }
    let (Ok(y), Ok(m), Ok(day)) = (
        d[..4].parse::<u32>(),
        d[5..7].parse::<u32>(),
        d[8..].parse::<u32>(),
    ) else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let last = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=last).contains(&day)
}

/// A model id as vendors write them: letters, digits and `.-_:/@`.
pub fn model_name_ok(m: &str) -> bool {
    !m.is_empty()
        && m.len() <= MAX_MODEL_LEN
        && m.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_:/@".contains(&b))
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A final review's recommendation, kept on the root it is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerdictNote {
    pub verdict: MergeVerdict,
    /// The final review that gave it.
    pub review: ItemId,
    /// The pull request it is about. Stale once the root reports another.
    pub pr: String,
    /// The offset of the `review_verdict` record, which holds the reason.
    pub at: u64,
    /// The head commit it is about: the one the reviewer named, or else the
    /// head of the root's evidence when it was given. None below format 35, or
    /// when no evidence had come in. `merge_ready` needs it to be the
    /// evidence's head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
}

/// CI's results on the latest head of a root's pull request that ingest saw
/// settle: evidence the author did not produce.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceNote {
    pub pr: String,
    pub head: String,
    pub checks: Vec<CheckRun>,
    /// The offset of the `check_evidence` record.
    pub at: u64,
}

impl EvidenceNote {
    /// No check failed and at least one ran and passed. A check that did not
    /// run is not a pass.
    pub fn green(&self) -> bool {
        self.checks.iter().any(|c| c.result == CheckResult::Passed)
            && !self.checks.iter().any(|c| c.result == CheckResult::Failed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: ItemId,
    pub work: WorkKind,
    pub title: String,
    pub parent: Option<ItemId>,
    pub root: ItemId,
    pub depth: u8,
    pub children: Vec<ItemId>,
    pub proposed_by_agent: bool,
    /// The agent and root an agent's proposal came from, for the pending caps.
    /// Left out of the state's wire form; a replay of the log sets it again.
    #[serde(skip)]
    pub proposed_from: Option<(Key, ItemId)>,
    /// The upstream issue changed after the last triage answer.
    pub changed_upstream: bool,
    /// The upstream issue no longer matches the rule that admitted it.
    /// Cleared by `returned_to_scope` or a reopen.
    pub left_scope: bool,
    /// Upstream sync, not a person, took it out of scope, so sync may bring
    /// it back. Derived from the log, so it survives a lost ingest state.
    #[serde(default, skip_serializing_if = "is_false")]
    pub left_scope_by_sync: bool,
    /// A person moved it into Needs you. Cleared by `flagged: false` or a reopen.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flagged: bool,
    /// A person hid it from My queue until a time. Applies only to the wait it
    /// was set on: a wait that begins later shows again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snoozed: Option<Snooze>,
    /// When a person parked it, out of My queue until it waits for a new reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked_at_ms: Option<u64>,
    /// The reason the item waited when it was parked, as for `Snooze::kind`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked_kind: Option<WaitKind>,
    /// When the item began waiting in the inbox for its present reason. Items
    /// from a snapshot taken before this field have none until the reason changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_since: Option<WaitingSince>,
    /// A person held it back from every claim. Past its time it no longer
    /// holds, so read it with [`Block::holds_at`] or [`State::blocked_at`].
    /// Cleared by `block_cleared` or a reopen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<Block>,
    /// A person asked someone to review the open pull request. Cleared once
    /// upstream shows a review, the request is no longer open, or it changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_ask: Option<ReviewAsk>,
    /// A person sent the open pull request back for changes. Cleared like `review_ask`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes_ask: Option<ChangesAsk>,
    /// How many times a person sent the root's request back for changes.
    /// Never cleared. Format 55.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub changes_asked: u32,
    /// On a root: the head the tracker started merging by its lane. Format 57.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge: Option<AutoMergeNote>,
    /// A person recorded the merge. While the item is closed as merged this is
    /// who said so; if upstream then shows the request open or closed unmerged,
    /// the item reopens into Needs you with this still set. Cleared by a
    /// reopen or an upstream merge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_marked: Option<MergeMark>,
    /// Who works it. A person assignee keeps it out of Ready. Kept across
    /// close and reopen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<Assignee>,
    pub accepted: bool,
    /// A person wrote the last `accepted` on a log at format 6 or above.
    /// An earlier acceptance does not count, so a format 5 state is unchanged.
    #[serde(default, skip_serializing_if = "is_false")]
    pub accepted_by_person: bool,
    /// The ingest rule that admitted this root with no triage item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub triage_skipped: Option<String>,
    /// The triage policy rule that accepted this root after its triage. A
    /// person's own `accepted` clears it. Format 25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admitted_by: Option<String>,
    /// The root's issue came from an author with no write access to the
    /// repo: only a person accepts it. Format 49.
    #[serde(default, skip_serializing_if = "is_false")]
    pub outside_author: bool,
    /// The policy never accepts this root again: a person took its acceptance
    /// back, or reopened it. Cleared by no record. Format 25.
    #[serde(default, skip_serializing_if = "is_false")]
    pub policy_held: bool,
    /// A person wrote a record about this root (a note, a tier, an edit, ...)
    /// since its import, so the triage policy leaves it alone. Format 25.
    #[serde(default, skip_serializing_if = "is_false")]
    pub person_touched: bool,
    /// What the policy's acceptance changed, so a take-back can restore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission: Option<Admission>,
    /// The tier the intake rule gave, used when neither a person nor triage chose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intake_tier: Option<u8>,
    /// Upstream's labels and milestone, set at import and kept in step by
    /// reconcile. Format 19.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    /// Type, area and size, from triage, a rule or a person. Format 19.
    #[serde(default, skip_serializing_if = "Class::is_empty")]
    pub class: Class,
    pub tier: Option<u8>,
    pub proposal: Option<Proposal>,
    pub hold: Option<Hold>,
    /// From format 14: the hold the tracker ended as lapsed. Its agent may
    /// still ask or release as a wait until anyone claims the item again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lapsed: Option<Hold>,
    pub closed: Option<Closure>,
    /// The close was written by upstream sync (the tracker's role) and not by
    /// a person. Derived from the log, so it survives a lost ingest state.
    #[serde(default, skip_serializing_if = "is_false")]
    pub closed_by_sync: bool,
    /// Who wrote the last reopen: a person, or upstream sync as the tracker.
    /// Derived from the log, like `closed_by_sync`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reopened_by: Option<Actor>,
    pub redos: u8,
    pub over_budget: bool,
    pub open_question: Option<u64>,
    /// What the open question offers; set and cleared with `open_question`.
    #[serde(default)]
    pub ask: Option<Ask>,
    pub branch: Option<String>,
    pub pr: Option<String>,
    /// Upstream's view of `pr`, as the last `pr_status` said.
    #[serde(default)]
    pub pr_status: Option<PrSnapshot>,
    /// The offset of the `pr_status` that turned the checks red, while they
    /// stay red. A note newer than this was written after the failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red_since: Option<u64>,
    /// The latest failed check that passed on a flake re-run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flake_retried: Option<FlakeRetry>,
    /// On a root: every `check_failed` ingest reported, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub check_failures: Vec<CheckFailure>,
    /// On a root: the first assumed decisions made under it, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<Assumption>,
    /// On a root: every assumed decision made under it, listed or not.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub assumed_total: u32,
    /// On a `fix_check` item: the failure it was opened for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_check: Option<CheckFailure>,
    /// The workflow runs the last finished attempt waited on, with how each
    /// ended. Cleared when the item is redone or reopened.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<WaitRun>,
    /// On a `fix_check` item opened for a failed run: that run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_run: Option<String>,
    /// On a `fix_main` item: the red default branch it was opened for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_main: Option<MainFailure>,
    /// On an `update_branch` item: the conflicting request it was opened for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_branch: Option<BranchConflict>,
    /// On an item a ruling or a person made stale: why, and the `rework` item
    /// that redoes it. It stays after the rework is done, and the item is
    /// stale only until then. Format 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale: Option<Stale>,
    /// On a `rework` item: the stale item it redoes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rework_of: Option<ItemId>,
    /// On a `split` item a publish opened from format 44: the children its
    /// agent posts are a plan, and wait until a person approves it with
    /// `plan_approved` (docs/design/feature-spaces.md#approving-the-plan).
    #[serde(default, skip_serializing_if = "is_false")]
    pub gated: bool,
    /// When the first claim on the item was logged, in the tracker's clock.
    #[serde(default)]
    pub first_claim_ms: Option<u64>,
    /// The version of the feature's ruling set this item was last claimed or
    /// read at; none for an item under no feature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rulings_built_on: Option<u64>,
    pub cost_micros: u64,
    /// Usage per model, from format 8.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub usage: BTreeMap<String, ModelSpend>,
    pub context: BTreeMap<Key, u64>,
    /// The agent that last wrote each entry an agent wrote. The fold accepts any replacement
    /// (old logs hold some); the tracker reads this to refuse one before it is logged.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub context_agents: BTreeMap<Key, Key>,
    pub paths: Vec<Path>,
    /// Human inputs that name no attempt, and so steer every path.
    pub human_inputs: Vec<u64>,
    pub pending_fork: Option<Fork>,
    /// The repo the work lands in: derived for an imported root from its
    /// `owner/repo#number` id, named by an agent's prerequisite.
    #[serde(default)]
    pub target: Option<Target>,
    /// The release that carries this item, once a `shipped` record names it.
    #[serde(default)]
    pub release: Option<String>,
    /// Which review this is, when the item is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewSpec>,
    /// Offsets of the findings a review recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<u64>,
    /// The offset of the finding this item came from, when a review made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding: Option<u64>,
    /// The latest final review's recommendation, on a root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_verdict: Option<VerdictNote>,
    /// CI's results per check on the latest settled head of the root's pull
    /// request. Format 35.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<EvidenceNote>,
    /// On a verify item: the head and scenarios version it runs. Format 37.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify: Option<VerifySpec>,
    /// On a `check` review: the check it reads for and the paths that
    /// matched. Format 47.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckBrief>,
    /// On a contender: which of its root's contenders it is, from 1. It
    /// pushes a branch and opens no request. Format 51.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contender: Option<u8>,
    /// On a root tried by contenders: the one its select review picked.
    /// Format 51.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<Selection>,
    /// On a merged root: the environments its merge reached, one entry each.
    /// Format 53.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub deploys: Vec<Deploy>,
    /// On a merged root: the incidents a person confirmed it caused.
    /// Format 60.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub incidents: Vec<IncidentKey>,
    /// On a root: what its request does to the repo's structure, read on
    /// a head. Format 61.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure: Option<StructureNote>,
    /// On a root: the links between components a person approved for its
    /// request. Format 61.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub structure_approved: Vec<crate::architecture::Edge>,
    /// On a merged root: how many times an environment went back to a commit
    /// without its merge. Format 53.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rollbacks: u32,
    /// On a merged root: the request that reverted it. Format 53.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reverted: Option<Revert>,
    /// On a root: its latest verify item's results per holdout scenario.
    /// Format 37.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holdout_results: Option<HoldoutResults>,
    /// On a root: the paths and labels ingest last read on its request's
    /// head. Format 38.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<ChangesNote>,
    /// On a merged root: its risk lane when it merged, and whether a
    /// lane-based merge would have merged it then. Shadow only. Format 38.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane_at_merge: Option<LaneOutcome>,
    /// On a `retro` item: the repo, the signals it was opened for and the
    /// change its holder proposed. Format 40.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retro: Option<RetroNote>,
    /// On an `architecture` item: the repo, why it opened and the head it
    /// was opened for. Format 54.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<ArchitectureNote>,
    /// What the current claim's extensions reported and were charged before
    /// the report that ends it. Format 41.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported: Option<Reported>,
    /// Agents that claimed the item, so none of them reviews the work.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workers: Vec<Key>,
}

/// Why a record changed nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reject {
    UnknownItem,
    /// The item, the child's key or the upstream id was already created.
    Duplicate,
    /// An agent created a child under an item it does not hold.
    NoHeldParent,
    OverBudget,
    TooDeep,
    NotHolder,
    NotReady,
    OpenChildren,
    Cycle,
    /// The actor may not write this kind of record.
    ActorNotAllowed,
    /// Evidence cites an offset that is not before the record.
    EvidenceFromTheFuture,
    MissingField,
    UnknownDecision,
    WrongAttempt,
    NoRedosLeft,
    NotHeld,
    UnknownInput,
    /// A path has used its claims.
    TooManyTries,
    /// Two attempts are open already, or a doc already has a save in flight.
    TooManyOpen,
    /// The item is closed.
    Closed,
    /// Only a proposal that was never accepted can be rejected.
    NotAProposal,
    /// Only a closed item can be reopened.
    NotClosed,
    /// Upstream sync records are about roots.
    NotARoot,
    /// The attempt wrote as many records of this kind as it may.
    LimitReached,
    /// A question under a root whose ask budget is spent. The agent decides,
    /// marks the decision assumed and goes on. Format 46.
    AsksSpent,
    /// A tier is 0 to 3.
    BadTier,
    /// An agent linked items of different trees.
    CrossRoot,
    /// An answer names a question that is not the open one.
    NotOpenQuestion,
    /// Options, a default or a chosen option are not what the question offers, or are over the bounds.
    BadOption,
    /// A pull request status names a request the item does not report.
    WrongPr,
    /// A text field is longer than a record keeps.
    TooLong,
    /// Upstream sync closed an item as merged without a merged status for its
    /// request, or a deploy, rollback or revert names an item that has not
    /// merged (format 53).
    NotMerged,
    /// Another open item already reports this pull request.
    PrInUse,
    /// The agent worked on the pull request it was asked to review.
    SelfReview,
    /// The record is about a review and the item is not the right one.
    NotReview,
    /// The record's format is above the log's, below what its content needs,
    /// or above what this build reads; or a raise that does not go up.
    Format,
    /// From format 8: a report carries a cost of its own, more usage entries
    /// than a report keeps, a model twice, a model name that is empty, too
    /// long or not plain, or it would leave too many models waiting for a price.
    BadUsage,
    /// A `price_set` with a bad model name, or that takes effect before it was logged.
    BadPrice,
    /// A `flagged` record that would leave the item as it is.
    NoChange,
    /// A snooze that ends in the past or more than 30 days out.
    BadTime,
    /// An assignee the fold does not accept: an agent on a log below format 13.
    BadAssignee,
    /// A claim by an agent other than the item's agent assignee.
    NotAssignee,
    /// An edit of a proposal's advice that names no proposal, or one that was
    /// not read, or whose answer triage has replaced since.
    StaleProposal,
    /// Dependencies that repeat, name the item or its triage child, or name no item.
    BadDependency,
    /// A claim on an item a person blocked and whose block still holds.
    Blocked,
    /// A block with neither a time nor a resource, a time that is past or too
    /// far out, an empty or too long reason, or a resource that is not plain.
    BadBlock,
    /// A type, area or size outside the team's vocabulary, or written by
    /// someone who may not set it, or an edit that mixes upstream facts with a
    /// person's own fields.
    BadClass,
    /// A record names a worker that is not a live worker of its supervisor, a
    /// worker wrote without its supervisor, or a supervisor is at its cap.
    BadWorker,
    /// A claim's procedure has a bad name or revision.
    BadProcedure,
    /// A pool request with a bad project or count, or an answer to a request
    /// that is not the supervisor's latest open one.
    BadPool,
    /// A flake entry that is malformed, over the list's cap, or not on the list.
    BadFlake,
    /// Only a person accepts a root whose issue came from an author with no
    /// write access to the repo. Format 49.
    OutsideAuthor,
    /// A contender pushes a branch and opens no request: the root opens one
    /// from the branch its select review picks. Format 51.
    ContenderPr,
    /// An agent that worked one of a root's contenders claims another: each
    /// contender is its own try. Format 51.
    SameContender,
    /// A pick that is not a finished contender of the select review's root,
    /// or a select review that picks twice. Format 51.
    NotAContender,
    /// A `check_failed` for a check the item's last status does not show failing.
    NotFailing,
    /// A run to wait on that is not a distinct Actions run of the item's
    /// repo, or a `run_ended` for a run the item does not wait on. Format 65.
    BadRun,
    /// A verdict on a head commit other than the one CI last settled on for
    /// the request.
    StaleHead,
    /// A rules `ci` mapping for a command the record does not list among its
    /// checks, or with a CI check name empty or too long.
    BadCheck,
    /// Holdout scenarios with a repeated name or a name that is not one
    /// plain line, or a result for a scenario the verify item does not run.
    BadScenario,
    /// A spec commit published before ingest read it as the feature's spec
    /// doc. Format 43.
    SpecUnread,
    /// A spec commit with a section that states a requirement and names no
    /// proof, in it or in a section above it. Format 43.
    Unproven,
    /// A spec commit whose markers name a holdout scenario the feature does
    /// not have. Format 43.
    UnknownProof,
    /// A deploy or rollback whose environment is empty, too long or not a
    /// plain name, or whose commit is not 40 lowercase hex digits. Format 53.
    BadDeploy,
    /// A spec commit that asks for the EARS shapes with a requirement in none
    /// of them. Format 52.
    Unshaped,
    /// Lane rules the fold cannot read: a rule with no path and no label, a
    /// glob that names no path, or a default with no rules.
    BadLane,
    /// A review check with no name, text or glob, a name used twice, a glob
    /// that names no path, or a tier that is not one. Format 47.
    BadReviewCheck,
    /// A retro record the fold cannot take: a threshold of 0 or over the
    /// most, a proposal on an item that is not a retro, citing a signal the
    /// retro does not list or naming a procedure that is not one, or a
    /// decision on a retro with no proposal.
    BadRetro,
    /// An architecture record the fold cannot take: a sweep interval of 0
    /// or over the most, or a commit that is not a hex hash.
    BadArchitecture,
    /// A station request for a repo whose station a person turned off.
    StationOff,
    /// A sweep before the repo's interval since its last pass ran out.
    NotDue,
    /// Auto-merge turned on for a repo whose lane gate is not open.
    GateClosed,
    /// An `architecture_changed` that does not start from the tree the fold
    /// holds for the repo.
    StaleTree,
    /// An `incident` with a start of zero, a resolution before its start, a
    /// link that is not https or a control character; an attribution to a
    /// root outside its repos; a window outside 1 to 720 hours.
    BadIncident,
    /// A backfilled `architecture_changed` for a repo whose history already
    /// has a change from ingest's reads.
    HistoryStarted,
    /// An `auto_merge_started` for a root a lane-based merge would not merge
    /// now, or not at that request and head.
    NotDueToMerge,
    /// A policy `accepted` or `admission_undone` that the item's state does
    /// not allow: a triage answer that asks a person something, was edited
    /// or went stale, or an item a person already decided on or that work
    /// has started on.
    NotAdmissible,
    /// A feature record names an item that is not a feature.
    NotAFeature,
    /// A record that does not apply to a feature root (it is never claimed,
    /// and closes and reopens with `feature_closed` and `feature_reopened`),
    /// or a `proposed` of a kind only the fold opens.
    FeatureItem,
    /// A feature record other than `feature_reopened` on a closed feature.
    FeatureClosed,
    /// A ruling whose `expected_version` is not the ruling set's version: the
    /// set moved since the committer read it.
    RulingsMoved,
    /// A supersede of a ruling that is not current: unknown or already superseded.
    NotCurrent,
    /// A ruling that would take the current set past its cap.
    TooManyRulings,
    /// A proposal that was already accepted or rejected.
    ProposalClosed,
    /// A ruling, proposal or thread entry number that is not the next one, or
    /// a ruling number an accepted proposal reserved.
    BadNumber,
    /// A thread entry, proposal or reply that the feature does not have.
    UnknownEntry,
    /// A doc path with a `..`, a `.`, an empty segment, a backslash or a
    /// control character, or a repo with whitespace in it.
    BadPath,
    /// A doc number the feature has not linked, or has unlinked.
    UnknownDoc,
    /// An item that is not under the feature the record is about.
    OutsideFeature,
    /// A `plan_approved` that names an item that is not a gated `split` of the
    /// feature: one a publish opened from format 44.
    NoPlan,
    /// A spec commit that is not 40 lowercase hex digits, or covers that
    /// repeat, are too many, or name no ruling of the feature.
    BadSpec,
    /// An `affects` or hand-marked list that is empty, too long, repeats an
    /// item, or names one outside the feature, never claimed, or already stale.
    BadAffects,
    /// A feature budget raise that lowers a limit or passes the ceiling.
    BadBudget,
    /// A login mapping with no live challenge behind it, or a `/decide` note
    /// the log does not back.
    NotProven,
    /// An accept of a link proposal the fold could not apply yet. Before the
    /// code index was built an `item_code` accept was refused with it; nothing
    /// refuses with it now, and it stays so an older state still reads.
    NotYet,
}

/// What a triage policy acceptance changed on a root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Admission {
    /// The root's tier before the acceptance.
    pub tier_before: Option<u8>,
    /// The tier the acceptance set. A take-back keeps a tier that differs from it.
    pub tier_set: u8,
    /// Resume items the acceptance made claimable.
    pub resumed: Vec<ItemId>,
}

/// A supervisor's latest pool request, from the dashboard (format 34).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolRequest {
    pub request: Key,
    pub project: Target,
    /// How many workers were asked for; 0 stops the pool.
    pub count: u32,
    /// The person who asked, and when.
    pub by: Key,
    pub at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ack: Option<PoolAck>,
}

/// A supervisor's answer to a pool request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolAck {
    pub applied: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub live: u32,
    pub at_ms: u64,
}

/// A delegated worker: an agent name a supervisor's token registered, which
/// acts with the supervisor's grants and is attributed to both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Worker {
    pub supervisor: Key,
    pub token_sha256: String,
    /// The supervisor's token hash when it started the worker: the worker
    /// acts only while that token still names the supervisor.
    pub supervisor_token_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_ms: Option<u64>,
    /// It ended by its own `worker_finished`, not a stop.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub finished: bool,
    /// When its supervisor last recorded the worker's process as running
    /// (`worker_alive`, format 26). None for a worker no heartbeat named,
    /// such as a hosted one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alive_ms: Option<u64>,
    /// The project it may take work in, from its `worker_started` (format 32).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<Target>,
    /// Where its supervisor ran it, from its `worker_started` (format 39).
    /// None for a worker started on the supervisor's host, as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<WorkerEnvironment>,
}

/// One entry on the flake list, with how often ingest re-ran a check for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flake {
    pub check: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    pub issue: String,
    /// Re-runs made for it, passed or not. Replacing the entry keeps the count.
    pub hits: u64,
}

/// A failed check ingest reported on a root's pull request. The log excerpt
/// stays in the record at `offset`; the item's context entry points at it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckFailure {
    pub pr: String,
    pub check: String,
    pub url: String,
    pub head: String,
    pub offset: u64,
    /// The `fix_check` item it opened, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<ItemId>,
    /// The head was green before the default branch moved: look at what main
    /// changed first. Format 29.
    #[serde(default, skip_serializing_if = "is_false")]
    pub semantic_conflict: bool,
    /// The default branch was red on the same check when it failed: the
    /// `fix_main` that owns the break. No `fix_check` was opened. Format 45.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited: Option<ItemId>,
    /// The check later passed on this same head commit: a flip. Format 48.
    #[serde(default, skip_serializing_if = "is_false")]
    pub flipped: bool,
    /// The check was a flake suspect when it failed here, with this many
    /// flips in its repo. Format 48.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub flips: u32,
    /// Every job behind the failure, `check` among them. Format 64.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<String>,
    /// The `fix_check` a person last asked for. It uses no automatic try.
    /// Format 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<ItemId>,
}

/// A root's pull request that upstream showed conflicting with its base
/// branch. `offset` is the `pr_status` that showed it; context
/// `branch_conflict` points at it. Format 29.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchConflict {
    pub pr: String,
    pub offset: u64,
    /// Opened because the default branch went green after the request's
    /// failure was inherited from it, not for a conflict: `offset` is that
    /// `main_status`. Format 45.
    #[serde(default, skip_serializing_if = "is_false")]
    pub main_green: bool,
}

/// A repo's default branch as the last `main_status` for it said. Format 28.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MainBranch {
    pub source: String,
    pub repo: String,
    pub state: MainState,
    pub head: String,
    /// The failing check, while red.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The offset of the `main_status` that set `state`.
    pub since: u64,
    /// Every job behind the red, `check` among them. Format 64.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<String>,
    /// The latest `main_status`, when it came after `since` because the red's
    /// jobs changed: it holds the log of `check`. Format 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_at: Option<u64>,
    /// Roots whose pull request merged since the branch was last green,
    /// oldest first, at most `MAX_MAIN_SUSPECTS`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merged: Vec<MainMerge>,
    /// The `fix_main` item the last red opened or found still open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<ItemId>,
}

/// A root's pull request that merged into a followed repo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MainMerge {
    pub item: ItemId,
    pub pr: String,
    /// The offset of the record that showed the merge.
    pub at: u64,
    /// The branch was red when it merged.
    #[serde(default, skip_serializing_if = "is_false")]
    pub while_red: bool,
}

/// The red default branch a `fix_main` item was opened for. The log excerpt
/// stays in the `main_status` at `offset`; context `main_log` points at it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MainFailure {
    pub source: String,
    pub repo: String,
    pub head: String,
    pub check: String,
    pub url: String,
    pub offset: u64,
    /// Roots whose pull request merged since the last green: the likely causes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suspects: Vec<ItemId>,
}

/// A failed check that passed when ingest re-ran it as a known flake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlakeRetry {
    pub flake: Key,
    pub check: String,
    /// The entry's tracking issue when the re-run was recorded.
    pub issue: String,
    pub offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    pub offset: u64,
    pub why: Reject,
}

/// Every item, edge and budget as of `at`, the last offset applied.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub at: Option<u64>,
    pub items: BTreeMap<ItemId, Item>,
    /// `(a, b)`: a waits on b.
    pub edges: BTreeSet<(ItemId, ItemId)>,
    /// Edges that wait for a release. Any edge not listed waits for a merge.
    #[serde(default)]
    pub release_edges: BTreeSet<(ItemId, ItemId)>,
    /// Soft relations, stored in both directions. A relation holds nothing back:
    /// no stage, claim or selection reads it.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub related: BTreeSet<(ItemId, ItemId)>,
    /// Edges the fold derived from feature docs, `(a, b)`: a waits on b. They
    /// hold work back as an edge does, but a link or a cycle check never sees
    /// them: they are rebuilt from the docs. Format 31.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub derived_edges: BTreeSet<(ItemId, ItemId)>,
    pub budgets: BTreeMap<ItemId, Budget>,
    /// Delegated workers by name, stopped ones included: a name is never reused.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub workers: BTreeMap<Key, Worker>,
    /// Each supervisor's latest pool request from the dashboard, and its answer. Format 34.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pools: BTreeMap<Key, PoolRequest>,
    /// Every pool request id recorded, so a replay is refused.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub pool_request_ids: BTreeSet<Key>,
    /// The latest rules record per scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<RulesSet>,
    /// The team's known flaky checks, by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub flakes: BTreeMap<Key, Flake>,
    /// Each repo's checks that failed and then passed on the same head
    /// commit, most recently flipped last. Format 48.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub check_flips: Vec<CheckFlips>,
    /// Each followed repo's default branch, in the order first reported. Format 28.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mains: Vec<MainBranch>,
    /// Each repo's line: whether it is stopped and why. Format 56.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<Line>,
    /// Each repo's auto-merge, once a person set it. Format 57.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto_merges: Vec<AutoMerge>,
    /// The latest incidents, oldest recorded first. Format 60.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub incidents: Vec<Incident>,
    /// Repos' suspect windows a person set. Format 60.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub incident_windows: Vec<IncidentWindow>,
    /// Each repo's architecture history. Format 58.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub architecture_histories: Vec<ArchitectureHistory>,
    /// Each repo's last drift and its recent totals. Format 62.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub architecture_drifts: Vec<RepoDrift>,
    /// Feature roots by item. Format 30.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub features: BTreeMap<ItemId, Feature>,
    /// Holdout scenarios by the root or feature they are set on, names only.
    /// Format 37.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub holdouts: BTreeMap<ItemId, Holdouts>,
    /// Each repo's risk lane rules, the latest record per repo. Format 38.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lanes: Vec<LaneRules>,
    /// Each repo's `verification_set`, the latest record per repo. Format 66.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verifications: Vec<Verification>,
    /// A replay's candidate lane rules, in force over `lanes` for their repo.
    /// Set only by [`State::with_lane_candidate`], never by a record.
    #[serde(skip)]
    pub lane_candidate: Option<LaneRules>,
    /// Each repo's review checks, the latest record per repo. Format 47.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub review_checks: Vec<ReviewChecks>,
    /// Each repo's retro settings and the signals it collected toward its
    /// next retro. Format 40.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retros: Vec<RetroScope>,
    /// Each repo's architecture station settings and its last pass. Format 54.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub architectures: Vec<ArchitectureScope>,
    /// Each repo's call graph as ingest last read it, for the repos whose code
    /// a feature links. Format 31.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub code_indexes: BTreeMap<String, CodeIndex>,
    /// Upstream logins mapped to people, oldest first. Format 30.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logins: Vec<LoginMap>,
    /// Login challenges not yet proven. Format 30.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub login_challenges: Vec<LoginChallengeNote>,
    pub rejections: Vec<Rejection>,
    upstream: BTreeMap<String, ItemId>,
    /// `(source, repo)` to the HTTP status that stopped it being read.
    #[serde(default)]
    /// Keyed `source\0repo`: JSON object keys must be strings.
    source_stalls: BTreeMap<String, u16>,
    child_keys: BTreeSet<(Option<ItemId>, Option<Key>, Key)>,
    /// The log's format when a `format_raised` record raised it. None is the first format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<u32>,
    /// The offset of the `format_raised` that took the log to 25. A triage
    /// answered before it is never accepted by the policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    policy_since: Option<u64>,
    /// Per model and unit, `(effective_from_ms, price_micros)` in effect order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    prices: BTreeMap<String, BTreeMap<PriceUnit, Vec<(u64, u64)>>>,
    /// The `as_of` of a price, by model, unit and start. Two prices with the
    /// same start share one note: the later record's wins, as its price does.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    price_as_of: BTreeMap<String, BTreeMap<PriceUnit, BTreeMap<u64, String>>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unpriced: Vec<Unpriced>,
    /// Roots flagged over budget while a trial is running, to unflag on a refusal.
    #[serde(skip)]
    probing: Option<Vec<ItemId>>,
    /// The proposals waiting for a person, kept in step as the fold goes. A
    /// decoded state does not carry it, so only a folded one can answer.
    #[serde(skip)]
    waiting: Waiting,
    /// Waits on a person, open and finished. Derived by replay, so not in the wire form.
    #[serde(skip)]
    human_waits: human_wait::Waits,
    /// When each attempt's summary mark was written. Derived by replay, so not in the wire form.
    #[serde(skip)]
    mark_times: trust::MarkTimes,
    /// Which items an agent may hold, so a record finds its hold without a scan.
    #[serde(skip)]
    holders: Holders,
    /// Whether the hard edges moved since the docs last derived from them.
    #[serde(skip)]
    docs_dirty: docs::Dirty,
}

/// A superset of the items each agent holds, filled where a hold is set and
/// pruned when a lookup finds a hold gone. Derived from the items, so two
/// states are equal whether or not they carry it; a decoded state rebuilds
/// it on first use.
#[derive(Debug, Clone, Default)]
struct Holders {
    by: BTreeMap<Key, BTreeSet<ItemId>>,
    built: bool,
}

impl PartialEq for Holders {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Holders {}

impl Holders {
    fn note(&mut self, by: &Key, item: &ItemId) {
        self.by.entry(by.clone()).or_default().insert(item.clone());
    }
}

/// The root each proposal waiting for a person came from, by item, and how many
/// wait per root. Kept in step with `accepted`, `closed` and `proposed_from`
/// through `State::track`, so a post counts its root's proposals without
/// scanning every item. Derived from the items, so two states are equal
/// whether or not they hold it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Waiting {
    from: BTreeMap<ItemId, ItemId>,
    per_root: BTreeMap<ItemId, u32>,
}

impl PartialEq for Waiting {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Waiting {}

/// Whether a build that reads formats up to `reads` takes `rec` on a log at
/// format `log`. A raise answers with the new format. Everything else must
/// be stamped at or below the log's format, so no record lands that a build
/// still allowed on the log cannot read.
fn format_gate(reads: u32, log: u32, rec: &WorkLogged) -> Result<Option<u32>, Reject> {
    if rec.v > reads || rec.v < rec.min_format() {
        return Err(Reject::Format);
    }
    if let WorkRecord::FormatRaised { to } = rec.record {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        // Stamped with the format it raises to, so a reader that cannot read
        // what follows stops at the raise itself.
        if to <= log || rec.v != to {
            return Err(Reject::Format);
        }
        return Ok(Some(to));
    }
    if rec.v > log {
        return Err(Reject::Format);
    }
    Ok(None)
}

/// Folds every record. Offsets must ascend.
pub fn fold<'a>(log: impl IntoIterator<Item = &'a (u64, WorkLogged)>) -> State {
    let mut state = State::default();
    for (offset, rec) in log {
        state.apply(*offset, rec);
    }
    state
}

impl State {
    /// Applies one record; a rejected one is noted in `rejections`.
    pub fn apply(&mut self, offset: u64, rec: &WorkLogged) {
        match self.step(offset, rec) {
            Ok(()) => self.touch_hold(rec),
            Err(why) => self.rejections.push(Rejection { offset, why }),
        }
        self.at = Some(offset);
    }

    /// Applies the record only if it is accepted; a refusal leaves the state as it
    /// was, rejections list included. The tracker uses this to validate without
    /// copying the state: it appends a record to the log only when this says yes.
    pub fn try_apply(&mut self, offset: u64, rec: &WorkLogged) -> Result<(), Reject> {
        self.probing = Some(Vec::new());
        let result = self.step(offset, rec);
        let flagged = self.probing.take().unwrap_or_default();
        match result {
            Ok(()) => {
                self.at = Some(offset);
                self.touch_hold(rec);
            }
            Err(_) => {
                for root in flagged {
                    if let Some(r) = self.items.get_mut(&root) {
                        r.over_budget = false;
                    }
                }
            }
        }
        result
    }

    /// Notes that the holder wrote, so a card can say how long an agent has been quiet.
    fn touch_hold(&mut self, rec: &WorkLogged) {
        if rec.actor != Actor::Agent {
            return;
        }
        if !self.holders.built {
            for it in self.items.values() {
                if let Some(h) = &it.hold {
                    self.holders.note(&h.by, &it.id);
                }
            }
            self.holders.built = true;
        }
        let Some(candidates) = self.holders.by.get_mut(&rec.by) else {
            return;
        };
        // Lowest id first, like a scan of the items. A candidate whose hold
        // is gone is dropped here; one is added again when a claim sets it.
        while let Some(id) = candidates.first().cloned() {
            match self
                .items
                .get_mut(&id)
                .and_then(|i| i.hold.as_mut())
                .filter(|h| h.by == rec.by)
            {
                Some(h) => {
                    h.active_ms = h.active_ms.max(rec.at_ms);
                    return;
                }
                None => {
                    candidates.remove(&id);
                }
            }
        }
        self.holders.by.remove(&rec.by);
    }

    /// The open item `agent` holds, with the attempt, if any.
    pub fn held_by(&self, agent: &str) -> Option<(ItemId, u32)> {
        self.items.values().find_map(|i| {
            let h = i.hold.as_ref()?;
            (i.closed.is_none() && h.by.as_str() == agent).then(|| (i.id.clone(), h.attempt))
        })
    }

    /// Whether an open item's link waits for a release of `item`. Only then
    /// does ingest look for the release that carries it.
    pub fn awaits_release(&self, item: &ItemId) -> bool {
        self.release_edges
            .iter()
            .any(|(from, to)| to == item && !self.is_closed(from))
    }

    /// Every imported root with its source and upstream id.
    pub fn imported(&self) -> impl Iterator<Item = (&str, &str, &ItemId)> {
        self.upstream.iter().filter_map(|(up, item)| {
            let (source, id) = up.split_once('\n')?;
            Some((source, id, item))
        })
    }

    /// Open prerequisites a person accepted from format 6 that have no
    /// upstream issue yet: what ingest may open an issue for. Each comes with
    /// the upstream id of a root waiting on it, if one is imported.
    pub fn unopened_prerequisites(&self) -> Vec<(&Item, Option<&str>)> {
        self.items
            .values()
            .filter(|it| {
                it.parent.is_none()
                    && it.target.is_some()
                    && it.closed.is_none()
                    && it.accepted_by_person
                    && it.is_prerequisite()
                    && !self.upstream.values().any(|i| *i == it.id)
            })
            .map(|it| {
                let waiter = self.edges.iter().find_map(|(w, p)| {
                    let root = &self.items.get(w)?.root;
                    let up = self.upstream.iter().find(|(_, i)| *i == root)?.0;
                    (*p == it.id).then(|| up.split_once('\n').map_or(up.as_str(), |(_, id)| id))
                });
                (it, waiter)
            })
            .collect()
    }

    /// Spend per root, reviewer tier and repo. Items that cost nothing are left out.
    pub fn spend(&self) -> Spend {
        let mut s = Spend::default();
        for (model, units) in &self.prices {
            for (unit, list) in units {
                for (from, price_micros) in list {
                    s.prices.push(PriceEntry {
                        model: model.clone(),
                        unit: *unit,
                        price_micros: *price_micros,
                        effective_from_ms: *from,
                        as_of: self
                            .price_as_of
                            .get(model)
                            .and_then(|u| u.get(unit))
                            .and_then(|d| d.get(from))
                            .cloned(),
                    });
                }
            }
        }
        for u in &self.unpriced {
            s.unpriced
                .extend(u.waiting.iter().map(|(model, unit, _)| ModelUnit {
                    model: model.clone(),
                    unit: *unit,
                }));
        }
        for it in self
            .items
            .values()
            .filter(|it| it.cost_micros > 0 || !it.usage.is_empty())
        {
            for (model, m) in &it.usage {
                s.by_model.entry(model.clone()).or_default().add(m);
            }
            let cost = it.cost_micros;
            s.total_micros = s.total_micros.saturating_add(cost);
            let by_root = s.by_root.entry(it.root.clone()).or_default();
            *by_root = by_root.saturating_add(cost);
            if let Some(r) = &it.review {
                let tier = s.by_review_tier.entry(r.tier.clone()).or_default();
                *tier = tier.saturating_add(cost);
            }
            // The root's repo, as for rules: a child lands where its root does.
            let target = self
                .items
                .get(&it.root)
                .and_then(|r| r.target.as_ref())
                .or(it.target.as_ref());
            if let Some(t) = target {
                let repo = s
                    .by_repo
                    .entry(format!("{}:{}", t.source, t.repo))
                    .or_default();
                *repo = repo.saturating_add(cost);
            }
        }
        s
    }

    /// The rules in effect for `id`: its repo's, with the root's own keys on top.
    pub fn rules_for(&self, id: &ItemId) -> Option<RulesInEffect> {
        let root = self.items.get(&self.items.get(id)?.root)?;
        let repo = root.target.as_ref().and_then(|t| {
            self.rules
                .iter()
                .find(|r| r.root.is_none() && &r.target == t)
        });
        let own = self
            .rules
            .iter()
            .find(|r| r.root.as_ref() == Some(&root.id));
        let layers = [own, repo];
        let text = layers.iter().flatten().find_map(|r| r.text.clone());
        let with_checks = layers.iter().flatten().find(|r| r.checks.is_some());
        let checks = with_checks
            .and_then(|r| r.checks.clone())
            .unwrap_or_default();
        let ci = with_checks.and_then(|r| r.ci.clone()).unwrap_or_default();
        let vocabulary = layers.iter().flatten().find_map(|r| r.vocabulary.clone());
        let version = layers.iter().flatten().map(|r| r.version).max()?;
        Some(RulesInEffect {
            text,
            checks,
            ci,
            vocabulary,
            version,
            repo_version: repo.map(|r| r.version),
            root_version: own.map(|r| r.version),
        })
    }

    /// The source each imported root came from, as its `imported` record named it.
    /// Built in one pass, so a caller asking for every item does not scan per item.
    /// The `source:owner/repo` each of `roots` was imported from. A Jira
    /// issue names no repo, so it has none.
    pub fn upstream_repos(&self, roots: &BTreeSet<&ItemId>) -> Vec<String> {
        self.upstream
            .iter()
            .filter(|(_, item)| roots.contains(item))
            .filter_map(|(up, _)| {
                let (source, id) = up.split_once('\n')?;
                let (repo, _) = id.split_once('#')?;
                repo.contains('/').then(|| format!("{source}:{repo}"))
            })
            .collect()
    }

    pub fn imported_sources(&self) -> BTreeMap<&ItemId, &str> {
        let mut sources = BTreeMap::new();
        for (key, root) in &self.upstream {
            if let Some((source, _)) = key.split_once('\n') {
                sources.entry(root).or_insert(source);
            }
        }
        sources
    }

    /// How many items sit in In review: attempts agents finished that nobody
    /// has closed.
    pub fn in_review_count(&self) -> usize {
        self.items
            .keys()
            .filter(|id| self.stage(id) == Some(Stage::InReview))
            .count()
    }

    /// What the review limit counts: items in In review, plus fixes agents hold
    /// that are headed there. A fix a review asked for (`finding`) is left out:
    /// it closes without a PR of its own and is never paused.
    pub fn review_load(&self) -> usize {
        let held = self
            .items
            .iter()
            .filter(|(id, it)| {
                it.work == WorkKind::Fix
                    && it.finding.is_none()
                    && self.stage(id) == Some(Stage::Held)
            })
            .count();
        self.in_review_count() + held
    }

    pub fn stage(&self, id: &ItemId) -> Option<Stage> {
        let it = self.items.get(id)?;
        if let Some(f) = self.features.get(id) {
            return Some(self.feature_stage(id, f));
        }
        Some(match it.closed {
            Some(Closure::Merged | Closure::Completed) => Stage::Done,
            Some(_) => Stage::Closed,
            None if self.needs_you(id).is_some() => Stage::NeedsYou,
            None if it.hold.is_some() => Stage::Held,
            None if !it.accepted => {
                if it.proposed_by_agent {
                    Stage::Proposed
                } else {
                    Stage::Triage
                }
            }
            None => self.accepted_stage(id, it),
        })
    }

    /// `value` as the item's team spells it, if its vocabulary lists it. A
    /// dimension with no list refuses everything but sizes, which default to
    /// S, M and L.
    fn vocab_value(&self, item: &ItemId, dim: ClassDim, value: &str) -> Result<String, Reject> {
        if !plain_class_value(value) {
            return Err(Reject::BadClass);
        }
        self.item(item)?;
        let vocab = self.rules_for(item).and_then(|r| r.vocabulary);
        let listed: Vec<&str> = match (&vocab, dim) {
            (Some(v), ClassDim::Type) => v.types.iter().map(String::as_str).collect(),
            (Some(v), ClassDim::Area) => v.areas.iter().map(String::as_str).collect(),
            (Some(v), ClassDim::Size) if !v.sizes.is_empty() => {
                v.sizes.iter().map(String::as_str).collect()
            }
            (_, ClassDim::Size) => DEFAULT_SIZES.to_vec(),
            (None, _) => Vec::new(),
        };
        listed
            .into_iter()
            .find(|l| l.eq_ignore_ascii_case(value))
            .map(str::to_owned)
            .ok_or(Reject::BadClass)
    }

    /// `values` as the item's team spells them, each listed in its vocabulary's
    /// `needs`, distinct and at most [`MAX_NEEDS`].
    fn vocab_needs(&self, item: &ItemId, values: &[String]) -> Result<Vec<String>, Reject> {
        self.item(item)?;
        if values.len() > MAX_NEEDS {
            return Err(Reject::BadClass);
        }
        let vocab = self.rules_for(item).and_then(|r| r.vocabulary);
        let listed = vocab.as_ref().map_or(&[][..], |v| v.needs.as_slice());
        let mut out: Vec<String> = Vec::new();
        for v in values {
            if !plain_class_value(v) {
                return Err(Reject::BadClass);
            }
            let spelled = listed
                .iter()
                .find(|l| l.eq_ignore_ascii_case(v))
                .ok_or(Reject::BadClass)?;
            if !out.contains(spelled) {
                out.push(spelled.clone());
            }
        }
        Ok(out)
    }

    /// An `edited` that sets upstream's facts (the tracker, for ingest) or a
    /// class value (a person; the tracker for a rule's mapping). The two do
    /// not mix with each other or with a title or tier edit, so each actor's
    /// part is judged alone.
    fn edit_facts(
        &mut self,
        rec: &WorkLogged,
        item: &ItemId,
        (own, labels, milestone): (bool, &Option<Vec<String>>, &Option<String>),
        class: [&Option<String>; 3],
        needs: &Option<Vec<String>>,
    ) -> Result<(), Reject> {
        let upstream = labels.is_some() || milestone.is_some();
        let classed = class.iter().any(|c| c.is_some()) || needs.is_some();
        // Needs are read from the root only, so another item's would be ignored.
        if needs.is_some() && self.item(item)?.root != *item {
            return Err(Reject::BadClass);
        }
        if own || (upstream && classed) {
            return Err(Reject::BadClass);
        }
        if self.item(item)?.closed.is_some() {
            return Err(Reject::Closed);
        }
        if upstream {
            if rec.actor != Actor::Tracker {
                return Err(Reject::ActorNotAllowed);
            }
            let labels = labels.as_deref().map(clean_labels);
            let milestone = milestone.as_deref().map(clean_milestone);
            let it = self.item_mut(item)?;
            let same = labels.as_ref().is_none_or(|l| *l == it.labels)
                && milestone.as_ref().is_none_or(|m| *m == it.milestone);
            if same {
                return Err(Reject::NoChange);
            }
            if let Some(l) = labels {
                it.labels = l;
            }
            if let Some(m) = milestone {
                it.milestone = m;
            }
            return Ok(());
        }
        let by = match rec.actor {
            Actor::Person => ClassBy::Person,
            Actor::Tracker => ClassBy::Rule,
            Actor::Agent => return Err(Reject::ActorNotAllowed),
        };
        let mut set = Vec::new();
        for (dim, v) in [ClassDim::Type, ClassDim::Area, ClassDim::Size]
            .into_iter()
            .zip(class)
        {
            let Some(v) = v else { continue };
            // Empty removes the value whoever chose it; triage or a rule may set it again.
            if v.is_empty() && by == ClassBy::Person {
                set.push((dim, None));
            } else {
                set.push((dim, Some(self.vocab_value(item, dim, v)?)));
            }
        }
        let needs = match needs {
            Some(n) => Some(self.vocab_needs(item, n)?),
            None => None,
        };
        let it = self.item_mut(item)?;
        let before = it.class.clone();
        for (dim, v) in set {
            match v {
                Some(v) => it.class.set(dim, v, by),
                None => *it.class.slot(dim) = None,
            }
        }
        if let Some(n) = needs {
            // A person's empty list removes the needs whoever chose them.
            if n.is_empty() && by == ClassBy::Person {
                it.class.needs = None;
            } else {
                it.class.set_needs(n, by);
            }
        }
        if it.class == before {
            return Err(Reject::NoChange);
        }
        Ok(())
    }

    /// What an agent must be able to do to take `id`: its root's needs, for
    /// the kinds of work that run in an environment (a fix, a test or a resume).
    /// Triage, review and the rest read and judge, so any agent may take them.
    pub fn needs_of(&self, id: &ItemId) -> &[String] {
        let Some(it) = self.items.get(id) else {
            return &[];
        };
        if !matches!(
            it.work,
            WorkKind::Fix
                | WorkKind::Test
                | WorkKind::Resume
                | WorkKind::FixCheck
                | WorkKind::FixMain
                | WorkKind::UpdateBranch
                | WorkKind::Rework
        ) {
            return &[];
        }
        self.items.get(&it.root).map_or(&[], |r| r.class.needs())
    }

    /// Whether `capabilities` cover everything `id` needs, without regard to case.
    pub fn can_take(&self, id: &ItemId, capabilities: &[String]) -> bool {
        self.needs_of(id)
            .iter()
            .all(|n| capabilities.iter().any(|c| c.eq_ignore_ascii_case(n)))
    }

    /// Whether a block set on `id` still holds at `now_ms`. Every way an
    /// agent is handed an item asks this, and the fold refuses a claim on a
    /// blocked item as well, so no path can hand it out.
    pub fn blocked_at(&self, id: &ItemId, now_ms: u64) -> bool {
        self.items
            .get(id)
            .and_then(|i| i.block.as_ref())
            .is_some_and(|b| b.holds_at(now_ms))
    }

    /// The stage of an open, accepted item that nobody holds and that does
    /// not need a person.
    fn accepted_stage(&self, id: &ItemId, it: &Item) -> Stage {
        // A run not yet ended, or a failed one whose fix is still open.
        let on_runs = it.pending_fork.is_none()
            && it.runs.iter().any(|r| {
                r.conclusion.is_none()
                    || r.fix
                        .as_ref()
                        .and_then(|f| self.items.get(f))
                        .is_some_and(|f| f.closed.is_none())
            });
        if on_runs {
            Stage::Blocked
        } else if it.pending_fork.is_none() && it.open_path().is_some_and(|p| p.done) {
            Stage::InReview
        } else if self.held_from(id).any(|b| self.waits_on(id, b))
            || self.resuming(id)
            || self.planned(it)
            || self.select_waiting(id)
        {
            Stage::Blocked
        } else {
            Stage::Ready
        }
    }

    /// Whether `it` is part of a plan nobody has approved yet: a child of a
    /// gated `split` that is still open. It waits, Blocked, until a person
    /// approves the plan or closes the split, which cancels it. Format 44.
    pub fn planned(&self, it: &Item) -> bool {
        it.parent
            .as_ref()
            .and_then(|p| self.items.get(p))
            .is_some_and(|p| p.gated && p.closed.is_none())
    }

    /// Whether the gated `split` item `it` has finished and its plan waits for
    /// a person: its agent is done and the children it posted are still open.
    pub fn plan_waiting(&self, id: &ItemId, it: &Item) -> bool {
        it.gated
            && it.closed.is_none()
            && it.open_path().is_some_and(|p| p.done)
            && !self.open_children(id).is_empty()
    }

    /// Redos the item may still take under its root's budget; 0 for an unknown item.
    pub fn redos_left(&self, id: &ItemId) -> u8 {
        let Some(it) = self.items.get(id) else {
            return 0;
        };
        let limit = self
            .budgets
            .get(&it.root)
            .map_or(DEFAULT_REDOS, |b| b.redos_per_item);
        limit.saturating_sub(it.redos)
    }

    /// Why an open item waits on a person, if it does.
    pub fn needs_you(&self, id: &ItemId) -> Option<NeedsYou> {
        let it = self.items.get(id)?;
        if it.closed.is_some() {
            return None;
        }
        if it.open_question.is_some() {
            if it.ask.as_ref().is_some_and(|a| a.unclear.is_some()) {
                return Some(NeedsYou::Unclear);
            }
            return Some(NeedsYou::Question);
        }
        if it.over_budget {
            return Some(NeedsYou::OverBudget);
        }
        if it.merge_marked.is_some() {
            return Some(NeedsYou::MergeDisputed);
        }
        // A failed run nothing is fixing: no try was left, or the budget
        // could not pay, or the run is not there.
        if it.pending_fork.is_none() && it.runs.iter().any(|r| r.failed() && r.fix.is_none()) {
            return Some(NeedsYou::CheckFailed);
        }
        // A holder may finish or release first; only then does the item stop.
        if it.left_scope && it.hold.is_none() {
            return Some(NeedsYou::LeftScope);
        }
        // From format 4 a redo is what the person asked for, so it is handed
        // out instead of waiting for green, until its attempt is done. Its claim
        // may be released and retried. Each failure needs a person to read it:
        // the item waits until it has a note newer than the failure, so a
        // redo that goes red again is freed by a note, not a new redo.
        let redo = it.pending_fork.is_some()
            || it
                .open_path()
                .is_some_and(|p| !p.done && p.forked_from.is_some());
        let redo_runs = self.format() >= FORMAT_V4
            && redo
            && it.newest_note().is_some_and(|n| Some(n) > it.red_since);
        if it.hold.is_none()
            && !redo_runs
            && it
                .pr_status
                .as_ref()
                .is_some_and(|s| s.phase == PrPhase::Open && s.checks == PrChecks::Red)
            && !self.fixing_check(id)
            && !self.waits_on_main(id)
        {
            return Some(NeedsYou::CheckFailed);
        }
        let dropped = self.held_from(id).any(|b| {
            self.items.get(b).is_some_and(|d| {
                matches!(
                    d.closed,
                    Some(
                        Closure::Dismissed
                            | Closure::Upstream
                            | Closure::Cancelled
                            | Closure::Rejected
                    )
                )
            })
        });
        if dropped {
            return Some(NeedsYou::DependencyDropped);
        }
        // A closed attempt is never claimable: only a redo reopens the item.
        if it.pending_fork.is_none() && it.hold.is_none() && !it.paths.is_empty() {
            match it.open_path() {
                None => return Some(NeedsYou::NoOpenAttempt),
                Some(p) if !p.done && p.tries >= ATTEMPTS_ALLOWED => {
                    return Some(NeedsYou::TriesUsed);
                }
                Some(_) => {}
            }
        }
        if self.plan_waiting(id, it) {
            return Some(NeedsYou::PlanWaiting);
        }
        if it.parent.is_none() && self.merge_ready_but_structure(id) && !self.structure_covered(id)
        {
            return Some(NeedsYou::StructureRuling);
        }
        // Last, so an item that also waits for another reason shows that one.
        if it.flagged && it.hold.is_none() {
            return Some(NeedsYou::Flagged);
        }
        // A person works it, so no agent may claim it: where it would be Ready
        // it waits on them. A holder finishes or releases first.
        if matches!(it.assignee, Some(Assignee::Person(_)))
            && it.hold.is_none()
            && it.accepted
            && self.accepted_stage(id, it) == Stage::Ready
        {
            return Some(NeedsYou::Taken);
        }
        None
    }

    /// The wording an open pull request gets on the board, if it has one.
    /// A red check outranks both: that item is in Needs you, or Ready with a redo waiting.
    pub fn pr_waits(&self, id: &ItemId) -> Option<PrWaits> {
        let it = self.items.get(id)?;
        let s = it.pr_status.as_ref().filter(|s| s.phase == PrPhase::Open)?;
        match (s.checks, s.review) {
            (PrChecks::Red, _) => None,
            (_, PrReview::Approved) => Some(PrWaits::ApprovedNotMerged),
            (PrChecks::Green, PrReview::Unreviewed) => Some(PrWaits::CiGreenNoReviewer),
            _ => None,
        }
    }

    /// Whether the root's final review recommends a merge of the request it
    /// still reports, its checks are green, and no review fix is open. A person merges.
    pub fn merge_ready(&self, root: &ItemId) -> bool {
        self.merge_ready_but_structure(root) && self.structure_covered(root)
    }

    /// `merge_ready` without the structure: what a ruling on the links a
    /// request adds is all that stands between it and ready.
    fn merge_ready_but_structure(&self, root: &ItemId) -> bool {
        self.items.get(root).is_some_and(|r| {
            r.closed.is_none()
                // A run it waits on has not passed.
                && r.runs_passed()
                && r.pr_status.as_ref().is_some_and(|status| {
                    r.pr.as_deref().is_some_and(|pr| {
                        status.pr == pr
                            && status.phase == PrPhase::Open
                            && status.checks == PrChecks::Green
                    })
                })
                && r.review_verdict.as_ref().is_some_and(|v| {
                    v.verdict == MergeVerdict::Merge
                        && r.pr.as_deref() == Some(v.pr.as_str())
                        && r.evidence.as_ref().is_some_and(|e| {
                            e.pr == v.pr && v.head.as_deref() == Some(e.head.as_str()) && e.green()
                        })
                })
                && !self.open_fixes(root)
                && self.rules_pass_in_ci(root)
                && self.holdouts_pass(root)
                && self.verification_gaps(root).is_empty()
        })
    }

    /// Whether CI passed every rules check the rules map to a CI check, in
    /// the root's current evidence. A mapped check CI skipped, or did not
    /// report, has not passed. Rules with no mapping pass.
    pub fn rules_pass_in_ci(&self, root: &ItemId) -> bool {
        self.rule_checks(root)
            .iter()
            .all(|c| c.ci.is_none() || c.result == Some(CheckResult::Passed))
    }

    /// Each rules check in effect for `root`, with the CI check that verifies
    /// it and that check's result in the current evidence: `not_run` when the
    /// evidence has no such check, none without a mapping or evidence.
    pub fn rule_checks(&self, root: &ItemId) -> Vec<RuleCheck> {
        let Some(rules) = self.rules_for(root) else {
            return Vec::new();
        };
        let evidence = self.current_evidence(root);
        rules
            .checks
            .iter()
            .map(|command| {
                let ci = rules.ci.get(command).cloned();
                let result = ci.as_ref().and_then(|name| {
                    let e = evidence?;
                    Some(
                        e.checks
                            .iter()
                            .find(|c| c.name == *name)
                            .map_or(CheckResult::NotRun, |c| c.result),
                    )
                });
                RuleCheck {
                    command: command.clone(),
                    ci,
                    result,
                }
            })
            .collect()
    }

    /// The root's evidence when it is about the request the root reports.
    pub fn current_evidence(&self, root: &ItemId) -> Option<&EvidenceNote> {
        let r = self.items.get(root)?;
        r.evidence
            .as_ref()
            .filter(|e| r.pr.as_deref() == Some(e.pr.as_str()))
    }

    /// Whether the root's merge verdict is on another head than its current
    /// evidence, so a fresh final review should read the new head.
    pub fn verdict_behind_head(&self, root: &ItemId) -> bool {
        let Some(e) = self.current_evidence(root) else {
            return false;
        };
        self.items
            .get(root)
            .and_then(|r| r.review_verdict.as_ref())
            .is_some_and(|v| {
                v.verdict == MergeVerdict::Merge
                    && v.pr == e.pr
                    && v.head.as_deref() != Some(e.head.as_str())
            })
    }

    /// Repositories a source cannot read, with the HTTP status it got.
    pub fn stalled_sources(&self) -> impl Iterator<Item = (&str, &str, u16)> {
        self.source_stalls.iter().filter_map(|(k, status)| {
            let (source, repo) = k.split_once('\0')?;
            Some((source, repo, *status))
        })
    }

    /// Children of `id` that are not done.
    pub fn open_children(&self, id: &ItemId) -> Vec<&ItemId> {
        self.items.get(id).map_or_else(Vec::new, |it| {
            it.children.iter().filter(|c| !self.is_closed(c)).collect()
        })
    }

    /// Human input offsets that steer `attempt`: those aimed at the whole
    /// item, the ones inherited from the attempts it branched from up to the
    /// branch point, and its own.
    pub fn human_inputs_on_path(&self, id: &ItemId, attempt: u32) -> Vec<u64> {
        let Some(it) = self.items.get(id) else {
            return Vec::new();
        };
        let mut chain = Vec::new();
        let mut cur = Some(attempt);
        while let Some(a) = cur {
            let Some(p) = it.paths.iter().find(|p| p.attempt == a) else {
                break;
            };
            chain.push(p);
            cur = p.forked_from.as_ref().map(|f| f.from_attempt);
        }
        let mut out = it.human_inputs.clone();
        for (i, p) in chain.iter().enumerate().rev() {
            // A path carries its parent's inputs only up to where it branched.
            let limit = if i == 0 {
                u64::MAX
            } else {
                chain[i - 1].forked_from.as_ref().map_or(u64::MAX, |f| f.at)
            };
            out.extend(p.human_inputs.iter().copied().filter(|o| *o <= limit));
        }
        // The steering note may have been written after the fork decision.
        out.extend(chain.iter().filter_map(|p| p.forked_from.as_ref()?.note));
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Whether the edge "`from` waits on `to`" still holds `from`. A dropped
    /// `to` frees it here and sends `from` to Needs you instead.
    fn waits_on(&self, from: &ItemId, to: &ItemId) -> bool {
        let Some(dep) = self.items.get(to) else {
            return true;
        };
        match dep.closed {
            None => true,
            Some(Closure::Merged | Closure::Completed) => {
                dep.release.is_none() && self.release_edges.contains(&(from.clone(), to.clone()))
            }
            Some(_) => false,
        }
    }

    /// What `id` waits on, open or not. A range scan, not a walk of every edge.
    fn links_from<'a>(&'a self, id: &ItemId) -> impl Iterator<Item = &'a ItemId> + use<'a> {
        let owner = id.clone();
        // "-" sorts before every other valid name, so it bounds the range from below.
        let lowest = ItemId::new("-").expect("a valid name");
        self.edges
            .range((owner.clone(), lowest)..)
            .take_while(move |(a, _)| *a == owner)
            .map(|(_, b)| b)
    }

    /// What `id` is related to, open or not. Nothing decides from this.
    pub fn related_to<'a>(&'a self, id: &ItemId) -> impl Iterator<Item = &'a ItemId> + use<'a> {
        let owner = id.clone();
        let lowest = ItemId::new("-").expect("a valid name");
        self.related
            .range((owner.clone(), lowest)..)
            .take_while(move |(a, _)| *a == owner)
            .map(|(_, b)| b)
    }

    /// Whether a link says `from` waits on `to`, open or not.
    pub fn is_linked(&self, from: &ItemId, to: &ItemId) -> bool {
        self.edges.contains(&(from.clone(), to.clone()))
    }

    /// The items that hold `id` back now, in id order. A link holds whatever
    /// tree, repo or source the other end is in.
    pub fn blockers(&self, id: &ItemId) -> Vec<&ItemId> {
        self.held_from(id)
            .filter(|b| self.waits_on(id, b))
            .collect()
    }

    /// How many open items each item holds back now, directly or through
    /// the items it holds. Only an item that holds at least one is listed.
    /// One with no [`State::blockers`] of its own is a root blocker: the
    /// item to finish first.
    pub fn holds_up(&self) -> BTreeMap<&ItemId, usize> {
        let mut held: BTreeMap<&ItemId, Vec<&ItemId>> = BTreeMap::new();
        for (from, to) in self.edges.iter().chain(&self.derived_edges) {
            if !self.is_closed(from) && self.waits_on(from, to) {
                held.entry(to).or_default().push(from);
            }
        }
        held.keys()
            .map(|&b| {
                let mut seen = BTreeSet::new();
                let mut stack = vec![b];
                while let Some(x) = stack.pop() {
                    for &y in held.get(x).into_iter().flatten() {
                        if y != b && seen.insert(y) {
                            stack.push(y);
                        }
                    }
                }
                (b, seen.len())
            })
            .collect()
    }

    /// The repo an item's work lands in: the nearest target in its ancestry
    /// ([`State::target_of`]). A GitHub or GitLab target names a repo; an ADO target is an
    /// `org/project` that drives rules and spend but is not shown as a repo.
    pub fn repo_of(&self, id: &ItemId) -> Option<&Target> {
        self.target_of(id)
            .filter(|t| matches!(t.source.as_str(), "github" | "gitlab"))
    }

    fn is_closed(&self, id: &ItemId) -> bool {
        self.items.get(id).is_some_and(|i| i.closed.is_some())
    }

    /// Whether work that carries on from an answered question is still open
    /// under `id`. The asking item stays out of Ready meanwhile, so nobody
    /// claims it alongside the agent that took the resume.
    fn resuming(&self, id: &ItemId) -> bool {
        self.items.get(id).is_some_and(|it| {
            it.children.iter().any(|c| {
                self.items
                    .get(c)
                    .is_some_and(|c| c.work == WorkKind::Resume && c.closed.is_none())
            })
        })
    }

    /// Marks the root over budget so the stage does not depend on a later `refused`.
    fn flag_over_budget(&mut self, root: &ItemId) {
        if let Some(r) = self.items.get_mut(root) {
            if !r.over_budget
                && let Some(flagged) = &mut self.probing
            {
                flagged.push(root.clone());
            }
            r.over_budget = true;
        }
    }

    fn item(&self, id: &ItemId) -> Result<&Item, Reject> {
        self.items.get(id).ok_or(Reject::UnknownItem)
    }

    fn item_mut(&mut self, id: &ItemId) -> Result<&mut Item, Reject> {
        self.items.get_mut(id).ok_or(Reject::UnknownItem)
    }

    /// The item, where an agent must hold it on `attempt`; others may act freely.
    fn acting_on(&self, id: &ItemId, attempt: u32, rec: &WorkLogged) -> Result<&Item, Reject> {
        let it = self.item(id)?;
        if rec.actor == Actor::Agent {
            match &it.hold {
                Some(h) if h.by == rec.by && h.attempt == attempt => {}
                _ => return Err(Reject::NotHolder),
            }
        } else if it.hold.as_ref().is_some_and(|h| h.attempt != attempt) {
            // A person or the tracker must name the attempt that is running.
            return Err(Reject::WrongAttempt);
        }
        Ok(it)
    }

    /// Whether the writer may make the record if it cites evidence: the holder
    /// for a decision or prerequisite, someone who may answer for an answer.
    /// Lets the tracker check what evidence points at only for a writer the
    /// fold would let act.
    pub fn may_cite(&self, rec: &WorkLogged) -> Result<(), Reject> {
        match &rec.record {
            WorkRecord::Decision { item, attempt, .. } => self.agent_holder(item, *attempt, rec),
            WorkRecord::Prerequisite {
                item,
                attempt,
                triage,
                ..
            } => self
                .prerequisite_holder(item, *attempt, triage.as_ref(), rec)
                .map(|_| ()),
            WorkRecord::Answer { item, .. } => self.may_answer(item, rec).map(|_| ()),
            _ => Ok(()),
        }
    }

    /// The item whose holder may write a prerequisite for `item`: `item`
    /// itself, or with `triage` the triage item under it. Closing `item`
    /// ends that claim, so a held triage item means `item` is open.
    fn prerequisite_holder<'a>(
        &self,
        item: &'a ItemId,
        attempt: u32,
        triage: Option<&'a ItemId>,
        rec: &WorkLogged,
    ) -> Result<&'a ItemId, Reject> {
        let holder = triage.unwrap_or(item);
        self.agent_holder(holder, attempt, rec)?;
        if let Some(t) = triage {
            let t = self.item(t)?;
            if t.work != WorkKind::Triage || t.parent.as_ref() != Some(item) {
                return Err(Reject::NotHolder);
            }
        }
        Ok(holder)
    }

    /// Sets who works an open, accepted item, for `taken` and `reassigned`.
    fn assign(
        &mut self,
        id: &ItemId,
        to: Option<Assignee>,
        rec: &WorkLogged,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        let it = self.item_mut(id)?;
        if it.closed.is_some() {
            return Err(Reject::Closed);
        }
        if !it.accepted {
            return Err(Reject::NotReady);
        }
        if it.assignee == to {
            return Err(Reject::NoChange);
        }
        it.assignee = to;
        Ok(())
    }

    fn agent_holder(&self, id: &ItemId, attempt: u32, rec: &WorkLogged) -> Result<(), Reject> {
        if rec.actor != Actor::Agent {
            return Err(Reject::ActorNotAllowed);
        }
        self.acting_on(id, attempt, rec).map(|_| ())
    }

    /// From format 14, whether `rec` is from the agent whose hold on `attempt`
    /// lapsed, with nobody holding the item since. Such an agent may still ask
    /// or release as a wait, once: either ends the late window.
    fn late_writer(&self, id: &ItemId, attempt: u32, rec: &WorkLogged) -> Result<bool, Reject> {
        let it = self.item(id)?;
        Ok(self.format() >= FORMAT_V14
            && rec.actor == Actor::Agent
            && it.hold.is_none()
            && it.closed.is_none()
            && it.open_question.is_none()
            && it.pending_fork.is_none()
            && it
                .lapsed
                .as_ref()
                .is_some_and(|h| h.by == rec.by && h.attempt == attempt)
            && it
                .paths
                .last()
                .is_some_and(|p| p.attempt == attempt && !p.done && !p.closed))
    }

    /// Ends a hold (or a late window) as a wait: charged like a release, and
    /// the claim it ended is given back. Only failures use up a try.
    fn park_wait(
        &mut self,
        id: &ItemId,
        attempt: u32,
        rec: &WorkLogged,
        held: bool,
    ) -> Result<(), Reject> {
        if held {
            self.acting_on(id, attempt, rec)?;
        }
        let root = self.item(id)?.root.clone();
        self.charge(id, &root, rec);
        let it = self.item_mut(id)?;
        it.hold = None;
        it.lapsed = None;
        if let Some(p) = it.paths.iter_mut().find(|p| p.attempt == attempt) {
            p.tries = p.tries.saturating_sub(1);
        }
        Ok(())
    }

    fn check_evidence(offset: u64, evidence: &[Evidence]) -> Result<(), Reject> {
        // Only work.events offsets can be compared with this record's own.
        if evidence
            .iter()
            .any(|e| e.stream == WORK_EVENTS && e.offset >= offset)
        {
            return Err(Reject::EvidenceFromTheFuture);
        }
        Ok(())
    }

    fn new_item(&mut self, item: Item) {
        if let Some(p) = &item.parent
            && let Some(parent) = self.items.get_mut(p)
        {
            parent.children.push(item.id.clone());
        }
        let id = item.id.clone();
        self.items.insert(id.clone(), item);
        self.track(&id);
    }

    /// Brings the waiting-proposal count in line with `id` after anything
    /// that can change whether it is a proposal waiting for a person.
    fn track(&mut self, id: &ItemId) {
        let now = self
            .items
            .get(id)
            .filter(|i| !i.accepted && i.closed.is_none())
            .and_then(|i| i.proposed_from.as_ref())
            .map(|f| f.1.clone());
        if self.waiting.from.get(id) == now.as_ref() {
            return;
        }
        if let Some(old) = self.waiting.from.remove(id)
            && let Some(n) = self.waiting.per_root.get_mut(&old)
        {
            *n -= 1;
            if *n == 0 {
                self.waiting.per_root.remove(&old);
            }
        }
        if let Some(root) = now {
            *self.waiting.per_root.entry(root.clone()).or_default() += 1;
            self.waiting.from.insert(id.clone(), root);
        }
    }

    fn blank(id: &ItemId, work: WorkKind, title: &str) -> Item {
        Item {
            id: id.clone(),
            work,
            title: title.to_string(),
            parent: None,
            root: id.clone(),
            depth: 0,
            children: Vec::new(),
            proposed_by_agent: false,
            proposed_from: None,
            changed_upstream: false,
            gated: false,
            left_scope: false,
            flagged: false,
            snoozed: None,
            parked_at_ms: None,
            parked_kind: None,
            waiting_since: None,
            block: None,
            review_ask: None,
            changes_ask: None,
            changes_asked: 0,
            auto_merge: None,
            merge_marked: None,
            assignee: None,
            left_scope_by_sync: false,
            accepted: false,
            accepted_by_person: false,
            triage_skipped: None,
            admitted_by: None,
            incidents: Vec::new(),
            structure: None,
            structure_approved: Vec::new(),
            outside_author: false,
            policy_held: false,
            person_touched: false,
            admission: None,
            intake_tier: None,
            labels: Vec::new(),
            milestone: None,
            class: Class::default(),
            tier: None,
            proposal: None,
            hold: None,
            closed: None,
            closed_by_sync: false,
            reopened_by: None,
            redos: 0,
            over_budget: false,
            open_question: None,
            lapsed: None,
            ask: None,
            branch: None,
            pr: None,
            pr_status: None,
            red_since: None,
            flake_retried: None,
            check_failures: Vec::new(),
            assumptions: Vec::new(),
            assumed_total: 0,
            fix_check: None,
            runs: Vec::new(),
            fix_run: None,
            fix_main: None,
            update_branch: None,
            stale: None,
            rework_of: None,
            first_claim_ms: None,
            rulings_built_on: None,
            cost_micros: 0,
            usage: BTreeMap::new(),
            context: BTreeMap::new(),
            context_agents: BTreeMap::new(),
            paths: Vec::new(),
            human_inputs: Vec::new(),
            pending_fork: None,
            target: None,
            release: None,
            review: None,
            findings: Vec::new(),
            finding: None,
            review_verdict: None,
            evidence: None,
            verify: None,
            check: None,
            contender: None,
            selection: None,
            deploys: Vec::new(),
            rollbacks: 0,
            reverted: None,
            holdout_results: None,
            changes: None,
            lane_at_merge: None,
            retro: None,
            architecture: None,
            reported: None,
            workers: Vec::new(),
        }
    }

    fn draw_cost(&mut self, root: &ItemId, micros: u64) {
        if let Some(b) = self.budgets.get_mut(root) {
            b.cost_left_micros = b.cost_left_micros.saturating_sub(micros);
        }
    }

    /// Every price in effect at `at_ms`, by model and unit.
    pub fn prices_in_effect(&self, at_ms: u64) -> Vec<PriceInEffect> {
        let mut out = Vec::new();
        for (model, units) in &self.prices {
            for (unit, list) in units {
                if let Some((since_ms, price_micros)) =
                    list.iter().rev().find(|(from, _)| *from <= at_ms)
                {
                    out.push(PriceInEffect {
                        model: model.clone(),
                        unit: *unit,
                        price_micros: *price_micros,
                        since_ms: *since_ms,
                    });
                }
            }
        }
        out
    }

    /// The price of one unit of `model` for usage logged at `at_ms`: the latest
    /// in effect then.
    fn price(&self, model: &str, unit: PriceUnit, at_ms: u64) -> Option<u64> {
        let list = self.prices.get(model)?.get(&unit)?;
        list.iter()
            .rev()
            .find(|(from, _)| *from <= at_ms)
            .map(|(_, p)| *p)
    }

    /// Charges `item` and draws `root`'s budget for what the record reports.
    /// Usage with no price is charged nothing until a price comes, but the
    /// report is charged at least its floor meanwhile. From format 41 the
    /// claim's extensions may have charged part of it already: only the usage
    /// beyond what they reported is charged, and the floor less what they
    /// charged.
    fn charge(&mut self, item: &ItemId, root: &ItemId, rec: &WorkLogged) {
        let Some(c) = rec.record.charge() else {
            return;
        };
        let asked = matches!(rec.record, WorkRecord::Question { .. });
        let (usage, floor) = match self.beyond_reported(item, &c, asked) {
            Some((usage, floor)) => (std::borrow::Cow::Owned(usage), floor),
            None => (std::borrow::Cow::Borrowed(c.usage), c.floor_micros),
        };
        self.charge_usage(item, root, &usage, floor, rec.at_ms);
        // A cost reported before format 8, on top of the floor.
        if c.cost_micros > 0 {
            if let Some(it) = self.items.get_mut(item) {
                it.cost_micros = it.cost_micros.saturating_add(c.cost_micros);
            }
            self.draw_cost(root, c.cost_micros);
        }
    }

    /// Prices `usage` logged at `at_ms`, charges `item` the priced part or
    /// `floor_micros` if that is more, and draws it from `root`'s budget.
    /// Usage with no price waits for one. Answers what was charged.
    fn charge_usage(
        &mut self,
        item: &ItemId,
        root: &ItemId,
        usage: &[Usage],
        floor_micros: u64,
        at_ms: u64,
    ) -> u64 {
        let mut by_model: BTreeMap<String, ModelSpend> = BTreeMap::new();
        let mut priced = 0u64;
        let mut waiting = Vec::new();
        for u in usage
            .iter()
            .filter(|u| u.amounts().iter().any(|(_, n)| *n > 0))
        {
            let m = by_model.entry(u.model().to_owned()).or_default();
            for (unit, n) in u.amounts().into_iter().filter(|(_, n)| *n > 0) {
                m.add_amount(unit, n);
                match self.price(u.model(), unit, at_ms) {
                    Some(p) => {
                        let cost = unit.cost_micros(n, p);
                        m.cost_micros = m.cost_micros.saturating_add(cost);
                        priced = priced.saturating_add(cost);
                    }
                    None => {
                        m.unpriced = true;
                        waiting.push((u.model().to_owned(), unit, n));
                    }
                }
            }
        }
        let charged = floor_micros.max(priced);
        if let Some(it) = self.items.get_mut(item) {
            it.cost_micros = it.cost_micros.saturating_add(charged);
            for (model, m) in &by_model {
                it.usage.entry(model.clone()).or_default().add(m);
            }
        }
        self.draw_cost(root, charged);
        if !waiting.is_empty() {
            self.unpriced.push(Unpriced {
                item: item.clone(),
                root: root.clone(),
                floor_micros,
                priced_micros: priced,
                charged_micros: charged,
                waiting,
            });
        }
        charged
    }

    /// Prices usage that was waiting for `model`'s `unit`, and draws what it
    /// costs beyond what its report was already charged.
    fn reprice(&mut self, model: &str, unit: PriceUnit, price_micros: u64) {
        let mut draws = Vec::new();
        for u in &mut self.unpriced {
            let before = u.waiting.len();
            let mut gained = 0u64;
            u.waiting.retain(|(m, un, n)| {
                let hit = m == model && *un == unit;
                if hit {
                    gained = gained.saturating_add(unit.cost_micros(*n, price_micros));
                }
                !hit
            });
            if u.waiting.len() == before {
                continue;
            }
            u.priced_micros = u.priced_micros.saturating_add(gained);
            let now = u.floor_micros.max(u.priced_micros);
            let extra = now.saturating_sub(u.charged_micros);
            u.charged_micros = now;
            draws.push((u.item.clone(), u.root.clone(), gained, extra));
        }
        self.unpriced.retain(|u| !u.waiting.is_empty());
        for (item, root, gained, extra) in draws {
            let still = self
                .unpriced
                .iter()
                .any(|u| u.item == item && u.waiting.iter().any(|(m, _, _)| m == model));
            if let Some(it) = self.items.get_mut(&item) {
                it.cost_micros = it.cost_micros.saturating_add(extra);
                if let Some(m) = it.usage.get_mut(model) {
                    m.cost_micros = m.cost_micros.saturating_add(gained);
                    m.unpriced = still;
                }
            }
            self.draw_cost(&root, extra);
        }
    }

    /// Models with usage that has no price yet.
    pub fn unpriced_models(&self) -> BTreeSet<&str> {
        self.unpriced
            .iter()
            .flat_map(|u| u.waiting.iter().map(|(m, _, _)| m.as_str()))
            .collect()
    }

    /// Checks the cost fields of a report before anything changes.
    fn check_charge(&self, rec: &WorkLogged) -> Result<(), Reject> {
        let Some(c) = rec.record.charge() else {
            return Ok(());
        };
        if self.format() < FORMAT_V8 {
            return Ok(());
        }
        if c.cost_micros > 0 {
            return Err(Reject::BadUsage);
        }
        self.check_usage(c.usage, rec.at_ms)
    }

    /// Checks a report's usage: at most 16 entries, each model once and
    /// named plainly, and not so many models waiting for a price.
    fn check_usage(&self, usage: &[Usage], at_ms: u64) -> Result<(), Reject> {
        if usage.len() > MAX_USAGE_ENTRIES {
            return Err(Reject::BadUsage);
        }
        let mut seen = BTreeSet::new();
        for u in usage {
            if !model_name_ok(u.model()) || !seen.insert(u.model()) {
                return Err(Reject::BadUsage);
            }
        }
        // Each made-up model would wait for a price forever, so their number is bounded.
        let mut unpriced = self.unpriced_models();
        for u in usage {
            let waits = u
                .amounts()
                .iter()
                .any(|(unit, n)| *n > 0 && self.price(u.model(), *unit, at_ms).is_none());
            if waits {
                unpriced.insert(u.model());
            }
        }
        if unpriced.len() > MAX_UNPRICED_MODELS {
            return Err(Reject::BadUsage);
        }
        Ok(())
    }

    /// The highest format a record on this log may have. A `format_raised`
    /// record raises it.
    pub fn format(&self) -> u32 {
        self.format.unwrap_or(FORMAT_V1)
    }

    fn step(&mut self, offset: u64, rec: &WorkLogged) -> Result<(), Reject> {
        if let Err(e) = self.step_record(offset, rec) {
            // A probe rolls its flags back, so only a real fold records the wait they began.
            if self.probing.is_none() {
                self.track_waiting_since_refused(offset, rec);
            }
            return Err(e);
        }
        self.track_human_wait(rec);
        self.track_waiting_since(offset, rec);
        self.refresh_derived(offset, rec);
        self.track_retro(offset, rec);
        self.settle_architecture(rec);
        if let Some(item) = rec.record.item() {
            self.settle_fix_check(item);
            self.settle_fix_main(item);
            self.settle_branch_update(item);
            // Creating the item, and a person's own triage, leave it as the
            // policy found it; anything else a person writes is their say.
            let creating = matches!(
                rec.record,
                WorkRecord::Imported { .. }
                    | WorkRecord::Proposed { .. }
                    | WorkRecord::Triaged { .. }
            );
            // Only on a log at the policy's format: older states stay as they were.
            if rec.actor == Actor::Person && !creating && self.format() >= FORMAT_V25 {
                let root = self.items.get(item).map(|i| i.root.clone());
                if let Some(it) = root.and_then(|r| self.items.get_mut(&r)) {
                    it.person_touched = true;
                }
            }
        }
        Ok(())
    }

    /// The live workers `supervisor` registered.
    pub fn live_workers<'a>(
        &'a self,
        supervisor: &'a Key,
    ) -> impl Iterator<Item = (&'a Key, &'a Worker)> {
        self.workers
            .iter()
            .filter(move |(_, w)| &w.supervisor == supervisor && w.stopped_ms.is_none())
    }

    /// The live worker whose token hashes to `token_sha256`.
    pub fn worker_by_token(&self, token_sha256: &str) -> Option<(&Key, &Worker)> {
        self.workers
            .iter()
            .find(|(_, w)| w.stopped_ms.is_none() && w.token_sha256 == token_sha256)
    }

    /// A record a worker wrote names its live supervisor, and only a worker's
    /// record names one, so every worker record is attributed to both.
    fn check_worker(&self, rec: &WorkLogged) -> Result<(), Reject> {
        let worker = self.workers.get(&rec.by);
        match (&rec.sup, worker) {
            // A name with a `-` is a worker's: no agent may write under one.
            (None, None)
                if rec.actor == Actor::Agent
                    && self.format() >= FORMAT_V21
                    && rec.by.as_str().contains('-') =>
            {
                Err(Reject::BadWorker)
            }
            (None, None) => Ok(()),
            (None, Some(_)) if rec.actor != Actor::Agent => Ok(()),
            (Some(sup), Some(w))
                if rec.actor == Actor::Agent && &w.supervisor == sup && w.stopped_ms.is_none() =>
            {
                Ok(())
            }
            _ => Err(Reject::BadWorker),
        }
    }

    fn step_record(&mut self, offset: u64, rec: &WorkLogged) -> Result<(), Reject> {
        if let Some(raised) = format_gate(FORMAT, self.format(), rec)? {
            self.format = Some(raised);
            if raised >= FORMAT_V25 && self.policy_since.is_none() {
                self.policy_since = Some(offset);
            }
            return Ok(());
        }
        self.check_charge(rec)?;
        self.check_worker(rec)?;
        match &rec.record {
            WorkRecord::Imported {
                item,
                source,
                upstream_id,
                title,
                labels,
                milestone,
                outside,
            } => {
                if rec.actor == Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                let up = format!("{source}\n{upstream_id}");
                if self.upstream.contains_key(&up) {
                    return Err(Reject::Duplicate);
                }
                if self.items.contains_key(item) {
                    if self.format() < FORMAT_V6 {
                        return Err(Reject::Duplicate);
                    }
                    // Only a prerequisite a person accepted is attached, to
                    // the issue ingest opened for it, so the mark has no
                    // root to gate here.
                    return self.attach_upstream(item, source, upstream_id, up);
                }
                self.upstream.insert(up, item.clone());
                self.budgets.insert(item.clone(), Budget::for_new_root());
                let mut root = Self::blank(item, WorkKind::Fix, title);
                root.labels = clean_labels(labels);
                root.milestone = milestone.as_deref().and_then(clean_milestone);
                root.outside_author = *outside;
                root.target = upstream_id.split_once('#').and_then(|(repo, _)| {
                    repo.contains('/').then(|| Target {
                        source: source.clone(),
                        repo: repo.to_owned(),
                    })
                });
                self.new_item(root);
            }
            WorkRecord::Proposed {
                item,
                parent,
                key,
                work,
                title,
                review,
            } => {
                // Nothing but a person starts agent work on an outside
                // author's issue before a person accepts it (format 49).
                if rec.actor != Actor::Person
                    && matches!(work, WorkKind::Triage | WorkKind::Augment)
                    && let Some(p) = parent.as_ref().and_then(|p| self.items.get(p))
                    && p.outside_author
                    && !p.accepted
                {
                    return Err(Reject::OutsideAuthor);
                }
                self.propose(
                    rec,
                    item,
                    parent.as_ref(),
                    key,
                    *work,
                    title,
                    review.as_ref(),
                )?;
                // CI may settle before the request's final review is opened;
                // the verify item takes its tier, so it opens with it.
                if let (Some(root), Some(spec)) = (parent, review)
                    && spec.pass == ReviewPass::Final
                {
                    self.verify_new_head(offset, root);
                    // Checks that matched before the final review existed
                    // had no tier to take; they open now, and it waits on them.
                    self.open_check_reviews(offset, root);
                    self.final_waits_on_checks(root, &spec.pr);
                }
            }
            WorkRecord::Triaged {
                item,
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
            } => {
                if *tier >= TIERS {
                    return Err(Reject::BadTier);
                }
                let held = self.may_triage(item, rec)?;
                // Checked before anything changes, so a refused value leaves no half-set class.
                let dims = [
                    (ClassDim::Type, item_type),
                    (ClassDim::Area, area),
                    (ClassDim::Size, size),
                ];
                let mut chosen = Vec::new();
                for (dim, v) in dims {
                    if let Some(v) = v {
                        chosen.push((dim, self.vocab_value(item, dim, v)?));
                    }
                }
                if needs.is_some() && self.item(item)?.root != *item {
                    return Err(Reject::BadClass);
                }
                let chosen_needs = match needs {
                    Some(n) => Some(self.vocab_needs(item, n)?),
                    None => None,
                };
                if let Some((triage, attempt)) = held {
                    let same = self.item(item)?.proposal.as_ref().is_some_and(|p| {
                        p.tier == *tier
                            && p.why == *why
                            && p.duplicate_of == *duplicate_of
                            && p.unclear == *unclear
                            && p.depends_on == *depends_on
                            && p.related == *related
                            && p.split == *split
                    });
                    if !same && let Ok(path) = self.path_mut(&triage, attempt) {
                        path.triages = path.triages.saturating_add(1);
                    }
                }
                // An agent may hold the item already: a person can accept it
                // before triage ends, and an agent claims the fix.
                let holder = self.item(item)?.hold.as_ref().map(|h| h.attempt);
                self.item_mut(item)?.proposal = Some(Proposal {
                    tier: *tier,
                    why: why.clone(),
                    duplicate_of: duplicate_of.clone(),
                    unclear: *unclear,
                    depends_on: depends_on.clone(),
                    related: related.clone(),
                    split: split.clone(),
                    edited: false,
                    at: offset,
                    by: Some(rec.by.clone()),
                });
                let it = self.item_mut(item)?;
                it.changed_upstream = false;
                for (dim, v) in chosen {
                    it.class.set(dim, v, ClassBy::Triage);
                }
                if let Some(n) = chosen_needs {
                    it.class.set_needs(n, ClassBy::Triage);
                }
                // An unclear item reaches a person as a question, not as Ready work.
                if unclear.is_some() && it.open_question.is_none() {
                    it.open_question = Some(offset);
                    it.ask = Some(Ask {
                        options: Vec::new(),
                        default: None,
                        attempt: 0,
                        unclear: *unclear,
                    });
                    // A question frees its asker: whoever holds the item lets go.
                    if let Some(attempt) = holder
                        && self.format() >= FORMAT_V27
                    {
                        self.park_wait(item, attempt, rec, false)?;
                    }
                }
            }
            WorkRecord::Accepted {
                item,
                tier,
                triage_skipped,
                admitted_by,
            } => {
                if rec.actor == Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                // From format 49 a root whose issue came from an author with
                // no write access waits for a person: no rule admits it.
                if rec.actor != Actor::Person && self.item(item)?.outside_author {
                    return Err(Reject::OutsideAuthor);
                }
                if let Some(rule) = admitted_by {
                    // Only the tracker's policy accepts for a rule, and only a
                    // triage answer nobody has touched; it never replaces a
                    // person's acceptance.
                    if rec.actor != Actor::Tracker || triage_skipped.is_some() {
                        return Err(Reject::ActorNotAllowed);
                    }
                    if rule.is_empty() || rule.len() > MAX_RULE_NAME {
                        return Err(Reject::TooLong);
                    }
                    self.policy_blocker(item)?;
                }
                if let Some(rule) = triage_skipped {
                    // Only ingest, writing as the tracker, admits a root past
                    // triage, and only an imported root that has no children.
                    if rec.actor != Actor::Tracker {
                        return Err(Reject::ActorNotAllowed);
                    }
                    if rule.len() > MAX_RULE_NAME {
                        return Err(Reject::TooLong);
                    }
                    let it = self.item(item)?;
                    if it.parent.is_some() || !it.children.is_empty() {
                        return Err(Reject::NotARoot);
                    }
                }
                if tier.is_some_and(|t| t >= TIERS) {
                    return Err(Reject::BadTier);
                }
                let format = self.format();
                let it = self.item_mut(item)?;
                let before = it.tier;
                // A tier a person set while editing outranks the triage proposal, which
                // outranks the intake rule's.
                it.tier = tier
                    .or(it.tier)
                    .or(it.proposal.as_ref().map(|p| p.tier))
                    .or(it.intake_tier)
                    .or(Some(DEFAULT_TIER));
                let set = it.tier.unwrap_or(DEFAULT_TIER);
                it.accepted = true;
                it.triage_skipped.clone_from(triage_skipped);
                it.admitted_by.clone_from(admitted_by);
                it.accepted_by_person = rec.actor == Actor::Person && format >= FORMAT_V6;
                // A proposal gets its root budget when a person accepts it, not before.
                if it.parent.is_none() {
                    self.budgets
                        .entry(item.clone())
                        .or_insert_with(Budget::for_new_root);
                }
                self.track(item);
                // Resume work an unaccepted item's answer made waits for this.
                let tier = self.item(item)?.tier;
                let waiting: Vec<ItemId> = self.item(item)?.children.clone();
                let mut resumed = Vec::new();
                for c in waiting {
                    if let Some(c) = self.items.get_mut(&c)
                        && c.work == WorkKind::Resume
                    {
                        if !c.accepted {
                            resumed.push(c.id.clone());
                        }
                        c.accepted = true;
                        c.tier = tier;
                    }
                }
                self.item_mut(item)?.admission = admitted_by.as_ref().map(|_| Admission {
                    tier_before: before,
                    tier_set: set,
                    resumed,
                });
            }
            WorkRecord::IntakeTier { item, tier } => {
                if rec.actor != Actor::Tracker {
                    return Err(Reject::ActorNotAllowed);
                }
                if *tier >= TIERS {
                    return Err(Reject::BadTier);
                }
                let it = self.item_mut(item)?;
                if it.parent.is_some() || it.accepted || it.closed.is_some() {
                    return Err(Reject::NotAdmissible);
                }
                if it.intake_tier == Some(*tier) {
                    return Err(Reject::NoChange);
                }
                it.intake_tier = Some(*tier);
            }
            WorkRecord::AdmissionUndone { item } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let it = self.item(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // Once work has started, closing the item is the way out.
                if it.admitted_by.is_none() || it.hold.is_some() || !it.paths.is_empty() {
                    return Err(Reject::NotAdmissible);
                }
                let it = self.item_mut(item)?;
                it.accepted = false;
                it.accepted_by_person = false;
                it.admitted_by = None;
                it.policy_held = true;
                it.flagged = false;
                // Back to the tier the item had, unless a person changed it since.
                let admission = it.admission.take();
                if let Some(a) = &admission
                    && it.tier == Some(a.tier_set)
                {
                    it.tier = a.tier_before;
                }
                self.track(item);
                for c in admission.map(|a| a.resumed).unwrap_or_default() {
                    if let Some(c) = self.items.get_mut(&c) {
                        c.accepted = false;
                        c.tier = None;
                    }
                }
            }
            WorkRecord::Prerequisite {
                item,
                attempt,
                prerequisite,
                key,
                new,
                done_when,
                triage,
                ..
            } => self.prerequisite(
                offset,
                rec,
                item,
                *attempt,
                prerequisite,
                key,
                new.as_ref(),
                *done_when,
                triage.as_ref(),
            )?,
            WorkRecord::Shipped { item, release } => {
                if rec.actor == Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                if release.is_empty() {
                    return Err(Reject::MissingField);
                }
                let it = self.item_mut(item)?;
                if !matches!(it.closed, Some(Closure::Merged | Closure::Completed)) {
                    return Err(Reject::NotClosed);
                }
                it.release = Some(release.clone());
            }
            WorkRecord::Linked { item, to } => {
                self.item(item)?;
                self.item(to)?;
                let scope = if rec.actor == Actor::Agent {
                    Some(self.agent_may_link(item, to, rec)?)
                } else {
                    None
                };
                if item == to || self.reaches(to, item) {
                    return Err(Reject::Cycle);
                }
                if let Some((worker, attempt)) = scope {
                    let p = self.path_mut(&worker, attempt)?;
                    if p.links >= MAX_LINKS {
                        return Err(Reject::LimitReached);
                    }
                    p.links += 1;
                }
                self.add_edge((item.clone(), to.clone()));
            }
            WorkRecord::Unlinked { item, to } => {
                if rec.actor == Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                self.item(item)?;
                self.drop_edge(&(item.clone(), to.clone()));
                self.release_edges.remove(&(item.clone(), to.clone()));
            }
            WorkRecord::Related { item, to } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                self.item(item)?;
                self.item(to)?;
                if item == to {
                    return Err(Reject::Cycle);
                }
                let already = self.related.contains(&(item.clone(), to.clone()));
                if !already
                    && (self.related_to(item).count() >= MAX_RELATED
                        || self.related_to(to).count() >= MAX_RELATED)
                {
                    return Err(Reject::LimitReached);
                }
                self.related.insert((item.clone(), to.clone()));
                self.related.insert((to.clone(), item.clone()));
            }
            WorkRecord::Unrelated { item, to } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                self.item(item)?;
                self.related.remove(&(item.clone(), to.clone()));
                self.related.remove(&(to.clone(), item.clone()));
            }
            WorkRecord::Context { item, entry, .. } => {
                self.item(item)?;
                if rec.actor == Actor::Agent {
                    let (worker, attempt) = self
                        .agent_scope(item, &rec.by, false)
                        .ok_or(Reject::NotHolder)?;
                    let p = self.path_mut(&worker, attempt)?;
                    if p.context_writes >= MAX_CONTEXT {
                        return Err(Reject::LimitReached);
                    }
                    p.context_writes += 1;
                }
                let it = self.item_mut(item)?;
                it.context.insert(entry.clone(), offset);
                if rec.actor == Actor::Agent {
                    it.context_agents.insert(entry.clone(), rec.by.clone());
                } else {
                    it.context_agents.remove(entry);
                }
            }
            WorkRecord::Claimed {
                item,
                attempt,
                deadline_ms,
                rulings_version,
                procedure,
                ..
            } => {
                if rec.actor != Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                if procedure.as_ref().is_some_and(|p| !p.is_valid()) {
                    return Err(Reject::BadProcedure);
                }
                let it = self.item(item)?;
                // A claim names the set it carried, so the set must be one the
                // feature has had.
                if let Some(v) = rulings_version {
                    self.feature_version_of(item, *v)?;
                }
                // A path that used its claims goes to Needs you; only a redo reopens the item.
                let retry = it.pending_fork.is_none() && !it.paths.is_empty();
                if retry
                    && it
                        .open_path()
                        .is_some_and(|p| !p.done && p.tries >= ATTEMPTS_ALLOWED)
                {
                    return Err(Reject::TooManyTries);
                }
                let root = it.root.clone();
                if self
                    .budgets
                    .get(&root)
                    .is_some_and(|b| b.cost_left_micros == 0)
                {
                    self.flag_over_budget(&root);
                    return Err(Reject::OverBudget);
                }
                let stage = self.stage(item).ok_or(Reject::UnknownItem)?;
                // A retry follows a release, lapse or give-up, which leave the item Ready.
                if stage != Stage::Ready {
                    return Err(Reject::NotReady);
                }
                // Judged at the claim's own time, so a replay agrees with the tracker.
                if self.blocked_at(item, rec.at_ms) {
                    return Err(Reject::Blocked);
                }
                // Only Ready fills the hold, so this keeps one holder per attempt.
                if let Some(Assignee::Agent(a)) = &self.items[item].assignee
                    && *a != rec.by
                {
                    return Err(Reject::NotAssignee);
                }
                if self.items[item].work == WorkKind::Review {
                    let root = self.items[item].root.clone();
                    if self.worked_on(&root, &rec.by) {
                        return Err(Reject::SelfReview);
                    }
                }
                if self.contender_kept_from(item, &rec.by) {
                    return Err(Reject::SameContender);
                }
                self.holders.note(&rec.by, item);
                let it = self.item_mut(item)?;
                it.first_claim_ms.get_or_insert(rec.at_ms);
                it.rulings_built_on = *rulings_version;
                let want = it.next_attempt();
                if *attempt != want {
                    return Err(Reject::WrongAttempt);
                }
                if retry {
                    if let Some(p) = it.paths.iter_mut().rev().find(|p| p.attempt == want) {
                        p.tries += 1;
                        // Each try names its own: a retry may run a newer revision.
                        p.procedure = procedure.clone();
                    }
                } else {
                    it.paths.push(Path {
                        attempt: *attempt,
                        tries: 1,
                        done: false,
                        closed: false,
                        forked_from: it.pending_fork.take(),
                        decisions: Vec::new(),
                        steps: Vec::new(),
                        edits: Vec::new(),
                        human_inputs: Vec::new(),
                        progress: 0,
                        context_writes: 0,
                        posts: 0,
                        triages: 0,
                        questions: 0,
                        answers: 0,
                        links: 0,
                        capped: false,
                        findings: 0,
                        proven: Vec::new(),
                        revert_tests: Vec::new(),
                        summary_accurate: None,
                        procedure: procedure.clone(),
                    });
                    // A new attempt answers the asks made on the last one's request.
                    it.review_ask = None;
                    it.changes_ask = None;
                }
                if it.work != WorkKind::Review
                    && !it.workers.contains(&rec.by)
                    && it.workers.len() < MAX_WORKERS
                {
                    it.workers.push(rec.by.clone());
                }
                it.lapsed = None;
                // A claim's usage counts from the claim.
                it.reported = None;
                it.hold = Some(Hold {
                    by: rec.by.clone(),
                    attempt: *attempt,
                    deadline_ms: *deadline_ms,
                    active_ms: rec.at_ms,
                });
            }
            WorkRecord::UsageReported {
                item,
                attempt,
                usage,
            } => self.usage_reported(offset, rec, item, *attempt, usage)?,
            WorkRecord::Progress {
                item,
                attempt,
                branch,
                pr,
                ..
            } => {
                let it = self.acting_on(item, *attempt, rec)?;
                if pr.is_some() && it.contender.is_some() {
                    return Err(Reject::ContenderPr);
                }
                // One request, one item: another's request cannot be borrowed to close this one.
                if let Some(pr) = pr
                    && self
                        .items
                        .values()
                        .any(|o| o.id != *item && o.closed.is_none() && o.pr.as_ref() == Some(pr))
                {
                    return Err(Reject::PrInUse);
                }
                if rec.actor == Actor::Agent {
                    let p = self.path_mut(item, *attempt)?;
                    if p.progress >= MAX_PROGRESS {
                        return Err(Reject::LimitReached);
                    }
                    p.progress += 1;
                }
                let it = self.item_mut(item)?;
                if branch.is_some() {
                    it.branch = branch.clone();
                }
                if pr.is_some() {
                    // A status describes one request; a new one starts blank.
                    if it.pr != *pr {
                        it.pr_status = None;
                        it.red_since = None;
                        it.review_ask = None;
                        it.changes_ask = None;
                    }
                    it.pr = pr.clone();
                }
            }
            WorkRecord::Done {
                item,
                attempt,
                runs,
                ..
            } => {
                self.check_runs(item, runs)?;
                let it = self.acting_on(item, *attempt, rec)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // Reviews of a pull request do not hold back its author's own completion.
                // From format 25 neither do triage and augment items nobody started: the
                // fix is done, so they are moot and are cancelled with it.
                let moot_ok = self.format() >= FORMAT_V25;
                // A gated split ends its own part once it has posted the plan:
                // the children it posted wait, unstarted, for a person.
                let gated = it.gated;
                let mut moot = Vec::new();
                let mut plan = false;
                for c in self.open_children(item) {
                    let Some(child) = self.items.get(c) else {
                        continue;
                    };
                    if child.work == WorkKind::Review {
                        continue;
                    }
                    let unstarted = child.hold.is_none() && child.paths.is_empty();
                    let routine = matches!(child.work, WorkKind::Triage | WorkKind::Augment);
                    if gated && unstarted {
                        plan = true;
                    } else if moot_ok && routine && unstarted {
                        moot.push(c.clone());
                    } else {
                        return Err(Reject::OpenChildren);
                    }
                }
                if let Some(spec) = &it.review
                    && spec.pass == ReviewPass::Final
                    && !self.verdict_given(item)
                {
                    return Err(Reject::MissingField);
                }
                // A verify item ends once every scenario it runs has a result.
                if it.verify.is_some() && !self.verify_complete(item) {
                    return Err(Reject::MissingField);
                }
                // A select review ends with its pick, a contender with the
                // branch it pushed, which is what the review reads.
                if it
                    .review
                    .as_ref()
                    .is_some_and(|s| s.pass == ReviewPass::Select)
                    && !self.selection_given(item)
                {
                    return Err(Reject::MissingField);
                }
                if it.contender.is_some() && it.branch.is_none() {
                    return Err(Reject::MissingField);
                }
                // Check the attempt before changing anything, so a refusal leaves no trace.
                let idx = it
                    .paths
                    .iter()
                    .position(|p| p.attempt == *attempt)
                    .ok_or(Reject::WrongAttempt)?;
                if it.paths[idx].closed {
                    return Err(Reject::Closed);
                }
                let root = it.root.clone();
                let it = self.item_mut(item)?;
                it.paths[idx].done = true;
                it.hold = None;
                it.runs = runs
                    .iter()
                    .map(|r| WaitRun {
                        url: r.url.clone(),
                        wants: r.wants.clone(),
                        conclusion: None,
                        head: String::new(),
                        fix: None,
                    })
                    .collect();
                // A fix waits for its merge; other work is finished when its attempt is.
                // A fix a review asked for lands in the request it came from. A
                // retro with a proposal waits for a person to decide it.
                let deciding = it
                    .retro
                    .as_ref()
                    .and_then(|n| n.proposal.as_ref())
                    .is_some_and(|p| p.decided.is_none());
                // A contender's branch is read, not merged: it is finished here.
                if (it.work != WorkKind::Fix || it.finding.is_some() || it.contender.is_some())
                    && !deciding
                    && !plan
                    && runs.is_empty()
                {
                    it.closed = Some(Closure::Completed);
                }
                self.track(item);
                self.charge(item, &root, rec);
                for c in moot {
                    self.close(&c, Closure::Cancelled);
                }
            }
            WorkRecord::Released {
                item,
                attempt,
                reason,
                why,
                ..
            } => {
                let waits = why.is_some_and(ReleaseWhy::waits);
                if waits && self.late_writer(item, *attempt, rec)? {
                    self.park_wait(item, *attempt, rec, false)?;
                    let it = self.item_mut(item)?;
                    it.flagged = true;
                    return Ok(());
                }
                let it = self.acting_on(item, *attempt, rec)?;
                let Some(hold) = it.hold.clone() else {
                    return Err(Reject::NotHeld);
                };
                let root = it.root.clone();
                if waits {
                    self.park_wait(item, *attempt, rec, true)?;
                    // Not handed straight out again: a person moves it back to Ready.
                    self.item_mut(item)?.flagged = true;
                    return Ok(());
                }
                let lapse = self.format() >= FORMAT_V14
                    && rec.actor == Actor::Tracker
                    && reason.as_deref() == Some("lapsed");
                // The worker did not fail: its supervisor went away under it.
                let refund = self.format() >= FORMAT_V21
                    && rec.actor == Actor::Tracker
                    && reason.as_deref() == Some(SUPERVISOR_GONE)
                    && self
                        .workers
                        .get(&hold.by)
                        .is_some_and(|w| w.stopped_ms.is_some());
                // The tracker ended the claim because the root's cost budget is
                // spent: the worker did not fail, and a person raises the budget.
                let over_budget = self.format() >= FORMAT_V41
                    && rec.actor == Actor::Tracker
                    && reason.as_deref() == Some(OVER_BUDGET);
                let it = self.item_mut(item)?;
                it.hold = None;
                if lapse {
                    it.lapsed = Some(hold);
                }
                if (refund || over_budget)
                    && let Some(p) = it.paths.iter_mut().find(|p| p.attempt == *attempt)
                {
                    p.tries = p.tries.saturating_sub(1);
                }
                self.charge(item, &root, rec);
                if over_budget && self.cost_spent(&root) {
                    self.item_mut(&root)?.over_budget = true;
                }
            }
            WorkRecord::GaveUp { item, attempt, .. } => {
                let it = self.acting_on(item, *attempt, rec)?;
                if it.hold.is_none() {
                    return Err(Reject::NotHeld);
                }
                let root = it.root.clone();
                let it = self.item_mut(item)?;
                it.hold = None;
                self.charge(item, &root, rec);
            }
            WorkRecord::Question {
                item,
                attempt,
                options,
                default,
                ..
            } => {
                let late = self.late_writer(item, *attempt, rec)?;
                if !late {
                    self.agent_holder(item, *attempt, rec)?;
                }
                Self::check_options(options, default.as_deref())?;
                if self.path_mut(item, *attempt)?.questions >= MAX_QUESTIONS {
                    return Err(Reject::LimitReached);
                }
                self.draw_ask(item)?;
                self.path_mut(item, *attempt)?.questions += 1;
                if self.format() >= FORMAT_V14 {
                    // The item waits in Needs you, so the agent is free for other work.
                    self.park_wait(item, *attempt, rec, !late)?;
                } else {
                    let root = self.item(item)?.root.clone();
                    self.charge(item, &root, rec);
                }
                let it = self.item_mut(item)?;
                it.open_question = Some(offset);
                it.ask = Some(Ask {
                    options: options.clone(),
                    default: default.clone(),
                    attempt: *attempt,
                    unclear: None,
                });
            }
            WorkRecord::Answer {
                item,
                question,
                evidence,
                chosen,
                then,
                ..
            } => {
                Self::check_evidence(offset, evidence)?;
                let scope = self.may_answer(item, rec)?;
                if self.item(item)?.open_question != Some(*question) {
                    return Err(Reject::NotOpenQuestion);
                }
                if let Some(c) = chosen {
                    let offered = self
                        .item(item)?
                        .ask
                        .as_ref()
                        .is_some_and(|a| a.options.contains(c));
                    if !offered {
                        return Err(Reject::BadOption);
                    }
                }
                self.check_then(item, then.as_ref(), rec)?;
                if let Some((worker, attempt)) = scope {
                    let p = self.path_mut(&worker, attempt)?;
                    if p.answers >= MAX_ANSWERS {
                        return Err(Reject::LimitReached);
                    }
                    p.answers += 1;
                }
                let v14 = self.format() >= FORMAT_V14;
                let it = self.item_mut(item)?;
                it.open_question = None;
                let ask = it.ask.take();
                // The asker let go when it asked, so the next claim reads the
                // answer from the item itself.
                if v14 && ask.as_ref().is_some_and(|a| a.unclear.is_none()) {
                    for (name, at) in [("question", *question), ("answer", offset)] {
                        if let Ok(entry) = Key::new(name) {
                            // Who wrote the entry decides who may rewrite it.
                            if rec.actor == Actor::Agent && name == "answer" {
                                it.context_agents.insert(entry.clone(), rec.by.clone());
                            } else {
                                it.context_agents.remove(&entry);
                            }
                            it.context.insert(entry, at);
                        }
                    }
                }
                self.follow_answer(offset, item, *question, ask, then.as_ref());
            }
            WorkRecord::Decision {
                item,
                attempt,
                so_far,
                question,
                chosen,
                why,
                commit,
                evidence,
                revert_check,
                assumed,
                ..
            } => {
                self.agent_holder(item, *attempt, rec)?;
                if so_far.is_empty() || commit.is_empty() {
                    return Err(Reject::MissingField);
                }
                Self::check_evidence(offset, evidence)?;
                if let Some(c) = revert_check {
                    if c.test.is_empty() {
                        return Err(Reject::MissingField);
                    }
                    if c.test.len() > MAX_REVERT_TEST {
                        return Err(Reject::TooLong);
                    }
                }
                let p = self.path_mut(item, *attempt)?;
                if p.decisions.len() >= MAX_DECISIONS {
                    return Err(Reject::LimitReached);
                }
                p.decisions.push(offset);
                if let Some(c) = revert_check {
                    if c.proves() {
                        p.proven.push(offset);
                    }
                    p.revert_tests.push(RevertClaim {
                        at: offset,
                        test: c.test.clone(),
                        proven: c.proves(),
                    });
                }
                if *assumed {
                    self.note_assumption(offset, item, *attempt, question, chosen, why)?;
                }
            }
            WorkRecord::Finding {
                item,
                attempt,
                severity: _,
                file,
                line,
                title,
                scenario,
                verdict,
            } => self.finding(
                offset, rec, item, *attempt, file, *line, title, scenario, *verdict,
            )?,
            WorkRecord::ReviewVerdict {
                item,
                attempt,
                verdict,
                why,
                head,
            } => {
                self.agent_holder(item, *attempt, rec)?;
                let (spec, root) = self.final_review(item)?;
                if why.is_empty() {
                    return Err(Reject::MissingField);
                }
                if why.len() > MAX_VERDICT_WHY {
                    return Err(Reject::TooLong);
                }
                self.check_review_current(&root, &spec)?;
                if *verdict == MergeVerdict::Merge && self.open_fixes(&root) {
                    return Err(Reject::OpenChildren);
                }
                if head
                    .as_ref()
                    .is_some_and(|h| h.is_empty() || h.len() > MAX_HEAD)
                {
                    return Err(Reject::MissingField);
                }
                // A reviewer that read an older head than CI has settled on
                // speaks for code that is no longer the request's.
                let seen = self.current_evidence(&root).map(|e| e.head.clone());
                if let (Some(read), Some(seen)) = (head, &seen)
                    && read != seen
                {
                    return Err(Reject::StaleHead);
                }
                self.item_mut(&root)?.review_verdict = Some(VerdictNote {
                    verdict: *verdict,
                    review: item.clone(),
                    pr: spec.pr,
                    at: offset,
                    head: head.clone().or(seen),
                });
            }
            WorkRecord::Step { item, attempt, .. } => {
                self.agent_holder(item, *attempt, rec)?;
                let p = self.path_mut(item, *attempt)?;
                if p.steps.len() >= MAX_STEPS {
                    return Err(Reject::LimitReached);
                }
                p.steps.push(offset);
            }
            WorkRecord::Edit {
                item,
                attempt,
                decision,
                ..
            } => {
                self.agent_holder(item, *attempt, rec)?;
                let p = self.path_mut(item, *attempt)?;
                if !p.decisions.contains(decision) {
                    return Err(Reject::UnknownDecision);
                }
                if p.edits.len() >= MAX_EDITS {
                    return Err(Reject::LimitReached);
                }
                p.edits.push(offset);
            }
            WorkRecord::HumanInput {
                item,
                attempt,
                input,
                file,
                ..
            } => {
                if rec.actor == Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                // A file names what a review comment is about, as plain as a changed path.
                if let Some(f) = file {
                    if f.len() > crate::work::MAX_REVIEW_COMMENT_PATH {
                        return Err(Reject::TooLong);
                    }
                    if *input != crate::work::HumanKind::ReviewComment
                        || lanes::file_path(f).as_deref() != Some(f.as_str())
                    {
                        return Err(Reject::BadPath);
                    }
                }
                match attempt {
                    Some(a) => self.path_mut(item, *a)?.human_inputs.push(offset),
                    None => self.item_mut(item)?.human_inputs.push(offset),
                }
            }
            WorkRecord::ForkedFrom {
                item,
                from_attempt,
                at,
                note,
            } => {
                if rec.actor == Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                let it = self.item(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // A finished attempt can be redone while its item is unmerged; a running one cannot.
                if it.hold.is_some() || it.pending_fork.is_some() {
                    return Err(Reject::NotReady);
                }
                let p = it
                    .paths
                    .iter()
                    .find(|p| p.attempt == *from_attempt)
                    .ok_or(Reject::WrongAttempt)?;
                if !p.decisions.contains(at) {
                    return Err(Reject::UnknownDecision);
                }
                if let Some(n) = note {
                    let known = it.human_inputs.contains(n)
                        || it.paths.iter().any(|p| p.human_inputs.contains(n));
                    if !known {
                        return Err(Reject::UnknownInput);
                    }
                }
                if it.paths.iter().filter(|p| !p.closed).count() >= OPEN_ATTEMPTS {
                    return Err(Reject::TooManyOpen);
                }
                if self.redos_left(item) == 0 {
                    return Err(Reject::NoRedosLeft);
                }
                let it = self.item_mut(item)?;
                it.redos += 1;
                it.runs.clear();
                it.pending_fork = Some(Fork {
                    from_attempt: *from_attempt,
                    at: *at,
                    note: *note,
                });
            }
            WorkRecord::Closed { item, why } => {
                if rec.actor == Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                self.item(item)?;
                if self.features.contains_key(item) {
                    return Err(Reject::FeatureItem);
                }
                // Upstream sync closes as merged only the request the item reports, once merged.
                if *why == CloseWhy::Merged && rec.actor == Actor::Tracker {
                    let it = self.item(item)?;
                    let imported = self.upstream.values().any(|i| i == item);
                    let merged = it.pr_status.as_ref().is_some_and(|s| {
                        s.phase == PrPhase::Merged && it.pr.as_deref() == Some(s.pr.as_str())
                    });
                    if !imported || !merged {
                        return Err(Reject::NotMerged);
                    }
                }
                let how = match why {
                    CloseWhy::Merged => Closure::Merged,
                    CloseWhy::Completed => Closure::Completed,
                    CloseWhy::Dismissed => Closure::Dismissed,
                    CloseWhy::Upstream => Closure::Upstream,
                };
                let first = self.item(item)?.closed.is_none();
                self.close(item, how);
                if first && rec.actor == Actor::Tracker {
                    self.item_mut(item)?.closed_by_sync = true;
                }
            }
            WorkRecord::Rejected { item } => {
                if rec.actor == Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                if self.item(item)?.accepted {
                    return Err(Reject::NotAProposal);
                }
                self.close(item, Closure::Rejected);
            }
            WorkRecord::Updated { item, title } => {
                let it = self.upstream_sync(item, rec)?;
                if let Some(t) = title {
                    it.title.clone_from(t);
                }
                it.changed_upstream = true;
            }
            WorkRecord::LeftScope { item } => {
                let it = self.upstream_sync(item, rec)?;
                it.left_scope = true;
                it.left_scope_by_sync = rec.actor == Actor::Tracker;
            }
            WorkRecord::ReturnedToScope { item } => {
                let it = self.upstream_sync(item, rec)?;
                it.left_scope = false;
                it.left_scope_by_sync = false;
            }
            WorkRecord::Flagged { item, flagged } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let it = self.item_mut(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // Refused rather than kept as a no-op, so "move it out" on an item
                // that waits for another reason says it did nothing. An item nobody
                // accepted waits for a person in Triage already.
                if it.flagged == *flagged || (*flagged && !it.accepted) {
                    return Err(Reject::NoChange);
                }
                it.flagged = *flagged;
            }
            WorkRecord::Retried { item } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let it = self.item_mut(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // Only the item that stopped for want of tries: anything else
                // is not waiting on a retry.
                let stopped = it.hold.is_none() && it.pending_fork.is_none();
                let path = it.paths.iter_mut().rev().find(|p| !p.closed);
                match path {
                    Some(p) if stopped && !p.done && p.tries >= ATTEMPTS_ALLOWED => p.tries = 0,
                    _ => return Err(Reject::NoChange),
                }
            }
            WorkRecord::Snoozed { item, until_ms } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                if self.item(item)?.closed.is_some() {
                    return Err(Reject::Closed);
                }
                if *until_ms <= rec.at_ms || *until_ms - rec.at_ms > MAX_SNOOZE_MS {
                    return Err(Reject::BadTime);
                }
                // An item that waits on nobody is not in My queue to hide.
                if self.waiting_kind(item).is_none() {
                    return Err(Reject::NoChange);
                }
                let kind = self.waiting_kind(item);
                self.item_mut(item)?.snoozed = Some(Snooze {
                    at_ms: rec.at_ms,
                    until_ms: *until_ms,
                    kind,
                });
            }
            WorkRecord::BlockSet {
                item,
                until_ms,
                resource,
                reason,
            } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                if self.item(item)?.closed.is_some() {
                    return Err(Reject::Closed);
                }
                let plain = |r: &String| {
                    !r.is_empty()
                        && r.len() <= MAX_BLOCK_RESOURCE
                        && r.chars()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                };
                let bad_time =
                    until_ms.is_some_and(|u| u <= rec.at_ms || u - rec.at_ms > MAX_BLOCK_MS);
                if (until_ms.is_none() && resource.is_none())
                    || bad_time
                    || reason.trim().is_empty()
                    || reason.len() > MAX_BLOCK_REASON
                    || resource.as_ref().is_some_and(|r| !plain(r))
                {
                    return Err(Reject::BadBlock);
                }
                // A block that still holds and says the same is no change; one that
                // ended is set again.
                let block = Block {
                    at_ms: rec.at_ms,
                    by: rec.by.clone(),
                    until_ms: *until_ms,
                    resource: resource.clone(),
                    reason: reason.clone(),
                };
                let it = self.item_mut(item)?;
                if it.block.as_ref().is_some_and(|b| {
                    b.holds_at(rec.at_ms)
                        && b.until_ms == block.until_ms
                        && b.resource == block.resource
                        && b.reason == block.reason
                }) {
                    return Err(Reject::NoChange);
                }
                it.block = Some(block);
            }
            WorkRecord::BlockCleared { item } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let it = self.item_mut(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // Lifting a block that already ended is refused too: it did nothing.
                if !it.block.as_ref().is_some_and(|b| b.holds_at(rec.at_ms)) {
                    return Err(Reject::NoChange);
                }
                it.block = None;
            }
            WorkRecord::ResourceLifted { resource } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                if resource.is_empty() || resource.len() > MAX_BLOCK_RESOURCE {
                    return Err(Reject::BadBlock);
                }
                // Only a block still holding is lifted; a closed item keeps its record as it was.
                let mut lifted = 0;
                for it in self.items.values_mut() {
                    let matches = it.closed.is_none()
                        && it.block.as_ref().is_some_and(|b| {
                            b.holds_at(rec.at_ms) && b.resource.as_deref() == Some(resource)
                        });
                    if matches {
                        it.block = None;
                        lifted += 1;
                    }
                }
                if lifted == 0 {
                    return Err(Reject::NoChange);
                }
            }
            WorkRecord::Parked { item, parked } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let it = self.item(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // A park covers only the wait it was set on, so one that has
                // ended no longer blocks a park on the next wait.
                let still_parked = it
                    .parked_at_ms
                    .is_some_and(|at| self.hide_covers(item, at, it.parked_kind));
                let refused = if *parked {
                    still_parked || self.waiting_kind(item).is_none()
                } else {
                    it.parked_at_ms.is_none()
                };
                if refused {
                    return Err(Reject::NoChange);
                }
                let kind = self.waiting_kind(item);
                let it = self.item_mut(item)?;
                it.parked_at_ms = parked.then_some(rec.at_ms);
                it.parked_kind = if *parked { kind } else { None };
            }
            WorkRecord::Unblocked { item, to } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                if self.item(item)?.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // The same edge `unlinked` drops, but only one that still holds the item.
                if !self.is_linked(item, to) || !self.waits_on(item, to) {
                    return Err(Reject::NoChange);
                }
                self.drop_edge(&(item.clone(), to.clone()));
                self.release_edges.remove(&(item.clone(), to.clone()));
            }
            WorkRecord::ReviewRequested { item, reviewer } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                if reviewer.len() > MAX_REVIEWER {
                    return Err(Reject::TooLong);
                }
                if reviewer.trim().is_empty() || reviewer.chars().any(char::is_control) {
                    return Err(Reject::MissingField);
                }
                let it = self.item_mut(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // Only a request upstream shows open, and not one it shows approved.
                let pr = match (&it.pr, &it.pr_status) {
                    (Some(p), Some(s))
                        if *p == s.pr
                            && s.phase == PrPhase::Open
                            && s.review != PrReview::Approved =>
                    {
                        p.clone()
                    }
                    _ => return Err(Reject::NoChange),
                };
                let same = it
                    .review_ask
                    .as_ref()
                    .is_some_and(|a| a.pr == pr && a.reviewer == *reviewer);
                if same {
                    return Err(Reject::NoChange);
                }
                let review = it
                    .pr_status
                    .as_ref()
                    .map_or(PrReview::Unreviewed, |s| s.review);
                it.review_ask = Some(ReviewAsk {
                    reviewer: reviewer.clone(),
                    pr,
                    review,
                    at_ms: rec.at_ms,
                });
                // A new round of review: the earlier send-back has been taken up.
                it.changes_ask = None;
            }
            WorkRecord::ChangesRequested { item } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                // Older logs kept only the open ask, and fold as they did.
                let counted = self.format() >= FORMAT_V55;
                let it = self.item_mut(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                let pr = match (&it.pr, &it.pr_status) {
                    (Some(p), Some(s))
                        if *p == s.pr
                            && s.phase == PrPhase::Open
                            && s.review != PrReview::Approved =>
                    {
                        p.clone()
                    }
                    _ => return Err(Reject::NoChange),
                };
                if it.changes_ask.as_ref().is_some_and(|a| a.pr == pr) {
                    return Err(Reject::NoChange);
                }
                it.changes_ask = Some(ChangesAsk {
                    pr,
                    at_ms: rec.at_ms,
                });
                // The ask was answered.
                it.review_ask = None;
                if counted {
                    it.changes_asked = it.changes_asked.saturating_add(1);
                }
            }
            WorkRecord::MergeMarked { item } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let it = self.item(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // Upstream may not have said yet, or may already say merged. A
                // request it shows open or closed unmerged was not merged.
                let seen = it
                    .pr_status
                    .as_ref()
                    .filter(|s| it.pr.as_deref() == Some(s.pr.as_str()))
                    .map(|s| s.phase);
                if it.pr.is_none() || matches!(seen, Some(PrPhase::Open | PrPhase::Closed)) {
                    return Err(Reject::NoChange);
                }
                let pr = it.pr.clone();
                self.close(item, Closure::Merged);
                self.item_mut(item)?.merge_marked = Some(MergeMark {
                    by: rec.by.clone(),
                    offset,
                });
                if let Some(pr) = pr {
                    self.note_merge(offset, item, &pr);
                }
            }
            WorkRecord::SummaryRated {
                item,
                attempt,
                accurate,
            } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                // A closed item's summary can still be marked: this judges what
                // the agent wrote, not the item.
                let p = self.path_mut(item, *attempt)?;
                if !p.done {
                    return Err(Reject::NotReady);
                }
                if p.summary_accurate == Some(*accurate) {
                    return Err(Reject::NoChange);
                }
                p.summary_accurate = Some(*accurate);
                self.mark_times.set(item, *attempt, rec.at_ms);
            }
            WorkRecord::Taken { item } => {
                let to = Some(Assignee::Person(rec.by.clone()));
                self.assign(item, to, rec)?;
            }
            WorkRecord::Reassigned { item, to } => {
                // Below 13 a reader may not route claims to an agent.
                if let Some(Assignee::Agent(a)) = to {
                    if self.format() < FORMAT_V13 {
                        return Err(Reject::BadAssignee);
                    }
                    // It could never claim its own tree's review, and nobody else may.
                    let it = self.item(item)?;
                    if it.work == WorkKind::Review && self.worked_on(&it.root, a) {
                        return Err(Reject::SelfReview);
                    }
                }
                // The tracker only lets go of an agent that stayed away.
                let away = rec.actor == Actor::Tracker
                    && to.is_none()
                    && self.items.get(item).is_some_and(|i| i.closed.is_none())
                    && matches!(
                        self.items.get(item).and_then(|i| i.assignee.as_ref()),
                        Some(Assignee::Agent(_))
                    );
                if away {
                    self.item_mut(item)?.assignee = None;
                } else {
                    self.assign(item, to.clone(), rec)?;
                }
            }
            WorkRecord::Steered { item, attempt, .. } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let it = self.item(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                // It names the attempt an agent holds, so it reaches that agent.
                match &it.hold {
                    None => return Err(Reject::NotHeld),
                    Some(h) if h.attempt != *attempt => return Err(Reject::WrongAttempt),
                    Some(_) => {}
                }
                self.path_mut(item, *attempt)?.human_inputs.push(offset);
            }
            WorkRecord::Reopened { item } => {
                if rec.actor == Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                if self.features.contains_key(item) {
                    return Err(Reject::FeatureItem);
                }
                let it = self.item_mut(item)?;
                if it.parent.is_some() {
                    return Err(Reject::NotARoot);
                }
                if it.closed.is_none() {
                    return Err(Reject::NotClosed);
                }
                it.closed = None;
                it.closed_by_sync = false;
                it.reopened_by = Some(rec.actor);
                it.runs.clear();
                // A new merge needs a new release.
                it.release = None;
                // Back to Triage: a person accepts it again.
                it.accepted = false;
                it.triage_skipped = None;
                it.admitted_by = None;
                // The old triage answer says nothing about the reopened item.
                it.policy_held = true;
                it.accepted_by_person = false;
                self.track(item);
                let it = self.item_mut(item)?;
                it.left_scope = false;
                it.left_scope_by_sync = false;
                it.flagged = false;
                it.snoozed = None;
                it.parked_at_ms = None;
                it.parked_kind = None;
                it.block = None;
                it.review_ask = None;
                it.changes_ask = None;
                it.merge_marked = None;
                it.changed_upstream = true;
                it.proposal = None;
            }
            WorkRecord::AttemptClosed { item, attempt } => {
                if rec.actor == Actor::Agent {
                    return Err(Reject::ActorNotAllowed);
                }
                let it = self.item_mut(item)?;
                let held = it.hold.as_ref().is_some_and(|h| h.attempt == *attempt);
                if held {
                    it.hold = None;
                }
                self.path_mut(item, *attempt)?.closed = true;
            }
            WorkRecord::PriceSet {
                model,
                unit,
                price_micros,
                effective_from_ms,
                as_of,
            } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let from = effective_from_ms.unwrap_or(rec.at_ms);
                // A price never reaches back over usage already logged.
                if !model_name_ok(model)
                    || from < rec.at_ms
                    || as_of.as_deref().is_some_and(|d| !day_ok(d))
                {
                    return Err(Reject::BadPrice);
                }
                match as_of {
                    Some(day) => {
                        self.price_as_of
                            .entry(model.clone())
                            .or_default()
                            .entry(*unit)
                            .or_default()
                            .insert(from, day.clone());
                    }
                    // A later price at the same start replaces the note too.
                    None => {
                        if let Some(notes) = self
                            .price_as_of
                            .get_mut(model)
                            .and_then(|u| u.get_mut(unit))
                        {
                            notes.remove(&from);
                        }
                    }
                }
                let list = self
                    .prices
                    .entry(model.clone())
                    .or_default()
                    .entry(*unit)
                    .or_default();
                let at = list.partition_point(|(f, _)| *f <= from);
                list.insert(at, (from, *price_micros));
                // Only a price in effect now prices usage that waited for one.
                if from == rec.at_ms {
                    self.reprice(model, *unit, *price_micros);
                }
            }
            WorkRecord::BudgetSet {
                root,
                items_left,
                max_depth,
                cost_left_micros,
                redos_per_item,
                asks,
            } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                // A feature's budget moves only by `feature_budget_raised`, so
                // the ceiling and the raise-only rule bind every writer.
                if self.features.contains_key(root) {
                    return Err(Reject::FeatureItem);
                }
                let b = self.budgets.get_mut(root).ok_or(Reject::UnknownItem)?;
                *b = Budget {
                    items_left: *items_left,
                    max_depth: *max_depth,
                    cost_left_micros: *cost_left_micros,
                    redos_per_item: *redos_per_item,
                    asks_left: asks.or(b.asks_left),
                };
                self.item_mut(root)?.over_budget = false;
            }
            WorkRecord::RulesSet {
                target,
                root,
                text,
                checks,
                vocabulary,
                ci,
            } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                if vocabulary.as_ref().is_some_and(|v| !v.fits()) {
                    return Err(Reject::BadClass);
                }
                // Each mapping names one of the record's own checks and a CI
                // check name, so the two always travel together.
                if let Some(map) = ci {
                    let own = checks.as_deref().unwrap_or_default();
                    if map.len() > MAX_RULE_CHECKS {
                        return Err(Reject::LimitReached);
                    }
                    if map.iter().any(|(command, name)| {
                        !own.contains(command) || name.is_empty() || name.len() > MAX_CHECK_NAME
                    }) {
                        return Err(Reject::BadCheck);
                    }
                }
                if (text.is_none() && checks.is_none() && vocabulary.is_none())
                    || target.source.is_empty()
                    || target.repo.is_empty()
                {
                    return Err(Reject::MissingField);
                }
                if text.as_ref().is_some_and(|t| t.len() > MAX_RULES_TEXT) {
                    return Err(Reject::LimitReached);
                }
                if let Some(c) = checks
                    && (c.len() > MAX_RULE_CHECKS
                        || c.iter().any(|x| x.is_empty() || x.len() > MAX_CHECK_BYTES))
                {
                    return Err(Reject::LimitReached);
                }
                if let Some(r) = root {
                    let it = self.item(r)?;
                    if it.parent.is_some() {
                        return Err(Reject::NotARoot);
                    }
                    if it.target.as_ref().is_some_and(|t| t != target) {
                        return Err(Reject::MissingField);
                    }
                }
                let mut set = RulesSet {
                    target: target.clone(),
                    root: root.clone(),
                    text: text.clone(),
                    checks: checks.clone(),
                    vocabulary: vocabulary.clone().filter(|v| !v.is_empty()),
                    ci: ci.clone().filter(|m| !m.is_empty()),
                    version: offset,
                };
                let (scope_root, scope_target) = (set.root.clone(), set.target.clone());
                let same = move |r: &RulesSet| {
                    r.root == scope_root && (scope_root.is_some() || r.target == scope_target)
                };
                // A record that sets only the vocabulary keeps the scope's text and
                // checks, and one without a vocabulary keeps the standing one; an
                // empty vocabulary clears it.
                if let Some(old) = self.rules.iter().find(|r| same(r)) {
                    if set.text.is_none() && set.checks.is_none() && vocabulary.is_some() {
                        set.text.clone_from(&old.text);
                        set.checks.clone_from(&old.checks);
                        set.ci.clone_from(&old.ci);
                    }
                    if vocabulary.is_none() {
                        set.vocabulary.clone_from(&old.vocabulary);
                    }
                }
                // Empty text and no checks clears the scope and frees its slot.
                let clears = set.text.as_deref() == Some("")
                    && set.checks.as_ref().is_none_or(Vec::is_empty)
                    && set.vocabulary.is_none();
                match self.rules.iter().position(same) {
                    Some(i) if clears => {
                        self.rules.remove(i);
                    }
                    Some(i) => self.rules[i] = set,
                    None if clears => {}
                    None if self.rules.len() >= MAX_RULE_SCOPES => {
                        return Err(Reject::LimitReached);
                    }
                    None => self.rules.push(set),
                }
            }
            WorkRecord::TierChanged { item, tier } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                if *tier >= TIERS {
                    return Err(Reject::BadTier);
                }
                let it = self.item_mut(item)?;
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                it.tier = Some(*tier);
            }
            WorkRecord::Edited {
                labels,
                milestone,
                item_type,
                area,
                size,
                needs,
                item,
                title,
                tier,
                depends_on,
                split,
                proposal,
            } if labels.is_some()
                || milestone.is_some()
                || item_type.is_some()
                || area.is_some()
                || size.is_some()
                || needs.is_some() =>
            {
                let own = title.is_some()
                    || tier.is_some()
                    || depends_on.is_some()
                    || split.is_some()
                    || proposal.is_some();
                self.edit_facts(
                    rec,
                    item,
                    (own, labels, milestone),
                    [item_type, area, size],
                    needs,
                )?
            }
            WorkRecord::Edited {
                item,
                title,
                tier,
                depends_on,
                split,
                proposal,
                ..
            } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                if tier.is_some_and(|t| t >= TIERS) {
                    return Err(Reject::BadTier);
                }
                let it = self.item_mut(item)?;
                // Once accepted the item is in the queue; its tier changes with `tier_changed`.
                if it.accepted {
                    return Err(Reject::NotAProposal);
                }
                if it.closed.is_some() {
                    return Err(Reject::Closed);
                }
                if depends_on.is_some() || split.is_some() {
                    // The edit must name the answer it read, so it cannot land on a newer one.
                    if proposal.is_none() || it.proposal.as_ref().map(|p| p.at) != *proposal {
                        return Err(Reject::StaleProposal);
                    }
                    if let Some(deps) = depends_on {
                        let distinct: BTreeSet<_> = deps.iter().collect();
                        if distinct.len() != deps.len()
                            || deps.iter().any(|d| d == item || it.children.contains(d))
                        {
                            return Err(Reject::BadDependency);
                        }
                        if deps.iter().any(|d| !self.items.contains_key(d)) {
                            return Err(Reject::BadDependency);
                        }
                    }
                }
                let it = self.item_mut(item)?;
                if let Some(t) = title {
                    it.title = t.clone();
                }
                if tier.is_some() {
                    it.tier = *tier;
                }
                if let Some(p) = it.proposal.as_mut().filter(|_| proposal.is_some()) {
                    if let Some(deps) = depends_on {
                        p.depends_on.clone_from(deps);
                    }
                    if let Some(titles) = split {
                        p.split.clone_from(titles);
                    }
                    p.edited = true;
                }
            }
            WorkRecord::Refused { item, reason, .. } => {
                if rec.actor != Actor::Tracker {
                    return Err(Reject::ActorNotAllowed);
                }
                if let (Some(id), RefusalReason::Limit) = (item, reason) {
                    // Logged once per attempt, so a looping agent cannot fill the stream with refusals.
                    if let Some(attempt) = self
                        .items
                        .get(id)
                        .and_then(|i| i.hold.as_ref())
                        .map(|h| h.attempt)
                        && let Ok(p) = self.path_mut(id, attempt)
                    {
                        p.capped = true;
                    }
                }
                if let (Some(id), RefusalReason::Budget) = (item, reason)
                    && let Some(root) = self.items.get(id).map(|i| i.root.clone())
                {
                    self.item_mut(&root)?.over_budget = true;
                }
            }
            WorkRecord::PrStatus { item, status } => {
                // Read before the merge lands, while the request is still
                // open: what a lane-based merge would have done with it.
                let shadow = (status.phase == PrPhase::Merged && self.format() >= FORMAT_V38)
                    .then(|| self.lane(item))
                    .flatten();
                // A person recorded the merge and upstream says otherwise: the
                // item comes back for a person to look at.
                if rec.actor != Actor::Agent
                    && status.phase != PrPhase::Merged
                    && status.fits()
                    && status.consistent()
                    && let Some(it) = self.items.get_mut(item)
                    && it.parent.is_none()
                    && matches!(it.closed, Some(Closure::Merged))
                    && it.merge_marked.is_some()
                    && it.pr.as_deref() == Some(status.pr.as_str())
                {
                    it.closed = None;
                    it.release = None;
                    self.track(item);
                }
                let it = self.upstream_sync(item, rec)?;
                if it.pr.as_deref() != Some(status.pr.as_str()) {
                    return Err(Reject::WrongPr);
                }
                if !status.fits() {
                    return Err(Reject::TooLong);
                }
                if !status.consistent() {
                    return Err(Reject::MissingField);
                }
                let red = |s: &PrSnapshot| s.phase == PrPhase::Open && s.checks == PrChecks::Red;
                if !red(status) {
                    it.red_since = None;
                } else if !it.pr_status.as_ref().is_some_and(red) {
                    it.red_since = Some(offset);
                }
                // A person's ask lasts while upstream shows the same request open
                // and has not answered it.
                let open = status.phase == PrPhase::Open;
                if it.review_ask.as_ref().is_some_and(|a| {
                    !open
                        || a.pr != status.pr
                        || status.review == PrReview::Approved
                        || (status.review == PrReview::ChangesRequested
                            && a.review != PrReview::ChangesRequested)
                }) {
                    it.review_ask = None;
                }
                if status.phase == PrPhase::Merged {
                    it.merge_marked = None;
                }
                if it.changes_ask.as_ref().is_some_and(|a| {
                    !open || a.pr != status.pr || status.review == PrReview::Approved
                }) {
                    it.changes_ask = None;
                }
                let merged_now = status.phase == PrPhase::Merged
                    && !it
                        .pr_status
                        .as_ref()
                        .is_some_and(|s| s.pr == status.pr && s.phase == PrPhase::Merged);
                it.pr_status = Some(status.clone());
                self.end_fix_checks(item, status);
                self.end_branch_updates(item, status);
                if rec.actor == Actor::Tracker {
                    self.branch_conflict(offset, item, status);
                }
                if merged_now {
                    self.note_merge(offset, item, &status.pr);
                    self.architecture_merged(item);
                    if let (Some(view), Some(it)) = (shadow, self.items.get_mut(item)) {
                        it.lane_at_merge = Some(LaneOutcome::of(view, offset, rec.at_ms));
                    }
                }
            }
            WorkRecord::RunEnded {
                item,
                url,
                conclusion,
                head,
                failed,
                fix,
            } => {
                self.run_ended(offset, rec, item, [url, conclusion, head, failed], *fix)?;
            }
            WorkRecord::CheckFailed {
                item,
                pr,
                check,
                url,
                head,
                log,
                fix,
                semantic_conflict,
                jobs,
            } => self.check_failed(
                offset,
                rec,
                item,
                [pr, check, url, head, log],
                [*fix, *semantic_conflict],
                jobs,
            )?,
            WorkRecord::FixAsked { item, note } => {
                self.fix_asked(offset, rec, item, note.is_some())?;
            }
            WorkRecord::MainFixAsked { target, note } => {
                self.main_fix_asked(offset, rec, target, note.is_some())?;
            }
            WorkRecord::CheckEvidence {
                item,
                pr,
                head,
                checks,
            } => self.ci_evidence(offset, rec, item, pr, head, checks)?,
            WorkRecord::ScenariosSet { item, scenarios } => {
                self.scenarios_set(offset, rec, item, scenarios)?;
            }
            WorkRecord::ScenarioResult {
                item,
                attempt,
                head,
                scenario,
                result,
                note,
                url,
            } => self.scenario_result(
                offset, rec, item, *attempt, head, scenario, *result, note, url,
            )?,
            WorkRecord::LanesSet {
                target,
                rules,
                default,
            } => self.lanes_set(offset, rec, target, rules, *default)?,
            WorkRecord::RetroSet {
                target,
                threshold,
                off,
                comments,
            } => self.retro_set(offset, rec, target, (*threshold, *comments), *off)?,
            WorkRecord::ReviewComments { item, pr, comments } => {
                self.review_comments(rec, item, pr, comments)?
            }
            WorkRecord::ArchitectureRequested {
                target,
                reason,
                commit,
            } => self.architecture_requested(offset, rec, target, *reason, commit.as_deref())?,
            WorkRecord::ArchitectureSet {
                target,
                every_days,
                off,
            } => self.architecture_set(rec, target, *every_days, *off)?,
            WorkRecord::ArchitectureChanged {
                target,
                commit,
                from_digest,
                digest,
                delta,
                committed_ms,
                backfill,
            } => self.architecture_changed(
                offset,
                rec,
                target,
                commit,
                (*committed_ms, *backfill),
                from_digest.as_deref(),
                digest.as_deref(),
                delta,
            )?,
            WorkRecord::ArchitectureDrift {
                target,
                commit,
                tree,
                index,
                calls,
                between,
                parts,
                other,
            } => self.architecture_drift(
                offset,
                rec,
                target,
                commit,
                (tree, index),
                crate::architecture::Drift {
                    calls: *calls,
                    between: *between,
                    parts: parts.clone(),
                    other: *other,
                },
            )?,
            WorkRecord::PrArchitecture {
                item,
                pr,
                head,
                base,
                structure,
            } => self.pr_architecture(offset, rec, item, pr, head, base, structure)?,
            WorkRecord::StructureApproved { item, edges, why } => {
                self.structure_approved(rec, item, edges, why)?
            }
            WorkRecord::Incident {
                source,
                id,
                env,
                repos,
                started_ms,
                resolved_ms,
                url,
                title,
            } => self.incident_recorded(
                offset,
                rec,
                incidents::IncidentFields {
                    source: *source,
                    id,
                    env,
                    repos,
                    started_ms: *started_ms,
                    resolved_ms: *resolved_ms,
                    url: url.as_deref(),
                    title: title.as_deref(),
                },
            )?,
            WorkRecord::IncidentAttributed { source, id, roots } => {
                self.incident_attributed(offset, rec, *source, id, roots)?
            }
            WorkRecord::IncidentSettingsSet {
                target,
                window_hours,
            } => self.incident_settings_set(rec, target, *window_hours)?,
            WorkRecord::VerificationSet {
                target,
                revert,
                mutation,
            } => self.verification_set(rec, target, revert.as_ref(), mutation.as_ref())?,
            WorkRecord::AutoMergeSet { target, on } => {
                self.auto_merge_set(offset, rec, target, *on)?
            }
            WorkRecord::AutoMergeStarted { item, pr, head } => {
                self.auto_merge_started(offset, rec, item, pr, head)?
            }
            WorkRecord::LineStopped {
                target,
                reason,
                fix,
            } => self.line_stopped(offset, rec, target, reason, fix.as_ref())?,
            WorkRecord::LineRestarted { target, why } => self.line_restarted(rec, target, why)?,
            WorkRecord::LineSet {
                target,
                on_main_red,
            } => self.line_set(rec, target, *on_main_red)?,
            WorkRecord::ReviewChecksSet { target, checks } => {
                self.review_checks_set(offset, rec, target, checks)?
            }
            WorkRecord::ContendersSet { item, n, tier } => {
                self.contenders_set(offset, rec, item, *n, tier)?
            }
            WorkRecord::Selected {
                item,
                attempt,
                winner,
                why,
            } => self.selected(offset, rec, item, *attempt, winner, why)?,
            WorkRecord::Deployed { item, env, sha } => {
                self.deployed(offset, rec, item, env, sha)?
            }
            WorkRecord::RolledBack { item, env, sha } => {
                self.rolled_back(offset, rec, item, env, sha)?
            }
            WorkRecord::Reverted { item, pr } => self.reverted(offset, rec, item, pr)?,
            WorkRecord::RetroProposed {
                item,
                attempt,
                change,
                why,
                signals,
            } => self.retro_proposed(offset, rec, item, *attempt, change, why, signals)?,
            WorkRecord::RetroAccepted { item } => {
                self.retro_decided(offset, rec, item, true, None)?
            }
            WorkRecord::RetroRejected { item, reason } => {
                self.retro_decided(offset, rec, item, false, Some(reason))?
            }
            WorkRecord::PrChanges {
                item,
                pr,
                head,
                paths,
                truncated,
                labels,
            } => {
                self.pr_changes(offset, rec, item, [pr, head], paths, *truncated, labels)?;
                self.open_check_reviews(offset, item);
            }
            WorkRecord::MainStatus {
                source,
                repo,
                head,
                state,
                check,
                url,
                log,
                jobs,
            } => self.main_status(
                offset,
                rec,
                [source, repo, head],
                *state,
                [check.as_ref(), url.as_ref(), log.as_ref()],
                jobs,
            )?,
            WorkRecord::SourceStalled {
                source,
                repo,
                status,
            } => {
                if rec.actor != Actor::Tracker {
                    return Err(Reject::ActorNotAllowed);
                }
                if source.len() > MAX_PR_REF || repo.len() > MAX_PR_REF {
                    return Err(Reject::TooLong);
                }
                let key = format!("{source}\0{repo}");
                match status {
                    Some(code) => {
                        if !self.source_stalls.contains_key(&key)
                            && self.source_stalls.len() >= MAX_STALLS
                        {
                            return Err(Reject::LimitReached);
                        }
                        self.source_stalls.insert(key, *code);
                    }
                    None => {
                        self.source_stalls.remove(&key);
                    }
                }
            }
            // Handled by the format gate.
            WorkRecord::WorkerStarted {
                worker,
                token_sha256,
                supervisor_token_sha256,
                vendor,
                profile,
                model,
                project,
                environment,
            } => {
                if rec.actor != Actor::Agent || rec.sup.is_some() {
                    return Err(Reject::ActorNotAllowed);
                }
                if project.as_ref().is_some_and(|p| !p.is_project())
                    || environment.as_ref().is_some_and(|e| !e.is_valid())
                {
                    return Err(Reject::BadWorker);
                }
                // `<supervisor>-<suffix>`, split at the first `-`: no other
                // supervisor's worker and no agent can ever have this name.
                let named_for = AgentName::agent_or_worker(worker.as_str())
                    .is_ok_and(|w| w.supervisor() == Some(rec.by.as_str()));
                let hex = |h: &str| {
                    h.len() == 64
                        && h.bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                };
                if !named_for || !hex(token_sha256) || !hex(supervisor_token_sha256) {
                    return Err(Reject::BadWorker);
                }
                if self.workers.contains_key(worker)
                    || self
                        .workers
                        .values()
                        .any(|w| &w.token_sha256 == token_sha256)
                {
                    return Err(Reject::Duplicate);
                }
                if self.live_workers(&rec.by).count() >= MAX_WORKERS_PER_SUPERVISOR {
                    return Err(Reject::BadWorker);
                }
                self.workers.insert(
                    worker.clone(),
                    Worker {
                        supervisor: rec.by.clone(),
                        token_sha256: token_sha256.clone(),
                        supervisor_token_sha256: supervisor_token_sha256.clone(),
                        vendor: vendor.clone(),
                        profile: profile.clone(),
                        model: model.clone(),
                        started_ms: rec.at_ms,
                        stopped_ms: None,
                        finished: false,
                        alive_ms: None,
                        project: project.clone(),
                        environment: environment.clone(),
                    },
                );
            }
            WorkRecord::PoolRequested {
                request,
                supervisor,
                project,
                count,
            } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                if !project.is_project() || *count as usize > MAX_WORKERS_PER_SUPERVISOR {
                    return Err(Reject::BadPool);
                }
                // A request names its ask once: a replay is refused and starts nothing.
                if !self.pool_request_ids.insert(request.clone()) {
                    return Err(Reject::Duplicate);
                }
                self.pools.insert(
                    supervisor.clone(),
                    PoolRequest {
                        request: request.clone(),
                        project: project.clone(),
                        count: *count,
                        by: rec.by.clone(),
                        at_ms: rec.at_ms,
                        ack: None,
                    },
                );
            }
            WorkRecord::PoolAcknowledged {
                request,
                applied,
                reason,
                live,
            } => {
                // The supervisor itself, not one of its workers.
                if rec.actor != Actor::Agent || rec.sup.is_some() {
                    return Err(Reject::ActorNotAllowed);
                }
                if reason.as_ref().is_some_and(|r| r.len() > MAX_POOL_REASON) {
                    return Err(Reject::TooLong);
                }
                // Only its latest request, and only once.
                let Some(p) = self
                    .pools
                    .get_mut(&rec.by)
                    .filter(|p| p.request == *request && p.ack.is_none())
                else {
                    return Err(Reject::BadPool);
                };
                p.ack = Some(PoolAck {
                    applied: *applied,
                    reason: reason.clone(),
                    live: *live,
                    at_ms: rec.at_ms,
                });
            }
            WorkRecord::WorkerAlive { workers } => {
                if rec.actor != Actor::Agent || rec.sup.is_some() {
                    return Err(Reject::ActorNotAllowed);
                }
                // All or none: a name that is not a live worker of this
                // supervisor refuses the whole note.
                let mine = |k: &Key| {
                    self.workers
                        .get(k)
                        .is_some_and(|w| w.supervisor == rec.by && w.stopped_ms.is_none())
                };
                if workers.is_empty()
                    || workers.len() > MAX_WORKERS_PER_SUPERVISOR
                    || !workers.iter().all(mine)
                {
                    return Err(Reject::BadWorker);
                }
                for k in workers {
                    if let Some(w) = self.workers.get_mut(k) {
                        w.alive_ms = Some(rec.at_ms);
                    }
                }
            }
            WorkRecord::WorkerFinished => {
                // Only a worker itself, acting for its live supervisor: the
                // worker check above has already tied `by` to a live worker.
                if rec.actor != Actor::Agent || rec.sup.is_none() {
                    return Err(Reject::ActorNotAllowed);
                }
                let Some(w) = self.workers.get_mut(&rec.by) else {
                    return Err(Reject::BadWorker);
                };
                w.stopped_ms = Some(rec.at_ms);
                w.finished = true;
            }
            WorkRecord::WorkerStopped { worker } => {
                let Some(w) = self.workers.get_mut(worker) else {
                    return Err(Reject::BadWorker);
                };
                // The tracker stops the workers of a supervisor that is gone.
                let may = match rec.actor {
                    Actor::Person | Actor::Tracker => true,
                    Actor::Agent => rec.sup.is_none() && w.supervisor == rec.by,
                };
                if !may {
                    return Err(Reject::ActorNotAllowed);
                }
                if w.stopped_ms.is_some() {
                    return Err(Reject::BadWorker);
                }
                w.stopped_ms = Some(rec.at_ms);
            }
            WorkRecord::FlakeSet {
                flake,
                check,
                pattern,
                issue,
            } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let bad = check.is_empty()
                    || check.len() > MAX_CHECK_NAME
                    || issue.is_empty()
                    || issue.len() > MAX_FLAKE_ISSUE
                    || pattern
                        .as_ref()
                        .is_some_and(|p| p.is_empty() || p.len() > MAX_FLAKE_PATTERN)
                    || (!self.flakes.contains_key(flake) && self.flakes.len() >= MAX_FLAKES);
                if bad {
                    return Err(Reject::BadFlake);
                }
                let hits = self.flakes.get(flake).map_or(0, |f| f.hits);
                self.flakes.insert(
                    flake.clone(),
                    Flake {
                        check: check.clone(),
                        pattern: pattern.clone(),
                        issue: issue.clone(),
                        hits,
                    },
                );
            }
            WorkRecord::FlakeCleared { flake } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let Some(gone) = self.flakes.remove(flake) else {
                    return Err(Reject::BadFlake);
                };
                self.forget_flips(&gone.check);
            }
            WorkRecord::FlakeRetried {
                item,
                flake,
                check,
                passed,
            } => {
                if check.is_empty() || check.len() > MAX_CHECK_NAME {
                    return Err(Reject::TooLong);
                }
                let Some(issue) = self.flakes.get(flake).map(|f| f.issue.clone()) else {
                    return Err(Reject::BadFlake);
                };
                let it = self.upstream_sync(item, rec)?;
                if *passed {
                    it.flake_retried = Some(FlakeRetry {
                        flake: flake.clone(),
                        check: check.clone(),
                        issue,
                        offset,
                    });
                }
                if let Some(f) = self.flakes.get_mut(flake) {
                    f.hits += 1;
                }
            }
            WorkRecord::FeatureCreated { .. }
            | WorkRecord::FeatureOwnerSet { .. }
            | WorkRecord::SpecLinked { .. }
            | WorkRecord::SpecPublished { .. }
            | WorkRecord::PlanApproved { .. }
            | WorkRecord::ThreadEntry { .. }
            | WorkRecord::ThreadResolved { .. }
            | WorkRecord::RulingCommitted { .. }
            | WorkRecord::ItemMarkedStale { .. }
            | WorkRecord::FeatureBudgetRaised { .. }
            | WorkRecord::RulingProposed { .. }
            | WorkRecord::SpecFetched { .. }
            | WorkRecord::ProposalSourceChanged { .. }
            | WorkRecord::WritebackPosted { .. }
            | WorkRecord::WritebackFailed { .. }
            | WorkRecord::WritebackRetried { .. }
            | WorkRecord::ProposalAccepted { .. }
            | WorkRecord::ProposalRejected { .. }
            | WorkRecord::FeatureClosed { .. }
            | WorkRecord::CommandsRead { .. }
            | WorkRecord::FeatureReopened { .. } => self.feature_step(offset, rec)?,
            WorkRecord::DocLinked { .. }
            | WorkRecord::DocUnlinked { .. }
            | WorkRecord::DocRelAdded { .. }
            | WorkRecord::DocRelRemoved { .. }
            | WorkRecord::ItemDocLinked { .. }
            | WorkRecord::ItemDocUnlinked { .. }
            | WorkRecord::EdgeAdded { .. }
            | WorkRecord::EdgeRemoved { .. }
            | WorkRecord::DependencyDismissed { .. }
            | WorkRecord::DependencyRestored { .. }
            | WorkRecord::AnalysisRequested { .. }
            | WorkRecord::AnalysisProposed { .. }
            | WorkRecord::AnalysisAccepted { .. }
            | WorkRecord::AnalysisRejected { .. }
            | WorkRecord::DocRead { .. }
            | WorkRecord::DocSaveRequested { .. }
            | WorkRecord::DocSaved { .. }
            | WorkRecord::DocSaveFailed { .. }
            | WorkRecord::DocPrRead { .. } => self.docs_step(offset, rec)?,
            WorkRecord::ItemCodeLinked { .. }
            | WorkRecord::ItemCodeUnlinked { .. }
            | WorkRecord::CodeIndexRead { .. }
            | WorkRecord::CodeAnalysisRead { .. } => self.code_step(offset, rec)?,
            WorkRecord::LoginChallenge { .. }
            | WorkRecord::LoginMapped { .. }
            | WorkRecord::LoginUnmapped { .. }
            | WorkRecord::DecideHandled { .. } => self.decide_step(offset, rec)?,
            WorkRecord::RulingsSeen { item, version } => self.rulings_seen(item, *version, rec)?,
            WorkRecord::FormatRaised { .. } | WorkRecord::Unknown => {}
        }
        Ok(())
    }

    /// Whether `by` claimed any item of the tree under `root` that is not a
    /// review or a triage: the author of the work a review reads.
    pub fn worked_on(&self, root: &ItemId, by: &Key) -> bool {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(it) = self.items.get(id) else {
                continue;
            };
            if !matches!(it.work, WorkKind::Review | WorkKind::Triage) && it.workers.contains(by) {
                return true;
            }
            stack.extend(it.children.iter());
        }
        false
    }

    /// Whether any fix a review asked for is still open under `root`.
    /// The final review of `pr` under `root`, if it is still unclaimed.
    fn open_final_review(&self, root: &ItemId, pr: &str) -> Option<ItemId> {
        let r = self.items.get(root)?;
        r.children.iter().find_map(|c| {
            let it = self.items.get(c)?;
            let spec = it.review.as_ref()?;
            (spec.pass == ReviewPass::Final
                && spec.pr == pr
                && it.closed.is_none()
                && it.hold.is_none())
            .then(|| c.clone())
        })
    }

    /// The open `fix_check` items under `root`.
    fn open_fix_checks<'a>(&'a self, root: &ItemId) -> impl Iterator<Item = &'a Item> + 'a {
        let children = self.items.get(root).map(|r| r.children.as_slice());
        children
            .unwrap_or_default()
            .iter()
            .filter_map(|c| self.items.get(c))
            .filter(|c| c.fix_check.is_some() && c.closed.is_none())
    }

    /// Whether an open `fix_check` works on the check the root's request fails now.
    fn fixing_check(&self, root: &ItemId) -> bool {
        self.open_check_fix(root).is_some()
    }

    /// The open `fix_check` for the check the root's request fails now.
    pub fn open_check_fix(&self, root: &ItemId) -> Option<&Item> {
        let s = self.items.get(root)?.pr_status.as_ref()?;
        let name = &s.failing.as_ref()?.name;
        self.open_fix_checks(root).find(|c| {
            c.fix_check
                .as_ref()
                .is_some_and(|f| f.pr == s.pr && f.check == *name)
        })
    }

    /// How many `fix_check` items `root` had for `check` on `pr`, open or not.
    /// From format 48 a failure that later passed on the same head is a flip,
    /// not a failed fix, so its `fix_check` uses no try.
    pub fn fix_check_tries(&self, root: &ItemId, pr: &str, check: &str) -> usize {
        self.items.get(root).map_or(0, |r| {
            r.check_failures
                .iter()
                .filter(|f| f.fix.is_some() && !f.flipped && f.pr == pr && f.check == check)
                .count()
        })
    }

    /// Whether an open `fix_check` under `root` works on `check` of `pr`.
    pub fn fix_check_open(&self, root: &ItemId, pr: &str, check: &str) -> bool {
        self.open_fix_checks(root).any(|c| {
            c.fix_check
                .as_ref()
                .is_some_and(|f| f.pr == pr && f.check == check)
        })
    }

    /// Closes the open `fix_check` items no agent holds whose failure `status`
    /// shows is over. A held one ends with its agent's report, or when its
    /// agent lets go (`settle_fix_check`).
    fn end_fix_checks(&mut self, root: &ItemId, status: &PrSnapshot) {
        let over: Vec<ItemId> = self
            .open_fix_checks(root)
            .filter(|c| c.hold.is_none())
            .filter(|c| c.fix_check.as_ref().is_some_and(|f| fix_over(f, status)))
            .map(|c| c.id.clone())
            .collect();
        for id in over {
            self.close(&id, Closure::Completed);
        }
    }

    /// Closes a `fix_check` its agent let go of once the root's last status
    /// shows its failure is over. Ingest writes a status only when it changes,
    /// so no later status would close it, and it would stay claimable.
    fn settle_fix_check(&mut self, id: &ItemId) {
        let Some(it) = self.items.get(id) else {
            return;
        };
        let Some(f) = it.fix_check.as_ref() else {
            return;
        };
        if it.hold.is_some() || it.closed.is_some() {
            return;
        }
        let over = self
            .items
            .get(&it.root)
            .and_then(|r| r.pr_status.as_ref())
            .is_some_and(|s| fix_over(f, s));
        if over {
            self.close(id, Closure::Completed);
        }
    }

    /// The runs a completion may name: distinct Actions runs of the item's
    /// own repo, so ingest reads nothing an agent picked elsewhere.
    fn check_runs(&self, item: &ItemId, runs: &[RunWanted]) -> Result<(), Reject> {
        if runs.is_empty() {
            return Ok(());
        }
        let repo = self
            .repo_of(item)
            .filter(|t| t.source == "github")
            .map(|t| t.repo.clone())
            .ok_or(Reject::BadRun)?;
        if runs.len() > MAX_WAIT_RUNS {
            return Err(Reject::LimitReached);
        }
        for (n, r) in runs.iter().enumerate() {
            if r.wants.len() > MAX_RUN_WANTS {
                return Err(Reject::TooLong);
            }
            if !is_run_url(&repo, &r.url) || runs[..n].iter().any(|o| o.url == r.url) {
                return Err(Reject::BadRun);
            }
        }
        Ok(())
    }

    /// How many failed-run fixes stand between `item` and work that was not
    /// opened for one: what `auto_fix_tries` counts for runs.
    pub fn run_fix_depth(&self, item: &ItemId) -> usize {
        std::iter::successors(self.items.get(item), |i| {
            i.parent.as_ref().and_then(|p| self.items.get(p))
        })
        .take_while(|i| i.fix_run.is_some())
        .count()
    }

    /// The runs items under the imported `root` still wait on, for ingest to read.
    pub fn waiting_runs(&self, root: &ItemId) -> impl Iterator<Item = (&ItemId, &str)> {
        self.items
            .values()
            .filter(move |i| i.root == *root && i.closed.is_none() && i.pending_fork.is_none())
            .flat_map(|i| {
                i.runs
                    .iter()
                    .filter(|r| r.conclusion.is_none())
                    .map(move |r| (&i.id, r.url.as_str()))
            })
    }

    /// Records how a run the item waits on ended. All successful, the item
    /// moves on as if it had just finished. A failure with `fix` opens a
    /// `fix_check` child, when the root's budget can pay for one.
    fn run_ended(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        [url, conclusion, head, failed]: [&String; 4],
        fix: bool,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Tracker {
            return Err(Reject::ActorNotAllowed);
        }
        if conclusion.is_empty() {
            return Err(Reject::MissingField);
        }
        if conclusion.len() > MAX_RUN_CONCLUSION
            || head.len() > MAX_HEAD
            || failed.len() > MAX_CHECK_LOG
        {
            return Err(Reject::TooLong);
        }
        let it = self.item(item)?;
        if it.closed.is_some() {
            return Err(Reject::Closed);
        }
        let n = it
            .runs
            .iter()
            .position(|r| r.url == *url)
            .ok_or(Reject::BadRun)?;
        if it.runs[n].conclusion.is_some() {
            return Err(Reject::Duplicate);
        }
        let (root, depth, tier) = (it.root.clone(), it.depth.saturating_add(1), it.tier);
        let id = run_fix_id(item, url);
        let open = fix
            && conclusion != RUN_SUCCESS
            && conclusion != RUN_NOT_FOUND
            && !self.items.contains_key(&id)
            && self.budgets.get_mut(&root).is_some_and(|b| {
                let pays = depth <= b.max_depth && b.items_left > 0 && b.cost_left_micros > 0;
                if pays {
                    b.items_left -= 1;
                }
                pays
            });
        if open {
            let title: String = format!("Fix run: {url}").chars().take(200).collect();
            let mut f = Self::blank(&id, WorkKind::FixCheck, &title);
            f.parent = Some(item.clone());
            f.root = root;
            f.depth = depth;
            f.accepted = true;
            f.tier = tier;
            f.context.insert(run_entry(), offset);
            f.fix_run = Some(url.clone());
            self.new_item(f);
        }
        let entry = Key::new(format!("run-{}", n + 1)).expect("a valid key");
        let it = self.item_mut(item)?;
        it.context.insert(entry, offset);
        let run = &mut it.runs[n];
        run.conclusion = Some(conclusion.clone());
        run.head = head.clone();
        run.fix = open.then_some(id);
        if it
            .runs
            .iter()
            .all(|r| r.conclusion.as_deref() == Some(RUN_SUCCESS))
        {
            self.after_runs(item)?;
        }
        Ok(())
    }

    /// Ends an item that only waited on its runs: work that needs no merge is
    /// finished once they pass, and a fix goes on to review.
    fn after_runs(&mut self, item: &ItemId) -> Result<(), Reject> {
        let it = self.item_mut(item)?;
        if (it.work != WorkKind::Fix || it.finding.is_some()) && it.contender.is_none() {
            self.close(item, Closure::Completed);
        }
        Ok(())
    }

    /// Keeps CI's results on the latest settled head of a root's request. The
    /// same request, head and results again is a duplicate; new results for
    /// the same head, as after a re-run, replace the old.
    fn ci_evidence(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        pr: &str,
        head: &str,
        checks: &[CheckRun],
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Tracker {
            return Err(Reject::ActorNotAllowed);
        }
        if pr.is_empty() || head.is_empty() || checks.is_empty() {
            return Err(Reject::MissingField);
        }
        if checks.len() > MAX_EVIDENCE_CHECKS {
            return Err(Reject::LimitReached);
        }
        if pr.len() > MAX_PR_REF
            || head.len() > MAX_HEAD
            || checks
                .iter()
                .any(|c| c.name.len() > MAX_CHECK_NAME || c.url.len() > MAX_CHECK_URL)
        {
            return Err(Reject::TooLong);
        }
        if checks.iter().any(|c| c.name.is_empty()) {
            return Err(Reject::MissingField);
        }
        let it = self.upstream_sync(item, rec)?;
        if it.pr.as_deref() != Some(pr) {
            return Err(Reject::WrongPr);
        }
        if it
            .evidence
            .as_ref()
            .is_some_and(|e| e.pr == pr && e.head == head && e.checks == checks)
        {
            return Err(Reject::Duplicate);
        }
        it.evidence = Some(EvidenceNote {
            pr: pr.to_owned(),
            head: head.to_owned(),
            checks: checks.to_vec(),
            at: offset,
        });
        self.note_flips(offset, item, pr, head, checks);
        self.review_new_head(offset, item, pr);
        self.verify_new_head(offset, item);
        Ok(())
    }

    /// After a push that went green, a merge verdict on an older head no
    /// longer covers the code, so the root gets a fresh final review of the
    /// same tier, a single one, within `MAX_REVIEWS_PER_ROOT`. A red head
    /// waits for its fix to go green first.
    fn review_new_head(&mut self, offset: u64, root: &ItemId, pr: &str) {
        if !self
            .items
            .get(root)
            .and_then(|r| r.evidence.as_ref())
            .is_some_and(EvidenceNote::green)
            || !self.verdict_behind_head(root)
            || self.open_final_review(root, pr).is_some()
        {
            return;
        }
        let Some(r) = self.items.get(root) else {
            return;
        };
        let reviews: Vec<&ReviewSpec> = r
            .children
            .iter()
            .filter_map(|c| self.items.get(c)?.review.as_ref())
            .filter(|s| {
                !matches!(
                    s.pass,
                    ReviewPass::Verify | ReviewPass::Check | ReviewPass::Select
                )
            })
            .collect();
        let Some(spec) = reviews
            .iter()
            .rev()
            .find(|s| s.pass == ReviewPass::Final && s.pr == pr)
            .map(|s| (*s).clone())
        else {
            return;
        };
        if reviews.len() >= MAX_REVIEWS_PER_ROOT {
            return;
        }
        let depth = r.depth.saturating_add(1);
        let last = derived_id("final", root, offset);
        let mut again = Self::blank(
            &last,
            WorkKind::Review,
            &format!("Final review: {pr}")
                .chars()
                .take(200)
                .collect::<String>(),
        );
        again.review = Some(spec);
        again.parent = Some(root.clone());
        again.root = root.clone();
        again.depth = depth;
        again.accepted = true;
        self.new_item(again);
    }

    /// Records a failed check on a root, and with `fix` opens the `fix_check`
    /// item for it. One per root, request, check and head commit.
    fn check_failed(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        [pr, check, url, head, log]: [&String; 5],
        [fix, semantic_conflict]: [bool; 2],
        jobs: &[String],
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Tracker {
            return Err(Reject::ActorNotAllowed);
        }
        if check.is_empty() || head.is_empty() {
            return Err(Reject::MissingField);
        }
        if pr.len() > MAX_PR_REF
            || check.len() > MAX_CHECK_NAME
            || url.len() > MAX_CHECK_URL
            || head.len() > MAX_HEAD
            || log.len() > MAX_CHECK_LOG
        {
            return Err(Reject::TooLong);
        }
        fixes::jobs_ok(jobs)?;
        let it = self.upstream_sync(item, rec)?;
        if it.pr.as_deref() != Some(pr.as_str()) {
            return Err(Reject::WrongPr);
        }
        let failing = it.pr_status.as_ref().is_some_and(|s| {
            s.pr == *pr
                && s.phase == PrPhase::Open
                && s.failing.as_ref().is_some_and(|f| f.name == *check)
        });
        if !failing {
            return Err(Reject::NotFailing);
        }
        let known = it
            .check_failures
            .iter()
            .position(|f| f.pr == *pr && f.check == *check && f.head == *head);
        // A failure that waits on the default branch is read again when more
        // jobs of the same head fail: one of them may be the request's own.
        if let Some(f) = known.and_then(|i| it.check_failures.get(i))
            && (f.inherited.is_none() || jobs.is_empty() || f.jobs == jobs)
        {
            return Err(Reject::Duplicate);
        }
        if known.is_none() && it.check_failures.len() >= MAX_CHECK_FAILURES {
            return Err(Reject::LimitReached);
        }
        let asked = known.and_then(|i| it.check_failures[i].asked.clone());
        let n = known.unwrap_or(it.check_failures.len()) + 1;
        let (depth, tier) = (it.depth.saturating_add(1), it.tier);
        let id = fix_check_id(item, pr, check, head);
        // From format 45 a check the default branch fails too is not this
        // request's to fix: it waits on the `fix_main` that owns the break.
        let inherited = self.inherited_from_main(item, check, jobs);
        // One fix at a time per check. Checked before anything changes, so a
        // refused record leaves no trace.
        let want = fix && inherited.is_none() && !self.fix_check_open(item, pr, check);
        if want && self.items.contains_key(&id) {
            return Err(Reject::Duplicate);
        }
        // A fix the budget cannot pay for is not opened, and the failure goes
        // to a person as before.
        let open = want
            && self.budgets.get_mut(item).is_some_and(|b| {
                let pays = depth <= b.max_depth && b.items_left > 0 && b.cost_left_micros > 0;
                if pays {
                    b.items_left -= 1;
                }
                pays
            });
        let entry = Key::new(format!("check-failed-{n}")).expect("a valid key");
        self.item_mut(item)?.context.insert(entry, offset);
        let mut failure = CheckFailure {
            pr: pr.clone(),
            check: check.clone(),
            url: url.clone(),
            head: head.clone(),
            offset,
            fix: None,
            semantic_conflict,
            inherited,
            flipped: false,
            flips: self
                .repo_of(item)
                .map_or(0, |t| self.suspect_flips(t, check)),
            jobs: jobs.to_vec(),
            asked,
        };
        if open {
            let mut f = Self::blank_fix_check(&id, item, depth, tier, &failure);
            f.context.insert(check_log_entry(), offset);
            failure.fix = Some(id);
            self.new_item(f);
        }
        let failures = &mut self.item_mut(item)?.check_failures;
        match known.and_then(|i| failures.get_mut(i)) {
            Some(f) => *f = failure,
            None => failures.push(failure),
        }
        Ok(())
    }

    /// The open `update_branch` items under `root`.
    fn open_branch_updates<'a>(&'a self, root: &ItemId) -> impl Iterator<Item = &'a Item> + 'a {
        let children = self.items.get(root).map(|r| r.children.as_slice());
        children
            .unwrap_or_default()
            .iter()
            .filter_map(|c| self.items.get(c))
            .filter(|c| c.update_branch.is_some() && c.closed.is_none())
    }

    /// Opens an `update_branch` child when the tracker reports the root's open
    /// request conflicting with its base and none is open for that request.
    /// Ingest writes a status only when it changes, and a repeat conflict
    /// finds the open item, so one conflict opens one item. Paid from the
    /// root's budget; one the budget cannot pay for, or past
    /// `MAX_BRANCH_UPDATES`, is not opened and the status stands.
    fn branch_conflict(&mut self, offset: u64, root: &ItemId, status: &PrSnapshot) {
        if status.phase != PrPhase::Open || status.mergeable != Some(Mergeable::Conflicting) {
            return;
        }
        self.open_branch_update(offset, root, &status.pr, false);
    }

    /// From format 46, takes one question from the ask budget of `item`'s
    /// root, or refuses with `AsksSpent` when none is left. A root with no
    /// budget of its own asks freely, as before.
    fn draw_ask(&mut self, item: &ItemId) -> Result<(), Reject> {
        if self.format() < FORMAT_V46 {
            return Ok(());
        }
        let root = self.item(item)?.root.clone();
        let Some(b) = self.budgets.get_mut(&root) else {
            return Ok(());
        };
        let left = b.asks_left.unwrap_or(DEFAULT_ASKS);
        if left == 0 {
            return Err(Reject::AsksSpent);
        }
        b.asks_left = Some(left - 1);
        Ok(())
    }

    /// Lists an assumed decision on its root, the first `MAX_ASSUMPTIONS` of
    /// them, and counts it.
    fn note_assumption(
        &mut self,
        offset: u64,
        item: &ItemId,
        attempt: u32,
        question: &str,
        chosen: &str,
        why: &str,
    ) -> Result<(), Reject> {
        let root = self.item(item)?.root.clone();
        let r = self.item_mut(&root)?;
        r.assumed_total = r.assumed_total.saturating_add(1);
        if r.assumptions.len() < MAX_ASSUMPTIONS {
            r.assumptions.push(Assumption {
                offset,
                item: item.clone(),
                attempt,
                question: cut_chars(question, ASSUMPTION_TEXT),
                chosen: cut_chars(chosen, ASSUMPTION_TEXT),
                why: cut_chars(why, ASSUMPTION_WHY),
            });
        }
        Ok(())
    }

    /// Opens an `update_branch` under `root` for request `pr`, unless one is
    /// open for it, the root has had `MAX_BRANCH_UPDATES`, or its budget
    /// cannot pay. `main_green` marks one opened because the default branch a
    /// failure was inherited from went green (format 45).
    fn open_branch_update(&mut self, offset: u64, root: &ItemId, pr: &str, main_green: bool) {
        if self
            .open_branch_updates(root)
            .any(|c| c.update_branch.as_ref().is_some_and(|u| u.pr == pr))
        {
            return;
        }
        let Some(r) = self.items.get(root) else {
            return;
        };
        let tries = r
            .children
            .iter()
            .filter_map(|c| self.items.get(c))
            .filter(|c| c.update_branch.is_some())
            .count();
        let (depth, tier) = (r.depth.saturating_add(1), r.tier);
        let id = update_branch_id(root, pr, offset);
        if tries >= MAX_BRANCH_UPDATES || self.items.contains_key(&id) {
            return;
        }
        let pays = self.budgets.get_mut(root).is_some_and(|b| {
            let pays = depth <= b.max_depth && b.items_left > 0 && b.cost_left_micros > 0;
            if pays {
                b.items_left -= 1;
            }
            pays
        });
        if !pays {
            return;
        }
        let title: String = format!("Update branch: {pr}").chars().take(200).collect();
        let mut u = Self::blank(&id, WorkKind::UpdateBranch, &title);
        u.parent = Some(root.clone());
        u.root = root.clone();
        u.depth = depth;
        u.accepted = true;
        u.tier = tier;
        let entry = if main_green {
            main_green_entry()
        } else {
            branch_conflict_entry()
        };
        u.context.insert(entry, offset);
        u.update_branch = Some(BranchConflict {
            pr: pr.to_owned(),
            offset,
            main_green,
        });
        self.new_item(u);
    }

    /// From format 45, the open `fix_main` of `item`'s repo when its default
    /// branch is red on `check`: a failure of that check on the item's
    /// request is the branch's, not the request's. Where both name the jobs
    /// behind their failure (format 64), every job that failed on the request
    /// must have failed on the branch: a check that only sums up other jobs
    /// fails under one name whatever broke.
    fn inherited_from_main(&self, item: &ItemId, check: &str, jobs: &[String]) -> Option<ItemId> {
        if self.format() < FORMAT_V45 {
            return None;
        }
        let target = self.repo_of(item)?;
        let main = self.mains.iter().find(|m| {
            m.source == target.source && m.repo == target.repo && m.state == MainState::Red
        })?;
        let same = if jobs.is_empty() || main.jobs.is_empty() {
            main.check.as_deref() == Some(check)
        } else {
            jobs.len() < MAX_FAILED_JOBS && jobs.iter().all(|j| main.jobs.contains(j))
        };
        if !same {
            return None;
        }
        self.open_fix_main(main).map(|f| f.id.clone())
    }

    /// Whether `root`'s red request waits on its default branch rather than
    /// on a person: the failing check's last failure was inherited (format
    /// 45), and either that `fix_main` is still open on a red branch or an
    /// `update_branch` the branch's green opened is still open.
    pub fn waits_on_main(&self, root: &ItemId) -> bool {
        let Some(r) = self.items.get(root) else {
            return false;
        };
        let Some((pr, name)) = r
            .pr_status
            .as_ref()
            .filter(|s| s.phase == PrPhase::Open)
            .and_then(|s| Some((s.pr.as_str(), s.failing.as_ref()?.name.as_str())))
        else {
            return false;
        };
        let Some(fix) = r
            .check_failures
            .iter()
            .rev()
            .find(|f| f.pr == pr && f.check == name)
            .and_then(|f| f.inherited.as_ref())
        else {
            return false;
        };
        let red = self.mains.iter().any(|m| {
            m.state == MainState::Red
                && m.fix.as_ref() == Some(fix)
                && self.items.get(fix).is_some_and(|f| f.closed.is_none())
        });
        red || self.open_branch_updates(root).any(|c| {
            c.update_branch
                .as_ref()
                .is_some_and(|u| u.main_green && u.pr == pr)
        })
    }

    /// When a default branch goes green, opens an `update_branch` on each
    /// root whose open request is still red on a check it inherited from that
    /// branch's `fix_main`, so the fix is merged in and the check runs again.
    fn main_went_green(&mut self, offset: u64, fix: &ItemId) {
        let waiting: Vec<(ItemId, String)> = self
            .items
            .values()
            .filter_map(|r| {
                let s = r.pr_status.as_ref()?;
                if s.phase != PrPhase::Open || s.checks != PrChecks::Red {
                    return None;
                }
                let name = &s.failing.as_ref()?.name;
                let last = r
                    .check_failures
                    .iter()
                    .rev()
                    .find(|f| f.pr == s.pr && f.check == *name)?;
                (last.inherited.as_ref() == Some(fix)).then(|| (r.id.clone(), s.pr.clone()))
            })
            .collect();
        for (root, pr) in waiting {
            self.open_branch_update(offset, &root, &pr, true);
        }
    }

    /// Closes the open `update_branch` items no agent holds whose conflict
    /// `status` shows is over. A held one ends with its agent's report, or
    /// when its agent lets go (`settle_branch_update`).
    fn end_branch_updates(&mut self, root: &ItemId, status: &PrSnapshot) {
        let over: Vec<ItemId> = self
            .open_branch_updates(root)
            .filter(|c| c.hold.is_none())
            .filter(|c| {
                c.update_branch
                    .as_ref()
                    .is_some_and(|u| update_over(u, status))
            })
            .map(|c| c.id.clone())
            .collect();
        for id in over {
            self.close(&id, Closure::Completed);
        }
    }

    /// Closes an `update_branch` its agent let go of once the root's last
    /// status shows the request mergeable and green. Ingest writes a status
    /// only when it changes, so no later status would close it.
    fn settle_branch_update(&mut self, id: &ItemId) {
        let Some(it) = self.items.get(id) else {
            return;
        };
        let Some(u) = it.update_branch.as_ref() else {
            return;
        };
        if it.hold.is_some() || it.closed.is_some() {
            return;
        }
        let over = self
            .items
            .get(&it.root)
            .and_then(|r| r.pr_status.as_ref())
            .is_some_and(|s| update_over(u, s));
        if over {
            self.close(id, Closure::Completed);
        }
    }

    /// Records that `item`'s request `pr` merged, as a suspect on every
    /// followed default branch of its repo.
    fn note_merge(&mut self, offset: u64, item: &ItemId, pr: &str) {
        let Some((repo, _)) = pr.split_once('#') else {
            return;
        };
        for m in self.mains.iter_mut().filter(|m| m.repo == repo) {
            if m.merged.len() >= MAX_MAIN_SUSPECTS
                || m.merged.iter().any(|x| x.item == *item && x.pr == pr)
            {
                continue;
            }
            m.merged.push(MainMerge {
                item: item.clone(),
                pr: pr.to_owned(),
                at: offset,
                while_red: m.state == MainState::Red,
            });
        }
    }

    /// The `fix_main` item still open for `main`, if any.
    pub fn open_fix_main(&self, main: &MainBranch) -> Option<&Item> {
        let it = self.items.get(main.fix.as_ref()?)?;
        it.closed.is_none().then_some(it)
    }

    /// Records a repo's default branch going red or green. Red with no open
    /// `fix_main` for the repo opens one, with the roots merged since the
    /// last green as suspects; a repeat state is refused, so one red opens one
    /// item. Green closes the fix no agent holds; a held one closes when its
    /// agent lets go (`settle_fix_main`).
    fn main_status(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        [source, repo, head]: [&String; 3],
        state: MainState,
        [check, url, log]: [Option<&String>; 3],
        jobs: &[String],
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Tracker {
            return Err(Reject::ActorNotAllowed);
        }
        if source.is_empty() || repo.is_empty() || head.is_empty() {
            return Err(Reject::MissingField);
        }
        if source.len() > MAX_PR_REF
            || repo.len() > MAX_PR_REF
            || head.len() > MAX_HEAD
            || check.is_some_and(|c| c.len() > MAX_CHECK_NAME)
            || url.is_some_and(|u| u.len() > MAX_CHECK_URL)
            || log.is_some_and(|l| l.len() > MAX_CHECK_LOG)
        {
            return Err(Reject::TooLong);
        }
        fixes::jobs_ok(jobs)?;
        // Red names its failing check; green names none.
        let consistent = match state {
            MainState::Red => check.is_some_and(|c| !c.is_empty()),
            MainState::Green => {
                check.is_none() && url.is_none() && log.is_none() && jobs.is_empty()
            }
        };
        if !consistent {
            return Err(Reject::MissingField);
        }
        let at = self
            .mains
            .iter()
            .position(|m| m.source == *source && m.repo == *repo);
        match at {
            Some(i) if self.mains[i].state == state => {
                if jobs.is_empty() || self.mains[i].jobs == jobs {
                    return Err(Reject::NoChange);
                }
                return self.main_still_red(offset, i, head, [check, url], jobs);
            }
            None if self.mains.len() >= MAX_MAIN_REPOS => return Err(Reject::LimitReached),
            _ => {}
        }
        let id = fix_main_id(source, repo, head, offset);
        if self.items.contains_key(&id) {
            return Err(Reject::Duplicate);
        }
        let i = at.unwrap_or_else(|| {
            self.mains.push(MainBranch {
                source: source.clone(),
                repo: repo.clone(),
                state,
                head: head.clone(),
                check: None,
                url: None,
                since: offset,
                jobs: Vec::new(),
                log_at: None,
                merged: Vec::new(),
                fix: None,
            });
            self.mains.len() - 1
        });
        let open = self.open_fix_main(&self.mains[i]).map(|f| f.id.clone());
        let m = &mut self.mains[i];
        m.state = state;
        m.head.clone_from(head);
        m.check = check.cloned();
        m.url = url.cloned();
        m.since = offset;
        m.jobs = jobs.to_vec();
        m.log_at = None;
        match state {
            MainState::Green => {
                m.merged.clear();
                let fix = m.fix.clone();
                if let Some(id) = open
                    && self.items.get(&id).is_some_and(|f| f.hold.is_none())
                {
                    self.close(&id, Closure::Completed);
                }
                if let Some(fix) = fix {
                    self.main_went_green(offset, &fix);
                }
            }
            MainState::Red if open.is_some() => {}
            MainState::Red => self.open_main_fix(i, id, None),
        }
        if state == MainState::Red {
            let sole = self.mains.get(i).and_then(|m| match m.merged.as_slice() {
                [one] => Some(one.item.clone()),
                _ => None,
            });
            if let Some(root) = sole {
                self.trip_auto_merge(offset, rec.at_ms, &root, TripWhy::BrokeMain);
            }
            let fix = self.mains[i].fix.clone();
            let target = Target {
                source: source.clone(),
                repo: repo.clone(),
            };
            let check = check.cloned().unwrap_or_default();
            self.line_on_red(offset, rec.at_ms, &target, &check, fix);
        }
        Ok(())
    }

    /// Closes a `fix_main` its agent let go of once its default branch is
    /// green again. Ingest writes a state only when it changes, so no later
    /// green would close it, and it would stay claimable.
    fn settle_fix_main(&mut self, id: &ItemId) {
        let Some(it) = self.items.get(id) else {
            return;
        };
        let Some(f) = it.fix_main.as_ref() else {
            return;
        };
        if it.hold.is_some() || it.closed.is_some() {
            return;
        }
        let green = self
            .mains
            .iter()
            .any(|m| m.source == f.source && m.repo == f.repo && m.state == MainState::Green);
        if green {
            self.close(id, Closure::Completed);
        }
    }

    fn open_fixes(&self, root: &ItemId) -> bool {
        self.items.get(root).is_some_and(|r| {
            r.children.iter().any(|c| {
                self.items
                    .get(c)
                    .is_some_and(|c| c.finding.is_some() && c.closed.is_none())
            })
        })
    }

    /// Whether the root the final review `review` is under holds a verdict from it.
    fn verdict_given(&self, review: &ItemId) -> bool {
        let Some(it) = self.items.get(review) else {
            return false;
        };
        let (Some(spec), Some(root)) = (
            &it.review,
            it.parent.as_ref().and_then(|p| self.items.get(p)),
        ) else {
            return false;
        };
        root.review_verdict
            .as_ref()
            .is_some_and(|v| &v.review == review && v.pr == spec.pr)
    }

    /// The tracker adds a review under an open root that reports the request it reads.
    fn check_new_review(
        &self,
        rec: &WorkLogged,
        parent: Option<&ItemId>,
        spec: &ReviewSpec,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Tracker {
            return Err(Reject::ActorNotAllowed);
        }
        let root = parent
            .ok_or(Reject::MissingField)
            .and_then(|p| self.item(p))?;
        if root.parent.is_some() {
            return Err(Reject::NotARoot);
        }
        if root.closed.is_some() {
            return Err(Reject::Closed);
        }
        if !valid_review_tier(&spec.tier) || spec.pr.is_empty() {
            return Err(Reject::MissingField);
        }
        // Only the fold opens a verify item, on green evidence, a check
        // review, on recorded changes, and a select review, on contenders.
        if matches!(
            spec.pass,
            ReviewPass::Verify | ReviewPass::Check | ReviewPass::Select
        ) {
            return Err(Reject::NotReview);
        }
        if spec.pr.len() > MAX_PR_REF {
            return Err(Reject::TooLong);
        }
        if root.pr.as_deref() != Some(spec.pr.as_str()) {
            return Err(Reject::WrongPr);
        }
        let reviews = root
            .children
            .iter()
            .filter(|c| self.items.get(*c).is_some_and(counts_as_review))
            .count();
        if reviews >= MAX_REVIEWS_PER_ROOT {
            return Err(Reject::LimitReached);
        }
        Ok(())
    }

    /// The spec and root of a review item.
    fn review_of(&self, review: &ItemId) -> Result<(ReviewSpec, ItemId), Reject> {
        let it = self.item(review)?;
        let spec = it.review.clone().ok_or(Reject::NotReview)?;
        let root = it.parent.clone().ok_or(Reject::NotReview)?;
        Ok((spec, root))
    }

    fn final_review(&self, review: &ItemId) -> Result<(ReviewSpec, ItemId), Reject> {
        let (spec, root) = self.review_of(review)?;
        if spec.pass != ReviewPass::Final {
            return Err(Reject::NotReview);
        }
        Ok((spec, root))
    }

    /// A review speaks only for the request its root still reports, while open.
    fn check_review_current(&self, root: &ItemId, spec: &ReviewSpec) -> Result<(), Reject> {
        let r = self.item(root)?;
        if r.closed.is_some() {
            return Err(Reject::Closed);
        }
        if r.pr.as_deref() != Some(spec.pr.as_str()) {
            return Err(Reject::WrongPr);
        }
        Ok(())
    }

    /// One finding of a review. Every check runs before the first change.
    #[allow(clippy::too_many_arguments)]
    fn finding(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        review: &ItemId,
        attempt: u32,
        file: &str,
        line: u32,
        title: &str,
        scenario: &str,
        verdict: FindingVerdict,
    ) -> Result<(), Reject> {
        self.agent_holder(review, attempt, rec)?;
        let (spec, root) = self.review_of(review)?;
        // A verify item reports results, never findings: a finding's text
        // reaches the fix it opens, and so the author.
        if spec.pass == ReviewPass::Verify {
            return Err(Reject::NotReview);
        }
        if file.is_empty() || title.is_empty() || scenario.is_empty() || line == 0 {
            return Err(Reject::MissingField);
        }
        if file.len() > MAX_FINDING_FILE
            || title.len() > MAX_FINDING_TITLE
            || scenario.len() > MAX_SCENARIO
        {
            return Err(Reject::TooLong);
        }
        self.check_review_current(&root, &spec)?;
        let findings = self.path_mut(review, attempt)?.findings;
        if findings >= MAX_FINDINGS {
            return Err(Reject::LimitReached);
        }
        let child = |tag: &str| derived_id(tag, review, offset);
        let shorten = |prefix: &str| -> String {
            format!("{prefix}{title}")
                .chars()
                .take(MAX_FINDING_TITLE)
                .collect()
        };
        match verdict {
            FindingVerdict::Fix => {
                let reviews = self
                    .item(&root)?
                    .children
                    .iter()
                    .filter(|c| self.items.get(*c).is_some_and(counts_as_review))
                    .count();
                if spec.pass == ReviewPass::Final
                    && self.open_final_review(&root, &spec.pr).is_none()
                    && reviews >= MAX_REVIEWS_PER_ROOT
                {
                    return Err(Reject::LimitReached);
                }
                // The fix is work the root's tree spends budget on, like any child.
                let r = self.item(&root)?;
                let (depth, tier) = (r.depth.saturating_add(1), r.tier);
                let b = self.budgets.get_mut(&root).ok_or(Reject::UnknownItem)?;
                let refused = if depth > b.max_depth {
                    Some(Reject::TooDeep)
                } else if b.items_left == 0 || b.cost_left_micros == 0 {
                    Some(Reject::OverBudget)
                } else {
                    b.items_left -= 1;
                    None
                };
                if let Some(why) = refused {
                    self.flag_over_budget(&root);
                    return Err(why);
                }
                let fix_id = child("fix");
                // The final review reads the tree with the fix in it, so it waits.
                // A first pass finds the final review already there. A final review
                // that asks for a fix is itself out of date once the fix lands, so it
                // gets a fresh one, a single one however many fixes it asks for.
                let waiting = match self.open_final_review(&root, &spec.pr) {
                    Some(last) => Some(last),
                    None if spec.pass == ReviewPass::Final => {
                        let last = child("final");
                        let mut again = Self::blank(
                            &last,
                            WorkKind::Review,
                            &format!("Final review: {}", spec.pr)
                                .chars()
                                .take(200)
                                .collect::<String>(),
                        );
                        again.review = Some(spec.clone());
                        again.parent = Some(root.clone());
                        again.root = root.clone();
                        again.depth = depth;
                        again.accepted = true;
                        self.new_item(again);
                        Some(last)
                    }
                    None => None,
                };
                if let Some(last) = waiting {
                    self.add_edge((last, fix_id.clone()));
                }
                let mut fix = Self::blank(&fix_id, WorkKind::Fix, &shorten("Fix: "));
                fix.parent = Some(root.clone());
                fix.root = root;
                fix.depth = depth;
                fix.accepted = true;
                fix.tier = tier;
                fix.finding = Some(offset);
                fix.context.insert(finding_entry(), offset);
                self.new_item(fix);
            }
            FindingVerdict::Defer => {
                // Out of scope for this request: a person decides whether it is work.
                let target = self.item(&root)?.target.clone();
                let mut p = Self::blank(&child("defer"), WorkKind::Fix, &shorten("Deferred: "));
                p.proposed_by_agent = true;
                p.proposed_from = Some((rec.by.clone(), root.clone()));
                p.target = target;
                p.finding = Some(offset);
                p.context.insert(finding_entry(), offset);
                self.new_item(p);
            }
            FindingVerdict::Dismiss => {}
        }
        self.path_mut(review, attempt)?.findings += 1;
        self.item_mut(review)?.findings.push(offset);
        Ok(())
    }

    /// The open root an upstream sync record is about.
    fn upstream_sync(&mut self, id: &ItemId, rec: &WorkLogged) -> Result<&mut Item, Reject> {
        if rec.actor == Actor::Agent {
            return Err(Reject::ActorNotAllowed);
        }
        let it = self.item_mut(id)?;
        if it.parent.is_some() {
            return Err(Reject::NotARoot);
        }
        if it.closed.is_some() {
            return Err(Reject::Closed);
        }
        Ok(it)
    }

    fn path_mut(&mut self, item: &ItemId, attempt: u32) -> Result<&mut Path, Reject> {
        self.item_mut(item)?
            .paths
            .iter_mut()
            .find(|p| p.attempt == attempt)
            .ok_or(Reject::WrongAttempt)
    }

    #[allow(clippy::too_many_arguments)]
    fn propose(
        &mut self,
        rec: &WorkLogged,
        id: &ItemId,
        parent: Option<&ItemId>,
        key: &Key,
        work: WorkKind,
        title: &str,
        review: Option<&ReviewSpec>,
    ) -> Result<(), Reject> {
        if self.items.contains_key(id) {
            return Err(Reject::Duplicate);
        }
        // Only `feature_created` makes a feature, and only the fold makes a
        // `spec_update`, a `rework`, an `analysis`, a `retro` or an
        // `architecture`, so no generic route can open one.
        if matches!(
            work,
            WorkKind::Feature
                | WorkKind::SpecUpdate
                | WorkKind::Rework
                | WorkKind::Analysis
                | WorkKind::Retro
                | WorkKind::Architecture
        ) {
            return Err(Reject::FeatureItem);
        }
        // Ids the fold derives for its own items are not for a caller to pick.
        if self.format() >= FORMAT_V30 && id.as_str().starts_with(feature::DERIVED_ID_PREFIX) {
            return Err(Reject::FeatureItem);
        }
        if (work == WorkKind::Review) != review.is_some() {
            return Err(Reject::MissingField);
        }
        if let Some(spec) = review {
            self.check_new_review(rec, parent, spec)?;
        }
        // Proposals and roots are keyed like children, so a retry never duplicates.
        // Roots and agent proposals are scoped to the proposer, so two agents' keys never collide.
        let by = (parent.is_none() || (rec.actor == Actor::Agent && work == WorkKind::Fix))
            .then(|| rec.by.clone());
        let scope = (parent.cloned(), by, key.clone());
        if self.child_keys.contains(&scope) {
            return Err(Reject::Duplicate);
        }
        let mut item = Self::blank(id, work, title);
        item.review = review.cloned();
        match (rec.actor, parent) {
            // An agent's fix is out of scope for its task: a root once a person accepts it.
            (Actor::Agent, _) if work == WorkKind::Fix => {
                // The proposal counts against the attempt that found it.
                let (held, attempt) = self.held_by(rec.by.as_str()).ok_or(Reject::NoHeldParent)?;
                let p = self.path_mut(&held, attempt)?;
                if p.posts >= MAX_POSTS {
                    return Err(Reject::LimitReached);
                }
                let root = self.item(&held)?.root.clone();
                self.path_mut(&held, attempt)?.posts += 1;
                item.proposed_by_agent = true;
                item.proposed_from = Some((rec.by.clone(), root));
            }
            (Actor::Agent, Some(p)) if work.is_live_child() => {
                let par = self.item(p)?;
                match &par.hold {
                    Some(h) if h.by == rec.by => {}
                    _ => return Err(Reject::NoHeldParent),
                }
                let (root, depth) = (par.root.clone(), par.depth.saturating_add(1));
                let attempt = par.hold.as_ref().map_or(0, |h| h.attempt);
                if self.path_mut(p, attempt)?.posts >= MAX_POSTS {
                    return Err(Reject::LimitReached);
                }
                let b = self.budgets.get_mut(&root).ok_or(Reject::UnknownItem)?;
                let refused = if depth > b.max_depth {
                    Some(Reject::TooDeep)
                } else if b.items_left == 0 || b.cost_left_micros == 0 {
                    Some(Reject::OverBudget)
                } else {
                    b.items_left -= 1;
                    None
                };
                if let Some(why) = refused {
                    self.flag_over_budget(&root);
                    return Err(why);
                }
                self.path_mut(p, attempt)?.posts += 1;
                item.depth = depth;
                item.parent = Some(p.clone());
                item.root = root;
                item.accepted = true;
            }
            (Actor::Agent, _) => return Err(Reject::NoHeldParent),
            (_, Some(p)) => {
                // Items people and the tracker add draw nothing from the root budget,
                // but they nest no deeper than an agent could.
                let par = self.item(p)?;
                if par.closed.is_some() {
                    return Err(Reject::Closed);
                }
                let depth = par.depth.saturating_add(1);
                let max = self
                    .budgets
                    .get(&par.root)
                    .map_or(DEFAULT_MAX_DEPTH, |b| b.max_depth);
                if depth > max {
                    return Err(Reject::TooDeep);
                }
                item.depth = depth;
                item.root = par.root.clone();
                item.parent = Some(p.clone());
                item.accepted = true;
            }
            (actor, None) => {
                item.accepted = actor == Actor::Person;
                if item.accepted {
                    self.budgets.insert(id.clone(), Budget::for_new_root());
                }
            }
        }
        self.child_keys.insert(scope);
        self.new_item(item);
        Ok(())
    }

    /// Whether `by` already has as many proposals waiting for a person as it
    /// may, in all or from `root`. The tracker checks this before it appends a
    /// proposal; the fold only records where each came from, so an old log
    /// folds the same.
    pub fn proposals_full(&self, by: &Key, root: &ItemId) -> bool {
        let (mut mine, mut under_root) = (0, 0);
        for from in self
            .items
            .values()
            .filter(|i| !i.accepted && i.closed.is_none())
            .filter_map(|i| i.proposed_from.as_ref())
        {
            mine += usize::from(from.0 == *by);
            under_root += usize::from(from.1 == *root);
        }
        mine >= MAX_PENDING_PER_AGENT || under_root >= MAX_PENDING_PER_ROOT
    }

    /// Whether the proposals waiting from `root` already use up what is left
    /// of its budget, so one more would have nowhere to go if every one were
    /// accepted into the tree's work. A proposal takes nothing from the budget
    /// itself; a person's accept or reject leaves the count, so it frees the
    /// room. Checked by the tracker before it appends, so an old log folds the
    /// same.
    pub fn proposals_exceed_budget(&self, root: &ItemId) -> bool {
        let pending = self.waiting.per_root.get(root).copied().unwrap_or(0);
        self.budgets
            .get(root)
            .is_none_or(|b| b.cost_left_micros == 0 || pending >= b.items_left)
    }

    /// Whether the attempt on a triage item has logged as many different
    /// answers as it may.
    pub fn triage_full(&self, triage: &ItemId, attempt: u32) -> bool {
        self.items
            .get(triage)
            .and_then(|i| i.paths.iter().find(|p| p.attempt == attempt))
            .is_some_and(|p| p.triages >= MAX_TRIAGES)
    }

    /// The held item waits on a prerequisite, possibly one this record creates.
    /// Every check runs before the first change, so a refusal leaves no trace.
    #[allow(clippy::too_many_arguments)]
    fn prerequisite(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        attempt: u32,
        prerequisite: &ItemId,
        key: &Key,
        new: Option<&NewPrerequisite>,
        done_when: DoneWhen,
        triage: Option<&ItemId>,
    ) -> Result<(), Reject> {
        let holder = self
            .prerequisite_holder(item, attempt, triage, rec)?
            .clone();
        if self.path_mut(&holder, attempt)?.posts >= MAX_POSTS {
            return Err(Reject::LimitReached);
        }
        let scope = (None, Some(rec.by.clone()), key.clone());
        match new {
            Some(n) => {
                if n.title.is_empty() || n.target.repo.is_empty() || n.target.source.is_empty() {
                    return Err(Reject::MissingField);
                }
                Self::check_evidence(offset, &n.evidence)?;
                if self.items.contains_key(prerequisite) || self.child_keys.contains(&scope) {
                    return Err(Reject::Duplicate);
                }
            }
            None => {
                let p = self.item(prerequisite)?;
                // Finished but not yet released is still something to wait on.
                let unreleased = self.format() >= FORMAT_V5
                    && done_when == DoneWhen::Released
                    && matches!(p.closed, Some(Closure::Merged | Closure::Completed))
                    && p.release.is_none();
                if p.closed.is_some() && !unreleased {
                    return Err(Reject::Closed);
                }
            }
        }
        if item == prerequisite || triage == Some(prerequisite) || self.reaches(prerequisite, item)
        {
            return Err(Reject::Cycle);
        }
        if let Some(n) = new {
            self.new_prerequisite_item(offset, prerequisite, &n.target, &n.title);
            let root = self.item(item)?.root.clone();
            if let Some(p) = self.items.get_mut(prerequisite) {
                p.proposed_from = Some((rec.by.clone(), root));
            }
            self.track(prerequisite);
            self.child_keys.insert(scope);
        }
        self.add_edge((item.clone(), prerequisite.clone()));
        let edge = (item.clone(), prerequisite.clone());
        if done_when == DoneWhen::Released {
            self.release_edges.insert(edge);
        } else if self.format() < FORMAT_V5 {
            // From format 5 the stricter of the two asks stands.
            self.release_edges.remove(&edge);
        }
        let root = self.item(item)?.root.clone();
        self.charge(&holder, &root, rec);
        let it = self.item_mut(&holder)?;
        // Triage still has its answer to give, so its claim goes on.
        if triage.is_none() {
            it.hold = None;
        }
        if let Some(p) = it.paths.iter_mut().find(|p| p.attempt == attempt) {
            if triage.is_none() {
                // Waiting on another repo is not a failed try.
                p.tries = p.tries.saturating_sub(1);
            }
            p.posts += 1;
        }
        Ok(())
    }

    /// From format 6, ties an open prerequisite to the issue ingest opened
    /// for it in its target repo, so upstream sync follows it like any
    /// imported root. Only a person's acceptance lets an issue be opened.
    fn attach_upstream(
        &mut self,
        item: &ItemId,
        source: &str,
        upstream_id: &str,
        up: String,
    ) -> Result<(), Reject> {
        if self.upstream.values().any(|i| i == item) {
            return Err(Reject::Duplicate);
        }
        let it = self.item(item)?;
        if it.parent.is_some() {
            return Err(Reject::NotARoot);
        }
        if it.closed.is_some() {
            return Err(Reject::Closed);
        }
        if !it.is_prerequisite() {
            return Err(Reject::NotAProposal);
        }
        if !it.accepted_by_person {
            return Err(Reject::ActorNotAllowed);
        }
        // GitHub names are case-insensitive, so a grant's casing may differ.
        let repo = upstream_id.split_once('#').map(|(repo, _)| repo);
        let same = it.target.as_ref().is_some_and(|t| {
            t.source == source && repo.is_some_and(|r| r.eq_ignore_ascii_case(&t.repo))
        });
        if !same {
            return Err(Reject::Duplicate);
        }
        self.upstream.insert(up, item.clone());
        Ok(())
    }

    /// The proposal a prerequisite creates in another repo's Triage. Its
    /// `prerequisite` context entry points at the record that made it.
    fn new_prerequisite_item(&mut self, offset: u64, id: &ItemId, target: &Target, title: &str) {
        let mut p = Self::blank(id, WorkKind::Fix, title);
        p.proposed_by_agent = true;
        p.target = Some(target.clone());
        if let Ok(entry) = Key::new("prerequisite") {
            p.context.insert(entry, offset);
        }
        self.new_item(p);
    }

    fn check_options(options: &[String], default: Option<&str>) -> Result<(), Reject> {
        if options.len() > MAX_ASK_OPTIONS {
            return Err(Reject::BadOption);
        }
        for (i, o) in options.iter().enumerate() {
            if o.is_empty() || options[..i].contains(o) {
                return Err(Reject::BadOption);
            }
            if o.len() > MAX_ASK_OPTION_LEN {
                return Err(Reject::TooLong);
            }
        }
        match default {
            Some(d) if !options.iter().any(|o| o == d) => Err(Reject::BadOption),
            _ => Ok(()),
        }
    }

    /// What an answer may lead to, checked before the answer changes anything.
    fn check_then(
        &self,
        item: &ItemId,
        then: Option<&Then>,
        rec: &WorkLogged,
    ) -> Result<(), Reject> {
        let Some(then) = then else {
            return Ok(());
        };
        let par = self.item(item)?;
        if par.closed.is_some() {
            return Err(Reject::Closed);
        }
        if matches!(then, Then::Resume) {
            let max = self
                .budgets
                .get(&par.root)
                .map_or(DEFAULT_MAX_DEPTH, |b| b.max_depth);
            if par.depth.saturating_add(1) > max {
                return Err(Reject::TooDeep);
            }
        }
        let Then::Prerequisite { target, title } = then else {
            return Ok(());
        };
        // A person decides where work goes. An agent that answers could steer
        // another repo's Triage, so it never may.
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        if title.is_empty() || target.source.is_empty() || target.repo.is_empty() {
            return Err(Reject::MissingField);
        }
        if title.len() > MAX_TITLE
            || target.source.len() > MAX_PR_REF
            || target.repo.len() > MAX_PR_REF
        {
            return Err(Reject::TooLong);
        }
        Ok(())
    }

    /// The work an answer starts: resume work under the asking item, or a
    /// prerequisite in another repo that the item waits on. The asker's
    /// hold ends either way, at no cost to its tries.
    fn follow_answer(
        &mut self,
        offset: u64,
        item: &ItemId,
        question: u64,
        ask: Option<Ask>,
        then: Option<&Then>,
    ) {
        let Some(then) = then else {
            return;
        };
        let attempt = ask.as_ref().map_or(0, |a| a.attempt);
        let Some(par) = self.items.get(item) else {
            return;
        };
        let id = |tag: &str| derived_id(tag, item, question);
        match then {
            Then::Resume => {
                let so_far = par
                    .paths
                    .iter()
                    .find(|p| p.attempt == attempt)
                    .and_then(|p| p.decisions.last().copied());
                let title: String = format!("Resume: {}", par.title).chars().take(200).collect();
                let mut r = Self::blank(&id("resume"), WorkKind::Resume, &title);
                r.parent = Some(item.clone());
                r.root = par.root.clone();
                r.depth = par.depth.saturating_add(1);
                // Work nobody accepted stays unclaimable until a person accepts the item.
                r.accepted = par.accepted;
                r.tier = par.tier;
                for (name, at) in [
                    ("question", Some(question)),
                    ("answer", Some(offset)),
                    ("so_far", so_far),
                ] {
                    if let (Ok(entry), Some(at)) = (Key::new(name), at) {
                        r.context.insert(entry, at);
                    }
                }
                self.new_item(r);
            }
            Then::Prerequisite { target, title } => {
                let prerequisite = id("move");
                self.new_prerequisite_item(offset, &prerequisite, target, title);
                self.add_edge((item.clone(), prerequisite));
            }
        }
        if let Some(it) = self.items.get_mut(item)
            && it.hold.as_ref().is_some_and(|h| h.attempt == attempt)
        {
            it.hold = None;
            if let Some(p) = it.paths.iter_mut().find(|p| p.attempt == attempt) {
                p.tries = p.tries.saturating_sub(1);
            }
        }
    }

    /// Triage answers come from the agent holding the triage item for that target.
    /// With an agent, the triage item it holds and the open attempt.
    fn may_triage(
        &self,
        target: &ItemId,
        rec: &WorkLogged,
    ) -> Result<Option<(ItemId, u32)>, Reject> {
        self.item(target)?;
        if rec.actor != Actor::Agent {
            return Ok(None);
        }
        self.items
            .values()
            .filter(|t| t.work == WorkKind::Triage && t.parent.as_ref() == Some(target))
            .find_map(|t| {
                let h = t.hold.as_ref().filter(|h| h.by == rec.by)?;
                Some((t.id.clone(), h.attempt))
            })
            .map(Some)
            .ok_or(Reject::NotHolder)
    }

    /// The item `by` holds that lets it act on `id`: `id` itself or one of its
    /// children, or with `parent` its parent. The item's open attempt comes with it.
    fn agent_scope(&self, id: &ItemId, by: &Key, parent: bool) -> Option<(ItemId, u32)> {
        let it = self.items.get(id)?;
        let held = |i: &Item| {
            i.hold
                .as_ref()
                .filter(|h| h.by == *by && i.closed.is_none())
                .map(|h| (i.id.clone(), h.attempt))
        };
        held(it)
            .or_else(|| {
                it.children
                    .iter()
                    .filter_map(|c| self.items.get(c))
                    .find_map(held)
            })
            .or_else(|| {
                parent
                    .then(|| it.parent.as_ref().and_then(|p| self.items.get(p)))
                    .flatten()
                    .and_then(held)
            })
    }

    /// An agent adds an edge only inside one tree, on an item it works on or a
    /// sibling under the item it holds.
    fn agent_may_link(
        &self,
        item: &ItemId,
        to: &ItemId,
        rec: &WorkLogged,
    ) -> Result<(ItemId, u32), Reject> {
        if self.item(item)?.root != self.item(to)?.root {
            return Err(Reject::CrossRoot);
        }
        self.agent_scope(item, &rec.by, true)
            .ok_or(Reject::NotHolder)
    }

    /// Answers come from a person or the agent holding a question item under `item`.
    fn may_answer(&self, item: &ItemId, rec: &WorkLogged) -> Result<Option<(ItemId, u32)>, Reject> {
        let it = self.item(item)?;
        match rec.actor {
            Actor::Person => Ok(None),
            Actor::Tracker => Err(Reject::ActorNotAllowed),
            Actor::Agent => it
                .children
                .iter()
                .filter_map(|c| self.items.get(c))
                .filter(|q| q.work == WorkKind::Question)
                .find_map(|q| {
                    q.hold
                        .as_ref()
                        .filter(|h| h.by == rec.by)
                        .map(|h| (q.id.clone(), h.attempt))
                })
                .map(Some)
                .ok_or(Reject::NotHolder),
        }
    }

    /// The offset from which a triage answer counts for the triage policy:
    /// where the log reached its format. None before.
    pub fn policy_from(&self) -> Option<u64> {
        self.policy_since
    }

    /// Why the triage policy may not accept `item` now, or Ok when it may.
    /// The fold and the tracker both ask, so a rule can only accept a root
    /// whose triage finished with a plain answer and that nobody has decided on.
    pub fn policy_blocker(&self, item: &ItemId) -> Result<(), Reject> {
        let it = self.item(item)?;
        let imported = self.upstream.values().any(|i| i == item);
        let triage = |w: WorkKind| w == WorkKind::Triage || w == WorkKind::Augment;
        let mut kids = it.children.iter().filter_map(|c| self.items.get(c));
        let finished = kids.clone().all(|c| !triage(c.work) || c.closed.is_some());
        let triaged = kids.any(|c| c.work == WorkKind::Triage);
        // Only an answer written after the log reached the policy's format.
        let fresh = |at: u64| self.policy_since.is_some_and(|s| at > s);
        let plain = it.proposal.as_ref().is_some_and(|p| {
            fresh(p.at)
                && !p.edited
                && p.unclear.is_none()
                && p.duplicate_of.is_none()
                && p.split.is_empty()
                && p.depends_on.is_empty()
        });
        let free = it.parent.is_none()
            && it.closed.is_none()
            && !it.accepted
            && !it.policy_held
            && !it.outside_author
            && !it.person_touched
            && !it.changed_upstream
            && !it.left_scope
            && it.open_question.is_none();
        if imported && triaged && finished && plain && free {
            Ok(())
        } else {
            Err(Reject::NotAdmissible)
        }
    }

    /// Closes `item` as `how` and cancels everything open beneath it.
    fn close(&mut self, item: &ItemId, how: Closure) {
        let mut stack = vec![(item.clone(), how)];
        while let Some((id, how)) = stack.pop() {
            let Some(it) = self.items.get_mut(&id) else {
                continue;
            };
            if it.closed.is_some() {
                continue;
            }
            it.closed = Some(how);
            it.hold = None;
            it.pending_fork = None;
            stack.extend(it.children.iter().map(|c| (c.clone(), Closure::Cancelled)));
            self.track(&id);
        }
    }

    /// Whether `to` can be reached from `from` along edges.
    pub(crate) fn reaches(&self, from: &ItemId, to: &ItemId) -> bool {
        let mut seen = BTreeSet::new();
        let mut stack = vec![from];
        while let Some(n) = stack.pop() {
            if n == to {
                return true;
            }
            if seen.insert(n) {
                stack.extend(self.links_from(n));
            }
        }
        false
    }
}

/// The id of an item a record makes: the same on every replay.
/// Whether a child counts toward [`MAX_REVIEWS_PER_ROOT`]: a first or final
/// review. Verify items and check reviews have caps of their own.
fn counts_as_review(it: &Item) -> bool {
    it.review
        .as_ref()
        .is_some_and(|s| matches!(s.pass, ReviewPass::First | ReviewPass::Final))
}

fn derived_id(tag: &str, item: &ItemId, at: u64) -> ItemId {
    let hash = ArtifactId::of(format!("{tag}\n{item}\n{at}").as_bytes());
    ItemId::new(format!("w{}", &hash.as_str()[2..22])).expect("hash characters are valid")
}

/// Whether `status` shows the failure a `fix_check` was opened for is over:
/// its request is green and not conflicting, no longer open, or no longer the
/// item's. A red status names one failing check, so it says nothing about the
/// others; a conflicting request's checks are on a merge that no longer exists.
fn fix_over(f: &CheckFailure, status: &PrSnapshot) -> bool {
    f.pr != status.pr
        || status.phase != PrPhase::Open
        || (status.checks == PrChecks::Green && status.mergeable != Some(Mergeable::Conflicting))
}

/// Whether `status` shows the conflict an `update_branch` was opened for is
/// over: its request merges cleanly and its checks pass (or it has none), or
/// it is no longer open or no longer the item's.
fn update_over(u: &BranchConflict, status: &PrSnapshot) -> bool {
    u.pr != status.pr
        || status.phase != PrPhase::Open
        || (status.mergeable == Some(Mergeable::Clean)
            && matches!(status.checks, PrChecks::Green | PrChecks::NoChecks))
}

/// The id of the `update_branch` a conflict opens: the same on every replay.
fn update_branch_id(root: &ItemId, pr: &str, at: u64) -> ItemId {
    let hash = ArtifactId::of(format!("update_branch\n{root}\n{pr}\n{at}").as_bytes());
    ItemId::new(format!("w{}", &hash.as_str()[2..22])).expect("hash characters are valid")
}

/// The context entry that points an `update_branch` at the status that showed the conflict.
fn branch_conflict_entry() -> Key {
    Key::new("branch_conflict").expect("a valid key")
}

/// The context entry that points an `update_branch` at the green
/// `main_status` that opened it (format 45).
fn main_green_entry() -> Key {
    Key::new("main_green").expect("a valid key")
}

/// The id of the `fix_check` for a failed run of `item`.
fn run_fix_id(item: &ItemId, url: &str) -> ItemId {
    let hash = ArtifactId::of(format!("fix_run\n{item}\n{url}").as_bytes());
    ItemId::new(format!("w{}", &hash.as_str()[2..22])).expect("hash characters are valid")
}

/// The context entry that points a failed run's `fix_check` at its record.
fn run_entry() -> Key {
    Key::new("run-failure").expect("a valid key")
}

/// The id of the `fix_check` for a failure: the same however often it is reported.
fn fix_check_id(root: &ItemId, pr: &str, check: &str, head: &str) -> ItemId {
    let hash = ArtifactId::of(format!("fix_check\n{root}\n{pr}\n{check}\n{head}").as_bytes());
    ItemId::new(format!("w{}", &hash.as_str()[2..22])).expect("hash characters are valid")
}

/// The id of the `fix_main` a red default branch opens: the same on every replay.
fn fix_main_id(source: &str, repo: &str, head: &str, at: u64) -> ItemId {
    let hash = ArtifactId::of(format!("fix_main\n{source}\n{repo}\n{head}\n{at}").as_bytes());
    ItemId::new(format!("w{}", &hash.as_str()[2..22])).expect("hash characters are valid")
}

/// The context entry that points a `fix_main` at the red run's log excerpt.
fn main_log_entry() -> Key {
    Key::new("main_log").expect("a valid key")
}

/// The context entry that points a `fix_check` at its failure's log excerpt.
fn check_log_entry() -> Key {
    Key::new("check_log").expect("a valid key")
}

/// The context entry that points an item at the finding it came from.
fn finding_entry() -> Key {
    Key::new("finding").expect("a valid key")
}
