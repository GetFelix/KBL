//! The spec editor's series (docs/design/spec-editor.md#metrics,
//! docs/metrics.md#tracker): linked docs by kind, derived edges by what became
//! of them, link proposals by kind and state, how long a decided proposal
//! waited for a person, and saves by outcome. Every label is the team or a
//! fixed word, never a feature, doc, item, agent or person, so nothing here
//! ranks anyone.

use kbl_core::work::{DocKind, LinkProposal, SaveCode};
use kbl_core::work_fold::{LinkState, State};

use super::*;

/// Doc kinds in label order.
const KINDS: [DocKind; 6] = [
    DocKind::Spec,
    DocKind::Design,
    DocKind::Component,
    DocKind::Api,
    DocKind::Model,
    DocKind::Flow,
];
const KIND_NAMES: [&str; 6] = ["spec", "design", "component", "api", "model", "flow"];
/// What a link proposal proposes, in label order.
const WHAT_NAMES: [&str; 5] = ["edge", "item_doc", "doc", "doc_rel", "item_code"];
const STATE_NAMES: [&str; 4] = ["open", "accepted", "rejected", "confirmed"];
const EDGE_NAMES: [&str; 4] = ["applied", "skipped", "omitted", "dismissed"];

/// The counts the gauges are set from, over every feature of the team.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct DocCounts {
    /// Linked docs, by `KINDS`.
    pub(crate) docs: [u64; 6],
    /// Derived edges applied, skipped for a cycle, omitted over the cap, and
    /// the dismissals a person made, by `EDGE_NAMES`.
    pub(crate) edges: [u64; 4],
    /// Link proposals by `WHAT_NAMES` and `STATE_NAMES`.
    pub(crate) proposals: [[u64; 4]; 5],
}

fn what_of(link: &LinkProposal) -> usize {
    match link {
        LinkProposal::Edge { .. } => 0,
        LinkProposal::ItemDoc { .. } => 1,
        LinkProposal::Doc { .. } => 2,
        LinkProposal::DocRel { .. } => 3,
        LinkProposal::ItemCode { .. } => 4,
    }
}

fn state_of(state: &LinkState) -> usize {
    match state {
        LinkState::Open => 0,
        LinkState::Accepted { .. } => 1,
        LinkState::Rejected { .. } => 2,
        LinkState::Confirmed { .. } => 3,
    }
}

/// One pass over the features' doc spaces. Closed features count too: their
/// docs and decisions stay on the log.
pub(crate) fn doc_counts(state: &State) -> DocCounts {
    let mut c = DocCounts::default();
    for f in state.features.values() {
        let d = &f.docs;
        for doc in d.docs.values() {
            if let Some(i) = KINDS.iter().position(|k| *k == doc.kind) {
                c.docs[i] += 1;
            }
        }
        c.edges[0] += d.derived.applied.len() as u64;
        c.edges[1] += d.derived.skipped.len() as u64;
        c.edges[2] += d.derived.omitted.len() as u64;
        c.edges[3] += d.dismissed.len() as u64;
        for p in &d.proposals {
            c.proposals[what_of(&p.link)][state_of(&p.state)] += 1;
        }
    }
    c
}

/// Counts one save by how it ended: `saved`, or the failure's code.
pub(crate) fn count_save(team: &str, outcome: Option<SaveCode>) {
    let outcome = outcome.map_or("saved", SaveCode::as_str);
    metrics::counter!(
        "kbl_tracker_doc_saves_total",
        "team" => team.to_string(),
        "outcome" => outcome
    )
    .increment(1);
}

impl<B: Broker> Tracker<B> {
    /// Sets the spec editor's gauges for the team from the local fold. Every
    /// label value is set, so one with none reads zero, not stale.
    pub(super) async fn sample_docs(&self, team: &str) {
        let c = {
            let core = self.0.core.lock().await;
            doc_counts(&core.state)
        };
        for (kind, n) in KIND_NAMES.into_iter().zip(c.docs) {
            metrics::gauge!("kbl_tracker_feature_docs", "team" => team.to_string(), "kind" => kind)
                .set(n as f64);
        }
        for (st, n) in EDGE_NAMES.into_iter().zip(c.edges) {
            metrics::gauge!("kbl_tracker_derived_edges", "team" => team.to_string(), "state" => st)
                .set(n as f64);
        }
        for (what, row) in WHAT_NAMES.into_iter().zip(c.proposals) {
            for (st, n) in STATE_NAMES.into_iter().zip(row) {
                metrics::gauge!(
                    "kbl_tracker_link_proposals",
                    "team" => team.to_string(),
                    "what" => what,
                    "state" => st
                )
                .set(n as f64);
            }
        }
    }

    /// Records how long link proposal `q` of `feature` waited for the person
    /// who just decided it, from the proposal's time to now, under the kind
    /// it proposed and the decision. Nothing for a proposal the fold does not
    /// have or still holds open.
    pub(super) async fn observe_link_wait(&self, feature: &ItemId, q: u32) {
        let found = {
            let core = self.0.core.lock().await;
            core.state.features.get(feature).and_then(|f| {
                f.docs
                    .proposals
                    .iter()
                    .find(|p| p.q == q)
                    .map(|p| (what_of(&p.link), state_of(&p.state), p.at_ms))
            })
        };
        let Some((what, decided, at_ms)) = found else {
            return;
        };
        let outcome = match decided {
            1 => "accepted",
            2 => "rejected",
            _ => return,
        };
        let waited = now_ms().saturating_sub(at_ms) as f64 / 1000.0;
        metrics::histogram!(
            "kbl_tracker_link_proposal_wait_seconds",
            "team" => self.0.settings.team.clone(),
            "what" => WHAT_NAMES[what],
            "outcome" => outcome
        )
        .record(waited);
    }
}
