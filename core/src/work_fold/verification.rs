//! Tracker-verified tests: whether CI confirmed a decision's revert check on
//! the head of its root's request, and a person's `verification_set`, which
//! makes `merge_ready` wait for that in the lanes it lists.
//! docs/work-tracker.md#verified-tests

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::lanes::BUILT_IN_HIGH;
use super::{Closure, Reject, State, glob_matches};
use crate::names::ItemId;
use crate::work::{
    Actor, CheckResult, CheckRun, Lane, MAX_CHECK_NAME, MAX_LANE_SCOPES, MAX_PR_REF,
    REVERT_CHECK_PREFIX, Target, VerifyMutation, VerifyRevert, WorkKind, WorkLogged,
};

/// A repo's `verification_set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    pub target: Target,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revert: Option<VerifyRevert>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mutation: Option<VerifyMutation>,
}

/// What CI says of one revert check on the head of the root's request.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct RevertProof {
    /// True when the check passed, false when it failed, none when the head
    /// has no result for it or nothing on the head can be trusted.
    pub verified: Option<bool>,
    /// The request changes CI's own files, so its checks verify nothing.
    pub ci_changed: bool,
    pub url: Option<String>,
}

/// Why the checks on a root's head can or cannot be trusted.
enum Trust {
    /// No evidence, or no complete list of what the head changes.
    Unknown,
    CiChanged,
    Trusted,
}

fn result_of<'a>(checks: &'a [CheckRun], name: &str) -> Option<&'a CheckRun> {
    // Several runs can share a name; a failed one outranks a pass, and a run
    // that did not happen says nothing.
    let named = || checks.iter().filter(|c| c.name == name);
    named()
        .find(|c| c.result == CheckResult::Failed)
        .or_else(|| named().find(|c| c.result == CheckResult::Passed))
}

fn lanes_of(mut lanes: Vec<Lane>) -> Result<Vec<Lane>, Reject> {
    if lanes.is_empty() {
        return Err(Reject::MissingField);
    }
    lanes.sort();
    lanes.dedup();
    Ok(lanes)
}

impl State {
    pub fn verification_for(&self, target: &Target) -> Option<&Verification> {
        self.verifications.iter().find(|v| v.target == *target)
    }

    /// The request's own CI runs on `pull_request`, so a request that changes
    /// it could make any check pass. Without a complete list of the head's
    /// paths that cannot be ruled out.
    fn trust(&self, root: &ItemId) -> Trust {
        let Some(evidence) = self.current_evidence(root) else {
            return Trust::Unknown;
        };
        let changes = self
            .items
            .get(root)
            .and_then(|r| r.changes.as_ref())
            .filter(|c| c.pr == evidence.pr && c.head == evidence.head);
        let Some(changes) = changes else {
            return Trust::Unknown;
        };
        if changes
            .paths
            .iter()
            .any(|p| BUILT_IN_HIGH.iter().any(|g| glob_matches(g, p)))
        {
            Trust::CiChanged
        } else if changes.truncated || changes.paths.is_empty() {
            Trust::Unknown
        } else {
            Trust::Trusted
        }
    }

    /// What CI says of the revert check naming `test`, on a decision of an
    /// item under `root`.
    pub fn revert_proof(&self, root: &ItemId, test: &str) -> RevertProof {
        match self.trust(root) {
            Trust::Unknown => RevertProof::default(),
            Trust::CiChanged => RevertProof {
                ci_changed: true,
                ..RevertProof::default()
            },
            Trust::Trusted => {
                let name = format!("{REVERT_CHECK_PREFIX}{test}");
                let found = self
                    .current_evidence(root)
                    .and_then(|e| result_of(&e.checks, &name));
                RevertProof {
                    verified: found.map(|c| c.result == CheckResult::Passed),
                    ci_changed: false,
                    url: found.map(|c| c.url.clone()).filter(|u| !u.is_empty()),
                }
            }
        }
    }

