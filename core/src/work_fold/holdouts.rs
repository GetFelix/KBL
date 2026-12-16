//! Holdout acceptance scenarios (format 37): a person attaches scenarios to a
//! root or a feature, a verify item opens when CI settles green on the head of
//! the root's request, and an agent that never worked on the tree records a
//! result for each scenario on that head. `merge_ready` waits for every one to
//! pass. The fold keeps only the names and the offset of the record that holds
//! the text, so no fold read can carry the text to an author.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Item, Reject, State, derived_id};
use crate::names::ItemId;
use crate::work::{
    Actor, Holdout, MAX_CHECK_URL, MAX_HEAD, MAX_HOLDOUT_NAME, MAX_HOLDOUT_NOTE, MAX_HOLDOUT_TEXT,
    MAX_HOLDOUTS, MAX_VERIFIES_PER_ROOT, ReviewPass, ReviewSpec, ScenarioResult, WorkKind,
    WorkLogged,
};

/// The holdout scenarios set on a root or a feature: their names in order,
/// and the offset of the `scenarios_set` that holds their text, which is
/// their version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holdouts {
    pub names: Vec<String>,
    pub at: u64,
}

/// What a verify item checks: the head CI settled green on when it opened,
/// and the version of the scenarios it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifySpec {
    pub head: String,
    pub scenarios: u64,
}

/// One scenario's result, and the offset of the `scenario_result` that holds
/// its note and link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldoutOutcome {
    pub result: ScenarioResult,
    pub at: u64,
}

/// The results of the root's latest verify item, on the head and scenarios
/// version it was opened for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldoutResults {
    /// The verify item.
    pub review: ItemId,
    pub pr: String,
    pub head: String,
    pub scenarios: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub results: BTreeMap<String, HoldoutOutcome>,
}

/// A name is one plain line, so a title built from it stays one line.
fn plain_name(name: &str) -> bool {
    !name.chars().any(char::is_control)
}

impl State {
    /// The holdout scenarios a root's requests answer to: the root's own, or
    /// else those of the feature it sits under.
    pub fn holdouts_for(&self, root: &ItemId) -> Option<&Holdouts> {
        self.holdouts.get(root).or_else(|| {
            let feature = self.feature_of(root)?;
            self.holdouts.get(feature)
        })
    }

    /// Whether every holdout scenario of the root passed on the head of its
    /// current evidence, for the scenarios as they are now. A root with no
    /// scenarios passes.
    pub fn holdouts_pass(&self, root: &ItemId) -> bool {
        let Some(h) = self.holdouts_for(root) else {
            return true;
        };
        let results = self
            .items
            .get(root)
            .and_then(|r| r.holdout_results.as_ref());
        let (Some(r), Some(e)) = (results, self.current_evidence(root)) else {
            return false;
        };
        r.pr == e.pr
            && r.head == e.head
            && r.scenarios == h.at
            && h.names.iter().all(|n| {
                r.results
                    .get(n)
                    .is_some_and(|o| o.result == ScenarioResult::Passed)
            })
    }

    /// The open verify item of `root`, if one is open.
    pub fn open_verify(&self, root: &ItemId) -> Option<&Item> {
        let r = self.items.get(root)?;
        r.children
            .iter()
            .filter_map(|c| self.items.get(c))
            .find(|c| c.verify.is_some() && c.closed.is_none())
    }

