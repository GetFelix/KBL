//! Review checks (format 47). A person gives a repo named checks, each with
//! the paths it covers and what a reviewer should look for there. When ingest
//! records the paths a request's head changes, the fold opens one `check`
//! review under the root for each check those paths match: one reviewer for
//! one concern, briefed with the check's text and the paths that matched.
//! The request's open final review waits on each check review, so a request
//! does not reach its merge verdict before the checks it touched are read.
//! A check review's findings work like a first pass's: a fix goes to the
//! tree, a defer to a person.

use serde::{Deserialize, Serialize};

use super::{ChangesNote, Reject, State, cut_chars, derived_id, lanes::glob_matches};
use crate::names::ItemId;
use crate::overlap::normalise;
use crate::work::{
    Actor, MAX_CHECK_REVIEWS_PER_REQUEST, MAX_CHECK_REVIEWS_PER_ROOT, MAX_LANE_GLOB,
    MAX_LANE_SCOPES, MAX_PR_REF, MAX_REVIEW_CHECK_GLOBS, MAX_REVIEW_CHECK_NAME,
    MAX_REVIEW_CHECK_TEXT, MAX_REVIEW_CHECKS, ReviewCheck, ReviewPass, ReviewSpec, Target,
    WorkKind, WorkLogged, valid_review_tier,
};

/// Most matched paths a check review lists in its brief.
pub const MAX_CHECK_PATHS: usize = 20;

/// A repo's review checks, globs normalised, and the offset of the
/// `review_checks_set` that set them, which is their version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewChecks {
    pub target: Target,
    pub checks: Vec<ReviewCheck>,
    pub version: u64,
}

/// On a `check` review: the check it reads for, as it stood when the review
/// opened, and the request's changed paths that matched it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckBrief {
    pub name: String,
    pub text: String,
    /// The first matched paths, at most [`MAX_CHECK_PATHS`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// How many paths matched in all. Upstream cut the list when the
    /// request's changes were truncated, and then every check applies.
    pub matched: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
    /// The version of the repo's checks it was opened from.
    pub version: u64,
}

/// The review checks a `review_checks_set` for `target` would keep, checked
/// as the fold checks them: bounds, names, text, tiers and globs. A policy
/// replay judges a candidate with the same checks.
pub fn check_review_checks(
    target: &Target,
    checks: &[ReviewCheck],
) -> Result<Vec<ReviewCheck>, Reject> {
    if target.source.is_empty() || target.repo.is_empty() {
        return Err(Reject::MissingField);
    }
    if target.source.len() > MAX_PR_REF || target.repo.len() > MAX_PR_REF {
        return Err(Reject::TooLong);
    }
    if checks.len() > MAX_REVIEW_CHECKS
        || checks
            .iter()
            .any(|c| c.paths.len() > MAX_REVIEW_CHECK_GLOBS)
    {
        return Err(Reject::LimitReached);
    }
    if checks.iter().any(|c| {
        c.name.len() > MAX_REVIEW_CHECK_NAME
            || c.text.len() > MAX_REVIEW_CHECK_TEXT
            || c.paths.iter().any(|g| g.len() > MAX_LANE_GLOB)
    }) {
        return Err(Reject::TooLong);
    }
    let mut kept: Vec<ReviewCheck> = Vec::with_capacity(checks.len());
    for c in checks {
        let name = c.name.trim();
        if name.is_empty()
            || name.chars().any(char::is_control)
            || c.text.trim().is_empty()
            || c.paths.is_empty()
            || c.tier.as_deref().is_some_and(|t| !valid_review_tier(t))
            || kept.iter().any(|k| k.name == name)
        {
            return Err(Reject::BadReviewCheck);
        }
        let mut paths = Vec::with_capacity(c.paths.len());
        for g in &c.paths {
            paths.push(normalise(g.trim()).ok_or(Reject::BadReviewCheck)?);
        }
        kept.push(ReviewCheck {
            name: name.to_owned(),
            paths,
            tier: c.tier.clone(),
            text: c.text.clone(),
        });
    }
    Ok(kept)
}

/// The changed paths of `changes` that `check` covers, or None when it
/// covers none. Truncated changes match every check, with the paths that
/// were kept, since the paths that were cut may be the ones it covers.
pub fn check_matches<'a>(check: &ReviewCheck, changes: &'a ChangesNote) -> Option<Vec<&'a String>> {
    let matched: Vec<&String> = changes
        .paths
        .iter()
        .filter(|p| check.paths.iter().any(|g| glob_matches(g, p)))
        .collect();
    (!matched.is_empty() || changes.truncated).then_some(matched)
}

impl State {
    /// The review checks for a repo, if a person set any.
    pub fn review_checks_for(&self, target: &Target) -> Option<&ReviewChecks> {
        self.review_checks.iter().find(|c| c.target == *target)
    }

