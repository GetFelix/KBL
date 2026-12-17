//! Best of N (format 51). A person has an open fix root tried by up to four
//! contenders at once. The fold opens one contender item under the root for
//! each try, and a `select` review for a reviewer tier. Each contender is a
//! fix that pushes its own branch and opens no request, and no agent works
//! two of them. The select review waits until every contender has closed,
//! reads the branches the finished ones pushed and records which one the root
//! goes on from. The root waits on the select review; once it closes, the
//! root is claimed as any fix is, starting from the picked branch, and opens
//! the one request the usual reviews read.

use serde::{Deserialize, Serialize};

use super::{Closure, Reject, State, cut_chars, derived_id};
use crate::names::{ItemId, Key};
use crate::work::{
    Actor, MAX_CONTENDERS, MAX_VERDICT_WHY, MIN_CONTENDERS, ReviewPass, ReviewSpec, WorkKind,
    WorkLogged, valid_review_tier,
};

/// On a root tried by contenders: the one its select review picked, the
/// branch it pushed, why, and the `selected` record's offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub winner: ItemId,
    pub branch: String,
    pub why: String,
    /// The select review that picked it.
    pub review: ItemId,
    pub at: u64,
}

impl State {
    /// The contenders opened under `root`, in the order they were numbered.
    pub fn contenders_of(&self, root: &ItemId) -> Vec<&ItemId> {
        let Some(r) = self.items.get(root) else {
            return Vec::new();
        };
        let mut out: Vec<(u8, &ItemId)> = r
            .children
            .iter()
            .filter_map(|c| Some((self.items.get(c)?.contender?, c)))
            .collect();
        out.sort();
        out.into_iter().map(|(_, c)| c).collect()
    }

    /// Whether `item` is a select review that still waits on a contender.
    pub(super) fn select_waiting(&self, item: &ItemId) -> bool {
        let Some(it) = self.items.get(item) else {
            return false;
        };
        if !it
            .review
            .as_ref()
            .is_some_and(|s| s.pass == ReviewPass::Select)
        {
            return false;
        }
        let Some(root) = &it.parent else {
            return false;
        };
        self.contenders_of(root)
            .iter()
            .any(|c| self.items.get(*c).is_some_and(|c| c.closed.is_none()))
    }

    /// Whether `by` may not claim `item` because it worked another of the
    /// same root's contenders. Each contender is its own try.
    pub fn contender_kept_from(&self, item: &ItemId, by: &Key) -> bool {
        let Some(it) = self.items.get(item) else {
            return false;
        };
        if it.contender.is_none() {
            return false;
        }
        let Some(root) = &it.parent else {
            return false;
        };
        self.contenders_of(root)
            .into_iter()
            .filter(|c| *c != item)
            .any(|c| self.items.get(c).is_some_and(|o| o.workers.contains(by)))
    }

    /// Folds `contenders_set`: a person has the open fix root `item` tried
    /// `n` times, each try a contender, and a select review for `tier` picks
    /// one. Only a root nobody has started: no claim, no attempt, no request,
    /// no open child. The contenders and the review come out of the root's
    /// item budget like any child.
    pub(super) fn contenders_set(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        n: u8,
        tier: &str,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        if !(MIN_CONTENDERS..=MAX_CONTENDERS).contains(&n) || !valid_review_tier(tier) {
            return Err(Reject::MissingField);
        }
        let it = self.item(item)?;
        if it.parent.is_some() {
            return Err(Reject::NotARoot);
        }
        if it.closed.is_some() {
            return Err(Reject::Closed);
        }
        if it.work != WorkKind::Fix || !it.accepted {
            return Err(Reject::NotReady);
        }
        if !self.contenders_of(item).is_empty() {
            return Err(Reject::Duplicate);
        }
        if it.hold.is_some()
            || !it.paths.is_empty()
            || it.pending_fork.is_some()
            || it.pr.is_some()
            || !self.open_children(item).is_empty()
        {
            return Err(Reject::NotReady);
        }
        let (title, depth, tier_n, class, target) = (
            it.title.clone(),
            it.depth.saturating_add(1),
            it.tier,
            it.class.clone(),
            it.target.clone(),
        );
        let b = self.budgets.get_mut(item).ok_or(Reject::UnknownItem)?;
        let refused = if depth > b.max_depth {
            Some(Reject::TooDeep)
        } else if b.items_left < u32::from(n) + 1 || b.cost_left_micros == 0 {
            Some(Reject::OverBudget)
        } else {
            b.items_left -= u32::from(n) + 1;
            None
        };
        if let Some(why) = refused {
            self.flag_over_budget(item);
            return Err(why);
        }
        let select = derived_id("select", item, offset);
        let mut review = Self::blank(
            &select,
            WorkKind::Review,
            &cut_chars(&format!("Pick the best of {n}: {title}"), 200),
        );
        review.review = Some(ReviewSpec {
            pass: ReviewPass::Select,
            tier: tier.to_owned(),
            pr: String::new(),
        });
        review.parent = Some(item.clone());
        review.root = item.clone();
        review.depth = depth;
        review.accepted = true;
        for k in 1..=n {
            let id = derived_id(&format!("contender\n{k}"), item, offset);
            let mut c = Self::blank(
                &id,
                WorkKind::Fix,
                &cut_chars(&format!("Contender {k} of {n}: {title}"), 200),
            );
            c.contender = Some(k);
            c.parent = Some(item.clone());
            c.root = item.clone();
            c.depth = depth;
            c.accepted = true;
            c.tier = tier_n;
            c.class = class.clone();
            c.target = target.clone();
            self.new_item(c);
        }
        self.new_item(review);
        // The root goes on from the pick, so it waits for the review.
        self.add_edge((item.clone(), select));
        Ok(())
    }

    /// Folds `selected`: the holder of a select review picks `winner`, a
    /// contender of its root that finished with a branch. The root goes on
    /// from that branch. Once per review.
    pub(super) fn selected(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        attempt: u32,
        winner: &ItemId,
        why: &str,
    ) -> Result<(), Reject> {
        self.agent_holder(item, attempt, rec)?;
        if why.is_empty() {
            return Err(Reject::MissingField);
        }
        if why.len() > MAX_VERDICT_WHY {
            return Err(Reject::TooLong);
        }
        let it = self.item(item)?;
        if !it
            .review
            .as_ref()
            .is_some_and(|s| s.pass == ReviewPass::Select)
        {
            return Err(Reject::NotReview);
        }
        let root = it.parent.clone().ok_or(Reject::NotReview)?;
        let w = self.item(winner)?;
        let branch = match (&w.parent, w.contender, &w.closed, &w.branch) {
            (Some(p), Some(_), Some(Closure::Completed), Some(b)) if *p == root => b.clone(),
            _ => return Err(Reject::NotAContender),
        };
        let r = self.item_mut(&root)?;
        if r.selection.is_some() {
            return Err(Reject::NotAContender);
        }
        r.branch = Some(branch.clone());
        r.selection = Some(Selection {
            winner: winner.clone(),
            branch,
            why: why.to_owned(),
            review: item.clone(),
            at: offset,
        });
        Ok(())
    }

    /// Whether the select review `item` has recorded its pick, which it must
    /// before it finishes.
    pub(super) fn selection_given(&self, item: &ItemId) -> bool {
        let Some(root) = self.items.get(item).and_then(|i| i.parent.as_ref()) else {
            return false;
        };
        self.items
            .get(root)
            .and_then(|r| r.selection.as_ref())
            .is_some_and(|s| s.review == *item)
    }
}