    /// Each test a revert check under `root` names, with whether the latest
    /// decision on it claimed it proved the fix: a later decision that says it
    /// does not withdraws the claim. Attempts a person closed, and items
    /// dropped without their work, are not on the request.
    fn revert_claims(&self, root: &ItemId) -> BTreeMap<&str, bool> {
        let mut claims: Vec<_> = self
            .items
            .values()
            .filter(|i| {
                i.root == *root
                    && !matches!(
                        i.closed,
                        Some(Closure::Dismissed | Closure::Cancelled | Closure::Rejected)
                    )
            })
            .flat_map(|i| i.paths.iter().filter(|p| !p.closed))
            .flat_map(|p| p.revert_tests.iter())
            .collect();
        claims.sort_by_key(|c| c.at);
        claims
            .into_iter()
            .map(|c| (c.test.as_str(), c.proven))
            .collect()
    }

    /// What keeps a root's request from being `merge_ready` under its repo's
    /// `verification_set`, one line each; empty when nothing is set for its
    /// lane.
    pub fn verification_gaps(&self, root: &ItemId) -> Vec<String> {
        let mut gaps = Vec::new();
        let Some(r) = self.items.get(root) else {
            return gaps;
        };
        let Some(set) = r.target.as_ref().and_then(|t| self.verification_for(t)) else {
            return gaps;
        };
        let Some(lane) = self.lane_reached(root).map(|l| l.lane) else {
            return gaps;
        };
        let revert = set.revert.as_ref().filter(|v| v.lanes.contains(&lane));
        let mutation = set.mutation.as_ref().filter(|v| v.lanes.contains(&lane));
        if revert.is_none() && mutation.is_none() {
            return gaps;
        }
        match self.trust(root) {
            Trust::CiChanged => {
                gaps.push("Tests are not verified: the request changes CI".into());
                return gaps;
            }
            Trust::Unknown => {
                gaps.push(
                    "Tests are not verified: the head's checks or changed files are not known"
                        .into(),
                );
                return gaps;
            }
            Trust::Trusted => {}
        }
        if revert.is_some() {
            let mut verified = false;
            for (test, proven) in self.revert_claims(root) {
                let proof = self.revert_proof(root, test).verified;
                verified |= proof == Some(true);
                if !proven || proof == Some(true) {
                    continue;
                }
                gaps.push(match proof {
                    Some(_) => format!("Revert check failed in CI: {test}"),
                    None => format!("Revert check missing from CI: {test}"),
                });
            }
            if r.work == WorkKind::Fix && !verified && gaps.is_empty() {
                gaps.push("No revert check is verified by CI".into());
            }
        }
        if let Some(m) = mutation {
            let found = self
                .current_evidence(root)
                .and_then(|e| result_of(&e.checks, &m.check));
            match found.map(|c| c.result) {
                Some(CheckResult::Passed) => {}
                Some(CheckResult::Failed) => {
                    gaps.push(format!("Mutation check failed: {}", m.check));
                }
                _ => gaps.push(format!("Mutation check missing from CI: {}", m.check)),
            }
        }
        gaps
    }

    /// Folds `verification_set`. Every check runs before the first change.
    pub(super) fn verification_set(
        &mut self,
        rec: &WorkLogged,
        target: &Target,
        revert: Option<&VerifyRevert>,
        mutation: Option<&VerifyMutation>,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        if target.source.is_empty() || target.repo.is_empty() {
            return Err(Reject::MissingField);
        }
        if target.source.len() > MAX_PR_REF || target.repo.len() > MAX_PR_REF {
            return Err(Reject::TooLong);
        }
        let revert = revert
            .map(|v| lanes_of(v.lanes.clone()).map(|lanes| VerifyRevert { lanes }))
            .transpose()?;
        let mutation = mutation
            .map(|v| {
                if v.check.is_empty() {
                    return Err(Reject::MissingField);
                }
                if v.check.len() > MAX_CHECK_NAME {
                    return Err(Reject::TooLong);
                }
                Ok(VerifyMutation {
                    check: v.check.clone(),
                    lanes: lanes_of(v.lanes.clone())?,
                })
            })
            .transpose()?;
        let at = self.verifications.iter().position(|v| v.target == *target);
        if revert.is_none() && mutation.is_none() {
            let Some(i) = at else {
                return Err(Reject::NoChange);
            };
            self.verifications.remove(i);
            return Ok(());
        }
        let set = Verification {
            target: target.clone(),
            revert,
            mutation,
        };
        match at {
            Some(i) => self.verifications[i] = set,
            None if self.verifications.len() >= MAX_LANE_SCOPES => {
                return Err(Reject::LimitReached);
            }
            None => self.verifications.push(set),
        }
        Ok(())
    }
}
