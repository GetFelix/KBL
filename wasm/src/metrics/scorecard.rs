//! The factory scorecard: five measures over the fixes merged in a window, each with its raw
//! count, a 95% interval and a floor of [`MIN_MERGED`] merged fixes under which no rate is
//! given. By lane and by the models that claimed work on the fix, never by agent or person.
//! See docs/flow-metrics.md#scorecard.

use std::collections::{BTreeMap, BTreeSet};

use kbl_core::names::ItemId;
use kbl_core::work::{MainState, WorkKind, WorkLogged, WorkRecord};
use kbl_core::work_fold::{Closure, Item, State};
use serde_json::{Value, json};

use super::{DAY_MS, MAX_DAYS, Metrics, pct};

/// The merged fixes a rate needs behind it.
const MIN_MERGED: usize = 20;
/// How long after its merge a fix can still count as an escaped defect.
const ESCAPE_MS: u64 = 14 * DAY_MS;
/// Bootstrap resamples, and the seed that makes the same log give the same interval.
const RESAMPLES: usize = 1000;
const SEED: u64 = 0x5c0e_ca2d;

/// One merged fix, summed over its tree.
struct Fix {
    merged_ms: u64,
    touches: u64,
    wait_ms: u64,
    cost_micros: u64,
    unpriced: bool,
    escaped: bool,
    lane: String,
    models: BTreeSet<String>,
}

/// A fix root: its own root, or one filed directly under a feature.
fn is_fix_root(state: &State, it: &Item) -> bool {
    it.work == WorkKind::Fix
        && it
            .parent
            .as_ref()
            .is_none_or(|p| state.features.contains_key(p))
}

