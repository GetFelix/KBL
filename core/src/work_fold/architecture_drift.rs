//! Architecture drift (format 62). When the tracker holds a repo's
//! architecture tree and its call graph for the same commit, it counts what
//! the files leave out, per outermost part, and writes `architecture_drift`
//! if a count changed. The fold keeps each repo's last record and a ring of
//! recent totals for the trend; per-part history stays on the log. A rise
//! above the count at the repo's last pass may open a pass of the
//! architecture station (`State::drift_sweep`).

use serde::{Deserialize, Serialize};

use super::{Reject, State};
use crate::architecture::{Drift, DriftCounts, DriftPart, MAX_DRIFT_PARTS};
use crate::work::{Actor, MAX_MAIN_REPOS, MAX_PR_REF, Target, WorkLogged};

/// Totals a repo keeps for its trend; older ones stay on the log.
pub const MAX_DRIFT_POINTS: usize = 90;
/// The longest digest a record takes.
const MAX_DIGEST: usize = 100;

/// A repo's totals at one commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriftPoint {
    pub commit: String,
    pub at_ms: u64,
    pub totals: DriftCounts,
}

/// A repo's last drift and its recent totals, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoDrift {
    pub target: Target,
    /// The offset of the last `architecture_drift`, where its parts are.
    pub at: u64,
    pub commit: String,
    pub tree: String,
    pub index: String,
    pub calls: u64,
    pub between: u64,
    pub totals: DriftCounts,
    /// The last record's parts, for the station's measure of a rise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<DriftPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<DriftCounts>,
    /// Records ever written, kept or not.
    pub count: u32,
    pub points: Vec<DriftPoint>,
}

impl RepoDrift {
    /// The last record's totals and graph counts, which the next must differ from.
    fn same(&self, d: &Drift) -> bool {
        self.calls == d.calls && self.between == d.between && self.totals == d.totals()
    }
}

fn commit_ok(c: &str) -> bool {
    c.len() == 40 && c.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn digest_ok(d: &str) -> bool {
    !d.is_empty() && d.len() <= MAX_DIGEST
}

impl State {
    /// A repo's drift, if the tracker has counted it.
    pub fn architecture_drift_of(&self, target: &Target) -> Option<&RepoDrift> {
        self.architecture_drifts
            .iter()
            .find(|d| d.target == *target)
    }

    /// Folds `architecture_drift`. Every check runs before the first change.
    pub(super) fn architecture_drift(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        target: &Target,
        commit: &str,
        (tree, index): (&str, &str),
        drift: Drift,
    ) -> Result<(), Reject> {
        // The evidence is about the code agents write, so no agent writes it.
        if rec.actor != Actor::Tracker {
            return Err(Reject::ActorNotAllowed);
        }
        if target.source.is_empty() || target.repo.is_empty() || commit.is_empty() {
            return Err(Reject::MissingField);
        }
        if target.source.len() > MAX_PR_REF
            || target.repo.len() > MAX_PR_REF
            || !digest_ok(tree)
            || !digest_ok(index)
            || drift.parts.len() > MAX_DRIFT_PARTS
            || drift.parts.iter().any(|p| p.part.len() > MAX_PR_REF)
        {
            return Err(Reject::TooLong);
        }
        if !commit_ok(commit) {
            return Err(Reject::BadArchitecture);
        }
        // Sorted, once each, and a part past the cap only when the cap is full.
        if drift.parts.windows(2).any(|w| w[0].part >= w[1].part)
            || drift.parts.iter().any(|p| p.counts.is_zero())
            || (drift.other.is_some() && drift.parts.len() < MAX_DRIFT_PARTS)
        {
            return Err(Reject::BadArchitecture);
        }
        let at = self
            .architecture_drifts
            .iter()
            .position(|d| d.target == *target);
        if let Some(i) = at {
            let last = &self.architecture_drifts[i];
            if last.commit == commit || last.same(&drift) {
                return Err(Reject::Duplicate);
            }
        } else if self.architecture_drifts.len() >= MAX_MAIN_REPOS {
            return Err(Reject::LimitReached);
        }
        let totals = drift.totals();
        let point = DriftPoint {
            commit: commit.to_owned(),
            at_ms: rec.at_ms,
            totals,
        };
        let i = match at {
            Some(i) => i,
            None => {
                self.architecture_drifts.push(RepoDrift {
                    target: target.clone(),
                    at: offset,
                    commit: String::new(),
                    tree: String::new(),
                    index: String::new(),
                    calls: 0,
                    between: 0,
                    totals: DriftCounts::default(),
                    parts: Vec::new(),
                    other: None,
                    count: 0,
                    points: Vec::new(),
                });
                self.architecture_drifts.len() - 1
            }
        };
        let d = &mut self.architecture_drifts[i];
        d.at = offset;
        d.commit = commit.to_owned();
        d.tree = tree.to_owned();
        d.index = index.to_owned();
        d.calls = drift.calls;
        d.between = drift.between;
        d.totals = totals;
        d.parts = drift.parts;
        d.other = drift.other;
        d.count = d.count.saturating_add(1);
        d.points.push(point);
        if d.points.len() > MAX_DRIFT_POINTS {
            d.points.remove(0);
        }
        self.drift_sweep(offset, rec, target);
        Ok(())
    }
}
