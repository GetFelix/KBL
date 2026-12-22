//! The rows the fold answers with, as the page reads them. Each mirrors a type in
//! the TypeScript page's `fold.ts` and is filled from the same JSON the TypeScript page parses, so
//! both pages read one contract. A field this build does not know is ignored; a field an
//! older fold leaves out takes its default.

use serde::Deserialize;

/// A class value and who chose it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Tag {
    pub value: String,
    pub by: String,
}

/// An item's type, area and size, with who chose each, and what the work needs.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ItemClass {
    pub item_type: Option<Tag>,
    pub area: Option<Tag>,
    pub size: Option<Tag>,
    pub needs: Option<ClassNeeds>,
}

/// What the work needs, as a class: several values and who chose them.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ClassNeeds {
    pub values: Vec<String>,
    pub by: String,
}

/// A source and its repository.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Repo {
    pub source: String,
    pub repo: String,
}

/// One thing a Blocked row waits on.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Blocker {
    pub id: String,
    pub title: Option<String>,
    pub repo: Option<Repo>,
    pub stage: Option<String>,
    pub source: Option<String>,
    pub awaiting_release: bool,
}

/// An open item a link holds back, with what holds it. See `BlockedRow` in the TypeScript page's `fold.ts`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct BlockedRow {
    pub id: String,
    pub title: String,
    pub repo: Option<Repo>,
    pub source: Option<String>,
    pub waits_on: Vec<Blocker>,
}

/// Two open items whose files overlap; `then` is suggested to wait on `first`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Overlap {
    pub first: String,
    pub then: String,
    pub files: Vec<String>,
}

/// Who an item is assigned to. An agent assignee is not accepted yet.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Assignee {
    Person { person: String },
    Agent { agent: String },
}

/// What a person blocked an item on. A block with `until_ms` in the past no longer holds.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Block {
    pub at_ms: f64,
    pub by: String,
    #[serde(default)]
    pub until_ms: Option<f64>,
    #[serde(default)]
    pub resource: Option<String>,
    pub reason: String,
}

/// The release that parked an item as a wait, while it is still flagged for it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Wait {
    /// `waits_on_person` or `waits_on_outside`.
    pub why: String,
    #[serde(default)]
    pub reason: Option<String>,
}

/// The mark on an item a ruling or a person made stale, until its rework is done.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Stale {
    pub rework: String,
    #[serde(default)]
    pub at: f64,
    #[serde(default)]
    pub ruling: Option<u32>,
    #[serde(default)]
    pub replaced: Option<u32>,
}

/// What triage proposed besides the tier.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Proposal {
    #[serde(default)]
    pub at: Option<f64>,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub related: Vec<String>,
    #[serde(default)]
    pub split: Vec<String>,
}

/// One failed check on a root, with the fix it opened.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct CheckTry {
    pub offset: f64,
    pub check: String,
    pub head: String,
    pub url: String,
    #[serde(default)]
    pub fix: Option<String>,
    /// The fix a person last asked for.
    #[serde(default)]
    pub asked: Option<String>,
    #[serde(default)]
    pub semantic_conflict: Option<bool>,
    /// The `fix_main` it waits on: the default branch fails the same check.
    #[serde(default)]
    pub inherited: Option<String>,
    #[serde(default)]
    pub log: Option<String>,
}

/// One item as the fold's `items_json` has it. See `ItemRow` in the TypeScript page's `fold.ts`.
/// One workflow run an item waits on.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RunRow {
    pub url: String,
    pub wants: String,
    /// None while the run goes on.
    pub conclusion: Option<String>,
}