    /// Folds `scenarios_set`: a person's scenarios for an open root or a
    /// feature. Every check runs before the first change.
    pub(super) fn scenarios_set(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        scenarios: &[Holdout],
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        let it = self.item(item)?;
        if it.parent.is_some() {
            return Err(Reject::NotARoot);
        }
        if it.closed.is_some() {
            return Err(Reject::Closed);
        }
        if scenarios.len() > MAX_HOLDOUTS {
            return Err(Reject::LimitReached);
        }
        if scenarios
            .iter()
            .any(|s| s.name.trim().is_empty() || s.text.trim().is_empty())
        {
            return Err(Reject::MissingField);
        }
        if scenarios
            .iter()
            .any(|s| s.name.len() > MAX_HOLDOUT_NAME || s.text.len() > MAX_HOLDOUT_TEXT)
        {
            return Err(Reject::TooLong);
        }
        let names: Vec<String> = scenarios.iter().map(|s| s.name.clone()).collect();
        if names.iter().any(|n| !plain_name(n))
            || names
                .iter()
                .enumerate()
                .any(|(i, n)| names[..i].contains(n))
        {
            return Err(Reject::BadScenario);
        }
        if names.is_empty() {
            if self.holdouts.remove(item).is_none() {
                return Err(Reject::NoChange);
            }
        } else {
            self.holdouts
                .insert(item.clone(), Holdouts { names, at: offset });
        }
        // Results on the old scenarios no longer count: each root these
        // scenarios govern gets a verify item for its current head.
        let roots: Vec<ItemId> = self
            .items
            .values()
            .filter(|i| i.root == *item && i.parent.is_none() && i.closed.is_none())
            .map(|i| i.id.clone())
            .collect();
        for root in roots {
            self.verify_new_head(offset, &root);
        }
        Ok(())
    }

    /// Opens a verify item for the root's current head when it has holdout
    /// scenarios and CI settled green on it, as a fresh final review is
    /// opened for a new head: at most one open, within
    /// `MAX_VERIFIES_PER_ROOT`, never for a red head. An open verify item for
    /// another head or another version of the scenarios is cancelled, since
    /// its results could no longer count.
    pub(super) fn verify_new_head(&mut self, offset: u64, root: &ItemId) {
        let holdouts = self.holdouts_for(root).map(|h| h.at);
        let evidence = self.current_evidence(root).cloned();
        let wanted = holdouts.zip(evidence.as_ref().map(|e| (e.pr.clone(), e.head.clone())));
        if let Some(open) = self.open_verify(root) {
            let spec = open.verify.as_ref();
            let current = wanted.as_ref().is_some_and(|(at, (pr, head))| {
                open.review.as_ref().is_some_and(|s| s.pr == *pr)
                    && spec.is_some_and(|v| v.head == *head && v.scenarios == *at)
            });
            if current {
                return;
            }
            let id = open.id.clone();
            self.close(&id, super::Closure::Cancelled);
        }
        let (Some((at, (pr, head))), Some(e)) = (wanted, evidence) else {
            return;
        };
        if !e.green() {
            return;
        }
        let Some(r) = self.items.get(root) else {
            return;
        };
        if r.closed.is_some()
            || r.holdout_results
                .as_ref()
                .is_some_and(|h| h.pr == pr && h.head == head && h.scenarios == at)
        {
            return;
        }
        let verifies = r
            .children
            .iter()
            .filter(|c| self.items.get(*c).is_some_and(|c| c.verify.is_some()))
            .count();
        if verifies >= MAX_VERIFIES_PER_ROOT {
            return;
        }
        // The tier of the request's final review: verifying needs a reviewer
        // that did not write the code, so it rides the same ready stream.
        let Some(tier) = r
            .children
            .iter()
            .rev()
            .filter_map(|c| self.items.get(c)?.review.as_ref())
            .find(|s| s.pass == ReviewPass::Final && s.pr == pr)
            .map(|s| s.tier.clone())
        else {
            return;
        };
        let depth = r.depth.saturating_add(1);
        let id = derived_id("verify", root, offset);
        let mut v = Self::blank(
            &id,
            WorkKind::Review,
            &format!("Verify holdout scenarios: {pr}")
                .chars()
                .take(200)
                .collect::<String>(),
        );
        v.review = Some(ReviewSpec {
            pass: ReviewPass::Verify,
            tier,
            pr: pr.clone(),
        });
        v.verify = Some(VerifySpec {
            head: head.clone(),
            scenarios: at,
        });
        v.parent = Some(root.clone());
        v.root = root.clone();
        v.depth = depth;
        v.accepted = true;
        self.new_item(v);
        if let Some(r) = self.items.get_mut(root) {
            r.holdout_results = Some(HoldoutResults {
                review: id,
                pr,
                head,
                scenarios: at,
                results: BTreeMap::new(),
            });
        }
    }

