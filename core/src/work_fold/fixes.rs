//! Fixes a person asks for (format 64), and a red default branch whose
//! failing jobs change. A failed check opens fix work on its own only while
//! the team's automatic tries last and the failure is the request's own; a
//! person may ask for a fix whatever became of those. One fix is open at a
//! time, and a `fix_check` is paid from the root's budget like any other.

use super::{
    Budget, CheckFailure, Item, MainBranch, MainFailure, NeedsYou, Reject, State, check_log_entry,
    derived_id, fix_main_id, main_log_entry,
};
use crate::names::{ItemId, Key};
use crate::work::{
    Actor, FORMAT_V64, MAX_CHECK_NAME, MAX_FAILED_JOBS, MainState, PrPhase, Target, WorkKind,
    WorkLogged,
};

/// The context entry that points a fix at the note a person asked for it with.
fn asked_entry() -> Key {
    Key::new("asked").expect("a valid key")
}

/// Whether a record's failed jobs are within bounds, each named.
pub(super) fn jobs_ok(jobs: &[String]) -> Result<(), Reject> {
    if jobs.len() > MAX_FAILED_JOBS {
        return Err(Reject::LimitReached);
    }
    if jobs.iter().any(String::is_empty) {
        return Err(Reject::MissingField);
    }
    if jobs.iter().any(|j| j.len() > MAX_CHECK_NAME) {
        return Err(Reject::TooLong);
    }
    Ok(())
}

impl State {
    /// Whether an open fix stopped for want of tries, so no agent will take
    /// it until a person hands it out again.
    pub fn fix_stopped(&self, fix: &ItemId) -> bool {
        self.needs_you(fix) == Some(NeedsYou::TriesUsed)
    }

    /// The root a person's ask on `item` is about: a `fix_check` stands for
    /// the root whose request it fixes.
    pub fn fix_root<'a>(&'a self, item: &'a ItemId) -> &'a ItemId {
        match self.items.get(item) {
            Some(i) if i.fix_check.is_some() => &i.root,
            _ => item,
        }
    }

    /// Whether a person may ask for a fix of `root`'s failed check: its open
    /// request is red, and no fix for the check is open that an agent has or
    /// could take.
    pub fn may_ask_fix(&self, root: &ItemId) -> bool {
        self.format() >= FORMAT_V64
            && self.items.get(root).is_some_and(|r| {
                r.closed.is_none()
                    && r.pr_status
                        .as_ref()
                        .is_some_and(|s| s.phase == PrPhase::Open && s.failing.is_some())
            })
            && self
                .open_check_fix(root)
                .is_none_or(|f| self.fix_stopped(&f.id))
    }

    /// The same for a repo's default branch.
    pub fn may_ask_main_fix(&self, main: &MainBranch) -> bool {
        self.format() >= FORMAT_V64
            && main.state == MainState::Red
            && self
                .open_fix_main(main)
                .is_none_or(|f| self.fix_stopped(&f.id))
    }

    /// The default branch a `main_status` reported for `target`.
    pub fn main_of(&self, target: &Target) -> Option<&MainBranch> {
        self.mains
            .iter()
            .find(|m| m.source == target.source && m.repo == target.repo)
    }

    /// A ready `fix_check` under `root` for `failure`, not yet in the state.
    pub(super) fn blank_fix_check(
        id: &ItemId,
        root: &ItemId,
        depth: u8,
        tier: Option<u8>,
        failure: &CheckFailure,
    ) -> Item {
        let title: String = format!("Fix check {}: {}", failure.check, failure.pr)
            .chars()
            .take(200)
            .collect();
        let mut f = Self::blank(id, WorkKind::FixCheck, &title);
        f.parent = Some(root.clone());
        f.root = root.clone();
        f.depth = depth;
        f.accepted = true;
        f.tier = tier;
        f.fix_check = Some(failure.clone());
        f
    }