impl RunRow {
    /// `running`, or the run's conclusion in words.
    pub fn status(&self) -> String {
        self.conclusion
            .as_deref()
            .map_or_else(|| "running".to_owned(), |c| c.replace('_', " "))
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ItemRow {
    pub id: String,
    pub title: String,
    pub stage: String,
    pub tier: Option<u32>,
    pub proposed_tier: Option<u32>,
    pub source: Option<String>,
    pub repo: Option<String>,
    pub project: Option<String>,
    pub needs: Option<String>,
    pub question: Option<f64>,
    pub options: Option<Vec<String>>,
    pub default: Option<String>,
    pub unclear: Option<String>,
    pub triage: Option<String>,
    pub triage_skipped: Option<String>,
    pub admitted_by: Option<String>,
    pub root: bool,
    pub merge_ready: bool,
    pub accepted: bool,
    pub flagged: bool,
    pub labels: Option<Vec<String>>,
    pub milestone: Option<String>,
    #[serde(rename = "class")]
    pub class_: Option<ItemClass>,
    pub block: Option<Block>,
    pub wait: Option<Wait>,
    pub assignee: Option<Assignee>,
    pub redos_left: Option<u32>,
    pub redo_pending: bool,
    pub held_attempt: Option<u32>,
    pub finding: Option<f64>,
    pub proposal: Option<Proposal>,
    pub related: Vec<String>,
    pub waiting_at: Option<f64>,
    pub waiting_ms: Option<f64>,
    pub holder: Option<String>,
    pub active_ms: Option<f64>,
    pub holder_alive_ms: Option<f64>,
    pub hold_deadline_ms: Option<f64>,
    pub parent: Option<String>,
    pub work: Option<String>,
    pub upstream: Option<String>,
    pub pr: Option<String>,
    pub pr_phase: Option<String>,
    pub pr_checks: Option<String>,
    pub pr_mergeable: Option<String>,
    pub failing_check: Option<String>,
    /// The open fix for that check.
    pub open_fix: Option<String>,
    /// Whether a person may ask for an agent to fix it.
    pub fix_ask: bool,
    pub pr_review: Option<String>,
    pub pr_waits: Option<String>,
    pub holds_up: Option<u32>,
    pub root_blocker: bool,
    pub stage_since_ms: Option<f64>,
    pub stale: Option<Stale>,
    pub rework_of: Option<String>,
    /// The incidents a person named this merged root the cause of.
    pub incidents: Vec<crate::logic::incidents::IncidentKey>,
    /// What the root's request does to the structure on its head (format 61).
    pub structure: Option<crate::logic::structure::StructureRow>,
    /// A retro's repo, count, group and proposal (format 40).
    pub retro: Option<crate::logic::retro::RetroRow>,
    pub semantic_conflict: bool,
    /// What CI has not confirmed of a root's tests, where its repo asks.
    pub verification_gaps: Vec<String>,
    pub check_tries: Vec<CheckTry>,
    /// The workflow runs the item waited on.
    pub runs: Vec<RunRow>,
    /// The log's format when the page read it, the same for every row.
    pub format: u32,
}

impl ItemRow {
    /// The person an item is assigned to, or None.
    pub fn assignee_person(&self) -> Option<&str> {
        match &self.assignee {
            Some(Assignee::Person { person }) => Some(person),
            _ => None,
        }
    }

    /// The agent an item is assigned to, or None.
    pub fn assignee_agent(&self) -> Option<&str> {
        match &self.assignee {
            Some(Assignee::Agent { agent }) => Some(agent),
            _ => None,
        }
    }
}

/// What a worker holds.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct WorkerHold {
    pub item: String,
    pub attempt: u32,
}

/// One delegated worker, as `workers_json` has it. See the TypeScript page's `workers.ts`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct WorkerRow {
    pub worker: String,
    pub supervisor: String,
    pub vendor: Option<String>,
    pub profile: Option<String>,
    pub model: Option<String>,
    pub started_ms: f64,
    pub stopped_ms: Option<f64>,
    pub finished: bool,
    pub alive_ms: Option<f64>,
    pub token_expires_ms: Option<f64>,
    pub holds: Option<WorkerHold>,
}

/// A root merged since a default branch was last green.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Merged {
    pub item: String,
    pub pr: String,
    pub at: f64,
    #[serde(default)]
    pub while_red: bool,
}

/// One followed repo's default branch.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct MainRow {
    pub source: String,
    pub repo: String,
    /// `green` or `red`.
    pub state: String,
    pub head: String,
    pub check: Option<String>,
    pub url: Option<String>,
    pub merged: Vec<Merged>,
    pub fix: Option<String>,
    /// The fix, while it is open.
    pub open_fix: Option<String>,
    /// Whether a person may ask for an agent to fix it.
    pub fix_ask: bool,
}

