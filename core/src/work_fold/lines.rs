//! Stopping the line (format 56). When a repo's default branch is broken,
//! new work that would push to it only adds red branches to CI and the review
//! pile. A person stops the repo's line, or a red default branch stops it for
//! a repo that opted in; claims of work that would push to the repo wait until
//! a person restarts it. A stop withholds work and never closes or changes
//! it: an item it holds stays Ready, and work an agent already holds is not
//! taken back.

use serde::{Deserialize, Serialize};

use super::{Reject, State};
use crate::names::ItemId;
use crate::work::{
    Actor, MAX_LINE_HISTORY, MAX_LINE_REASON, MAX_MAIN_REPOS, MAX_PR_REF, PrPhase, Target,
    WorkKind, WorkLogged,
};

/// What stopped a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineCause {
    /// A person, with `line_stopped`.
    Person,
    /// The default branch went red on a repo with `on_main_red`.
    MainRed,
    /// An auto-merged request was reverted, rolled back or turned the
    /// default branch red, and auto-merge turned itself off. Format 57.
    KillSwitch,
}

/// A line's current stop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineStop {
    pub cause: LineCause,
    pub reason: String,
    /// The offset of the record that stopped it: the `line_stopped`, or the
    /// red `main_status`.
    pub at: u64,
    pub at_ms: u64,
    /// The item that fixes the cause: a person's pick, or the `fix_main` the
    /// red opened or found. It and its tree are never held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<ItemId>,
}

/// A stop that a person ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineStint {
    pub cause: LineCause,
    pub at_ms: u64,
    pub restarted_ms: u64,
    pub why: String,
}

/// A repo's line: whether a red default branch stops it, its stop if it is
/// stopped, and its last ended stops, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub target: Target,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub on_main_red: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<LineStop>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<LineStint>,
}

fn target_ok(t: &Target) -> Result<(), Reject> {
    if t.source.is_empty() || t.repo.is_empty() {
        return Err(Reject::MissingField);
    }
    if t.source.len() > MAX_PR_REF || t.repo.len() > MAX_PR_REF {
        return Err(Reject::TooLong);
    }
    Ok(())
}

fn reason_ok(r: &str) -> Result<(), Reject> {
    if r.trim().is_empty() {
        return Err(Reject::MissingField);
    }
    if r.len() > MAX_LINE_REASON {
        return Err(Reject::TooLong);
    }
    Ok(())
}

impl State {
    /// A repo's line, if it has one.
    pub fn line(&self, target: &Target) -> Option<&Line> {
        self.lines.iter().find(|l| l.target == *target)
    }

    /// The index of `target`'s line, made if it has none yet.
    fn line_at(&mut self, target: &Target) -> Result<usize, Reject> {
        if let Some(i) = self.lines.iter().position(|l| l.target == *target) {
            return Ok(i);
        }
        if self.lines.len() >= MAX_MAIN_REPOS {
            return Err(Reject::LimitReached);
        }
        self.lines.push(Line {
            target: target.clone(),
            on_main_red: false,
            stop: None,
            history: Vec::new(),
        });
        Ok(self.lines.len() - 1)
    }

    /// Folds `line_stopped`. Every check runs before the first change.
    pub(super) fn line_stopped(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        target: &Target,
        reason: &str,
        fix: Option<&ItemId>,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        target_ok(target)?;
        reason_ok(reason)?;
        if let Some(f) = fix {
            let it = self.item(f)?;
            if it.closed.is_some() {
                return Err(Reject::Closed);
            }
        }
        if self.line(target).is_some_and(|l| l.stop.is_some()) {
            return Err(Reject::NoChange);
        }
        let i = self.line_at(target)?;
        self.lines[i].stop = Some(LineStop {
            cause: LineCause::Person,
            reason: reason.to_owned(),
            at: offset,
            at_ms: rec.at_ms,
            fix: fix.cloned(),
        });
        Ok(())
    }

