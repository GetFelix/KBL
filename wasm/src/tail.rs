//! The newest things that happened across every item, for Home's live tail: claims,
//! handoffs, questions, rulings and merges. A bounded ring the fold fills as it applies
//! records, so a replayed offset, which the fold does not apply, adds no second line.

use std::collections::VecDeque;

use kbl_core::work::{PrPhase, WorkLogged, WorkRecord};
use kbl_core::work_fold::State;
use serde_json::{Value, json};

/// The most events the tail keeps; older ones drop.
pub const TAIL_LINES: usize = 20;

/// The record kinds a person follows. The rest (usage, liveness, notes, reads by ingest)
/// would push these out of so short a list.
const SHOWN: [&str; 17] = [
    "accepted",
    "claimed",
    "done",
    "released",
    "gave_up",
    "question",
    "answer",
    "review_verdict",
    "taken",
    "reassigned",
    "closed",
    "reopened",
    "merge_marked",
    "ruling_proposed",
    "ruling_committed",
    "proposal_accepted",
    "proposal_rejected",
];

/// Whether upstream says the request of `rec`'s item is merged.
pub(crate) fn merged(state: &State, rec: &WorkLogged) -> bool {
    rec.record
        .item()
        .and_then(|i| state.items.get(i))
        .and_then(|i| i.pr_status.as_ref())
        .is_some_and(|s| s.phase == PrPhase::Merged)
}

/// Oldest first, as the log has them.
#[derive(Default)]
pub(crate) struct Tail(VecDeque<Value>);

impl Tail {
    /// Keeps a record the fold accepted. `just_merged` when it is the one that made the
    /// item's request merged: ingest repeats a request's status, which is no new event.
    pub(crate) fn note(&mut self, offset: u64, rec: &WorkLogged, just_merged: bool) {
        let kind = match &rec.record {
            WorkRecord::PrStatus { .. } if just_merged => "merged",
            r if SHOWN.contains(&r.kind()) => r.kind(),
            _ => return,
        };
        let Some(item) = rec.record.item() else {
            return;
        };
        if self.0.len() == TAIL_LINES {
            self.0.pop_front();
        }
        self.0.push_back(json!({
            "offset": offset,
            "at_ms": rec.at_ms,
            "by": rec.by,
            "kind": kind,
            "item": item,
        }));
    }

    pub(crate) fn json(&self) -> String {
        Value::from_iter(self.0.iter().cloned()).to_string()
    }
}
