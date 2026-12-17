//! Flake detection from history (format 48). A check that failed on a head
//! commit and then passed on that same commit changed its result with no
//! change to the code: a flip. The fold counts each repo's flips per check
//! from what ingest already reports (`check_failed`, then `check_evidence`
//! for the same head) and keeps the last few flipped heads. A check with
//! `FLAKE_SUSPECT_FLIPS` flips that is not on the team's flake list is a
//! suspect: the flake list route lists it for a person to add or to fix,
//! and a `fix_check` opened for it is told to re-run it once before it
//! changes code. Nothing is retried or quarantined on the fold's own say.

use serde::{Deserialize, Serialize};

use super::State;
use crate::names::ItemId;
use crate::work::{
    CheckResult, CheckRun, FLAKE_SUSPECT_FLIPS, FORMAT_V48, MAX_CHECK_FLIPS, MAX_FLIP_HEADS, Target,
};

/// One repo's flips of one check: how many head commits it failed and then
/// passed on, the latest `MAX_FLIP_HEADS` of them, and the offset of the
/// evidence that showed the latest flip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckFlips {
    pub target: Target,
    pub check: String,
    pub flips: u32,
    pub heads: Vec<String>,
    pub last: u64,
}

impl State {
    /// From format 48, marks each failure of `root`'s request `pr` on `head`
    /// that this evidence shows passed, and counts a flip for its check.
    /// One failure flips once.
    pub(super) fn note_flips(
        &mut self,
        offset: u64,
        root: &ItemId,
        pr: &str,
        head: &str,
        checks: &[CheckRun],
    ) {
        if self.format() < FORMAT_V48 {
            return;
        }
        let Some(r) = self.items.get_mut(root) else {
            return;
        };
        let mut flipped = Vec::new();
        for f in r
            .check_failures
            .iter_mut()
            .filter(|f| f.pr == pr && f.head == head && !f.flipped)
        {
            if checks
                .iter()
                .any(|c| c.name == f.check && c.result == CheckResult::Passed)
            {
                f.flipped = true;
                flipped.push(f.check.clone());
            }
        }
        let Some(target) = self.repo_of(root).cloned() else {
            return;
        };
        for check in flipped {
            self.count_flip(offset, &target, check, head);
        }
    }

    pub(super) fn count_flip(&mut self, offset: u64, target: &Target, check: String, head: &str) {
        let at = self
            .check_flips
            .iter()
            .position(|f| f.target == *target && f.check == check);
        let mut entry = match at {
            Some(i) => self.check_flips.remove(i),
            None => {
                if self.check_flips.len() >= MAX_CHECK_FLIPS {
                    // Kept in the order last flipped, so the first went
                    // longest without one.
                    self.check_flips.remove(0);
                }
                CheckFlips {
                    target: target.clone(),
                    check,
                    flips: 0,
                    heads: Vec::new(),
                    last: offset,
                }
            }
        };
        entry.flips = entry.flips.saturating_add(1);
        entry.heads.push(head.to_owned());
        if entry.heads.len() > MAX_FLIP_HEADS {
            entry.heads.remove(0);
        }
        entry.last = offset;
        self.check_flips.push(entry);
    }

    /// Whether `check` is on the team's flake list.
    fn listed_flake(&self, check: &str) -> bool {
        self.flakes.values().any(|f| f.check == check)
    }

    /// The flips of `check` in `target` when it is a flake suspect: at least
    /// `FLAKE_SUSPECT_FLIPS` of them and not on the flake list. 0 otherwise,
    /// and always before format 48.
    pub fn suspect_flips(&self, target: &Target, check: &str) -> u32 {
        if self.format() < FORMAT_V48 || self.listed_flake(check) {
            return 0;
        }
        self.check_flips
            .iter()
            .find(|f| f.target == *target && f.check == check)
            .map(|f| f.flips)
            .filter(|n| *n >= FLAKE_SUSPECT_FLIPS)
            .unwrap_or(0)
    }

    /// The flake suspects across repos, most recently flipped first.
    pub fn flake_suspects(&self) -> Vec<&CheckFlips> {
        self.check_flips
            .iter()
            .rev()
            .filter(|f| f.flips >= FLAKE_SUSPECT_FLIPS && !self.listed_flake(&f.check))
            .collect()
    }

    /// From format 48, a person taking `check` off the flake list says it
    /// is fixed, so its flips start over in every repo.
    pub(super) fn forget_flips(&mut self, check: &str) {
        if self.format() >= FORMAT_V48 {
            self.check_flips.retain(|f| f.check != check);
        }
    }
}
