//! Usage reported on a claim's extension (format 41). The holder's usage
//! reaches the tracker with each extension as the whole so far, so a lost
//! extension loses nothing. The tracker logs it as `usage_reported` when it
//! rose, and the fold charges the rise against the root's budget then, so a
//! long attempt spends its root's budget as it goes and not only when it ends.
//! The report that ends the claim is charged only for the usage beyond what
//! its extensions reported, and its floor less what they charged.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Reject, State};
use crate::names::ItemId;
use crate::work::{Actor, Charge, PriceUnit, Usage, WorkLogged};

/// What the extensions of one claim reported and were charged. Format 41.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reported {
    /// The attempt the claim is on.
    pub attempt: u32,
    /// The highest count reported, per model and unit, since the claim or
    /// its last ask. A lower count than one already reported charges nothing.
    pub usage: BTreeMap<String, BTreeMap<PriceUnit, u64>>,
    /// What the reports charged since the last report that ended or paused
    /// the claim. That report's floor is less by it.
    #[serde(default)]
    pub charged_micros: u64,
    /// The offset and time of the last report.
    pub at: u64,
    pub at_ms: u64,
}

impl Reported {
    fn new(attempt: u32) -> Self {
        Reported {
            attempt,
            ..Reported::default()
        }
    }

    /// The part of `usage` above what was reported, one entry per model with
    /// any unit that rose. Never negative: a unit reported lower adds nothing.
    pub fn rise(&self, usage: &[Usage]) -> Vec<Usage> {
        let mut out = Vec::new();
        for u in usage {
            let was = self.usage.get(u.model());
            let over = |unit: PriceUnit, n: u64| {
                n.saturating_sub(was.and_then(|m| m.get(&unit)).copied().unwrap_or(0))
            };
            let rose = match u {
                Usage::Tokens {
                    model,
                    input,
                    output,
                    cache_read,
                    cache_write,
                } => Usage::Tokens {
                    model: model.clone(),
                    input: over(PriceUnit::Input, *input),
                    output: over(PriceUnit::Output, *output),
                    cache_read: over(PriceUnit::CacheRead, *cache_read),
                    cache_write: over(PriceUnit::CacheWrite, *cache_write),
                },
                Usage::Aic { model, milli } => Usage::Aic {
                    model: model.clone(),
                    milli: over(PriceUnit::Aic, *milli),
                },
            };
            if rose.amounts().iter().any(|(_, n)| *n > 0) {
                out.push(rose);
            }
        }
        out
    }

    /// Keeps the higher of each count.
    fn raise(&mut self, usage: &[Usage]) {
        for u in usage {
            let m = self.usage.entry(u.model().to_owned()).or_default();
            for (unit, n) in u.amounts().into_iter().filter(|(_, n)| *n > 0) {
                let was = m.entry(unit).or_default();
                *was = (*was).max(n);
            }
        }
    }
}

impl State {
    /// A `usage_reported`: only the tracker writes it, for the attempt the
    /// item is held on. The rise over the claim's last report is charged now,
    /// with no floor; the report that ends the claim pays the floor.
    pub(super) fn usage_reported(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        attempt: u32,
        usage: &[Usage],
    ) -> Result<(), Reject> {
        if rec.actor != Actor::Tracker {
            return Err(Reject::ActorNotAllowed);
        }
        self.check_usage(usage, rec.at_ms)?;
        let it = self.item(item)?;
        let hold = it.hold.as_ref().ok_or(Reject::NotHeld)?;
        if hold.attempt != attempt {
            return Err(Reject::WrongAttempt);
        }
        let root = it.root.clone();
        let mut reported = it
            .reported
            .clone()
            .filter(|r| r.attempt == attempt)
            .unwrap_or_else(|| Reported::new(attempt));
        let rise = reported.rise(usage);
        let charged = self.charge_usage(item, &root, &rise, 0, rec.at_ms);
        reported.raise(usage);
        reported.charged_micros = reported.charged_micros.saturating_add(charged);
        reported.at = offset;
        reported.at_ms = rec.at_ms;
        self.item_mut(item)?.reported = Some(reported);
        Ok(())
    }

    /// For a report that ends or pauses a claim whose extensions reported
    /// usage: the usage beyond what they reported, and the floor less what
    /// they charged. `None` when they reported nothing, so the report is
    /// charged as before. An ask starts the count again, since what follows
    /// it reports the usage since the ask; any other end keeps the counts, so
    /// a late report on the same claim is not charged twice either.
    pub(super) fn beyond_reported(
        &mut self,
        item: &ItemId,
        c: &Charge<'_>,
        asked: bool,
    ) -> Option<(Vec<Usage>, u64)> {
        let it = self.items.get_mut(item)?;
        let r = it.reported.as_mut().filter(|r| r.attempt == c.attempt)?;
        let rise = r.rise(c.usage);
        let floor = c.floor_micros.saturating_sub(r.charged_micros);
        r.raise(c.usage);
        r.charged_micros = 0;
        if asked {
            it.reported = None;
        }
        Some((rise, floor))
    }

    /// Whether `root`'s cost budget is spent.
    pub fn cost_spent(&self, root: &ItemId) -> bool {
        self.budgets
            .get(root)
            .is_some_and(|b| b.cost_left_micros == 0)
    }

    /// Whether `usage`, reported on `attempt` of `item`, rose over what the
    /// claim's extensions reported, and when the last report was logged.
    pub fn usage_rises(&self, item: &ItemId, attempt: u32, usage: &[Usage]) -> (bool, Option<u64>) {
        let Some(it) = self.items.get(item) else {
            return (false, None);
        };
        match it.reported.as_ref().filter(|r| r.attempt == attempt) {
            Some(r) => (!r.rise(usage).is_empty(), Some(r.at_ms)),
            None => (
                usage
                    .iter()
                    .any(|u| u.amounts().iter().any(|(_, n)| *n > 0)),
                None,
            ),
        }
    }
}