    /// Folds `review_checks_set`: a person's review checks for one repo.
    /// Every check runs before the first change.
    pub(super) fn review_checks_set(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        target: &Target,
        checks: &[ReviewCheck],
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        let kept = check_review_checks(target, checks)?;
        let at = self.review_checks.iter().position(|c| c.target == *target);
        if kept.is_empty() {
            let Some(i) = at else {
                return Err(Reject::NoChange);
            };
            self.review_checks.remove(i);
            return Ok(());
        }
        let set = ReviewChecks {
            target: target.clone(),
            checks: kept,
            version: offset,
        };
        match at {
            Some(i) => self.review_checks[i] = set,
            None if self.review_checks.len() >= MAX_LANE_SCOPES => {
                return Err(Reject::LimitReached);
            }
            None => self.review_checks.push(set),
        }
        Ok(())
    }

    /// Opens the `check` reviews the root's recorded changes call for: one
    /// per check of its repo that a changed path matches, once per request
    /// and check, within the caps. Truncated changes match every check, since
    /// the paths that were cut may be the ones a check covers. A check with
    /// no tier of its own takes the request's final review's; with neither,
    /// it waits until the final review is proposed. The open final review
    /// waits on each review opened. Runs only from format 47.
    pub(super) fn open_check_reviews(&mut self, offset: u64, root: &ItemId) {
        if self.format() < crate::work::FORMAT_V47 {
            return;
        }
        let Some(r) = self.items.get(root) else {
            return;
        };
        if r.parent.is_some() || r.closed.is_some() {
            return;
        }
        let (Some(pr), Some(changes), Some(target)) =
            (r.pr.clone(), r.changes.clone(), r.target.clone())
        else {
            return;
        };
        if changes.pr != pr {
            return;
        }
        let Some(checks) = self.review_checks_for(&target).cloned() else {
            return;
        };
        let opened: Vec<(String, String)> = r
            .children
            .iter()
            .filter_map(|c| {
                let it = self.items.get(c)?;
                let spec = it.review.as_ref()?;
                let brief = it.check.as_ref()?;
                (spec.pass == ReviewPass::Check).then(|| (spec.pr.clone(), brief.name.clone()))
            })
            .collect();
        let mut for_request = opened.iter().filter(|(p, _)| *p == pr).count();
        let mut for_root = opened.len();
        let final_tier = r
            .children
            .iter()
            .rev()
            .filter_map(|c| self.items.get(c)?.review.as_ref())
            .find(|s| s.pass == ReviewPass::Final && s.pr == pr)
            .map(|s| s.tier.clone());
        let depth = r.depth.saturating_add(1);
        for check in &checks.checks {
            if for_request >= MAX_CHECK_REVIEWS_PER_REQUEST
                || for_root >= MAX_CHECK_REVIEWS_PER_ROOT
            {
                return;
            }
            if opened.iter().any(|(p, n)| *p == pr && *n == check.name) {
                continue;
            }
            let Some(matched) = check_matches(check, &changes) else {
                continue;
            };
            let Some(tier) = check.tier.clone().or_else(|| final_tier.clone()) else {
                continue;
            };
            let id = derived_id(&format!("check\n{}", check.name), root, offset);
            if self.items.contains_key(&id) {
                continue;
            }
            let mut it = Self::blank(
                &id,
                WorkKind::Review,
                &cut_chars(&format!("Review check {}: {pr}", check.name), 200),
            );
            it.review = Some(ReviewSpec {
                pass: ReviewPass::Check,
                tier,
                pr: pr.clone(),
            });
            it.check = Some(CheckBrief {
                name: check.name.clone(),
                text: check.text.clone(),
                paths: matched
                    .iter()
                    .take(MAX_CHECK_PATHS)
                    .map(|p| (*p).clone())
                    .collect(),
                matched: u32::try_from(matched.len()).unwrap_or(u32::MAX),
                truncated: changes.truncated,
                version: checks.version,
            });
            it.parent = Some(root.clone());
            it.root = root.clone();
            it.depth = depth;
            it.accepted = true;
            self.new_item(it);
            if let Some(last) = self.open_final_review(root, &pr) {
                self.add_edge((last, id));
            }
            for_request += 1;
            for_root += 1;
        }
    }

    /// The request's open final review waits on each of its check reviews
    /// still open, for a final review proposed after they opened.
    pub(super) fn final_waits_on_checks(&mut self, root: &ItemId, pr: &str) {
        let Some(last) = self.open_final_review(root, pr) else {
            return;
        };
        let Some(r) = self.items.get(root) else {
            return;
        };
        let open: Vec<ItemId> = r
            .children
            .iter()
            .filter(|c| {
                self.items.get(*c).is_some_and(|it| {
                    it.closed.is_none()
                        && it
                            .review
                            .as_ref()
                            .is_some_and(|s| s.pass == ReviewPass::Check && s.pr == pr)
                })
            })
            .cloned()
            .collect();
        for c in open {
            self.add_edge((last.clone(), c));
        }
    }
}