    /// Folds `line_restarted`.
    pub(super) fn line_restarted(
        &mut self,
        rec: &WorkLogged,
        target: &Target,
        why: &str,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        target_ok(target)?;
        reason_ok(why)?;
        let Some(i) = self.lines.iter().position(|l| l.target == *target) else {
            return Err(Reject::NoChange);
        };
        let line = &mut self.lines[i];
        let Some(stop) = line.stop.take() else {
            return Err(Reject::NoChange);
        };
        line.history.push(LineStint {
            cause: stop.cause,
            at_ms: stop.at_ms,
            restarted_ms: rec.at_ms,
            why: why.to_owned(),
        });
        if line.history.len() > MAX_LINE_HISTORY {
            line.history.remove(0);
        }
        Ok(())
    }

    /// Folds `line_set`.
    pub(super) fn line_set(
        &mut self,
        rec: &WorkLogged,
        target: &Target,
        on_main_red: bool,
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Person {
            return Err(Reject::ActorNotAllowed);
        }
        target_ok(target)?;
        let now = self.line(target).is_some_and(|l| l.on_main_red);
        if now == on_main_red {
            return Err(Reject::NoChange);
        }
        let i = self.line_at(target)?;
        self.lines[i].on_main_red = on_main_red;
        Ok(())
    }

    /// A red default branch stops the line of a repo that opted in, naming
    /// the `fix_main` it opened or found. Part of folding the red
    /// `main_status`, so a replay gives the same stop.
    pub(super) fn line_on_red(
        &mut self,
        offset: u64,
        at_ms: u64,
        target: &Target,
        check: &str,
        fix: Option<ItemId>,
    ) {
        let Some(line) = self.lines.iter_mut().find(|l| l.target == *target) else {
            return;
        };
        if !line.on_main_red || line.stop.is_some() {
            return;
        }
        let reason: String = format!("The default branch is red on {check}.")
            .chars()
            .take(MAX_LINE_REASON)
            .collect();
        line.stop = Some(LineStop {
            cause: LineCause::MainRed,
            reason,
            at: offset,
            at_ms,
            fix,
        });
    }

    /// Stops `target`'s line for `cause` unless it is already stopped. Part
    /// of folding the record that caused it.
    pub(super) fn stop_line(
        &mut self,
        offset: u64,
        at_ms: u64,
        target: &Target,
        cause: LineCause,
        reason: String,
        fix: Option<ItemId>,
    ) {
        let Ok(i) = self.line_at(target) else {
            return;
        };
        let line = &mut self.lines[i];
        if line.stop.is_some() {
            return;
        }
        line.stop = Some(LineStop {
            cause,
            reason: reason.chars().take(MAX_LINE_REASON).collect(),
            at: offset,
            at_ms,
            fix,
        });
    }

    /// The stop that holds back a claim of `item`, if one does: the item is
    /// open, its root targets a stopped repo, and it is work that would push
    /// to that repo. The stop's fix and its tree, any `fix_main`, and a
    /// review's fix on a request already in review are never held, and a
    /// `fix_check` is held only when the stop is not the red branch's, whose
    /// failure the request's own branch fixes.
    pub fn line_holds(&self, item: &ItemId) -> Option<&LineStop> {
        let it = self.items.get(item)?;
        if it.closed.is_some() {
            return None;
        }
        let root = self.items.get(&it.root)?;
        let stop = self.line(root.target.as_ref()?)?.stop.as_ref()?;
        if let Some(f) = &stop.fix
            && (f == item || self.items.get(f).is_some_and(|f| f.root == it.root))
        {
            return None;
        }
        let pushes = match it.work {
            WorkKind::Fix | WorkKind::Test => {
                // A finding's fix lands on a request that is already open.
                let in_review = it.finding.is_some()
                    && root.pr_status.as_ref().is_some_and(|s| {
                        s.phase == PrPhase::Open && root.pr.as_deref() == Some(s.pr.as_str())
                    });
                !in_review
            }
            WorkKind::UpdateBranch | WorkKind::Rework | WorkKind::SpecUpdate => true,
            WorkKind::FixCheck => stop.cause != LineCause::MainRed,
            _ => false,
        };
        pushes.then_some(stop)
    }

    /// Open items a stopped `target`'s line holds back now.
    pub fn line_waiting(&self, target: &Target) -> usize {
        self.items
            .keys()
            .filter(|id| {
                self.line_holds(id).is_some()
                    && self
                        .items
                        .get(id)
                        .and_then(|i| self.items.get(&i.root))
                        .and_then(|r| r.target.as_ref())
                        == Some(target)
            })
            .count()
    }
}
