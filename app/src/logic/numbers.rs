//! The Metrics page's team numbers: flow, rework, cost and supervision folded from the log, and
//! trust in summaries read from the tracker. None is per person or per agent. Ported from
//! `dashboard/src/metrics.ts` (`metricsText`) and `dashboard/src/trust.ts`.

use serde::Deserialize;
use serde_json::Value;

use super::metrics::duration;
use super::{count, plural};
use crate::model::StageTime;

/// The windows the page offers, in days.
pub const WINDOWS: [u32; 3] = [7, 30, 90];

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct MetricsReport {
    pub days: u32,
    /// The log kept too few stage times to cover the whole window.
    pub partial: bool,
    /// The clock was behind the newest record, so the window ends at that record.
    pub clock_behind: bool,
    pub stages: Vec<StageTime>,
    pub throughput: Throughput,
    pub rework: Rework,
    pub cost: Cost,
    pub supervision: Supervision,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Throughput {
    pub done: usize,
    pub per_day: Vec<usize>,
    pub per_week: Vec<usize>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Rework {
    pub redos: usize,
    pub reopened: usize,
    pub failed_attempts: usize,
    pub redos_per_done: Option<f64>,
    pub reopened_per_done: Option<f64>,
    pub failed_attempts_per_done: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Cost {
    pub total_micros: f64,
    pub per_done_micros: Option<f64>,
    pub unattributed_micros: f64,
    pub by_model: Vec<ModelCost>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ModelCost {
    pub model: String,
    pub cost_micros: f64,
    pub per_done_micros: Option<f64>,
    pub unpriced: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Supervision {
    pub done: usize,
    pub touched: usize,
    pub touches: usize,
    pub touches_per_done: Option<f64>,
    pub touched_share_permille: Option<u32>,
    pub wait_on_person: crate::model::WaitOnPerson,
}

/// The fold's report, or None when it does not read as one.
pub fn parse_report(json: &str) -> Option<MetricsReport> {
    let v: Value = serde_json::from_str(json).ok()?;
    if !v.get("stages")?.is_array() || !v.get("throughput")?.get("per_day")?.is_array() {
        return None;
    }
    serde_json::from_value(v).ok()
}

/// Micro-dollars as the spend view writes them: `$1,234.50`, or four places under a cent.
pub fn dollars(micros: f64) -> String {
    if micros > 0.0 && micros < 10_000.0 {
        if micros < 100.0 {
            return "<$0.0001".into();
        }
        let s = format!("{:.4}", micros / 1e6);
        return format!("${}", s.trim_end_matches('0'));
    }
    let cents = (micros / 1e4).round() as i64;
    let sign = if cents < 0 { "-" } else { "" };
    let cents = cents.unsigned_abs();
    format!(
        "{sign}${}.{:02}",
        count((cents / 100) as usize),
        cents % 100
    )
}

pub fn money(micros: Option<f64>) -> String {
    micros.map_or_else(|| "—".into(), dollars)
}

/// A per-item average with one decimal, or a dash with nothing done.
pub fn per_item(x: Option<f64>) -> String {
    x.map_or_else(
        || "—".into(),
        |x| format!("{:.1}", (x * 10.0).round() / 10.0),
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub label: String,
    pub cells: Vec<String>,
}

fn row(label: impl Into<String>, cells: Vec<String>) -> Row {
    Row {
        label: label.into(),
        cells,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MetricsText {
    pub window: String,
    /// Said when nothing finished in the window, so every table is empty.
    pub empty: Option<String>,
    pub partial: Option<String>,
    pub clock_behind: Option<String>,
    pub done: String,
    pub stages: Vec<Row>,
    pub throughput: String,
    pub weeks: Vec<Row>,
    pub per_day: Vec<usize>,
    pub day_label: String,
    pub rework: Vec<Row>,
    pub cost: String,
    pub cost_rows: Vec<Row>,
    pub cost_note: Option<String>,
    pub supervision: Vec<Row>,
    /// The share of done items a person touched, as a whole percent, for the page's figure.
    pub touched_share: Option<u32>,
}

pub fn metrics_text(r: &MetricsReport) -> MetricsText {
    let window = if r.days == 1 {
        "the last day".to_string()
    } else {
        format!("the last {} days", r.days)
    };
    let done = r.throughput.done;
    let weeks = &r.throughput.per_week;
    let peak = r.throughput.per_day.iter().copied().max().unwrap_or(0);
    let unpriced = r.cost.by_model.iter().any(|m| m.unpriced);
    let stage = |s: &str| {
        super::metrics::stage_label_for(s)
            .map(str::to_string)
            .unwrap_or_else(|| s.to_string())
    };
    let note: Vec<String> = [
        (r.cost.unattributed_micros > 0.0).then(|| {
            format!(
                "{} was reported with no model, so it is in the total only.",
                money(Some(r.cost.unattributed_micros))
            )
        }),
        unpriced
            .then(|| "Some usage has no price yet, so the cost of those models is a floor.".into()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let sup = &r.supervision;
    MetricsText {
        empty: (done == 0).then(|| {
            format!("No items finished in {window}, so the per-item figures below are empty.")
        }),
        partial: r.partial.then(|| {
            "The log kept too few stage times to reach the start of this window, so the oldest are missing.".into()
        }),
        clock_behind: r.clock_behind.then(|| {
            "This device's clock is behind the newest records, so the window ends at the latest of them. Check the date and time on this device.".into()
        }),
        done: count(done),
        stages: r
            .stages
            .iter()
            .map(|s| {
                row(
                    stage(&s.stage),
                    vec![count(s.n as usize), duration(s.p50_ms), duration(s.p85_ms)],
                )
            })
            .collect(),
        throughput: format!("{} done in {window}", plural(done, "item", "items")),
        weeks: weeks
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let back = weeks.len() - 1 - i;
                let label = match back {
                    0 => "Latest 7 days".to_string(),
                    1 => "1 week earlier".to_string(),
                    b => format!("{b} weeks earlier"),
                };
                row(label, vec![count(*n)])
            })
            .collect(),
        per_day: r.throughput.per_day.clone(),
        day_label: format!(
            "Items done per day over {window}, oldest first; the busiest day had {}.",
            count(peak)
        ),
        rework: vec![
            row(
                "Redos",
                vec![count(r.rework.redos), per_item(r.rework.redos_per_done)],
            ),
            row(
                "Reopened",
                vec![count(r.rework.reopened), per_item(r.rework.reopened_per_done)],
            ),
            row(
                "Failed attempts",
                vec![
                    count(r.rework.failed_attempts),
                    per_item(r.rework.failed_attempts_per_done),
                ],
            ),
        ],
        cost: if done == 0 {
            "Nothing done to spread a cost over".into()
        } else {
            format!(
                "{} per done item ({} over {})",
                money(r.cost.per_done_micros),
                money(Some(r.cost.total_micros)),
                plural(done, "item", "items")
            )
        },
        cost_rows: r
            .cost
            .by_model
            .iter()
            .map(|m| {
                row(
                    m.model.clone(),
                    vec![money(Some(m.cost_micros)), money(m.per_done_micros)],
                )
            })
            .collect(),
        cost_note: (!note.is_empty()).then(|| note.join(" ")),
        supervision: vec![
            row(
                "Items a person touched",
                vec![
                    format!("{} of {}", count(sup.touched), count(sup.done)),
                    sup.touched_share_permille
                        .map_or_else(|| "—".into(), |p| format!("{}%", p / 10)),
                ],
            ),
            row(
                "Records a person wrote",
                vec![
                    count(sup.touches),
                    format!("{} per done item", per_item(sup.touches_per_done)),
                ],
            ),
            row(
                "Waiting on a person, per done item",
                vec![
                    format!("{} p50", duration(sup.wait_on_person.p50_ms)),
                    format!("{} p85", duration(sup.wait_on_person.p85_ms)),
                ],
            ),
        ],
        touched_share: sup.touched_share_permille.map(|p| p / 10),
        window,
    }
}

/// Trust in agents' summaries, from the tracker's `summary-trust` read. A team figure: the
/// answer names no agent, model or person, and the page adds none.
#[derive(Clone, Debug, PartialEq)]
pub struct Trust {
    pub days: u32,
    /// Marks written in the window, by the standing mark of each attempt.
    pub rated: usize,
    pub accurate: usize,
    pub not_accurate: usize,
    /// Thousandths accurate; None with nothing rated.
    pub permille: Option<u32>,
    /// Finished attempts with no mark, as of now.
    pub unrated: usize,
    /// Marks below this many are too few to read a share from.
    pub min_sample: usize,
    /// Marks the tracker could not place in time, so they are not counted.
    pub undated: usize,
}

fn whole(v: Option<&Value>) -> Option<usize> {
    let n = v?.as_u64()?;
    (n <= (1u64 << 53)).then_some(n as usize)
}

/// The tracker's answer as a `Trust`, or None when it is not one.
pub fn parse_trust(body: &Value) -> Option<Trust> {
    let s = body.get("stats")?.as_object()?;
    let permille = match s.get("accurate_permille") {
        Some(Value::Null) => None,
        v => Some(whole(v)? as u32),
    };
    let undated = match s.get("undated") {
        None => 0,
        v => whole(v)?,
    };
    Some(Trust {
        days: whole(body.get("days"))? as u32,
        rated: whole(s.get("rated"))?,
        accurate: whole(s.get("accurate"))?,
        not_accurate: whole(s.get("not_accurate"))?,
        permille,
        unrated: whole(s.get("unrated"))?,
        min_sample: whole(s.get("min_sample"))?,
        undated,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrustText {
    /// The counts, shown first so a small sample is never hidden behind a percentage.
    pub headline: String,
    /// The share, or None when there is nothing to take a share of.
    pub share: Option<String>,
    /// Below the minimum sample: the share is shown muted with the warning.
    pub small: bool,
    pub warning: Option<String>,
    pub unrated: String,
    pub undated: Option<String>,
}

pub fn trust_text(t: &Trust) -> TrustText {
    let window = if t.days == 1 {
        "the last day".to_string()
    } else {
        format!("the last {} days", t.days)
    };
    let small = t.rated < t.min_sample;
    TrustText {
        headline: if t.rated == 0 {
            format!("No summaries marked in {window}")
        } else {
            format!(
                "{} of {} marked accurate in {window}",
                count(t.accurate),
                plural(t.rated, "summary", "summaries")
            )
        },
        share: t.permille.map(|p| format!("{}% accurate", p / 10)),
        small,
        warning: (t.rated > 0 && small).then(|| {
            format!(
                "Only {}: too few to read a trend from (fewer than {}).",
                plural(t.rated, "mark", "marks"),
                t.min_sample
            )
        }),
        unrated: format!(
            "{} finished {} no mark yet.",
            count(t.unrated),
            if t.unrated == 1 {
                "attempt has"
            } else {
                "attempts have"
            }
        ),
        undated: (t.undated > 0).then(|| {
            format!(
                "{} could not be placed in time and {} left out.",
                plural(t.undated, "mark", "marks"),
                if t.undated == 1 { "is" } else { "are" }
            )
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn money_reads_as_the_spend_view_writes_it() {
        assert_eq!(dollars(0.0), "$0.00");
        assert_eq!(dollars(50.0), "<$0.0001");
        assert_eq!(dollars(1_500.0), "$0.0015");
        assert_eq!(dollars(1_234_567_890.0), "$1,234.57");
        assert_eq!(money(None), "—");
        assert_eq!(per_item(Some(1.25)), "1.3");
        assert_eq!(per_item(None), "—");
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(count(999), "999");
    }

    #[test]
    fn the_report_reads_into_sentences_and_tables() {
        let r = parse_report(
            &json!({
                "days": 30, "partial": true, "clock_behind": false,
                "stages": [{"stage": "in_review", "n": 4, "p50_ms": 3_600_000.0, "p85_ms": null}],
                "throughput": {"done": 3, "per_day": [0, 2, 1], "per_week": [1, 2]},
                "rework": {"done": 3, "redos": 1, "reopened": 0, "failed_attempts": 2,
                    "redos_per_done": 0.333, "reopened_per_done": 0.0, "failed_attempts_per_done": 0.667},
                "cost": {"done": 3, "total_micros": 3_000_000.0, "per_done_micros": 1_000_000.0,
                    "unattributed_micros": 500_000.0,
                    "by_model": [{"model": "m", "cost_micros": 2_500_000.0, "per_done_micros": null, "unpriced": true}]},
                "supervision": {"done": 3, "touched": 2, "touches": 5, "touches_per_done": 1.667,
                    "touched_share_permille": 666, "wait_on_person": {"n": 2, "p50_ms": 60_000.0, "p85_ms": null}}
            })
            .to_string(),
        )
        .expect("a report");
        let x = metrics_text(&r);
        assert_eq!(x.throughput, "3 items done in the last 30 days");
        assert!(x.partial.is_some() && x.empty.is_none() && x.clock_behind.is_none());
        assert_eq!(x.stages[0].label, "In review");
        assert_eq!(x.stages[0].cells, ["4", "1h", "—"]);
        assert_eq!(x.weeks[0].label, "1 week earlier");
        assert_eq!(x.weeks[1].label, "Latest 7 days");
        assert_eq!(x.cost, "$1.00 per done item ($3.00 over 3 items)");
        assert_eq!(
            x.cost_note.as_deref(),
            Some(
                "$0.50 was reported with no model, so it is in the total only. Some usage has no price yet, so the cost of those models is a floor."
            )
        );
        assert_eq!(x.supervision[0].cells, ["2 of 3", "66%"]);
        assert_eq!(x.supervision[2].cells, ["1m p50", "— p85"]);
        assert_eq!(x.rework[2].cells, ["2", "0.7"]);
        assert!(parse_report("{}").is_none());
    }

    #[test]
    fn trust_shows_counts_before_a_share_and_warns_on_a_small_sample() {
        let t = parse_trust(
            &json!({"days": 7, "stats": {"rated": 3, "accurate": 2, "not_accurate": 1,
            "accurate_permille": 666, "unrated": 1, "min_sample": 10, "undated": 2}}),
        )
        .expect("trust");
        let x = trust_text(&t);
        assert_eq!(
            x.headline,
            "2 of 3 summaries marked accurate in the last 7 days"
        );
        assert_eq!(x.share.as_deref(), Some("66% accurate"));
        assert!(x.small);
        assert_eq!(
            x.warning.as_deref(),
            Some("Only 3 marks: too few to read a trend from (fewer than 10).")
        );
        assert_eq!(x.unrated, "1 finished attempt has no mark yet.");
        assert_eq!(
            x.undated.as_deref(),
            Some("2 marks could not be placed in time and are left out.")
        );
        let none = parse_trust(
            &json!({"days": 1, "stats": {"rated": 0, "accurate": 0, "not_accurate": 0,
            "accurate_permille": null, "unrated": 0, "min_sample": 10}}),
        )
        .expect("trust");
        assert_eq!(
            trust_text(&none).headline,
            "No summaries marked in the last day"
        );
        assert!(trust_text(&none).warning.is_none());
        assert!(parse_trust(&json!({"days": 1, "stats": {"rated": -1}})).is_none());
    }
}
