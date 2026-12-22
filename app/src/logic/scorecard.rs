//! The factory scorecard's words (docs/flow-metrics.md#scorecard). The fold computes every
//! figure and withholds the rates; this file only words them.

use serde::Deserialize;

use super::metrics::dur;
use super::numbers::dollars;
use super::{count, plural};

/// A figure with its 95% interval.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
pub struct Interval {
    pub value: f64,
    pub lo: f64,
    pub hi: f64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Cell {
    pub lane: String,
    pub model: String,
    pub also_under_another: usize,
    pub merged: usize,
    pub per_day: Option<Interval>,
    pub touches: usize,
    pub touches_per_fix: Option<Interval>,
    pub wait_p50_ms: Option<f64>,
    pub wait_p85_ms: Option<f64>,
    pub escaped: usize,
    pub escaped_share: Option<Interval>,
    pub inside_14_days: usize,
    pub cost_micros: f64,
    pub cost_is_a_floor: bool,
    pub cost_median_micros: Option<f64>,
    pub cost_p85_micros: Option<f64>,
    pub cost_mean_micros: Option<Interval>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Scorecard {
    pub days: u32,
    pub min_merged: usize,
    pub overall: Cell,
    pub by_lane: Vec<Cell>,
    pub by_model: Vec<Cell>,
}

/// The fold's scorecard, or None when it does not read as one.
pub fn parse(json: &str) -> Option<Scorecard> {
    serde_json::from_str(json).ok()
}

/// One group's figures in words, in the order of [`HEAD`] after the group's name.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub name: String,
    pub cells: [String; 5],
}

/// The five measures, as the tables head them.
pub const HEAD: [&str; 5] = [
    "Merged fixes",
    "Person touches",
    "Wait on a person, p50 / p85",
    "Escaped defects",
    "Cost per merged fix",
];

fn needs(s: &Scorecard, c: &Cell) -> String {
    format!(
        "needs {} merged fixes, {} so far",
        s.min_merged,
        count(c.merged)
    )
}

fn words(s: &Scorecard, c: &Cell, name: String) -> Line {
    let needs = needs(s, c);
    let merged = match c.per_day {
        Some(r) => format!(
            "{}, {:.1} a day ({:.1} to {:.1})",
            count(c.merged),
            r.value,
            r.lo,
            r.hi
        ),
        None => needs.clone(),
    };
    let touches = match c.touches_per_fix {
        Some(r) => format!(
            "{}, {:.1} per fix ({:.1} to {:.1})",
            count(c.touches),
            r.value,
            r.lo,
            r.hi
        ),
        None => format!("{}; {needs}", count(c.touches)),
    };
    let wait = match (c.wait_p50_ms, c.wait_p85_ms) {
        (Some(p50), Some(p85)) => format!("{} / {}", dur(p50), dur(p85)),
        _ => needs.clone(),
    };
    let percent = |x: f64| (x * 100.0).round();
    let escaped = match c.escaped_share {
        Some(r) => format!(
            "{}, {}% ({} to {}%)",
            count(c.escaped),
            percent(r.value),
            percent(r.lo),
            percent(r.hi)
        ),
        None => format!("{}; {needs}", count(c.escaped)),
    };
    let floor = if c.cost_is_a_floor { "at least " } else { "" };
    let total = format!("{floor}{} in all", dollars(c.cost_micros));
    let cost = match (c.cost_median_micros, c.cost_p85_micros, c.cost_mean_micros) {
        (Some(p50), Some(p85), Some(mean)) => format!(
            "{total}; median {}, p85 {}, mean {} ({} to {})",
            dollars(p50),
            dollars(p85),
            dollars(mean.value),
            dollars(mean.lo),
            dollars(mean.hi)
        ),
        _ => format!("{total}; {needs}"),
    };
    Line {
        name,
        cells: [merged, touches, wait, escaped, cost],
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScorecardText {
    /// The window in one sentence, for a reader who skips the tables.
    pub summary: String,
    pub overall: Line,
    pub lanes: Vec<Line>,
    pub models: Vec<Line>,
    /// Said when a fix is counted under more than one model.
    pub marked: Option<String>,
    /// Said when a merge is too recent for its 14 days to have passed.
    pub recent: Option<String>,
}

pub fn scorecard_text(s: &Scorecard) -> ScorecardText {
    let all = &s.overall;
    let fixes = plural(all.merged, "merged fix", "merged fixes");
    let summary = match all.per_day {
        Some(r) => format!(
            "{fixes} in {} days, {:.1} a day, {:.1} to {:.1}.",
            s.days, r.value, r.lo, r.hi
        ),
        None => format!(
            "{fixes} in {} days. A rate needs {} merged fixes.",
            s.days, s.min_merged
        ),
    };
    let lanes = s
        .by_lane
        .iter()
        .map(|c| words(s, c, super::lanes::lane_name(&c.lane).to_string()))
        .collect();
    let models = s
        .by_model
        .iter()
        .map(|c| {
            let mark = if c.also_under_another > 0 { " *" } else { "" };
            words(s, c, format!("{}{mark}", c.model))
        })
        .collect();
    let marked = s
        .by_model
        .iter()
        .any(|c| c.also_under_another > 0)
        .then(|| {
            "* Some of these fixes were worked by two or more models and count under each.".into()
        });
    let recent = (all.inside_14_days > 0).then(|| {
        format!(
            "{} merged less than 14 days ago, so more may still escape.",
            plural(all.inside_14_days, "fix", "fixes")
        )
    });
    ScorecardText {
        summary,
        overall: words(s, all, "All".into()),
        lanes,
        models,
        marked,
        recent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(merged: usize) -> Cell {
        Cell {
            merged,
            touches: 9,
            escaped: 1,
            cost_micros: 3_000_000.0,
            ..Cell::default()
        }
    }

    #[test]
    fn a_withheld_rate_says_what_it_needs_beside_its_count() {
        let s = Scorecard {
            days: 7,
            min_merged: 20,
            overall: cell(7),
            ..Scorecard::default()
        };
        let t = scorecard_text(&s);
        let needs = "needs 20 merged fixes, 7 so far";
        assert_eq!(t.overall.cells[0], needs);
        assert_eq!(t.overall.cells[1], format!("9; {needs}"));
        assert_eq!(t.overall.cells[2], needs);
        assert_eq!(t.overall.cells[3], format!("1; {needs}"));
        assert_eq!(t.overall.cells[4], format!("$3.00 in all; {needs}"));
        assert_eq!(
            t.summary,
            "7 merged fixes in 7 days. A rate needs 20 merged fixes."
        );
    }

    #[test]
    fn a_rate_shows_its_count_and_interval() {
        let r = |value, lo, hi| Some(Interval { value, lo, hi });
        let s = Scorecard {
            days: 7,
            min_merged: 20,
            overall: Cell {
                per_day: r(2.0 * 10.0 / 7.0, 1.1, 3.9),
                escaped_share: r(0.05, 0.009, 0.236),
                ..cell(20)
            },
            ..Scorecard::default()
        };
        let t = scorecard_text(&s);
        assert_eq!(t.overall.cells[0], "20, 2.9 a day (1.1 to 3.9)");
        assert_eq!(t.overall.cells[3], "1, 5% (1 to 24%)");
        assert_eq!(
            t.summary,
            "20 merged fixes in 7 days, 2.9 a day, 1.1 to 3.9."
        );
    }
}