    /// Folds `scenario_result`: the verify holder's result for one scenario
    /// on the head its item was opened for. A failed scenario opens a fix
    /// under the root that names the scenario and never carries its text.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn scenario_result(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        attempt: u32,
        head: &str,
        scenario: &str,
        result: ScenarioResult,
        note: &str,
        url: &str,
    ) -> Result<(), Reject> {
        self.agent_holder(item, attempt, rec)?;
        let (spec, root) = self.review_of(item)?;
        let Some(verify) = self.item(item)?.verify.clone() else {
            return Err(Reject::NotReview);
        };
        if head.is_empty() || scenario.is_empty() {
            return Err(Reject::MissingField);
        }
        if head.len() > MAX_HEAD
            || scenario.len() > MAX_HOLDOUT_NAME
            || note.len() > MAX_HOLDOUT_NOTE
            || url.len() > MAX_CHECK_URL
        {
            return Err(Reject::TooLong);
        }
        self.check_review_current(&root, &spec)?;
        if head != verify.head {
            return Err(Reject::StaleHead);
        }
        if !self
            .holdouts_for(&root)
            .is_some_and(|h| h.at == verify.scenarios && h.names.iter().any(|n| n == scenario))
        {
            return Err(Reject::BadScenario);
        }
        let results = self
            .item(&root)?
            .holdout_results
            .as_ref()
            .filter(|r| r.review == *item)
            .ok_or(Reject::NotReview)?;
        if results.results.contains_key(scenario) {
            return Err(Reject::Duplicate);
        }
        if result == ScenarioResult::Failed {
            self.holdout_fix(offset, &root, scenario)?;
        }
        if let Some(r) = self
            .items
            .get_mut(&root)
            .and_then(|r| r.holdout_results.as_mut())
        {
            r.results
                .insert(scenario.to_owned(), HoldoutOutcome { result, at: offset });
        }
        Ok(())
    }

    /// The fix a failed scenario asks for: a child of the root, paid from its
    /// budget like a review's fix, that lands in the same request. Its title
    /// names the scenario and nothing else is attached, so its author never
    /// reads the holdout.
    fn holdout_fix(&mut self, offset: u64, root: &ItemId, scenario: &str) -> Result<(), Reject> {
        let r = self.item(root)?;
        let (depth, tier) = (r.depth.saturating_add(1), r.tier);
        let b = self.budgets.get_mut(root).ok_or(Reject::UnknownItem)?;
        let refused = if depth > b.max_depth {
            Some(Reject::TooDeep)
        } else if b.items_left == 0 || b.cost_left_micros == 0 {
            Some(Reject::OverBudget)
        } else {
            b.items_left -= 1;
            None
        };
        if let Some(why) = refused {
            self.flag_over_budget(root);
            return Err(why);
        }
        let id = derived_id("holdout-fix", root, offset);
        let title: String = format!("Fix: holdout scenario \"{scenario}\" failed")
            .chars()
            .take(crate::work::MAX_FINDING_TITLE)
            .collect();
        let mut fix = Self::blank(&id, WorkKind::Fix, &title);
        fix.parent = Some(root.clone());
        fix.root = root.clone();
        fix.depth = depth;
        fix.accepted = true;
        fix.tier = tier;
        // Like a review's fix: it lands in the request and blocks a merge
        // verdict while open. No context entry points at the result.
        fix.finding = Some(offset);
        self.new_item(fix);
        Ok(())
    }

    /// Whether the verify item `item` has a result for every scenario it runs.
    pub(super) fn verify_complete(&self, item: &ItemId) -> bool {
        let Some(it) = self.items.get(item) else {
            return false;
        };
        let (Some(v), Some(root)) = (&it.verify, &it.parent) else {
            return true;
        };
        let Some(r) = self
            .items
            .get(root)
            .and_then(|r| r.holdout_results.as_ref())
            .filter(|r| r.review == *item)
        else {
            return false;
        };
        self.holdouts_for(root)
            .filter(|h| h.at == v.scenarios)
            .is_some_and(|h| h.names.iter().all(|n| r.results.contains_key(n)))
    }
}