/// A repo a line belongs to.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct RepoRef {
    pub source: String,
    pub repo: String,
}

/// Why a repo's line is stopped, and the item that fixes it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LineStopRow {
    /// `person` or `main_red`.
    pub cause: String,
    pub reason: String,
    #[serde(default)]
    pub fix: Option<String>,
}

/// A repo's line: stopped or running, and how many items the stop holds back.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LineRow {
    pub target: RepoRef,
    #[serde(default)]
    pub stop: Option<LineStopRow>,
    #[serde(default)]
    pub waiting: u32,
}

/// The team's time in one stage.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct StageTime {
    pub stage: String,
    pub n: u32,
    pub p50_ms: Option<f64>,
    pub p85_ms: Option<f64>,
}

/// How long done items waited on a person.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct WaitOnPerson {
    pub n: u32,
    pub p50_ms: Option<f64>,
    pub p85_ms: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Supervision {
    pub wait_on_person: WaitOnPerson,
}

/// The part of `metrics_json` the board and Home read: stage times and the wait on a person.
/// The Metrics dialog reads the rest in its own part.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct MetricsHead {
    pub stages: Vec<StageTime>,
    pub supervision: Supervision,
}

/// The review load the tracker's pause counts, and the In review part of it.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
pub struct ReviewLoad {
    pub load: u32,
    pub in_review: u32,
}

/// One upstream source: its open roots and the roots it brought in the last day.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct SourceCount {
    pub source: String,
    pub open: u32,
    pub arrived: u32,
    /// What the gateway reports of the source's polling. None while it reports none: the log
    /// records when a root arrived, not when a poll last succeeded, so nothing is inferred.
    /// The fold never fills it; the tracker's answer does, once the page is signed in.
    pub sync: Option<SourceSync>,
}

/// A source's last good poll and how far behind upstream its records ran, in the tracker's clock.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct SourceSync {
    /// When the last poll succeeded, or None when none has.
    pub last_ms: Option<f64>,
    /// How often it polls, when known.
    pub poll_ms: Option<f64>,
    /// How far behind upstream its records ran, when known.
    pub lag_ms: Option<f64>,
}

/// A repository a source cannot read, with the HTTP status it got.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Stalled {
    pub source: String,
    pub repo: String,
    pub status: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Sources {
    pub sources: Vec<SourceCount>,
    pub stalled: Vec<Stalled>,
}

/// One event of Home's live tail, as the fold's `tail_json` has it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct TailRow {
    pub offset: u64,
    pub at_ms: f64,
    pub by: String,
    /// The record's kind, or `merged` for the status that showed the merge.
    pub kind: String,
    pub item: String,
}

/// Open items in each stage at the end of one day.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowDay {
    pub end_ms: f64,
    pub counts: std::collections::BTreeMap<String, u32>,
    /// The open items that day: the sum of the counts over the bands.
    pub total: u32,
}

/// Open items per stage per day, from the fold's recorded stage stays.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CumulativeFlow {
    pub days: Vec<FlowDay>,
    /// The log kept too few stage times to cover every day, so the earliest may undercount.
    pub partial: bool,
}

/// A feature's row and its spec part, as System reads them to flag a published spec that ingest
/// has not copied. The Features view reads the same rows.
pub use crate::logic::features::FeatureRow as FeatureSpecRow;
#[cfg(test)]
pub use crate::logic::features::RowSpec as FeatureSpec;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_row_reads_with_missing_and_unknown_fields() {
        let row: ItemRow = serde_json::from_str(
            r#"{"id":"r1","title":"t","stage":"held","holder":"w1","assignee":{"person":"ana"},"something_new":1}"#,
        )
        .unwrap();
        assert_eq!(row.holder.as_deref(), Some("w1"));
        assert_eq!(row.assignee_person(), Some("ana"));
        assert!(row.related.is_empty());
        assert_eq!(row.holds_up, None);
    }

    #[test]
    fn an_agent_assignee_is_not_a_person() {
        let row: ItemRow = serde_json::from_str(
            r#"{"id":"r1","title":"t","stage":"ready","assignee":{"agent":"w1"}}"#,
        )
        .unwrap();
        assert_eq!(row.assignee_person(), None);
    }
}