/// splitmix64.
fn next(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *seed;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The mean of `v` with the 95% percentile bootstrap interval of the mean.
fn mean(v: &[u64]) -> Value {
    let n = v.len();
    let of = |sum: u128| sum as f64 / n as f64;
    let mut seed = SEED;
    let mut means: Vec<f64> = (0..RESAMPLES)
        .map(|_| {
            of((0..n)
                .map(|_| {
                    let at = (u128::from(next(&mut seed)) * n as u128) >> 64;
                    u128::from(v[at as usize])
                })
                .sum())
        })
        .collect();
    means.sort_by(f64::total_cmp);
    json!({
        "value": of(v.iter().map(|&x| u128::from(x)).sum()),
        "lo": means[RESAMPLES * 25 / 1000],
        "hi": means[RESAMPLES * 975 / 1000 - 1],
    })
}

/// The share `k` of `n` with its Wilson 95% interval.
fn wilson(k: usize, n: usize) -> Value {
    const Z: f64 = 1.959_964;
    let (n, p) = (n as f64, k as f64 / n as f64);
    let scale = 1.0 + Z * Z / n;
    let centre = (p + Z * Z / (2.0 * n)) / scale;
    let half = Z * (p * (1.0 - p) / n + Z * Z / (4.0 * n * n)).sqrt() / scale;
    json!({ "value": p, "lo": (centre - half).max(0.0), "hi": (centre + half).min(1.0) })
}

/// The figures for one group of merged fixes. Counts are always given; a rate is null until
/// the group holds [`MIN_MERGED`].
fn cell(fixes: &[&Fix], now_ms: u64, days: u32) -> Value {
    let n = fixes.len();
    let enough = n >= MIN_MERGED;
    let touches: Vec<u64> = fixes.iter().map(|f| f.touches).collect();
    let costs: Vec<u64> = fixes.iter().map(|f| f.cost_micros).collect();
    let mut waits: Vec<u64> = fixes.iter().map(|f| f.wait_ms).collect();
    let mut sorted_costs = costs.clone();
    waits.sort_unstable();
    sorted_costs.sort_unstable();
    let escaped = fixes.iter().filter(|f| f.escaped).count();
    let rate = |v: Value| if enough { v } else { Value::Null };
    let per_day = enough.then(|| {
        // Merges on each 24 h step back from the window's end.
        let mut per = vec![0u64; days as usize];
        for f in fixes {
            let back = (now_ms - f.merged_ms) / DAY_MS;
            per[(back as usize).min(days as usize - 1)] += 1;
        }
        mean(&per)
    });
    json!({
        "merged": n,
        "per_day": per_day,
        "touches": touches.iter().sum::<u64>(),
        "touches_per_fix": rate(if enough { mean(&touches) } else { Value::Null }),
        "wait_p50_ms": rate(json!(pct(&waits, 50))),
        "wait_p85_ms": rate(json!(pct(&waits, 85))),
        "escaped": escaped,
        "escaped_share": rate(if enough { wilson(escaped, n) } else { Value::Null }),
        "inside_14_days": fixes.iter().filter(|f| now_ms - f.merged_ms < ESCAPE_MS).count(),
        "cost_micros": costs.iter().fold(0u64, |a, &c| a.saturating_add(c)),
        "cost_is_a_floor": fixes.iter().any(|f| f.unpriced),
        "cost_median_micros": rate(json!(pct(&sorted_costs, 50))),
        "cost_p85_micros": rate(json!(pct(&sorted_costs, 85))),
        "cost_mean_micros": rate(if enough { mean(&costs) } else { Value::Null }),
    })
}

impl Metrics {
    /// Keeps what the scorecard needs that the state does not: when a fix first merged, the
    /// first sign after it of an escaped defect, and the models that claimed work on an item.
    pub(super) fn follow(&mut self, state: &State, rec: &WorkLogged) {
        if let WorkRecord::MainStatus {
            source,
            repo,
            state: MainState::Red,
            ..
        } = &rec.record
        {
            // A `fix_main` opened by this record with one suspect blames that merge.
            let fix = state
                .mains
                .iter()
                .find(|m| m.source == *source && m.repo == *repo)
                .and_then(|m| m.fix.as_ref());
            let Some(fix) = fix else { return };
            if !self.main_fixes.insert(fix.clone()) {
                return;
            }
            let failure = state.items.get(fix).and_then(|i| i.fix_main.as_ref());
            if let Some([only]) = failure.map(|f| f.suspects.as_slice())
                && let Some(f) = self.facts.get_mut(only)
                && f.merged_ms.is_some()
            {
                f.escaped_ms.get_or_insert(rec.at_ms);
            }
            return;
        }
        let Some(id) = rec.record.item() else { return };
        let Some(it) = state.items.get(id) else {
            return;
        };
        let f = self.facts.entry(id.clone()).or_default();
        match &rec.record {
            WorkRecord::Claimed { .. } => {
                if let Some(m) = state.workers.get(&rec.by).and_then(|w| w.model.as_ref()) {
                    f.models.insert(m.clone());
                }
            }
            WorkRecord::Reopened { .. }
            | WorkRecord::Reverted { .. }
            | WorkRecord::RolledBack { .. }
                if f.merged_ms.is_some() =>
            {
                f.escaped_ms.get_or_insert(rec.at_ms);
            }
            _ => {}
        }
        if it.closed == Some(Closure::Merged) {
            f.merged_ms.get_or_insert(rec.at_ms);
        } else if it.closed.is_none() && it.merge_marked.is_some() {
            // A person said it merged and upstream shows it did not.
            f.merged_ms = None;
            f.escaped_ms = None;
        }
    }

    fn fix(&self, state: &State, root: &ItemId, merged_ms: u64) -> Fix {
        let it = &state.items[root];
        let lane = it
            .lane_at_merge
            .as_ref()
            .filter(|l| l.rules.is_some())
            .and_then(|l| serde_json::to_value(l.lane).ok())
            .and_then(|v| v.as_str().map(str::to_owned));
        let escaped_ms = self.facts.get(root).and_then(|f| f.escaped_ms);
        let mut fix = Fix {
            merged_ms,
            touches: 0,
            wait_ms: 0,
            cost_micros: 0,
            unpriced: false,
            escaped: escaped_ms.is_some_and(|t| t.saturating_sub(merged_ms) <= ESCAPE_MS),
            lane: lane.unwrap_or_else(|| "no lane".into()),
            models: BTreeSet::new(),
        };
        let mut stack: Vec<&ItemId> = vec![root];
        while let Some(id) = stack.pop() {
            let Some(it) = state.items.get(id) else {
                continue;
            };
            stack.extend(it.children.iter());
            fix.cost_micros = fix.cost_micros.saturating_add(it.cost_micros);
            fix.unpriced |= it.usage.values().any(|u| u.unpriced);
            if let Some(f) = self.facts.get(id) {
                fix.touches += f.touches;
                fix.wait_ms = fix.wait_ms.saturating_add(f.wait_ms);
                fix.models.extend(f.models.iter().cloned());
            }
        }
        if fix.models.is_empty() {
            fix.models.insert("unknown model".into());
        }
        fix
    }

    /// The scorecard over the `days` before `now_ms`, or before the newest record when the
    /// clock is behind it.
    pub(crate) fn scorecard(&self, state: &State, now_ms: u64, days: u32) -> Value {
        let clock_behind = now_ms < self.latest_ms;
        let now_ms = now_ms.max(self.latest_ms);
        let days = days.clamp(1, MAX_DAYS);
        let from = now_ms.saturating_sub(u64::from(days) * DAY_MS);
        let fixes: Vec<Fix> = self
            .facts
            .iter()
            .filter_map(|(id, f)| {
                let at = f.merged_ms?;
                let it = state.items.get(id)?;
                (at > from && at <= now_ms && is_fix_root(state, it))
                    .then(|| self.fix(state, id, at))
            })
            .collect();

        let all: Vec<&Fix> = fixes.iter().collect();
        let mut lanes: BTreeMap<&str, Vec<&Fix>> = BTreeMap::new();
        let mut models: BTreeMap<&str, Vec<&Fix>> = BTreeMap::new();
        for f in &fixes {
            lanes.entry(&f.lane).or_default().push(f);
            for m in &f.models {
                models.entry(m).or_default().push(f);
            }
        }
        let row = |key: &str, name: &str, group: &[&Fix]| {
            let mut c = cell(group, now_ms, days);
            c[key] = json!(name);
            c
        };
        json!({
            "days": days,
            "from_ms": from,
            "to_ms": now_ms,
            "clock_behind": clock_behind,
            "min_merged": MIN_MERGED,
            "overall": cell(&all, now_ms, days),
            "by_lane": lanes.iter().map(|(n, g)| row("lane", n, g)).collect::<Vec<_>>(),
            "by_model": models.iter().map(|(n, g)| {
                let mut c = row("model", n, g);
                c["also_under_another"] =
                    json!(g.iter().filter(|f| f.models.len() > 1).count());
                c
            }).collect::<Vec<_>>(),
        })
    }
}
