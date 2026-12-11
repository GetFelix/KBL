//! The live overlay of a feature's flow docs (docs/design/spec-editor.md#flowcharts).
//!
//! A `%% kbl A -> path#section` line binds a step of a diagram to a doc. Each
//! bound step shows the items that link that doc with role `changes`, each with
//! the stage the fold records for it, and one status for the step read from
//! those stages alone. Nothing here is stored: the overlay is read from the
//! state each time, so it is the items' recorded status by construction, and
//! the page's fold and the tracker answer with the same function.

use serde::Serialize;

use super::{NeedsYou, Stage, State};
use crate::doc_read::FlowNode;
use crate::names::ItemId;
use crate::work::{DocKind, DocRole};

/// One step's status, from the stages of the items that change its doc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    /// No open or finished item changes the doc, or the step's file is not linked.
    NoItems,
    /// Every item is waiting to start: proposed, in triage or ready.
    NotStarted,
    /// An item is held or in review, or some are done and some are not.
    InProgress,
    /// An item is blocked or waits on a person.
    Blocked,
    /// Every item is done.
    Done,
}

impl StepStatus {
    /// The status of a step whose items are at `stages`. A closed item no
    /// longer changes the doc and counts for nothing; a blocked one decides
    /// first, because it is what a person should look at.
    pub fn of(stages: impl IntoIterator<Item = Stage>) -> StepStatus {
        let open: Vec<Stage> = stages.into_iter().filter(|s| *s != Stage::Closed).collect();
        if open.is_empty() {
            StepStatus::NoItems
        } else if open
            .iter()
            .any(|s| matches!(s, Stage::Blocked | Stage::NeedsYou))
        {
            StepStatus::Blocked
        } else if open.iter().all(|s| *s == Stage::Done) {
            StepStatus::Done
        } else if open
            .iter()
            .any(|s| matches!(s, Stage::Held | Stage::InReview | Stage::Done))
        {
            StepStatus::InProgress
        } else {
            StepStatus::NotStarted
        }
    }
}

/// An item that changes a bound step's doc, with its recorded stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepItem {
    pub item: ItemId,
    pub title: String,
    /// `State::stage`, as the board and the graph show it.
    pub stage: Option<Stage>,
    /// Whether its rework is not done, as the graph shows it.
    pub stale: bool,
    /// Why it waits on a person, if it does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs: Option<NeedsYou>,
    /// The section its link names, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
}

/// A bound step: the node, the doc and section it names, the linked doc that
/// file is (None when the feature links no such file), and its items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowStep {
    pub id: String,
    pub doc: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub a: Option<u32>,
    pub items: Vec<StepItem>,
    pub status: StepStatus,
}

/// A linked flow doc and its bound steps as ingest last read them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FlowOverlay {
    pub a: u32,
    pub repo: String,
    pub path: String,
    pub title: String,
    /// The default-branch commit the bindings were read at, or None before a good read.
    pub commit: Option<String>,
    /// The code of a failed read newer than the last good one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub steps: Vec<FlowStep>,
}

impl State {
    /// The steps `nodes` bind, for a flow doc in `repo` under `feature`: each
    /// with the linked doc its path names in that repo, and the items that link
    /// that doc with role `changes`, in id order. The editor's preview calls it
    /// with the bindings of an unsaved text; [`State::flow_overlays`] with the
    /// ones ingest read.
    pub fn flow_steps(&self, feature: &ItemId, repo: &str, nodes: &[FlowNode]) -> Vec<FlowStep> {
        let Some(f) = self.features.get(feature) else {
            return Vec::new();
        };
        nodes
            .iter()
            .map(|n| {
                let a = f
                    .docs
                    .docs
                    .iter()
                    .find(|(_, d)| d.repo == repo && d.path == n.doc)
                    .map(|(a, _)| *a);
                let items: Vec<StepItem> = a
                    .map(|a| {
                        f.docs
                            .item_docs
                            .iter()
                            .filter_map(|(item, links)| {
                                let link = links
                                    .iter()
                                    .find(|l| l.a == a && l.role == DocRole::Changes)?;
                                let it = self.items.get(item)?;
                                Some(StepItem {
                                    item: item.clone(),
                                    title: it.title.clone(),
                                    stage: self.stage(item),
                                    stale: self.is_stale(it),
                                    needs: self.needs_you(item),
                                    section: link.section.clone(),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let status = StepStatus::of(items.iter().filter_map(|i| i.stage));
                FlowStep {
                    id: n.id.clone(),
                    doc: n.doc.clone(),
                    section: n.section.clone(),
                    a,
                    items,
                    status,
                }
            })
            .collect()
    }

    /// Every linked flow doc of `feature`, in doc order, with the steps its last
    /// good read binds. A doc ingest has not read has no steps.
    pub fn flow_overlays(&self, feature: &ItemId) -> Vec<FlowOverlay> {
        let Some(f) = self.features.get(feature) else {
            return Vec::new();
        };
        f.docs
            .docs
            .iter()
            .filter(|(_, d)| d.kind == DocKind::Flow)
            .map(|(a, d)| FlowOverlay {
                a: *a,
                repo: d.repo.clone(),
                path: d.path.clone(),
                title: d.title.clone(),
                commit: d.read.as_ref().map(|r| r.commit.clone()),
                error: d
                    .read_error
                    .as_ref()
                    .filter(|_| d.read_failing())
                    .map(|e| e.code.clone()),
                steps: d.read.as_ref().map_or_else(Vec::new, |r| {
                    self.flow_steps(feature, &d.repo, &r.summary.nodes)
                }),
            })
            .collect()
    }
}