    /// Folds `fix_asked`. The fix is for the check the request fails now. It
    /// carries the last failure recorded for that check, with its log; with
    /// none recorded it carries the check's name and link alone. Every check
    /// runs before the first change.
    pub(super) fn fix_asked(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        noted: bool,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        let root = self.fix_root(item).clone();
        let r = self.item(&root)?;
        if r.closed.is_some() {
            return Err(Reject::Closed);
        }
        let status = r
            .pr_status
            .as_ref()
            .filter(|s| s.phase == PrPhase::Open)
            .ok_or(Reject::NotFailing)?;
        let failing = status.failing.as_ref().ok_or(Reject::NotFailing)?;
        if self.open_check_fix(&root).is_some() {
            return Err(Reject::NoChange);
        }
        let known = r
            .check_failures
            .iter()
            .rposition(|f| f.pr == status.pr && f.check == failing.name);
        let mut failure = match known.and_then(|i| r.check_failures.get(i)) {
            Some(f) => f.clone(),
            None => CheckFailure {
                pr: status.pr.clone(),
                check: failing.name.clone(),
                url: failing.url.clone(),
                head: r
                    .evidence
                    .as_ref()
                    .filter(|e| e.pr == status.pr)
                    .map(|e| e.head.clone())
                    .unwrap_or_default(),
                offset,
                fix: None,
                semantic_conflict: false,
                inherited: None,
                flipped: false,
                flips: 0,
                jobs: Vec::new(),
                asked: None,
            },
        };
        failure.fix = None;
        failure.asked = None;
        let (depth, tier) = (r.depth.saturating_add(1), r.tier);
        let budget = self.budgets.get_mut(&root).ok_or(Reject::OverBudget)?;
        if depth > budget.max_depth {
            return Err(Reject::TooDeep);
        }
        if budget.items_left == 0 || budget.cost_left_micros == 0 {
            return Err(Reject::OverBudget);
        }
        budget.items_left -= 1;
        let id = derived_id("fix_asked", &root, offset);
        let mut f = Self::blank_fix_check(&id, &root, depth, tier, &failure);
        if known.is_some() {
            f.context.insert(check_log_entry(), failure.offset);
        }
        if noted {
            f.context.insert(asked_entry(), offset);
        }
        self.new_item(f);
        if let Some(f) = known.and_then(|i| self.items.get_mut(&root)?.check_failures.get_mut(i)) {
            f.asked = Some(id);
        }
        Ok(())
    }

    /// Folds `main_fix_asked`.
    pub(super) fn main_fix_asked(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        target: &Target,
        noted: bool,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        let i = self
            .mains
            .iter()
            .position(|m| {
                m.source == target.source && m.repo == target.repo && m.state == MainState::Red
            })
            .ok_or(Reject::NotFailing)?;
        if self.open_fix_main(&self.mains[i]).is_some() {
            return Err(Reject::NoChange);
        }
        self.replace_main_fix(i, offset, noted.then_some(offset));
        Ok(())
    }

    /// Keeps a red default branch's failing jobs current: a `main_status`
    /// that is red again with other jobs. The open `fix_main` stands; with
    /// none open, a job that did not fail before opens one.
    pub(super) fn main_still_red(
        &mut self,
        offset: u64,
        i: usize,
        head: &str,
        [check, url]: [Option<&String>; 2],
        jobs: &[String],
    ) -> Result<(), Reject> {
        let m = &mut self.mains[i];
        // A red from before the jobs were named says nothing about which are new.
        let more = !m.jobs.is_empty() && jobs.iter().any(|j| !m.jobs.contains(j));
        m.head = head.to_owned();
        m.check = check.cloned();
        m.url = url.cloned();
        m.jobs = jobs.to_vec();
        m.log_at = Some(offset);
        if more && self.open_fix_main(&self.mains[i]).is_none() {
            self.replace_main_fix(i, offset, None);
        }
        Ok(())
    }

    /// Opens a `fix_main` for a branch that stayed red after its last one
    /// closed. The requests that waited on that one wait on the new one.
    fn replace_main_fix(&mut self, i: usize, offset: u64, asked: Option<u64>) {
        let m = &self.mains[i];
        let was = m.fix.clone();
        let id = fix_main_id(&m.source, &m.repo, &m.head, offset);
        self.open_main_fix(i, id.clone(), asked);
        let Some(was) = was else {
            return;
        };
        for f in self
            .items
            .values_mut()
            .flat_map(|it| it.check_failures.iter_mut())
            .filter(|f| f.inherited.as_ref() == Some(&was))
        {
            f.inherited = Some(id.clone());
        }
    }

    /// Opens the `fix_main` `id` for the red default branch at `i`, with its
    /// own budget. `asked` is the record that holds a person's note for it.
    pub(super) fn open_main_fix(&mut self, i: usize, id: ItemId, asked: Option<u64>) {
        let m = &mut self.mains[i];
        m.fix = Some(id.clone());
        let check = m.check.clone().unwrap_or_default();
        let failure = MainFailure {
            source: m.source.clone(),
            repo: m.repo.clone(),
            head: m.head.clone(),
            check: check.clone(),
            url: m.url.clone().unwrap_or_default(),
            offset: m.log_at.unwrap_or(m.since),
            suspects: m.merged.iter().map(|x| x.item.clone()).collect(),
        };
        let title: String = format!("Fix main: {check} on {}", m.repo)
            .chars()
            .take(200)
            .collect();
        let mut f = Self::blank(&id, WorkKind::FixMain, &title);
        f.accepted = true;
        // A red default branch holds every merge back: the first tier.
        f.tier = Some(0);
        f.target = Some(Target {
            source: failure.source.clone(),
            repo: failure.repo.clone(),
        });
        f.context.insert(main_log_entry(), failure.offset);
        if let Some(at) = asked {
            f.context.insert(asked_entry(), at);
        }
        f.fix_main = Some(failure);
        self.budgets.insert(id, Budget::for_new_root());
        self.new_item(f);
    }
}
